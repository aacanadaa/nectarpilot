use crate::error::CoreError;
use crate::model::HiveColor;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::path::Path;

pub const CONFIG_SCHEMA_VERSION: u32 = 1;

/// Placeholder used by redaction utilities; validation accepts it in secret
/// URL fields so sanitized presets can be re-imported.
pub const REDACTED_PLACEHOLDER: &str = "[REDACTED]";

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
    #[serde(default)]
    pub graphics: GraphicsConfig,
    #[serde(default)]
    pub hotkeys: HotkeysConfig,
    #[serde(default)]
    pub appearance: AppearanceConfig,
    #[serde(default)]
    pub dispensers: DispensersConfig,
    #[serde(default)]
    pub kill: KillConfig,
    #[serde(default)]
    pub buffs: BuffsConfig,
    #[serde(default)]
    pub tools: ToolsConfig,
    #[serde(default)]
    pub join: JoinConfig,
    #[serde(default)]
    pub discord: DiscordConfig,
    #[serde(default)]
    pub diagnostics: DiagnosticsConfig,
    #[serde(default)]
    pub presets: BTreeMap<String, PresetConfig>,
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
            graphics: GraphicsConfig::default(),
            hotkeys: HotkeysConfig::default(),
            appearance: AppearanceConfig::default(),
            dispensers: DispensersConfig::default(),
            kill: KillConfig::default(),
            buffs: BuffsConfig::default(),
            tools: ToolsConfig::default(),
            join: JoinConfig::default(),
            discord: DiscordConfig::default(),
            diagnostics: DiagnosticsConfig::default(),
            presets: BTreeMap::new(),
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
        self.graphics.validate()?;
        self.hotkeys.validate()?;
        self.appearance.validate()?;
        self.dispensers.validate()?;
        self.kill.validate()?;
        self.buffs.validate()?;
        self.tools.validate()?;
        self.join.validate()?;
        self.discord.validate()?;
        self.diagnostics.validate()?;
        for (name, preset) in &self.presets {
            if name.trim().is_empty() {
                return Err(CoreError::Validation(
                    "preset names must not be empty".to_owned(),
                ));
            }
            preset
                .validate()
                .map_err(|error| CoreError::Validation(format!("preset {name:?}: {error}")))?;
        }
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

/// Toggles for which quest givers are accepted when quest automation runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct QuestBearsConfig {
    pub polar_bear: bool,
    pub black_bear: bool,
    pub brown_bear: bool,
    pub mother_bear: bool,
    pub panda_bear: bool,
    pub spirit_bear: bool,
    pub riley_bee: bool,
    pub bucko_bee: bool,
}

impl Default for QuestBearsConfig {
    fn default() -> Self {
        Self {
            polar_bear: true,
            black_bear: true,
            brown_bear: true,
            mother_bear: true,
            panda_bear: true,
            spirit_bear: true,
            riley_bee: true,
            bucko_bee: true,
        }
    }
}

impl QuestBearsConfig {
    fn validate(&self) -> Result<(), CoreError> {
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct QuestConfig {
    pub enabled: bool,
    pub auto_turn_in: bool,
    pub max_active: u32,
    pub priority: String,
    pub interrupt: bool,
    pub use_gumdrops: bool,
    pub bears: QuestBearsConfig,
    pub skip_quests: BTreeMap<String, Vec<String>>,
}

impl Default for QuestConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_turn_in: true,
            max_active: 3,
            priority: "normal".to_owned(),
            interrupt: false,
            use_gumdrops: false,
            bears: QuestBearsConfig::default(),
            skip_quests: BTreeMap::new(),
        }
    }
}

impl QuestConfig {
    fn validate(&self) -> Result<(), CoreError> {
        const PRIORITIES: &[&str] = &["low", "normal", "high"];
        if !PRIORITIES.contains(&self.priority.as_str()) {
            return Err(CoreError::Validation(format!(
                "quests.priority must be one of {PRIORITIES:?}"
            )));
        }
        if !(1..=10).contains(&self.max_active) {
            return Err(CoreError::Validation(
                "quests.max_active must be between 1 and 10".to_owned(),
            ));
        }
        self.bears.validate()?;
        for (bear, skipped) in &self.skip_quests {
            if bear.trim().is_empty() {
                return Err(CoreError::Validation(
                    "quests.skip_quests keys must not be empty".to_owned(),
                ));
            }
            for quest in skipped {
                if quest.trim().is_empty() {
                    return Err(CoreError::Validation(format!(
                        "quests.skip_quests[{bear:?}] entries must not be empty"
                    )));
                }
            }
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
    pub mode: String,
    pub self_hosted_url: Option<String>,
    pub auto_start: bool,
    pub auto_connect: bool,
    pub mdns_discovery: bool,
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
            mode: "local".to_owned(),
            self_hosted_url: None,
            auto_start: false,
            auto_connect: false,
            mdns_discovery: false,
        }
    }
}

