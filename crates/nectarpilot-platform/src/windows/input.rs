//! Windows input backend using `SendInput` with scan codes and normalized
//! absolute mouse coordinates.
//!
//! Every live OS input call is preceded by a kill-switch check and a sliding
//! window action-rate budget. Constructing the backend requires an explicit
//! [`LiveInputUnlock`] token, so live input can never be enabled by accident.

use crate::error::PlatformError;
use crate::traits::LiveInputUnlock;
use crate::{InputBackend, MouseButton};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::GetLastError;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

/// Message returned whenever the shared kill switch is triggered.
pub const KILL_SWITCH_ACTIVE: &str = "kill switch active";

/// Sliding 60-second action budget.
#[derive(Debug, Clone)]
pub struct ActionRateLimiter {
    max_per_minute: u32,
    window: Duration,
    timestamps: VecDeque<Instant>,
}

impl ActionRateLimiter {
    pub fn new(max_per_minute: u32) -> Self {
        Self {
            max_per_minute,
            window: Duration::from_secs(60),
            timestamps: VecDeque::new(),
        }
    }

    pub fn max_per_minute(&self) -> u32 {
        self.max_per_minute
    }

    /// Record an action at `now` if the budget allows it.
    pub fn allow_at(&mut self, now: Instant) -> bool {
        if self.max_per_minute == 0 {
            return false;
        }
        while let Some(&front) = self.timestamps.front() {
            match now.checked_duration_since(front) {
                Some(age) if age >= self.window => {
                    self.timestamps.pop_front();
                }
                _ => break,
            }
        }
        if self.timestamps.len() >= self.max_per_minute as usize {
            return false;
        }
        self.timestamps.push_back(now);
        true
    }

    pub fn allow_now(&mut self) -> bool {
        self.allow_at(Instant::now())
    }

    pub fn used_at(&mut self, now: Instant) -> usize {
        while let Some(&front) = self.timestamps.front() {
            match now.checked_duration_since(front) {
                Some(age) if age >= self.window => {
                    self.timestamps.pop_front();
                }
                _ => break,
            }
        }
        self.timestamps.len()
    }
}

/// Resolve a human-readable key name to a Windows virtual-key code.
///
/// Supports single ASCII letters/digits, `F1..F24`, and common named keys.
/// Unknown names and control characters are rejected.
pub fn key_name_to_vk(key: &str) -> Result<u16, PlatformError> {
    if key.is_empty() || key.len() > 32 || key.chars().any(|c| c.is_control()) {
        return Err(PlatformError::Input(format!("invalid key name '{key}'")));
    }
    let trimmed = key.trim();
    if trimmed.len() == 1 {
        let byte = trimmed.as_bytes()[0];
        if byte.is_ascii_alphabetic() {
            return Ok(byte.to_ascii_uppercase() as u16);
        }
        if byte.is_ascii_digit() {
            return Ok(byte as u16);
        }
    }
    let upper = trimmed.to_ascii_uppercase();
    if let Some(rest) = upper.strip_prefix('F') {
        if !rest.is_empty() && rest.len() <= 2 && rest.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(number) = rest.parse::<u16>() {
                if (1..=24).contains(&number) {
                    return Ok(0x70 + number - 1);
                }
            }
        }
    }
    let vk = match upper.as_str() {
        "SPACE" => 0x20,
        "ENTER" | "RETURN" => 0x0D,
        "ESC" | "ESCAPE" => 0x1B,
        "TAB" => 0x09,
        "BACKSPACE" | "BACK" => 0x08,
        "SHIFT" => 0x10,
        "LSHIFT" => 0xA0,
        "RSHIFT" => 0xA1,
        "CTRL" | "CONTROL" => 0x11,
        "LCTRL" | "LCONTROL" => 0xA2,
        "RCTRL" | "RCONTROL" => 0xA3,
        "ALT" | "MENU" => 0x12,
        "LALT" | "LMENU" => 0xA4,
        "RALT" | "RMENU" => 0xA5,
        "CAPSLOCK" | "CAPS" => 0x14,
        "UP" | "ARROWUP" => 0x26,
        "DOWN" | "ARROWDOWN" => 0x28,
        "LEFT" | "ARROWLEFT" => 0x25,
        "RIGHT" | "ARROWRIGHT" => 0x27,
        "INSERT" | "INS" => 0x2D,
        "DELETE" | "DEL" => 0x2E,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGEUP" | "PGUP" => 0x21,
        "PAGEDOWN" | "PGDN" => 0x22,
        "NUMLOCK" => 0x90,
        "SCROLLLOCK" => 0x91,
        "PRINTSCREEN" => 0x2C,
        "PAUSE" => 0x13,
        "MINUS" => 0xBD,
        "EQUALS" | "PLUS" => 0xBB,
        "COMMA" => 0xBC,
        "PERIOD" => 0xBE,
        "SLASH" => 0xBF,
        "SEMICOLON" => 0xBA,
        "QUOTE" => 0xDE,
        "LBRACKET" => 0xDB,
        "RBRACKET" => 0xDD,
        "BACKSLASH" => 0xDC,
        "GRAVE" => 0xC0,
        _ => return Err(PlatformError::Input(format!("unknown key name '{key}'"))),
    };
    Ok(vk)
}

