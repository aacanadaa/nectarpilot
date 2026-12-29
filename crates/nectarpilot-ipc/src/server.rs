//! Loopback HTTP/WebSocket IPC server, reactive `/ws/state` sync, static UI
//! serving with strict CSP, and shared application state.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use nectarpilot_core::presets::redact_string_secrets;
use nectarpilot_core::{
    builtin_profiles, default_state_roots, AiMovementProfile, AppConfig, PathChange, PathOp,
    PathOpKind, PathStoreHandle, PresetConfig, PresetLibrary, SessionStats, StatisticsState,
};
use nectarpilot_engine::{AutomationEngine, EngineSnapshot};
use nectarpilot_platform::{DryRunInput, StaticCapture};
use nectarpilot_relay::{JoinPolicy, LocalRelayHub};
use nectarpilot_script::PatternLibrary;
use nectarpilot_vision::ColorBlobDetector;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::sync::{broadcast, oneshot};
use tokio::task::JoinHandle;

use crate::error::IpcError;
use crate::remote::{RemoteManager, RemotePermission};
use crate::rpc::{dispatch_rpc, RpcRequest, RpcResponse};
use crate::security::{
    constant_time_eq, extract_bearer_token, format_socket_addr, generate_session_token,
    percent_decode, query_param, validate_host_origin_headers, validate_loopback_bind,
    STATIC_CSP_HEADER,
};
use crate::studio_link::{handle_studio_ws, StudioLinkState};

/// Maximum number of server-side log entries retained for diagnostics.
const MAX_SERVER_LOG_ENTRIES: usize = 1_000;
/// Broadcast channel capacity for `/ws/state` events.
const EVENT_CHANNEL_CAPACITY: usize = 2_048;

// ---------------------------------------------------------------------------
// WebSocket wire events
// ---------------------------------------------------------------------------

/// Server -> client JSON messages for `/ws/state`.
///
/// Serializes as `{ "event": "...", ... }` matching the architecture contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum WsServerEvent {
    PreloadBatch {
        ops: Vec<PathOp>,
        counter: u64,
    },
    RuntimeSnapshot {
        roots: Map<String, Value>,
        counter: u64,
    },
    Set {
        path: String,
        value: Value,
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_id: Option<String>,
    },
    Append {
        path: String,
        value: Value,
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_id: Option<String>,
    },
    Delete {
        path: String,
        value: Value,
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_id: Option<String>,
    },
    Rollback {
        path: String,
        value: Value,
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_id: Option<String>,
    },
    Resync {
        counter: u64,
    },
    CounterResync {
        counter: u64,
    },
    EngineState {
        state: String,
        dry_run: bool,
        kill_switch: bool,
        field: String,
        profile_name: String,
        profile_hash: String,
        paused: bool,
        tick: u64,
        #[serde(default)]
        recording_ticks: usize,
    },
    RemoteSession {
        active: bool,
        permission: Option<RemotePermission>,
        guest: Option<String>,
    },
    Log {
        level: String,
        message: String,
        ts: String,
    },
}

impl WsServerEvent {
    /// Construct an `engine_state` event from an [`EngineSnapshot`].
    pub fn engine_state(snapshot: &EngineSnapshot) -> Self {
        Self::EngineState {
            state: snapshot.state.as_str().to_owned(),
            dry_run: snapshot.dry_run,
            kill_switch: snapshot.kill_switch,
            field: snapshot.field.clone(),
            profile_name: snapshot.profile_name.clone(),
            profile_hash: snapshot.profile_hash.clone(),
            paused: snapshot.paused,
            tick: snapshot.tick,
            recording_ticks: snapshot.recording_ticks,
        }
    }
}

/// One log entry retained by the IPC server (also returned by `System.GetLogs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    pub level: String,
    pub message: String,
    pub ts: String,
    pub ts_ms: u64,
    pub source: String,
}

// ---------------------------------------------------------------------------
// Shared application state
// ---------------------------------------------------------------------------

