use thiserror::Error;

/// Errors returned by capture, input, window, hotkey, credential and launcher
/// backends.
///
/// The first three variants are the M0 contract and keep their original display
/// strings. New variants describe native backend failures without panicking.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum PlatformError {
    #[error("capture failed: {0}")]
    Capture(String),
    #[error("input failed: {0}")]
    Input(String),
    #[error("backend {0} is planned but not implemented in this scaffold")]
    NotImplemented(&'static str),
    #[error("unsupported on this platform: {0}")]
    Unsupported(String),
    #[error("window not found: {0}")]
    WindowNotFound(String),
    #[error("hotkey error: {0}")]
    Hotkey(String),
    #[error("credential store error: {0}")]
    Credentials(String),
    #[error("process launch error: {0}")]
    Launch(String),
    #[error("invalid Roblox join link: {0}")]
    InvalidJoinUri(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
}
