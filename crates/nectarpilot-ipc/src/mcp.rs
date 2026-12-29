//! Opt-in authenticated MCP server (`POST /mcp`).
//!
//! Disabled unless `NECTARPILOT_MCP=1` (or `true`). Refuses non-loopback
//! binds, requires a bearer token (`NECTARPILOT_MCP_TOKEN` or an
//! auto-generated 256-bit token), and validates `Host` / `Origin` headers.
//!
//! Implements stateless streamable HTTP JSON-RPC 2.0: `initialize`,
//! `notifications/initialized`, `tools/list`, and `tools/call` for the seven
//! `np_*` tools.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use nectarpilot_core::presets::is_secret_key;
use nectarpilot_core::{
    planter_config_to_studio, redact_secrets, AppConfig, PathChange, PathOpKind,
    PlanterRuntimeState, PlanterSolver, PlanterStudioConfig,
};
use nectarpilot_engine::EngineState;
use serde_json::{json, Value};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::error::IpcError;
use crate::security::{
    constant_time_eq, extract_bearer_token, format_socket_addr, generate_session_token,
    is_remote_patch_blocked, validate_host_origin_headers, validate_loopback_bind,
    DEFAULT_MCP_PORT,
};
use crate::server::{lock_or_recover, AppState};

/// Environment variable that opts in to the MCP server (`1` or `true`).
pub const MCP_ENABLE_ENV: &str = "NECTARPILOT_MCP";
/// Optional environment override for the MCP bind address (`IP` or `IP:PORT`).
pub const MCP_ADDR_ENV: &str = "NECTARPILOT_MCP_ADDR";
/// Optional environment override for the MCP port.
pub const MCP_PORT_ENV: &str = "NECTARPILOT_MCP_PORT";
/// Environment variable supplying the MCP bearer token.
pub const MCP_TOKEN_ENV: &str = "NECTARPILOT_MCP_TOKEN";

/// Configuration for [`start_mcp_server`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerConfig {
    pub bind_addr: IpAddr,
    pub port: u16,
    pub token: String,
}

impl McpServerConfig {
    /// Loopback config on the default port with an explicit bearer token.
    pub fn loopback(token: impl Into<String>) -> Self {
        Self {
            bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: DEFAULT_MCP_PORT,
            token: token.into(),
        }
    }

    pub fn with_port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    pub fn with_bind_addr(mut self, bind_addr: IpAddr) -> Self {
        self.bind_addr = bind_addr;
        self
    }

    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = token.into();
        self
    }
}

/// Resolve MCP configuration from environment variables.
///
/// Returns `None` unless `NECTARPILOT_MCP` is `"1"` or `"true"`
/// (case-insensitive). Defaults to `127.0.0.1:38472`, with a 256-bit random
/// token when `NECTARPILOT_MCP_TOKEN` is not provided.
pub fn mcp_config_from_env() -> Option<McpServerConfig> {
    let enabled = std::env::var(MCP_ENABLE_ENV).ok()?;
    let enabled = enabled.trim().to_ascii_lowercase();
    if enabled != "1" && enabled != "true" {
        return None;
    }

    let mut bind_addr = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let mut port = DEFAULT_MCP_PORT;

    if let Ok(raw_addr) = std::env::var(MCP_ADDR_ENV) {
        let raw_addr = raw_addr.trim();
        if !raw_addr.is_empty() {
            if let Ok(socket) = raw_addr.parse::<SocketAddr>() {
                bind_addr = socket.ip();
                port = socket.port();
            } else if let Ok(ip) = raw_addr.parse::<IpAddr>() {
                bind_addr = ip;
            } else {
                tracing::warn!(
                    target: "nectarpilot_ipc",
                    "ignoring invalid {MCP_ADDR_ENV} value {raw_addr:?}"
                );
                return None;
            }
        }
    }

    if let Ok(raw_port) = std::env::var(MCP_PORT_ENV) {
        match raw_port.trim().parse::<u16>() {
            Ok(parsed) => port = parsed,
            Err(_) => {
                tracing::warn!(
                    target: "nectarpilot_ipc",
                    "ignoring invalid {MCP_PORT_ENV} value {raw_port:?}"
                );
            }
        }
    }

    let token = std::env::var(MCP_TOKEN_ENV)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(generate_session_token);

    Some(McpServerConfig {
        bind_addr,
        port,
        token,
    })
}

