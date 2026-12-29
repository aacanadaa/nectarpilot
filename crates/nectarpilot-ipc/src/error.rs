//! Error types shared by the loopback IPC server, remote control manager,
//! Profile Studio live link, and opt-in MCP server.

use std::net::IpAddr;

use thiserror::Error;

/// Errors produced by `nectarpilot-ipc`.
#[derive(Debug, Error)]
pub enum IpcError {
    /// A bind address that is not loopback (`127.0.0.0/8` or `::1`) was
    /// refused. Both the IPC server and the MCP server always reject these.
    #[error("non-loopback bind address refused: {0}")]
    NonLoopbackBind(IpAddr),
    /// Invalid server or request configuration.
    #[error("invalid configuration: {0}")]
    Config(String),
    /// Missing or invalid bearer token.
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    /// Valid authentication but disallowed action/origin/host.
    #[error("forbidden: {0}")]
    Forbidden(String),
    /// A requested resource does not exist.
    #[error("not found: {0}")]
    NotFound(String),
    /// Validation failure on an input payload.
    #[error("validation error: {0}")]
    Validation(String),
    /// Remote control is disabled in configuration.
    #[error("remote control is disabled")]
    RemoteDisabled,
    /// No pending remote request with the given id.
    #[error("remote request not found: {0}")]
    RemoteRequestNotFound(String),
    /// No remote view/control session is currently active.
    #[error("no active remote session")]
    NoActiveRemoteSession,
    /// Generic remote session state error.
    #[error("remote session error: {0}")]
    RemoteSession(String),
    /// RPC-level failure.
    #[error("rpc error: {0}")]
    Rpc(String),
    /// MCP-level failure.
    #[error("mcp error: {0}")]
    Mcp(String),
    /// Core domain error.
    #[error(transparent)]
    Core(#[from] nectarpilot_core::CoreError),
    /// Automation engine error.
    #[error(transparent)]
    Engine(#[from] nectarpilot_engine::EngineError),
    /// Script/pattern error.
    #[error(transparent)]
    Script(#[from] nectarpilot_script::ScriptError),
    /// Platform backend error.
    #[error(transparent)]
    Platform(#[from] nectarpilot_platform::PlatformError),
    /// Relay policy error.
    #[error(transparent)]
    Relay(#[from] nectarpilot_relay::RelayError),
    /// JSON (de)serialization error.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    /// YAML (de)serialization error.
    #[error(transparent)]
    Yaml(#[from] serde_yaml::Error),
    /// Filesystem / transport I/O error.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl IpcError {
    /// Stable machine-readable error code used by RPC/MCP error bodies.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NonLoopbackBind(_) => "non_loopback_bind",
            Self::Config(_) => "invalid_config",
            Self::Unauthorized(_) => "unauthorized",
            Self::Forbidden(_) => "forbidden",
            Self::NotFound(_) => "not_found",
            Self::Validation(_) => "validation_error",
            Self::RemoteDisabled => "remote_disabled",
            Self::RemoteRequestNotFound(_) => "remote_request_not_found",
            Self::NoActiveRemoteSession => "no_active_remote_session",
            Self::RemoteSession(_) => "remote_session_error",
            Self::Rpc(_) => "rpc_error",
            Self::Mcp(_) => "mcp_error",
            Self::Core(_) | Self::Engine(_) => "domain_error",
            Self::Script(_) => "script_error",
            Self::Platform(_) => "platform_error",
            Self::Relay(_) => "relay_error",
            Self::Json(_) | Self::Yaml(_) => "serialization_error",
            Self::Io(_) => "io_error",
        }
    }
}

/// Convenience result alias for the crate.
pub type IpcResult<T> = Result<T, IpcError>;