/// Shared state backing the IPC server (also used by the MCP server and the
/// Profile Studio live link).
pub struct IpcAppState {
    /// Current effective configuration (kept in sync by settings RPCs).
    pub config: Mutex<AppConfig>,
    /// Reactive path store shared with the engine.
    pub store: PathStoreHandle,
    /// Automation engine guarded by a Tokio mutex.
    pub engine: Arc<tokio::sync::Mutex<AutomationEngine>>,
    /// In-memory relay policy/coordination hub.
    pub relay_hub: Arc<Mutex<LocalRelayHub>>,
    /// Approval-gated remote view/control manager.
    pub remote: Arc<Mutex<RemoteManager>>,
    /// Preset library.
    pub presets: Arc<Mutex<PresetLibrary>>,
    /// Pattern library (preloaded with clean-room built-in Lua patterns).
    pub patterns: Arc<Mutex<PatternLibrary>>,
    /// Managed AI movement profile library.
    pub profiles: Arc<Mutex<BTreeMap<String, AiMovementProfile>>>,
    /// Local statistics state.
    pub stats: Arc<Mutex<StatisticsState>>,
    /// Broadcast channel for live `/ws/state` events.
    pub event_tx: broadcast::Sender<WsServerEvent>,
    /// Session bearer token generated/held for this app state.
    pub token: String,
    /// Profile Studio link connection tracking.
    pub studio: Arc<Mutex<StudioLinkState>>,
    /// Server-side log ring buffer.
    pub server_logs: Arc<Mutex<Vec<LogEntry>>>,
    /// Server start timestamp.
    pub started_at: chrono::DateTime<chrono::Utc>,
}

/// Shared handle passed to servers and handlers.
pub type AppState = Arc<IpcAppState>;

// SAFETY: `IpcAppState` is built exclusively by `new`/`with_token`, whose
// `AutomationEngine` is constructed over concrete Send + Sync backends
// (`StaticCapture`, `DryRunInput`, `ColorBlobDetector`) and no hotkey guard.
// The engine is only ever accessed through the `tokio::sync::Mutex`, which
// serializes all access across tasks. The remaining fields are already
// Send + Sync. The unsafe impls exist only because the upstream engine stores
// its trait objects as `Box<dyn Trait>` without `+ Send + Sync` bounds.
unsafe impl Send for IpcAppState {}
unsafe impl Sync for IpcAppState {}

/// Convenience constructor returning an [`AppState`] with a fresh 256-bit
/// token and default configuration.
pub fn new_app_state(config: AppConfig) -> AppState {
    Arc::new(IpcAppState::new(config))
}

impl IpcAppState {
    /// Build state with default configuration and a freshly generated 256-bit
    /// session token.
    pub fn new(config: AppConfig) -> Self {
        let token = generate_session_token();
        Self::with_token(config, token)
    }

