//! Master automation engine state machine (Wave 2).
//!
//! [`EngineStateMachine`] enforces the lifecycle transition table and
//! [`AutomationEngine`] runs the deterministic capture -> detect -> gather ->
//! input loop with kill-switch, watchdog, budget, and reactive-store sync.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use nectarpilot_core::config::AppConfig;
use nectarpilot_core::model::Detection;
use nectarpilot_core::profiles::load_profile_file;
use nectarpilot_core::state::default_state_roots;
use nectarpilot_core::store::PathStoreHandle;
use nectarpilot_core::watchdog::{ActionRateBudget, CaptureAction, CaptureWatchdog, StallDetector};
use nectarpilot_platform::{
    CaptureBackend, GlobalHotkeyGuard, HotkeyEvent, InputBackend, MouseButton, PlatformError,
};
use nectarpilot_script::{now_unix_ms, FlatStep};
use nectarpilot_vision::Detector;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::context::{EngineContext, EngineError, EngineEvent, EngineLogEntry};
use crate::gather::{GatherController, GatherDecision};

/// Top-level engine lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    Idle,
    Starting,
    Capturing,
    Gathering,
    Converting,
    Traveling,
    Planters,
    Quests,
    Interacting,
    Tools,
    Recovering,
    Paused,
    Stopped,
}

impl EngineState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Starting => "starting",
            Self::Capturing => "capturing",
            Self::Gathering => "gathering",
            Self::Converting => "converting",
            Self::Traveling => "traveling",
            Self::Planters => "planters",
            Self::Quests => "quests",
            Self::Interacting => "interacting",
            Self::Tools => "tools",
            Self::Recovering => "recovering",
            Self::Paused => "paused",
            Self::Stopped => "stopped",
        }
    }

    fn is_active(&self) -> bool {
        matches!(
            self,
            Self::Starting
                | Self::Capturing
                | Self::Gathering
                | Self::Converting
                | Self::Traveling
                | Self::Planters
                | Self::Quests
                | Self::Interacting
                | Self::Tools
        )
    }
}

impl std::fmt::Display for EngineState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Recorded state transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateTransition {
    pub from: EngineState,
    pub to: EngineState,
    pub reason: String,
    pub at_ms: u64,
}

/// Whether `from -> to` is a legal state-machine edge.
///
/// `Paused`, `Stopped`, and `Recovering` are reachable from any active state;
/// `Stopped` can only restart through `Starting`.
pub fn is_valid_transition(from: EngineState, to: EngineState) -> bool {
    use EngineState::*;
    if from == to {
        return false;
    }
    // Any state may be halted, including Idle and Paused.
    if to == Stopped {
        return true;
    }
    match from {
        Idle => matches!(to, Starting),
        Starting => matches!(to, Capturing | Gathering | Recovering | Paused),
        Stopped => matches!(to, Starting),
        Paused => matches!(
            to,
            Capturing
                | Gathering
                | Converting
                | Traveling
                | Planters
                | Quests
                | Interacting
                | Tools
                | Recovering
        ),
        Recovering => matches!(
            to,
            Starting
                | Capturing
                | Gathering
                | Converting
                | Traveling
                | Planters
                | Quests
                | Interacting
                | Tools
                | Paused
        ),
        Capturing | Gathering | Converting | Traveling | Planters | Quests | Interacting | Tools => {
            matches!(
                to,
                Capturing
                    | Gathering
                    | Converting
                    | Traveling
                    | Planters
                    | Quests
                    | Interacting
                    | Tools
                    | Recovering
                    | Paused
            )
        }
    }
}

/// Enforcing state machine wrapper with transition history.
#[derive(Debug, Clone)]
pub struct EngineStateMachine {
    current: EngineState,
    paused_from: Option<EngineState>,
    history: Vec<StateTransition>,
}

impl Default for EngineStateMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl EngineStateMachine {
    pub fn new() -> Self {
        Self {
            current: EngineState::Idle,
            paused_from: None,
            history: Vec::new(),
        }
    }

    pub fn state(&self) -> EngineState {
        self.current
    }

    /// Alias for [`Self::state`].
    pub fn current(&self) -> EngineState {
        self.current
    }

    /// State that was active when the engine entered `Paused`.
    pub fn paused_from(&self) -> Option<EngineState> {
        self.paused_from
    }

    pub fn can_transition(&self, to: EngineState) -> bool {
        to == self.current || is_valid_transition(self.current, to)
    }

    /// Attempt a transition. Same-state requests are no-ops (`Ok(None)`);
    /// invalid edges return [`EngineError::InvalidTransition`].
    pub fn transition(
        &mut self,
        to: EngineState,
        reason: impl Into<String>,
        at_ms: u64,
    ) -> Result<Option<StateTransition>, EngineError> {
        if to == self.current {
            return Ok(None);
        }
        if !is_valid_transition(self.current, to) {
            return Err(EngineError::InvalidTransition(format!(
                "{} -> {}",
                self.current.as_str(),
                to.as_str()
            )));
        }
        let from = self.current;
        if to == EngineState::Paused {
            self.paused_from = Some(from);
        } else if from == EngineState::Paused || to == EngineState::Starting {
            self.paused_from = None;
        }
        self.current = to;
        let transition = StateTransition {
            from,
            to,
            reason: reason.into(),
            at_ms,
        };
        self.history.push(transition.clone());
        if self.history.len() > 512 {
            let overflow = self.history.len() - 512;
            self.history.drain(..overflow);
        }
        Ok(Some(transition))
    }

    /// Alias for [`Self::transition`].
    pub fn try_transition(
        &mut self,
        to: EngineState,
        reason: impl Into<String>,
        at_ms: u64,
    ) -> Result<Option<StateTransition>, EngineError> {
        self.transition(to, reason, at_ms)
    }

    pub fn history(&self) -> &[StateTransition] {
        &self.history
    }

    pub fn last_transition(&self) -> Option<&StateTransition> {
        self.history.last()
    }
}

/// Result of one engine tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TickOutcome {
    pub tick: u64,
    pub state: EngineState,
    pub decision: Option<GatherDecision>,
    pub detections: usize,
    pub actions_executed: usize,
    pub chosen_class: Option<String>,
    pub score: Option<f32>,
    pub paused: bool,
    pub stopped: bool,
    pub vision_available: bool,
}

/// Aggregate result of [`AutomationEngine::run_ticks`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunSummary {
    pub ticks_run: u32,
    pub final_state: EngineState,
    pub stopped: bool,
    pub paused: bool,
    pub kill_switch: bool,
    pub total_actions: usize,
    pub chosen_classes: Vec<String>,
    pub outcomes: Vec<TickOutcome>,
}

/// Serializable JSON DTO for IPC/UI snapshots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineSnapshot {
    pub state: EngineState,
    pub tick: u64,
    pub dry_run: bool,
    pub kill_switch: bool,
    pub field: String,
    pub profile_name: String,
    pub profile_hash: String,
    pub paused: bool,
    pub last_decision: Option<GatherDecision>,
    pub transitions: Vec<StateTransition>,
    pub logs: Vec<EngineLogEntry>,
    pub events: Vec<EngineEvent>,
    pub recording_ticks: usize,
    pub consecutive_errors: u32,
    pub capture_demotions: u32,
    pub stalled_for_ms: u64,
}

