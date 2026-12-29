//! Deterministic mock backends for tests, CI and dry runs.

use crate::error::PlatformError;
use crate::traits::{
    parse_roblox_join_uri, select_rebind_candidate, GameWindowInfo, GlobalHotkeyGuard, HotkeyEvent,
    ProcessLauncher, RobloxJoinTarget, WindowLocator,
};
use crate::{CaptureBackend, InputAction, InputBackend, MouseButton};
use nectarpilot_vision::{demo_scene, RgbFrame};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Capture backend that returns a fixed frame. Useful for tests and dry runs.
#[derive(Debug, Clone)]
pub struct StaticCapture {
    name: &'static str,
    frame: RgbFrame,
}

impl StaticCapture {
    pub fn new(name: &'static str, frame: RgbFrame) -> Self {
        Self { name, frame }
    }

    pub fn demo() -> Self {
        Self::new("mock-demo", demo_scene(0))
    }
}

impl CaptureBackend for StaticCapture {
    fn name(&self) -> &'static str {
        self.name
    }

    fn capture(&mut self) -> Result<RgbFrame, PlatformError> {
        Ok(self.frame.clone())
    }
}

/// Input backend that only records actions. It never touches the OS and is the
/// required backend for dry-run mode and CI tests.
#[derive(Debug, Clone)]
pub struct DryRunInput {
    actions: Vec<InputAction>,
    max_actions: usize,
}

impl Default for DryRunInput {
    fn default() -> Self {
        Self::new(10_000)
    }
}

impl DryRunInput {
    pub fn new(max_actions: usize) -> Self {
        Self {
            actions: Vec::new(),
            max_actions,
        }
    }

    pub fn actions(&self) -> &[InputAction] {
        &self.actions
    }

    pub fn len(&self) -> usize {
        self.actions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }

    pub fn into_actions(self) -> Vec<InputAction> {
        self.actions
    }

    fn record(&mut self, action: InputAction) -> Result<(), PlatformError> {
        if self.actions.len() >= self.max_actions {
            return Err(PlatformError::Input(
                "dry-run action budget exceeded".to_owned(),
            ));
        }
        self.actions.push(action);
        Ok(())
    }
}

impl InputBackend for DryRunInput {
    fn name(&self) -> &'static str {
        "dry-run"
    }

    fn move_to(&mut self, x: f32, y: f32) -> Result<(), PlatformError> {
        self.record(InputAction::MoveTo { x, y })
    }

    fn click(&mut self, button: MouseButton) -> Result<(), PlatformError> {
        self.record(InputAction::Click(button))
    }

    fn key_down(&mut self, key: &str) -> Result<(), PlatformError> {
        self.record(InputAction::KeyDown(key.to_owned()))
    }

    fn key_up(&mut self, key: &str) -> Result<(), PlatformError> {
        self.record(InputAction::KeyUp(key.to_owned()))
    }
}

/// In-memory window locator for engine tests and CLI dry runs.
#[derive(Debug, Clone, Default)]
pub struct MockWindowLocator {
    windows: Vec<GameWindowInfo>,
}

impl MockWindowLocator {
    pub fn new(windows: Vec<GameWindowInfo>) -> Self {
        Self { windows }
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn with_sample_window() -> Self {
        Self::new(vec![Self::sample_window()])
    }

    /// A realistic fake 1280x720 Roblox client window.
    pub fn sample_window() -> GameWindowInfo {
        GameWindowInfo {
            hwnd: 0x00A1_1CE0,
            pid: 4242,
            title: "Roblox".to_owned(),
            width: 1280,
            height: 720,
            x: 100,
            y: 100,
            dpi_scale: 1.0,
            is_minimized: false,
            is_elevated: false,
        }
    }

    pub fn windows(&self) -> &[GameWindowInfo] {
        &self.windows
    }

    pub fn set_windows(&mut self, windows: Vec<GameWindowInfo>) {
        self.windows = windows;
    }
}

impl WindowLocator for MockWindowLocator {
    fn find_game_windows(&self) -> Result<Vec<GameWindowInfo>, PlatformError> {
        Ok(self.windows.clone())
    }