    /// Build state with an explicit session token (must be non-empty to be
    /// useful; `start_ipc_server` resolves an empty token to a fresh one).
    // `AutomationEngine` stores upstream trait objects without `+ Send + Sync`
    // bounds, so clippy cannot see that our concrete backends are Send + Sync;
    // access is serialized by the Tokio mutex (see `lock_engine`).
    #[allow(clippy::arc_with_non_send_sync)]
    pub fn with_token(config: AppConfig, token: impl Into<String>) -> Self {
        let store = PathStoreHandle::new(default_state_roots(&config));
        let (event_tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);

        // Subscribe to every store change so local/engine/RPC/MCP/WS writes
        // are broadcast live to `/ws/state` clients. The store's path grammar
        // requires a concrete root before `**`, so register one pattern per
        // root namespace.
        let tx_for_store = event_tx.clone();
        for root in nectarpilot_core::ROOT_NAMES {
            let tx = tx_for_store.clone();
            store.subscribe(&format!("{root}.**"), move |change| {
                let _ = tx.send(path_change_to_event(change));
            });
        }

        let engine = AutomationEngine::new(
            Box::new(StaticCapture::demo()),
            Box::new(DryRunInput::default()),
            Box::new(ColorBlobDetector::new(ColorBlobDetector::demo_classes())),
            None,
            config.clone(),
            store.clone(),
        );
        let active_profile = engine.context().active_profile.clone();

        let mut presets = PresetLibrary::new();
        for (name, preset) in &config.presets {
            presets.presets.insert(name.clone(), preset.clone());
        }
        if !presets.presets.contains_key("Default") {
            presets
                .presets
                .insert("Default".to_owned(), PresetConfig::default());
        }
        let configured_default = store
            .get_path("state.config.default_preset")
            .and_then(|value| value.as_str().map(str::to_owned));
        presets.active_default = configured_default
            .filter(|name| presets.presets.contains_key(name))
            .unwrap_or_else(|| "Default".to_owned());

        let mut profiles: BTreeMap<String, AiMovementProfile> = builtin_profiles()
            .into_iter()
            .map(|profile| (profile.name.clone(), profile))
            .collect();
        profiles
            .entry(active_profile.name.clone())
            .or_insert(active_profile);

        let relay_hub = LocalRelayHub::with_random_code(
            "NectarPilot",
            JoinPolicy::Approval,
            usize::from(config.relay.max_members.max(1)),
        );
        let remote = RemoteManager::new(config.remote.enabled);

        let now_secs = chrono::Utc::now().timestamp();
        let stats = StatisticsState {
            current_session: Some(SessionStats {
                started_at: now_secs,
                account: store
                    .get_path("state.config.active_account")
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_else(|| "Default".to_owned()),
                preset: presets.active_default.clone(),
                ..SessionStats::default()
            }),
            ..StatisticsState::default()
        };

        // Seed the store with the active preset/statistics roots.
        let _ = store.set_path(
            "statistics",
            serde_json::to_value(&stats).unwrap_or_else(|_| json!({})),
        );
        let _ = store.set_path(
            "settings.presets",
            serde_json::to_value(&presets.presets).unwrap_or_else(|_| json!({})),
        );

        Self {
            config: Mutex::new(config),
            store,
            engine: Arc::new(tokio::sync::Mutex::new(engine)),
            relay_hub: Arc::new(Mutex::new(relay_hub)),
            remote: Arc::new(Mutex::new(remote)),
            presets: Arc::new(Mutex::new(presets)),
            patterns: Arc::new(Mutex::new(PatternLibrary::with_builtins())),
            profiles: Arc::new(Mutex::new(profiles)),
            stats: Arc::new(Mutex::new(stats)),
            event_tx,
            token: token.into(),
            studio: Arc::new(Mutex::new(StudioLinkState::default())),
            server_logs: Arc::new(Mutex::new(Vec::new())),
            started_at: chrono::Utc::now(),
        }
    }

    /// Snapshot of the current configuration.
    pub fn config_snapshot(&self) -> AppConfig {
        lock_or_recover(&self.config).clone()
    }

    /// Acquire the automation engine lock without requiring the upstream
    /// `AutomationEngine` (whose trait objects lack `+ Send + Sync` bounds) to
    /// be `Send`. Every caller performs a short synchronous critical section
    /// and releases the guard before any `.await`.
    pub fn lock_engine(&self) -> tokio::sync::MutexGuard<'_, AutomationEngine> {
        loop {
            match self.engine.try_lock() {
                Ok(guard) => return guard,
                Err(_) => std::thread::yield_now(),
            }
        }
    }

    /// Broadcast one server event to all `/ws/state` clients.
    pub fn broadcast(&self, event: WsServerEvent) {
        let _ = self.event_tx.send(event);
    }

    /// Broadcast an `engine_state` event for a snapshot.
    pub fn broadcast_engine_snapshot(&self, snapshot: &EngineSnapshot) {
        self.broadcast(WsServerEvent::engine_state(snapshot));
    }

    /// Broadcast the current remote session state.
    pub fn broadcast_remote_session(
        &self,
        active: bool,
        permission: Option<RemotePermission>,
        guest: Option<String>,
    ) {
        self.broadcast(WsServerEvent::RemoteSession {
            active,
            permission,
            guest,
        });
    }

    /// Record a server log line (secrets redacted) and broadcast it to
    /// `/ws/state` clients.
    pub fn push_log(&self, level: &str, message: impl Into<String>) {
        let message = redact_string_secrets(&message.into());
        let now = chrono::Utc::now();
        let entry = LogEntry {
            level: level.to_ascii_lowercase(),
            message: message.clone(),
            ts: now.to_rfc3339(),
            ts_ms: now.timestamp_millis().max(0) as u64,
            source: "ipc".to_owned(),
        };
        {
            let mut logs = lock_or_recover(&self.server_logs);
            if logs.len() >= MAX_SERVER_LOG_ENTRIES {
                let overflow = logs.len() - (MAX_SERVER_LOG_ENTRIES - 1);
                logs.drain(..overflow);
            }
            logs.push(entry.clone());
        }
        match entry.level.as_str() {
            "error" => tracing::error!(target: "nectarpilot_ipc", "{message}"),
            "warn" => tracing::warn!(target: "nectarpilot_ipc", "{message}"),
            "debug" => tracing::debug!(target: "nectarpilot_ipc", "{message}"),
            _ => tracing::info!(target: "nectarpilot_ipc", "{message}"),
        }
        self.broadcast(WsServerEvent::Log {
            level: entry.level,
            message: entry.message,
            ts: entry.ts,
        });
    }

    /// Recent server-side logs (cloned).
    pub fn server_logs(&self) -> Vec<LogEntry> {
        lock_or_recover(&self.server_logs).clone()
    }
}