/// Master automation engine driving capture, detection, gather decisions, and
/// gated input execution.
pub struct AutomationEngine {
    state_machine: EngineStateMachine,
    context: EngineContext,
    capture: Box<dyn CaptureBackend>,
    input: Box<dyn InputBackend>,
    detector: Box<dyn Detector>,
    hotkeys: Option<Box<dyn GlobalHotkeyGuard>>,
    gather: GatherController,
    tick: u64,
    clock_ms: u64,
    vision_available: bool,
}

impl AutomationEngine {
    /// Build an engine over boxed platform/vision backends and an existing
    /// reactive store handle.
    pub fn new(
        capture: Box<dyn CaptureBackend>,
        input: Box<dyn InputBackend>,
        detector: Box<dyn Detector>,
        hotkeys: Option<Box<dyn GlobalHotkeyGuard>>,
        config: AppConfig,
        store: PathStoreHandle,
    ) -> Self {
        let dry_run = config.capture.dry_run || config.safety.dry_run_default;
        let kill_switch = Arc::new(AtomicBool::new(false));
        let context = EngineContext::new(config, store, dry_run, kill_switch);
        let gather = GatherController::new(context.active_profile.clone());
        Self {
            state_machine: EngineStateMachine::new(),
            context,
            capture,
            input,
            detector,
            hotkeys,
            gather,
            tick: 0,
            clock_ms: 0,
            vision_available: true,
        }
    }

    /// Convenience constructor that populates a fresh default reactive store.
    pub fn with_default_store(
        capture: Box<dyn CaptureBackend>,
        input: Box<dyn InputBackend>,
        detector: Box<dyn Detector>,
        hotkeys: Option<Box<dyn GlobalHotkeyGuard>>,
        config: AppConfig,
    ) -> Self {
        let store = PathStoreHandle::new(default_state_roots(&config));
        Self::new(capture, input, detector, hotkeys, config, store)
    }

    // -----------------------------------------------------------------------
    // Accessors
    // -----------------------------------------------------------------------

    pub fn state(&self) -> EngineState {
        self.state_machine.state()
    }

    pub fn context(&self) -> &EngineContext {
        &self.context
    }

    pub fn context_mut(&mut self) -> &mut EngineContext {
        &mut self.context
    }

    pub fn gather(&self) -> &GatherController {
        &self.gather
    }

    pub fn gather_mut(&mut self) -> &mut GatherController {
        &mut self.gather
    }

