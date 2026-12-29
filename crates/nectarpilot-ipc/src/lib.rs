//! Loopback HTTP/WebSocket IPC server, reactive path sync, approval-gated
//! remote view/control, Profile Studio live link, and opt-in MCP server.
//!
//! Security posture:
//! - Every listener (IPC and MCP) refuses non-loopback bind addresses.
//! - A 256-bit `OsRng` bearer token is required on all API/WS endpoints.
//! - Strict `Host` / `Origin` validation allows only loopback and Tauri local
//!   origins; non-local origins receive `403 Forbidden`.
//! - Static UI responses carry a strict `Content-Security-Policy`.
//! - Remote view/control is disabled by default, requires per-session host
//!   approval, enforces `view` vs `control` scopes, blocks protected paths,
//!   and writes an append-only audit log.
//! - The MCP server is opt-in via `NECTARPILOT_MCP=1`.

pub mod error;
pub mod mcp;
pub mod remote;
pub mod rpc;
pub mod security;
pub mod server;
pub mod studio_link;

pub use error::{IpcError, IpcResult};
pub use mcp::{
    mcp_config_from_env, start_mcp_server, McpServerConfig, McpServerHandle, MCP_ADDR_ENV,
    MCP_ENABLE_ENV, MCP_PORT_ENV, MCP_TOKEN_ENV,
};
pub use remote::{
    is_read_only_rpc, RemoteAuditEntry, RemoteManager, RemotePermission, RemoteRequest,
    RemoteRequestStatus, RemoteSession,
};
pub use rpc::{dispatch_rpc, RpcError, RpcRequest, RpcResponse};
pub use security::{
    constant_time_eq, extract_bearer_token, format_socket_addr, generate_session_token,
    is_allowed_host, is_allowed_origin, is_remote_patch_blocked, percent_decode, query_param,
    validate_host_origin_headers, validate_loopback_bind, DEFAULT_IPC_PORT, DEFAULT_MCP_PORT,
    SESSION_TOKEN_BYTES, SESSION_TOKEN_HEX_LEN, STATIC_CSP_HEADER,
};
pub use server::{
    new_app_state, start_ipc_server, AppState, IpcAppState, IpcServerConfig, IpcServerHandle,
    LogEntry, WsServerEvent,
};
pub use studio_link::{
    apply_profile_to_state, handle_studio_ws, CameraConfirmPayload, CameraSetYawPayload,
    EngineCapsPayload, GatherSessionPayload, GatherStartPayload, HelloOkPayload, HelloPayload,
    LinkEnvelope, LinkKind, ProfileAppliedPayload, ProfileApplyPayload, ProfileErrorPayload,
    StudioCloseAckPayload, StudioClosingPayload, StudioLinkState, LINK_ENGINE_CAPS,
    LINK_PROTOCOL_VERSION,
};

/// Crate identity helper retained from the Wave 0 scaffold.
pub fn crate_name() -> &'static str {
    "nectarpilot-ipc"
}
