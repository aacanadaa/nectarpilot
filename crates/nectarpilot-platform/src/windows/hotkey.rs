//! Global Windows hotkeys via a dedicated `GetAsyncKeyState` polling thread.
//!
//! F1 = Start, F2 = Pause, F3 = Stop, F8 = Kill Switch. `GetAsyncKeyState`
//! works regardless of which application has focus (including Roblox) and
//! requires no hooks or elevation. The polling thread is woken only by a short
//! sleep and is stopped cleanly through an `AtomicBool` + `JoinHandle` on
//! `Drop`; the event queue mutex is never held while sleeping.

use crate::error::PlatformError;
use crate::traits::{GlobalHotkeyGuard, HotkeyEvent};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F1, VK_F2, VK_F3, VK_F8};

/// Virtual-key codes polled by [`WindowsHotkeyGuard`], in event order.
pub const HOTKEY_VKS: [i32; 4] = [
    VK_F1.0 as i32,
    VK_F2.0 as i32,
    VK_F3.0 as i32,
    VK_F8.0 as i32,
];

const MAX_QUEUED_EVENTS: usize = 256;

/// Pure rising-edge detector shared by the real polling thread and tests.
#[derive(Debug, Clone, Copy, Default)]
pub struct HotkeyEdgeDetector {
    previous: [bool; 4],
}

impl HotkeyEdgeDetector {
    pub const EVENTS: [HotkeyEvent; 4] = [
        HotkeyEvent::Start,
        HotkeyEvent::Pause,
        HotkeyEvent::Stop,
        HotkeyEvent::KillSwitch,
    ];

    /// Feed the current pressed state of `[F1, F2, F3, F8]` and return events
    /// for keys that transitioned from up to down.
    pub fn poll(&mut self, pressed: [bool; 4]) -> Vec<HotkeyEvent> {
        let mut events = Vec::new();
        for (index, &is_down) in pressed.iter().enumerate() {
            if is_down && !self.previous[index] {
                events.push(Self::EVENTS[index]);
            }
            self.previous[index] = is_down;
        }
        events
    }
}

/// Polls F1/F2/F3/F8 on a background thread and exposes kill-switch state and
/// queued events through [`GlobalHotkeyGuard`].
#[derive(Debug)]
pub struct WindowsHotkeyGuard {
    shutdown: Arc<AtomicBool>,
    kill_switch: Arc<AtomicBool>,
    events: Arc<Mutex<VecDeque<HotkeyEvent>>>,
    handle: Option<JoinHandle<()>>,
    poll_interval: Duration,
}

impl WindowsHotkeyGuard {
    /// Start the default polling thread (~15 ms cadence).
    pub fn spawn() -> Result<Self, PlatformError> {
        Self::spawn_with_interval(Duration::from_millis(15))
    }

    /// Start the polling thread with a custom cadence (minimum 1 ms).
    pub fn spawn_with_interval(poll_interval: Duration) -> Result<Self, PlatformError> {
        let interval = poll_interval.max(Duration::from_millis(1));
        let shutdown = Arc::new(AtomicBool::new(false));
        let kill_switch = Arc::new(AtomicBool::new(false));
        let events = Arc::new(Mutex::new(VecDeque::new()));

        let thread_shutdown = Arc::clone(&shutdown);
        let thread_kill = Arc::clone(&kill_switch);
        let thread_events = Arc::clone(&events);
        let handle = std::thread::Builder::new()
            .name("nectarpilot-hotkeys".to_owned())
            .spawn(move || hotkey_loop(thread_shutdown, thread_kill, thread_events, interval))
            .map_err(|err| {
                PlatformError::Hotkey(format!("failed to spawn hotkey polling thread: {err}"))
            })?;

        Ok(Self {
            shutdown,
            kill_switch,
            events,
            handle: Some(handle),
            poll_interval: interval,
        })
    }

