//! Windows window discovery / rebinding and Roblox launching.

use crate::error::PlatformError;
use crate::traits::{
    parse_roblox_join_uri, select_rebind_candidate, GameWindowInfo, ProcessLauncher,
    RobloxJoinTarget, WindowLocator,
};
use crate::windows::{from_wide_lossy, to_wide};
use std::ffi::c_void;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, BOOL, ERROR_SUCCESS, HANDLE, HWND, LPARAM, POINT, RECT, WIN32_ERROR,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CLASSES_ROOT, KEY_READ, REG_SZ,
    REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClientRect, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_SHOWNORMAL,
};

/// Registry key holding the protocol handler command installed by Roblox.
pub const ROBLOX_LAUNCH_COMMAND_KEY: &str = r"roblox-player\shell\open\command";

/// Extract the final path component (case preserved).
pub fn file_name_from_path(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['\0', '\r', '\n']);
    trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed).trim()
}

/// Case-insensitive match of a process image file name against targets.
pub fn matches_process_name(image_name: &str, targets: &[String]) -> bool {
    targets
        .iter()
        .any(|target| target.eq_ignore_ascii_case(image_name))
}

fn is_process_elevated(pid: u32) -> bool {
    // SAFETY: documented Win32 metadata calls; every handle is closed below.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut token = HANDLE::default();
        let mut elevated = false;
        if OpenProcessToken(process, TOKEN_QUERY, &mut token).is_ok() {
            let mut elevation = TOKEN_ELEVATION::default();
            let mut returned = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elevation as *mut TOKEN_ELEVATION as *mut c_void),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut returned,
            );
            if ok.is_ok() {
                elevated = elevation.TokenIsElevated != 0;
            }
            let _ = CloseHandle(token);
        }
        let _ = CloseHandle(process);
        elevated
    }
}

/// Query the executable file name for `pid` using metadata-only access.
fn process_image_name(pid: u32) -> Option<String> {
    // SAFETY: documented Win32 metadata query; no game memory is read.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = vec![0u16; 32_768];
        let mut len = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        result.ok()?;
        if len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buffer[..len as usize]);
        Some(file_name_from_path(&full).to_owned())
    }
}

fn window_title(hwnd: HWND) -> String {
    // SAFETY: bounded GetWindowTextW calls on a live HWND from EnumWindows.
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; len as usize + 1];
        let copied = GetWindowTextW(hwnd, &mut buffer);
        if copied <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..copied as usize])
    }
}

fn describe_window(hwnd: HWND, process_names: &[String]) -> Option<GameWindowInfo> {
    // SAFETY: all calls are documented read-only Win32 window queries.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let image_name = process_image_name(pid)?;
        if !matches_process_name(&image_name, process_names) {
            return None;
        }

        let is_minimized = IsIconic(hwnd).as_bool();
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client).ok()?;
        let mut width = (client.right - client.left).max(0) as u32;
        let mut height = (client.bottom - client.top).max(0) as u32;
        let mut origin = POINT { x: 0, y: 0 };

        if is_minimized && (width == 0 || height == 0) {
            // Minimized windows may report an empty client rect; fall back to
            // the window rect so the caller still sees a usable size.
            let mut window_rect = RECT::default();
            if GetWindowRect(hwnd, &mut window_rect).is_ok() {
                width = (window_rect.right - window_rect.left).max(0) as u32;
                height = (window_rect.bottom - window_rect.top).max(0) as u32;
                origin.x = window_rect.left;
                origin.y = window_rect.top;
            }
        } else {
            let ok = ClientToScreen(hwnd, &mut origin);
            if !ok.as_bool() {
                return None;
            }
        }
        if width == 0 || height == 0 {
            return None;
        }

        let dpi = GetDpiForWindow(hwnd);
        let dpi_scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };

        Some(GameWindowInfo {
            hwnd: hwnd.0 as usize as u64,
            pid,
            title: window_title(hwnd),
            width,
            height,
            x: origin.x,
            y: origin.y,
            dpi_scale,
            is_minimized,
            is_elevated: is_process_elevated(pid),
        })
    }
}

/// Locates visible top-level `RobloxPlayerBeta.exe` windows and rebinds when
/// the HWND changes.
#[derive(Debug, Clone)]
pub struct WindowsWindowLocator {
    process_names: Vec<String>,
}

impl Default for WindowsWindowLocator {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsWindowLocator {
    pub const DEFAULT_PROCESS_NAME: &'static str = "RobloxPlayerBeta.exe";

    pub fn new() -> Self {
        Self {
            process_names: vec![Self::DEFAULT_PROCESS_NAME.to_owned()],
        }
    }

