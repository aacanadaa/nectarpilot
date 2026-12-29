//! Documented Linux stubs.
//!
//! Native Linux support is intentionally not compiled in this scaffold. Every
//! stub returns [`PlatformError::Unsupported`] with guidance describing the
//! documented APIs required for a future implementation:
//!
//! - **Capture:** PipeWire portal (`org.freedesktop.portal.ScreenCast` +
//!   `xdg-desktop-portal` restore tokens) on Wayland, or X11 `XShm` /
//!   `XComposite` on X11 sessions. Target the Roblox client window of Sober
//!   (`org.vinegarhq.Sober`, an Android-based Roblox client) when present.
//! - **Input:** `libei` (EIS) or XTest on X11, with `uinput` only when the
//!   user explicitly grants `/dev/uinput` access; portal consent where needed.
//! - **Hotkeys:** XInput2 raw key events on X11 or an EIS/libei seat; no
//!   compositor scripting or host-bridge escape hatches.
//! - **Credentials:** Secret Service / libsecret (`org.freedesktop.secrets`)
//!   in the user's keyring — never plaintext files.
//! - **Launcher:** Sober Flatpak (`flatpak run org.vinegarhq.Sober`) with a
//!   validated `roblox://` or `https://www.roblox.com` join link.

use crate::error::PlatformError;
use crate::traits::{
    CredentialStore, GameWindowInfo, GlobalHotkeyGuard, HotkeyEvent, LiveInputUnlock,
    ProcessLauncher, RobloxJoinTarget, WindowLocator,
};
use crate::{CaptureBackend, InputBackend, MouseButton};
use nectarpilot_vision::RgbFrame;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const CAPTURE_GUIDANCE: &str = "Linux capture requires PipeWire portal (org.freedesktop.portal.ScreenCast) on Wayland or X11 XShm/XComposite, targeting the Sober (org.vinegarhq.Sober) Roblox client window; not implemented in this build";

const INPUT_GUIDANCE: &str = "Linux input requires libei (EIS) or XTest on X11, or /dev/uinput when explicitly granted by the user; not implemented in this build";

const HOTKEY_GUIDANCE: &str = "Linux global hotkeys require XInput2 raw key events (X11) or an EIS/libei seat; not implemented in this build";

const CREDENTIALS_GUIDANCE: &str = "Linux credential storage requires Secret Service / libsecret (org.freedesktop.secrets); not implemented in this build";

const WINDOW_GUIDANCE: &str = "Linux window discovery requires X11 EWMH (_NET_CLIENT_LIST) or the Wayland xdg-desktop-portal window list to find the Sober (org.vinegarhq.Sober) Roblox window; not implemented in this build";

const LAUNCH_GUIDANCE: &str = "Linux Roblox launching requires Sober (flatpak run org.vinegarhq.Sober) with a validated roblox:// or https://www.roblox.com link; not implemented in this build";

/// Linux window locator stub (X11 EWMH / portal window list / Sober).
#[derive(Debug, Clone, Copy, Default)]
pub struct LinuxWindowLocator;

impl LinuxWindowLocator {
    pub fn new() -> Self {
        Self
    }
}

impl WindowLocator for LinuxWindowLocator {
    fn find_game_windows(&self) -> Result<Vec<GameWindowInfo>, PlatformError> {
        Err(PlatformError::Unsupported(WINDOW_GUIDANCE.to_owned()))
    }

    fn rebind_window(&self, _previous: &GameWindowInfo) -> Result<GameWindowInfo, PlatformError> {
        Err(PlatformError::Unsupported(WINDOW_GUIDANCE.to_owned()))
    }
}

/// Linux capture stub (PipeWire portal / X11 XShm / XComposite).
#[derive(Debug, Clone, Copy, Default)]
pub struct LinuxCaptureBackend;

impl LinuxCaptureBackend {
    pub fn new() -> Self {
        Self
    }
}

impl CaptureBackend for LinuxCaptureBackend {
    fn name(&self) -> &'static str {
        "linux-stub"
    }

    fn capture(&mut self) -> Result<RgbFrame, PlatformError> {
        Err(PlatformError::Unsupported(CAPTURE_GUIDANCE.to_owned()))
    }
}

/// Linux input stub (libei / XTest / uinput).
#[derive(Debug)]
pub struct LinuxInputBackend {
    _unlock: LiveInputUnlock,
    kill_switch: Arc<AtomicBool>,
    max_actions_per_minute: u32,
}

impl LinuxInputBackend {
    pub fn new(
        unlock: LiveInputUnlock,
        kill_switch: Arc<AtomicBool>,
        max_actions_per_minute: u32,
    ) -> Self {
        Self {
            _unlock: unlock,
            kill_switch,
            max_actions_per_minute,
        }
    }

    pub fn kill_switch_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.kill_switch)
    }

    pub fn max_actions_per_minute(&self) -> u32 {
        self.max_actions_per_minute
    }

    fn refuse(&self) -> PlatformError {
        if self.kill_switch.load(Ordering::SeqCst) {
            PlatformError::Input("kill switch active".to_owned())
        } else {
            PlatformError::Unsupported(INPUT_GUIDANCE.to_owned())
        }
    }
}