    /// Shared kill-switch flag suitable for passing to live input backends.
    pub fn kill_switch_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.kill_switch)
    }

    pub fn poll_interval(&self) -> Duration {
        self.poll_interval
    }

    pub fn is_running(&self) -> bool {
        self.handle.is_some() && !self.shutdown.load(Ordering::SeqCst)
    }
}

fn hotkey_loop(
    shutdown: Arc<AtomicBool>,
    kill_switch: Arc<AtomicBool>,
    events: Arc<Mutex<VecDeque<HotkeyEvent>>>,
    interval: Duration,
) {
    let mut detector = HotkeyEdgeDetector::default();
    while !shutdown.load(Ordering::SeqCst) {
        // SAFETY: GetAsyncKeyState is a read-only query of global key state.
        let pressed = unsafe {
            let mut state = [false; 4];
            for (slot, vk) in state.iter_mut().zip(HOTKEY_VKS) {
                *slot = (GetAsyncKeyState(vk) as u16 & 0x8000) != 0;
            }
            state
        };
        let new_events = detector.poll(pressed);
        if !new_events.is_empty() {
            if let Ok(mut queue) = events.lock() {
                for event in new_events {
                    if event == HotkeyEvent::KillSwitch {
                        kill_switch.store(true, Ordering::SeqCst);
                    }
                    if queue.len() >= MAX_QUEUED_EVENTS {
                        queue.pop_front();
                    }
                    queue.push_back(event);
                }
            }
        }
        std::thread::sleep(interval);
    }
}

impl GlobalHotkeyGuard for WindowsHotkeyGuard {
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

impl Drop for WindowsHotkeyGuard {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_detector_emits_on_rising_edge_only() {
        let mut detector = HotkeyEdgeDetector::default();
        assert!(detector.poll([false, false, false, false]).is_empty());

        // Press F1 once: Start only on the transition.
        assert_eq!(
            detector.poll([true, false, false, false]),
            vec![HotkeyEvent::Start]
        );
        assert!(detector.poll([true, false, false, false]).is_empty());

        // Press F2 while F1 stays held: only Pause is emitted.
        assert_eq!(
            detector.poll([true, true, false, false]),
            vec![HotkeyEvent::Pause]
        );
        // Release F2 and press it again: Pause fires a second time.
        assert!(detector.poll([true, false, false, false]).is_empty());
        assert_eq!(
            detector.poll([true, true, false, false]),
            vec![HotkeyEvent::Pause]
        );
    }

    #[test]
    fn edge_detector_handles_all_keys_and_repress() {
        let mut detector = HotkeyEdgeDetector::default();
        assert_eq!(
            detector.poll([true, true, true, true]),
            vec![
                HotkeyEvent::Start,
                HotkeyEvent::Pause,
                HotkeyEvent::Stop,
                HotkeyEvent::KillSwitch
            ]
        );
        assert!(detector.poll([true, true, true, true]).is_empty());
        // Release F2, keep others held: no event until F2 is pressed again.
        assert!(detector.poll([true, false, true, true]).is_empty());
        assert_eq!(
            detector.poll([true, true, true, true]),
            vec![HotkeyEvent::Pause]
        );
    }

    #[test]
    fn guard_spawns_polls_and_drops_cleanly() {
        let guard = WindowsHotkeyGuard::spawn_with_interval(Duration::from_millis(5)).unwrap();
        assert!(guard.is_running());
        assert_eq!(guard.poll_interval(), Duration::from_millis(5));
        let flag = guard.kill_switch_flag();
        // The shared flag drives the guard's kill-switch state.
        flag.store(true, Ordering::SeqCst);
        assert!(guard.is_kill_switch_triggered());
        guard.reset_kill_switch();
        assert!(!guard.is_kill_switch_triggered());
        // Drain any real key events that might be active on the host; the
        // important part is that polling never blocks or panics.
        let _ = guard.poll_events();
        let started = std::time::Instant::now();
        drop(guard);
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
