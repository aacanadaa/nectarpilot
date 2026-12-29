//! Configuration, serializable DTOs, and secondary window specifications for
//! the NectarPilot native desktop shell.
//!
//! Everything in this module is UI/IPC agnostic so it can be unit tested
//! without spinning up a Tauri event loop.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use nectarpilot_core::persistence::{config_dir, load_yaml_or_quarantine};
use nectarpilot_core::AppConfig;
use serde::{Deserialize, Serialize};

/// File name of the YAML configuration inside the NectarPilot config dir.
pub const CONFIG_FILE_NAME: &str = "config.yaml";

/// Connection details for the in-process loopback IPC server.
///
/// Serialized to the frontend as:
/// `{ "base_url", "ws_url", "token", "port" }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcConnectionInfo {
    pub base_url: String,
    pub ws_url: String,
    pub token: String,
    pub port: u16,
}

impl IpcConnectionInfo {
    /// Build connection info from the bound loopback endpoint, the freshly
    /// generated session token, and the authenticated WebSocket URL.
    pub fn from_endpoint(
        addr: SocketAddr,
        token: impl Into<String>,
        ws_url: impl Into<String>,
    ) -> Self {
        Self {
            base_url: format!("http://{addr}"),
            ws_url: ws_url.into(),
            token: token.into(),
            port: addr.port(),
        }
    }
}

/// Non-sensitive runtime information exposed to the frontend and diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub version: String,
    pub dry_run_default: bool,
    pub ipc_url: String,
    pub ipc_port: u16,
    pub platform: String,
}

impl AppInfo {
    pub fn new(config: &AppConfig, connection: &IpcConnectionInfo) -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            dry_run_default: config.safety.dry_run_default,
            ipc_url: connection.base_url.clone(),
            ipc_port: connection.port,
            platform: std::env::consts::OS.to_owned(),
        }
    }
}

/// Static specification of one of the secondary desktop windows.
///
/// Only these allowlisted windows can be opened from the tray, the frontend
/// command, or anywhere else in the shell. Unknown names (including path
/// traversal attempts) are rejected by [`SecondaryWindowSpec::from_name`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecondaryWindowSpec {
    pub name: &'static str,
    pub label: &'static str,
    pub title: &'static str,
    pub url: &'static str,
    pub width: u32,
    pub height: u32,
}

impl SecondaryWindowSpec {
    pub const DASHBOARD: Self = Self {
        name: "dashboard",
        label: "dashboard",
        title: "NectarPilot — Compact Dashboard",
        url: "index.html?window=dashboard",
        width: 440,
        height: 680,
    };

    pub const RELAY: Self = Self {
        name: "relay",
        label: "relay",
        title: "NectarPilot — Squads & Relay",
        url: "index.html?window=relay",
        width: 920,
        height: 680,
    };

    pub const STUDIO: Self = Self {
        name: "studio",
        label: "studio",
        title: "NectarPilot — Profile Studio & Test Bench",
        url: "index.html?window=studio",
        width: 1200,
        height: 760,
    };

    /// Resolve an allowlisted window name. Any other value is rejected.
    pub fn from_name(name: &str) -> Result<Self, String> {
        match name {
            "dashboard" => Ok(Self::DASHBOARD),
            "relay" => Ok(Self::RELAY),
            "studio" => Ok(Self::STUDIO),
            other => Err(format!(
                "unknown secondary window '{other}' (expected dashboard, relay, or studio)"
            )),
        }
    }
}

/// Default path for the desktop configuration file.
pub fn desktop_config_path() -> PathBuf {
    config_dir(None).join(CONFIG_FILE_NAME)
}

/// Load `AppConfig` from `path`, falling back to defaults when the file is
/// missing, corrupt, or unreadable. Corrupt files are quarantined by
/// [`load_yaml_or_quarantine`].
pub fn load_config_from_path(path: &Path) -> AppConfig {
    match load_yaml_or_quarantine::<AppConfig>(path) {
        Ok((config, quarantined)) => {
            if let Some(quarantined) = quarantined {
                tracing::warn!(
                    path = %quarantined.display(),
                    "quarantined corrupt NectarPilot config; using defaults"
                );
            }
            config
        }
        Err(err) => {
            tracing::warn!(
                error = %err,
                path = %path.display(),
                "failed to load NectarPilot config; using defaults"
            );
            AppConfig::default()
        }
    }
}

