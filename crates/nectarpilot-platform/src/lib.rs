//! Capture and input abstractions.
//!
//! This scaffold intentionally ships only a safe mock/record backend. Native
//! backends are isolated behind these traits and will be added in later
//! milestones with explicit permission prompts and dry-run support.

pub mod error;
pub mod mock;

pub use error::PlatformError;
pub use mock::{DryRunInput, StaticCapture};

use nectarpilot_vision::RgbFrame;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InputAction {
    MoveTo { x: f32, y: f32 },
    Click(MouseButton),
    KeyDown(String),
    KeyUp(String),
}

pub trait CaptureBackend {
    fn name(&self) -> &'static str;
    fn capture(&mut self) -> Result<RgbFrame, PlatformError>;
}

pub trait InputBackend {
    fn name(&self) -> &'static str;
    fn move_to(&mut self, x: f32, y: f32) -> Result<(), PlatformError>;
    fn click(&mut self, button: MouseButton) -> Result<(), PlatformError>;
    fn key_down(&mut self, key: &str) -> Result<(), PlatformError>;
    fn key_up(&mut self, key: &str) -> Result<(), PlatformError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendStatus {
    pub name: &'static str,
    pub state: &'static str,
    pub notes: &'static str,
}

/// Documents which platform backends are implemented versus planned.
pub fn backend_statuses() -> Vec<BackendStatus> {
    vec![
        BackendStatus {
            name: "mock",
            state: "implemented",
            notes: "deterministic synthetic capture and dry-run input recording",
        },
        BackendStatus {
            name: "windows",
            state: "planned",
            notes: "Windows Graphics Capture/DXGI with PrintWindow fallback; SendInput input layer",
        },
        BackendStatus {
            name: "macos",
            state: "planned",
            notes: "ScreenCaptureKit capture; CGEvent input with accessibility permission flow",
        },
        BackendStatus {
            name: "linux",
            state: "planned",
            notes: "PipeWire/X11 capture; libei/uinput input with portal consent",
        },
    ]
}