/// Running MCP server handle. Call [`Self::shutdown`] (or drop) to stop it.
pub struct McpServerHandle {
    pub addr: SocketAddr,
    pub token: String,
    pub url: String,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl McpServerHandle {
    /// Stop the server and release the listening socket.
    pub fn shutdown(&self) {
        if let Some(tx) = lock_or_recover(&self.shutdown_tx).take() {
            let _ = tx.send(());
        }
        if let Some(join) = lock_or_recover(&self.join).take() {
            join.abort();
        }
    }
}

impl Drop for McpServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl std::fmt::Debug for McpServerHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServerHandle")
            .field("addr", &self.addr)
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct McpRuntime {
    edits: Mutex<Vec<TrackedEdit>>,
}

#[derive(Debug, Clone)]
struct TrackedEdit {
    path: String,
    previous: Option<Value>,
}

#[derive(Clone)]
struct McpState {
    app: AppState,
    token: Arc<String>,
    runtime: Arc<McpRuntime>,
}

/// Start the opt-in loopback MCP server.
///
/// Refuses non-loopback bind addresses and empty tokens.
pub async fn start_mcp_server(
    config: McpServerConfig,
    state: AppState,
) -> Result<McpServerHandle, IpcError> {
    validate_loopback_bind(config.bind_addr)?;
    let token = config.token.trim().to_owned();
    if token.is_empty() {
        return Err(IpcError::Config(
            "MCP bearer token must not be empty".to_owned(),
        ));
    }
    let mcp_state = McpState {
        app: state,
        token: Arc::new(token.clone()),
        runtime: Arc::new(McpRuntime::default()),
    };
    let router = Router::new()
        .route("/mcp", post(mcp_handler))
        .fallback(mcp_not_found)
        .with_state(mcp_state);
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
            tracing::warn!(target: "nectarpilot_ipc", "mcp server stopped with error: {error}");
        }
    });
    Ok(McpServerHandle {
        addr,
        url: format!("http://{}/mcp", format_socket_addr(addr)),
        token,
        shutdown_tx: Mutex::new(Some(shutdown_tx)),
        join: Mutex::new(Some(join)),
    })
}

async fn mcp_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "not_found", "message": "unknown MCP endpoint" })),
    )
        .into_response()
}

fn mcp_http_error(status: StatusCode, code: &str, message: &str) -> Response {
    let mut response = (status, Json(json!({ "error": code, "message": message }))).into_response();
    if status == StatusCode::UNAUTHORIZED {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    }
    response
}

fn jsonrpc_result(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        }
    })
}

async fn mcp_handler(State(state): State<McpState>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(reason) = validate_host_origin_headers(&headers) {
        return mcp_http_error(StatusCode::FORBIDDEN, "forbidden", reason);
    }
    let Some(token) = extract_bearer_token(&headers, None, None) else {
        return mcp_http_error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing bearer token",
        );
    };
    if !constant_time_eq(token.as_bytes(), state.token.as_bytes()) {
        return mcp_http_error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "invalid bearer token",
        );
    }

    let value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(error) => {
            return (
                StatusCode::OK,
                Json(jsonrpc_error(
                    Value::Null,
                    -32700,
                    format!("Parse error: {error}"),
                )),
            )
                .into_response();
        }
    };

    match value {
        Value::Array(items) => {
            if items.is_empty() {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(jsonrpc_error(Value::Null, -32600, "Invalid Request")),
                )
                    .into_response();
            }
            let mut responses = Vec::new();
            for item in items {
                if let Some(response) = handle_jsonrpc(&state, item).await {
                    responses.push(response);
                }
            }
            if responses.is_empty() {
                StatusCode::ACCEPTED.into_response()
            } else {
                (StatusCode::OK, Json(Value::Array(responses))).into_response()
            }
        }
        single => match handle_jsonrpc(&state, single).await {
            Some(response) => (StatusCode::OK, Json(response)).into_response(),
            None => StatusCode::ACCEPTED.into_response(),
        },
    }
}