    /// Restrict discovery to custom executable names (case-insensitive).
    pub fn with_process_names(names: Vec<String>) -> Self {
        let names: Vec<String> = names
            .into_iter()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .collect();
        if names.is_empty() {
            Self::new()
        } else {
            Self {
                process_names: names,
            }
        }
    }

    pub fn process_names(&self) -> &[String] {
        &self.process_names
    }
}

unsafe extern "system" fn enum_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` points to the Vec<HWND> owned by `find_game_windows`
    // for the duration of the synchronous EnumWindows call.
    let handles = &mut *(lparam.0 as *mut Vec<HWND>);
    handles.push(hwnd);
    BOOL(1)
}

impl WindowLocator for WindowsWindowLocator {
    fn find_game_windows(&self) -> Result<Vec<GameWindowInfo>, PlatformError> {
        let mut handles: Vec<HWND> = Vec::new();
        // SAFETY: callback only appends to the Vec for the call duration.
        unsafe {
            EnumWindows(
                Some(enum_window_proc),
                LPARAM(&mut handles as *mut Vec<HWND> as isize),
            )
            .map_err(|err| PlatformError::WindowNotFound(format!("EnumWindows failed: {err}")))?;
        }
        let mut windows: Vec<GameWindowInfo> = handles
            .into_iter()
            .filter_map(|hwnd| describe_window(hwnd, &self.process_names))
            .collect();
        // Largest client area first for deterministic primary-window choice.
        windows.sort_by(|a, b| b.area().cmp(&a.area()).then(a.hwnd.cmp(&b.hwnd)));
        Ok(windows)
    }

    fn rebind_window(&self, previous: &GameWindowInfo) -> Result<GameWindowInfo, PlatformError> {
        let candidates = self.find_game_windows()?;
        select_rebind_candidate(previous, &candidates)
    }
}

fn registry_error(context: &str, code: WIN32_ERROR) -> PlatformError {
    PlatformError::Launch(format!("{context} (Windows error {})", code.0))
}

/// Read a `REG_SZ` value from HKCR without modifying the registry.
fn read_hkcr_string(subkey: &str, value_name: Option<&str>) -> Result<String, PlatformError> {
    // SAFETY: read-only registry queries; the key handle is always closed.
    unsafe {
        let subkey_wide = to_wide(subkey);
        let mut hkey = HKEY::default();
        let open = RegOpenKeyExW(
            HKEY_CLASSES_ROOT,
            PCWSTR(subkey_wide.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        );
        if open != ERROR_SUCCESS {
            return Err(registry_error(
                &format!("failed to open HKCR\\{subkey}"),
                open,
            ));
        }

        let value_wide = value_name.map(to_wide);
        let value_ptr = match &value_wide {
            Some(wide) => PCWSTR(wide.as_ptr()),
            None => PCWSTR(std::ptr::null()),
        };

        let mut reg_type = REG_VALUE_TYPE::default();
        let mut byte_len = 0u32;
        let size_result = RegQueryValueExW(
            hkey,
            value_ptr,
            None,
            Some(&mut reg_type),
            None,
            Some(&mut byte_len),
        );
        if size_result != ERROR_SUCCESS {
            let _ = RegCloseKey(hkey);
            return Err(registry_error(
                &format!("failed to query HKCR\\{subkey}"),
                size_result,
            ));
        }
        if reg_type != REG_SZ {
            let _ = RegCloseKey(hkey);
            return Err(PlatformError::Launch(format!(
                "HKCR\\{subkey} value is not REG_SZ (type {})",
                reg_type.0
            )));
        }

        let mut buffer = vec![0u16; (byte_len as usize / 2) + 2];
        let mut read_len = (buffer.len() * 2) as u32;
        let read_result = RegQueryValueExW(
            hkey,
            value_ptr,
            None,
            None,
            Some(buffer.as_mut_ptr() as *mut u8),
            Some(&mut read_len),
        );
        let _ = RegCloseKey(hkey);
        if read_result != ERROR_SUCCESS {
            return Err(registry_error(
                &format!("failed to read HKCR\\{subkey}"),
                read_result,
            ));
        }
        let chars = (read_len as usize / 2).min(buffer.len());
        let text = from_wide_lossy(&buffer[..chars]);
        let trimmed = text.trim().to_owned();
        if trimmed.is_empty() {
            return Err(PlatformError::Launch(format!("HKCR\\{subkey} is empty")));
        }
        Ok(trimmed)
    }
}

/// Windows Roblox launcher. Reads the registered protocol command (read-only)
/// and launches validated Roblox URIs through `ShellExecuteW` only when
/// [`ProcessLauncher::launch_uri`] is explicitly called.
#[derive(Debug, Clone, Copy, Default)]
pub struct WindowsProcessLauncher;

impl WindowsProcessLauncher {
    pub fn new() -> Self {
        Self
    }

    /// Read-only helper returning the registered Roblox launcher command.
    pub fn read_roblox_launch_command() -> Result<String, PlatformError> {
        read_hkcr_string(ROBLOX_LAUNCH_COMMAND_KEY, None)
    }
}

impl ProcessLauncher for WindowsProcessLauncher {
    fn parse_private_server_uri(&self, uri: &str) -> Result<RobloxJoinTarget, PlatformError> {
        parse_roblox_join_uri(uri)
    }

    fn read_launch_command(&self) -> Result<String, PlatformError> {
        Self::read_roblox_launch_command()
    }

    fn launch_uri(&self, uri: &str) -> Result<(), PlatformError> {
        // Only safe, validated Roblox links may reach the shell.
        parse_roblox_join_uri(uri)?;
        let uri_wide = to_wide(uri);
        let open_wide = to_wide("open");
        // SAFETY: ShellExecuteW receives NUL-terminated buffers that outlive
        // the call and no shell parameters/working directory.
        let result = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(open_wide.as_ptr()),
                PCWSTR(uri_wide.as_ptr()),
                PCWSTR(std::ptr::null()),
                PCWSTR(std::ptr::null()),
                SW_SHOWNORMAL,
            )
        };
        let code = result.0 as isize;
        if code <= 32 {
            return Err(PlatformError::Launch(format!(
                "ShellExecuteW failed for Roblox link (code {code})"
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_previous() -> GameWindowInfo {
        GameWindowInfo {
            hwnd: 0xDEAD_BEEF,
            pid: 999_999,
            title: "Roblox".to_owned(),
            width: 1280,
            height: 720,
            x: 0,
            y: 0,
            dpi_scale: 1.0,
            is_minimized: false,
            is_elevated: false,
        }
    }

    #[test]
    fn process_name_matching_is_case_insensitive_and_path_safe() {
        let targets = vec!["RobloxPlayerBeta.exe".to_owned()];
        assert!(matches_process_name("robloxplayerbeta.exe", &targets));
        assert!(matches_process_name("ROBLOXPLAYERBETA.EXE", &targets));
        assert!(!matches_process_name("RobloxPlayerBeta.exe.bak", &targets));
        assert!(!matches_process_name("robloxplayer", &targets));
        assert_eq!(
            file_name_from_path(r"C:\Program Files\Roblox\Versions\v1\RobloxPlayerBeta.exe"),
            "RobloxPlayerBeta.exe"
        );
        assert_eq!(
            file_name_from_path("  C:/Games/RobloxPlayerBeta.exe\r\n"),
            "RobloxPlayerBeta.exe"
        );
        assert_eq!(
            file_name_from_path("RobloxPlayerBeta.exe"),
            "RobloxPlayerBeta.exe"
        );

        let custom = WindowsWindowLocator::with_process_names(vec!["  ".to_owned()]);
        assert_eq!(custom.process_names(), &["RobloxPlayerBeta.exe".to_owned()]);
    }

    #[test]
    fn locator_handles_missing_roblox_window_safely() {
        let locator = WindowsWindowLocator::new();
        let windows = locator
            .find_game_windows()
            .expect("EnumWindows should not fail");
        for window in &windows {
            assert_ne!(window.hwnd, 0);
            assert!(window.has_client_area());
            assert!(window.dpi_scale > 0.0);
            assert!(!window.is_minimized || window.width > 0);
        }
        if windows.is_empty() {
            let err = locator.rebind_window(&sample_previous()).unwrap_err();
            assert!(matches!(err, PlatformError::WindowNotFound(_)));
        }
    }

    #[test]
    fn launcher_parses_links_and_rejects_invalid_before_shell() {
        let launcher = WindowsProcessLauncher::new();
        assert_eq!(
            launcher
                .parse_private_server_uri(
                    "https://www.roblox.com/games/1818?privateServerLinkCode=abc"
                )
                .unwrap(),
            RobloxJoinTarget::PlaceId {
                place_id: 1818,
                link_code: Some("abc".to_owned()),
            }
        );
        // Invalid links must fail validation without invoking ShellExecuteW.
        let err = launcher.launch_uri("https://evil.example/games/1818");
        assert!(matches!(err, Err(PlatformError::InvalidJoinUri(_))));
        let err = launcher.launch_uri("file:///C:/Windows/System32/calc.exe");
        assert!(matches!(err, Err(PlatformError::InvalidJoinUri(_))));

        // Reading HKCR is read-only; it either returns the registered command
        // or a Launch error when Roblox is not installed on this machine.
        match launcher.read_launch_command() {
            Ok(command) => assert!(!command.is_empty()),
            Err(err) => assert!(matches!(err, PlatformError::Launch(_))),
        }
    }
}