/// Lock a `std::sync::Mutex`, recovering the guard if it was poisoned.
pub(crate) fn lock_or_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ---------------------------------------------------------------------------
// Client -> server WebSocket op context
// ---------------------------------------------------------------------------

thread_local! {
    static WS_CLIENT_ID: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Client id associated with the store mutation running on this thread (set by
/// `/ws/state` `*_client` operations so the subscription broadcast can echo
/// `client_id` back without an extra store wrapper).
pub(crate) fn current_ws_client_id() -> Option<String> {
    WS_CLIENT_ID.with(|cell| cell.borrow().clone())
}

fn with_ws_client_id<T>(client_id: Option<String>, f: impl FnOnce() -> T) -> T {
    WS_CLIENT_ID.with(|cell| *cell.borrow_mut() = client_id);
    let result = f();
    WS_CLIENT_ID.with(|cell| *cell.borrow_mut() = None);
    result
}

fn path_change_to_event(change: &PathChange) -> WsServerEvent {
    let client_id = current_ws_client_id().or_else(|| change.client_id.clone());
    let value = change.value.clone().unwrap_or(Value::Null);
    match change.op {
        PathOpKind::Set => WsServerEvent::Set {
            path: change.path.clone(),
            value,
            id: change.id,
            client_id,
        },
        PathOpKind::Append => WsServerEvent::Append {
            path: change.path.clone(),
            value,
            id: change.id,
            client_id,
        },
        PathOpKind::Delete => WsServerEvent::Delete {
            path: change.path.clone(),
            value: Value::Null,
            id: change.id,
            client_id,
        },
        PathOpKind::Rollback => WsServerEvent::Rollback {
            path: change.path.clone(),
            value,
            id: change.id,
            client_id,
        },
    }
}

// ---------------------------------------------------------------------------
// Server configuration & handles
// ---------------------------------------------------------------------------

/// Configuration for [`start_ipc_server`].
#[derive(Debug, Clone)]
pub struct IpcServerConfig {
    pub bind_addr: IpAddr,
    pub port: u16,
    pub token: Option<String>,
    pub ui_dist_dir: Option<PathBuf>,
    pub allow_ui_fallback: bool,
}

impl Default for IpcServerConfig {
    fn default() -> Self {
        Self {
            bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: crate::security::DEFAULT_IPC_PORT,
            token: None,
            ui_dist_dir: None,
            allow_ui_fallback: true,
        }
    }
}

impl IpcServerConfig {
    /// Loopback default config (`127.0.0.1:39124`, generated token).
    pub fn loopback() -> Self {
        Self::default()
    }

    pub fn with_port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    pub fn with_ui_dist_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.ui_dist_dir = Some(dir.into());
        self
    }

    pub fn with_ui_fallback(mut self, allow: bool) -> Self {
        self.allow_ui_fallback = allow;
        self
    }
}

/// Running IPC server handle. Call [`Self::shutdown`] (or drop) to stop it.
pub struct IpcServerHandle {
    pub addr: SocketAddr,
    pub token: String,
    pub url: String,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl IpcServerHandle {
    /// Stop the server and release the listening socket.
    pub fn shutdown(&self) {
        if let Some(tx) = lock_or_recover(&self.shutdown_tx).take() {
            let _ = tx.send(());
        }
        if let Some(join) = lock_or_recover(&self.join).take() {
            join.abort();
        }
    }

    /// Build an authenticated WebSocket URL (`ws://...<path>?token=...`).
    pub fn ws_url(&self, path: &str) -> String {
        let path = if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("/{path}")
        };
        format!(
            "ws://{}{}?token={}",
            format_socket_addr(self.addr),
            path,
            self.token
        )
    }
}

impl Drop for IpcServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl std::fmt::Debug for IpcServerHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IpcServerHandle")
            .field("addr", &self.addr)
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
struct ServerState {
    app: AppState,
    token: Arc<String>,
    ui_dist_dir: Option<Arc<PathBuf>>,
    allow_ui_fallback: bool,
}

/// Start the loopback IPC HTTP/WS server.
///
/// Refuses any non-loopback bind address. Uses `config.token` when provided
/// (non-empty), otherwise the state token, otherwise a freshly generated
/// 256-bit token.
pub async fn start_ipc_server(
    config: IpcServerConfig,
    state: AppState,
) -> Result<IpcServerHandle, IpcError> {
    validate_loopback_bind(config.bind_addr)?;
    let token = config
        .token
        .as_deref()
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if state.token.trim().is_empty() {
                generate_session_token()
            } else {
                state.token.clone()
            }
        });

    let server_state = ServerState {
        app: state,
        token: Arc::new(token.clone()),
        ui_dist_dir: config.ui_dist_dir.map(Arc::new),
        allow_ui_fallback: config.allow_ui_fallback,
    };

    let protected = Router::new()
        .route("/api/health", get(health_handler))
        .route("/api/rpc", post(rpc_handler))
        .route("/ws/state", get(ws_state_handler))
        .route("/link", get(link_handler))
        .route_layer(middleware::from_fn_with_state(
            server_state.clone(),
            require_auth,
        ));

    let router = Router::new()
        .merge(protected)
        .fallback(static_handler)
        .layer(middleware::from_fn_with_state(
            server_state.clone(),
            host_origin_guard,
        ))
        .with_state(server_state);

    let listener =
        tokio::net::TcpListener::bind(SocketAddr::new(config.bind_addr, config.port)).await?;
    let addr = listener.local_addr()?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let join = tokio::spawn(async move {
        let served = axum::serve(listener, router.into_make_service())
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
        if let Err(error) = served {
            tracing::warn!(target: "nectarpilot_ipc", "ipc server stopped with error: {error}");
        }
    });

    Ok(IpcServerHandle {
        addr,
        url: format!("http://{}", format_socket_addr(addr)),
        token,
        shutdown_tx: Mutex::new(Some(shutdown_tx)),
        join: Mutex::new(Some(join)),
    })
}