async fn handle_jsonrpc(state: &McpState, request: Value) -> Option<Value> {
    if !request.is_object() {
        return Some(jsonrpc_error(Value::Null, -32600, "Invalid Request"));
    }
    let id = request.get("id").cloned();
    let is_notification = id.is_none();
    let id_value = id.unwrap_or(Value::Null);
    let Some(method) = request.get("method").and_then(Value::as_str) else {
        return Some(jsonrpc_error(id_value, -32600, "Invalid Request"));
    };
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));

    if is_notification {
        // JSON-RPC notifications (including `notifications/initialized`)
        // never receive a response.
        return None;
    }

    match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            let result = json!({
                "protocolVersion": requested,
                "capabilities": {
                    "tools": { "listChanged": false }
                },
                "serverInfo": {
                    "name": "nectarpilot-mcp",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "instructions": "NectarPilot loopback MCP server. Tools mutate local config/state only when explicitly called; np_reset_paths rolls back tracked edits.",
            });
            Some(jsonrpc_result(id_value, result))
        }
        "notifications/initialized" => Some(jsonrpc_result(id_value, json!({}))),
        "ping" => Some(jsonrpc_result(id_value, json!({}))),
        "tools/list" => Some(jsonrpc_result(
            id_value,
            json!({ "tools": tool_definitions() }),
        )),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(jsonrpc_error(
                    id_value,
                    -32602,
                    "Invalid params: tools/call requires a tool name",
                ));
            };
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match call_tool(state, name, &arguments).await {
                Ok(result) => Some(jsonrpc_result(id_value, tool_success(result))),
                Err(ToolError::UnknownTool(message)) => {
                    Some(jsonrpc_error(id_value, -32602, message))
                }
                Err(ToolError::Failed(message)) => {
                    Some(jsonrpc_result(id_value, tool_failure(message)))
                }
            }
        }
        other => Some(jsonrpc_error(
            id_value,
            -32601,
            format!("Method not found: {other}"),
        )),
    }
}

enum ToolError {
    UnknownTool(String),
    Failed(String),
}

fn tool_success(value: Value) -> Value {
    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "null".to_owned());
    json!({
        "content": [ { "type": "text", "text": text } ],
        "structuredContent": value,
        "isError": false,
    })
}

fn tool_failure(message: impl Into<String>) -> Value {
    json!({
        "content": [ { "type": "text", "text": message.into() } ],
        "isError": true,
    })
}

fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "np_get_state",
            "description": "Read reactive NectarPilot state. Pass a dot/bracket path (for example `settings.capture.dry_run`) or omit it for a redacted full snapshot plus engine status.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Optional reactive store path." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "np_set_path",
            "description": "Set a reactive config/state path, recording the prior value so np_reset_paths can roll it back. Protected remote/safety/relay.allow_lan/secret paths are refused.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Reactive store path (root must be one of settings, state, accounts, planters, statistics, analytics, pathtest)." },
                    "value": { "description": "JSON value to write." },
                    "valueJson": { "type": "string", "description": "Optional JSON-encoded value string." }
                },
                "required": ["path"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "np_reset_paths",
            "description": "Roll back every path edited by np_set_path in this MCP session (reverse order).",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "np_validate_config",
            "description": "Validate the current configuration or a supplied YAML/JSON configuration document.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "yaml": { "type": "string", "description": "YAML configuration text." },
                    "config": { "type": "object", "description": "JSON configuration object." },
                    "path": { "type": "string", "description": "Path to a YAML configuration file." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "np_plan_planters",
            "description": "Run the deterministic Planter Studio solver and return the schedule.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "horizonMinutes": { "type": "integer", "minimum": 1, "maximum": 10080 },
                    "config": { "type": "object", "description": "Optional PlanterStudioConfig override." },
                    "runtime": { "type": "object", "description": "Optional PlanterRuntimeState override." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "np_run_simulation",
            "description": "Run dry-run automation engine ticks over the synthetic demo scene and return the run summary and snapshot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticks": { "type": "integer", "minimum": 1, "maximum": 500 },
                    "tickIntervalMs": { "type": "integer", "minimum": 0, "maximum": 5000 }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "np_list_patterns",
            "description": "List available gather patterns (bundled clean-room Lua patterns plus any loaded patterns).",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
    ]
}

async fn call_tool(state: &McpState, name: &str, arguments: &Value) -> Result<Value, ToolError> {
    if !arguments.is_object() && !arguments.is_null() {
        return Err(ToolError::Failed(
            "tool arguments must be a JSON object".to_owned(),
        ));
    }
    match name {
        "np_get_state" => tool_get_state(state, arguments).await,
        "np_set_path" => tool_set_path(state, arguments),
        "np_reset_paths" => tool_reset_paths(state),
        "np_validate_config" => tool_validate_config(state, arguments),
        "np_plan_planters" => tool_plan_planters(state, arguments),
        "np_run_simulation" => tool_run_simulation(state, arguments).await,
        "np_list_patterns" => tool_list_patterns(state),
        other => Err(ToolError::UnknownTool(format!("Unknown tool: {other}"))),
    }
}

fn path_has_secret_segment(path: &str) -> bool {
    path.split(['.', '[', ']'])
        .map(|segment| segment.trim().trim_matches(|ch| ch == '"' || ch == '\''))
        .filter(|segment| !segment.is_empty())
        .any(is_secret_key)
}

async fn tool_get_state(state: &McpState, arguments: &Value) -> Result<Value, ToolError> {
    let counter = state.app.store.counter();
    let engine_snapshot = state.app.lock_engine().snapshot();
    let engine_value = serde_json::to_value(&engine_snapshot)
        .map_err(|error| ToolError::Failed(error.to_string()))?;
    if let Some(path) = arguments.get("path").and_then(Value::as_str) {
        let existing = state.app.store.get_path(path);
        let exists = existing.is_some();
        let mut value = existing.unwrap_or(Value::Null);
        if exists {
            if path_has_secret_segment(path) {
                value = json!("[REDACTED]");
            } else {
                redact_secrets(&mut value);
            }
        }
        Ok(json!({
            "path": path,
            "exists": exists,
            "value": value,
            "counter": counter,
            "engine": engine_value,
        }))
    } else {
        let mut roots = Value::Object(state.app.store.snapshot_all());
        redact_secrets(&mut roots);
        Ok(json!({
            "counter": counter,
            "roots": roots,
            "engine": engine_value,
        }))
    }
}

fn tool_set_path(state: &McpState, arguments: &Value) -> Result<Value, ToolError> {
    let path = arguments
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| ToolError::Failed("np_set_path requires a non-empty `path`".to_owned()))?;
    if is_remote_patch_blocked(path) {
        return Err(ToolError::Failed(format!(
            "refusing to modify protected path {path:?} (remote/safety/relay.allow_lan/secret fields are blocked)"
        )));
    }
    let value = if let Some(value) = arguments.get("value") {
        value.clone()
    } else if let Some(raw) = arguments
        .get("valueJson")
        .or_else(|| arguments.get("value_json"))
        .and_then(Value::as_str)
    {
        serde_json::from_str::<Value>(raw)
            .map_err(|error| ToolError::Failed(format!("invalid valueJson: {error}")))?
    } else if let Some(value) = arguments.get("value_json") {
        value.clone()
    } else {
        return Err(ToolError::Failed(
            "np_set_path requires `value` or `valueJson`".to_owned(),
        ));
    };
    let previous = state.app.store.get_path(path);
    let change = state
        .app
        .store
        .set_path(path, value.clone())
        .map_err(|error| ToolError::Failed(error.to_string()))?;
    {
        let mut edits = lock_or_recover(&state.runtime.edits);
        edits.push(TrackedEdit {
            path: path.to_owned(),
            previous: previous.clone(),
        });
    }
    Ok(json!({
        "ok": true,
        "path": path,
        "previous": previous,
        "value": value,
        "id": change.id,
    }))
}

