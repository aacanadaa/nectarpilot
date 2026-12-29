//! Platform abstraction crate for NectarPilot.
//!
//! The M0 mock backends (`StaticCapture`, `DryRunInput`) remain the safe
//! defaults for dry runs and CI. Native Windows backends (capture, input,
//! global hotkeys, credential vault, window discovery and launching) live in
//! [`windows`] behind `#[cfg(windows)]`; macOS and Linux ship documented
//! stubs that return [`PlatformError::Unsupported`] with guidance on
//! ScreenCaptureKit/CGEvent and PipeWire/X11/libei/Sober.
//!
//! Safety invariants:
//! - Live OS input requires an explicit [`LiveInputUnlock`] token **and** a
//!   shared kill-switch flag; every live action re-checks the kill switch.
//! - Capture mode selection uses [`CaptureModeSelector`] to demote cleanly on
//!   consecutive failures and recover after a cooldown.
//! - Credentials go to the OS vault (Windows Credential Manager), never to
//!   plaintext files.

pub mod error;
pub mod linux;
pub mod macos;
pub mod mock;
pub mod traits;

#[cfg(windows)]
pub mod windows;

pub use error::PlatformError;
pub use mock::{
    DryRunInput, MockHotkeyGuard, MockProcessLauncher, MockWindowLocator, StaticCapture,
};
pub use traits::{
    crop_rgb_frame, parse_roblox_join_uri, select_rebind_candidate, CaptureDemotion, CaptureMode,
    CaptureModeSelector, CredentialStore, FpsPacer, GameWindowInfo, GlobalHotkeyGuard, HotkeyEvent,
    InMemoryCredentialStore, LiveInputUnlock, PixelRect, ProcessLauncher, RobloxJoinTarget,
    RoiRect, WindowLocator,
};

pub use linux::{
    LinuxCaptureBackend, LinuxCredentialStore, LinuxHotkeyGuard, LinuxInputBackend,
    LinuxProcessLauncher, LinuxWindowLocator,
};
pub use macos::{
    MacOsCaptureBackend, MacOsCredentialStore, MacOsHotkeyGuard, MacOsInputBackend,
    MacOsProcessLauncher, MacOsWindowLocator,
};

#[cfg(windows)]
pub use windows::{
    WindowsCaptureBackend, WindowsCredentialStore, WindowsHotkeyGuard, WindowsInputBackend,
    WindowsProcessLauncher, WindowsWindowLocator,
};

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

/// Documents which platform backends are implemented, stubbed, or only
/// available on a specific target OS.
pub fn backend_statuses() -> Vec<BackendStatus> {
    let windows_state = if cfg!(windows) {
        "implemented"
    } else {
        "planned"
    };
    let windows_notes = if cfg!(windows) {
        "native GDI BitBlt/PrintWindow + DXGI duplication probe, SendInput, GetAsyncKeyState hotkeys, Credential Manager vault"
    } else {
        "available on Windows builds: GDI/DXGI capture, SendInput input, Credential Manager vault"
    };
    vec![
        BackendStatus {
            name: "mock",
            state: "implemented",
            notes: "deterministic synthetic capture, dry-run input recording, mock window/hotkey/launcher",
        },
        BackendStatus {
            name: "windows",
            state: windows_state,
            notes: windows_notes,
        },
        BackendStatus {
            name: "macos",
            state: "stub",
            notes: "stub: ScreenCaptureKit capture and CGEvent input with Accessibility permissions planned",
        },
        BackendStatus {
            name: "linux",
            state: "stub",
            notes: "stub: PipeWire portal/X11 capture, libei/XTest input and Sober window targeting planned",
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_statuses_report_expected_states() {
        let statuses = backend_statuses();
        let find = |name: &str| statuses.iter().find(|s| s.name == name).unwrap();
        assert_eq!(find("mock").state, "implemented");
        if cfg!(windows) {
            assert_eq!(find("windows").state, "implemented");
        } else {
            assert_ne!(find("windows").state, "implemented");
        }
        assert_eq!(find("macos").state, "stub");
        assert_eq!(find("linux").state, "stub");
        assert_eq!(statuses.len(), 4);
    }
}