// ---------------------------------------------------------------------------
// Middleware & responses
// ---------------------------------------------------------------------------

fn error_json(status: StatusCode, code: &str, message: &str) -> Response {
    let body = json!({
        "ok": false,
        "error": { "code": code, "message": message }
    });
    (status, Json(body)).into_response()
}

fn unauthorized_response(message: &str) -> Response {
    let mut response = error_json(StatusCode::UNAUTHORIZED, "unauthorized", message);
    response
        .headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    response
}

fn forbidden_response(message: &str) -> Response {
    error_json(StatusCode::FORBIDDEN, "forbidden", message)
}

async fn host_origin_guard(
    State(_state): State<ServerState>,
    request: axum::http::Request<Body>,
    next: Next,
) -> Response {
    if let Err(reason) = validate_host_origin_headers(request.headers()) {
        return forbidden_response(reason);
    }
    let validated_origin = request.headers().get(header::ORIGIN).cloned();
    if request.method() == Method::OPTIONS {
        if let Some(origin) = validated_origin {
            let mut response = StatusCode::NO_CONTENT.into_response();
            let headers = response.headers_mut();
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, POST, OPTIONS"),
            );
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("authorization, content-type"),
            );
            headers.insert(
                header::ACCESS_CONTROL_MAX_AGE,
                HeaderValue::from_static("600"),
            );
            headers.insert(header::VARY, HeaderValue::from_static("Origin"));
            return response;
        }
    }
    let mut response = next.run(request).await;
    if let Some(origin) = validated_origin {
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        headers.insert(header::VARY, HeaderValue::from_static("Origin"));
    }
    response
}

