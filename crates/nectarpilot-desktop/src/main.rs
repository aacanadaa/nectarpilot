//! NectarPilot native desktop shell (Tauri v2).
//!
//! Responsibilities:
//! - Host the in-process loopback IPC server (`nectarpilot-ipc`) on
//!   `127.0.0.1:0` with a freshly generated 256-bit bearer token, and expose
//!   the per-launch connection details to the webview via
//!   `get_ipc_connection`.
//! - Provide the multi-window shell (`main`, `dashboard`, `relay`, `studio`),
//!   with an allowlisted secondary window mapping and no arbitrary URLs.
//! - Run the system tray icon/menu and the Windows global `F8` kill switch
//!   worker that immediately latches the engine kill switch.
//! - Shut down the hotkey worker, loopback IPC server, and its dedicated
//!   Tokio runtime on [`tauri::RunEvent::Exit`].
//!
//! Security posture: loopback-only bind, per-session random token, strict CSP
//! in `tauri.conf.json`, minimal capabilities, zero remote origins/telemetry,
//! and `asInvoker` execution (no elevation manifest requested).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;

use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use nectarpilot_core::AppConfig;
use nectarpilot_ipc::{
    generate_session_token, start_ipc_server, AppState, IpcAppState, IpcServerConfig,
    IpcServerHandle,
};
use tauri::image::Image;
use tauri::menu::{MenuBuilder, MenuEvent};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder};

use config::{load_desktop_config, AppInfo, IpcConnectionInfo, SecondaryWindowSpec};

const TRAY_ID: &str = "nectarpilot-tray";
const TRAY_ICON_SIZE: u32 = 32;

const MENU_SHOW_MAIN: &str = "tray.show_main";
const MENU_OPEN_DASHBOARD: &str = "tray.open_dashboard";
const MENU_OPEN_RELAY: &str = "tray.open_relay";
const MENU_OPEN_STUDIO: &str = "tray.open_studio";
const MENU_KILL_SWITCH: &str = "tray.kill_switch";
const MENU_QUIT: &str = "tray.quit";

const MENU_LABEL_SHOW_MAIN: &str = "Show Main";
const MENU_LABEL_DASHBOARD: &str = "Compact Dashboard";
const MENU_LABEL_RELAY: &str = "Squads & Relay";
const MENU_LABEL_STUDIO: &str = "Profile Studio";
const MENU_LABEL_KILL_SWITCH: &str = "Kill Switch (F8)";
const MENU_LABEL_QUIT: &str = "Quit";

// ---------------------------------------------------------------------------
// Loopback IPC startup
// ---------------------------------------------------------------------------

/// Running loopback IPC server plus the dedicated runtime that hosts it.
pub struct DesktopIpc {
    pub runtime: tokio::runtime::Runtime,
    pub handle: IpcServerHandle,
    pub state: AppState,
    pub connection: IpcConnectionInfo,
}

impl DesktopIpc {
    /// Stop the IPC server and tear down its runtime without blocking the
    /// caller (safe to call from the Tauri exit hook).
    pub fn shutdown(self) {
        let DesktopIpc {
            runtime,
            handle,
            state: _state,
            connection: _connection,
        } = self;
        handle.shutdown();
        runtime.shutdown_background();
    }
}

/// Start the loopback IPC server on an ephemeral `127.0.0.1:0` port with a
/// freshly generated 256-bit random session token.
///
/// The server always binds `127.0.0.1` (never `0.0.0.0`) and runs on its own
/// Tokio runtime so the Tauri event loop stays responsive.
pub fn start_desktop_ipc(config: AppConfig) -> Result<DesktopIpc, String> {
    let token = generate_session_token();
    let state: AppState = Arc::new(IpcAppState::with_token(config, token.clone()));

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("nectarpilot-ipc")
        .enable_all()
        .build()
        .map_err(|err| format!("failed to build IPC runtime: {err}"))?;

    let server_config = IpcServerConfig {
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: 0,
        token: Some(token.clone()),
        ui_dist_dir: None,
        allow_ui_fallback: false,
    };

    let handle = match runtime.block_on(start_ipc_server(server_config, state.clone())) {
        Ok(handle) => handle,
        Err(err) => {
            runtime.shutdown_background();
            return Err(format!("failed to start loopback IPC server: {err}"));
        }
    };

    if !handle.addr.ip().is_loopback() {
        let addr = handle.addr;
        handle.shutdown();
        runtime.shutdown_background();
        return Err(format!("refusing non-loopback IPC bind address {addr}"));
    }

    let connection = IpcConnectionInfo::from_endpoint(
        handle.addr,
        handle.token.clone(),
        handle.ws_url("/ws/state"),
    );

    Ok(DesktopIpc {
        runtime,
        handle,
        state,
        connection,
    })
}

