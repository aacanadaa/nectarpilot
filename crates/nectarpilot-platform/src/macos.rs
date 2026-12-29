//! Documented macOS stubs.
//!
//! Native macOS support is intentionally not compiled in this scaffold. Every
//! stub returns [`PlatformError::Unsupported`] with guidance describing the
//! documented APIs required for a future implementation:
//!
//! - **Capture:** ScreenCaptureKit (`SCShareableContent` /
//!   `SCStream` / `SCScreenshotManager`, macOS 12.3+) gated by the Screen
//!   Recording permission (`CGPreflightScreenCaptureAccess` /
//!   `CGRequestScreenCaptureAccess`). No private APIs.
//! - **Input:** `CGEvent` posting (`CGEventCreateMouseEvent` /
//!   `CGEventCreateKeyboardEvent` / `CGEventPost`) gated by Accessibility and
//!   Input Monitoring permissions (`AXIsProcessTrustedWithOptions`,
//!   `IOHIDCheckAccess`), with an explicit `LiveInputUnlock` and kill switch.
//! - **Hotkeys:** `CGEventTap` for global F1/F2/F3/F8 edge detection.
//! - **Credentials:** Keychain Services (`SecItemCopyMatching` / `SecItemAdd`
//!   / `SecItemUpdate` / `SecItemDelete`) — never plaintext files.
//! - **Launcher:** `/Applications/Roblox.app` via `open -a` / NSWorkspace.

use crate::error::PlatformError;
use crate::traits::{
    CredentialStore, GameWindowInfo, GlobalHotkeyGuard, HotkeyEvent, LiveInputUnlock,
    ProcessLauncher, RobloxJoinTarget, WindowLocator,
};
use crate::{CaptureBackend, InputBackend, MouseButton};
use nectarpilot_vision::RgbFrame;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const CAPTURE_GUIDANCE: &str = "macOS capture requires ScreenCaptureKit (SCShareableContent/SCStream/SCScreenshotManager) with Screen Recording permission (CGRequestScreenCaptureAccess); not implemented in this build";

const INPUT_GUIDANCE: &str = "macOS input requires CGEvent injection (CGEventPost) with Accessibility and Input Monitoring permissions (AXIsProcessTrustedWithOptions / IOHIDCheckAccess); not implemented in this build";

const HOTKEY_GUIDANCE: &str = "macOS global hotkeys require a CGEventTap for F1/F2/F3/F8 with Accessibility permission (AXIsProcessTrustedWithOptions); not implemented in this build";

const CREDENTIALS_GUIDANCE: &str = "macOS credential storage requires Keychain Services (SecItemCopyMatching/SecItemAdd/SecItemUpdate/SecItemDelete); not implemented in this build";

const LAUNCH_GUIDANCE: &str = "macOS Roblox launching requires /Applications/Roblox.app via NSWorkspace/open with a validated roblox:// or https://www.roblox.com link; not implemented in this build";

const LAUNCH_COMMAND_GUIDANCE: &str = "macOS has no HKCR launch command registry; inspect /Applications/Roblox.app/Contents/Info.plist for the roblox-player URL scheme instead; not implemented in this build";

/// macOS window locator stub (would use CGWindowListCopyWindowInfo + AXUIElement).
#[derive(Debug, Clone, Copy, Default)]
pub struct MacOsWindowLocator;

impl MacOsWindowLocator {
    pub fn new() -> Self {
        Self
    }
}

impl WindowLocator for MacOsWindowLocator {
    fn find_game_windows(&self) -> Result<Vec<GameWindowInfo>, PlatformError> {
        Err(PlatformError::Unsupported(
            "macOS window discovery requires CGWindowListCopyWindowInfo and Accessibility (AXUIElement) for /Applications/Roblox.app; not implemented in this build".to_owned(),
        ))
    }

    fn rebind_window(&self, _previous: &GameWindowInfo) -> Result<GameWindowInfo, PlatformError> {
        Err(PlatformError::Unsupported(
            "macOS window rebinding requires CGWindowListCopyWindowInfo; not implemented in this build".to_owned(),
        ))
    }
}

