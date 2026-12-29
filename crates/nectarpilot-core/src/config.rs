use crate::error::CoreError;
use crate::model::HiveColor;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::Path;

pub const CONFIG_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    pub schema_version: u32,
    pub capture: CaptureConfig,
    pub vision: VisionConfig,
    pub gather: GatherConfig,
    pub planters: PlanterConfig,
    pub quests: QuestConfig,
    pub relay: RelayConfig,
    pub remote: RemoteConfig,
    pub telemetry: TelemetryConfig,
    pub safety: SafetyConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            capture: CaptureConfig::default(),
            vision: VisionConfig::default(),
            gather: GatherConfig::default(),
            planters: PlanterConfig::default(),
            quests: QuestConfig::default(),
            relay: RelayConfig::default(),
            remote: RemoteConfig::default(),
            telemetry: TelemetryConfig::default(),
            safety: SafetyConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn from_yaml_str(text: &str) -> Result<Self, CoreError> {
        let config: Self = serde_yaml::from_str(text)?;
        config.validate()?;
        Ok(config)
    }

    pub fn load(path: &Path) -> Result<Self, CoreError> {
        let text = std::fs::read_to_string(path)?;
        Self::from_yaml_str(&text)
    }

    pub fn write_default(path: &Path) -> Result<(), CoreError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let yaml = serde_yaml::to_string(&Self::default())?;
        std::fs::write(path, yaml)?;
        Ok(())
    }

    pub fn validate(&self) -> Result<(), CoreError> {
        if self.schema_version != CONFIG_SCHEMA_VERSION {
            return Err(CoreError::Validation(format!(
                "unsupported schema_version {} (expected {CONFIG_SCHEMA_VERSION})",
                self.schema_version
            )));
        }
        self.capture.validate()?;
        self.vision.validate()?;
        self.gather.validate()?;
        self.planters.validate()?;
        self.quests.validate()?;
        self.relay.validate()?;
        self.remote.validate()?;
        self.telemetry.validate()?;
        self.safety.validate()?;
        Ok(())
    }

    pub fn summary(&self) -> String {
        format!(
            "capture={} (dry_run={}), vision={} (min_conf={:.2}), gather={}/{}, relay={} ({}:{}, allow_lan={}), remote={}, telemetry={}",
            self.capture.backend,
            self.capture.dry_run,
            self.vision.backend,
            self.vision.min_confidence,
            self.gather.mode,
            self.gather.hive_str(),
            self.relay.enabled,
            self.relay.bind_addr,
            self.relay.port,
            self.relay.allow_lan,
            self.remote.enabled,
            self.telemetry.enabled
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CaptureConfig {
    pub backend: String,
    pub target_fps: u32,
    pub detection_fps: u32,
    pub dry_run: bool,
    pub allow_window_capture_fallback: bool,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            backend: "auto".to_owned(),
            target_fps: 30,
            detection_fps: 10,
            dry_run: true,
            allow_window_capture_fallback: true,
        }
    }
}

