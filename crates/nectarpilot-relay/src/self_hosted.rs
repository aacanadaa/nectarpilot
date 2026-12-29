//! Embeddable self-hosted HTTP/WebSocket relay server and client.
//!
//! There is no vendor cloud dependency: users run this server themselves when
//! they want cross-machine relay. The server binds loopback by default and
//! refuses non-loopback binds unless `allow_lan: true` is set explicitly. REST
//! endpoints are protected by a bearer host token (and `/relays/join` accepts
//! the join code); the WebSocket endpoint accepts either token via the
//! `Authorization: Bearer` header, `X-Join-Code`, or the
//! `Sec-WebSocket-Protocol: bearer.<token>` subprotocol.

use crate::crypto::{constant_time_eq, TransportError};
use crate::protocol::{
    error_envelope, Envelope, JoinPolicy, LocalRelayHub, PendingRequest, RelayError, RelayMessage,
    RelayMode, RelayStatusSnapshot, Role, PROTOCOL_VERSION,
};
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue as WsHeaderValue;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

/// Default self-hosted bind address (loopback only).
pub const DEFAULT_SELF_HOSTED_BIND_ADDR: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
/// Default self-hosted relay port.
pub const DEFAULT_SELF_HOSTED_PORT: u16 = 39123;
/// WebSocket endpoint path.
pub const WS_RELAY_PATH: &str = "/ws/relay";

