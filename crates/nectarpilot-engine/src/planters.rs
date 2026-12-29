//! Planter Studio executor (Wave 2).
//!
//! [`PlanterExecutor`] drives [`PlanterSolver::solve`] (and the legacy
//! [`planter_config_to_studio`] conversion), turns the resulting
//! [`PlanterSchedule`] into an executable action queue, applies runtime
//! lifecycle updates to [`PlanterRuntimeState`], tracks harvested nectar, and
//! reconciles scanned inventory with local state. Miss screenshots are written
//! strictly to a local directory and only when `screenshots_on_miss` is
//! enabled; nothing is ever uploaded.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};

use nectarpilot_core::config::PlanterConfig;
use nectarpilot_core::planters::{
    field_meta, reconcile_inventory, InventoryReconciliation, NectarType, PlanterCycle,
    PlanterKind, PlanterPlant, PlanterRuntimeState, PlanterSchedule, PlanterScheduleAction,
    PlanterSolver, PlanterStudioConfig, PlanterTrack,
};
use nectarpilot_core::scheduler::planter_config_to_studio;
use nectarpilot_script::now_unix_ms;
use nectarpilot_vision::RgbFrame;
use serde::{Deserialize, Serialize};

use crate::context::{EngineError, EngineEvent};

/// Lifecycle state of the planter executor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanterExecutorState {
    Idle,
    ScanningInventory,
    Traveling,
    Planting,
    Harvesting,
    Reconciling,
    SearchingMissing,
    BackingOff,
}

impl PlanterExecutorState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::ScanningInventory => "scanning_inventory",
            Self::Traveling => "traveling",
            Self::Planting => "planting",
            Self::Harvesting => "harvesting",
            Self::Reconciling => "reconciling",
            Self::SearchingMissing => "searching_missing",
            Self::BackingOff => "backing_off",
        }
    }
}

impl std::fmt::Display for PlanterExecutorState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Local debug frame saved when a planter is missing from inventory.
///
/// `saved_path` points at a local `.ppm` file; screenshots are only captured
/// when `PlanterStudioConfig::screenshots_on_miss` is true and are never
/// uploaded anywhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanterMissScreenshot {
    pub ts_ms: u64,
    pub planter: String,
    pub field: String,
    pub reason: String,
    pub saved_path: String,
}

impl PlanterMissScreenshot {
    pub fn path(&self) -> &Path {
        Path::new(&self.saved_path)
    }
}

/// One executable action in the planter queue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PlanterExecutionAction {
    Plan {
        horizon_minutes: u32,
    },
    Plant {
        planter: PlanterKind,
        field: String,
        slot: u32,
        combo_id: Option<String>,
    },
    Harvest {
        planter: PlanterKind,
        field: String,
        slot: u32,
        combo_id: Option<String>,
        loot: bool,
    },
    Reconcile {
        detected: BTreeMap<PlanterKind, u32>,
    },
    SearchMissing {
        planter: PlanterKind,
        field: String,
    },
}

/// Result of a completed harvest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanterHarvest {
    pub uid: String,
    pub planter: PlanterKind,
    pub field: String,
    pub nectar: NectarType,
    pub amount: f32,
    pub loot: bool,
}

/// Outcome of executing one queued action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PlanterExecuted {
    Planned(PlanterSchedule),
    Planted(PlanterPlant),
    Harvested(PlanterHarvest),
    Reconciled(InventoryReconciliation),
    Searched {
        planter: PlanterKind,
        field: String,
        still_missing: bool,
    },
}

fn canonical_field(field: &str) -> String {
    field_meta(field)
        .map(|meta| meta.field)
        .unwrap_or_else(|| field.trim().to_ascii_lowercase())
}

fn pair_key(planter: PlanterKind, field: &str) -> String {
    format!("{}/{}", planter.id(), canonical_field(field))
}

fn sanitize_component(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "unknown".to_owned()
    } else {
        cleaned
    }
}

fn cycle_duration_minutes(
    config: &PlanterStudioConfig,
    planter: PlanterKind,
    field: &str,
    combo_id: Option<&str>,
) -> f32 {
    if let Some(combo_id) = combo_id {
        if let Some(combo) = config.loot_schedules.iter().find(|combo| combo.id == combo_id) {
            if combo.duration_minutes.is_finite() && combo.duration_minutes > 0.0 {
                return combo.duration_minutes;
            }
        }
    }
    let multiplier = field_meta(field)
        .map(|meta| meta.growth_rate_multiplier)
        .unwrap_or(1.0)
        .max(0.01);
    let growth_minutes = planter.base_growth_hours() / multiplier * 60.0;
    let min_minutes = config.harvest_min_hours.max(0.0) * 60.0;
    let max_minutes = config
        .harvest_after_hours
        .max(config.harvest_min_hours)
        .max(0.0)
        * 60.0;
    if config.harvest_fully_grown {
        growth_minutes.clamp(min_minutes, max_minutes.max(min_minutes)).max(1.0)
    } else {
        min_minutes.max(1.0)
    }
}

/// Stateful Planter Studio executor.
#[derive(Debug, Clone)]
pub struct PlanterExecutor {
    config: PlanterStudioConfig,
    runtime: PlanterRuntimeState,
    state: PlanterExecutorState,
    horizon_minutes: u32,
    queue: VecDeque<PlanterExecutionAction>,
    nectar_gained: BTreeMap<NectarType, f32>,
    screenshots: Vec<PlanterMissScreenshot>,
    screenshot_dir: PathBuf,
    miss_counts: BTreeMap<String, u32>,
    events: Vec<EngineEvent>,
    last_schedule: Option<PlanterSchedule>,
}

impl PlanterExecutor {
    /// Create an executor for a Planter Studio configuration.
    pub fn new(config: PlanterStudioConfig) -> Self {
        Self {
            config,
            runtime: PlanterRuntimeState::default(),
            state: PlanterExecutorState::Idle,
            horizon_minutes: 240,
            queue: VecDeque::new(),
            nectar_gained: BTreeMap::new(),
            screenshots: Vec::new(),
            screenshot_dir: std::env::temp_dir().join("nectarpilot-planter-screenshots"),
            miss_counts: BTreeMap::new(),
            events: Vec::new(),
            last_schedule: None,
        }
    }