async fn require_auth(
    State(state): State<ServerState>,
    request: axum::http::Request<Body>,
    next: Next,
) -> Response {
    let path = request.uri().path();
    let is_ws = path == "/ws/state" || path == "/link";
    let query_token = if is_ws {
        query_param(request.uri().query(), "token")
    } else {
        None
    };
    let ws_protocol = if is_ws {
        request
            .headers()
            .get("sec-websocket-protocol")
            .and_then(|value| value.to_str().ok())
    } else {
        None
    };
    let token = extract_bearer_token(request.headers(), query_token.as_deref(), ws_protocol);
    let authorized = token
        .as_deref()
        .map(|candidate| constant_time_eq(candidate.as_bytes(), state.token.as_bytes()))
        .unwrap_or(false);
    if !authorized {
        return unauthorized_response("missing or invalid bearer token");
    }
    next.run(request).await
}

// ---------------------------------------------------------------------------
// HTTP handlers
// ---------------------------------------------------------------------------

async fn health_handler(State(state): State<ServerState>) -> Json<Value> {
    let config = state.app.config_snapshot();
    let remote_enabled = lock_or_recover(&state.app.remote).enabled();
    let engine_dry_run = state.app.lock_engine().context().dry_run;
    Json(json!({
        "ok": true,
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "dry_run": engine_dry_run || config.capture.dry_run || config.safety.dry_run_default,
        "remote_enabled": remote_enabled,
        "loopback_only": true,
        "authenticated": true,
        "uptime_secs": (chrono::Utc::now() - state.app.started_at).num_seconds().max(0),
        "endpoints": {
            "rpc": "/api/rpc",
            "state_ws": "/ws/state",
            "studio_link": "/link"
        }
    }))
}

async fn rpc_handler(State(state): State<ServerState>, body: Bytes) -> Response {
    match serde_json::from_slice::<RpcRequest>(&body) {
        Ok(request) => {
            let response = dispatch_rpc(&state.app, request).await;
            Json(response).into_response()
        }
        Err(error) => {
            let response = RpcResponse::err(
                "invalid_request",
                format!("invalid RPC request body: {error}"),
            );
            (StatusCode::BAD_REQUEST, Json(response)).into_response()
        }
    }
}

fn offered_bearer_protocol(headers: &HeaderMap, token: &str) -> bool {
    const PREFIX: &[u8] = b"bearer.";
    headers
        .get("sec-websocket-protocol")
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value.split(',').any(|protocol| {
                let protocol = protocol.trim();
                let bytes = protocol.as_bytes();
                bytes.len() > PREFIX.len()
                    && bytes[..PREFIX.len()].eq_ignore_ascii_case(PREFIX)
                    && constant_time_eq(&bytes[PREFIX.len()..], token.as_bytes())
            })
        })
        .unwrap_or(false)
}

async fn ws_state_handler(
    State(state): State<ServerState>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let echo_protocol = offered_bearer_protocol(&headers, &state.token);
    let app = state.app.clone();
    let upgrade = if echo_protocol {
        ws.protocols([format!("bearer.{}", state.token)])
    } else {
        ws
    };
    upgrade
        .on_upgrade(move |socket| handle_state_socket(socket, app))
        .into_response()
}

async fn link_handler(
    State(state): State<ServerState>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let echo_protocol = offered_bearer_protocol(&headers, &state.token);
    let app = state.app.clone();
    let upgrade = if echo_protocol {
        ws.protocols([format!("bearer.{}", state.token)])
    } else {
        ws
    };
    upgrade
        .on_upgrade(move |socket| handle_studio_ws(socket, app))
        .into_response()
}

// ---------------------------------------------------------------------------
// /ws/state reactive sync
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct WsClientMessage {
    op: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    value: Option<Value>,
    #[serde(default)]
    id: Option<u64>,
    #[serde(default, alias = "clientId")]
    client_id: Option<String>,
}

