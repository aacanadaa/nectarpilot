//! Engine context and runtime handles (Wave 2).
//!
//! [`EngineContext`] bundles the configuration, reactive path store, safety
//! flags, watchdogs, active movement profile, and bounded log/event buffers
//! shared by the master [`crate::state_machine::AutomationEngine`] and the
//! domain controllers.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use nectarpilot_core::config::AppConfig;
use nectarpilot_core::model::HiveColor;
use nectarpilot_core::profiles::{
    builtin_profile, blue_profile, load_profile_file, profile_content_hash, validate_profile,
    AiMovementProfile,
};
use nectarpilot_core::state::default_state_roots;
use nectarpilot_core::store::PathStoreHandle;
use nectarpilot_core::watchdog::{
    ActionRateBudget, CaptureWatchdog, ConsecutiveErrorGuard, LaunchDeadlockWatchdog, StallDetector,
};
use nectarpilot_core::CoreError;
use nectarpilot_platform::PlatformError;
use nectarpilot_script::{now_unix_ms, GatherRecording, ScriptError};
use nectarpilot_vision::VisionError;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::state_machine::EngineState;

/// Errors produced by the engine orchestration spine.
#[derive(Debug, Error)]
pub enum EngineError {
    #[error("configuration error: {0}")]
    Config(#[from] CoreError),
    #[error("platform error: {0}")]
    Platform(#[from] PlatformError),
    #[error("script error: {0}")]
    Script(#[from] ScriptError),
    #[error("vision error: {0}")]
    Vision(#[from] VisionError),
    #[error("cancelled: {0}")]
    Cancelled(String),
    #[error("kill switch: {0}")]
    KillSwitch(String),
    #[error("safety budget exceeded: {0}")]
    SafetyBudget(String),
    #[error("invalid state transition: {0}")]
    InvalidTransition(String),
    #[error("planter error: {0}")]
    Planter(String),
    #[error("route error: {0}")]
    Route(String),
}

/// Observable engine events emitted into [`EngineContext::events`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum EngineEvent {
    StateChanged {
        from: EngineState,
        to: EngineState,
        reason: String,
        at_ms: u64,
    },
    TickCompleted {
        tick: u64,
        state: EngineState,
        chosen_class: Option<String>,
        score: Option<f32>,
    },
    ProfileReloaded {
        name: String,
        hash: String,
    },
    PatternFallback {
        field: String,
        reason: String,
    },
    WatchdogTriggered {
        kind: String,
        detail: String,
    },
    PlanterEvent {
        action: String,
        planter: String,
        field: String,
        detail: String,
    },
    Log {
        level: String,
        message: String,
        at_ms: u64,
    },
}

/// One captured log line stored in the bounded [`EngineLogBuffer`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineLogEntry {
    pub level: String,
    pub message: String,
    pub ts_ms: u64,
}

/// Bounded FIFO ring buffer of engine log entries (default 1,000 entries).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineLogBuffer {
    max_entries: usize,
    entries: VecDeque<EngineLogEntry>,
}

impl EngineLogBuffer {
    /// Default capacity of the ring buffer.
    pub const DEFAULT_MAX_ENTRIES: usize = 1_000;

    /// Create a bounded buffer. A capacity of zero is clamped to one.
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            entries: VecDeque::new(),
        }
    }

    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &VecDeque<EngineLogEntry> {
        &self.entries
    }

    /// Append a log entry, dropping the oldest entry once the capacity is hit.
    pub fn push(&mut self, level: impl Into<String>, message: impl Into<String>, ts_ms: u64) {
        while self.entries.len() >= self.max_entries {
            self.entries.pop_front();
        }
        self.entries.push_back(EngineLogEntry {
            level: level.into(),
            message: message.into(),
            ts_ms,
        });
    }

    /// Return up to `count` most recent entries, oldest first.
    pub fn recent(&self, count: usize) -> Vec<EngineLogEntry> {
        let skip = self.entries.len().saturating_sub(count);
        self.entries.iter().skip(skip).cloned().collect()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn set_max_entries(&mut self, max_entries: usize) {
        self.max_entries = max_entries.max(1);
        while self.entries.len() > self.max_entries {
            self.entries.pop_front();
        }
    }
}

impl Default for EngineLogBuffer {
    fn default() -> Self {
        Self::new(Self::DEFAULT_MAX_ENTRIES)
    }
}

/// Pick the built-in movement profile implied by `config.gather`.
pub fn default_profile_for_config(config: &AppConfig) -> AiMovementProfile {
    let eco = config.gather.profile.eq_ignore_ascii_case("eco")
        || config.gather.mode.eq_ignore_ascii_case("eco");
    let id = match (config.gather.hive, eco) {
        (HiveColor::Blue, true) => "blue_eco",
        (HiveColor::Blue, false) => "blue",
        (HiveColor::Red, _) => "red",
        (HiveColor::Mixed, _) => "mixed",
    };
    builtin_profile(id)
        .or_else(|| builtin_profile("blue"))
        .unwrap_or_else(blue_profile)
}