impl CaptureConfig {
    fn validate(&self) -> Result<(), CoreError> {
        const BACKENDS: &[&str] = &["auto", "mock", "windows", "macos", "linux"];
        if !BACKENDS.contains(&self.backend.as_str()) {
            return Err(CoreError::Validation(format!(
                "capture.backend must be one of {BACKENDS:?}"
            )));
        }
        if !(1..=240).contains(&self.target_fps) {
            return Err(CoreError::Validation(
                "capture.target_fps must be between 1 and 240".to_owned(),
            ));
        }
        if !(1..=120).contains(&self.detection_fps) || self.detection_fps > self.target_fps {
            return Err(CoreError::Validation(
                "capture.detection_fps must be between 1 and 120 and <= target_fps".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VisionConfig {
    pub backend: String,
    pub min_confidence: f32,
    pub max_detections_per_frame: u32,
    pub smoothing_frames: u32,
    pub model_dir: String,
}

impl Default for VisionConfig {
    fn default() -> Self {
        Self {
            backend: "color-blob".to_owned(),
            min_confidence: 0.55,
            max_detections_per_frame: 128,
            smoothing_frames: 2,
            model_dir: "models".to_owned(),
        }
    }
}

impl VisionConfig {
    fn validate(&self) -> Result<(), CoreError> {
        const BACKENDS: &[&str] = &["color-blob", "onnx"];
        if !BACKENDS.contains(&self.backend.as_str()) {
            return Err(CoreError::Validation(format!(
                "vision.backend must be one of {BACKENDS:?}"
            )));
        }
        if !self.min_confidence.is_finite() || !(0.0..=1.0).contains(&self.min_confidence) {
            return Err(CoreError::Validation(
                "vision.min_confidence must be in [0.0, 1.0]".to_owned(),
            ));
        }
        if !(1..=1024).contains(&self.max_detections_per_frame) {
            return Err(CoreError::Validation(
                "vision.max_detections_per_frame must be between 1 and 1024".to_owned(),
            ));
        }
        if self.smoothing_frames > 30 {
            return Err(CoreError::Validation(
                "vision.smoothing_frames must be <= 30".to_owned(),
            ));
        }
        if self.model_dir.trim().is_empty() {
            return Err(CoreError::Validation(
                "vision.model_dir must not be empty".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GatherConfig {
    pub profile: String,
    pub hive: HiveColor,
    pub mode: String,
    pub max_move_distance_px: f32,
    pub movement_tick_ms: u64,
    pub stuck_timeout_seconds: u64,
}

impl Default for GatherConfig {
    fn default() -> Self {
        Self {
            profile: "balanced".to_owned(),
            hive: HiveColor::Blue,
            mode: "balanced".to_owned(),
            max_move_distance_px: 900.0,
            movement_tick_ms: 100,
            stuck_timeout_seconds: 30,
        }
    }
}

impl GatherConfig {
    pub fn hive_str(&self) -> &'static str {
        match self.hive {
            HiveColor::Blue => "blue",
            HiveColor::Red => "red",
            HiveColor::Mixed => "mixed",
        }
    }

    fn validate(&self) -> Result<(), CoreError> {
        const MODES: &[&str] = &["balanced", "eco", "ultra"];
        if !MODES.contains(&self.profile.as_str()) || !MODES.contains(&self.mode.as_str()) {
            return Err(CoreError::Validation(format!(
                "gather.profile and gather.mode must be one of {MODES:?}"
            )));
        }
        if !self.max_move_distance_px.is_finite() || self.max_move_distance_px <= 0.0 {
            return Err(CoreError::Validation(
                "gather.max_move_distance_px must be > 0".to_owned(),
            ));
        }
        if !(10..=5000).contains(&self.movement_tick_ms) {
            return Err(CoreError::Validation(
                "gather.movement_tick_ms must be between 10 and 5000".to_owned(),
            ));
        }
        if !(5..=600).contains(&self.stuck_timeout_seconds) {
            return Err(CoreError::Validation(
                "gather.stuck_timeout_seconds must be between 5 and 600".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlanterConfig {
    pub enabled: bool,
    pub max_planters: u32,
    pub horizon_minutes: u32,
    pub tracks: Vec<PlanterTrackConfig>,
}

impl Default for PlanterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            max_planters: 2,
            horizon_minutes: 240,
            tracks: Vec::new(),
        }
    }
}

impl PlanterConfig {
    fn validate(&self) -> Result<(), CoreError> {
        if !(1..=12).contains(&self.max_planters) {
            return Err(CoreError::Validation(
                "planters.max_planters must be between 1 and 12".to_owned(),
            ));
        }
        if !(5..=1440).contains(&self.horizon_minutes) {
            return Err(CoreError::Validation(
                "planters.horizon_minutes must be between 5 and 1440".to_owned(),
            ));
        }
        if self.enabled && self.tracks.is_empty() {
            return Err(CoreError::Validation(
                "planters.tracks must not be empty when planters.enabled is true".to_owned(),
            ));
        }
        let mut ids = BTreeSet::new();
        for track in &self.tracks {
            if track.id.trim().is_empty() || !ids.insert(track.id.clone()) {
                return Err(CoreError::Validation(
                    "planter track ids must be non-empty and unique".to_owned(),
                ));
            }
            if track.field.trim().is_empty() || track.planter.trim().is_empty() {
                return Err(CoreError::Validation(format!(
                    "planter track {:?} needs non-empty field and planter names",
                    track.id
                )));
            }
            if !(1..=720).contains(&track.cycle_minutes) {
                return Err(CoreError::Validation(format!(
                    "planter track {:?} cycle_minutes must be between 1 and 720",
                    track.id
                )));
            }
            if track.loot_interval_minutes > track.cycle_minutes {
                return Err(CoreError::Validation(format!(
                    "planter track {:?} loot_interval_minutes must be <= cycle_minutes",
                    track.id
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanterTrackConfig {
    pub id: String,
    pub field: String,
    pub planter: String,
    pub cycle_minutes: u32,
    pub loot_interval_minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct QuestConfig {
    pub enabled: bool,
    pub auto_turn_in: bool,
    pub max_active: u32,
}

impl Default for QuestConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_turn_in: true,
            max_active: 3,
        }
    }
}

impl QuestConfig {
    fn validate(&self) -> Result<(), CoreError> {
        if !(1..=10).contains(&self.max_active) {
            return Err(CoreError::Validation(
                "quests.max_active must be between 1 and 10".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RelayConfig {
    pub enabled: bool,
    pub bind_addr: String,
    pub port: u16,
    pub allow_lan: bool,
    pub join_policy: String,
    pub max_members: u16,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_addr: "127.0.0.1".to_owned(),
            port: 39123,
            allow_lan: false,
            join_policy: "approval".to_owned(),
            max_members: 8,
        }
    }
}

impl RelayConfig {
    fn validate(&self) -> Result<(), CoreError> {
        const POLICIES: &[&str] = &["open", "approval", "trusted_only"];
        if !POLICIES.contains(&self.join_policy.as_str()) {
            return Err(CoreError::Validation(format!(
                "relay.join_policy must be one of {POLICIES:?}"
            )));
        }
        if self.port < 1024 {
            return Err(CoreError::Validation(
                "relay.port must be >= 1024".to_owned(),
            ));
        }
        if !(1..=64).contains(&self.max_members) {
            return Err(CoreError::Validation(
                "relay.max_members must be between 1 and 64".to_owned(),
            ));
        }
        validate_bind_addr("relay.bind_addr", &self.bind_addr, self.allow_lan)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RemoteConfig {
    pub enabled: bool,
    pub require_session_approval: bool,
    pub allow_web_ui: bool,
    pub bind_addr: String,
    pub port: u16,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            require_session_approval: true,
            allow_web_ui: true,
            bind_addr: "127.0.0.1".to_owned(),
            port: 39124,
        }
    }
}

impl RemoteConfig {
    fn validate(&self) -> Result<(), CoreError> {
        if self.enabled && !self.require_session_approval {
            return Err(CoreError::Validation(
                "remote control requires per-session approval; require_session_approval cannot be false"
                    .to_owned(),
            ));
        }
        if self.port < 1024 {
            return Err(CoreError::Validation(
                "remote.port must be >= 1024".to_owned(),
            ));
        }
        validate_bind_addr("remote.bind_addr", &self.bind_addr, false)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct TelemetryConfig {
    pub enabled: bool,
    pub crash_reports: bool,
    pub anonymous_metrics: bool,
}

impl TelemetryConfig {
    fn validate(&self) -> Result<(), CoreError> {
        if !self.enabled && (self.crash_reports || self.anonymous_metrics) {
            return Err(CoreError::Validation(
                "telemetry sub-switches require telemetry.enabled=true".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SafetyConfig {
    pub dry_run_default: bool,
    pub enable_kill_switch: bool,
    pub kill_switch_hotkey: String,
    pub max_consecutive_errors: u32,
    pub max_actions_per_minute: u32,
}

impl Default for SafetyConfig {
    fn default() -> Self {
        Self {
            dry_run_default: true,
            enable_kill_switch: true,
            kill_switch_hotkey: "F8".to_owned(),
            max_consecutive_errors: 5,
            max_actions_per_minute: 600,
        }
    }
}

impl SafetyConfig {
    fn validate(&self) -> Result<(), CoreError> {
        if self.kill_switch_hotkey.trim().is_empty() {
            return Err(CoreError::Validation(
                "safety.kill_switch_hotkey must not be empty".to_owned(),
            ));
        }
        if !(1..=100).contains(&self.max_consecutive_errors) {
            return Err(CoreError::Validation(
                "safety.max_consecutive_errors must be between 1 and 100".to_owned(),
            ));
        }
        if !(1..=100_000).contains(&self.max_actions_per_minute) {
            return Err(CoreError::Validation(
                "safety.max_actions_per_minute must be between 1 and 100000".to_owned(),
            ));
        }
        Ok(())
    }
}

fn validate_bind_addr(field: &str, addr: &str, allow_lan: bool) -> Result<(), CoreError> {
    if addr.eq_ignore_ascii_case("localhost") {
        return Ok(());
    }
    let parsed = addr.parse::<IpAddr>().map_err(|_| {
        CoreError::Validation(format!(
            "{field} must be an IP address or 'localhost', got {addr:?}"
        ))
    })?;
    if !allow_lan && !parsed.is_loopback() {
        return Err(CoreError::Validation(format!(
            "{field} must be loopback unless LAN access is explicitly enabled (got {addr})"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT_YAML: &str = include_str!("../../../config/default.yaml");

    #[test]
    fn default_config_parses_and_validates() {
        let config = AppConfig::from_yaml_str(DEFAULT_YAML).unwrap();
        assert_eq!(config.schema_version, CONFIG_SCHEMA_VERSION);
        assert!(config.capture.dry_run);
        assert!(!config.relay.enabled);
        assert!(!config.remote.enabled);
        assert!(!config.telemetry.enabled);
    }

    #[test]
    fn lan_bind_requires_opt_in() {
        let yaml = DEFAULT_YAML.replace("bind_addr: 127.0.0.1", "bind_addr: 0.0.0.0");
        let err = AppConfig::from_yaml_str(&yaml).unwrap_err();
        assert!(err.to_string().contains("allow_lan") || err.to_string().contains("loopback"));
    }

    #[test]
    fn remote_requires_session_approval() {
        let yaml = DEFAULT_YAML.replace(
            "require_session_approval: true",
            "require_session_approval: false",
        );
        let mut config = AppConfig::from_yaml_str(&yaml).unwrap();
        config.remote.enabled = true;
        assert!(config.validate().is_err());
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let yaml = format!("{DEFAULT_YAML}\nunknown_top_level: true\n");
        assert!(AppConfig::from_yaml_str(&yaml).is_err());
    }
}