fn tool_reset_paths(state: &McpState) -> Result<Value, ToolError> {
    let edits: Vec<TrackedEdit> = {
        let mut guard = lock_or_recover(&state.runtime.edits);
        std::mem::take(&mut *guard)
    };
    let mut restored = Vec::new();
    let mut errors = Vec::new();
    for edit in edits.into_iter().rev() {
        let change = PathChange {
            path: edit.path.clone(),
            op: PathOpKind::Set,
            value: None,
            previous: edit.previous.clone(),
            id: 0,
            client_id: None,
        };
        match state.app.store.rollback(&change) {
            Ok(()) => restored.push(edit.path),
            Err(error) => errors.push(format!("{}: {error}", edit.path)),
        }
    }
    if !errors.is_empty() {
        return Err(ToolError::Failed(format!(
            "reset partially failed: {}",
            errors.join("; ")
        )));
    }
    Ok(json!({
        "reset": restored.len(),
        "paths": restored,
    }))
}

fn config_validation_result(source: &str, outcome: Result<AppConfig, String>) -> Value {
    match outcome {
        Ok(config) => match config.validate() {
            Ok(()) => json!({
                "valid": true,
                "source": source,
                "errors": [],
                "summary": config.summary(),
            }),
            Err(error) => json!({
                "valid": false,
                "source": source,
                "errors": [error.to_string()],
            }),
        },
        Err(error) => json!({
            "valid": false,
            "source": source,
            "errors": [error],
        }),
    }
}

fn tool_validate_config(state: &McpState, arguments: &Value) -> Result<Value, ToolError> {
    if let Some(yaml) = arguments
        .get("yaml")
        .or_else(|| arguments.get("configYaml"))
        .or_else(|| arguments.get("config_yaml"))
        .and_then(Value::as_str)
    {
        let outcome = AppConfig::from_yaml_str(yaml).map_err(|error| error.to_string());
        return Ok(config_validation_result("yaml", outcome));
    }
    if let Some(config_value) = arguments.get("config") {
        let outcome = serde_json::from_value::<AppConfig>(config_value.clone())
            .map_err(|error| format!("invalid config JSON: {error}"));
        return Ok(config_validation_result("json", outcome));
    }
    if let Some(path) = arguments
        .get("path")
        .and_then(Value::as_str)
        .filter(|path| !path.trim().is_empty())
    {
        let outcome = AppConfig::load(Path::new(path)).map_err(|error| error.to_string());
        return Ok(config_validation_result("file", outcome));
    }
    let config = state.app.config_snapshot();
    Ok(config_validation_result("current", Ok(config)))
}

fn tool_plan_planters(state: &McpState, arguments: &Value) -> Result<Value, ToolError> {
    let config = state.app.config_snapshot();
    let studio = if let Some(value) = arguments.get("config") {
        if value.is_null() {
            planter_config_to_studio(&config.planters)
        } else {
            serde_json::from_value::<PlanterStudioConfig>(value.clone()).map_err(|error| {
                ToolError::Failed(format!("invalid planter studio config: {error}"))
            })?
        }
    } else {
        planter_config_to_studio(&config.planters)
    };
    let runtime = if let Some(value) = arguments.get("runtime") {
        if value.is_null() {
            PlanterRuntimeState::default()
        } else {
            serde_json::from_value::<PlanterRuntimeState>(value.clone())
                .map_err(|error| ToolError::Failed(format!("invalid planter runtime: {error}")))?
        }
    } else {
        state
            .app
            .store
            .get_path("planters.runtime")
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default()
    };
    let horizon = arguments
        .get("horizonMinutes")
        .or_else(|| arguments.get("horizon_minutes"))
        .or_else(|| arguments.get("horizon"))
        .and_then(Value::as_u64)
        .map(|value| value as u32)
        .unwrap_or(config.planters.horizon_minutes);
    let schedule = PlanterSolver::solve(&studio, &runtime, horizon)
        .map_err(|error| ToolError::Failed(error.to_string()))?;
    serde_json::to_value(schedule).map_err(|error| ToolError::Failed(error.to_string()))
}