/// Shared runtime context for the automation engine.
#[derive(Clone)]
pub struct EngineContext {
    pub config: AppConfig,
    pub store: PathStoreHandle,
    pub dry_run: bool,
    pub kill_switch: Arc<AtomicBool>,
    pub logs: EngineLogBuffer,
    pub events: Vec<EngineEvent>,
    pub error_guard: ConsecutiveErrorGuard,
    pub action_budget: ActionRateBudget,
    pub capture_watchdog: CaptureWatchdog,
    pub launch_watchdog: LaunchDeadlockWatchdog,
    pub stall_detector: StallDetector,
    pub active_profile: AiMovementProfile,
    pub active_profile_hash: String,
    pub recording: Option<GatherRecording>,
}

impl std::fmt::Debug for EngineContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineContext")
            .field("dry_run", &self.dry_run)
            .field("kill_switch", &self.is_cancelled())
            .field("active_profile", &self.active_profile.name)
            .field("active_profile_hash", &self.active_profile_hash)
            .field("recording", &self.recording.is_some())
            .field("events", &self.events.len())
            .field("logs", &self.logs.len())
            .finish()
    }
}

impl EngineContext {
    /// Construct a context from explicit parts.
    pub fn new(
        config: AppConfig,
        store: PathStoreHandle,
        dry_run: bool,
        kill_switch: Arc<AtomicBool>,
    ) -> Self {
        let profile = default_profile_for_config(&config);
        let hash = profile_content_hash(&profile);
        let error_guard = ConsecutiveErrorGuard::new(config.safety.max_consecutive_errors);
        let action_budget = ActionRateBudget::new(config.safety.max_actions_per_minute);
        let capture_watchdog = CaptureWatchdog::with_defaults();
        let launch_watchdog = LaunchDeadlockWatchdog::with_defaults();
        let stall_detector =
            StallDetector::new(Duration::from_secs(config.gather.stuck_timeout_seconds.max(1)));
        Self {
            config,
            store,
            dry_run,
            kill_switch,
            logs: EngineLogBuffer::default(),
            events: Vec::new(),
            error_guard,
            action_budget,
            capture_watchdog,
            launch_watchdog,
            stall_detector,
            active_profile: profile,
            active_profile_hash: hash,
            recording: None,
        }
    }

    /// Build a context with a freshly populated default reactive store.
    ///
    /// Dry-run is engaged when *either* `capture.dry_run` or
    /// `safety.dry_run_default` is true (both default to true).
    pub fn from_config(config: AppConfig) -> Self {
        let dry_run = config.capture.dry_run || config.safety.dry_run_default;
        let store = PathStoreHandle::new(default_state_roots(&config));
        let kill_switch = Arc::new(AtomicBool::new(false));
        Self::new(config, store, dry_run, kill_switch)
    }

    /// Build a context backed by an existing reactive store.
    pub fn with_store(config: AppConfig, store: PathStoreHandle) -> Self {
        let dry_run = config.capture.dry_run || config.safety.dry_run_default;
        let kill_switch = Arc::new(AtomicBool::new(false));
        Self::new(config, store, dry_run, kill_switch)
    }

    /// Whether the kill switch or cancellation flag is latched.
    pub fn is_cancelled(&self) -> bool {
        self.kill_switch.load(Ordering::SeqCst)
    }

    /// Check kill-switch and error-guard safety gates.
    pub fn check_safety(&self) -> Result<(), EngineError> {
        if self.is_cancelled() {
            return Err(EngineError::KillSwitch(
                "kill switch engaged; input is blocked".to_owned(),
            ));
        }
        if self.error_guard.should_stop() {
            return Err(EngineError::SafetyBudget(format!(
                "consecutive error guard tripped after {} errors",
                self.error_guard.consecutive_errors()
            )));
        }
        Ok(())
    }

    /// Push an event into the engine event log.
    pub fn emit_event(&mut self, event: EngineEvent) {
        const MAX_EVENTS: usize = 16_384;
        if self.events.len() >= MAX_EVENTS {
            let overflow = self.events.len() - (MAX_EVENTS - 1);
            self.events.drain(..overflow);
        }
        self.events.push(event);
    }

    /// Drain all pending events, returning them oldest first.
    pub fn take_events(&mut self) -> Vec<EngineEvent> {
        std::mem::take(&mut self.events)
    }

    fn push_log(&mut self, level: &str, message: String) {
        let ts_ms = now_unix_ms();
        self.logs.push(level, message.clone(), ts_ms);
        self.emit_event(EngineEvent::Log {
            level: level.to_owned(),
            message,
            at_ms: ts_ms,
        });
    }