/// Keys that require `KEYEVENTF_EXTENDEDKEY` when injected by scan code.
pub fn is_extended_vk(vk: u16) -> bool {
    matches!(
        vk,
        0x21..=0x28 // PageUp/PageDown/End/Home/arrows
            | 0x2D | 0x2E // Insert/Delete
            | 0x5B | 0x5C | 0x5D // Windows/Apps keys
            | 0x6F // Numpad divide
            | 0x90 // NumLock
            | 0xA3 | 0xA5 // Right Ctrl / Right Alt
    )
}

/// Convert a screen coordinate into the 0..=65535 absolute mouse range.
pub fn normalize_absolute(coord: i32, origin: i32, extent: i32) -> i32 {
    if extent <= 1 {
        return 0;
    }
    let relative = i64::from(coord) - i64::from(origin);
    let span = i64::from(extent) - 1;
    ((relative.clamp(0, span) * 65_535) / span).clamp(0, 65_535) as i32
}

fn scan_for_vk(vk: u16) -> u16 {
    // SAFETY: pure key-table lookup; no input is generated.
    unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) as u16 }
}

/// Build a keyboard `INPUT` using hardware scan codes when available.
pub fn build_key_input(vk: u16, key_up: bool) -> INPUT {
    let scan = scan_for_vk(vk);
    let mut flags = 0u32;
    if key_up {
        flags |= KEYEVENTF_KEYUP.0;
    }
    let mut kb = KEYBDINPUT {
        wVk: VIRTUAL_KEY(vk),
        wScan: scan,
        dwFlags: KEYBD_EVENT_FLAGS(flags),
        time: 0,
        dwExtraInfo: 0,
    };
    if scan != 0 {
        flags |= KEYEVENTF_SCANCODE.0;
        if is_extended_vk(vk) {
            flags |= KEYEVENTF_EXTENDEDKEY.0;
        }
        kb.dwFlags = KEYBD_EVENT_FLAGS(flags);
        kb.wVk = VIRTUAL_KEY(0);
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: kb },
    }
}