async fn send_ws_event(
    sender: &mut SplitSink<WebSocket, Message>,
    event: &WsServerEvent,
) -> Result<(), ()> {
    let text = serde_json::to_string(event).map_err(|_| ())?;
    sender.send(Message::Text(text)).await.map_err(|_| ())
}

fn process_client_message(
    app: &AppState,
    text: &str,
    outbound: &mut Vec<WsServerEvent>,
) -> Result<(), String> {
    let message: WsClientMessage =
        serde_json::from_str(text).map_err(|error| format!("invalid JSON message: {error}"))?;
    let _ = message.id;
    match message.op.as_str() {
        "set_client" => {
            let path = message
                .path
                .ok_or_else(|| "set_client requires path".to_owned())?;
            let value = message
                .value
                .ok_or_else(|| "set_client requires value".to_owned())?;
            with_ws_client_id(message.client_id, || app.store.set_path(&path, value))
                .map_err(|error| error.to_string())?;
        }
        "append_client" => {
            let path = message
                .path
                .ok_or_else(|| "append_client requires path".to_owned())?;
            let value = message
                .value
                .ok_or_else(|| "append_client requires value".to_owned())?;
            with_ws_client_id(message.client_id, || app.store.append_path(&path, value))
                .map_err(|error| error.to_string())?;
        }
        "delete_client" => {
            let path = message
                .path
                .ok_or_else(|| "delete_client requires path".to_owned())?;
            with_ws_client_id(message.client_id, || app.store.delete_path(&path))
                .map_err(|error| error.to_string())?;
        }
        "ack_preload" => {
            // Client acknowledged the preload batch; no reply needed.
        }
        "request_resync" => {
            let counter = app.store.counter();
            outbound.push(WsServerEvent::Resync { counter });
            outbound.push(WsServerEvent::PreloadBatch {
                ops: app.store.preload_ops(),
                counter,
            });
        }
        other => {
            return Err(format!("unknown ws op {other:?}"));
        }
    }
    Ok(())
}

