//! Native Windows backends built only on documented OS APIs.
//!
//! - Window discovery: `EnumWindows`, `GetWindowThreadProcessId`,
//!   `QueryFullProcessImageNameW` (metadata only; no memory reads).
//! - Capture: GDI `PrintWindow` / `BitBlt` with a DXGI Desktop Duplication
//!   probe/capture and a clean `WindowWgc` probe that demotes through
//!   [`crate::CaptureModeSelector`].
//! - Input: `SendInput` with hardware scan codes and `GetCursorPos`
//!   verification, guarded by [`crate::LiveInputUnlock`] and a shared
//!   kill-switch flag.
//! - Hotkeys: background thread polling `GetAsyncKeyState` for F1/F2/F3/F8.
//! - Credentials: Windows Credential Manager (`Cred*W`) under `NectarPilot/`.
//! - Launching: read-only `HKCR\roblox-player\shell\open\command` query and
//!   explicit `ShellExecuteW` for validated Roblox links only.

pub mod capture;
pub mod credentials;
pub mod hotkey;
pub mod input;
pub mod window;

pub use capture::WindowsCaptureBackend;
pub use credentials::WindowsCredentialStore;
pub use hotkey::WindowsHotkeyGuard;
pub use input::WindowsInputBackend;
pub use window::{WindowsProcessLauncher, WindowsWindowLocator};

/// Encode a Rust string as a NUL-terminated UTF-16 buffer for Win32 `W` APIs.
pub(crate) fn to_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// UTF-16 slice until the first NUL (inclusive of neither) into a `String`.
pub(crate) fn from_wide_lossy(buffer: &[u16]) -> String {
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}