    fn rebind_window(&self, previous: &GameWindowInfo) -> Result<GameWindowInfo, PlatformError> {
        select_rebind_candidate(previous, &self.windows)
    }
}

/// Controllable hotkey guard for tests; clones share kill-switch and event
/// queue state so a test can inject events from the outside.
#[derive(Debug, Clone, Default)]
pub struct MockHotkeyGuard {
    kill_switch: Arc<AtomicBool>,
    events: Arc<Mutex<VecDeque<HotkeyEvent>>>,
}

impl MockHotkeyGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_kill_switch(triggered: bool) -> Self {
        let guard = Self::new();
        guard.kill_switch.store(triggered, Ordering::SeqCst);
        guard
    }

    pub fn kill_switch_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.kill_switch)
    }

    pub fn push_event(&self, event: HotkeyEvent) {
        if let Ok(mut queue) = self.events.lock() {
            queue.push_back(event);
        }
    }

    /// Simulate pressing the F8 kill switch: latches the shared flag and queues
    /// a [`HotkeyEvent::KillSwitch`] event.
    pub fn trigger_kill_switch(&self) {
        self.kill_switch.store(true, Ordering::SeqCst);
        self.push_event(HotkeyEvent::KillSwitch);
    }

    pub fn clear_events(&self) {
        if let Ok(mut queue) = self.events.lock() {
            queue.clear();
        }
    }

    pub fn pending_len(&self) -> usize {
        self.events.lock().map(|queue| queue.len()).unwrap_or(0)
    }
}

impl GlobalHotkeyGuard for MockHotkeyGuard {
    fn is_kill_switch_triggered(&self) -> bool {
        self.kill_switch.load(Ordering::SeqCst)
    }

    fn reset_kill_switch(&self) {
        self.kill_switch.store(false, Ordering::SeqCst);
    }

    fn poll_events(&self) -> Vec<HotkeyEvent> {
        match self.events.lock() {
            Ok(mut queue) => queue.drain(..).collect(),
            Err(_) => Vec::new(),
        }
    }
}

/// Mock process launcher that records explicitly launched URIs. Clones share
/// the launch log.
#[derive(Debug, Clone)]
pub struct MockProcessLauncher {
    command: String,
    launched: Arc<Mutex<Vec<String>>>,
}

impl Default for MockProcessLauncher {
    fn default() -> Self {
        Self::new("mock-roblox-player %1")
    }
}

impl MockProcessLauncher {
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            launched: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn launched_uris(&self) -> Vec<String> {
        self.launched
            .lock()
            .map(|uris| uris.clone())
            .unwrap_or_default()
    }

    pub fn clear_launched(&self) {
        if let Ok(mut uris) = self.launched.lock() {
            uris.clear();
        }
    }
}

impl ProcessLauncher for MockProcessLauncher {
    fn parse_private_server_uri(&self, uri: &str) -> Result<RobloxJoinTarget, PlatformError> {
        parse_roblox_join_uri(uri)
    }

    fn read_launch_command(&self) -> Result<String, PlatformError> {
        Ok(self.command.clone())
    }