/// macOS capture stub (ScreenCaptureKit).
#[derive(Debug, Clone, Copy, Default)]
pub struct MacOsCaptureBackend;

impl MacOsCaptureBackend {
    pub fn new() -> Self {
        Self
    }
}

impl CaptureBackend for MacOsCaptureBackend {
    fn name(&self) -> &'static str {
        "macos-stub"
    }

    fn capture(&mut self) -> Result<RgbFrame, PlatformError> {
        Err(PlatformError::Unsupported(CAPTURE_GUIDANCE.to_owned()))
    }
}

/// macOS input stub (CGEvent).
#[derive(Debug)]
pub struct MacOsInputBackend {
    _unlock: LiveInputUnlock,
    kill_switch: Arc<AtomicBool>,
    max_actions_per_minute: u32,
}

impl MacOsInputBackend {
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

impl InputBackend for MacOsInputBackend {
    fn name(&self) -> &'static str {
        "macos-stub"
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

/// macOS hotkey stub (CGEventTap).
#[derive(Debug)]
pub struct MacOsHotkeyGuard {
    kill_switch: Arc<AtomicBool>,
}

impl MacOsHotkeyGuard {
    pub fn new() -> Result<Self, PlatformError> {
        Err(PlatformError::Unsupported(HOTKEY_GUIDANCE.to_owned()))
    }

    pub fn kill_switch_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.kill_switch)
    }
}

impl GlobalHotkeyGuard for MacOsHotkeyGuard {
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

/// macOS credential store stub (Keychain Services).
#[derive(Debug, Clone, Copy, Default)]
pub struct MacOsCredentialStore;

impl MacOsCredentialStore {
    pub fn new() -> Result<Self, PlatformError> {
        Err(PlatformError::Unsupported(CREDENTIALS_GUIDANCE.to_owned()))
    }
}

impl CredentialStore for MacOsCredentialStore {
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

/// macOS launcher stub. Pure-Rust URI parsing still works; launch/registry
/// inspection returns `Unsupported`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MacOsProcessLauncher;

impl MacOsProcessLauncher {
    pub fn new() -> Self {
        Self
    }
}

impl ProcessLauncher for MacOsProcessLauncher {
    fn parse_private_server_uri(&self, uri: &str) -> Result<RobloxJoinTarget, PlatformError> {
        crate::traits::parse_roblox_join_uri(uri)
    }

    fn read_launch_command(&self) -> Result<String, PlatformError> {
        Err(PlatformError::Unsupported(
            LAUNCH_COMMAND_GUIDANCE.to_owned(),
        ))
    }

    fn launch_uri(&self, _uri: &str) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported(LAUNCH_GUIDANCE.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_stubs_return_unsupported_with_guidance() {
        let mut capture = MacOsCaptureBackend::new();
        let err = capture.capture().unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, PlatformError::Unsupported(_)));
        assert!(msg.contains("ScreenCaptureKit"), "{msg}");

        let locator = MacOsWindowLocator::new();
        assert!(matches!(
            locator.find_game_windows(),
            Err(PlatformError::Unsupported(_))
        ));

        let mut input = MacOsInputBackend::new(
            LiveInputUnlock::acknowledge_live_input(),
            Arc::new(AtomicBool::new(false)),
            60,
        );
        let err = input.key_down("w").unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, PlatformError::Unsupported(_)));
        assert!(msg.contains("CGEvent"), "{msg}");

        // Kill switch takes precedence over the unsupported error.
        let mut input = MacOsInputBackend::new(
            LiveInputUnlock::acknowledge_live_input(),
            Arc::new(AtomicBool::new(true)),
            60,
        );
        assert_eq!(
            input.click(MouseButton::Left).unwrap_err(),
            PlatformError::Input("kill switch active".to_owned())
        );

        assert!(matches!(
            MacOsHotkeyGuard::new(),
            Err(PlatformError::Unsupported(_))
        ));
        assert!(matches!(
            MacOsCredentialStore::new(),
            Err(PlatformError::Unsupported(_))
        ));
        let launcher = MacOsProcessLauncher::new();
        assert!(launcher
            .parse_private_server_uri("https://www.roblox.com/games/1818?privateServerLinkCode=abc")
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