async fn handle_state_socket(socket: WebSocket, app: AppState) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = app.event_tx.subscribe();

    let initial = WsServerEvent::PreloadBatch {
        ops: app.store.preload_ops(),
        counter: app.store.counter(),
    };
    if send_ws_event(&mut sender, &initial).await.is_err() {
        return;
    }

    loop {
        tokio::select! {
            incoming = receiver.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        let mut outbound = Vec::new();
                        if let Err(error) = process_client_message(&app, &text, &mut outbound) {
                            outbound.push(WsServerEvent::Log {
                                level: "warn".to_owned(),
                                message: redact_string_secrets(&format!("ws state error: {error}")),
                                ts: chrono::Utc::now().to_rfc3339(),
                            });
                        }
                        for event in outbound {
                            if send_ws_event(&mut sender, &event).await.is_err() {
                                return;
                            }
                        }
                    }
                    Some(Ok(Message::Binary(_))) => {}
                    Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                }
            }
            event = rx.recv() => {
                match event {
                    Ok(event) => {
                        if send_ws_event(&mut sender, &event).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        let event = WsServerEvent::Resync { counter: app.store.counter() };
                        if send_ws_event(&mut sender, &event).await.is_err() {
                            break;
                        }
                        tracing::debug!(target: "nectarpilot_ipc", "ws state receiver lagged {skipped} events");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Static UI serving (canonicalized, CSP, path-traversal proof)
// ---------------------------------------------------------------------------

fn static_content_type(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "wasm" => "application/wasm",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn static_response(
    status: StatusCode,
    content_type: &'static str,
    bytes: Vec<u8>,
    head_only: bool,
) -> Response {
    let body = if head_only {
        Body::empty()
    } else {
        Body::from(bytes)
    };
    let mut response = Response::new(body);
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(STATIC_CSP_HEADER),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

fn static_error(status: StatusCode, message: &str) -> Response {
    static_response(
        status,
        "text/plain; charset=utf-8",
        message.as_bytes().to_vec(),
        false,
    )
}

async fn static_handler(State(state): State<ServerState>, method: Method, uri: Uri) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return static_error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
    }
    let head_only = method == Method::HEAD;
    let Some(root) = state.ui_dist_dir.as_ref() else {
        return static_error(StatusCode::NOT_FOUND, "UI assets are not configured");
    };
    let raw_path = uri.path();
    let Some(decoded) = percent_decode(raw_path) else {
        return static_error(StatusCode::BAD_REQUEST, "invalid request path");
    };
    if decoded.contains('\0') || decoded.contains('\\') {
        return static_error(StatusCode::BAD_REQUEST, "invalid request path");
    }
    let mut segments: Vec<&str> = Vec::new();
    for segment in decoded.split('/') {
        match segment {
            "" | "." => continue,
            ".." => return static_error(StatusCode::BAD_REQUEST, "path traversal rejected"),
            _ => {
                if segment.contains(':') {
                    return static_error(StatusCode::BAD_REQUEST, "invalid request path");
                }
                segments.push(segment);
            }
        }
    }

    let Ok(canonical_root) = std::fs::canonicalize(root.as_ref()) else {
        return static_error(StatusCode::NOT_FOUND, "UI assets are not available");
    };

    let is_index_request = segments.is_empty() || segments.as_slice() == ["index.html"];
    let relative = if segments.is_empty() {
        PathBuf::from("index.html")
    } else {
        segments.iter().collect::<PathBuf>()
    };
    let candidate = canonical_root.join(&relative);

    let (file_path, file_bytes) = match std::fs::canonicalize(&candidate) {
        Ok(canonical) => {
            if !canonical.starts_with(&canonical_root) {
                return static_error(StatusCode::FORBIDDEN, "path escapes UI root");
            }
            if canonical.is_dir() {
                let index = canonical.join("index.html");
                match std::fs::read(&index) {
                    Ok(bytes) if state.allow_ui_fallback || is_index_request => (index, bytes),
                    _ => return static_error(StatusCode::NOT_FOUND, "not found"),
                }
            } else {
                match std::fs::read(&canonical) {
                    Ok(bytes) => (canonical, bytes),
                    Err(_) => return static_error(StatusCode::NOT_FOUND, "not found"),
                }
            }
        }
        Err(_) => {
            if state.allow_ui_fallback {
                let index = canonical_root.join("index.html");
                match std::fs::canonicalize(&index) {
                    Ok(canonical_index) if canonical_index.starts_with(&canonical_root) => {
                        match std::fs::read(&canonical_index) {
                            Ok(bytes) => (canonical_index, bytes),
                            Err(_) => return static_error(StatusCode::NOT_FOUND, "not found"),
                        }
                    }
                    _ => return static_error(StatusCode::NOT_FOUND, "not found"),
                }
            } else {
                return static_error(StatusCode::NOT_FOUND, "not found");
            }
        }
    };

    let content_type = static_content_type(&file_path);
    static_response(StatusCode::OK, content_type, file_bytes, head_only)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ws_event_serialization_matches_contract() {
        let event = WsServerEvent::PreloadBatch {
            ops: Vec::new(),
            counter: 7,
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["event"], "preload_batch");
        assert_eq!(json["counter"], 7);

        let set = WsServerEvent::Set {
            path: "state.ui.theme".to_owned(),
            value: json!("dark"),
            id: 9,
            client_id: Some("main".to_owned()),
        };
        let json = serde_json::to_value(&set).unwrap();
        assert_eq!(json["event"], "set");
        assert_eq!(json["path"], "state.ui.theme");
        assert_eq!(json["client_id"], "main");

        let remote = WsServerEvent::RemoteSession {
            active: false,
            permission: None,
            guest: None,
        };
        let json = serde_json::to_value(&remote).unwrap();
        assert_eq!(json["event"], "remote_session");
        assert!(json["permission"].is_null());
    }

    #[test]
    fn mocked_path_change_maps_op_kinds() {
        let change = PathChange {
            path: "state.foo".to_owned(),
            op: PathOpKind::Append,
            value: Some(json!([1, 2])),
            previous: Some(json!([])),
            id: 3,
            client_id: None,
        };
        let event = path_change_to_event(&change);
        assert!(matches!(event, WsServerEvent::Append { id: 3, .. }));
    }
}