/// Generate a random 256-bit bearer host token (hex encoded).
pub fn generate_host_token() -> String {
    let mut bytes = [0u8; 32];
    let mut rng = OsRng;
    rng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfHostedRelayConfig {
    pub bind_addr: IpAddr,
    pub port: u16,
    pub allow_lan: bool,
    pub name: String,
    pub policy: JoinPolicy,
    pub max_members: usize,
    pub host_token: String,
}

impl Default for SelfHostedRelayConfig {
    fn default() -> Self {
        Self {
            bind_addr: DEFAULT_SELF_HOSTED_BIND_ADDR,
            port: DEFAULT_SELF_HOSTED_PORT,
            allow_lan: false,
            name: "nectarpilot-relay".to_owned(),
            policy: JoinPolicy::Approval,
            max_members: 8,
            host_token: generate_host_token(),
        }
    }
}

impl SelfHostedRelayConfig {
    pub fn loopback(host_token: impl Into<String>) -> Self {
        Self {
            host_token: host_token.into(),
            ..Self::default()
        }
    }

    pub fn with_port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    pub fn with_allow_lan(mut self, allow_lan: bool) -> Self {
        self.allow_lan = allow_lan;
        self
    }

    pub fn with_policy(mut self, policy: JoinPolicy) -> Self {
        self.policy = policy;
        self
    }

    pub fn with_max_members(mut self, max_members: usize) -> Self {
        self.max_members = max_members;
        self
    }

    pub fn validate(&self) -> Result<(), TransportError> {
        if !self.bind_addr.is_loopback() && !self.allow_lan {
            return Err(TransportError::BindRefused(format!(
                "non-loopback bind {} requires explicit allow_lan: true",
                self.bind_addr
            )));
        }
        if self.max_members == 0 {
            return Err(TransportError::BindRefused(
                "max_members must be at least 1".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
enum WsOut {
    Envelope(Envelope),
    Close,
}

struct WsClientEntry {
    conn_id: u64,
    tx: mpsc::UnboundedSender<WsOut>,
}

#[derive(Clone)]
struct AppState {
    hub: Arc<Mutex<LocalRelayHub>>,
    host_token: String,
    clients: Arc<Mutex<HashMap<String, WsClientEntry>>>,
    next_conn_id: Arc<AtomicU64>,
}

impl AppState {
    fn dispatch_to_clients(&self, envelopes: &[Envelope]) {
        for envelope in envelopes {
            let Some(target) = envelope.to.as_deref() else {
                continue;
            };
            let clients = lock_clients(&self.clients);
            if let Some(entry) = clients.get(target) {
                let _ = entry.tx.send(WsOut::Envelope(envelope.clone()));
            }
        }
    }

    fn close_identity(&self, identity: &str, notice: Option<Envelope>) {
        let removed = {
            let mut clients = lock_clients(&self.clients);
            clients.remove(identity)
        };
        if let Some(entry) = removed {
            if let Some(notice) = notice {
                let _ = entry.tx.send(WsOut::Envelope(notice));
            }
            let _ = entry.tx.send(WsOut::Close);
        }
    }
}

/// Embeddable self-hosted HTTP/WebSocket relay server.
pub struct SelfHostedRelayServer {
    config: SelfHostedRelayConfig,
    host_token: String,
    state: AppState,
    listener: TcpListener,
    local_addr: SocketAddr,
}

impl SelfHostedRelayServer {
    /// Validate config and bind the HTTP listener.
    pub async fn bind(mut config: SelfHostedRelayConfig) -> Result<Self, TransportError> {
        config.validate()?;
        if config.host_token.trim().is_empty() {
            config.host_token = generate_host_token();
        }
        let host_token = config.host_token.clone();
        let requested = SocketAddr::new(config.bind_addr, config.port);
        let listener = TcpListener::bind(requested).await.map_err(|error| {
            TransportError::BindRefused(format!("failed to bind {requested}: {error}"))
        })?;
        let local_addr = listener.local_addr().map_err(|error| {
            TransportError::BindRefused(format!("failed to read local address: {error}"))
        })?;

        let hub =
            LocalRelayHub::with_random_code(config.name.clone(), config.policy, config.max_members);
        let state = AppState {
            hub: Arc::new(Mutex::new(hub)),
            host_token: host_token.clone(),
            clients: Arc::new(Mutex::new(HashMap::new())),
            next_conn_id: Arc::new(AtomicU64::new(1)),
        };
        Ok(Self {
            config,
            host_token,
            state,
            listener,
            local_addr,
        })
    }

    /// Alias for [`SelfHostedRelayServer::bind`].
    pub async fn start(config: SelfHostedRelayConfig) -> Result<Self, TransportError> {
        Self::bind(config).await
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn config(&self) -> &SelfHostedRelayConfig {
        &self.config
    }

    pub fn host_token(&self) -> &str {
        &self.host_token
    }

    pub fn hub(&self) -> Arc<Mutex<LocalRelayHub>> {
        Arc::clone(&self.state.hub)
    }

    /// Build the Axum router (exposed for embedding/testing).
    pub fn router(&self) -> Router {
        build_router(self.state.clone())
    }

    pub async fn serve(self) -> Result<(), TransportError> {
        self.serve_with_shutdown(std::future::pending::<()>()).await
    }

    pub async fn serve_with_shutdown<F>(self, shutdown: F) -> Result<(), TransportError>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let app = build_router(self.state);
        axum::serve(self.listener, app)
            .with_graceful_shutdown(shutdown)
            .await
            .map_err(|error| TransportError::Io(error.to_string()))
    }
}

fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/relays/me", get(handle_me))
        .route("/relays/join", post(handle_join))
        .route("/relays/update", post(handle_update))
        .route("/relays/delete", post(handle_delete))
        .route("/relays/requests", get(handle_requests))
        .route("/relays/requests/resolve", post(handle_resolve))
        .route("/relays/members/ban", post(handle_ban))
        .route("/relays/regenerate-code", post(handle_regenerate_code))
        .route(WS_RELAY_PATH, get(handle_ws_upgrade))
        .with_state(state)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayMeResponse {
    pub ok: bool,
    pub protocol_version: u8,
    pub mode: RelayMode,
    #[serde(flatten)]
    pub relay: RelayStatusSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayJoinResponse {
    pub ok: bool,
    pub relay_name: String,
    pub policy: JoinPolicy,
    pub protocol_version: u8,
    pub ws_path: String,
    pub max_members: usize,
    pub member_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayRequestsResponse {
    pub ok: bool,
    pub requests: Vec<PendingRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayResolveResponse {
    pub ok: bool,
    pub action: String,
    pub approved: bool,
    pub results: Vec<Envelope>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayBanResponse {
    pub ok: bool,
    pub identity: String,
    pub member_count: usize,
    pub banned_identities: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayRegenerateCodeResponse {
    pub ok: bool,
    pub join_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayDeleteResponse {
    pub ok: bool,
    pub deleted: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct JoinRequest {
    #[serde(default, alias = "code")]
    pub join_code: Option<String>,
    #[serde(default)]
    pub identity: Option<String>,
    #[serde(default)]
    pub role: Option<Role>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct UpdateRelayRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub policy: Option<JoinPolicy>,
    #[serde(default)]
    pub max_members: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct ResolveJoinRequest {
    pub request_id: String,
    #[serde(default, alias = "approved")]
    pub approve: Option<bool>,
    #[serde(default)]
    pub trust: Option<bool>,
    #[serde(default, alias = "decision")]
    pub action: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct BanMemberRequest {
    pub identity: String,
}

fn lock_hub(hub: &Mutex<LocalRelayHub>) -> MutexGuard<'_, LocalRelayHub> {
    hub.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn lock_clients(
    clients: &Mutex<HashMap<String, WsClientEntry>>,
) -> MutexGuard<'_, HashMap<String, WsClientEntry>> {
    clients
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, token) = raw.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_owned())
    }
}

fn header_token(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn token_is_host(state: &AppState, token: &str) -> bool {
    constant_time_eq(token.as_bytes(), state.host_token.as_bytes())
}

fn token_is_join_code(state: &AppState, token: &str) -> bool {
    let hub = lock_hub(&state.hub);
    hub.join_code_matches(token)
}

fn is_host_authorized(state: &AppState, headers: &HeaderMap) -> bool {
    if let Some(token) = bearer_token(headers) {
        if token_is_host(state, &token) {
            return true;
        }
    }
    if let Some(token) = header_token(headers, "x-host-token") {
        if token_is_host(state, &token) {
            return true;
        }
    }
    false
}

fn unauthorized_response() -> Response {
    let mut response = (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({
            "ok": false,
            "error": "unauthorized",
            "message": "missing or invalid credentials"
        })),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    response
}

fn json_error(status: StatusCode, error: &str, message: impl Into<String>) -> Response {
    (
        status,
        Json(serde_json::json!({
            "ok": false,
            "error": error,
            "message": message.into(),
        })),
    )
        .into_response()
}

fn parse_json_body<T: DeserializeOwned>(bytes: &Bytes) -> Result<Option<T>, Response> {
    if bytes.is_empty() {
        return Ok(None);
    }
    serde_json::from_slice(bytes)
        .map(Some)
        .map_err(|error| json_error(StatusCode::BAD_REQUEST, "invalid_json", error.to_string()))
}

fn relay_error_response(error: RelayError) -> Response {
    let message = error.to_string();
    match error {
        RelayError::UnknownRequest(_) => {
            json_error(StatusCode::NOT_FOUND, "unknown_request", message)
        }
        RelayError::Full => json_error(StatusCode::CONFLICT, "relay_full", message),
        RelayError::Banned | RelayError::BannedIdentity => {
            json_error(StatusCode::FORBIDDEN, "banned", message)
        }
    }
}

fn me_response(state: &AppState) -> RelayMeResponse {
    let relay = lock_hub(&state.hub).status_snapshot();
    RelayMeResponse {
        ok: true,
        protocol_version: PROTOCOL_VERSION,
        mode: RelayMode::SelfHosted,
        relay,
    }
}

async fn handle_me(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !is_host_authorized(&state, &headers) {
        return unauthorized_response();
    }
    Json(me_response(&state)).into_response()
}

async fn handle_join(State(state): State<AppState>, headers: HeaderMap, bytes: Bytes) -> Response {
    let body: Option<JoinRequest> = match parse_json_body(&bytes) {
        Ok(body) => body,
        Err(response) => return response,
    };

    let mut candidates: Vec<String> = Vec::new();
    if let Some(token) = bearer_token(&headers) {
        candidates.push(token);
    }
    if let Some(token) = header_token(&headers, "x-join-code") {
        candidates.push(token);
    }
    if let Some(token) = header_token(&headers, "x-host-token") {
        candidates.push(token);
    }
    if let Some(join_code) = body.as_ref().and_then(|body| body.join_code.as_ref()) {
        candidates.push(join_code.clone());
    }

    let authorized = candidates
        .iter()
        .any(|token| token_is_host(&state, token) || token_is_join_code(&state, token));
    if !authorized {
        return unauthorized_response();
    }

    let hub = lock_hub(&state.hub);
    let response = RelayJoinResponse {
        ok: true,
        relay_name: hub.name().to_owned(),
        policy: hub.policy(),
        protocol_version: PROTOCOL_VERSION,
        ws_path: WS_RELAY_PATH.to_owned(),
        max_members: hub.max_members(),
        member_count: hub.member_count(),
    };
    Json(response).into_response()
}

async fn handle_update(
    State(state): State<AppState>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    if !is_host_authorized(&state, &headers) {
        return unauthorized_response();
    }
    let body: Option<UpdateRelayRequest> = match parse_json_body(&bytes) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(body) = body else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "request body is required",
        );
    };
    if let Some(name) = body.name {
        if name.trim().is_empty() || name.len() > 64 {
            return json_error(
                StatusCode::BAD_REQUEST,
                "invalid_name",
                "relay name must be 1..=64 characters",
            );
        }
        lock_hub(&state.hub).set_name(name);
    }
    if let Some(policy) = body.policy {
        lock_hub(&state.hub).set_policy(policy);
    }
    if let Some(max_members) = body.max_members {
        if max_members == 0 {
            return json_error(
                StatusCode::BAD_REQUEST,
                "invalid_max_members",
                "max_members must be at least 1",
            );
        }
        lock_hub(&state.hub).set_max_members(max_members);
    }
    Json(me_response(&state)).into_response()
}

async fn handle_delete(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !is_host_authorized(&state, &headers) {
        return unauthorized_response();
    }
    Json(RelayDeleteResponse {
        ok: true,
        deleted: true,
    })
    .into_response()
}

async fn handle_requests(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !is_host_authorized(&state, &headers) {
        return unauthorized_response();
    }
    let requests = lock_hub(&state.hub).pending().to_vec();
    Json(RelayRequestsResponse { ok: true, requests }).into_response()
}

async fn handle_resolve(
    State(state): State<AppState>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    if !is_host_authorized(&state, &headers) {
        return unauthorized_response();
    }
    let body: Option<ResolveJoinRequest> = match parse_json_body(&bytes) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(body) = body else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "request body is required",
        );
    };

    let operation = if body.trust == Some(true)
        || body
            .action
            .as_deref()
            .map(str::to_ascii_lowercase)
            .as_deref()
            == Some("trust")
    {
        "trust"
    } else if body
        .action
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
        == Some("approve")
        || body.approve == Some(true)
    {
        "approve"
    } else if body
        .action
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
        == Some("deny")
        || body.approve == Some(false)
    {
        "deny"
    } else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_operation",
            "provide approve: true/false or action: approve|deny|trust",
        );
    };

    let pending_identity = {
        let hub = lock_hub(&state.hub);
        hub.pending()
            .iter()
            .find(|request| request.request_id == body.request_id)
            .map(|request| request.identity.clone())
    };

    let result = {
        let mut hub = lock_hub(&state.hub);
        match operation {
            "trust" => hub.trust_pending(&body.request_id),
            "approve" => hub.approve(&body.request_id),
            _ => hub.deny(&body.request_id),
        }
    };

    match result {
        Ok(envelopes) => {
            state.dispatch_to_clients(&envelopes);
            if operation == "deny" {
                if let Some(identity) = pending_identity {
                    state.close_identity(&identity, None);
                }
            }
            Json(RelayResolveResponse {
                ok: true,
                action: operation.to_owned(),
                approved: operation != "deny",
                results: envelopes,
            })
            .into_response()
        }
        Err(error) => relay_error_response(error),
    }
}

async fn handle_ban(State(state): State<AppState>, headers: HeaderMap, bytes: Bytes) -> Response {
    if !is_host_authorized(&state, &headers) {
        return unauthorized_response();
    }
    let body: Option<BanMemberRequest> = match parse_json_body(&bytes) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(body) = body else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "request body is required",
        );
    };
    let identity = body.identity.trim().to_owned();
    if identity.is_empty() || identity.len() > 64 {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_identity",
            "identity must be 1..=64 characters",
        );
    }

    let (member_count, banned_identities) = {
        let mut hub = lock_hub(&state.hub);
        hub.ban_identity(&identity);
        (hub.member_count(), hub.banned_identities())
    };
    state.close_identity(
        &identity,
        Some(error_envelope(
            &identity,
            "banned",
            "identity is banned from this relay",
        )),
    );

    Json(RelayBanResponse {
        ok: true,
        identity,
        member_count,
        banned_identities,
    })
    .into_response()
}

async fn handle_regenerate_code(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !is_host_authorized(&state, &headers) {
        return unauthorized_response();
    }
    let join_code = lock_hub(&state.hub).regenerate_join_code();
    Json(RelayRegenerateCodeResponse {
        ok: true,
        join_code,
    })
    .into_response()
}

async fn handle_ws_upgrade(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    ws: WebSocketUpgrade,
) -> Response {
    for raw in [
        headers
            .get("x-protocol-version")
            .and_then(|value| value.to_str().ok())
            .map(str::trim),
        query.get("protocol_version").map(String::as_str),
    ]
    .into_iter()
    .flatten()
    {
        match raw.parse::<u8>() {
            Ok(version) if version == PROTOCOL_VERSION => {}
            _ => {
                return json_error(
                    StatusCode::UPGRADE_REQUIRED,
                    "unsupported_version",
                    format!("protocol version {raw:?} is not supported (want {PROTOCOL_VERSION})"),
                );
            }
        }
    }

    let mut token = bearer_token(&headers)
        .or_else(|| header_token(&headers, "x-join-code"))
        .or_else(|| header_token(&headers, "x-host-token"));
    let mut selected_protocol: Option<String> = None;
    if let Some(raw) = headers
        .get("sec-websocket-protocol")
        .and_then(|value| value.to_str().ok())
    {
        for part in raw.split(',') {
            let part = part.trim();
            if let Some(candidate) = part.strip_prefix("bearer.") {
                if !candidate.is_empty() {
                    if token.is_none() {
                        token = Some(candidate.to_owned());
                        selected_protocol = Some(part.to_owned());
                    } else if token.as_deref() == Some(candidate) {
                        selected_protocol = Some(part.to_owned());
                    }
                    break;
                }
            }
        }
    }

    let Some(token) = token else {
        return unauthorized_response();
    };
    if !(token_is_host(&state, &token) || token_is_join_code(&state, &token)) {
        return unauthorized_response();
    }

    let mut upgrade = ws;
    if let Some(protocol) = selected_protocol {
        upgrade = upgrade.protocols([protocol]);
    }
    let conn_id = state.next_conn_id.fetch_add(1, Ordering::SeqCst);
    upgrade.on_upgrade(move |socket| async move {
        handle_ws_socket(socket, state, conn_id).await;
    })
}

async fn handle_ws_socket(socket: WebSocket, state: AppState, conn_id: u64) {
    let (mut sender, mut receiver) = socket.split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<WsOut>();
    let mut claimed_identity: Option<String> = None;

    loop {
        tokio::select! {
            outbound = out_rx.recv() => {
                match outbound {
                    Some(WsOut::Envelope(envelope)) => {
                        if let Ok(text) = serde_json::to_string(&envelope) {
                            if sender.send(Message::Text(text)).await.is_err() {
                                break;
                            }
                        }
                    }
                    Some(WsOut::Close) | None => {
                        let _ = sender.send(Message::Close(None)).await;
                        break;
                    }
                }
            }
            incoming = receiver.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        let envelope: Envelope = match serde_json::from_str(&text) {
                            Ok(envelope) => envelope,
                            Err(_) => {
                                let error = error_envelope(
                                    "",
                                    "invalid_json",
                                    "websocket frame was not a valid Envelope JSON document",
                                );
                                if let Ok(text) = serde_json::to_string(&error) {
                                    let _ = sender.send(Message::Text(text)).await;
                                }
                                continue;
                            }
                        };
                        if process_ws_envelope(
                            &state,
                            conn_id,
                            &out_tx,
                            &mut claimed_identity,
                            envelope,
                        ) {
                            let _ = sender.send(Message::Close(None)).await;
                            break;
                        }
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        let envelope: Envelope = match serde_json::from_slice(&bytes) {
                            Ok(envelope) => envelope,
                            Err(_) => {
                                let error = error_envelope(
                                    "",
                                    "invalid_json",
                                    "websocket frame was not a valid Envelope JSON document",
                                );
                                if let Ok(text) = serde_json::to_string(&error) {
                                    let _ = sender.send(Message::Text(text)).await;
                                }
                                continue;
                            }
                        };
                        if process_ws_envelope(
                            &state,
                            conn_id,
                            &out_tx,
                            &mut claimed_identity,
                            envelope,
                        ) {
                            let _ = sender.send(Message::Close(None)).await;
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }

    cleanup_ws_connection(&state, conn_id);
}

fn send_direct(out_tx: &mpsc::UnboundedSender<WsOut>, envelope: Envelope) {
    let _ = out_tx.send(WsOut::Envelope(envelope));
}

/// Route one incoming WebSocket envelope. Returns true when the socket should
/// be closed after this message.
fn process_ws_envelope(
    state: &AppState,
    conn_id: u64,
    out_tx: &mpsc::UnboundedSender<WsOut>,
    claimed_identity: &mut Option<String>,
    envelope: Envelope,
) -> bool {
    if let RelayMessage::Register { identity, .. } = &envelope.message {
        let identity = identity.clone();
        if envelope.from != identity {
            send_direct(
                out_tx,
                error_envelope(
                    &identity,
                    "identity_mismatch",
                    "register envelope sender must match identity",
                ),
            );
            return false;
        }
        if let Some(claimed) = claimed_identity.as_ref() {
            if *claimed != identity {
                send_direct(
                    out_tx,
                    error_envelope(
                        claimed,
                        "identity_mismatch",
                        "connection is already bound to a different identity",
                    ),
                );
                return false;
            }
        }
        {
            let hub = lock_hub(&state.hub);
            if hub.is_banned(&identity) {
                send_direct(
                    out_tx,
                    error_envelope(&identity, "banned", "identity is banned from this relay"),
                );
                return true;
            }
        }

        let mapped_to_other = {
            let clients = lock_clients(&state.clients);
            clients
                .get(&identity)
                .map(|entry| entry.conn_id != conn_id)
                .unwrap_or(false)
        };
        if mapped_to_other {
            let is_member = {
                let hub = lock_hub(&state.hub);
                hub.is_member(&identity)
            };
            if !is_member {
                send_direct(
                    out_tx,
                    error_envelope(
                        &identity,
                        "already_connected",
                        "identity already has a pending join request on this relay",
                    ),
                );
                return false;
            }
        } else {
            let mut clients = lock_clients(&state.clients);
            clients.insert(
                identity.clone(),
                WsClientEntry {
                    conn_id,
                    tx: out_tx.clone(),
                },
            );
        }

        let outputs = {
            let mut hub = lock_hub(&state.hub);
            hub.handle(envelope)
        };
        let mut accepted = false;
        let mut rejected = false;
        for output in outputs {
            if output.from == "relay" {
                match &output.message {
                    RelayMessage::Registered { .. } | RelayMessage::PendingApproval { .. } => {
                        accepted = true;
                    }
                    RelayMessage::Error { .. } if !accepted => rejected = true,
                    _ => {}
                }
                send_direct(out_tx, output);
            } else {
                state.dispatch_to_clients(&[output]);
            }
        }
        if accepted {
            *claimed_identity = Some(identity);
        } else if rejected || mapped_to_other {
            let mut clients = lock_clients(&state.clients);
            if clients
                .get(&identity)
                .map(|entry| entry.conn_id == conn_id)
                .unwrap_or(false)
            {
                clients.remove(&identity);
            }
        }
        return false;
    }

    let Some(claimed) = claimed_identity.clone() else {
        let outputs = {
            let mut hub = lock_hub(&state.hub);
            hub.handle(envelope)
        };
        for output in outputs {
            send_direct(out_tx, output);
        }
        return false;
    };
    if envelope.from != claimed {
        send_direct(
            out_tx,
            error_envelope(
                &claimed,
                "identity_mismatch",
                "envelope sender does not match the identity bound to this connection",
            ),
        );
        return false;
    }
    let banned = {
        let hub = lock_hub(&state.hub);
        hub.is_banned(&claimed)
    };
    if banned {
        send_direct(
            out_tx,
            error_envelope(&claimed, "banned", "identity is banned from this relay"),
        );
        return true;
    }

    let outputs = {
        let mut hub = lock_hub(&state.hub);
        hub.handle(envelope)
    };
    for output in outputs {
        if output.from == "relay" {
            send_direct(out_tx, output);
        } else {
            state.dispatch_to_clients(&[output]);
        }
    }
    false
}

fn cleanup_ws_connection(state: &AppState, conn_id: u64) {
    let removed_identity = {
        let mut clients = lock_clients(&state.clients);
        let identity = clients
            .iter()
            .find(|(_, entry)| entry.conn_id == conn_id)
            .map(|(identity, _)| identity.clone());
        if let Some(identity) = &identity {
            clients.remove(identity);
        }
        identity
    };
    if let Some(identity) = removed_identity {
        let mut hub = lock_hub(&state.hub);
        if !hub.is_banned(&identity) {
            hub.kick_identity(&identity);
        }
    }
}

/// Validate a self-hosted WebSocket URL. Plaintext `ws://` is refused for
/// non-loopback hosts unless `allow_insecure` is explicitly true (tests only).
pub fn validate_ws_url(url: &str, allow_insecure: bool) -> Result<(), TransportError> {
    let trimmed = url.trim();
    let (scheme, rest) = trimmed
        .split_once("://")
        .ok_or_else(|| TransportError::InvalidUrl(format!("missing scheme in {url:?}")))?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "ws" && scheme != "wss" {
        return Err(TransportError::InvalidUrl(format!(
            "unsupported scheme {scheme:?} (want ws or wss)"
        )));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Err(TransportError::InvalidUrl("missing host".to_owned()));
    }
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, host)| host)
        .unwrap_or(authority);
    let host = if let Some(rest_host) = host_port.strip_prefix('[') {
        let end = rest_host
            .find(']')
            .ok_or_else(|| TransportError::InvalidUrl("unterminated IPv6 host".to_owned()))?;
        &rest_host[..end]
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    let host = host.trim_end_matches('.');
    if host.is_empty() {
        return Err(TransportError::InvalidUrl("missing host".to_owned()));
    }
    if scheme == "ws" && !allow_insecure {
        let is_loopback = host.eq_ignore_ascii_case("localhost")
            || host
                .parse::<IpAddr>()
                .map(|ip| ip.is_loopback())
                .unwrap_or(false);
        if !is_loopback {
            return Err(TransportError::InsecureUrl(format!(
                "plaintext ws:// is only allowed for loopback hosts (got {host:?})"
            )));
        }
    }
    Ok(())
}

/// Lightweight self-hosted WebSocket relay client.
pub struct SelfHostedRelayClient {
    stream: WebSocketStream<MaybeTlsStream<TcpStream>>,
    url: String,
}

impl SelfHostedRelayClient {
    /// Connect with the token in an `Authorization: Bearer` header. Refuses
    /// plaintext `ws://` URLs for non-loopback hosts.
    pub async fn connect(url: &str, token: &str) -> Result<Self, TransportError> {
        Self::connect_with_options(url, token, false, false).await
    }

    /// Connect with the token carried in `Sec-WebSocket-Protocol: bearer.<token>`.
    pub async fn connect_subprotocol(url: &str, token: &str) -> Result<Self, TransportError> {
        Self::connect_with_options(url, token, false, true).await
    }

    /// Explicit insecure override for tests (allows non-loopback plaintext ws).
    pub async fn connect_with_insecure_for_testing(
        url: &str,
        token: &str,
    ) -> Result<Self, TransportError> {
        Self::connect_with_options(url, token, true, false).await
    }

    pub async fn connect_with_options(
        url: &str,
        token: &str,
        allow_insecure: bool,
        use_subprotocol: bool,
    ) -> Result<Self, TransportError> {
        validate_ws_url(url, allow_insecure)?;
        if token.trim().is_empty() {
            return Err(TransportError::AuthenticationFailed);
        }
        let mut request = url
            .into_client_request()
            .map_err(|error| TransportError::InvalidUrl(error.to_string()))?;
        if use_subprotocol {
            let value = WsHeaderValue::from_str(&format!("bearer.{token}"))
                .map_err(|error| TransportError::InvalidUrl(error.to_string()))?;
            request
                .headers_mut()
                .insert("sec-websocket-protocol", value);
        } else {
            let value = WsHeaderValue::from_str(&format!("Bearer {token}"))
                .map_err(|error| TransportError::InvalidUrl(error.to_string()))?;
            request.headers_mut().insert("authorization", value);
        }
        let (stream, _response) = connect_async(request)
            .await
            .map_err(|error| TransportError::Io(error.to_string()))?;
        Ok(Self {
            stream,
            url: url.to_owned(),
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub async fn send(&mut self, envelope: &Envelope) -> Result<(), TransportError> {
        let text = serde_json::to_string(envelope)
            .map_err(|error| TransportError::InvalidFrame(error.to_string()))?;
        self.stream
            .send(WsMessage::Text(text))
            .await
            .map_err(|error| TransportError::Io(error.to_string()))
    }

    pub async fn recv(&mut self) -> Result<Envelope, TransportError> {
        loop {
            match self.stream.next().await {
                Some(Ok(WsMessage::Text(text))) => {
                    return serde_json::from_str(&text)
                        .map_err(|error| TransportError::InvalidFrame(error.to_string()));
                }
                Some(Ok(WsMessage::Binary(bytes))) => {
                    return serde_json::from_slice(&bytes)
                        .map_err(|error| TransportError::InvalidFrame(error.to_string()));
                }
                Some(Ok(WsMessage::Close(_))) | None => return Err(TransportError::Closed),
                Some(Ok(_)) => continue,
                Some(Err(error)) => return Err(TransportError::Io(error.to_string())),
            }
        }
    }

    pub async fn send_and_recv(&mut self, envelope: &Envelope) -> Result<Envelope, TransportError> {
        self.send(envelope).await?;
        self.recv().await
    }

    pub async fn register(
        &mut self,
        identity: &str,
        role: Role,
        join_code: &str,
    ) -> Result<Envelope, TransportError> {
        let envelope = Envelope {
            protocol_version: PROTOCOL_VERSION,
            from: identity.to_owned(),
            to: None,
            message: RelayMessage::Register {
                identity: identity.to_owned(),
                role,
                join_code: join_code.to_owned(),
            },
        };
        self.send_and_recv(&envelope).await
    }

    pub async fn close(&mut self) -> Result<(), TransportError> {
        self.stream
            .send(WsMessage::Close(None))
            .await
            .map_err(|error| TransportError::Io(error.to_string()))
    }
}

/// Minimal REST administration client for a self-hosted relay host. Uses
/// `reqwest` with rustls so it works on Windows without OpenSSL; the
/// WebSocket data path lives in [`SelfHostedRelayClient`].
#[derive(Debug, Clone)]
pub struct SelfHostedAdminClient {
    base_url: String,
    host_token: String,
    http: reqwest::Client,
}

impl SelfHostedAdminClient {
    pub fn new(base_url: impl Into<String>, host_token: impl Into<String>) -> Self {
        let base_url = base_url.into().trim_end_matches('/').to_owned();
        Self {
            base_url,
            host_token: host_token.into(),
            http: reqwest::Client::new(),
        }
    }

    pub async fn me(&self) -> Result<RelayMeResponse, TransportError> {
        let response = self
            .http
            .get(format!("{}/relays/me", self.base_url))
            .bearer_auth(&self.host_token)
            .send()
            .await
            .map_err(reqwest_error)?;
        parse_http_response(response).await
    }

    pub async fn join(&self, join_code: &str) -> Result<RelayJoinResponse, TransportError> {
        let response = self
            .http
            .post(format!("{}/relays/join", self.base_url))
            .json(&serde_json::json!({ "join_code": join_code }))
            .send()
            .await
            .map_err(reqwest_error)?;
        parse_http_response(response).await
    }

    pub async fn update(
        &self,
        update: &UpdateRelayRequest,
    ) -> Result<RelayMeResponse, TransportError> {
        let response = self
            .http
            .post(format!("{}/relays/update", self.base_url))
            .bearer_auth(&self.host_token)
            .json(update)
            .send()
            .await
            .map_err(reqwest_error)?;
        parse_http_response(response).await
    }

    pub async fn delete(&self) -> Result<RelayDeleteResponse, TransportError> {
        let response = self
            .http
            .post(format!("{}/relays/delete", self.base_url))
            .bearer_auth(&self.host_token)
            .send()
            .await
            .map_err(reqwest_error)?;
        parse_http_response(response).await
    }

    pub async fn requests(&self) -> Result<RelayRequestsResponse, TransportError> {
        let response = self
            .http
            .get(format!("{}/relays/requests", self.base_url))
            .bearer_auth(&self.host_token)
            .send()
            .await
            .map_err(reqwest_error)?;
        parse_http_response(response).await
    }

    pub async fn resolve_join(
        &self,
        request_id: &str,
        approve: Option<bool>,
        trust: Option<bool>,
    ) -> Result<RelayResolveResponse, TransportError> {
        let mut body = serde_json::json!({ "request_id": request_id });
        if let Some(approve) = approve {
            body["approve"] = serde_json::json!(approve);
        }
        if let Some(trust) = trust {
            body["trust"] = serde_json::json!(trust);
        }
        let response = self
            .http
            .post(format!("{}/relays/requests/resolve", self.base_url))
            .bearer_auth(&self.host_token)
            .json(&body)
            .send()
            .await
            .map_err(reqwest_error)?;
        parse_http_response(response).await
    }

    pub async fn ban(&self, identity: &str) -> Result<RelayBanResponse, TransportError> {
        let response = self
            .http
            .post(format!("{}/relays/members/ban", self.base_url))
            .bearer_auth(&self.host_token)
            .json(&serde_json::json!({ "identity": identity }))
            .send()
            .await
            .map_err(reqwest_error)?;
        parse_http_response(response).await
    }

    pub async fn regenerate_code(&self) -> Result<RelayRegenerateCodeResponse, TransportError> {
        let response = self
            .http
            .post(format!("{}/relays/regenerate-code", self.base_url))
            .bearer_auth(&self.host_token)
            .send()
            .await
            .map_err(reqwest_error)?;
        parse_http_response(response).await
    }
}

fn reqwest_error(error: reqwest::Error) -> TransportError {
    TransportError::Io(error.to_string())
}

async fn parse_http_response<T: DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, TransportError> {
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(TransportError::Io(format!(
            "HTTP {} from self-hosted relay: {body}",
            status.as_u16()
        )));
    }
    response
        .json::<T>()
        .await
        .map_err(|error| TransportError::InvalidFrame(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use std::time::Duration;
    use tokio::sync::oneshot;
    use tokio::time::timeout;

    const HOST_TOKEN: &str = "host-secret-token-1234567890";

    struct TestRelay {
        addr: SocketAddr,
        hub: Arc<Mutex<LocalRelayHub>>,
        host_token: String,
        shutdown: Option<oneshot::Sender<()>>,
        handle: Option<tokio::task::JoinHandle<()>>,
    }

    impl TestRelay {
        async fn start(config: SelfHostedRelayConfig) -> Self {
            let server = SelfHostedRelayServer::bind(config).await.unwrap();
            let addr = server.local_addr();
            let hub = server.hub();
            let host_token = server.host_token().to_owned();
            let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
            let handle = tokio::spawn(async move {
                let _ = server
                    .serve_with_shutdown(async move {
                        let _ = shutdown_rx.await;
                    })
                    .await;
            });
            Self {
                addr,
                hub,
                host_token,
                shutdown: Some(shutdown_tx),
                handle: Some(handle),
            }
        }

        fn base_url(&self) -> String {
            format!("http://{}", self.addr)
        }

        fn ws_url(&self) -> String {
            format!("ws://{}{}", self.addr, WS_RELAY_PATH)
        }

        async fn stop(mut self) {
            if let Some(shutdown) = self.shutdown.take() {
                let _ = shutdown.send(());
            }
            if let Some(handle) = self.handle.take() {
                let _ = timeout(Duration::from_secs(2), handle).await;
            }
        }
    }

    fn http_client() -> reqwest::Client {
        reqwest::Client::builder().no_proxy().build().unwrap()
    }

    fn test_config() -> SelfHostedRelayConfig {
        SelfHostedRelayConfig {
            port: 0,
            host_token: HOST_TOKEN.to_owned(),
            ..Default::default()
        }
    }

    fn envelope(from: &str, to: Option<&str>, message: RelayMessage) -> Envelope {
        Envelope {
            protocol_version: PROTOCOL_VERSION,
            from: from.to_owned(),
            to: to.map(str::to_owned),
            message,
        }
    }

    #[test]
    fn config_defaults_to_loopback_and_validates_lan() {
        let config = SelfHostedRelayConfig::default();
        assert!(config.bind_addr.is_loopback());
        assert_eq!(config.port, DEFAULT_SELF_HOSTED_PORT);
        assert_eq!(config.port, 39123);
        assert!(!config.allow_lan);
        assert!(!config.host_token.is_empty());
        assert!(config.validate().is_ok());

        let refused = SelfHostedRelayConfig {
            bind_addr: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            allow_lan: false,
            ..SelfHostedRelayConfig::default()
        };
        assert!(matches!(
            refused.validate(),
            Err(TransportError::BindRefused(_))
        ));
        let allowed = SelfHostedRelayConfig {
            allow_lan: true,
            ..refused
        };
        assert!(allowed.validate().is_ok());
    }

    #[tokio::test]
    async fn non_loopback_bind_is_refused_without_allow_lan() {
        let config = SelfHostedRelayConfig {
            bind_addr: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: 0,
            allow_lan: false,
            host_token: HOST_TOKEN.to_owned(),
            ..Default::default()
        };
        let result = SelfHostedRelayServer::bind(config).await;
        assert!(matches!(result, Err(TransportError::BindRefused(_))));
    }

    #[tokio::test]
    async fn ws_client_refuses_plaintext_non_loopback_urls() {
        let error = SelfHostedRelayClient::connect("ws://192.168.1.50:39123/ws/relay", "token")
            .await
            .err()
            .unwrap();
        assert!(matches!(error, TransportError::InsecureUrl(_)));

        let error = SelfHostedRelayClient::connect("ws://example.com/ws/relay", "token")
            .await
            .err()
            .unwrap();
        assert!(matches!(error, TransportError::InsecureUrl(_)));

        assert!(validate_ws_url("ws://127.0.0.1:39123/ws/relay", false).is_ok());
        assert!(validate_ws_url("ws://localhost:39123/ws/relay", false).is_ok());
        assert!(validate_ws_url("ws://[::1]:39123/ws/relay", false).is_ok());
        assert!(validate_ws_url("wss://relay.example.com/ws/relay", false).is_ok());
        assert!(validate_ws_url("ws://192.168.1.50:39123/ws/relay", true).is_ok());
        assert!(matches!(
            validate_ws_url("http://127.0.0.1:39123/ws/relay", false),
            Err(TransportError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_ws_url("ws:///ws/relay", false),
            Err(TransportError::InvalidUrl(_))
        ));
    }

    #[tokio::test]
    async fn rest_endpoints_and_websocket_routing() {
        let relay = TestRelay::start(test_config()).await;
        let http = http_client();
        let base = relay.base_url();
        let host_auth = format!("Bearer {}", relay.host_token);
        let join_code = relay.hub.lock().unwrap().join_code().to_owned();

        // Unauthorized requests return 401.
        let response = http.get(format!("{base}/relays/me")).send().await.unwrap();
        assert_eq!(response.status().as_u16(), 401);
        let response = http
            .get(format!("{base}/relays/me"))
            .header("authorization", "Bearer wrong-token")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 401);
        let response = http
            .post(format!("{base}/relays/requests/resolve"))
            .json(&serde_json::json!({"request_id": "req-1", "approve": true}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 401);

        // Host-authenticated /relays/me.
        let response = http
            .get(format!("{base}/relays/me"))
            .header("authorization", &host_auth)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        let me: serde_json::Value = response.json().await.unwrap();
        assert_eq!(me["ok"], true);
        assert_eq!(me["join_code"], join_code);
        assert_eq!(me["policy"], "approval");
        assert_eq!(me["mode"], "self_hosted");

        // /relays/join accepts the join code via body or header.
        let response = http
            .post(format!("{base}/relays/join"))
            .json(&serde_json::json!({"join_code": join_code}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        let joined: RelayJoinResponse = response.json().await.unwrap();
        assert_eq!(joined.ws_path, WS_RELAY_PATH);
        assert_eq!(joined.protocol_version, PROTOCOL_VERSION);

        let response = http
            .post(format!("{base}/relays/join"))
            .header("x-join-code", &join_code)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);

        let response = http
            .post(format!("{base}/relays/join"))
            .json(&serde_json::json!({"join_code": "ZZZ-ZZZ"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 401);

        // WebSocket client 1 authenticates with the join code in the header.
        let mut alt1 = SelfHostedRelayClient::connect(&relay.ws_url(), &join_code)
            .await
            .unwrap();
        let reply = alt1.register("alt1", Role::Alt, &join_code).await.unwrap();
        let request_id = match reply.message {
            RelayMessage::PendingApproval { request_id } => request_id,
            other => panic!("unexpected register reply: {other:?}"),
        };

        // Host lists pending requests and approves via REST.
        let response = http
            .get(format!("{base}/relays/requests"))
            .header("authorization", &host_auth)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        let requests: RelayRequestsResponse = response.json().await.unwrap();
        assert_eq!(requests.requests.len(), 1);
        assert_eq!(requests.requests[0].identity, "alt1");
        assert_eq!(requests.requests[0].request_id, request_id);

        let response = http
            .post(format!("{base}/relays/requests/resolve"))
            .header("authorization", &host_auth)
            .json(&serde_json::json!({"request_id": request_id, "approve": true}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        let resolved: RelayResolveResponse = response.json().await.unwrap();
        assert!(resolved.ok);
        assert!(resolved.approved);
        let registered = timeout(Duration::from_secs(2), alt1.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            registered.message,
            RelayMessage::Registered { .. }
        ));

        // WebSocket client 2 authenticates through the bearer.<token> subprotocol
        // and is approved + trusted via REST.
        let mut alt2 = SelfHostedRelayClient::connect_subprotocol(&relay.ws_url(), &join_code)
            .await
            .unwrap();
        let reply = alt2
            .register("alt2", Role::Search, &join_code)
            .await
            .unwrap();
        let request_id = match reply.message {
            RelayMessage::PendingApproval { request_id } => request_id,
            other => panic!("unexpected register reply: {other:?}"),
        };
        let response = http
            .post(format!("{base}/relays/requests/resolve"))
            .header("authorization", &host_auth)
            .json(&serde_json::json!({"request_id": request_id, "trust": true}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        let registered = timeout(Duration::from_secs(2), alt2.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            registered.message,
            RelayMessage::Registered { .. }
        ));
        assert_eq!(
            relay.hub.lock().unwrap().trusted_identities(),
            vec!["alt2".to_owned()]
        );

        // Unknown request resolution maps to 404.
        let response = http
            .post(format!("{base}/relays/requests/resolve"))
            .header("authorization", &host_auth)
            .json(&serde_json::json!({"request_id": "missing", "approve": true}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 404);

        // WebSocket message routing: redirect broadcast, targeted command,
        // allowlist rejection, and typed coordination acknowledgements.
        alt1.send(&envelope(
            "alt1",
            None,
            RelayMessage::FieldRedirect {
                field: "clover".to_owned(),
                reason: "booster".to_owned(),
            },
        ))
        .await
        .unwrap();
        let redirect = timeout(Duration::from_secs(2), alt2.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(redirect.from, "alt1");
        assert!(matches!(
            redirect.message,
            RelayMessage::FieldRedirect { ref field, .. } if field == "clover"
        ));

        alt1.send(&envelope(
            "alt1",
            Some("alt2"),
            RelayMessage::Command {
                action: "pause".to_owned(),
            },
        ))
        .await
        .unwrap();
        let command = timeout(Duration::from_secs(2), alt2.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            command.message,
            RelayMessage::Command {
                action: "pause".to_owned()
            }
        );

        let error = alt1
            .send_and_recv(&envelope(
                "alt1",
                None,
                RelayMessage::Command {
                    action: "shell".to_owned(),
                },
            ))
            .await
            .unwrap();
        assert!(matches!(
            error.message,
            RelayMessage::Error { ref code, .. } if code == "invalid_action"
        ));

        let role_ack = alt1
            .send_and_recv(&envelope(
                "alt1",
                None,
                RelayMessage::SetRole {
                    role: Role::Catcher,
                },
            ))
            .await
            .unwrap();
        assert_eq!(
            role_ack.message,
            RelayMessage::SetRoleAck {
                role: Role::Catcher,
                ok: true
            }
        );

        // Spoofing another identity on an established socket is rejected.
        let spoof = alt1
            .send_and_recv(&envelope(
                "alt2",
                None,
                RelayMessage::Heartbeat { field: None },
            ))
            .await
            .unwrap();
        assert!(matches!(
            spoof.message,
            RelayMessage::Error { ref code, .. } if code == "identity_mismatch"
        ));

        // Ban endpoint removes the member and disconnects its WebSocket.
        let response = http
            .post(format!("{base}/relays/members/ban"))
            .header("authorization", &host_auth)
            .json(&serde_json::json!({"identity": "alt2"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        let banned: RelayBanResponse = response.json().await.unwrap();
        assert!(banned.ok);
        assert!(banned.banned_identities.contains(&"alt2".to_owned()));

        let mut saw_banned = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while let Ok(Ok(message)) = tokio::time::timeout_at(deadline, alt2.recv()).await {
            if matches!(
                message.message,
                RelayMessage::Error { ref code, .. } if code == "banned"
            ) {
                saw_banned = true;
            }
        }
        assert!(saw_banned);
        assert!(relay.hub.lock().unwrap().is_banned("alt2"));

        // Regenerate join code rotates the code and invalidates the old one.
        let response = http
            .post(format!("{base}/relays/regenerate-code"))
            .header("authorization", &host_auth)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        let rotated: RelayRegenerateCodeResponse = response.json().await.unwrap();
        assert!(rotated.ok);
        assert_ne!(rotated.join_code, join_code);
        assert_eq!(relay.hub.lock().unwrap().join_code(), rotated.join_code);
        let response = http
            .post(format!("{base}/relays/join"))
            .json(&serde_json::json!({"join_code": join_code}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 401);
        let response = http
            .post(format!("{base}/relays/join"))
            .json(&serde_json::json!({"join_code": rotated.join_code}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);

        // Update endpoint changes policy/name/max members.
        let response = http
            .post(format!("{base}/relays/update"))
            .header("authorization", &host_auth)
            .json(&serde_json::json!({"name": "updated-relay", "policy": "open", "max_members": 4}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        let updated: RelayMeResponse = response.json().await.unwrap();
        assert_eq!(updated.relay.name, "updated-relay");
        assert_eq!(updated.relay.policy, JoinPolicy::Open);
        assert_eq!(updated.relay.max_members, 4);

        // Delete endpoint acknowledges host lifecycle deletion.
        let response = http
            .post(format!("{base}/relays/delete"))
            .header("authorization", &host_auth)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        let deleted: RelayDeleteResponse = response.json().await.unwrap();
        assert!(deleted.ok && deleted.deleted);

        drop(alt1);
        relay.stop().await;
    }

    #[tokio::test]
    async fn websocket_rejects_unauthorized_and_bad_protocol() {
        let relay = TestRelay::start(test_config()).await;
        let url = relay.ws_url();

        let error = SelfHostedRelayClient::connect(&url, "wrong-token")
            .await
            .err()
            .unwrap();
        // Handshake is rejected with HTTP 401 before upgrading.
        assert!(matches!(error, TransportError::Io(_)));

        let error = SelfHostedRelayClient::connect(&url, &relay.host_token).await;
        // Host token is accepted for the WS upgrade (registration still needs
        // a valid join code).
        let mut client = error.unwrap();
        let join_code = relay.hub.lock().unwrap().join_code().to_owned();
        let reply = client
            .register("main", Role::Main, &join_code)
            .await
            .unwrap();
        assert!(matches!(
            reply.message,
            RelayMessage::PendingApproval { .. }
        ));

        // A bad protocol version query is refused before upgrade.
        let bad_url = format!("{url}?protocol_version=2");
        let error = SelfHostedRelayClient::connect(&bad_url, &relay.host_token)
            .await
            .err()
            .unwrap();
        assert!(matches!(error, TransportError::Io(_)));

        relay.stop().await;
    }

    #[tokio::test]
    async fn deny_and_disconnect_cleanup() {
        let relay = TestRelay::start(test_config()).await;
        let http = http_client();
        let base = relay.base_url();
        let host_auth = format!("Bearer {}", relay.host_token);
        let join_code = relay.hub.lock().unwrap().join_code().to_owned();

        let mut denied = SelfHostedRelayClient::connect(&relay.ws_url(), &join_code)
            .await
            .unwrap();
        let reply = denied
            .register("alt1", Role::Alt, &join_code)
            .await
            .unwrap();
        let request_id = match reply.message {
            RelayMessage::PendingApproval { request_id } => request_id,
            other => panic!("unexpected reply: {other:?}"),
        };
        let response = http
            .post(format!("{base}/relays/requests/resolve"))
            .header("authorization", &host_auth)
            .json(&serde_json::json!({"request_id": request_id, "approve": false}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        let denied_reply = timeout(Duration::from_secs(2), denied.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            denied_reply.message,
            RelayMessage::Error { ref code, .. } if code == "request_denied"
        ));

        // Open policy client disconnect removes membership from the hub.
        let response = http
            .post(format!("{base}/relays/update"))
            .header("authorization", &host_auth)
            .json(&serde_json::json!({"policy": "open"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);

        let mut connected = SelfHostedRelayClient::connect(&relay.ws_url(), &join_code)
            .await
            .unwrap();
        let reply = connected
            .register("open-client", Role::Passive, &join_code)
            .await
            .unwrap();
        assert!(matches!(reply.message, RelayMessage::Registered { .. }));
        assert_eq!(relay.hub.lock().unwrap().member_count(), 1);
        drop(connected);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            if relay.hub.lock().unwrap().member_count() == 0 {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "disconnect did not clean up membership"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        relay.stop().await;
    }
}