// ---------------------------------------------------------------------------
// Global F8 kill switch worker (Windows)
// ---------------------------------------------------------------------------

#[cfg(windows)]
struct HotkeyWorker {
    shutdown: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

#[cfg(windows)]
impl HotkeyWorker {
    /// Spawn a lightweight thread that polls [`WindowsHotkeyGuard`] and fires
    /// the engine kill switch as soon as an `F8` rising edge is observed.
    fn spawn(state: AppState) -> Result<Self, String> {
        use nectarpilot_platform::{GlobalHotkeyGuard, HotkeyEvent, WindowsHotkeyGuard};

        let guard = WindowsHotkeyGuard::spawn()
            .map_err(|err| format!("failed to start Windows global hotkey guard: {err}"))?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_shutdown = Arc::clone(&shutdown);

        let join = std::thread::Builder::new()
            .name("nectarpilot-desktop-hotkeys".to_owned())
            .spawn(move || {
                while !thread_shutdown.load(Ordering::SeqCst) {
                    let events = guard.poll_events();
                    let kill_requested = events
                        .iter()
                        .any(|event| matches!(event, HotkeyEvent::KillSwitch));
                    if kill_requested {
                        state
                            .lock_engine()
                            .trigger_kill_switch("F8 kill switch hotkey");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                // Dropping `guard` here stops the platform polling thread.
            })
            .map_err(|err| format!("failed to spawn desktop hotkey worker thread: {err}"))?;

        Ok(Self {
            shutdown,
            join: Some(join),
        })
    }

    fn stop(mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(windows)]
impl Drop for HotkeyWorker {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(not(windows))]
struct HotkeyWorker;

#[cfg(not(windows))]
impl HotkeyWorker {
    fn spawn(_state: AppState) -> Result<Self, String> {
        Err("global hotkeys are only implemented on Windows".to_owned())
    }

    fn stop(self) {}
}

// ---------------------------------------------------------------------------
// Tauri managed runtime state
// ---------------------------------------------------------------------------

/// Runtime handles that need explicit cleanup on exit.
struct DesktopRuntime {
    runtime: Mutex<Option<tokio::runtime::Runtime>>,
    hotkey_worker: Mutex<Option<HotkeyWorker>>,
    shutting_down: AtomicBool,
}

impl DesktopRuntime {
    fn new(runtime: tokio::runtime::Runtime) -> Self {
        Self {
            runtime: Mutex::new(Some(runtime)),
            hotkey_worker: Mutex::new(None),
            shutting_down: AtomicBool::new(false),
        }
    }
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn open_secondary_window_for(app: &AppHandle, window_name: &str) -> Result<(), String> {
    let spec = SecondaryWindowSpec::from_name(window_name)?;

    if let Some(existing) = app.get_webview_window(spec.label) {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }

    let webview = WebviewWindowBuilder::new(app, spec.label, WebviewUrl::App(spec.url.into()))
        .title(spec.title)
        .inner_size(spec.width as f64, spec.height as f64)
        .resizable(true)
        .center()
        .build()
        .map_err(|err| format!("failed to create {} window: {err}", spec.label))?;
    let _ = webview.show();
    let _ = webview.set_focus();
    Ok(())
}

fn trigger_kill_switch_background(app: &AppHandle, reason: &'static str) {
    let state: AppState = app.state::<AppState>().inner().clone();
    let spawned = std::thread::Builder::new()
        .name("nectarpilot-kill-switch".to_owned())
        .spawn(move || {
            state.lock_engine().trigger_kill_switch(reason);
        });
    if let Err(err) = spawned {
        tracing::error!(error = %err, "failed to spawn kill switch task");
    }
}

fn handle_tray_menu_event(app: &AppHandle, event: MenuEvent) {
    let id: &str = event.id().as_ref();
    match id {
        MENU_SHOW_MAIN => show_main_window(app),
        MENU_OPEN_DASHBOARD => {
            if let Err(err) = open_secondary_window_for(app, "dashboard") {
                tracing::error!(error = %err, "failed to open dashboard window from tray");
            }
        }
        MENU_OPEN_RELAY => {
            if let Err(err) = open_secondary_window_for(app, "relay") {
                tracing::error!(error = %err, "failed to open relay window from tray");
            }
        }
        MENU_OPEN_STUDIO => {
            if let Err(err) = open_secondary_window_for(app, "studio") {
                tracing::error!(error = %err, "failed to open studio window from tray");
            }
        }
        MENU_KILL_SWITCH => trigger_kill_switch_background(app, "desktop kill switch (tray)"),
        MENU_QUIT => app.exit(0),
        other => tracing::debug!(menu = other, "unhandled tray menu event"),
    }
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = MenuBuilder::new(app)
        .text(MENU_SHOW_MAIN, MENU_LABEL_SHOW_MAIN)
        .text(MENU_OPEN_DASHBOARD, MENU_LABEL_DASHBOARD)
        .text(MENU_OPEN_RELAY, MENU_LABEL_RELAY)
        .text(MENU_OPEN_STUDIO, MENU_LABEL_STUDIO)
        .separator()
        .text(MENU_KILL_SWITCH, MENU_LABEL_KILL_SWITCH)
        .separator()
        .text(MENU_QUIT, MENU_LABEL_QUIT)
        .build()?;

    // Raw RGBA icon generated by scripts/generate_icons.py (no image decoder
    // feature required).
    let tray_icon = Image::new(
        &include_bytes!("../icons/tray-32x32.rgba")[..],
        TRAY_ICON_SIZE,
        TRAY_ICON_SIZE,
    );

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(tray_icon)
        .tooltip("NectarPilot")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(handle_tray_menu_event)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        })
        .build(app)?;

    Ok(())
}

fn shutdown_desktop(app: &AppHandle) {
    let runtime_state = app.state::<DesktopRuntime>();
    if runtime_state.shutting_down.swap(true, Ordering::SeqCst) {
        return;
    }

    if let Ok(mut worker_slot) = runtime_state.hotkey_worker.lock() {
        if let Some(worker) = worker_slot.take() {
            worker.stop();
        }
    }

    app.state::<IpcServerHandle>().shutdown();

    if let Ok(mut runtime_slot) = runtime_state.runtime.lock() {
        if let Some(runtime) = runtime_slot.take() {
            runtime.shutdown_background();
        }
    };
}

// ---------------------------------------------------------------------------
// Tauri invoke commands
// ---------------------------------------------------------------------------

/// Return loopback IPC connection details (`base_url`, `ws_url`, `token`,
/// `port`) to the frontend.
#[tauri::command]
fn get_ipc_connection(connection: State<'_, IpcConnectionInfo>) -> IpcConnectionInfo {
    connection.inner().clone()
}

/// Open (or focus) an allowlisted secondary window.
#[tauri::command]
fn open_secondary_window(app: AppHandle, window: String) -> Result<(), String> {
    open_secondary_window_for(&app, &window)
}

/// Immediately latch the engine kill switch.
#[tauri::command]
fn trigger_kill_switch(state: State<'_, AppState>) -> Result<(), String> {
    state
        .lock_engine()
        .trigger_kill_switch("desktop command kill switch");
    Ok(())
}

/// Return basic, non-sensitive application information.
#[tauri::command]
fn get_app_info(info: State<'_, AppInfo>) -> AppInfo {
    info.inner().clone()
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn main() {
    let config = load_desktop_config();

    let desktop_ipc = match start_desktop_ipc(config.clone()) {
        Ok(ipc) => ipc,
        Err(err) => {
            eprintln!("NectarPilot failed to start loopback IPC: {err}");
            std::process::exit(1);
        }
    };

    let DesktopIpc {
        runtime,
        handle,
        state,
        connection,
    } = desktop_ipc;
    let app_info = AppInfo::new(&config, &connection);
    let hotkey_state = state.clone();

    let app = tauri::Builder::default()
        .manage(connection)
        .manage(state)
        .manage(handle)
        .manage(app_info)
        .manage(DesktopRuntime::new(runtime))
        .invoke_handler(tauri::generate_handler![
            get_ipc_connection,
            open_secondary_window,
            trigger_kill_switch,
            get_app_info,
        ])
        .setup(move |app| {
            #[cfg(windows)]
            {
                match HotkeyWorker::spawn(hotkey_state) {
                    Ok(worker) => {
                        let runtime_state = app.state::<DesktopRuntime>();
                        match runtime_state.hotkey_worker.lock() {
                            Ok(mut slot) => *slot = Some(worker),
                            Err(_) => tracing::error!("hotkey worker state poisoned"),
                        };
                    }
                    Err(err) => {
                        tracing::error!(error = %err, "failed to start global F8 hotkey worker");
                    }
                }
            }
            #[cfg(not(windows))]
            {
                let _ = &hotkey_state;
            }

            setup_tray(app.handle())?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build NectarPilot desktop application");

    app.run(|app_handle, event| {
        if matches!(event, RunEvent::Exit) {
            shutdown_desktop(app_handle);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    fn is_hex_64(token: &str) -> bool {
        token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
    }

    fn http_get_health(addr: SocketAddr, token: &str) -> String {
        let mut stream =
            TcpStream::connect_timeout(&addr, Duration::from_secs(3)).expect("connect to IPC");
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let request = format!(
            "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
            addr.port(),
            token
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    #[test]
    fn start_desktop_ipc_binds_loopback_with_fresh_token_and_shuts_down() {
        let first = start_desktop_ipc(AppConfig::default()).expect("first IPC start");
        let addr = first.handle.addr;
        assert_eq!(addr.ip().to_string(), "127.0.0.1");
        assert_ne!(addr.port(), 0);

        // 256-bit OsRng session token rendered as 64 lowercase hex chars.
        assert!(is_hex_64(&first.handle.token));
        assert_eq!(first.handle.token, first.connection.token);
        assert_eq!(first.state.token, first.handle.token);
        assert_eq!(first.connection.port, addr.port());
        assert_eq!(
            first.connection.base_url,
            format!("http://127.0.0.1:{}", addr.port())
        );
        assert_eq!(
            first.connection.ws_url,
            format!(
                "ws://127.0.0.1:{}/ws/state?token={}",
                addr.port(),
                first.handle.token
            )
        );

        // The server is actually serving loopback HTTP with the bearer token.
        let health = http_get_health(addr, &first.handle.token);
        assert!(
            health.starts_with("HTTP/1.1 200"),
            "unexpected health response: {health}"
        );
        assert!(health.contains("\"loopback_only\":true"));
        assert!(health.contains("\"authenticated\":true"));

        // A second launch gets a different ephemeral port and a fresh token.
        let second = start_desktop_ipc(AppConfig::default()).expect("second IPC start");
        assert_eq!(second.handle.addr.ip().to_string(), "127.0.0.1");
        assert_ne!(second.handle.addr.port(), addr.port());
        assert_ne!(second.handle.token, first.handle.token);
        second.shutdown();

        first.shutdown();

        // Clean shutdown releases the listening socket.
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match TcpListener::bind(addr) {
                Ok(listener) => {
                    drop(listener);
                    break;
                }
                Err(err) => {
                    if Instant::now() >= deadline {
                        panic!("IPC listener did not release {addr}: {err}");
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }

    #[test]
    fn tray_menu_labels_match_contract() {
        assert_eq!(MENU_LABEL_SHOW_MAIN, "Show Main");
        assert_eq!(MENU_LABEL_DASHBOARD, "Compact Dashboard");
        assert_eq!(MENU_LABEL_RELAY, "Squads & Relay");
        assert_eq!(MENU_LABEL_STUDIO, "Profile Studio");
        assert_eq!(MENU_LABEL_KILL_SWITCH, "Kill Switch (F8)");
        assert_eq!(MENU_LABEL_QUIT, "Quit");
    }

    #[test]
    fn tray_menu_ids_are_unique() {
        let ids = [
            MENU_SHOW_MAIN,
            MENU_OPEN_DASHBOARD,
            MENU_OPEN_RELAY,
            MENU_OPEN_STUDIO,
            MENU_KILL_SWITCH,
            MENU_QUIT,
        ];
        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
    }
}