    pub fn log_info(&mut self, message: impl Into<String>) {
        let message = message.into();
        tracing::info!(target: "nectarpilot_engine", "{message}");
        self.push_log("info", message);
    }

    pub fn log_warn(&mut self, message: impl Into<String>) {
        let message = message.into();
        tracing::warn!(target: "nectarpilot_engine", "{message}");
        self.push_log("warn", message);
    }

    pub fn log_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        tracing::error!(target: "nectarpilot_engine", "{message}");
        self.push_log("error", message);
    }

    /// Validate, install, hash, and announce a movement profile.
    pub fn apply_profile(&mut self, profile: AiMovementProfile) -> Result<String, EngineError> {
        validate_profile(&profile)?;
        let hash = profile_content_hash(&profile);
        let name = profile.name.clone();
        self.active_profile = profile;
        self.active_profile_hash = hash.clone();
        self.emit_event(EngineEvent::ProfileReloaded {
            name: name.clone(),
            hash: hash.clone(),
        });
        self.log_info(format!("movement profile applied: {name} ({hash})"));
        Ok(hash)
    }

    /// Load and validate a `.yaml`/`.json` movement profile from disk, install
    /// it, and emit [`EngineEvent::ProfileReloaded`].
    pub fn reload_profile_from_file(&mut self, path: &Path) -> Result<String, EngineError> {
        let profile = load_profile_file(path)?;
        self.apply_profile(profile)
    }

    /// Enable or disable gather tick recording into [`Self::recording`].
    pub fn set_recording_enabled(&mut self, enabled: bool) {
        if enabled {
            if self.recording.is_none() {
                self.recording = Some(GatherRecording::new());
            }
        } else {
            self.recording = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nectarpilot_core::profiles::{blue_profile, save_profile_json};

    #[test]
    fn log_buffer_is_bounded_ring_buffer() {
        let mut buffer = EngineLogBuffer::new(3);
        for index in 0..5 {
            buffer.push("info", format!("line {index}"), index as u64);
        }
        assert_eq!(buffer.len(), 3);
        let entries: Vec<&str> = buffer.entries().iter().map(|e| e.message.as_str()).collect();
        assert_eq!(entries, vec!["line 2", "line 3", "line 4"]);
        assert_eq!(buffer.recent(2).len(), 2);
        assert_eq!(buffer.recent(2)[0].message, "line 3");
        assert_eq!(EngineLogBuffer::default().max_entries(), 1_000);
        // Zero capacity clamps to one.
        let mut tiny = EngineLogBuffer::new(0);
        tiny.push("warn", "a", 1);
        tiny.push("warn", "b", 2);
        assert_eq!(tiny.len(), 1);
        assert_eq!(tiny.entries()[0].message, "b");
    }

    #[test]
    fn context_safety_and_logging_emit_events() {
        let mut ctx = EngineContext::from_config(AppConfig::default());
        assert!(ctx.dry_run);
        assert!(!ctx.is_cancelled());
        assert!(ctx.check_safety().is_ok());
        ctx.log_info("hello");
        ctx.log_warn("careful");
        ctx.log_error("boom");
        assert_eq!(ctx.logs.len(), 3);
        assert_eq!(
            ctx.events
                .iter()
                .filter(|event| matches!(event, EngineEvent::Log { .. }))
                .count(),
            3
        );
        ctx.kill_switch.store(true, Ordering::SeqCst);
        assert!(ctx.is_cancelled());
        assert!(matches!(ctx.check_safety(), Err(EngineError::KillSwitch(_))));
    }

    #[test]
    fn reload_profile_from_file_emits_profile_reloaded() {
        let dir = std::env::temp_dir().join(format!(
            "nectarpilot-engine-ctx-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("profile.json");
        let mut profile = blue_profile();
        profile.name = "Reloaded Test Profile".to_owned();
        save_profile_json(&path, &profile).unwrap();

        let mut ctx = EngineContext::from_config(AppConfig::default());
        let old_hash = ctx.active_profile_hash.clone();
        let hash = ctx.reload_profile_from_file(&path).unwrap();
        assert_eq!(ctx.active_profile.name, "Reloaded Test Profile");
        assert_eq!(ctx.active_profile_hash, hash);
        assert_ne!(old_hash, hash);
        assert!(ctx.events.iter().any(|event| matches!(
            event,
            EngineEvent::ProfileReloaded { name, hash: h } if name == "Reloaded Test Profile" && *h == hash
        )));
        // Invalid / missing paths surface as config errors.
        assert!(matches!(
            ctx.reload_profile_from_file(&dir.join("missing.json")),
            Err(EngineError::Config(_))
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