    pub fn state_machine(&self) -> &EngineStateMachine {
        &self.state_machine
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn clock_ms(&self) -> u64 {
        self.clock_ms
    }

    pub fn vision_available(&self) -> bool {
        self.vision_available
    }

    /// Force the vision-availability flag (used for fallback testing and when
    /// an external model registry reports inference unavailable).
    pub fn set_vision_available(&mut self, available: bool) {
        self.vision_available = available;
    }

    pub fn set_dry_run(&mut self, dry_run: bool) {
        self.context.dry_run = dry_run;
        self.sync_state_store();
    }

    pub fn set_field(&mut self, field: &str) {
        self.gather.set_field(field);
        self.sync_state_store();
    }

    /// Enable/disable Test Bench gather tick recording.
    pub fn set_recording_enabled(&mut self, enabled: bool) {
        self.gather.set_recording_enabled(enabled);
        self.context.set_recording_enabled(enabled);
    }

    /// Reload the active gather movement profile from disk and push it into
    /// both the context and the gather controller.
    pub fn reload_profile(&mut self, path: &Path) -> Result<String, EngineError> {
        let profile = load_profile_file(path)?;
        let hash = self.context.apply_profile(profile.clone())?;
        let _ = self.gather.adopt_profile(profile)?;
        self.context.log_info(format!("gather profile reloaded: {hash}"));
        Ok(hash)
    }

    // -----------------------------------------------------------------------
    // State transitions
    // -----------------------------------------------------------------------

    fn sync_state_store(&self) {
        let _ = self
            .context
            .store
            .set_path("state.status", json!(self.state().as_str()));
        let _ = self
            .context
            .store
            .set_path("state.active_field", json!(self.gather.field()));
        let _ = self.context.store.set_path("state.tick", json!(self.tick));
        let _ = self
            .context
            .store
            .set_path("state.dry_run", json!(self.context.dry_run));
        let _ = self
            .context
            .store
            .set_path("state.kill_switch", json!(self.context.is_cancelled()));
        let _ = self.context.store.set_path(
            "state.profile_hash",
            json!(self.context.active_profile_hash),
        );
        let account = self
            .context
            .store
            .get_path("state.config.active_account")
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_else(|| "Default".to_owned());
        let base = format!("state.macros.{account}");
        let _ = self
            .context
            .store
            .set_path(&format!("{base}.status"), json!(self.state().as_str()));
        let _ = self
            .context
            .store
            .set_path(&format!("{base}.active_field"), json!(self.gather.field()));
        let _ = self
            .context
            .store
            .set_path(&format!("{base}.dry_run"), json!(self.context.dry_run));
        let _ = self
            .context
            .store
            .set_path(&format!("{base}.kill_switch"), json!(self.context.is_cancelled()));
    }

    fn transition_to(
        &mut self,
        to: EngineState,
        reason: impl Into<String>,
        at_ms: u64,
    ) -> Result<(), EngineError> {
        let reason = reason.into();
        if let Some(transition) = self.state_machine.transition(to, reason, at_ms)? {
            self.context.emit_event(EngineEvent::StateChanged {
                from: transition.from,
                to: transition.to,
                reason: transition.reason.clone(),
                at_ms: transition.at_ms,
            });
            self.context.log_info(format!(
                "state {} -> {}: {}",
                transition.from, transition.to, transition.reason
            ));
            self.sync_state_store();
        }
        Ok(())
    }

    fn kill_switch_guard_engaged(&self) -> bool {
        self.context.is_cancelled()
            || self
                .hotkeys
                .as_ref()
                .is_some_and(|guard| guard.is_kill_switch_triggered())
    }

    /// Start automation from `Idle` or `Stopped`.
    pub fn start(&mut self) -> Result<(), EngineError> {
        if self.kill_switch_guard_engaged() {
            return Err(EngineError::KillSwitch(
                "kill switch engaged; reset it before starting".to_owned(),
            ));
        }
        match self.state() {
            EngineState::Idle | EngineState::Stopped => {
                self.tick = 0;
                self.context.error_guard.reset();
                self.context.stall_detector = StallDetector::new(Duration::from_secs(
                    self.context.config.gather.stuck_timeout_seconds.max(1),
                ));
                let now = now_unix_ms();
                self.transition_to(EngineState::Starting, "start requested", now)?;
                self.transition_to(EngineState::Capturing, "capture loop ready", now)?;
                self.context.log_info("automation engine started");
                Ok(())
            }
            state if state.is_active() => Ok(()),
            EngineState::Paused => Err(EngineError::InvalidTransition(
                "engine is paused; call resume() instead of start()".to_owned(),
            )),
            EngineState::Recovering => Err(EngineError::InvalidTransition(
                "engine is recovering; call recover() to finish".to_owned(),
            )),
            _ => Err(EngineError::InvalidTransition(format!(
                "cannot start from {}",
                self.state()
            ))),
        }
    }

    /// Pause an active engine, remembering the state to resume into.
    pub fn pause(&mut self) -> Result<(), EngineError> {
        match self.state() {
            EngineState::Paused => Ok(()),
            EngineState::Idle | EngineState::Stopped => Err(EngineError::InvalidTransition(
                format!("cannot pause from {}", self.state()),
            )),
            _ => {
                let now = now_unix_ms();
                self.transition_to(EngineState::Paused, "pause requested", now)?;
                self.context.log_info("automation engine paused");
                Ok(())
            }
        }
    }

    /// Resume from `Paused` back to the previously active state.
    pub fn resume(&mut self) -> Result<(), EngineError> {
        if self.state() != EngineState::Paused {
            return Err(EngineError::InvalidTransition(format!(
                "cannot resume from {}",
                self.state()
            )));
        }
        if self.kill_switch_guard_engaged() {
            return Err(EngineError::KillSwitch(
                "kill switch engaged; cannot resume".to_owned(),
            ));
        }
        let target = self
            .state_machine
            .paused_from()
            .unwrap_or(EngineState::Capturing);
        let now = now_unix_ms();
        self.transition_to(target, "resume requested", now)?;
        self.context.log_info("automation engine resumed");
        Ok(())
    }

    /// Run recovery: enter `Recovering`, reset watchdogs/error streak, and
    /// return to `Capturing`.
    pub fn recover(&mut self, reason: impl Into<String>) -> Result<(), EngineError> {
        let reason = reason.into();
        match self.state() {
            EngineState::Idle | EngineState::Stopped => {
                return Err(EngineError::InvalidTransition(format!(
                    "cannot recover from {}",
                    self.state()
                )));
            }
            EngineState::Recovering => {}
            _ => {
                let now = now_unix_ms();
                self.transition_to(
                    EngineState::Recovering,
                    format!("recovery started: {reason}"),
                    now,
                )?;
            }
        }
        self.context.error_guard.reset();
        self.context.capture_watchdog = CaptureWatchdog::with_defaults();
        self.context.stall_detector = StallDetector::new(Duration::from_secs(
            self.context.config.gather.stuck_timeout_seconds.max(1),
        ));
        let now = now_unix_ms();
        self.transition_to(
            EngineState::Capturing,
            format!("recovered: {reason}"),
            now,
        )?;
        self.context
            .log_info(format!("engine recovery complete: {reason}"));
        Ok(())
    }

    /// Stop the engine.
    pub fn stop(&mut self, reason: impl Into<String>) -> Result<(), EngineError> {
        if self.state() == EngineState::Stopped {
            return Ok(());
        }
        let now = now_unix_ms();
        self.transition_to(EngineState::Stopped, reason, now)?;
        self.context.log_info("automation engine stopped");
        Ok(())
    }

    /// Immediately latch the kill switch and transition to `Stopped`.
    pub fn trigger_kill_switch(&mut self, reason: impl Into<String>) {
        let reason = reason.into();
        self.context.kill_switch.store(true, Ordering::SeqCst);
        let now = now_unix_ms();
        if self.state() != EngineState::Stopped {
            let _ = self.transition_to(
                EngineState::Stopped,
                format!("kill switch: {reason}"),
                now,
            );
        }
        self.context.emit_event(EngineEvent::WatchdogTriggered {
            kind: "kill_switch".to_owned(),
            detail: reason.clone(),
        });
        self.context
            .log_error(format!("KILL SWITCH triggered: {reason}"));
        self.sync_state_store();
    }

    /// Clear the latched kill switch (engine stays `Stopped` until `start`).
    pub fn reset_kill_switch(&mut self) {
        self.context.kill_switch.store(false, Ordering::SeqCst);
        if let Some(guard) = &self.hotkeys {
            guard.reset_kill_switch();
        }
        self.context.log_info("kill switch reset");
        self.sync_state_store();
    }

    fn poll_hotkeys(&mut self) -> Result<(), EngineError> {
        let Some(guard) = &self.hotkeys else {
            return Ok(());
        };
        let events = guard.poll_events();
        let kill = guard.is_kill_switch_triggered()
            || events
                .iter()
                .any(|event| matches!(event, HotkeyEvent::KillSwitch));
        if kill {
            self.trigger_kill_switch("F8 kill switch hotkey");
            return Err(EngineError::KillSwitch(
                "kill switch engaged; input blocked".to_owned(),
            ));
        }
        let mut start = false;
        let mut pause = false;
        let mut stop = false;
        for event in events {
            match event {
                HotkeyEvent::Start => start = true,
                HotkeyEvent::Pause => pause = true,
                HotkeyEvent::Stop => stop = true,
                HotkeyEvent::KillSwitch => {}
            }
        }
        if stop {
            let _ = self.stop("hotkey stop");
        } else if pause {
            let _ = self.pause();
        } else if start && matches!(self.state(), EngineState::Idle | EngineState::Stopped) {
            let _ = self.start();
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Tick loop
    // -----------------------------------------------------------------------

    fn perform_input<F>(&mut self, now: Duration, action: F) -> Result<(), EngineError>
    where
        F: FnOnce(&mut dyn InputBackend) -> Result<(), PlatformError>,
    {
        if self.context.is_cancelled() {
            return Err(EngineError::KillSwitch(
                "kill switch engaged; input refused".to_owned(),
            ));
        }
        if !self.context.action_budget.try_acquire(now) {
            return Err(EngineError::SafetyBudget(
                "action rate budget exhausted".to_owned(),
            ));
        }
        action(&mut *self.input).map_err(EngineError::Platform)
    }

    fn tap_key(&mut self, key: &str, now: Duration) -> Result<(), EngineError> {
        self.perform_input(now, |input| input.key_down(key))?;
        if self.context.is_cancelled() {
            return Err(EngineError::KillSwitch(
                "kill switch engaged; input refused".to_owned(),
            ));
        }
        self.perform_input(now, |input| input.key_up(key))?;
        Ok(())
    }

    fn input_allowed(&self) -> bool {
        // In dry-run mode only the deterministic in-memory dry-run backend is
        // allowed to receive actions; a live backend is refused outright.
        !self.context.dry_run || self.input.name() == "dry-run"
    }

    fn execute_decision(
        &mut self,
        decision: &GatherDecision,
        now: Duration,
    ) -> Result<usize, EngineError> {
        if self.context.is_cancelled() {
            return Err(EngineError::KillSwitch(
                "kill switch engaged; input refused".to_owned(),
            ));
        }
        match decision {
            GatherDecision::MoveToToken { target, .. } => {
                if !self.input_allowed() {
                    return Ok(0);
                }
                let x = target.detection.centroid.x;
                let y = target.detection.centroid.y;
                self.perform_input(now, |input| input.move_to(x, y))?;
                Ok(1)
            }
            GatherDecision::ReturnToSprinkler { position, .. } => {
                if !self.input_allowed() {
                    return Ok(0);
                }
                let x = position.x;
                let y = position.y;
                self.perform_input(now, |input| input.move_to(x, y))?;
                Ok(1)
            }
            GatherDecision::ExecutePattern { steps, .. } => {
                if !self.input_allowed() {
                    return Ok(0);
                }
                execute_flat_steps_at(
                    &mut *self.input,
                    steps,
                    self.context.kill_switch.as_ref(),
                    &mut self.context.action_budget,
                    now,
                )
            }
            GatherDecision::FallbackToPattern { pattern_name, .. } => {
                if !self.input_allowed() {
                    return Ok(0);
                }
                match self.gather.compile_pattern(pattern_name) {
                    Ok((_name, steps)) => execute_flat_steps_at(
                        &mut *self.input,
                        &steps,
                        self.context.kill_switch.as_ref(),
                        &mut self.context.action_budget,
                        now,
                    ),
                    Err(error) => {
                        self.context.log_warn(format!(
                            "fallback pattern `{pattern_name}` could not compile: {error}"
                        ));
                        Ok(0)
                    }
                }
            }
            GatherDecision::IdleSquarePatrol { step, .. } => {
                if !self.input_allowed() {
                    return Ok(0);
                }
                let key = match step % 4 {
                    0 => "w",
                    1 => "d",
                    2 => "s",
                    _ => "a",
                };
                self.tap_key(key, now)?;
                Ok(2)
            }
            GatherDecision::ConvertBackpack { .. } => {
                if !self.input_allowed() {
                    return Ok(0);
                }
                self.tap_key("e", now)?;
                Ok(2)
            }
            GatherDecision::Wait { .. } => {
                if self.context.is_cancelled() {
                    return Err(EngineError::KillSwitch(
                        "kill switch engaged".to_owned(),
                    ));
                }
                Ok(0)
            }
        }
    }

    /// Execute one engine tick.
    ///
    /// Polls hotkeys first (an `F8` kill switch immediately stops the engine
    /// and refuses all input), captures and detects a frame, ticks the gather
    /// controller, executes the decision with kill-switch/budget gating,
    /// updates watchdogs, and mirrors state into the reactive store.
    pub fn step_tick(
        &mut self,
        now_ms: u64,
        elapsed: Duration,
    ) -> Result<TickOutcome, EngineError> {
        if self.context.is_cancelled() {
            if self.state() != EngineState::Stopped {
                self.trigger_kill_switch("kill switch flag is latched");
            }
            return Err(EngineError::KillSwitch(
                "kill switch engaged; input blocked".to_owned(),
            ));
        }
        self.poll_hotkeys()?;

        match self.state() {
            EngineState::Idle => {
                return Err(EngineError::InvalidTransition(
                    "engine must be started before stepping".to_owned(),
                ));
            }
            EngineState::Stopped => {
                return Err(EngineError::Cancelled(
                    "engine is stopped; start() to run again".to_owned(),
                ));
            }
            EngineState::Paused => {
                return Ok(TickOutcome {
                    tick: self.tick,
                    state: EngineState::Paused,
                    decision: None,
                    detections: 0,
                    actions_executed: 0,
                    chosen_class: None,
                    score: None,
                    paused: true,
                    stopped: false,
                    vision_available: false,
                });
            }
            EngineState::Starting | EngineState::Recovering => {
                self.transition_to(
                    EngineState::Capturing,
                    "entering capture loop",
                    now_ms,
                )?;
            }
            _ => {}
        }

        let mut detections: Vec<Detection> = Vec::new();
        let mut capture_ok = false;
        let mut vision_ok = self.vision_available;
        match self.capture.capture() {
            Ok(frame) => {
                capture_ok = true;
                let _ = self.context.capture_watchdog.on_frame(true, elapsed);
                let min_confidence = self.context.config.vision.min_confidence;
                let max_detections =
                    self.context.config.vision.max_detections_per_frame.max(1) as usize;
                let mut found = self.detector.detect(&frame);
                found.retain(|detection| detection.confidence >= min_confidence);
                if found.len() > max_detections {
                    found.truncate(max_detections);
                }
                detections = found;
                self.context.error_guard.record_success();
            }
            Err(error) => {
                self.context.capture_watchdog.advance(elapsed);
                let action = self.context.capture_watchdog.on_failure(false);
                self.context.error_guard.record_error();
                vision_ok = false;
                self.context.emit_event(EngineEvent::WatchdogTriggered {
                    kind: "capture".to_owned(),
                    detail: error.to_string(),
                });
                self.context
                    .log_warn(format!("capture failed: {error}"));
                if matches!(action, CaptureAction::DemoteMode) {
                    self.context.emit_event(EngineEvent::WatchdogTriggered {
                        kind: "capture_demote".to_owned(),
                        detail: "consecutive capture failures reached mode demotion threshold"
                            .to_owned(),
                    });
                }
                if self.context.error_guard.should_stop() {
                    let reason = format!(
                        "consecutive errors reached {} after capture failure",
                        self.context.error_guard.max_consecutive_errors()
                    );
                    self.transition_to(EngineState::Recovering, reason.clone(), now_ms)?;
                    self.context.emit_event(EngineEvent::WatchdogTriggered {
                        kind: "error_guard".to_owned(),
                        detail: reason,
                    });
                    self.sync_state_store();
                    return Err(EngineError::SafetyBudget(format!(
                        "capture failed: {error}"
                    )));
                }
            }
        }
        let effective_vision = vision_ok && capture_ok;

        let decision = self
            .gather
            .tick(&detections, effective_vision, &mut self.context, now_ms);
        for event in self.gather.drain_events() {
            self.context.emit_event(event);
        }

        let progressed = !detections.is_empty()
            || matches!(
                decision,
                GatherDecision::MoveToToken { .. }
                    | GatherDecision::ConvertBackpack { .. }
                    | GatherDecision::ExecutePattern { .. }
                    | GatherDecision::FallbackToPattern { .. }
            );
        if self.context.stall_detector.on_tick(progressed, elapsed) {
            let detail = format!("gather made no progress for {elapsed:?}");
            self.context.emit_event(EngineEvent::WatchdogTriggered {
                kind: "stall".to_owned(),
                detail: detail.clone(),
            });
            self.context.log_warn(detail);
        }

        self.tick = self.tick.saturating_add(1);
        let budget_now = Duration::from_millis(now_ms);
        let actions_executed = match self.execute_decision(&decision, budget_now) {
            Ok(count) => count,
            Err(error) => {
                if matches!(error, EngineError::KillSwitch(_)) {
                    self.trigger_kill_switch("kill switch engaged during input execution");
                } else {
                    self.context.error_guard.record_error();
                }
                self.sync_state_store();
                return Err(error);
            }
        };

        if self.state() == EngineState::Capturing {
            self.transition_to(EngineState::Gathering, "gather loop active", now_ms)?;
        }

        let (chosen_class, chosen_score) = match &decision {
            GatherDecision::MoveToToken { score, .. } => {
                (Some(score.class_id.clone()), Some(score.final_score))
            }
            _ => (None, None),
        };
        self.sync_state_store();
        self.context.emit_event(EngineEvent::TickCompleted {
            tick: self.tick,
            state: self.state(),
            chosen_class: chosen_class.clone(),
            score: chosen_score,
        });

        Ok(TickOutcome {
            tick: self.tick,
            state: self.state(),
            decision: Some(decision),
            detections: detections.len(),
            actions_executed,
            chosen_class,
            score: chosen_score,
            paused: false,
            stopped: false,
            vision_available: effective_vision,
        })
    }

    /// Run up to `max_ticks` ticks at `tick_interval` spacing.
    ///
    /// Automatically calls [`Self::start`] when `Idle`. Stops early when the
    /// engine is paused or stopped; a kill switch returns
    /// [`EngineError::KillSwitch`].
    pub fn run_ticks(
        &mut self,
        max_ticks: u32,
        tick_interval: Duration,
    ) -> Result<RunSummary, EngineError> {
        if self.state() == EngineState::Idle {
            self.start()?;
        }
        if self.state() == EngineState::Stopped {
            return Err(if self.context.is_cancelled() {
                EngineError::KillSwitch("kill switch engaged".to_owned())
            } else {
                EngineError::Cancelled("engine is stopped".to_owned())
            });
        }
        let step_ms = (tick_interval.as_millis() as u64).max(1);
        let mut outcomes = Vec::new();
        let mut total_actions = 0usize;
        let mut chosen_classes = Vec::new();
        for _ in 0..max_ticks {
            if matches!(
                self.state(),
                EngineState::Stopped | EngineState::Paused
            ) {
                break;
            }
            let now = self.clock_ms;
            let outcome = self.step_tick(now, tick_interval)?;
            self.clock_ms = self.clock_ms.saturating_add(step_ms);
            total_actions += outcome.actions_executed;
            if let Some(class) = outcome.chosen_class.clone() {
                chosen_classes.push(class);
            }
            outcomes.push(outcome);
            if matches!(
                self.state(),
                EngineState::Stopped | EngineState::Paused
            ) {
                break;
            }
        }
        Ok(RunSummary {
            ticks_run: outcomes.len() as u32,
            final_state: self.state(),
            stopped: self.state() == EngineState::Stopped,
            paused: self.state() == EngineState::Paused,
            kill_switch: self.context.is_cancelled(),
            total_actions,
            chosen_classes,
            outcomes,
        })
    }

    /// Serializable snapshot for IPC/UI state broadcasts.
    pub fn snapshot(&self) -> EngineSnapshot {
        EngineSnapshot {
            state: self.state(),
            tick: self.tick,
            dry_run: self.context.dry_run,
            kill_switch: self.context.is_cancelled(),
            field: self.gather.field().to_owned(),
            profile_name: self.context.active_profile.name.clone(),
            profile_hash: self.context.active_profile_hash.clone(),
            paused: self.state() == EngineState::Paused,
            last_decision: self.gather.last_decision().cloned(),
            transitions: self.state_machine.history().to_vec(),
            logs: self.context.logs.entries().iter().cloned().collect(),
            events: self.context.events.clone(),
            recording_ticks: self
                .context
                .recording
                .as_ref()
                .map(|recording| recording.len())
                .unwrap_or(0),
            consecutive_errors: self.context.error_guard.consecutive_errors(),
            capture_demotions: self.context.capture_watchdog.demotions(),
            stalled_for_ms: self.context.stall_detector.stalled_for().as_millis() as u64,
        }
    }
}

fn direction_keys(direction: &str) -> Vec<&'static str> {
    let mut keys = Vec::new();
    for token in direction.split(['+', ',', ' ', '_', '-']) {
        let key = match token.trim().to_ascii_lowercase().as_str() {
            "forward" | "f" | "w" | "up" => Some("w"),
            "backward" | "back" | "b" | "s" | "down" => Some("s"),
            "left" | "l" | "a" => Some("a"),
            "right" | "r" | "d" => Some("d"),
            _ => None,
        };
        if let Some(key) = key {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

fn perform_flat_action<F>(
    input: &mut dyn InputBackend,
    kill_switch: &AtomicBool,
    budget: &mut ActionRateBudget,
    now: Duration,
    action: F,
) -> Result<(), EngineError>
where
    F: FnOnce(&mut dyn InputBackend) -> Result<(), PlatformError>,
{
    if kill_switch.load(Ordering::SeqCst) {
        return Err(EngineError::KillSwitch(
            "kill switch engaged; input refused".to_owned(),
        ));
    }
    if !budget.try_acquire(now) {
        return Err(EngineError::SafetyBudget(
            "action rate budget exhausted".to_owned(),
        ));
    }
    action(input).map_err(EngineError::Platform)
}

/// Execute a validated [`FlatStep`] stream onto an [`InputBackend`].
///
/// Every emitted input action re-checks `kill_switch` and acquires one slot
/// from the sliding-window `budget` before touching the backend. Returns the
/// number of input actions performed. `Sleep*`, camera, shift-lock, and status
/// steps are virtual and emit no OS input.
pub fn execute_flat_steps(
    input: &mut dyn InputBackend,
    steps: &[FlatStep],
    kill_switch: &AtomicBool,
    budget: &mut ActionRateBudget,
) -> Result<usize, EngineError> {
    execute_flat_steps_at(input, steps, kill_switch, budget, Duration::ZERO)
}

/// [`execute_flat_steps`] with an explicit timestamp fed to the rate budget.
pub fn execute_flat_steps_at(
    input: &mut dyn InputBackend,
    steps: &[FlatStep],
    kill_switch: &AtomicBool,
    budget: &mut ActionRateBudget,
    now: Duration,
) -> Result<usize, EngineError> {
    let mut executed = 0usize;
    for step in steps {
        if kill_switch.load(Ordering::SeqCst) {
            return Err(EngineError::KillSwitch(
                "kill switch engaged during step execution".to_owned(),
            ));
        }
        match step {
            FlatStep::MoveTo { x, y } => {
                perform_flat_action(input, kill_switch, budget, now, |backend| {
                    backend.move_to(*x, *y)
                })?;
                executed += 1;
            }
            FlatStep::WalkTo { vertex } => {
                let _ = vertex;
                perform_flat_action(input, kill_switch, budget, now, |backend| {
                    backend.click(MouseButton::Left)
                })?;
                executed += 1;
            }
            FlatStep::Key { key, hold_ms } | FlatStep::KeyPress { key, hold_ms } => {
                let _ = hold_ms;
                perform_flat_action(input, kill_switch, budget, now, |backend| {
                    backend.key_down(key)
                })?;
                executed += 1;
                perform_flat_action(input, kill_switch, budget, now, |backend| {
                    backend.key_up(key)
                })?;
                executed += 1;
            }
            FlatStep::KeyDown { key } => {
                perform_flat_action(input, kill_switch, budget, now, |backend| {
                    backend.key_down(key)
                })?;
                executed += 1;
            }
            FlatStep::KeyUp { key } => {
                perform_flat_action(input, kill_switch, budget, now, |backend| {
                    backend.key_up(key)
                })?;
                executed += 1;
            }
            FlatStep::Jump | FlatStep::Parachute => {
                perform_flat_action(input, kill_switch, budget, now, |backend| {
                    backend.key_down("Space")
                })?;
                executed += 1;
                perform_flat_action(input, kill_switch, budget, now, |backend| {
                    backend.key_up("Space")
                })?;
                executed += 1;
            }
            FlatStep::Walk {
                direction, ..
            }
            | FlatStep::WalkAsync {
                direction, ..
            }
            | FlatStep::WalkAlign {
                direction, ..
            } => {
                let keys = direction_keys(direction);
                let keys: Vec<&str> = if keys.is_empty() { vec!["w"] } else { keys };
                for key in &keys {
                    perform_flat_action(input, kill_switch, budget, now, |backend| {
                        backend.key_down(key)
                    })?;
                    executed += 1;
                }
                for key in keys.iter().rev() {
                    perform_flat_action(input, kill_switch, budget, now, |backend| {
                        backend.key_up(key)
                    })?;
                    executed += 1;
                }
            }
            FlatStep::Sleep { .. }
            | FlatStep::SleepStuds { .. }
            | FlatStep::SleepAlign { .. }
            | FlatStep::SetYaw { .. }
            | FlatStep::SetPitch { .. }
            | FlatStep::SetShiftLock { .. }
            | FlatStep::Status { .. } => {
                // Virtual steps: kill switch was checked at loop entry.
            }
        }
    }
    Ok(executed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    use nectarpilot_core::profiles::blue_profile;
    use nectarpilot_platform::{DryRunInput, InputAction, MockHotkeyGuard, StaticCapture};
    use nectarpilot_vision::ColorBlobDetector;

    #[derive(Clone)]
    struct SharedInput(Arc<Mutex<DryRunInput>>);

    impl SharedInput {
        fn new(max_actions: usize) -> Self {
            Self(Arc::new(Mutex::new(DryRunInput::new(max_actions))))
        }

        fn len(&self) -> usize {
            self.0.lock().unwrap().len()
        }

        fn actions(&self) -> Vec<InputAction> {
            self.0.lock().unwrap().actions().to_vec()
        }
    }

    impl InputBackend for SharedInput {
        fn name(&self) -> &'static str {
            "dry-run"
        }

        fn move_to(&mut self, x: f32, y: f32) -> Result<(), PlatformError> {
            self.0.lock().unwrap().move_to(x, y)
        }

        fn click(&mut self, button: MouseButton) -> Result<(), PlatformError> {
            self.0.lock().unwrap().click(button)
        }

        fn key_down(&mut self, key: &str) -> Result<(), PlatformError> {
            self.0.lock().unwrap().key_down(key)
        }

        fn key_up(&mut self, key: &str) -> Result<(), PlatformError> {
            self.0.lock().unwrap().key_up(key)
        }
    }

    fn demo_engine(
        input: SharedInput,
        hotkeys: Option<Box<dyn GlobalHotkeyGuard>>,
        config: AppConfig,
        store: PathStoreHandle,
    ) -> AutomationEngine {
        AutomationEngine::new(
            Box::new(StaticCapture::demo()),
            Box::new(input),
            Box::new(ColorBlobDetector::new(ColorBlobDetector::demo_classes())),
            hotkeys,
            config,
            store,
        )
    }

    #[test]
    fn state_machine_enforces_valid_and_invalid_transitions() {
        use EngineState::*;
        assert!(is_valid_transition(Idle, Starting));
        assert!(!is_valid_transition(Idle, Gathering));
        assert!(!is_valid_transition(Stopped, Gathering));
        assert!(is_valid_transition(Stopped, Starting));
        assert!(is_valid_transition(Starting, Capturing));
        assert!(is_valid_transition(Starting, Gathering));
        assert!(is_valid_transition(Gathering, Paused));
        assert!(is_valid_transition(Gathering, Stopped));
        assert!(is_valid_transition(Gathering, Recovering));
        assert!(is_valid_transition(Gathering, Planters));
        assert!(is_valid_transition(Planters, Traveling));
        assert!(is_valid_transition(Paused, Gathering));
        assert!(!is_valid_transition(Paused, Starting));
        assert!(is_valid_transition(Recovering, Capturing));
        assert!(!is_valid_transition(Gathering, Idle));
        assert!(!is_valid_transition(Gathering, Gathering));

        let mut machine = EngineStateMachine::new();
        assert_eq!(machine.state(), Idle);
        assert!(machine.transition(Gathering, "illegal", 0).is_err());
        let transition = machine.transition(Starting, "start", 1).unwrap().unwrap();
        assert_eq!(transition.from, Idle);
        assert_eq!(transition.to, Starting);
        // Same-state request is a no-op.
        assert!(machine.transition(Starting, "again", 2).unwrap().is_none());
        machine.transition(Capturing, "capture", 2).unwrap();
        machine.transition(Gathering, "gather", 3).unwrap();
        machine.transition(Paused, "pause", 4).unwrap();
        assert_eq!(machine.paused_from(), Some(Gathering));
        machine.transition(Recovering, "recover", 5).unwrap();
        assert_eq!(machine.paused_from(), None);
        machine.transition(Stopped, "stop", 6).unwrap();
        assert!(machine.transition(Gathering, "restart without starting", 7).is_err());
        machine.transition(Starting, "restart", 8).unwrap();
        assert!(machine.history().len() >= 7);
        assert_eq!(machine.last_transition().unwrap().to, Starting);
    }

    #[test]
    fn pause_resume_and_recover_flows() {
        let shared = SharedInput::new(1_000);
        let mut engine = demo_engine(
            shared.clone(),
            None,
            AppConfig::default(),
            PathStoreHandle::fresh(),
        );
        engine.start().unwrap();
        assert_eq!(engine.state(), EngineState::Capturing);
        let first = engine.step_tick(0, Duration::from_millis(100)).unwrap();
        assert_eq!(first.state, EngineState::Gathering);
        assert_eq!(engine.state(), EngineState::Gathering);

        engine.pause().unwrap();
        assert_eq!(engine.state(), EngineState::Paused);
        assert_eq!(engine.state_machine().paused_from(), Some(EngineState::Gathering));
        let actions_before_pause = shared.len();
        let paused_outcome = engine.step_tick(100, Duration::from_millis(100)).unwrap();
        assert!(paused_outcome.paused);
        assert_eq!(paused_outcome.actions_executed, 0);
        assert_eq!(shared.len(), actions_before_pause);
        // Cannot start while paused.
        assert!(matches!(
            engine.start(),
            Err(EngineError::InvalidTransition(_))
        ));
        engine.resume().unwrap();
        assert_eq!(engine.state(), EngineState::Gathering);
        let resumed = engine.step_tick(200, Duration::from_millis(100)).unwrap();
        assert!(!resumed.paused);
        assert!(shared.len() > actions_before_pause);

        engine.recover("simulated hiccup").unwrap();
        assert_eq!(engine.state(), EngineState::Capturing);
        let recovered = engine.step_tick(300, Duration::from_millis(100)).unwrap();
        assert_eq!(recovered.state, EngineState::Gathering);

        engine.stop("done").unwrap();
        assert_eq!(engine.state(), EngineState::Stopped);
        assert!(matches!(
            engine.step_tick(400, Duration::from_millis(100)),
            Err(EngineError::Cancelled(_))
        ));
    }

    #[test]
    fn hotkey_kill_switch_immediately_stops_and_refuses_input() {
        let shared = SharedInput::new(1_000);
        let guard = MockHotkeyGuard::new();
        let handle = guard.clone();
        let store = PathStoreHandle::fresh();
        let mut engine = demo_engine(
            shared.clone(),
            Some(Box::new(guard)),
            AppConfig::default(),
            store.clone(),
        );
        engine.start().unwrap();
        let outcome = engine.step_tick(0, Duration::from_millis(100)).unwrap();
        assert!(outcome.actions_executed >= 1);
        let actions_before_kill = shared.len();
        assert!(actions_before_kill >= 1);

        handle.trigger_kill_switch();
        let result = engine.step_tick(100, Duration::from_millis(100));
        assert!(matches!(result, Err(EngineError::KillSwitch(_))));
        assert_eq!(engine.state(), EngineState::Stopped);
        assert!(engine.context().is_cancelled());
        assert_eq!(shared.len(), actions_before_kill);
        assert_eq!(store.get_path("state.status"), Some(json!("stopped")));
        assert_eq!(store.get_path("state.kill_switch"), Some(json!(true)));
        assert!(engine.snapshot().kill_switch);

        // Subsequent steps are refused and still produce no input.
        let again = engine.step_tick(200, Duration::from_millis(100));
        assert!(matches!(again, Err(EngineError::KillSwitch(_))));
        assert_eq!(shared.len(), actions_before_kill);
        assert!(matches!(
            engine.run_ticks(4, Duration::from_millis(100)),
            Err(EngineError::KillSwitch(_))
        ));
        assert_eq!(shared.len(), actions_before_kill);
        // Starting while latched is refused too.
        assert!(matches!(engine.start(), Err(EngineError::KillSwitch(_))));

        // After an explicit reset the engine stays Stopped until start().
        engine.reset_kill_switch();
        assert!(!engine.context().is_cancelled());
        assert_eq!(engine.state(), EngineState::Stopped);
        engine.start().unwrap();
        assert_eq!(engine.state(), EngineState::Capturing);
        let restarted = engine.step_tick(300, Duration::from_millis(100)).unwrap();
        assert_eq!(restarted.state, EngineState::Gathering);
        assert!(shared.len() > actions_before_kill);
    }

    #[test]
    fn hotkey_pause_event_pauses_engine() {
        let shared = SharedInput::new(1_000);
        let guard = MockHotkeyGuard::new();
        let handle = guard.clone();
        let mut engine = demo_engine(
            shared,
            Some(Box::new(guard)),
            AppConfig::default(),
            PathStoreHandle::fresh(),
        );
        engine.start().unwrap();
        engine.step_tick(0, Duration::from_millis(100)).unwrap();
        handle.push_event(HotkeyEvent::Pause);
        let outcome = engine.step_tick(100, Duration::from_millis(100)).unwrap();
        assert!(outcome.paused);
        assert_eq!(engine.state(), EngineState::Paused);
        engine.resume().unwrap();
        assert_eq!(engine.state(), EngineState::Gathering);
    }

    #[test]
    fn execute_flat_steps_enforces_action_budget() {
        let steps = vec![
            FlatStep::MoveTo { x: 1.0, y: 2.0 },
            FlatStep::MoveTo { x: 3.0, y: 4.0 },
            FlatStep::MoveTo { x: 5.0, y: 6.0 },
        ];
        let mut input = DryRunInput::new(1_000);
        let kill = AtomicBool::new(false);
        let mut budget = ActionRateBudget::new(2);
        let result = execute_flat_steps(&mut input, &steps, &kill, &mut budget);
        assert!(matches!(result, Err(EngineError::SafetyBudget(_))));
        assert_eq!(input.len(), 2);
        assert_eq!(
            input.actions(),
            &[
                InputAction::MoveTo { x: 1.0, y: 2.0 },
                InputAction::MoveTo { x: 3.0, y: 4.0 }
            ]
        );
        // Budget remains exhausted for the same timestamp.
        let blocked = execute_flat_steps(&mut input, &steps[..1], &kill, &mut budget);
        assert!(matches!(blocked, Err(EngineError::SafetyBudget(_))));
        assert_eq!(input.len(), 2);

        // A fresh budget at a later timestamp accepts actions again.
        let later = execute_flat_steps_at(
            &mut input,
            &steps[..1],
            &kill,
            &mut budget,
            Duration::from_secs(61),
        )
        .unwrap();
        assert_eq!(later, 1);
        assert_eq!(input.len(), 3);
    }

    #[test]
    fn execute_flat_steps_maps_walk_keys_and_checks_kill_switch_mid_stream() {
        let mut input = DryRunInput::new(1_000);
        let kill = AtomicBool::new(false);
        let mut budget = ActionRateBudget::new(100);
        let steps = vec![
            FlatStep::SetYaw { yaw: 2 },
            FlatStep::Sleep { ms: 100 },
            FlatStep::Walk {
                direction: "Forward+Right".to_owned(),
                studs: 12.0,
            },
            FlatStep::KeyPress {
                key: "e".to_owned(),
                hold_ms: 40,
            },
        ];
        let count = execute_flat_steps(&mut input, &steps, &kill, &mut budget).unwrap();
        assert_eq!(count, 6);
        assert_eq!(
            input.actions(),
            &[
                InputAction::KeyDown("w".to_owned()),
                InputAction::KeyDown("d".to_owned()),
                InputAction::KeyUp("d".to_owned()),
                InputAction::KeyUp("w".to_owned()),
                InputAction::KeyDown("e".to_owned()),
                InputAction::KeyUp("e".to_owned()),
            ]
        );

        // Latched kill switch refuses every action.
        let mut latched_input = DryRunInput::new(100);
        let latched = AtomicBool::new(true);
        let mut fresh_budget = ActionRateBudget::new(100);
        let refused = execute_flat_steps(&mut latched_input, &steps, &latched, &mut fresh_budget);
        assert!(matches!(refused, Err(EngineError::KillSwitch(_))));
        assert!(latched_input.is_empty());

        // Kill switch tripped during a stream halts after the first action.
        struct KillOnFirstMove {
            flag: Arc<AtomicBool>,
            recorded: Vec<InputAction>,
        }
        impl InputBackend for KillOnFirstMove {
            fn name(&self) -> &'static str {
                "kill-on-first-move"
            }
            fn move_to(&mut self, x: f32, y: f32) -> Result<(), PlatformError> {
                self.recorded.push(InputAction::MoveTo { x, y });
                self.flag.store(true, Ordering::SeqCst);
                Ok(())
            }
            fn click(&mut self, _button: MouseButton) -> Result<(), PlatformError> {
                Ok(())
            }
            fn key_down(&mut self, _key: &str) -> Result<(), PlatformError> {
                Ok(())
            }
            fn key_up(&mut self, _key: &str) -> Result<(), PlatformError> {
                Ok(())
            }
        }
        let flag = Arc::new(AtomicBool::new(false));
        let mut backend = KillOnFirstMove {
            flag: flag.clone(),
            recorded: Vec::new(),
        };
        let mut budget = ActionRateBudget::new(100);
        let moves = vec![
            FlatStep::MoveTo { x: 1.0, y: 1.0 },
            FlatStep::MoveTo { x: 2.0, y: 2.0 },
        ];
        let result = execute_flat_steps(&mut backend, &moves, &flag, &mut budget);
        assert!(matches!(result, Err(EngineError::KillSwitch(_))));
        assert_eq!(backend.recorded.len(), 1);
    }

    #[test]
    fn deterministic_loop_runs_twelve_ticks_with_actions_and_recording() {
        let mut config = AppConfig::default();
        assert!(config.capture.dry_run);
        config.gather.profile = "balanced".to_owned();
        config.gather.mode = "balanced".to_owned();
        let store = PathStoreHandle::new(default_state_roots(&config));
        let shared = SharedInput::new(5_000);
        let mut engine = demo_engine(shared.clone(), None, config, store.clone());
        engine.start().unwrap();
        engine.set_recording_enabled(true);

        let summary = engine
            .run_ticks(12, Duration::from_millis(100))
            .expect("12 tick loop");
        assert_eq!(summary.ticks_run, 12);
        assert_eq!(summary.final_state, EngineState::Gathering);
        assert!(!summary.stopped);
        assert!(!summary.paused);
        assert!(!summary.kill_switch);
        assert!(summary.total_actions >= 12);
        assert_eq!(summary.chosen_classes.len(), 12);
        assert_eq!(summary.outcomes.len(), 12);
        for outcome in &summary.outcomes {
            assert_eq!(outcome.state, EngineState::Gathering);
            assert!(outcome.detections >= 4);
            assert!(outcome.actions_executed >= 1);
            assert!(outcome.chosen_class.is_some());
            assert!(matches!(outcome.decision, Some(GatherDecision::MoveToToken { .. })));
        }

        assert!(shared.len() >= 12);
        assert!(shared
            .actions()
            .iter()
            .any(|action| matches!(action, InputAction::MoveTo { .. })));

        let recording = engine
            .context()
            .recording
            .as_ref()
            .expect("recording should be enabled");
        assert_eq!(recording.len(), 12);
        for (index, tick) in recording.ticks().iter().enumerate() {
            assert_eq!(tick.tick as usize, index + 1);
            assert_eq!(tick.action, "move_to_token");
            assert!(tick.chosen_index.is_some());
            assert!(tick.chosen_score.is_some());
            assert!(tick.detections.len() >= 4);
        }

        // Reactive store sync.
        assert_eq!(store.get_path("state.status"), Some(json!("gathering")));
        assert_eq!(store.get_path("state.active_field"), Some(json!("")));
        assert_eq!(store.get_path("state.tick"), Some(json!(12)));
        assert_eq!(store.get_path("state.dry_run"), Some(json!(true)));
        assert_eq!(store.get_path("state.kill_switch"), Some(json!(false)));
        assert_eq!(
            store.get_path("state.macros.Default.status"),
            Some(json!("gathering"))
        );

        // Events and snapshot.
        let tick_events = engine
            .context()
            .events
            .iter()
            .filter(|event| matches!(event, EngineEvent::TickCompleted { .. }))
            .count();
        assert_eq!(tick_events, 12);
        let snapshot = engine.snapshot();
        assert_eq!(snapshot.state, EngineState::Gathering);
        assert_eq!(snapshot.tick, 12);
        assert!(snapshot.dry_run);
        assert!(!snapshot.kill_switch);
        assert_eq!(snapshot.recording_ticks, 12);
        assert!(snapshot.logs.len() >= 3);
        assert!(snapshot
            .transitions
            .iter()
            .any(|transition| transition.from == EngineState::Idle
                && transition.to == EngineState::Starting));
        assert!(snapshot
            .transitions
            .iter()
            .any(|transition| transition.from == EngineState::Starting
                && transition.to == EngineState::Capturing));
        assert!(snapshot
            .transitions
            .iter()
            .any(|transition| transition.from == EngineState::Capturing
                && transition.to == EngineState::Gathering));
        let json = serde_json::to_string(&snapshot).expect("snapshot serializes");
        assert!(json.contains("\"state\":\"gathering\""));
        assert!(json.contains("\"dry_run\":true"));
    }

    #[test]
    fn engine_vision_unavailable_uses_lua_pattern_fallback() {
        let store = PathStoreHandle::fresh();
        let shared = SharedInput::new(5_000);
        let mut engine = demo_engine(shared.clone(), None, AppConfig::default(), store);
        engine.set_field("pine_tree");
        engine.set_vision_available(false);
        engine.start().unwrap();
        let outcome = engine.step_tick(0, Duration::from_millis(100)).unwrap();
        assert!(!outcome.vision_available);
        assert_eq!(outcome.state, EngineState::Gathering);
        assert!(matches!(
            outcome.decision,
            Some(GatherDecision::FallbackToPattern { .. })
        ));
        assert!(shared.len() > 0);
        assert!(engine.context().events.iter().any(|event| matches!(
            event,
            EngineEvent::PatternFallback { field, .. } if field == "pine_tree"
        )));
    }

    #[test]
    fn engine_reloads_profile_with_event_and_hash() {
        let dir = std::env::temp_dir().join(format!(
            "nectarpilot-engine-state-profile-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("profile.json");
        let mut profile = blue_profile();
        profile.name = "Engine Hot Reload".to_owned();
        nectarpilot_core::profiles::save_profile_json(&path, &profile).unwrap();

        let shared = SharedInput::new(1_000);
        let mut engine = demo_engine(
            shared,
            None,
            AppConfig::default(),
            PathStoreHandle::fresh(),
        );
        let old_hash = engine.context().active_profile_hash.clone();
        let new_hash = engine.reload_profile(&path).unwrap();
        assert_ne!(old_hash, new_hash);
        assert_eq!(engine.gather().profile_hash(), new_hash);
        assert!(engine.context().events.iter().any(|event| matches!(
            event,
            EngineEvent::ProfileReloaded { name, hash } if name == "Engine Hot Reload" && *hash == new_hash
        )));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dry_run_refuses_non_dry_run_backend_input() {
        struct LiveLookingInput {
            inner: DryRunInput,
        }
        impl InputBackend for LiveLookingInput {
            fn name(&self) -> &'static str {
                "windows-live"
            }
            fn move_to(&mut self, x: f32, y: f32) -> Result<(), PlatformError> {
                self.inner.move_to(x, y)
            }
            fn click(&mut self, button: MouseButton) -> Result<(), PlatformError> {
                self.inner.click(button)
            }
            fn key_down(&mut self, key: &str) -> Result<(), PlatformError> {
                self.inner.key_down(key)
            }
            fn key_up(&mut self, key: &str) -> Result<(), PlatformError> {
                self.inner.key_up(key)
            }
        }
        let config = AppConfig::default();
        assert!(config.capture.dry_run && config.safety.dry_run_default);
        let store = PathStoreHandle::fresh();
        let mut engine = AutomationEngine::new(
            Box::new(StaticCapture::demo()),
            Box::new(LiveLookingInput {
                inner: DryRunInput::new(100),
            }),
            Box::new(ColorBlobDetector::new(ColorBlobDetector::demo_classes())),
            None,
            config,
            store,
        );
        engine.start().unwrap();
        let outcome = engine.step_tick(0, Duration::from_millis(100)).unwrap();
        assert_eq!(outcome.actions_executed, 0);
        assert!(matches!(
            outcome.decision,
            Some(GatherDecision::MoveToToken { .. })
        ));
    }
}