/// Load the desktop configuration from the standard config directory.
pub fn load_desktop_config() -> AppConfig {
    load_config_from_path(&desktop_config_path())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const EXPECTED_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' ws://127.0.0.1:* http://127.0.0.1:* ipc: http://ipc.localhost;";

    fn crate_path(relative: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
    }

    #[test]
    fn tauri_config_parses_with_strict_csp_and_no_remote_origins() {
        let raw = include_str!("../tauri.conf.json");
        let config: Value = serde_json::from_str(raw).expect("tauri.conf.json must parse");

        assert_eq!(config["productName"], "NectarPilot");
        assert_eq!(config["version"], "0.1.0");
        assert_eq!(config["identifier"], "org.nectarpilot.desktop");
        assert_eq!(config["build"]["frontendDist"], "../../ui/dist");
        assert!(config["build"].get("devUrl").is_none());
        assert!(config.get("plugins").is_none());

        let csp = config["app"]["security"]["csp"]
            .as_str()
            .expect("app.security.csp must be a string");
        assert_eq!(csp, EXPECTED_CSP);
        assert!(csp.contains("default-src 'self'"));
        assert!(csp.contains("script-src 'self'"));
        assert!(!csp.contains("unsafe-eval"));
        assert!(!csp.to_ascii_lowercase().contains("cdn"));

        // Only loopback / IPC origins may use http:// inside the CSP.
        let stripped = csp
            .replace("http://127.0.0.1:*", "")
            .replace("http://ipc.localhost", "");
        assert!(!stripped.contains("http://"), "remote http origin in CSP");
        assert!(!stripped.contains("https://"), "remote https origin in CSP");
        assert!(!csp.contains("0.0.0.0"));

        let mut without_csp = config.clone();
        without_csp["app"]["security"]["csp"] = Value::String(String::new());
        let serialized = without_csp.to_string();
        assert!(!serialized.contains("http://"), "remote URL outside CSP");
        assert!(!serialized.contains("https://"), "remote URL outside CSP");

        let main_window = &config["app"]["windows"][0];
        assert_eq!(main_window["label"], "main");
        assert_eq!(main_window["title"], "NectarPilot");
        assert_eq!(main_window["width"], 1280);
        assert_eq!(main_window["height"], 820);
        assert_eq!(main_window["minWidth"], 960);
        assert_eq!(main_window["minHeight"], 640);

        let icons = config["bundle"]["icon"]
            .as_array()
            .expect("bundle.icon must be an array");
        for required in [
            "icons/32x32.png",
            "icons/128x128.png",
            "icons/128x128@2x.png",
            "icons/icon.ico",
        ] {
            assert!(
                icons.iter().any(|icon| icon.as_str() == Some(required)),
                "bundle.icon missing {required}"
            );
        }
    }

    #[test]
    fn capabilities_request_only_minimal_permissions() {
        let raw = include_str!("../capabilities/default.json");
        let capabilities: Value =
            serde_json::from_str(raw).expect("capabilities/default.json must parse");

        let windows: Vec<&str> = capabilities["windows"]
            .as_array()
            .expect("windows array")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for label in ["main", "dashboard", "relay", "studio"] {
            assert!(
                windows.contains(&label),
                "capability missing window {label}"
            );
        }

        let permissions: Vec<&str> = capabilities["permissions"]
            .as_array()
            .expect("permissions array")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for required in [
            "core:default",
            "core:window:allow-show",
            "core:window:allow-set-focus",
            "core:window:allow-close",
        ] {
            assert!(
                permissions.contains(&required),
                "capability missing permission {required}"
            );
        }
        // No broad shell / fs / http capabilities are granted to the webview.
        for permission in &permissions {
            assert!(
                permission.starts_with("core:"),
                "unexpected non-core capability {permission}"
            );
        }
    }

    #[test]
    fn secondary_window_specs_map_known_windows_and_reject_unknown() {
        let dashboard = SecondaryWindowSpec::from_name("dashboard").unwrap();
        assert_eq!(dashboard.name, "dashboard");
        assert_eq!(dashboard.label, "dashboard");
        assert_eq!(dashboard.title, "NectarPilot — Compact Dashboard");
        assert_eq!(dashboard.url, "index.html?window=dashboard");
        assert_eq!((dashboard.width, dashboard.height), (440, 680));

        let relay = SecondaryWindowSpec::from_name("relay").unwrap();
        assert_eq!(relay.label, "relay");
        assert_eq!(relay.title, "NectarPilot — Squads & Relay");
        assert_eq!(relay.url, "index.html?window=relay");
        assert_eq!((relay.width, relay.height), (920, 680));

        let studio = SecondaryWindowSpec::from_name("studio").unwrap();
        assert_eq!(studio.label, "studio");
        assert_eq!(studio.title, "NectarPilot — Profile Studio & Test Bench");
        assert_eq!(studio.url, "index.html?window=studio");
        assert_eq!((studio.width, studio.height), (1200, 760));

        for bad in [
            "",
            "unknown",
            "../evil",
            "dashboard/../../evil",
            "..\\evil",
            "dashboard ",
            " dashboard",
            "DASHBOARD",
            "main",
            "dashboard?window=relay",
            "/etc/passwd",
            "studio\n",
        ] {
            assert!(
                SecondaryWindowSpec::from_name(bad).is_err(),
                "expected {bad:?} to be rejected"
            );
        }
    }

    #[test]
    fn ipc_connection_info_serializes_exact_keys() {
        let token = "ab".repeat(32);
        let addr: SocketAddr = "127.0.0.1:43123".parse().unwrap();
        let ws_url = format!("ws://127.0.0.1:43123/ws/state?token={token}");
        let info = IpcConnectionInfo::from_endpoint(addr, token.clone(), ws_url.clone());

        assert_eq!(info.base_url, "http://127.0.0.1:43123");
        assert_eq!(info.ws_url, ws_url);
        assert_eq!(info.token, token);
        assert_eq!(info.port, 43123);

        let value = serde_json::to_value(&info).unwrap();
        let object = value.as_object().expect("serializes to object");
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["base_url", "port", "token", "ws_url"]);
        assert_eq!(object["base_url"], "http://127.0.0.1:43123");
        assert_eq!(object["ws_url"], ws_url);
        assert_eq!(object["token"], token);
        assert_eq!(object["port"], 43123);

        let roundtrip: IpcConnectionInfo = serde_json::from_value(value).unwrap();
        assert_eq!(roundtrip, info);
    }

    #[test]
    fn app_info_reports_defaults_and_loopback_endpoint() {
        let config = AppConfig::default();
        let connection = IpcConnectionInfo::from_endpoint(
            "127.0.0.1:50001".parse().unwrap(),
            "cd".repeat(32),
            "ws://127.0.0.1:50001/ws/state?token=cd",
        );
        let info = AppInfo::new(&config, &connection);
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
        assert!(info.dry_run_default);
        assert_eq!(info.ipc_url, "http://127.0.0.1:50001");
        assert_eq!(info.ipc_port, 50001);
        assert_eq!(info.platform, std::env::consts::OS);

        let value = serde_json::to_value(&info).unwrap();
        let object = value.as_object().unwrap();
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "dry_run_default",
                "ipc_port",
                "ipc_url",
                "platform",
                "version"
            ]
        );
    }

    #[test]
    fn icon_assets_have_valid_headers_and_expected_dimensions() {
        for (name, width, height) in [
            ("32x32.png", 32u32, 32u32),
            ("128x128.png", 128, 128),
            ("128x128@2x.png", 256, 256),
            ("icon.png", 512, 512),
        ] {
            let bytes = std::fs::read(crate_path(&format!("icons/{name}"))).expect("read PNG icon");
            assert!(bytes.len() > 64, "{name} is too small");
            assert_eq!(&bytes[..8], &b"\x89PNG\r\n\x1a\n"[..], "{name} PNG magic");
            let actual_width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
            let actual_height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
            assert_eq!(
                (actual_width, actual_height),
                (width, height),
                "{name} size"
            );
        }

        let ico = std::fs::read(crate_path("icons/icon.ico")).expect("read ICO icon");
        assert!(ico.len() > 64, "icon.ico is too small");
        assert_eq!(&ico[..4], &[0x00, 0x00, 0x01, 0x00][..], "ICO magic");
        let image_count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        assert!(image_count >= 4, "icon.ico should bundle multiple sizes");

        let tray = std::fs::read(crate_path("icons/tray-32x32.rgba")).expect("read tray RGBA");
        assert_eq!(tray.len(), 32 * 32 * 4);
    }

    #[test]
    fn load_config_from_path_defaults_when_missing_and_quarantines_corrupt() {
        let missing = crate_path("target-test-does-not-exist").join("config.yaml");
        let missing_config = load_config_from_path(&missing);
        assert_eq!(missing_config, AppConfig::default());

        let test_dir = std::env::temp_dir().join(format!(
            "nectarpilot-desktop-config-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&test_dir);
        std::fs::create_dir_all(&test_dir).unwrap();
        let path = test_dir.join("config.yaml");
        std::fs::write(&path, "not: [valid: yaml: config").unwrap();

        let config = load_config_from_path(&path);
        assert_eq!(config, AppConfig::default());
        assert!(!path.exists(), "corrupt config must be quarantined");
        let entries: Vec<String> = std::fs::read_dir(&test_dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            entries
                .iter()
                .any(|name| name.starts_with("config.yaml.corrupt-")),
            "expected quarantine file, found {entries:?}"
        );
        let _ = std::fs::remove_dir_all(&test_dir);
    }
}