async fn tool_run_simulation(state: &McpState, arguments: &Value) -> Result<Value, ToolError> {
    let ticks = arguments
        .get("ticks")
        .and_then(Value::as_u64)
        .unwrap_or(5)
        .clamp(1, 500) as u32;
    let interval_ms = arguments
        .get("tickIntervalMs")
        .or_else(|| arguments.get("tick_interval_ms"))
        .and_then(Value::as_u64)
        .unwrap_or(25)
        .min(5_000);
    let mut engine = state.app.lock_engine();
    if !engine.context().dry_run {
        return Err(ToolError::Failed(
            "np_run_simulation requires dry-run mode; live input is refused".to_owned(),
        ));
    }
    if engine.state() == EngineState::Stopped {
        engine.reset_kill_switch();
        engine
            .start()
            .map_err(|error| ToolError::Failed(error.to_string()))?;
    }
    let summary = engine
        .run_ticks(ticks, Duration::from_millis(interval_ms))
        .map_err(|error| ToolError::Failed(error.to_string()))?;
    let snapshot = engine.snapshot();
    drop(engine);
    state.app.broadcast_engine_snapshot(&snapshot);
    Ok(json!({
        "summary": summary,
        "snapshot": snapshot,
    }))
}

fn tool_list_patterns(state: &McpState) -> Result<Value, ToolError> {
    let library = lock_or_recover(&state.app.patterns);
    let patterns: Vec<Value> = library
        .list()
        .into_iter()
        .map(|entry| {
            json!({
                "id": entry.id,
                "name": entry.name,
                "kind": entry.kind,
                "metadata": entry.metadata,
            })
        })
        .collect();
    Ok(json!({
        "patterns": patterns,
        "count": patterns.len(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_definitions_expose_all_seven_tools() {
        let tools = tool_definitions();
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|tool| tool.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(
            names,
            vec![
                "np_get_state",
                "np_set_path",
                "np_reset_paths",
                "np_validate_config",
                "np_plan_planters",
                "np_run_simulation",
                "np_list_patterns",
            ]
        );
        for tool in &tools {
            assert!(tool.get("description").and_then(Value::as_str).is_some());
            assert!(tool
                .get("inputSchema")
                .map(Value::is_object)
                .unwrap_or(false));
        }
    }

    #[test]
    fn env_opt_in_requires_truthy_value_and_generates_token() {
        // This test owns the MCP env vars; keep it self-contained.
        let old_enable = std::env::var(MCP_ENABLE_ENV).ok();
        let old_addr = std::env::var(MCP_ADDR_ENV).ok();
        let old_token = std::env::var(MCP_TOKEN_ENV).ok();
        let old_port = std::env::var(MCP_PORT_ENV).ok();

        std::env::remove_var(MCP_ADDR_ENV);
        std::env::remove_var(MCP_TOKEN_ENV);
        std::env::remove_var(MCP_PORT_ENV);
        std::env::remove_var(MCP_ENABLE_ENV);
        assert!(mcp_config_from_env().is_none());

        std::env::set_var(MCP_ENABLE_ENV, "0");
        assert!(mcp_config_from_env().is_none());

        std::env::set_var(MCP_ENABLE_ENV, "1");
        let config = mcp_config_from_env().expect("opt-in should produce config");
        assert!(config.bind_addr.is_loopback());
        assert_eq!(config.port, DEFAULT_MCP_PORT);
        assert_eq!(config.token.len(), 64);

        std::env::set_var(MCP_ADDR_ENV, "127.0.0.1:40000");
        std::env::set_var(MCP_TOKEN_ENV, "explicit-token");
        let config = mcp_config_from_env().unwrap();
        assert_eq!(config.port, 40_000);
        assert_eq!(config.token, "explicit-token");

        match old_enable {
            Some(value) => std::env::set_var(MCP_ENABLE_ENV, value),
            None => std::env::remove_var(MCP_ENABLE_ENV),
        }
        match old_addr {
            Some(value) => std::env::set_var(MCP_ADDR_ENV, value),
            None => std::env::remove_var(MCP_ADDR_ENV),
        }
        match old_token {
            Some(value) => std::env::set_var(MCP_TOKEN_ENV, value),
            None => std::env::remove_var(MCP_TOKEN_ENV),
        }
        match old_port {
            Some(value) => std::env::set_var(MCP_PORT_ENV, value),
            None => std::env::remove_var(MCP_PORT_ENV),
        }
    }
}