/// Build a normalized absolute mouse move `INPUT`.
pub fn build_mouse_move_input(normalized_x: i32, normalized_y: i32) -> INPUT {
    let flags = MOUSEEVENTF_MOVE.0 | MOUSEEVENTF_ABSOLUTE.0 | MOUSEEVENTF_VIRTUALDESK.0;
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: normalized_x.clamp(0, 65_535),
                dy: normalized_y.clamp(0, 65_535),
                mouseData: 0,
                dwFlags: MOUSE_EVENT_FLAGS(flags),
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn button_flags(button: MouseButton, down: bool) -> MOUSE_EVENT_FLAGS {
    let bits = match (button, down) {
        (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN.0,
        (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP.0,
        (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN.0,
        (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP.0,
        (MouseButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN.0,
        (MouseButton::Middle, false) => MOUSEEVENTF_MIDDLEUP.0,
    };
    MOUSE_EVENT_FLAGS(bits)
}

/// Build a mouse button `INPUT` (down or up).
pub fn build_mouse_button_input(button: MouseButton, down: bool) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: button_flags(button, down),
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn virtual_screen_bounds() -> Result<(i32, i32, i32, i32), PlatformError> {
    // SAFETY: read-only metric queries.
    unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if width <= 0 || height <= 0 {
            return Err(PlatformError::Input(
                "virtual screen metrics are unavailable".to_owned(),
            ));
        }
        Ok((left, top, width, height))
    }
}

/// Live Windows input backend.
///
/// `move_to(x, y)` values are relative to the capture frame origin set with
/// [`Self::set_origin_offset`] (defaults to screen coordinates `(0, 0)`).
/// Keys are injected with hardware scan codes obtained from `MapVirtualKeyW`.
pub struct WindowsInputBackend {
    _unlock: LiveInputUnlock,
    kill_switch: Arc<AtomicBool>,
    rate: ActionRateLimiter,
    origin: (i32, i32),
    shift_lock: bool,
}

impl WindowsInputBackend {
    /// Construct the live backend. Requires an explicit [`LiveInputUnlock`]
    /// token, the shared kill-switch flag, and a per-minute action budget.
    pub fn new(
        unlock: LiveInputUnlock,
        kill_switch: Arc<AtomicBool>,
        max_actions_per_minute: u32,
    ) -> Self {
        Self {
            _unlock: unlock,
            kill_switch,
            rate: ActionRateLimiter::new(max_actions_per_minute),
            origin: (0, 0),
            shift_lock: false,
        }
    }

    /// Shared kill-switch flag (also observable by the engine).
    pub fn kill_switch_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.kill_switch)
    }

    /// Screen-space origin of the capture frame so `move_to` can accept
    /// frame-relative coordinates.
    pub fn set_origin_offset(&mut self, x: i32, y: i32) {
        self.origin = (x, y);
    }

    pub fn origin_offset(&self) -> (i32, i32) {
        self.origin
    }

    pub fn max_actions_per_minute(&self) -> u32 {
        self.rate.max_per_minute()
    }

    pub fn shift_lock_enabled(&self) -> bool {
        self.shift_lock
    }

    fn ensure_allowed(&self) -> Result<(), PlatformError> {
        if self.kill_switch.load(Ordering::SeqCst) {
            return Err(PlatformError::Input(KILL_SWITCH_ACTIVE.to_owned()));
        }
        Ok(())
    }

    /// Check the kill switch, enforce the action budget, then call `SendInput`.
    fn inject(&mut self, inputs: &[INPUT]) -> Result<(), PlatformError> {
        // Kill switch is checked immediately before the OS input call.
        self.ensure_allowed()?;
        if !self.rate.allow_now() {
            return Err(PlatformError::Input(format!(
                "action rate limit exceeded ({} actions per minute)",
                self.rate.max_per_minute()
            )));
        }
        // SAFETY: documented SendInput call guarded by kill switch and budget.
        let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent != inputs.len() as u32 {
            let err = unsafe { GetLastError() };
            return Err(PlatformError::Input(format!(
                "SendInput inserted {sent}/{} events (Windows error {})",
                inputs.len(),
                err.0
            )));
        }
        Ok(())
    }

    /// Toggle Roblox shift-lock by tapping Shift when the tracked state differs.
    pub fn set_shift_lock(&mut self, enabled: bool) -> Result<(), PlatformError> {
        self.ensure_allowed()?;
        if self.shift_lock == enabled {
            return Ok(());
        }
        let vk = key_name_to_vk("shift")?;
        let inputs = [build_key_input(vk, false), build_key_input(vk, true)];
        self.inject(&inputs)?;
        self.shift_lock = enabled;
        Ok(())
    }

    /// Read the current OS cursor position (`GetCursorPos`).
    pub fn cursor_position(&self) -> Result<(i32, i32), PlatformError> {
        let mut point = windows::Win32::Foundation::POINT::default();
        // SAFETY: read-only cursor query into a stack POINT.
        unsafe { GetCursorPos(&mut point) }
            .map_err(|err| PlatformError::Input(format!("GetCursorPos failed: {err}")))?;
        Ok((point.x, point.y))
    }

    /// Cursor verification helper: confirms the OS cursor is within
    /// `tolerance_px` of the expected screen coordinate.
    pub fn verify_cursor(
        &self,
        expected_x: i32,
        expected_y: i32,
        tolerance_px: i32,
    ) -> Result<bool, PlatformError> {
        let (x, y) = self.cursor_position()?;
        let tolerance = tolerance_px.max(0);
        Ok((x - expected_x).abs() <= tolerance && (y - expected_y).abs() <= tolerance)
    }

    fn move_to_screen(&mut self, screen_x: i32, screen_y: i32) -> Result<(), PlatformError> {
        self.ensure_allowed()?;
        let (left, top, width, height) = virtual_screen_bounds()?;
        let max_x = left.saturating_add(width - 1);
        let max_y = top.saturating_add(height - 1);
        let target_x = screen_x.clamp(left, max_x);
        let target_y = screen_y.clamp(top, max_y);
        let nx = normalize_absolute(target_x, left, width);
        let ny = normalize_absolute(target_y, top, height);
        let input = build_mouse_move_input(nx, ny);
        self.inject(&[input])
    }
}

impl InputBackend for WindowsInputBackend {
    fn name(&self) -> &'static str {
        "windows-sendinput"
    }

    fn move_to(&mut self, x: f32, y: f32) -> Result<(), PlatformError> {
        self.ensure_allowed()?;
        if !x.is_finite() || !y.is_finite() {
            return Err(PlatformError::Input(
                "mouse coordinates must be finite".to_owned(),
            ));
        }
        let screen_x = self.origin.0.saturating_add(x.round() as i32);
        let screen_y = self.origin.1.saturating_add(y.round() as i32);
        self.move_to_screen(screen_x, screen_y)
    }

    fn click(&mut self, button: MouseButton) -> Result<(), PlatformError> {
        self.ensure_allowed()?;
        let inputs = [
            build_mouse_button_input(button, true),
            build_mouse_button_input(button, false),
        ];
        self.inject(&inputs)
    }

    fn key_down(&mut self, key: &str) -> Result<(), PlatformError> {
        self.ensure_allowed()?;
        let vk = key_name_to_vk(key)?;
        let input = build_key_input(vk, false);
        self.inject(&[input])
    }

    fn key_up(&mut self, key: &str) -> Result<(), PlatformError> {
        self.ensure_allowed()?;
        let vk = key_name_to_vk(key)?;
        let input = build_key_input(vk, true);
        self.inject(&[input])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_map_to_virtual_keys() {
        assert_eq!(key_name_to_vk("w").unwrap(), 0x57);
        assert_eq!(key_name_to_vk("W").unwrap(), 0x57);
        assert_eq!(key_name_to_vk("a").unwrap(), 0x41);
        assert_eq!(key_name_to_vk("0").unwrap(), 0x30);
        assert_eq!(key_name_to_vk("9").unwrap(), 0x39);
        assert_eq!(key_name_to_vk("F1").unwrap(), 0x70);
        assert_eq!(key_name_to_vk("f12").unwrap(), 0x7B);
        assert_eq!(key_name_to_vk("F24").unwrap(), 0x87);
        assert_eq!(key_name_to_vk("space").unwrap(), 0x20);
        assert_eq!(key_name_to_vk("enter").unwrap(), 0x0D);
        assert_eq!(key_name_to_vk("shift").unwrap(), 0x10);
        assert_eq!(key_name_to_vk("escape").unwrap(), 0x1B);
        assert_eq!(key_name_to_vk("left").unwrap(), 0x25);
        assert!(key_name_to_vk("").is_err());
        assert!(key_name_to_vk("F25").is_err());
        assert!(key_name_to_vk("F0").is_err());
        assert!(key_name_to_vk("not-a-key").is_err());
        assert!(key_name_to_vk("w\n").is_err());
        assert!(key_name_to_vk("; calc.exe").is_err());
    }

    #[test]
    fn absolute_coordinates_normalize_across_the_virtual_screen() {
        assert_eq!(normalize_absolute(0, 0, 1920), 0);
        assert_eq!(normalize_absolute(1919, 0, 1920), 65_535);
        assert_eq!(normalize_absolute(-500, 0, 1920), 0);
        assert_eq!(normalize_absolute(5000, 0, 1920), 65_535);
        assert_eq!(normalize_absolute(100, 100, 1920), 0);
        // 959 pixels into the 1919-pixel span is just under the midpoint.
        assert_eq!(normalize_absolute(1059, 100, 1920), 32_750);
        assert_eq!(normalize_absolute(10, 10, 1), 0);
    }

    #[test]
    fn input_builders_encode_flags_correctly() {
        let move_input = build_mouse_move_input(1234, 5678);
        assert_eq!(move_input.r#type, INPUT_MOUSE);
        // SAFETY: union field matches r#type == INPUT_MOUSE.
        let mi = unsafe { move_input.Anonymous.mi };
        assert_eq!(mi.dx, 1234);
        assert_eq!(mi.dy, 5678);
        assert_eq!(
            mi.dwFlags.0,
            MOUSEEVENTF_MOVE.0 | MOUSEEVENTF_ABSOLUTE.0 | MOUSEEVENTF_VIRTUALDESK.0
        );

        let left_down = build_mouse_button_input(MouseButton::Left, true);
        let left_up = build_mouse_button_input(MouseButton::Left, false);
        let right_down = build_mouse_button_input(MouseButton::Right, true);
        let right_up = build_mouse_button_input(MouseButton::Right, false);
        let middle_down = build_mouse_button_input(MouseButton::Middle, true);
        let middle_up = build_mouse_button_input(MouseButton::Middle, false);
        // SAFETY: all inputs are mouse inputs.
        unsafe {
            assert_eq!(left_down.Anonymous.mi.dwFlags, MOUSEEVENTF_LEFTDOWN);
            assert_eq!(left_up.Anonymous.mi.dwFlags, MOUSEEVENTF_LEFTUP);
            assert_eq!(right_down.Anonymous.mi.dwFlags, MOUSEEVENTF_RIGHTDOWN);
            assert_eq!(right_up.Anonymous.mi.dwFlags, MOUSEEVENTF_RIGHTUP);
            assert_eq!(middle_down.Anonymous.mi.dwFlags, MOUSEEVENTF_MIDDLEDOWN);
            assert_eq!(middle_up.Anonymous.mi.dwFlags, MOUSEEVENTF_MIDDLEUP);
        }

        let down = build_key_input(0x57, false);
        let up = build_key_input(0x57, true);
        assert_eq!(down.r#type, INPUT_KEYBOARD);
        // SAFETY: both inputs are keyboard inputs.
        unsafe {
            let kb_down = down.Anonymous.ki;
            let kb_up = up.Anonymous.ki;
            assert_eq!(kb_down.dwFlags.0 & KEYEVENTF_KEYUP.0, 0);
            assert_ne!(kb_up.dwFlags.0 & KEYEVENTF_KEYUP.0, 0);
            // Hardware scan code for 'W' is available on Windows.
            assert_ne!(kb_down.wScan, 0);
            assert_ne!(kb_down.dwFlags.0 & KEYEVENTF_SCANCODE.0, 0);
            assert_eq!(kb_down.wVk.0, 0);
        }
        assert!(is_extended_vk(0x26));
        assert!(is_extended_vk(0x2E));
        assert!(!is_extended_vk(0x57));
    }

    #[test]
    fn rate_limiter_enforces_sliding_window() {
        let start = Instant::now();
        let mut limiter = ActionRateLimiter::new(3);
        assert!(limiter.allow_at(start));
        assert!(limiter.allow_at(start + Duration::from_secs(1)));
        assert!(limiter.allow_at(start + Duration::from_secs(2)));
        assert!(!limiter.allow_at(start + Duration::from_secs(3)));
        assert_eq!(limiter.used_at(start + Duration::from_secs(3)), 3);
        // Oldest timestamp falls out of the 60-second window at +60s.
        assert!(limiter.allow_at(start + Duration::from_secs(60)));
        assert!(!limiter.allow_at(start + Duration::from_secs(60)));

        let mut zero = ActionRateLimiter::new(0);
        assert!(!zero.allow_at(start));
    }

    #[test]
    fn kill_switch_refuses_every_live_input_action() {
        let flag = Arc::new(AtomicBool::new(true));
        let mut backend = WindowsInputBackend::new(
            LiveInputUnlock::acknowledge_live_input(),
            Arc::clone(&flag),
            600,
        );
        let expected = Err(PlatformError::Input(KILL_SWITCH_ACTIVE.to_owned()));
        assert_eq!(backend.move_to(10.0, 20.0), expected);
        assert_eq!(backend.click(MouseButton::Left), expected);
        assert_eq!(backend.click(MouseButton::Right), expected);
        assert_eq!(backend.click(MouseButton::Middle), expected);
        assert_eq!(backend.key_down("w"), expected);
        assert_eq!(backend.key_up("w"), expected);
        // Even invalid keys are refused before parsing/key injection.
        assert_eq!(backend.key_down("definitely-not-a-key"), expected);
        assert_eq!(backend.set_shift_lock(true), expected);
        assert!(!backend.shift_lock_enabled());

        // Clearing the flag then triggering it again still refuses actions.
        backend.kill_switch_flag().store(false, Ordering::SeqCst);
        backend.kill_switch_flag().store(true, Ordering::SeqCst);
        assert_eq!(backend.move_to(f32::NAN, 1.0), expected);
        assert_eq!(backend.key_up("shift"), expected);
    }

    #[test]
    fn backend_name_and_configuration_are_exposed() {
        let mut backend = WindowsInputBackend::new(
            LiveInputUnlock::acknowledge_live_input(),
            Arc::new(AtomicBool::new(true)),
            120,
        );
        assert_eq!(backend.name(), "windows-sendinput");
        assert_eq!(backend.max_actions_per_minute(), 120);
        assert_eq!(backend.origin_offset(), (0, 0));
        backend.set_origin_offset(100, -50);
        assert_eq!(backend.origin_offset(), (100, -50));
    }
}