    fn launch_uri(&self, uri: &str) -> Result<(), PlatformError> {
        parse_roblox_join_uri(uri)?;
        self.launched
            .lock()
            .map_err(|_| PlatformError::Launch("mock launcher lock poisoned".to_owned()))?
            .push(uri.to_owned());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traits::InMemoryCredentialStore;
    use crate::CaptureBackend;

    #[test]
    fn static_capture_returns_frame() {
        let mut capture = StaticCapture::demo();
        let frame = capture.capture().unwrap();
        assert_eq!(frame.width(), nectarpilot_vision::DEMO_WIDTH);
    }

    #[test]
    fn dry_run_records_actions_and_enforces_budget() {
        let mut input = DryRunInput::new(2);
        input.move_to(10.0, 20.0).unwrap();
        input.key_down("w").unwrap();
        assert_eq!(input.len(), 2);
        assert!(input.key_up("w").is_err());
        assert_eq!(input.actions()[0], InputAction::MoveTo { x: 10.0, y: 20.0 });
    }

    #[test]
    fn mock_window_locator_finds_and_rebinds() {
        let locator = MockWindowLocator::with_sample_window();
        let found = locator.find_game_windows().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].width, 1280);

        let mut stale = found[0].clone();
        stale.hwnd = 0xDEAD;
        let rebound = locator.rebind_window(&stale).unwrap();
        assert_eq!(rebound.hwnd, found[0].hwnd);

        let empty = MockWindowLocator::empty();
        assert!(empty.find_game_windows().unwrap().is_empty());
        assert!(matches!(
            empty.rebind_window(&stale),
            Err(PlatformError::WindowNotFound(_))
        ));
    }

    #[test]
    fn mock_window_locator_prefers_largest_same_pid_window() {
        let small = MockWindowLocator::sample_window();
        let mut large = small.clone();
        large.hwnd = 0x2;
        large.width = 1920;
        large.height = 1080;
        let locator = MockWindowLocator::new(vec![small.clone(), large.clone()]);
        let mut previous = small.clone();
        previous.hwnd = 0x999;
        assert_eq!(locator.rebind_window(&previous).unwrap().hwnd, large.hwnd);

        // Equal areas for the same process are ambiguous.
        let mut twin = small.clone();
        twin.hwnd = 0x3;
        let locator = MockWindowLocator::new(vec![small.clone(), twin]);
        assert!(matches!(
            locator.rebind_window(&previous),
            Err(PlatformError::WindowNotFound(_))
        ));
    }

    #[test]
    fn mock_hotkey_guard_queues_events_and_latches_kill_switch() {
        let guard = MockHotkeyGuard::new();
        assert!(!guard.is_kill_switch_triggered());
        guard.push_event(HotkeyEvent::Start);
        guard.push_event(HotkeyEvent::Pause);
        guard.trigger_kill_switch();
        assert!(guard.is_kill_switch_triggered());
        assert_eq!(guard.pending_len(), 3);
        assert_eq!(
            guard.poll_events(),
            vec![
                HotkeyEvent::Start,
                HotkeyEvent::Pause,
                HotkeyEvent::KillSwitch
            ]
        );
        assert!(guard.poll_events().is_empty());
        guard.reset_kill_switch();
        assert!(!guard.is_kill_switch_triggered());
        let shared = guard.kill_switch_flag();
        shared.store(true, Ordering::SeqCst);
        assert!(guard.is_kill_switch_triggered());
    }

    #[test]
    fn mock_process_launcher_records_validated_uris() {
        let launcher = MockProcessLauncher::default();
        assert_eq!(
            launcher.read_launch_command().unwrap(),
            "mock-roblox-player %1"
        );
        assert!(launcher
            .parse_private_server_uri("https://www.roblox.com/games/1818?privateServerLinkCode=abc")
            .is_ok());
        launcher
            .launch_uri("https://www.roblox.com/games/1818?privateServerLinkCode=abc")
            .unwrap();
        assert_eq!(
            launcher.launched_uris(),
            vec!["https://www.roblox.com/games/1818?privateServerLinkCode=abc".to_owned()]
        );
        assert!(launcher.launch_uri("https://evil.com/games/1818").is_err());
        assert_eq!(launcher.launched_uris().len(), 1);
        launcher.clear_launched();
        assert!(launcher.launched_uris().is_empty());
    }

    #[test]
    fn in_memory_store_is_available_from_mock_surface() {
        let store = InMemoryCredentialStore::new();
        assert!(store.is_empty());
    }
}