impl RelayConfig {
    fn validate(&self) -> Result<(), CoreError> {
        const POLICIES: &[&str] = &["open", "approval", "trusted_only"];
        const MODES: &[&str] = &["internal", "local", "self_hosted"];
        if !POLICIES.contains(&self.join_policy.as_str()) {
            return Err(CoreError::Validation(format!(
                "relay.join_policy must be one of {POLICIES:?}"
            )));
        }
        if !MODES.contains(&self.mode.as_str()) {
            return Err(CoreError::Validation(format!(
                "relay.mode must be one of {MODES:?}"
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
        validate_bind_addr("relay.bind_addr", &self.bind_addr, self.allow_lan)?;
        match &self.self_hosted_url {
            Some(url) => {
                validate_relay_url(url)?;
            }
            None => {
                if self.mode == "self_hosted" {
                    return Err(CoreError::Validation(
                        "relay.self_hosted_url is required when relay.mode is self_hosted"
                            .to_owned(),
                    ));
                }
            }
        }
        Ok(())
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

// ---------------------------------------------------------------------------
// Rich domain sections (Wave 1 schemas)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GraphicsConfig {
    pub preferred_capture_mode: String,
    pub detection_frame_rate: u32,
    pub roblox_fps: u32,
    pub virtual_monitor_resolution: String,
    pub ui_suspension_disabled: bool,
    pub disable_cursor_return: bool,
    pub memory_diagnostics_deep: bool,
    pub linux_gpu: String,
}

impl Default for GraphicsConfig {
    fn default() -> Self {
        Self {
            preferred_capture_mode: "auto".to_owned(),
            detection_frame_rate: 10,
            roblox_fps: 60,
            virtual_monitor_resolution: "1920x1080".to_owned(),
            ui_suspension_disabled: false,
            disable_cursor_return: false,
            memory_diagnostics_deep: false,
            linux_gpu: "auto".to_owned(),
        }
    }
}

impl GraphicsConfig {
    fn validate(&self) -> Result<(), CoreError> {
        const MODES: &[&str] = &["auto", "wgc", "dxgi", "bitblt", "print_window"];
        if !MODES.contains(&self.preferred_capture_mode.as_str()) {
            return Err(CoreError::Validation(format!(
                "graphics.preferred_capture_mode must be one of {MODES:?}"
            )));
        }
        if !(1..=240).contains(&self.detection_frame_rate) {
            return Err(CoreError::Validation(
                "graphics.detection_frame_rate must be between 1 and 240".to_owned(),
            ));
        }
        if !(1..=360).contains(&self.roblox_fps) {
            return Err(CoreError::Validation(
                "graphics.roblox_fps must be between 1 and 360".to_owned(),
            ));
        }
        validate_resolution(&self.virtual_monitor_resolution)?;
        if self.linux_gpu.trim().is_empty() {
            return Err(CoreError::Validation(
                "graphics.linux_gpu must not be empty".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct HotkeySequence {
    pub id: String,
    pub action: String,
    pub sequence: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HotkeysConfig {
    pub start: String,
    pub pause: String,
    pub stop: String,
    pub kill_switch: String,
    pub custom_sequences: Vec<HotkeySequence>,
}

impl Default for HotkeysConfig {
    fn default() -> Self {
        Self {
            start: "F1".to_owned(),
            pause: "F2".to_owned(),
            stop: "F3".to_owned(),
            kill_switch: "F8".to_owned(),
            custom_sequences: Vec::new(),
        }
    }
}

impl HotkeysConfig {
    fn validate(&self) -> Result<(), CoreError> {
        for (field, value) in [
            ("start", &self.start),
            ("pause", &self.pause),
            ("stop", &self.stop),
            ("kill_switch", &self.kill_switch),
        ] {
            if value.trim().is_empty() {
                return Err(CoreError::Validation(format!(
                    "hotkeys.{field} must not be empty"
                )));
            }
        }
        let mut ids = BTreeSet::new();
        for custom in &self.custom_sequences {
            if custom.id.trim().is_empty() || !ids.insert(custom.id.clone()) {
                return Err(CoreError::Validation(
                    "hotkeys.custom_sequences ids must be non-empty and unique".to_owned(),
                ));
            }
            if custom.action.trim().is_empty() || custom.sequence.trim().is_empty() {
                return Err(CoreError::Validation(format!(
                    "hotkeys.custom_sequences {:?} needs non-empty action and sequence",
                    custom.id
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppearanceConfig {
    pub theme: String,
    pub color_scheme: String,
    pub always_on_top: bool,
    pub background_opacity: f32,
    pub font_family: String,
    pub reduced_motion: bool,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            theme: "dark".to_owned(),
            color_scheme: "amber".to_owned(),
            always_on_top: false,
            background_opacity: 0.95,
            font_family: "system".to_owned(),
            reduced_motion: false,
        }
    }
}

impl AppearanceConfig {
    fn validate(&self) -> Result<(), CoreError> {
        const THEMES: &[&str] = &["dark", "light", "system"];
        if !THEMES.contains(&self.theme.as_str()) {
            return Err(CoreError::Validation(format!(
                "appearance.theme must be one of {THEMES:?}"
            )));
        }
        if self.color_scheme.trim().is_empty() {
            return Err(CoreError::Validation(
                "appearance.color_scheme must not be empty".to_owned(),
            ));
        }
        if !self.background_opacity.is_finite() || !(0.1..=1.0).contains(&self.background_opacity) {
            return Err(CoreError::Validation(
                "appearance.background_opacity must be in [0.1, 1.0]".to_owned(),
            ));
        }
        if self.font_family.trim().is_empty() {
            return Err(CoreError::Validation(
                "appearance.font_family must not be empty".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct DispenserConfig {
    pub enabled: bool,
    pub gather_tokens: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct MemoryMatchGameConfig {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct MemoryMatchConfig {
    pub basic: MemoryMatchGameConfig,
    pub extreme: MemoryMatchGameConfig,
    pub winter: MemoryMatchGameConfig,
    pub mega: MemoryMatchGameConfig,
    pub disabled_loot: Vec<String>,
    pub high_priority_loot: Vec<String>,
}

impl MemoryMatchConfig {
    fn validate(&self) -> Result<(), CoreError> {
        validate_string_list("dispensers.memory_match.disabled_loot", &self.disabled_loot)?;
        validate_string_list(
            "dispensers.memory_match.high_priority_loot",
            &self.high_priority_loot,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct DispensersConfig {
    pub wealth_clock: DispenserConfig,
    pub blueberry: DispenserConfig,
    pub strawberry: DispenserConfig,
    pub coconut: DispenserConfig,
    pub glue: DispenserConfig,
    pub royal_jelly: DispenserConfig,
    pub honeystorm: DispenserConfig,
    pub sticker_printer: DispenserConfig,
    pub beesmas: DispenserConfig,
    pub memory_match: MemoryMatchConfig,
}

impl DispensersConfig {
    fn validate(&self) -> Result<(), CoreError> {
        self.memory_match.validate()
    }
}

/// Known bug-run targets (used for map defaults and validation).
pub const KNOWN_BUGS: &[&str] = &[
    "ladybug",
    "rhino_beetle",
    "mantis",
    "spider",
    "scorpion",
    "werewolf",
];

/// Known boss-run targets.
pub const KNOWN_BOSSES: &[&str] = &["stump_snail", "mondo_chick"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BugRunConfig {
    pub enabled: bool,
    pub loot: bool,
    pub min_time_secs: u32,
    pub enabled_fields: Vec<String>,
}

impl Default for BugRunConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            loot: true,
            min_time_secs: 0,
            enabled_fields: Vec::new(),
        }
    }
}

impl BugRunConfig {
    fn validate(&self, bug: &str) -> Result<(), CoreError> {
        if self.min_time_secs > 3600 {
            return Err(CoreError::Validation(format!(
                "kill.bug_run[{bug:?}].min_time_secs must be <= 3600"
            )));
        }
        validate_string_list(
            &format!("kill.bug_run[{bug:?}].enabled_fields"),
            &self.enabled_fields,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BossRunConfig {
    pub enabled: bool,
    pub loot: bool,
    pub min_time_secs: u32,
}

impl Default for BossRunConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            loot: true,
            min_time_secs: 0,
        }
    }
}

impl BossRunConfig {
    fn validate(&self, boss: &str) -> Result<(), CoreError> {
        if self.min_time_secs > 3600 {
            return Err(CoreError::Validation(format!(
                "kill.bosses[{boss:?}].min_time_secs must be <= 3600"
            )));
        }
        Ok(())
    }
}

fn default_bug_run() -> BTreeMap<String, BugRunConfig> {
    KNOWN_BUGS
        .iter()
        .map(|bug| ((*bug).to_owned(), BugRunConfig::default()))
        .collect()
}

fn default_bosses() -> BTreeMap<String, BossRunConfig> {
    KNOWN_BOSSES
        .iter()
        .map(|boss| ((*boss).to_owned(), BossRunConfig::default()))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KillConfig {
    pub bug_run: BTreeMap<String, BugRunConfig>,
    pub bosses: BTreeMap<String, BossRunConfig>,
}

impl Default for KillConfig {
    fn default() -> Self {
        Self {
            bug_run: default_bug_run(),
            bosses: default_bosses(),
        }
    }
}

impl KillConfig {
    fn validate(&self) -> Result<(), CoreError> {
        for (bug, config) in &self.bug_run {
            if !KNOWN_BUGS.contains(&bug.as_str()) {
                return Err(CoreError::Validation(format!(
                    "unknown bug {bug:?} in kill.bug_run"
                )));
            }
            config.validate(bug)?;
        }
        for (boss, config) in &self.bosses {
            if !KNOWN_BOSSES.contains(&boss.as_str()) {
                return Err(CoreError::Validation(format!(
                    "unknown boss {boss:?} in kill.bosses"
                )));
            }
            config.validate(boss)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct HqBoosterConfig {
    pub red: bool,
    pub blue: bool,
    pub mountain: bool,
    pub gather_boosted_field: bool,
    pub stagger_boosts: bool,
    pub restricted_fields: Vec<String>,
}

impl HqBoosterConfig {
    fn validate(&self) -> Result<(), CoreError> {
        validate_string_list(
            "buffs.hq_booster.restricted_fields",
            &self.restricted_fields,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StickerStackConfig {
    pub enabled: bool,
    pub use_tickets: bool,
    pub use_stickers: bool,
    pub interrupt: bool,
    pub stack_time_secs: u32,
    pub auto_detect: bool,
}

impl Default for StickerStackConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            use_tickets: true,
            use_stickers: true,
            interrupt: false,
            stack_time_secs: 4200,
            auto_detect: true,
        }
    }
}

impl StickerStackConfig {
    fn validate(&self) -> Result<(), CoreError> {
        if !(1..=86_400).contains(&self.stack_time_secs) {
            return Err(CoreError::Validation(
                "buffs.sticker_stack.stack_time_secs must be between 1 and 86400".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct HotbarConfig {
    pub slot1: String,
    pub slot2: String,
    pub slot3: String,
    pub slot4: String,
    pub slot5: String,
    pub slot6: String,
    pub slot7: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct BuffsConfig {
    pub hq_booster: HqBoosterConfig,
    pub sticker_stack: StickerStackConfig,
    pub wind_shrine: bool,
    pub hotbar: HotbarConfig,
}

impl BuffsConfig {
    fn validate(&self) -> Result<(), CoreError> {
        self.hq_booster.validate()?;
        self.sticker_stack.validate()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct JellyToolConfig {
    pub enabled: bool,
    pub require_mutation: bool,
    pub bee_types: Vec<String>,
    pub mutations: Vec<String>,
    pub stop_gifted: bool,
    pub stop_mythic: bool,
}

impl JellyToolConfig {
    fn validate(&self) -> Result<(), CoreError> {
        validate_string_list("tools.jelly_tool.bee_types", &self.bee_types)?;
        validate_string_list("tools.jelly_tool.mutations", &self.mutations)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerHopConfig {
    pub enabled: bool,
    pub join_empty: bool,
    pub stop_at_night: bool,
    pub max_hops: u32,
}

impl Default for ServerHopConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            join_empty: false,
            stop_at_night: true,
            max_hops: 0,
        }
    }
}

impl ServerHopConfig {
    fn validate(&self) -> Result<(), CoreError> {
        if self.max_hops > 10_000 {
            return Err(CoreError::Validation(
                "tools.server_hop.max_hops must be <= 10000".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VicHopConfig {
    pub enabled: bool,
    pub role: String,
    pub server_hop: bool,
    pub hop_timeout_secs: u32,
    pub claim_hive: bool,
}

impl Default for VicHopConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            role: "main".to_owned(),
            server_hop: false,
            hop_timeout_secs: 30,
            claim_hive: false,
        }
    }
}

impl VicHopConfig {
    fn validate(&self) -> Result<(), CoreError> {
        const ROLES: &[&str] = &["main", "searcher"];
        if !ROLES.contains(&self.role.as_str()) {
            return Err(CoreError::Validation(format!(
                "tools.vic_hop.role must be one of {ROLES:?}"
            )));
        }
        if !(1..=600).contains(&self.hop_timeout_secs) {
            return Err(CoreError::Validation(
                "tools.vic_hop.hop_timeout_secs must be between 1 and 600".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MondoHopConfig {
    pub enabled: bool,
    pub role: String,
    pub loot_seconds: u32,
    pub loot_ai: bool,
    pub loot_priority: Vec<String>,
}

impl Default for MondoHopConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            role: "main".to_owned(),
            loot_seconds: 30,
            loot_ai: false,
            loot_priority: Vec::new(),
        }
    }
}

impl MondoHopConfig {
    fn validate(&self) -> Result<(), CoreError> {
        const ROLES: &[&str] = &["main", "searcher"];
        if !ROLES.contains(&self.role.as_str()) {
            return Err(CoreError::Validation(format!(
                "tools.mondo_hop.role must be one of {ROLES:?}"
            )));
        }
        if self.loot_seconds > 600 {
            return Err(CoreError::Validation(
                "tools.mondo_hop.loot_seconds must be <= 600".to_owned(),
            ));
        }
        validate_string_list("tools.mondo_hop.loot_priority", &self.loot_priority)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AutoFieldBoostConfig {
    pub enabled: bool,
    pub use_dice: bool,
    pub use_glitter: bool,
    pub use_booster: bool,
    pub dice_limit: u32,
    pub glitter_limit: u32,
    pub enable_boost_limit: bool,
    pub boost_limit: u32,
    pub boost_every_secs: u32,
}

impl Default for AutoFieldBoostConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            use_dice: true,
            use_glitter: true,
            use_booster: true,
            dice_limit: 0,
            glitter_limit: 0,
            enable_boost_limit: false,
            boost_limit: 0,
            boost_every_secs: 750,
        }
    }
}

impl AutoFieldBoostConfig {
    fn validate(&self) -> Result<(), CoreError> {
        if !(1..=86_400).contains(&self.boost_every_secs) {
            return Err(CoreError::Validation(
                "tools.auto_field_boost.boost_every_secs must be between 1 and 86400".to_owned(),
            ));
        }
        if self.dice_limit > 1000 || self.glitter_limit > 1000 || self.boost_limit > 1000 {
            return Err(CoreError::Validation(
                "tools.auto_field_boost limits must be <= 1000".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RbcGatherConfig {
    pub enabled: bool,
    pub role: String,
    pub fields: Vec<String>,
    pub navigation_mode: String,
    pub switch_threshold: u32,
    pub alt_rejoin_on_death: bool,
    pub alt_reset_disabled: bool,
    pub detect_quest_after_round: u32,
    pub alt_strengths: Vec<u32>,
    pub max_alts_on_field: u32,
}

impl Default for RbcGatherConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            role: "main".to_owned(),
            fields: Vec::new(),
            navigation_mode: "manual".to_owned(),
            switch_threshold: 0,
            alt_rejoin_on_death: false,
            alt_reset_disabled: false,
            detect_quest_after_round: 5,
            alt_strengths: Vec::new(),
            max_alts_on_field: 0,
        }
    }
}

impl RbcGatherConfig {
    fn validate(&self) -> Result<(), CoreError> {
        const ROLES: &[&str] = &["main", "fuzzy"];
        const NAVIGATION_MODES: &[&str] = &["manual", "easy-hard", "hard-easy"];
        if !ROLES.contains(&self.role.as_str()) {
            return Err(CoreError::Validation(format!(
                "tools.rbc_gather.role must be one of {ROLES:?}"
            )));
        }
        if !NAVIGATION_MODES.contains(&self.navigation_mode.as_str()) {
            return Err(CoreError::Validation(format!(
                "tools.rbc_gather.navigation_mode must be one of {NAVIGATION_MODES:?}"
            )));
        }
        if self.switch_threshold > 100 {
            return Err(CoreError::Validation(
                "tools.rbc_gather.switch_threshold must be <= 100".to_owned(),
            ));
        }
        if self.detect_quest_after_round > 100 {
            return Err(CoreError::Validation(
                "tools.rbc_gather.detect_quest_after_round must be <= 100".to_owned(),
            ));
        }
        if self.max_alts_on_field > 8 {
            return Err(CoreError::Validation(
                "tools.rbc_gather.max_alts_on_field must be <= 8".to_owned(),
            ));
        }
        if self.alt_strengths.len() > 10
            || self
                .alt_strengths
                .iter()
                .any(|strength| !(1..=10).contains(strength))
        {
            return Err(CoreError::Validation(
                "tools.rbc_gather.alt_strengths must contain at most 10 values in 1..=10"
                    .to_owned(),
            ));
        }
        validate_string_list("tools.rbc_gather.fields", &self.fields)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct TadAltPatterns {
    pub use_pine: bool,
    pub use_bamboo: bool,
    pub use_blue_flower: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TadSyncConfig {
    pub enabled: bool,
    pub role: String,
    pub alt_patterns: TadAltPatterns,
    pub glitter_extension: bool,
    pub glitter_lead_seconds: u32,
    pub glitter_hold: bool,
}

impl Default for TadSyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            role: "main".to_owned(),
            alt_patterns: TadAltPatterns::default(),
            glitter_extension: false,
            glitter_lead_seconds: 70,
            glitter_hold: false,
        }
    }
}

impl TadSyncConfig {
    fn validate(&self) -> Result<(), CoreError> {
        const ROLES: &[&str] = &["main", "alt", "tad"];
        if !ROLES.contains(&self.role.as_str()) {
            return Err(CoreError::Validation(format!(
                "tools.tad_sync.role must be one of {ROLES:?}"
            )));
        }
        if self.glitter_lead_seconds > 600 {
            return Err(CoreError::Validation(
                "tools.tad_sync.glitter_lead_seconds must be <= 600".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ToolsConfig {
    pub jelly_tool: JellyToolConfig,
    pub server_hop: ServerHopConfig,
    pub vic_hop: VicHopConfig,
    pub mondo_hop: MondoHopConfig,
    pub auto_field_boost: AutoFieldBoostConfig,
    pub rbc_gather: RbcGatherConfig,
    pub tad_sync: TadSyncConfig,
}

impl ToolsConfig {
    fn validate(&self) -> Result<(), CoreError> {
        self.jelly_tool.validate()?;
        self.server_hop.validate()?;
        self.vic_hop.validate()?;
        self.mondo_hop.validate()?;
        self.auto_field_boost.validate()?;
        self.rbc_gather.validate()?;
        self.tad_sync.validate()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct JoinConfig {
    /// Roblox private server link. Marked secret: redacted in exports and
    /// diagnostics.
    pub private_server_link: String,
    pub fallback_to_public_server: bool,
    pub preferred_hive_slot: u32,
    pub hive_claim_method: String,
    pub reconnect_after_hours: u32,
    pub place_id: u64,
}

impl Default for JoinConfig {
    fn default() -> Self {
        Self {
            private_server_link: String::new(),
            fallback_to_public_server: true,
            preferred_hive_slot: 1,
            hive_claim_method: "detect".to_owned(),
            reconnect_after_hours: 0,
            place_id: 0,
        }
    }
}

impl JoinConfig {
    fn validate(&self) -> Result<(), CoreError> {
        validate_optional_https_url("join.private_server_link", &self.private_server_link)?;
        if !(1..=6).contains(&self.preferred_hive_slot) {
            return Err(CoreError::Validation(
                "join.preferred_hive_slot must be between 1 and 6".to_owned(),
            ));
        }
        if self.hive_claim_method.trim().is_empty() {
            return Err(CoreError::Validation(
                "join.hive_claim_method must not be empty".to_owned(),
            ));
        }
        if self.reconnect_after_hours > 168 {
            return Err(CoreError::Validation(
                "join.reconnect_after_hours must be <= 168".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DiscordConfig {
    pub enabled: bool,
    /// Discord webhook URL. Marked secret: redacted in exports and
    /// diagnostics.
    pub webhook_url: String,
    pub bot_prefix: String,
    pub use_slash_commands: bool,
    pub rich_presence_enabled: bool,
    pub include_text_in_hourly_embed: bool,
    pub report_theme: String,
    /// Whitelist of Discord user IDs allowed to control the bot.
    pub allowed_user_ids: Vec<String>,
}

impl Default for DiscordConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            webhook_url: String::new(),
            bot_prefix: "!".to_owned(),
            use_slash_commands: true,
            rich_presence_enabled: false,
            include_text_in_hourly_embed: true,
            report_theme: "midnight".to_owned(),
            allowed_user_ids: Vec::new(),
        }
    }
}

impl DiscordConfig {
    fn validate(&self) -> Result<(), CoreError> {
        validate_optional_https_url("discord.webhook_url", &self.webhook_url)?;
        if self.bot_prefix.trim().is_empty() {
            return Err(CoreError::Validation(
                "discord.bot_prefix must not be empty".to_owned(),
            ));
        }
        if self.report_theme.trim().is_empty() {
            return Err(CoreError::Validation(
                "discord.report_theme must not be empty".to_owned(),
            ));
        }
        validate_string_list("discord.allowed_user_ids", &self.allowed_user_ids)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DiagnosticsConfig {
    pub log_level: String,
    pub screenshots_on_miss: bool,
    pub save_quest_debug_frames: bool,
    pub capture_trace: bool,
}

impl Default for DiagnosticsConfig {
    fn default() -> Self {
        Self {
            log_level: "info".to_owned(),
            screenshots_on_miss: false,
            save_quest_debug_frames: false,
            capture_trace: false,
        }
    }
}

impl DiagnosticsConfig {
    fn validate(&self) -> Result<(), CoreError> {
        const LEVELS: &[&str] = &["trace", "debug", "info", "warn", "error"];
        if !LEVELS.contains(&self.log_level.as_str()) {
            return Err(CoreError::Validation(format!(
                "diagnostics.log_level must be one of {LEVELS:?}"
            )));
        }
        Ok(())
    }
}

/// Per-preset overrides for the automation domains. Every section defaults to
/// the safe configuration, so presets can be partial.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct PresetConfig {
    pub gather: GatherConfig,
    pub planters: PlanterConfig,
    pub quests: QuestConfig,
    pub dispensers: DispensersConfig,
    pub kill: KillConfig,
    pub buffs: BuffsConfig,
    pub tools: ToolsConfig,
    pub join: JoinConfig,
    pub discord: DiscordConfig,
}

impl PresetConfig {
    /// Validate every domain section of the preset.
    pub fn validate(&self) -> Result<(), CoreError> {
        self.gather.validate()?;
        self.planters.validate()?;
        self.quests.validate()?;
        self.dispensers.validate()?;
        self.kill.validate()?;
        self.buffs.validate()?;
        self.tools.validate()?;
        self.join.validate()?;
        self.discord.validate()?;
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

fn validate_resolution(value: &str) -> Result<(), CoreError> {
    let (width, height) = value.split_once(['x', 'X']).ok_or_else(|| {
        CoreError::Validation(format!(
            "graphics.virtual_monitor_resolution must be WIDTHxHEIGHT, got {value:?}"
        ))
    })?;
    let width = width.parse::<u32>().map_err(|_| {
        CoreError::Validation(format!(
            "graphics.virtual_monitor_resolution has invalid width {width:?}"
        ))
    })?;
    let height = height.parse::<u32>().map_err(|_| {
        CoreError::Validation(format!(
            "graphics.virtual_monitor_resolution has invalid height {height:?}"
        ))
    })?;
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return Err(CoreError::Validation(
            "graphics.virtual_monitor_resolution dimensions must be in 1..=16384".to_owned(),
        ));
    }
    Ok(())
}

fn validate_string_list(field: &str, values: &[String]) -> Result<(), CoreError> {
    for value in values {
        if value.trim().is_empty() || value.chars().any(char::is_control) {
            return Err(CoreError::Validation(format!(
                "{field} entries must not be empty or contain control characters"
            )));
        }
    }
    Ok(())
}

fn validate_optional_https_url(field: &str, value: &str) -> Result<(), CoreError> {
    if value.is_empty() || value == REDACTED_PLACEHOLDER {
        return Ok(());
    }
    if value
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(CoreError::Validation(format!(
            "{field} must not contain whitespace or control characters"
        )));
    }
    let lower = value.to_ascii_lowercase();
    if !lower.starts_with("https://") || lower.len() <= "https://".len() {
        return Err(CoreError::Validation(format!(
            "{field} must be an https:// URL when set"
        )));
    }
    Ok(())
}

fn validate_relay_url(value: &str) -> Result<(), CoreError> {
    if value.is_empty() {
        return Err(CoreError::Validation(
            "relay.self_hosted_url must not be empty when set".to_owned(),
        ));
    }
    if value
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(CoreError::Validation(
            "relay.self_hosted_url must not contain whitespace or control characters".to_owned(),
        ));
    }
    let lower = value.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("https://") {
        if rest.is_empty() {
            return Err(CoreError::Validation(
                "relay.self_hosted_url must include a host".to_owned(),
            ));
        }
        return Ok(());
    }
    if let Some(rest) = lower.strip_prefix("http://") {
        let host_port = rest.split('/').next().unwrap_or("");
        let host = if host_port.starts_with('[') {
            host_port
                .split(']')
                .next()
                .map(|inner| format!("{inner}]"))
                .unwrap_or_default()
        } else {
            host_port.split(':').next().unwrap_or("").to_owned()
        };
        if host == "localhost" || host == "127.0.0.1" || host == "[::1]" {
            return Ok(());
        }
        return Err(CoreError::Validation(
            "relay.self_hosted_url must use https:// for non-loopback hosts".to_owned(),
        ));
    }
    Err(CoreError::Validation(
        "relay.self_hosted_url must be an http(s):// URL".to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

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
        assert!(config.validate().is_ok());
        assert!(AppConfig::default().validate().is_ok());
    }

    #[test]
    fn lan_bind_requires_opt_in() {
        let yaml = DEFAULT_YAML.replace("bind_addr: 127.0.0.1", "bind_addr: 0.0.0.0");
        let err = AppConfig::from_yaml_str(&yaml).unwrap_err();
        assert!(err.to_string().contains("allow_lan") || err.to_string().contains("loopback"));

        let mut config = AppConfig::default();
        config.relay.bind_addr = "0.0.0.0".to_owned();
        assert!(config.validate().is_err());
        config.relay.allow_lan = true;
        assert!(config.validate().is_ok());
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
        let mut value: serde_yaml::Value = serde_yaml::from_str(DEFAULT_YAML).unwrap();
        value["graphics"]["unknown_setting"] = serde_yaml::Value::Bool(true);
        let yaml = serde_yaml::to_string(&value).unwrap();
        assert!(AppConfig::from_yaml_str(&yaml).is_err());
    }

    #[test]
    fn schema_version_mismatch_is_rejected() {
        let mut config = AppConfig::default();
        config.schema_version = 2;
        let err = config.validate().unwrap_err();
        assert!(err.to_string().contains("schema_version"));
    }

    #[test]
    fn m0_section_validation_rules_are_enforced() {
        let mut config = AppConfig::default();
        config.capture.backend = "invalid".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.capture.target_fps = 0;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.capture.detection_fps = 60;
        config.capture.target_fps = 30;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.vision.min_confidence = 1.5;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.vision.smoothing_frames = 31;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.vision.model_dir = "  ".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.gather.mode = "turbo".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.gather.max_move_distance_px = 0.0;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.gather.movement_tick_ms = 1;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.planters.enabled = true;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.planters.max_planters = 13;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.quests.max_active = 0;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.relay.join_policy = "anyone".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.relay.port = 80;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.remote.bind_addr = "0.0.0.0".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.remote.port = 1;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.telemetry.crash_reports = true;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.telemetry.enabled = true;
        config.telemetry.anonymous_metrics = true;
        assert!(config.validate().is_ok());
        let mut config = AppConfig::default();
        config.safety.kill_switch_hotkey = " ".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.safety.max_consecutive_errors = 0;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.safety.max_actions_per_minute = 0;
        assert!(config.validate().is_err());
    }

    #[test]
    fn safety_defaults_are_preserved() {
        let config = AppConfig::default();
        assert!(config.capture.dry_run);
        assert!(config.safety.dry_run_default);
        assert!(config.safety.enable_kill_switch);
        assert_eq!(config.safety.kill_switch_hotkey, "F8");
        assert_eq!(config.relay.bind_addr, "127.0.0.1");
        assert!(!config.relay.allow_lan);
        assert!(!config.relay.auto_start);
        assert!(!config.relay.auto_connect);
        assert!(!config.relay.mdns_discovery);
        assert_eq!(config.relay.mode, "local");
        assert_eq!(config.relay.self_hosted_url, None);
        assert!(!config.remote.enabled);
        assert!(config.remote.require_session_approval);
        assert!(!config.telemetry.enabled);
        assert!(!config.telemetry.crash_reports);
        assert!(!config.telemetry.anonymous_metrics);
        assert!(!config.discord.enabled);
        assert!(!config.discord.rich_presence_enabled);
        assert_eq!(config.hotkeys.kill_switch, "F8");
        assert_eq!(config.graphics.preferred_capture_mode, "auto");
        assert_eq!(config.appearance.theme, "dark");
        assert_eq!(config.join.private_server_link, "");
    }

    #[test]
    fn relay_modes_and_self_hosted_url_validation() {
        let mut config = AppConfig::default();
        config.relay.mode = "self_hosted".into();
        assert!(config.validate().is_err());
        config.relay.self_hosted_url = Some("http://example.com".into());
        assert!(config.validate().is_err());
        config.relay.self_hosted_url = Some("http://127.0.0.1:8080".into());
        assert!(config.validate().is_ok());
        config.relay.self_hosted_url = Some("https://relay.example.org".into());
        assert!(config.validate().is_ok());
        config.relay.mode = "internal".into();
        assert!(config.validate().is_ok());
        config.relay.mode = "cloud".into();
        assert!(config.validate().is_err());
    }

    #[test]
    fn graphics_hotkeys_and_appearance_validation() {
        let mut config = AppConfig::default();
        config.graphics.preferred_capture_mode = "legacy".into();
        assert!(config.validate().is_err());
        for mode in ["auto", "wgc", "dxgi", "bitblt", "print_window"] {
            let mut config = AppConfig::default();
            config.graphics.preferred_capture_mode = mode.into();
            assert!(config.validate().is_ok(), "mode {mode} should be accepted");
        }
        let mut config = AppConfig::default();
        config.graphics.detection_frame_rate = 0;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.graphics.roblox_fps = 1000;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.graphics.virtual_monitor_resolution = "wide".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.graphics.linux_gpu = "".into();
        assert!(config.validate().is_err());

        let mut config = AppConfig::default();
        config.hotkeys.start = "".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.hotkeys.custom_sequences.push(HotkeySequence {
            id: "harvest".into(),
            action: "harvest_planters".into(),
            sequence: "Ctrl+H".into(),
        });
        assert!(config.validate().is_ok());
        config.hotkeys.custom_sequences.push(HotkeySequence {
            id: "harvest".into(),
            action: "other".into(),
            sequence: "Ctrl+J".into(),
        });
        assert!(config.validate().is_err());

        let mut config = AppConfig::default();
        config.appearance.theme = "neon".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.appearance.background_opacity = 0.0;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.appearance.font_family = "".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.appearance.reduced_motion = true;
        assert!(config.validate().is_ok());
    }

    #[test]
    fn quest_dispenser_kill_buffs_defaults_and_validation() {
        let config = AppConfig::default();
        assert!(config.quests.bears.polar_bear);
        assert!(config.quests.bears.bucko_bee);
        assert_eq!(config.quests.priority, "normal");
        assert!(!config.quests.interrupt);
        assert!(!config.quests.use_gumdrops);
        assert!(config.kill.bug_run.contains_key("ladybug"));
        assert!(config.kill.bug_run.contains_key("werewolf"));
        assert!(config.kill.bosses.contains_key("stump_snail"));
        assert!(config.kill.bosses.contains_key("mondo_chick"));
        assert!(!config.dispensers.honeystorm.enabled);
        assert!(!config.dispensers.memory_match.basic.enabled);
        assert!(config.buffs.sticker_stack.use_tickets);
        assert_eq!(config.buffs.sticker_stack.stack_time_secs, 4200);
        assert!(!config.buffs.wind_shrine);
        assert_eq!(config.buffs.hotbar.slot7, "");

        let mut config = AppConfig::default();
        config.quests.priority = "urgent".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config
            .quests
            .skip_quests
            .insert("polar_bear".into(), vec!["".into()]);
        assert!(config.validate().is_err());

        let mut config = AppConfig::default();
        config
            .dispensers
            .memory_match
            .high_priority_loot
            .push(" ".into());
        assert!(config.validate().is_err());

        let mut config = AppConfig::default();
        config
            .kill
            .bug_run
            .insert("ant".into(), BugRunConfig::default());
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config
            .kill
            .bug_run
            .get_mut("ladybug")
            .unwrap()
            .min_time_secs = 9999;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.kill.bug_run.get_mut("mantis").unwrap().enabled = true;
        config
            .kill
            .bug_run
            .get_mut("mantis")
            .unwrap()
            .enabled_fields
            .push("bamboo".into());
        assert!(config.validate().is_ok());

        let mut config = AppConfig::default();
        config.buffs.sticker_stack.stack_time_secs = 0;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.buffs.hq_booster.restricted_fields.push("  ".into());
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.buffs.wind_shrine = true;
        assert!(config.validate().is_ok());
    }

    #[test]
    fn tools_join_discord_and_diagnostics_validation() {
        let mut config = AppConfig::default();
        assert!(config.tools.vic_hop.role == "main");
        assert_eq!(config.tools.vic_hop.hop_timeout_secs, 30);
        assert_eq!(config.tools.mondo_hop.loot_seconds, 30);
        assert_eq!(config.tools.auto_field_boost.boost_every_secs, 750);
        assert_eq!(config.tools.rbc_gather.navigation_mode, "manual");
        assert_eq!(config.tools.rbc_gather.detect_quest_after_round, 5);
        assert_eq!(config.tools.tad_sync.glitter_lead_seconds, 70);

        config.tools.vic_hop.role = "boss".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.tools.vic_hop.hop_timeout_secs = 0;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.tools.mondo_hop.loot_seconds = 601;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.tools.auto_field_boost.boost_every_secs = 0;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.tools.rbc_gather.role = "mainer".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.tools.rbc_gather.navigation_mode = "random".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.tools.rbc_gather.alt_strengths = vec![11];
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.tools.tad_sync.role = "searcher".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.tools.tad_sync.alt_patterns.use_pine = true;
        assert!(config.validate().is_ok());
        let mut config = AppConfig::default();
        config.tools.jelly_tool.bee_types.push(" ".into());
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.tools.server_hop.max_hops = 20_000;
        assert!(config.validate().is_err());

        let mut config = AppConfig::default();
        config.join.private_server_link = "not a link".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.join.private_server_link = "http://example.com/private".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.join.private_server_link =
            "https://www.roblox.com/games/123?privateServerLinkCode=abc".into();
        assert!(config.validate().is_ok());
        let mut config = AppConfig::default();
        config.join.private_server_link = REDACTED_PLACEHOLDER.into();
        assert!(config.validate().is_ok());
        let mut config = AppConfig::default();
        config.join.preferred_hive_slot = 7;
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.join.reconnect_after_hours = 200;
        assert!(config.validate().is_err());

        let mut config = AppConfig::default();
        config.discord.webhook_url = "https://discord.com/api/webhooks/123/abc".into();
        config.discord.enabled = true;
        assert!(config.validate().is_ok());
        let mut config = AppConfig::default();
        config.discord.webhook_url = "http://discord.com/api/webhooks/123/abc".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.discord.bot_prefix = "".into();
        assert!(config.validate().is_err());
        let mut config = AppConfig::default();
        config.discord.allowed_user_ids.push("".into());
        assert!(config.validate().is_err());

        let mut config = AppConfig::default();
        config.diagnostics.log_level = "verbose".into();
        assert!(config.validate().is_err());
        for level in ["trace", "debug", "info", "warn", "error"] {
            let mut config = AppConfig::default();
            config.diagnostics.log_level = level.into();
            assert!(config.validate().is_ok());
        }
    }

    #[test]
    fn app_config_presets_are_validated() {
        let mut config = AppConfig::default();
        let mut preset = PresetConfig::default();
        preset.gather.hive = HiveColor::Red;
        preset.join.private_server_link =
            "https://www.roblox.com/games/1?privateServerLinkCode=secret".into();
        config.presets.insert("Red".into(), preset);
        assert!(config.validate().is_ok());

        let mut config = AppConfig::default();
        let mut bad = PresetConfig::default();
        bad.gather.mode = "invalid".into();
        config.presets.insert("Bad".into(), bad);
        assert!(config.validate().is_err());

        let mut config = AppConfig::default();
        config.presets.insert("".into(), PresetConfig::default());
        assert!(config.validate().is_err());
    }

    #[test]
    fn extended_config_parses_from_minimal_m0_yaml() {
        // Only M0 fields present: every new section must come from defaults.
        let m0_only = r#"
schema_version: 1
capture:
  backend: auto
  target_fps: 30
  detection_fps: 10
  dry_run: true
  allow_window_capture_fallback: true
vision:
  backend: color-blob
  min_confidence: 0.55
  max_detections_per_frame: 128
  smoothing_frames: 2
  model_dir: models
gather:
  profile: balanced
  hive: blue
  mode: balanced
  max_move_distance_px: 900.0
  movement_tick_ms: 100
  stuck_timeout_seconds: 30
planters:
  enabled: false
quests:
  enabled: false
relay:
  enabled: false
remote:
  enabled: false
telemetry:
  enabled: false
safety:
  dry_run_default: true
"#;
        let config = AppConfig::from_yaml_str(m0_only).unwrap();
        assert_eq!(config.appearance.theme, "dark");
        assert_eq!(config.hotkeys.pause, "F2");
        assert_eq!(config.relay.mode, "local");
        assert_eq!(config.kill.bug_run.len(), KNOWN_BUGS.len());
        assert!(config.presets.is_empty());
    }
}