impl InputBackend for LinuxInputBackend {
    fn name(&self) -> &'static str {
        "linux-stub"
    }

    fn move_to(&mut self, _x: f32, _y: f32) -> Result<(), PlatformError> {
        Err(self.refuse())
    }

    fn click(&mut self, _button: MouseButton) -> Result<(), PlatformError> {
        Err(self.refuse())
    }

    fn key_down(&mut self, _key: &str) -> Result<(), PlatformError> {
        Err(self.refuse())
    }

    fn key_up(&mut self, _key: &str) -> Result<(), PlatformError> {
        Err(self.refuse())
    }
}

/// Linux hotkey stub (XInput2 / libei).
#[derive(Debug)]
pub struct LinuxHotkeyGuard {
    kill_switch: Arc<AtomicBool>,
}

impl LinuxHotkeyGuard {
    pub fn new() -> Result<Self, PlatformError> {
        Err(PlatformError::Unsupported(HOTKEY_GUIDANCE.to_owned()))
    }

    pub fn kill_switch_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.kill_switch)
    }
}

impl GlobalHotkeyGuard for LinuxHotkeyGuard {
    fn is_kill_switch_triggered(&self) -> bool {
        self.kill_switch.load(Ordering::SeqCst)
    }

    fn reset_kill_switch(&self) {
        self.kill_switch.store(false, Ordering::SeqCst);
    }

    fn poll_events(&self) -> Vec<HotkeyEvent> {
        Vec::new()
    }
}

/// Linux credential store stub (Secret Service / libsecret).
#[derive(Debug, Clone, Copy, Default)]
pub struct LinuxCredentialStore;

impl LinuxCredentialStore {
    pub fn new() -> Result<Self, PlatformError> {
        Err(PlatformError::Unsupported(CREDENTIALS_GUIDANCE.to_owned()))
    }
}

impl CredentialStore for LinuxCredentialStore {
    fn get_secret(&self, _key: &str) -> Result<Option<String>, PlatformError> {
        Err(PlatformError::Unsupported(CREDENTIALS_GUIDANCE.to_owned()))
    }

    fn set_secret(&self, _key: &str, _value: &str) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported(CREDENTIALS_GUIDANCE.to_owned()))
    }

    fn delete_secret(&self, _key: &str) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported(CREDENTIALS_GUIDANCE.to_owned()))
    }
}

/// Linux launcher stub (Sober). Pure-Rust URI parsing still works; launch and
/// registry inspection return `Unsupported`.
#[derive(Debug, Clone, Copy, Default)]
pub struct LinuxProcessLauncher;

impl LinuxProcessLauncher {
    pub fn new() -> Self {
        Self
    }
}

impl ProcessLauncher for LinuxProcessLauncher {
    fn parse_private_server_uri(&self, uri: &str) -> Result<RobloxJoinTarget, PlatformError> {
        crate::traits::parse_roblox_join_uri(uri)
    }

    fn read_launch_command(&self) -> Result<String, PlatformError> {
        Err(PlatformError::Unsupported(LAUNCH_GUIDANCE.to_owned()))
    }

    fn launch_uri(&self, _uri: &str) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported(LAUNCH_GUIDANCE.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_stubs_return_unsupported_with_guidance() {
        let mut capture = LinuxCaptureBackend::new();
        let err = capture.capture().unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, PlatformError::Unsupported(_)));
        assert!(msg.contains("PipeWire") && msg.contains("Sober"), "{msg}");

        let locator = LinuxWindowLocator::new();
        assert!(matches!(
            locator.find_game_windows(),
            Err(PlatformError::Unsupported(_))
        ));

        let mut input = LinuxInputBackend::new(
            LiveInputUnlock::acknowledge_live_input(),
            Arc::new(AtomicBool::new(false)),
            60,
        );
        let err = input.move_to(1.0, 2.0).unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, PlatformError::Unsupported(_)));
        assert!(msg.contains("libei"), "{msg}");

        let mut input = LinuxInputBackend::new(
            LiveInputUnlock::acknowledge_live_input(),
            Arc::new(AtomicBool::new(true)),
            60,
        );
        assert_eq!(
            input.key_up("w").unwrap_err(),
            PlatformError::Input("kill switch active".to_owned())
        );

        assert!(matches!(
            LinuxHotkeyGuard::new(),
            Err(PlatformError::Unsupported(_))
        ));
        assert!(matches!(
            LinuxCredentialStore::new(),
            Err(PlatformError::Unsupported(_))
        ));
        let launcher = LinuxProcessLauncher::new();
        assert!(launcher
            .parse_private_server_uri("roblox://placeId=1818&gameInstanceId=abc")
            .is_ok());
        assert!(matches!(
            launcher.read_launch_command(),
            Err(PlatformError::Unsupported(_))
        ));
        assert!(matches!(
            launcher.launch_uri("https://www.roblox.com/games/1818"),
            Err(PlatformError::Unsupported(_))
        ));
    }
}