    /// Create an executor from a legacy M0 [`PlanterConfig`].
    pub fn from_legacy(config: &PlanterConfig) -> Self {
        let studio = planter_config_to_studio(config);
        let mut executor = Self::new(studio);
        executor.horizon_minutes = config.horizon_minutes.max(1);
        executor
    }

    /// Create an executor with pre-existing runtime state.
    pub fn with_runtime(config: PlanterStudioConfig, runtime: PlanterRuntimeState) -> Self {
        let mut executor = Self::new(config);
        executor.runtime = runtime;
        executor
    }

    /// Override the default planning horizon.
    pub fn with_horizon(mut self, horizon_minutes: u32) -> Self {
        self.horizon_minutes = horizon_minutes.max(1);
        self
    }

    /// Override the local directory used for miss screenshots.
    pub fn with_screenshot_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.screenshot_dir = dir.into();
        self
    }

    pub fn set_screenshot_dir(&mut self, dir: impl Into<PathBuf>) {
        self.screenshot_dir = dir.into();
    }

    // -----------------------------------------------------------------------
    // Accessors
    // -----------------------------------------------------------------------

    pub fn state(&self) -> PlanterExecutorState {
        self.state
    }

    pub fn config(&self) -> &PlanterStudioConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut PlanterStudioConfig {
        &mut self.config
    }

    pub fn runtime(&self) -> &PlanterRuntimeState {
        &self.runtime
    }

    pub fn runtime_mut(&mut self) -> &mut PlanterRuntimeState {
        &mut self.runtime
    }

    pub fn horizon_minutes(&self) -> u32 {
        self.horizon_minutes
    }

    pub fn last_schedule(&self) -> Option<&PlanterSchedule> {
        self.last_schedule.as_ref()
    }

    pub fn queue_len(&self) -> usize {
        self.queue.len()
    }

    pub fn pending_actions(&self) -> Vec<PlanterExecutionAction> {
        self.queue.iter().cloned().collect()
    }

    pub fn screenshots(&self) -> &[PlanterMissScreenshot] {
        &self.screenshots
    }

    pub fn take_screenshots(&mut self) -> Vec<PlanterMissScreenshot> {
        std::mem::take(&mut self.screenshots)
    }

    pub fn nectar_gained(&self) -> &BTreeMap<NectarType, f32> {
        &self.nectar_gained
    }

    pub fn nectar_gained_for(&self, nectar: NectarType) -> f32 {
        self.nectar_gained.get(&nectar).copied().unwrap_or(0.0)
    }

    pub fn total_nectar_gained(&self) -> f32 {
        self.nectar_gained.values().sum()
    }

    pub fn active_plants(&self) -> Vec<&PlanterPlant> {
        self.runtime.plants.iter().filter(|plant| plant.is_active()).collect()
    }

    pub fn active_plant_count(&self) -> usize {
        self.runtime.plants.iter().filter(|plant| plant.is_active()).count()
    }

    pub fn events(&self) -> &[EngineEvent] {
        &self.events
    }

    pub fn drain_events(&mut self) -> Vec<EngineEvent> {
        std::mem::take(&mut self.events)
    }

    fn emit_event(
        &mut self,
        action: &str,
        planter: &str,
        field: &str,
        detail: impl Into<String>,
    ) {
        self.events.push(EngineEvent::PlanterEvent {
            action: action.to_owned(),
            planter: planter.to_owned(),
            field: field.to_owned(),
            detail: detail.into(),
        });
    }

    // -----------------------------------------------------------------------
    // Planning / scheduling
    // -----------------------------------------------------------------------

    /// Solve a schedule for `horizon_minutes` without mutating runtime state.
    pub fn preview_schedule(&self, horizon_minutes: u32) -> Result<PlanterSchedule, EngineError> {
        PlanterSolver::solve(&self.config, &self.runtime, horizon_minutes)
            .map_err(|error| EngineError::Planter(error.to_string()))
    }

    fn fill_queue_from_schedule(&mut self, schedule: &PlanterSchedule) {
        for item in &schedule.items {
            let action = match item.action {
                PlanterScheduleAction::Plant => PlanterExecutionAction::Plant {
                    planter: item.planter,
                    field: item.field.clone(),
                    slot: item.slot,
                    combo_id: item.combo_id.clone(),
                },
                PlanterScheduleAction::Harvest | PlanterScheduleAction::Loot => {
                    PlanterExecutionAction::Harvest {
                        planter: item.planter,
                        field: item.field.clone(),
                        slot: item.slot,
                        combo_id: item.combo_id.clone(),
                        loot: item.action == PlanterScheduleAction::Loot,
                    }
                }
            };
            self.queue.push_back(action);
        }
    }

    /// Solve a schedule and rebuild the executable queue (`Plan`, `Plant`,
    /// `Harvest`, ...).
    pub fn build_action_queue(
        &mut self,
        horizon_minutes: u32,
    ) -> Result<Vec<PlanterExecutionAction>, EngineError> {
        let schedule = self.preview_schedule(horizon_minutes)?;
        self.horizon_minutes = horizon_minutes;
        self.last_schedule = Some(schedule.clone());
        self.queue.clear();
        self.queue
            .push_back(PlanterExecutionAction::Plan { horizon_minutes });
        self.fill_queue_from_schedule(&schedule);
        self.emit_event(
            "plan",
            "scheduler",
            "",
            format!("queued {} scheduled items", schedule.items.len()),
        );
        Ok(self.pending_actions())
    }

    pub fn enqueue(&mut self, action: PlanterExecutionAction) {
        self.queue.push_back(action);
    }

    pub fn pop_action(&mut self) -> Option<PlanterExecutionAction> {
        self.queue.pop_front()
    }

    // -----------------------------------------------------------------------
    // Inventory reconciliation / search
    // -----------------------------------------------------------------------

    /// Reconcile the local inventory against a freshly detected inventory.
    pub fn reconcile_inventory(
        &mut self,
        detected: &BTreeMap<PlanterKind, u32>,
    ) -> InventoryReconciliation {
        self.state = PlanterExecutorState::Reconciling;
        let reconciliation = reconcile_inventory(&mut self.runtime, detected);
        let missing_detail: Vec<String> = reconciliation
            .missing
            .iter()
            .map(|(kind, count)| format!("{}:{count}", kind.id()))
            .collect();
        let extra_detail: Vec<String> = reconciliation
            .extra
            .iter()
            .map(|(kind, count)| format!("{}:{count}", kind.id()))
            .collect();
        self.emit_event(
            "reconcile",
            "inventory",
            "",
            format!(
                "matched={} missing=[{}] extra=[{}]",
                reconciliation.matched.len(),
                missing_detail.join(","),
                extra_detail.join(",")
            ),
        );
        if !reconciliation.missing.is_empty() && self.config.search_missing_planters {
            for (kind, count) in &reconciliation.missing {
                if *count == 0 {
                    continue;
                }
                let field = self
                    .last_field_for_planter(*kind)
                    .unwrap_or_else(|| "sunflower".to_owned());
                for _ in 0..*count {
                    self.queue
                        .push_back(PlanterExecutionAction::SearchMissing {
                            planter: *kind,
                            field: field.clone(),
                        });
                }
            }
            self.state = PlanterExecutorState::SearchingMissing;
        } else {
            self.state = PlanterExecutorState::Idle;
        }
        reconciliation
    }

    fn last_field_for_planter(&self, kind: PlanterKind) -> Option<String> {
        self.runtime
            .tracks
            .iter()
            .rev()
            .find(|track| track.planter == kind)
            .map(|track| track.field.clone())
            .or_else(|| {
                self.config
                    .loot_schedules
                    .iter()
                    .find(|combo| combo.planter == kind)
                    .map(|combo| canonical_field(&combo.field))
            })
            .or_else(|| {
                self.runtime
                    .plants
                    .iter()
                    .rev()
                    .find(|plant| plant.planter == kind)
                    .map(|plant| plant.field.clone())
            })
    }

    /// Report whether `planter`/`field` is still inside a backoff window.
    pub fn is_backed_off(&self, planter: PlanterKind, field: &str, now_minute: f32) -> bool {
        self.runtime
            .backoff_until
            .get(&pair_key(planter, field))
            .is_some_and(|until| *until > now_minute + 1e-4)
    }

    /// Remaining backoff in minutes (0 when not backed off).
    pub fn backoff_remaining(&self, planter: PlanterKind, field: &str, now_minute: f32) -> f32 {
        self.runtime
            .backoff_until
            .get(&pair_key(planter, field))
            .map(|until| (until - now_minute).max(0.0))
            .unwrap_or(0.0)
    }

    fn update_cycle_on_plant(&mut self, key: &str, now_minute: f32, duration_minutes: f32) {
        let next_eligible = now_minute + duration_minutes;
        if let Some(cycle) = self
            .runtime
            .cycles
            .iter_mut()
            .find(|cycle| cycle.combo_id == key)
        {
            cycle.chain_index = cycle.chain_index.saturating_add(1);
            cycle.in_flight_cycle = true;
            cycle.next_eligible_minute = next_eligible;
            cycle.chain_reset_at_minute = next_eligible;
        } else {
            self.runtime.cycles.push(PlanterCycle {
                combo_id: key.to_owned(),
                chain_index: 1,
                next_eligible_minute: next_eligible,
                in_flight_cycle: true,
                chain_reset_at_minute: next_eligible,
            });
        }
    }

    fn update_track_on_plant(
        &mut self,
        planter: PlanterKind,
        field: &str,
        now_minute: f32,
        next_visit_minute: f32,
    ) {
        if let Some(track) = self
            .runtime
            .tracks
            .iter_mut()
            .find(|track| track.planter == planter && track.field == field)
        {
            track.visits = track.visits.saturating_add(1);
            track.reason = "planted".to_owned();
            track.next_visit_minute = next_visit_minute;
        } else {
            self.runtime.tracks.push(PlanterTrack {
                planter,
                field: field.to_owned(),
                since_minute: now_minute,
                reason: "planted".to_owned(),
                visits: 1,
                next_visit_minute,
            });
        }
    }

    fn update_cycle_on_backoff(&mut self, key: &str, until: f32) {
        if let Some(cycle) = self
            .runtime
            .cycles
            .iter_mut()
            .find(|cycle| cycle.combo_id == key)
        {
            cycle.in_flight_cycle = false;
            cycle.next_eligible_minute = until;
            cycle.chain_reset_at_minute = until;
        } else {
            self.runtime.cycles.push(PlanterCycle {
                combo_id: key.to_owned(),
                chain_index: 0,
                next_eligible_minute: until,
                in_flight_cycle: false,
                chain_reset_at_minute: until,
            });
        }
    }

    fn update_track_on_backoff(
        &mut self,
        planter: PlanterKind,
        field: &str,
        now_minute: f32,
        until: f32,
        reason: &str,
    ) {
        let reason_text = format!("backoff: {reason}");
        if let Some(track) = self
            .runtime
            .tracks
            .iter_mut()
            .find(|track| track.planter == planter && track.field == field)
        {
            track.reason = reason_text;
            track.next_visit_minute = until;
        } else {
            self.runtime.tracks.push(PlanterTrack {
                planter,
                field: field.to_owned(),
                since_minute: now_minute,
                reason: reason_text,
                visits: 0,
                next_visit_minute: until,
            });
        }
    }

    // -----------------------------------------------------------------------
    // Miss handling / screenshots
    // -----------------------------------------------------------------------

    /// Save a local `.ppm` debug frame for a planter miss, only when
    /// `screenshots_on_miss` is enabled. Never uploads anything.
    pub fn maybe_capture_miss_screenshot(
        &mut self,
        planter: PlanterKind,
        field: &str,
        reason: &str,
        frame: Option<&RgbFrame>,
    ) -> Option<PlanterMissScreenshot> {
        if !self.config.screenshots_on_miss {
            return None;
        }
        let ts_ms = now_unix_ms();
        let dir = self.screenshot_dir.clone();
        if std::fs::create_dir_all(&dir).is_err() {
            return None;
        }
        let base = format!(
            "miss-{}-{}-{}",
            sanitize_component(planter.id()),
            sanitize_component(field),
            ts_ms
        );
        let mut path = dir.join(format!("{base}.ppm"));
        let mut suffix = 1u32;
        while path.exists() && suffix <= 1_000 {
            path = dir.join(format!("{base}-{suffix}.ppm"));
            suffix += 1;
        }
        let (width, height, pixels): (u32, u32, &[u8]) = match frame {
            Some(frame) => (frame.width(), frame.height(), frame.as_rgb()),
            None => (1, 1, &[0, 0, 0]),
        };
        let mut bytes = Vec::with_capacity(32 + pixels.len());
        bytes.extend_from_slice(format!("P6\n{width} {height}\n255\n").as_bytes());
        bytes.extend_from_slice(pixels);
        if std::fs::write(&path, &bytes).is_err() {
            return None;
        }
        let saved_path = path.to_string_lossy().to_string();
        let screenshot = PlanterMissScreenshot {
            ts_ms,
            planter: planter.id().to_owned(),
            field: canonical_field(field),
            reason: reason.to_owned(),
            saved_path: saved_path.clone(),
        };
        self.screenshots.push(screenshot.clone());
        self.emit_event("screenshot", planter.id(), &canonical_field(field), saved_path);
        Some(screenshot)
    }

    /// Record a failed plant/harvest attempt: exponential backoff (5 min
    /// doubling up to 60 min), cycle/track updates, optional local screenshot.
    pub fn record_failed_plant(
        &mut self,
        planter: PlanterKind,
        field: &str,
        reason: &str,
        now_minute: f32,
        frame: Option<&RgbFrame>,
    ) -> Option<PlanterMissScreenshot> {
        let canonical = canonical_field(field);
        let key = format!("{}/{}", planter.id(), canonical);
        let misses = {
            let entry = self.miss_counts.entry(key.clone()).or_insert(0);
            *entry = entry.saturating_add(1);
            *entry
        };
        let exponent = misses.saturating_sub(1).min(6) as i32;
        let backoff_minutes = (5.0 * 2f32.powi(exponent)).min(60.0);
        let now = if now_minute.is_finite() { now_minute } else { 0.0 };
        let until = now + backoff_minutes;
        self.runtime.backoff_until.insert(key.clone(), until);
        self.update_cycle_on_backoff(&key, until);
        self.update_track_on_backoff(planter, &canonical, now, until, reason);
        self.state = PlanterExecutorState::BackingOff;
        let screenshot = self.maybe_capture_miss_screenshot(planter, &canonical, reason, frame);
        self.emit_event(
            "backoff",
            planter.id(),
            &canonical,
            format!("{reason} (attempt {misses}, next eligible minute {until:.1})"),
        );
        screenshot
    }

    // -----------------------------------------------------------------------
    // Plant / harvest lifecycle
    // -----------------------------------------------------------------------

    /// Attempt to plant `planter` on `field` at `now_minute`.
    ///
    /// Failures (disabled field/kind, backoff window, missing inventory,
    /// planter limit) enter [`PlanterExecutorState::BackingOff`], update
    /// cycles/tracks, and return [`EngineError::Planter`].
    pub fn plant(
        &mut self,
        planter: PlanterKind,
        field: &str,
        now_minute: f32,
        frame: Option<&RgbFrame>,
    ) -> Result<PlanterPlant, EngineError> {
        let now = if now_minute.is_finite() { now_minute } else { 0.0 };
        let Some(meta) = field_meta(field) else {
            self.record_failed_plant(planter, field, "unknown field", now, frame);
            return Err(EngineError::Planter(format!(
                "cannot plant on unknown field `{field}`"
            )));
        };
        let canonical = meta.field.clone();
        let key = format!("{}/{}", planter.id(), canonical);

        if self.config.disabled_planters.contains(&planter) {
            self.record_failed_plant(planter, &canonical, "planter kind disabled", now, frame);
            return Err(EngineError::Planter(format!(
                "planter kind {} is disabled",
                planter.id()
            )));
        }
        if self
            .config
            .disabled_fields
            .iter()
            .any(|disabled| canonical_field(disabled) == canonical)
        {
            self.record_failed_plant(planter, &canonical, "field disabled", now, frame);
            return Err(EngineError::Planter(format!(
                "field {canonical} is disabled"
            )));
        }
        if let Some(until) = self.runtime.backoff_until.get(&key).copied() {
            if until > now + 1e-4 {
                self.state = PlanterExecutorState::BackingOff;
                self.emit_event(
                    "backoff_skip",
                    planter.id(),
                    &canonical,
                    format!("backing off until minute {until:.1}"),
                );
                return Err(EngineError::Planter(format!(
                    "{key} is backing off until minute {until:.1}"
                )));
            }
        }
        if let Some(available) = self.runtime.available_count(planter) {
            let active_of_kind = self
                .runtime
                .plants
                .iter()
                .filter(|plant| plant.is_active() && plant.planter == planter)
                .count() as u32;
            if active_of_kind >= available {
                let reason = "planter missing from inventory";
                self.record_failed_plant(planter, &canonical, reason, now, frame);
                return Err(EngineError::Planter(format!(
                    "{reason}: {} (need {}, have {available})",
                    planter.id(),
                    active_of_kind + 1
                )));
            }
        }
        let active_total = self.active_plant_count() as u32;
        if active_total >= self.config.max_planters.max(1) {
            self.record_failed_plant(planter, &canonical, "planter limit reached", now, frame);
            return Err(EngineError::Planter(format!(
                "planter limit reached ({})",
                self.config.max_planters
            )));
        }

        self.state = PlanterExecutorState::Traveling;
        let seq = self
            .runtime
            .plants
            .iter()
            .filter(|plant| plant.planter == planter && plant.field == canonical)
            .map(|plant| plant.seq.saturating_add(1))
            .max()
            .unwrap_or(0);
        let mut uid = format!("{canonical}-{}-{seq}", planter.id());
        let mut dedupe = 1u32;
        while self.runtime.plants.iter().any(|plant| plant.uid == uid) {
            uid = format!("{canonical}-{}-{seq}-{dedupe}", planter.id());
            dedupe += 1;
        }
        let combo_duration = self
            .config
            .loot_schedules
            .iter()
            .find(|combo| combo.planter == planter && canonical_field(&combo.field) == canonical)
            .map(|combo| combo.duration_minutes);
        let duration = combo_duration.filter(|value| value.is_finite() && *value > 0.0).unwrap_or_else(|| {
            cycle_duration_minutes(&self.config, planter, &canonical, None)
        });
        let plant = PlanterPlant {
            uid: uid.clone(),
            planter,
            field: canonical.clone(),
            loot: false,
            seq,
            harvested: false,
            grown: false,
            full_grown: false,
            glitter: false,
            placed_minute: now,
        };
        self.runtime.plants.push(plant.clone());
        self.update_cycle_on_plant(&key, now, duration);
        self.update_track_on_plant(planter, &canonical, now, now + duration);
        self.runtime.backoff_until.remove(&key);
        self.miss_counts.remove(&key);
        self.state = PlanterExecutorState::Planting;
        self.emit_event(
            "plant",
            planter.id(),
            &canonical,
            format!("uid={uid} seq={seq} duration={duration:.1}m"),
        );
        Ok(plant)
    }

    /// Harvest the active plant identified by `uid`.
    pub fn harvest(
        &mut self,
        uid: &str,
        now_minute: f32,
        frame: Option<&RgbFrame>,
    ) -> Result<PlanterHarvest, EngineError> {
        let now = if now_minute.is_finite() { now_minute } else { 0.0 };
        let Some(index) = self
            .runtime
            .plants
            .iter()
            .position(|plant| plant.uid == uid && plant.is_active())
        else {
            let (planter, field) = self
                .runtime
                .plants
                .iter()
                .find(|plant| plant.uid == uid)
                .map(|plant| (plant.planter, plant.field.clone()))
                .unwrap_or((PlanterKind::Paper, String::new()));
            let reason = if self.runtime.plants.iter().any(|plant| plant.uid == uid) {
                "planter already harvested"
            } else {
                "active planter not found"
            };
            self.record_failed_plant(planter, &field, reason, now, frame);
            return Err(EngineError::Planter(format!("{reason}: {uid}")));
        };

        self.state = PlanterExecutorState::Harvesting;
        let (planter, field, loot) = {
            let plant = &mut self.runtime.plants[index];
            plant.harvested = true;
            plant.grown = true;
            plant.full_grown = true;
            (plant.planter, plant.field.clone(), plant.loot)
        };
        let meta = field_meta(&field);
        let nectar = meta
            .as_ref()
            .map(|meta| {
                NectarType::ALL
                    .iter()
                    .copied()
                    .max_by(|a, b| {
                        meta.nectar_affinity(*a)
                            .total_cmp(&meta.nectar_affinity(*b))
                    })
                    .unwrap_or(NectarType::Comforting)
            })
            .unwrap_or(NectarType::Comforting);
        let affinity = meta
            .as_ref()
            .map(|meta| meta.nectar_affinity(nectar))
            .unwrap_or(1.0);
        let combo_gain = self
            .config
            .loot_schedules
            .iter()
            .find(|combo| combo.planter == planter && canonical_field(&combo.field) == field)
            .map(|combo| combo.full_cycle_nectar());
        let amount = combo_gain
            .unwrap_or_else(|| planter.nectar_yield() * affinity.max(0.05))
            .max(0.0);
        let amount = if amount.is_finite() { amount } else { 0.0 };
        *self.nectar_gained.entry(nectar).or_insert(0.0) += amount;

        let key = format!("{}/{}", planter.id(), field);
        if let Some(cycle) = self
            .runtime
            .cycles
            .iter_mut()
            .find(|cycle| cycle.combo_id == key)
        {
            cycle.in_flight_cycle = false;
            cycle.next_eligible_minute = now;
            cycle.chain_reset_at_minute = now;
        } else {
            self.runtime.cycles.push(PlanterCycle {
                combo_id: key,
                chain_index: 0,
                next_eligible_minute: now,
                in_flight_cycle: false,
                chain_reset_at_minute: now,
            });
        }
        if let Some(track) = self
            .runtime
            .tracks
            .iter_mut()
            .find(|track| track.planter == planter && track.field == field)
        {
            track.reason = "harvested".to_owned();
            track.next_visit_minute = now;
        } else {
            self.runtime.tracks.push(PlanterTrack {
                planter,
                field: field.clone(),
                since_minute: now,
                reason: "harvested".to_owned(),
                visits: 1,
                next_visit_minute: now,
            });
        }
        self.emit_event(
            "harvest",
            planter.id(),
            &field,
            format!("+{amount:.2} {nectar}"),
        );
        Ok(PlanterHarvest {
            uid: uid.to_owned(),
            planter,
            field,
            nectar,
            amount,
            loot,
        })
    }

    /// Harvest every active planter in `field`.
    pub fn harvest_field(
        &mut self,
        field: &str,
        now_minute: f32,
        frame: Option<&RgbFrame>,
    ) -> Result<Vec<PlanterHarvest>, EngineError> {
        let canonical = canonical_field(field);
        let uids: Vec<String> = self
            .runtime
            .plants
            .iter()
            .filter(|plant| plant.is_active() && plant.field == canonical)
            .map(|plant| plant.uid.clone())
            .collect();
        if uids.is_empty() {
            self.record_failed_plant(
                PlanterKind::Paper,
                &canonical,
                "no active planters in field to harvest",
                now_minute,
                frame,
            );
            return Err(EngineError::Planter(format!(
                "no active planters in field `{canonical}`"
            )));
        }
        let mut harvested = Vec::with_capacity(uids.len());
        for uid in uids {
            harvested.push(self.harvest(&uid, now_minute, frame)?);
        }
        Ok(harvested)
    }

    /// Resolve a `SearchMissing` outcome: record recovery or another miss.
    pub fn search_missing(
        &mut self,
        planter: PlanterKind,
        field: &str,
        found: bool,
        now_minute: f32,
        frame: Option<&RgbFrame>,
    ) -> Result<(), EngineError> {
        self.state = PlanterExecutorState::SearchingMissing;
        let canonical = canonical_field(field);
        if found {
            let entry = self.runtime.inventory.entry(planter).or_insert(0);
            *entry = entry.saturating_add(1);
            let key = format!("{}/{}", planter.id(), canonical);
            self.runtime.backoff_until.remove(&key);
            self.miss_counts.remove(&key);
            self.state = PlanterExecutorState::Idle;
            self.emit_event("search_missing", planter.id(), &canonical, "found");
            Ok(())
        } else {
            self.record_failed_plant(
                planter,
                &canonical,
                "planter still missing after search",
                now_minute,
                frame,
            );
            Err(EngineError::Planter(format!(
                "{} still missing on {canonical}",
                planter.id()
            )))
        }
    }

    /// Execute the next queued action, if any.
    pub fn execute_next_action(
        &mut self,
        now_minute: f32,
        detected_inventory: Option<&BTreeMap<PlanterKind, u32>>,
        frame: Option<&RgbFrame>,
    ) -> Result<Option<PlanterExecuted>, EngineError> {
        let Some(action) = self.pop_action() else {
            return Ok(None);
        };
        match action {
            PlanterExecutionAction::Plan { horizon_minutes } => {
                let schedule = self.preview_schedule(horizon_minutes)?;
                self.horizon_minutes = horizon_minutes;
                self.last_schedule = Some(schedule.clone());
                self.queue.clear();
                self.fill_queue_from_schedule(&schedule);
                self.emit_event(
                    "plan",
                    "scheduler",
                    "",
                    format!("executed plan with {} items", schedule.items.len()),
                );
                Ok(Some(PlanterExecuted::Planned(schedule)))
            }
            PlanterExecutionAction::Plant {
                planter,
                field,
                slot,
                combo_id,
            } => {
                if let Some(detected) = detected_inventory {
                    let _ = self.reconcile_inventory(detected);
                }
                let plant = self.plant(planter, &field, now_minute, frame)?;
                self.emit_event(
                    "plant_action",
                    planter.id(),
                    &plant.field,
                    format!("slot={slot} combo={}", combo_id.as_deref().unwrap_or("-")),
                );
                Ok(Some(PlanterExecuted::Planted(plant)))
            }
            PlanterExecutionAction::Harvest {
                planter,
                field,
                slot,
                combo_id,
                loot,
            } => {
                let canonical = canonical_field(&field);
                let uid = self
                    .runtime
                    .plants
                    .iter()
                    .find(|plant| {
                        plant.is_active()
                            && plant.field == canonical
                            && plant.planter == planter
                    })
                    .map(|plant| plant.uid.clone());
                let Some(uid) = uid else {
                    self.record_failed_plant(
                        planter,
                        &canonical,
                        "no active planter to harvest",
                        now_minute,
                        frame,
                    );
                    return Err(EngineError::Planter(format!(
                        "no active {} planter on {canonical}",
                        planter.id()
                    )));
                };
                let mut harvest = self.harvest(&uid, now_minute, frame)?;
                harvest.loot = harvest.loot || loot;
                self.emit_event(
                    "harvest_action",
                    planter.id(),
                    &canonical,
                    format!("slot={slot} combo={}", combo_id.as_deref().unwrap_or("-")),
                );
                Ok(Some(PlanterExecuted::Harvested(harvest)))
            }
            PlanterExecutionAction::Reconcile { detected } => {
                let reconciliation = self.reconcile_inventory(&detected);
                Ok(Some(PlanterExecuted::Reconciled(reconciliation)))
            }
            PlanterExecutionAction::SearchMissing { planter, field } => {
                let still_missing = self
                    .runtime
                    .available_count(planter)
                    .map(|available| available == 0)
                    .unwrap_or(false);
                if still_missing {
                    self.record_failed_plant(
                        planter,
                        &field,
                        "planter still missing after search",
                        now_minute,
                        frame,
                    );
                    Ok(Some(PlanterExecuted::Searched {
                        planter,
                        field: canonical_field(&field),
                        still_missing: true,
                    }))
                } else {
                    let key = format!("{}/{}", planter.id(), canonical_field(&field));
                    self.runtime.backoff_until.remove(&key);
                    self.miss_counts.remove(&key);
                    self.state = PlanterExecutorState::Idle;
                    self.emit_event(
                        "search_missing",
                        planter.id(),
                        &canonical_field(&field),
                        "search completed",
                    );
                    Ok(Some(PlanterExecuted::Searched {
                        planter,
                        field: canonical_field(&field),
                        still_missing: false,
                    }))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nectarpilot_core::config::PlanterTrackConfig;
    use nectarpilot_core::planters::{LootScheduleCombo, NectarTarget};
    use nectarpilot_vision::demo_scene;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nectarpilot-planter-{label}-{}-{}",
            std::process::id(),
            now_unix_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn studio_config() -> PlanterStudioConfig {
        PlanterStudioConfig {
            max_planters: 2,
            max_slots_per_nectar_early: 2,
            harvest_min_hours: 1.0,
            harvest_after_hours: 2.0,
            harvest_fully_grown: true,
            harvest_automatically: true,
            nectar_targets: vec![
                NectarTarget::new(NectarType::Comforting, 100.0).with_priority(2),
                NectarTarget::new(NectarType::Motivating, 100.0).with_priority(2),
            ],
            loot_schedules: vec![
                LootScheduleCombo {
                    id: "clover_candy".to_owned(),
                    planter: PlanterKind::Candy,
                    field: "clover".to_owned(),
                    duration_minutes: 90.0,
                    expected_nectar: 18.0,
                    points: LootScheduleCombo::default_points(),
                },
                LootScheduleCombo {
                    id: "pine_hydro".to_owned(),
                    planter: PlanterKind::Hydroponic,
                    field: "pine_tree".to_owned(),
                    duration_minutes: 120.0,
                    expected_nectar: 24.0,
                    points: LootScheduleCombo::default_points(),
                },
            ],
            search_missing_planters: true,
            screenshots_on_miss: false,
            ..PlanterStudioConfig::default()
        }
    }

    #[test]
    fn preview_schedule_generates_plants_and_harvests() {
        let executor = PlanterExecutor::new(studio_config());
        let schedule = executor.preview_schedule(180).unwrap();
        assert!(!schedule.is_empty());
        assert!(schedule.plants().next().is_some());
        assert!(schedule.harvests().next().is_some());
        assert!(schedule.items.iter().all(|item| item.at_minute <= 180));
        // Invalid horizon surfaces as a planter error.
        assert!(matches!(
            executor.preview_schedule(0),
            Err(EngineError::Planter(_))
        ));
    }

    #[test]
    fn legacy_config_converts_and_builds_executable_queue() {
        let legacy = PlanterConfig {
            enabled: true,
            max_planters: 2,
            horizon_minutes: 240,
            tracks: vec![PlanterTrackConfig {
                id: "clay_1".to_owned(),
                field: "meadow".to_owned(),
                planter: "clay".to_owned(),
                cycle_minutes: 60,
                loot_interval_minutes: 30,
            }],
        };
        let mut executor = PlanterExecutor::from_legacy(&legacy);
        assert_eq!(executor.horizon_minutes(), 240);
        let schedule = executor.preview_schedule(240).unwrap();
        assert!(!schedule.is_empty());
        let queue = executor.build_action_queue(240).unwrap();
        assert!(matches!(
            queue.first(),
            Some(PlanterExecutionAction::Plan {
                horizon_minutes: 240
            })
        ));
        assert!(queue
            .iter()
            .any(|action| matches!(action, PlanterExecutionAction::Plant { .. })));
        assert!(queue
            .iter()
            .any(|action| matches!(action, PlanterExecutionAction::Harvest { .. })));
    }

    #[test]
    fn action_queue_supports_reconcile_and_search_missing() {
        let mut executor = PlanterExecutor::new(studio_config());
        let mut detected = BTreeMap::new();
        detected.insert(PlanterKind::Candy, 2);
        executor.enqueue(PlanterExecutionAction::Reconcile {
            detected: detected.clone(),
        });
        executor.enqueue(PlanterExecutionAction::SearchMissing {
            planter: PlanterKind::Candy,
            field: "clover".to_owned(),
        });
        let pending = executor.pending_actions();
        assert_eq!(pending.len(), 2);
        assert!(matches!(
            pending[0],
            PlanterExecutionAction::Reconcile { .. }
        ));
        assert!(matches!(
            pending[1],
            PlanterExecutionAction::SearchMissing { .. }
        ));
        let outcome = executor
            .execute_next_action(0.0, Some(&detected), None)
            .unwrap()
            .unwrap();
        assert!(matches!(outcome, PlanterExecuted::Reconciled(_)));
        assert_eq!(executor.queue_len(), 1);
    }

    #[test]
    fn plant_and_harvest_lifecycle_updates_runtime_state_and_nectar() {
        let mut executor = PlanterExecutor::new(studio_config());
        let plant = executor.plant(PlanterKind::Candy, "clover", 10.0, None).unwrap();
        assert!(plant.is_active());
        assert_eq!(executor.state(), PlanterExecutorState::Planting);
        assert_eq!(executor.active_plant_count(), 1);
        assert!(executor
            .runtime()
            .cycles
            .iter()
            .any(|cycle| cycle.combo_id == "candy/clover" && cycle.in_flight_cycle));
        assert!(executor
            .runtime()
            .tracks
            .iter()
            .any(|track| track.planter == PlanterKind::Candy
                && track.field == "clover"
                && track.visits == 1));

        let harvest = executor.harvest(&plant.uid, 100.0, None).unwrap();
        assert_eq!(harvest.planter, PlanterKind::Candy);
        assert_eq!(harvest.field, "clover");
        assert!(harvest.amount > 0.0);
        assert_eq!(executor.state(), PlanterExecutorState::Harvesting);
        assert_eq!(executor.active_plant_count(), 0);
        assert!(
            (executor.total_nectar_gained() - harvest.amount).abs() < 1e-5
        );
        assert!(executor
            .runtime()
            .cycles
            .iter()
            .any(|cycle| cycle.combo_id == "candy/clover" && !cycle.in_flight_cycle));
        // Harvesting the same uid again is rejected and backs off.
        assert!(matches!(
            executor.harvest(&plant.uid, 101.0, None),
            Err(EngineError::Planter(_))
        ));
        assert_eq!(executor.state(), PlanterExecutorState::BackingOff);
    }

    #[test]
    fn failed_plant_backs_off_and_success_clears_backoff() {
        let mut config = studio_config();
        config.max_planters = 1;
        let mut executor = PlanterExecutor::new(config);
        let mut inventory = BTreeMap::new();
        inventory.insert(PlanterKind::Candy, 1);
        executor.runtime_mut().inventory = inventory;

        let first = executor.plant(PlanterKind::Candy, "clover", 0.0, None).unwrap();
        // Inventory is limited to one active Candy planter.
        let error = executor.plant(PlanterKind::Candy, "clover", 1.0, None).unwrap_err();
        assert!(matches!(error, EngineError::Planter(_)));
        assert_eq!(executor.state(), PlanterExecutorState::BackingOff);
        assert!(executor.is_backed_off(PlanterKind::Candy, "clover", 2.0));
        let until = *executor
            .runtime()
            .backoff_until
            .get("candy/clover")
            .expect("backoff entry");
        assert!(until > 1.0);
        assert!(executor
            .runtime()
            .cycles
            .iter()
            .any(|cycle| cycle.combo_id == "candy/clover" && cycle.next_eligible_minute >= until - 1e-3));
        assert!(executor
            .runtime()
            .tracks
            .iter()
            .any(|track| track.reason.starts_with("backoff:")));

        // Still inside the backoff window -> rejected without extending it.
        let error = executor.plant(PlanterKind::Candy, "clover", 2.0, None).unwrap_err();
        assert!(matches!(error, EngineError::Planter(_)));
        assert!((*executor.runtime().backoff_until.get("candy/clover").unwrap() - until).abs() < 1e-4);

        // Harvest the first planter, then advance past backoff -> succeeds.
        executor.harvest(&first.uid, 10.0, None).unwrap();
        let second = executor
            .plant(PlanterKind::Candy, "clover", until + 1.0, None)
            .unwrap();
        assert!(second.is_active());
        assert!(!executor.runtime().backoff_until.contains_key("candy/clover"));
        assert_eq!(executor.state(), PlanterExecutorState::Planting);
    }

    #[test]
    fn reconciliation_detects_missing_and_extra_and_queues_search() {
        let mut executor = PlanterExecutor::new(studio_config());
        let mut runtime_inventory = BTreeMap::new();
        runtime_inventory.insert(PlanterKind::Candy, 2);
        runtime_inventory.insert(PlanterKind::Hydroponic, 1);
        executor.runtime_mut().inventory = runtime_inventory;

        let mut detected = BTreeMap::new();
        detected.insert(PlanterKind::Candy, 1);
        detected.insert(PlanterKind::Hydroponic, 1);
        detected.insert(PlanterKind::Paper, 1);
        let reconciliation = executor.reconcile_inventory(&detected);
        assert_eq!(reconciliation.missing.get(&PlanterKind::Candy), Some(&1));
        assert_eq!(reconciliation.extra.get(&PlanterKind::Paper), Some(&1));
        assert_eq!(reconciliation.matched.get(&PlanterKind::Hydroponic), Some(&1));
        assert!(reconciliation.changed);
        assert!(reconciliation.has_differences());
        assert_eq!(executor.state(), PlanterExecutorState::SearchingMissing);
        let pending = executor.pending_actions();
        assert!(pending.iter().any(|action| matches!(
            action,
            PlanterExecutionAction::SearchMissing { planter: PlanterKind::Candy, .. }
        )));

        // With search_missing_planters disabled, no search actions are queued.
        let mut quiet = studio_config();
        quiet.search_missing_planters = false;
        let mut quiet_executor = PlanterExecutor::new(quiet);
        quiet_executor.runtime_mut().inventory = detected.clone();
        let mut smaller = detected.clone();
        smaller.insert(PlanterKind::Candy, 0);
        let recon = quiet_executor.reconcile_inventory(&smaller);
        assert!(recon.missing.contains_key(&PlanterKind::Candy));
        assert_eq!(quiet_executor.state(), PlanterExecutorState::Idle);
        assert!(quiet_executor.pending_actions().is_empty());
    }

    #[test]
    fn miss_screenshots_only_write_locally_when_enabled() {
        let dir = temp_dir("shots");
        let mut executor = PlanterExecutor::new(studio_config()).with_screenshot_dir(&dir);
        let frame = demo_scene(0);

        // Disabled -> returns None, records nothing, creates nothing.
        let shot = executor.record_failed_plant(
            PlanterKind::Candy,
            "clover",
            "missing",
            0.0,
            Some(&frame),
        );
        assert!(shot.is_none());
        assert!(executor.screenshots().is_empty());
        assert!(!dir.exists());

        // Enabled -> writes a local PPM and records its path.
        executor.config_mut().screenshots_on_miss = true;
        let shot = executor
            .record_failed_plant(
                PlanterKind::Candy,
                "clover",
                "missing",
                5.0,
                Some(&frame),
            )
            .expect("screenshot captured");
        assert_eq!(shot.planter, "candy");
        assert_eq!(shot.field, "clover");
        assert_eq!(shot.reason, "missing");
        assert!(!shot.saved_path.is_empty());
        assert!(shot.path().exists());
        let bytes = std::fs::read(shot.path()).unwrap();
        assert!(bytes.starts_with(b"P6\n"));
        assert_eq!(executor.screenshots().len(), 1);

        // Without a frame, a 1x1 placeholder PPM is still written locally.
        let placeholder = executor.maybe_capture_miss_screenshot(
            PlanterKind::Paper,
            "sunflower",
            "no frame",
            None,
        );
        let placeholder = placeholder.expect("placeholder screenshot");
        assert!(placeholder.path().exists());
        assert!(std::fs::read(placeholder.path())
            .unwrap()
            .starts_with(b"P6\n1 1\n255\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn execute_next_action_runs_plant_then_harvest_and_reconcile() {
        let mut executor = PlanterExecutor::new(studio_config());
        executor.enqueue(PlanterExecutionAction::Plant {
            planter: PlanterKind::Candy,
            field: "clover".to_owned(),
            slot: 0,
            combo_id: Some("clover_candy".to_owned()),
        });
        executor.enqueue(PlanterExecutionAction::Harvest {
            planter: PlanterKind::Candy,
            field: "clover".to_owned(),
            slot: 0,
            combo_id: Some("clover_candy".to_owned()),
            loot: false,
        });
        let planted = executor
            .execute_next_action(0.0, None, None)
            .unwrap()
            .unwrap();
        assert!(matches!(planted, PlanterExecuted::Planted(_)));
        let harvested = executor
            .execute_next_action(90.0, None, None)
            .unwrap()
            .unwrap();
        match harvested {
            PlanterExecuted::Harvested(harvest) => {
                assert_eq!(harvest.planter, PlanterKind::Candy);
                assert!(harvest.amount > 0.0);
            }
            other => panic!("expected Harvested, got {other:?}"),
        }
        assert!(executor.execute_next_action(91.0, None, None).unwrap().is_none());
    }

    #[test]
    fn planning_action_executes_and_refills_queue() {
        let mut executor = PlanterExecutor::new(studio_config());
        executor.enqueue(PlanterExecutionAction::Plan {
            horizon_minutes: 180,
        });
        let outcome = executor
            .execute_next_action(0.0, None, None)
            .unwrap()
            .unwrap();
        match outcome {
            PlanterExecuted::Planned(schedule) => {
                assert!(!schedule.is_empty());
                assert_eq!(executor.queue_len(), schedule.items.len());
            }
            other => panic!("expected Planned, got {other:?}"),
        }
    }

    #[test]
    fn search_missing_recovers_or_records_another_miss() {
        let dir = temp_dir("search");
        let config = studio_config();
        let mut executor = PlanterExecutor::new(config).with_screenshot_dir(&dir);
        let mut detected = BTreeMap::new();
        detected.insert(PlanterKind::Candy, 0);
        executor.runtime_mut().inventory = detected;
        executor
            .search_missing(PlanterKind::Candy, "clover", true, 10.0, None)
            .unwrap();
        assert_eq!(executor.state(), PlanterExecutorState::Idle);
        assert_eq!(
            executor.runtime().inventory.get(&PlanterKind::Candy),
            Some(&1)
        );

        executor.config_mut().screenshots_on_miss = true;
        let frame = demo_scene(0);
        let err = executor
            .search_missing(PlanterKind::Hydroponic, "pine_tree", false, 20.0, Some(&frame))
            .unwrap_err();
        assert!(matches!(err, EngineError::Planter(_)));
        assert_eq!(executor.screenshots().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_missing_action_executes_from_queue() {
        let mut executor = PlanterExecutor::new(studio_config());
        executor.enqueue(PlanterExecutionAction::SearchMissing {
            planter: PlanterKind::Candy,
            field: "clover".to_owned(),
        });
        let outcome = executor
            .execute_next_action(0.0, None, None)
            .unwrap()
            .unwrap();
        match outcome {
            PlanterExecuted::Searched {
                planter,
                field,
                still_missing,
            } => {
                assert_eq!(planter, PlanterKind::Candy);
                assert_eq!(field, "clover");
                assert!(!still_missing);
            }
            other => panic!("expected Searched, got {other:?}"),
        }
    }
}
