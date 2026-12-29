//! AI and pattern gather controller (Wave 2).
//!
//! The controller turns raw vision [`Detection`]s into tracked
//! [`TokenObservation`]s, scores them with the active
//! [`AiMovementProfile`] via [`AiScorer`], applies profile action rules,
//! handles sprinkler returns, backpack conversion, drift compensation, and
//! idle-square patrols, and falls back to a bundled clean-room Lua pattern
//! whenever vision is unavailable.

use std::collections::BTreeMap;
use std::path::Path;

use nectarpilot_core::model::{ActiveBuff, Detection, GatherState, HiveColor, Point};
use nectarpilot_core::profiles::{
    load_profile_file, profile_content_hash, validate_profile, ActionRule, ActionRuleTrigger,
    AiMovementProfile, RuleContext,
};
use nectarpilot_core::scoring::{AiScorer, RichScoreBreakdown, TokenObservation};
use nectarpilot_script::{
    FlatStep, GatherRecording, GatherTickRecord, LuaBudget, LuaPatternContext, LuaSandbox,
    PatternEntry, PatternKind, PatternLibrary, PatternPlan, RecordedDetection,
};
use nectarpilot_vision::{DEMO_HEIGHT, DEMO_WIDTH};
use serde::{Deserialize, Serialize};

use crate::context::{EngineContext, EngineError, EngineEvent};

/// Gathering strategy mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GatherMode {
    /// Score detected tokens with the active movement profile.
    #[default]
    Ai,
    /// Always execute the built-in Lua pattern for the current field.
    Pattern,
    /// AI gathering with automatic Lua pattern fallback when vision fails.
    AutoFallback,
}

/// Decision produced by one gather controller tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum GatherDecision {
    MoveToToken {
        target: TokenObservation,
        score: RichScoreBreakdown,
    },
    ReturnToSprinkler {
        position: Point,
        reason: String,
    },
    ExecutePattern {
        pattern_name: String,
        steps: Vec<FlatStep>,
    },
    IdleSquarePatrol {
        step: u32,
        edge_studs: f32,
    },
    ConvertBackpack {
        percent: f32,
    },
    FallbackToPattern {
        pattern_name: String,
        reason: String,
    },
    Wait {
        ms: u64,
        reason: String,
    },
}

impl GatherDecision {
    /// Short stable tag used for recordings and snapshots.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::MoveToToken { .. } => "move_to_token",
            Self::ReturnToSprinkler { .. } => "return_to_sprinkler",
            Self::ExecutePattern { .. } => "execute_pattern",
            Self::IdleSquarePatrol { .. } => "idle_square_patrol",
            Self::ConvertBackpack { .. } => "convert_backpack",
            Self::FallbackToPattern { .. } => "fallback_to_pattern",
            Self::Wait { .. } => "wait",
        }
    }

    /// Action description stored in [`GatherTickRecord::action`].
    pub fn action_description(&self) -> String {
        match self {
            Self::MoveToToken { .. } => "move_to_token".to_owned(),
            Self::ReturnToSprinkler { .. } => "return_to_sprinkler".to_owned(),
            Self::ExecutePattern { pattern_name, .. } => {
                format!("execute_pattern:{pattern_name}")
            }
            Self::IdleSquarePatrol { step, .. } => format!("idle_square_patrol:{step}"),
            Self::ConvertBackpack { .. } => "convert_backpack".to_owned(),
            Self::FallbackToPattern { pattern_name, .. } => {
                format!("fallback_to_pattern:{pattern_name}")
            }
            Self::Wait { .. } => "wait".to_owned(),
        }
    }
}

#[derive(Debug, Clone)]
struct TokenTrack {
    class_id: String,
    centroid: Point,
    first_seen_ms: u64,
    last_seen_ms: u64,
}

fn normalize_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn hive_name(hive: HiveColor) -> &'static str {
    match hive {
        HiveColor::Blue => "blue",
        HiveColor::Red => "red",
        HiveColor::Mixed => "mixed",
    }
}

/// AI gather controller with live profile reload and Lua pattern fallback.
#[derive(Debug, Clone)]
pub struct GatherController {
    profile: AiMovementProfile,
    scorer: AiScorer,
    profile_hash: String,
    library: PatternLibrary,
    mode: GatherMode,
    field: String,
    hive: HiveColor,
    origin: Point,
    sprinkler: Option<Point>,
    sprinkler_anchor_ms: Option<u64>,
    last_sprinkler_return_ms: Option<u64>,
    sprinkler_returns: u32,
    backpack_percent: f32,
    backpack_convert_percent: f32,
    balloon_full: bool,
    recording_enabled: bool,
    events: Vec<EngineEvent>,
    pattern_cache: BTreeMap<String, Vec<FlatStep>>,
    tracks: Vec<TokenTrack>,
    tick: u64,
    started_ms: Option<u64>,
    last_tick_ms: Option<u64>,
    last_tick_field: Option<String>,
    pattern_interval_secs: f32,
    last_pattern_ms: Option<u64>,
    recent_classes: Vec<String>,
    active_buffs: Vec<String>,
    flame_heat: f32,
    idle_active: bool,
    idle_step: u32,
    idle_laps_completed: u32,
    idle_lap_uninterruptible: bool,
    drift_offset: Point,
    drift_enabled: bool,
    prev_centroids: BTreeMap<String, Point>,
    fallback_key: Option<(String, String)>,
    fallback_active: bool,
    last_decision: Option<GatherDecision>,
}

impl GatherController {
    /// Create a controller for `profile`, preloaded with the bundled patterns.
    pub fn new(profile: AiMovementProfile) -> Self {
        Self::with_library(profile, PatternLibrary::with_builtins())
    }

    /// Create a controller backed by an explicit [`PatternLibrary`].
    pub fn with_library(profile: AiMovementProfile, library: PatternLibrary) -> Self {
        let hash = profile_content_hash(&profile);
        let hive = profile.hive;
        Self {
            scorer: AiScorer::new(profile.clone()),
            profile,
            profile_hash: hash,
            library,
            mode: GatherMode::Ai,
            field: String::new(),
            hive,
            origin: Point::new(DEMO_WIDTH as f32 / 2.0, DEMO_HEIGHT as f32 / 2.0),
            sprinkler: None,
            sprinkler_anchor_ms: None,
            last_sprinkler_return_ms: None,
            sprinkler_returns: 0,
            backpack_percent: 0.0,
            backpack_convert_percent: 95.0,
            balloon_full: false,
            recording_enabled: false,
            events: Vec::new(),
            pattern_cache: BTreeMap::new(),
            tracks: Vec::new(),
            tick: 0,
            started_ms: None,
            last_tick_ms: None,
            last_tick_field: None,
            pattern_interval_secs: 15.0,
            last_pattern_ms: None,
            recent_classes: Vec::new(),
            active_buffs: Vec::new(),
            flame_heat: 0.0,
            idle_active: false,
            idle_step: 0,
            idle_laps_completed: 0,
            idle_lap_uninterruptible: false,
            drift_offset: Point::default(),
            drift_enabled: true,
            prev_centroids: BTreeMap::new(),
            fallback_key: None,
            fallback_active: false,
            last_decision: None,
        }
    }

    // -----------------------------------------------------------------------
    // Accessors and configuration
    // -----------------------------------------------------------------------

    pub fn profile(&self) -> &AiMovementProfile {
        &self.profile
    }

    pub fn profile_hash(&self) -> &str {
        &self.profile_hash
    }

    pub fn scorer(&self) -> &AiScorer {
        &self.scorer
    }

    pub fn library(&self) -> &PatternLibrary {
        &self.library
    }

    pub fn library_mut(&mut self) -> &mut PatternLibrary {
        self.pattern_cache.clear();
        &mut self.library
    }

    pub fn mode(&self) -> GatherMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: GatherMode) {
        self.mode = mode;
    }

    pub fn field(&self) -> &str {
        &self.field
    }

    /// Switch fields, resetting field-scoped sprinkler/patrol/drift state.
    pub fn set_field(&mut self, field: impl Into<String>) {
        let field = field.into();
        if field == self.field {
            return;
        }
        self.field = field;
        self.sprinkler = None;
        self.sprinkler_anchor_ms = None;
        self.last_sprinkler_return_ms = None;
        self.reset_idle_patrol();
        self.drift_offset = Point::default();
        self.prev_centroids.clear();
        self.tracks.clear();
        self.last_pattern_ms = None;
    }

    pub fn hive(&self) -> HiveColor {
        self.hive
    }

    /// Override the hive color (updates the scorer profile when it changes).
    pub fn set_hive(&mut self, hive: HiveColor) {
        if self.hive == hive && self.profile.hive == hive {
            return;
        }
        self.hive = hive;
        self.profile.hive = hive;
        self.scorer = AiScorer::new(self.profile.clone());
        self.profile_hash = profile_content_hash(&self.profile);
    }

    pub fn origin(&self) -> Point {
        self.origin
    }

    pub fn set_origin(&mut self, origin: Point) {
        self.origin = origin;
    }

    pub fn sprinkler(&self) -> Option<Point> {
        self.sprinkler
    }

    pub fn set_sprinkler(&mut self, position: Option<Point>) {
        self.sprinkler = position;
        self.last_sprinkler_return_ms = None;
        self.sprinkler_anchor_ms = if position.is_some() {
            Some(self.last_tick_ms.unwrap_or(0))
        } else {
            None
        };
    }

    pub fn sprinkler_returns(&self) -> u32 {
        self.sprinkler_returns
    }

    pub fn backpack_percent(&self) -> f32 {
        self.backpack_percent
    }

    pub fn set_backpack_percent(&mut self, percent: f32) {
        self.backpack_percent = if percent.is_finite() {
            percent.clamp(0.0, 100.0)
        } else {
            0.0
        };
    }

    pub fn backpack_convert_percent(&self) -> f32 {
        self.backpack_convert_percent
    }

    pub fn set_backpack_convert_percent(&mut self, percent: f32) {
        self.backpack_convert_percent = if percent.is_finite() {
            percent.clamp(0.0, 100.0)
        } else {
            95.0
        };
    }

    pub fn set_balloon_full(&mut self, full: bool) {
        self.balloon_full = full;
    }

    pub fn set_active_buffs(&mut self, buffs: Vec<String>) {
        self.active_buffs = buffs;
    }

    pub fn set_flame_heat(&mut self, heat: f32) {
        self.flame_heat = if heat.is_finite() {
            heat.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    pub fn set_recent_classes(&mut self, classes: Vec<String>) {
        self.recent_classes = classes;
    }

    pub fn set_pattern_interval_secs(&mut self, seconds: f32) {
        self.pattern_interval_secs = if seconds.is_finite() && seconds >= 0.0 {
            seconds
        } else {
            0.0
        };
    }

    pub fn set_drift_compensation_enabled(&mut self, enabled: bool) {
        self.drift_enabled = enabled;
        if !enabled {
            self.drift_offset = Point::default();
        }
    }

    pub fn drift_offset(&self) -> Point {
        self.drift_offset
    }

    pub fn recording_enabled(&self) -> bool {
        self.recording_enabled
    }

    pub fn set_recording_enabled(&mut self, enabled: bool) {
        self.recording_enabled = enabled;
    }

    pub fn last_decision(&self) -> Option<&GatherDecision> {
        self.last_decision.as_ref()
    }

    pub fn tick_count(&self) -> u64 {
        self.tick
    }

    pub fn idle_step(&self) -> u32 {
        self.idle_step
    }

    pub fn idle_laps_completed(&self) -> u32 {
        self.idle_laps_completed
    }

    pub fn idle_lap_uninterruptible(&self) -> bool {
        self.idle_lap_uninterruptible
    }

    pub fn fallback_active(&self) -> bool {
        self.fallback_active
    }

    /// Drain events emitted by the controller (profile reloads, etc.).
    pub fn drain_events(&mut self) -> Vec<EngineEvent> {
        std::mem::take(&mut self.events)
    }

    // -----------------------------------------------------------------------
    // Live profile reload
    // -----------------------------------------------------------------------

    /// Validate and install a new movement profile, emitting
    /// [`EngineEvent::ProfileReloaded`].
    pub fn set_profile(&mut self, profile: AiMovementProfile) -> Result<String, EngineError> {
        self.apply_profile(profile, true)
    }

    /// Install a profile without emitting a `ProfileReloaded` event (used by
    /// the engine when its context already emitted one).
    pub fn adopt_profile(&mut self, profile: AiMovementProfile) -> Result<String, EngineError> {
        self.apply_profile(profile, false)
    }

    fn apply_profile(
        &mut self,
        profile: AiMovementProfile,
        emit: bool,
    ) -> Result<String, EngineError> {
        validate_profile(&profile)?;
        let hash = profile_content_hash(&profile);
        let name = profile.name.clone();
        self.hive = profile.hive;
        self.scorer = AiScorer::new(profile.clone());
        self.profile = profile;
        self.profile_hash = hash.clone();
        self.pattern_cache.clear();
        if emit {
            self.events.push(EngineEvent::ProfileReloaded {
                name,
                hash: hash.clone(),
            });
        }
        Ok(hash)
    }

    /// Load a `.yaml`/`.json` movement profile from disk and reload live.
    pub fn reload_profile_path(&mut self, path: &Path) -> Result<String, EngineError> {
        let profile = load_profile_file(path)?;
        self.set_profile(profile)
    }

    // -----------------------------------------------------------------------
    // Pattern library helpers
    // -----------------------------------------------------------------------

    /// Map a field name to the id of its bundled clean-room Lua pattern.
    pub fn field_pattern_id(field: &str) -> &'static str {
        match normalize_key(field).as_str() {
            "sunflower" | "meadow" => "sunflower",
            "blueflower" | "blue" => "blue_flower",
            "bamboo" => "bamboo",
            "pepper" => "pepper",
            "rose" => "rose",
            "cactus" => "cactus",
            "clover" => "clover",
            "spider" => "spider",
            "pumpkin" => "pumpkin",
            "coconut" => "coconut",
            "mountaintop" | "mountain" => "mountain",
            "pinetree" | "pine" => "pine_tree",
            _ => "squares_drift",
        }
    }

    fn field_pattern_entry(&self, field: &str) -> Option<PatternEntry> {
        let id = Self::field_pattern_id(field);
        self.library
            .get(id)
            .cloned()
            .or_else(|| self.library.get("squares_drift").cloned())
            .or_else(|| self.library.list().into_iter().next().cloned())
    }

    /// Resolve a pattern id, display name, field alias, or logical profile
    /// pattern (`field_sweep`, `sprinkler_shift`, `red_sweep`, `bloom_return`).
    pub fn resolve_pattern_entry(&self, name: &str) -> Option<PatternEntry> {
        if let Some(entry) = self.library.find(name) {
            return Some(entry.clone());
        }
        let key = normalize_key(name);
        if key.is_empty() {
            return None;
        }
        if matches!(
            key.as_str(),
            "fieldsweep" | "sprinklershift" | "redsweep" | "bloomreturn" | "return" | "idlesquare"
        ) {
            return self.field_pattern_entry(&self.field);
        }
        let mapped = match key.as_str() {
            "sunflower" | "meadow" => Some("sunflower"),
            "blueflower" | "blue" => Some("blue_flower"),
            "bamboo" => Some("bamboo"),
            "pepper" => Some("pepper"),
            "rose" => Some("rose"),
            "cactus" => Some("cactus"),
            "clover" => Some("clover"),
            "spider" => Some("spider"),
            "pumpkin" => Some("pumpkin"),
            "coconut" => Some("coconut"),
            "mountaintop" | "mountain" => Some("mountain"),
            "pinetree" | "pine" => Some("pine_tree"),
            _ => None,
        };
        mapped.and_then(|id| self.library.get(id).cloned())
    }

    fn compile_entry(&mut self, entry: &PatternEntry) -> Result<(String, Vec<FlatStep>), EngineError> {
        if let Some(steps) = self.pattern_cache.get(&entry.id) {
            return Ok((entry.name.clone(), steps.clone()));
        }
        let steps = match entry.kind {
            PatternKind::Lua => {
                let default_meta = entry.metadata.clone().unwrap_or_default();
                let context = LuaPatternContext {
                    iteration: 0,
                    length: default_meta.length,
                    width: default_meta.width,
                    repetitions: default_meta.repetitions.max(1),
                    alignment: default_meta.alignment,
                    ..LuaPatternContext::default()
                };
                let (_metadata, steps) =
                    LuaSandbox::compile_and_expand(&entry.source, &context, LuaBudget::default())
                        .map_err(EngineError::Script)?;
                steps
            }
            PatternKind::Yaml => PatternPlan::from_yaml_str(&entry.source)
                .map_err(EngineError::Script)?
                .expand()
                .map_err(EngineError::Script)?,
        };
        self.pattern_cache.insert(entry.id.clone(), steps.clone());
        Ok((entry.name.clone(), steps))
    }

    /// Compile (and cache) a pattern by id, display name, or logical alias.
    pub fn compile_pattern(&mut self, name: &str) -> Result<(String, Vec<FlatStep>), EngineError> {
        let entry = self.resolve_pattern_entry(name).ok_or_else(|| {
            EngineError::Script(nectarpilot_script::ScriptError::Invalid(format!(
                "unknown pattern `{name}`"
            )))
        })?;
        self.compile_entry(&entry)
    }

    /// Compile the bundled pattern for `field`, falling back to `squares_drift`.
    pub fn compile_field_pattern(
        &mut self,
        field: &str,
    ) -> Result<(String, Vec<FlatStep>), EngineError> {
        let entry = self.field_pattern_entry(field).ok_or_else(|| {
            EngineError::Script(nectarpilot_script::ScriptError::Invalid(
                "pattern library contains no fallback pattern".to_owned(),
            ))
        })?;
        self.compile_entry(&entry)
    }

    /// Force an executable pattern decision regardless of detections.
    pub fn force_pattern(&mut self, name: &str) -> Result<GatherDecision, EngineError> {
        let (pattern_name, steps) = self.compile_pattern(name)?;
        Ok(GatherDecision::ExecutePattern {
            pattern_name,
            steps,
        })
    }

    // -----------------------------------------------------------------------
    // Observation tracking / drift
    // -----------------------------------------------------------------------

    fn build_observations(
        &mut self,
        detections: &[Detection],
        now_ms: u64,
        _elapsed_secs: f32,
    ) -> Vec<TokenObservation> {
        // Record recently seen token classes for action-rule triggers.
        for detection in detections {
            if !self.recent_classes.contains(&detection.class_id) {
                self.recent_classes.push(detection.class_id.clone());
            }
        }
        if self.recent_classes.len() > 12 {
            let overflow = self.recent_classes.len() - 12;
            self.recent_classes.drain(..overflow);
        }

        // Estimate camera/background drift from per-class centroid deltas.
        if self.drift_enabled && !detections.is_empty() && !self.prev_centroids.is_empty() {
            let mut sum_dx = 0.0f32;
            let mut sum_dy = 0.0f32;
            let mut count = 0u32;
            for detection in detections {
                if let Some(prev) = self.prev_centroids.get(&detection.class_id) {
                    let dx = detection.centroid.x - prev.x;
                    let dy = detection.centroid.y - prev.y;
                    if dx.is_finite() && dy.is_finite() && dx.abs() <= 250.0 && dy.abs() <= 250.0 {
                        sum_dx += dx;
                        sum_dy += dy;
                        count += 1;
                    }
                }
            }
            if count > 0 {
                let alpha = 0.2f32;
                let avg_dx = sum_dx / count as f32;
                let avg_dy = sum_dy / count as f32;
                self.drift_offset.x =
                    (self.drift_offset.x * (1.0 - alpha) + avg_dx * alpha).clamp(-250.0, 250.0);
                self.drift_offset.y =
                    (self.drift_offset.y * (1.0 - alpha) + avg_dy * alpha).clamp(-250.0, 250.0);
            }
        }
        self.prev_centroids.clear();
        for detection in detections {
            self.prev_centroids
                .entry(detection.class_id.clone())
                .or_insert(detection.centroid);
        }

        // Track per-token first-seen / last-seen timestamps.
        const TRACK_WINDOW_MS: u64 = 5_000;
        const MATCH_RADIUS_PX: f32 = 24.0;
        self.tracks.retain(|track| {
            track.last_seen_ms > now_ms
                || now_ms.saturating_sub(track.last_seen_ms) <= TRACK_WINDOW_MS
        });
        let mut matched = vec![false; self.tracks.len()];
        let mut track_indices = Vec::with_capacity(detections.len());
        for detection in detections {
            let mut best: Option<(usize, f32)> = None;
            for (index, track) in self.tracks.iter().enumerate() {
                if matched[index] || track.class_id != detection.class_id {
                    continue;
                }
                let distance = track.centroid.distance_to(&detection.centroid);
                if distance <= MATCH_RADIUS_PX
                    && best.map_or(true, |(_, best_distance)| distance < best_distance)
                {
                    best = Some((index, distance));
                }
            }
            let track_index = match best {
                Some((index, _)) => {
                    matched[index] = true;
                    let track = &mut self.tracks[index];
                    track.centroid = detection.centroid;
                    track.last_seen_ms = track.last_seen_ms.max(now_ms);
                    index
                }
                None => {
                    let index = self.tracks.len();
                    self.tracks.push(TokenTrack {
                        class_id: detection.class_id.clone(),
                        centroid: detection.centroid,
                        first_seen_ms: now_ms,
                        last_seen_ms: now_ms,
                    });
                    matched.push(true);
                    index
                }
            };
            track_indices.push(track_index);
        }

        let cluster_radius = self.profile.tuning.weighted_picker.cluster_radius.max(1.0);
        let hub_reference = self.sprinkler.unwrap_or(self.origin);
        detections
            .iter()
            .enumerate()
            .map(|(index, detection)| {
                let track = &self.tracks[track_indices[index]];
                let age_secs = now_ms.saturating_sub(track.first_seen_ms) as f32 / 1000.0;
                let last_seen_secs = now_ms.saturating_sub(track.last_seen_ms) as f32 / 1000.0;
                let cluster_count = detections
                    .iter()
                    .filter(|other| {
                        other.class_id == detection.class_id
                            && detection.centroid.distance_to(&other.centroid) <= cluster_radius
                    })
                    .count()
                    .max(1) as u32;
                let hub_distance = detection.centroid.distance_to(&hub_reference);
                let mut adjusted = detection.clone();
                // Compensate for estimated camera drift by nudging the target
                // opposite to the measured frame motion.
                adjusted.centroid.x =
                    (adjusted.centroid.x - self.drift_offset.x).clamp(0.0, 4096.0);
                adjusted.centroid.y =
                    (adjusted.centroid.y - self.drift_offset.y).clamp(0.0, 4096.0);
                TokenObservation::new(adjusted)
                    .with_age_secs(age_secs)
                    .with_last_seen_secs(last_seen_secs)
                    .with_cluster_count(cluster_count)
                    .with_hub_distance_px(hub_distance)
            })
            .collect()
    }

    // -----------------------------------------------------------------------
    // Sprinkler / idle patrol / rule helpers
    // -----------------------------------------------------------------------

    fn sprinkler_elapsed_secs(&self, now_ms: u64) -> f32 {
        let anchor = self
            .last_sprinkler_return_ms
            .or(self.sprinkler_anchor_ms)
            .unwrap_or(now_ms);
        now_ms.saturating_sub(anchor) as f32 / 1000.0
    }

    fn sprinkler_ready(&self, now_ms: u64) -> bool {
        if self.sprinkler.is_none() {
            return false;
        }
        let red_skip = self.profile.hive == HiveColor::Red
            && self.profile.tuning.red_gather.skip_sprinkler_cooldown;
        if red_skip {
            return true;
        }
        let cooldown = self.profile.tuning.weighted_picker.sprinkler_cooldown_secs.max(0.0);
        self.sprinkler_elapsed_secs(now_ms) >= cooldown
    }

    fn pattern_due(&self, now_ms: u64) -> bool {
        if self.pattern_interval_secs <= 0.0 {
            return false;
        }
        let interval_ms = (self.pattern_interval_secs * 1000.0) as u64;
        let last = self
            .last_pattern_ms
            .or(self.started_ms)
            .unwrap_or(now_ms);
        now_ms.saturating_sub(last) >= interval_ms
    }

    fn reset_idle_patrol(&mut self) {
        self.idle_active = false;
        self.idle_step = 0;
        self.idle_laps_completed = 0;
        self.idle_lap_uninterruptible = false;
    }

    fn next_idle_step(&mut self) -> (u32, f32) {
        if !self.idle_active {
            self.idle_active = true;
            self.idle_step = 0;
        }
        if self.idle_step == 0 {
            let every_n = self
                .profile
                .tuning
                .idle_square_uninterruptible_every_n_laps;
            let next_lap = self.idle_laps_completed + 1;
            self.idle_lap_uninterruptible = every_n > 0 && next_lap % every_n == 0;
        }
        let step = self.idle_step;
        self.idle_step += 1;
        if self.idle_step >= 4 {
            self.idle_step = 0;
            self.idle_laps_completed = self.idle_laps_completed.saturating_add(1);
            self.idle_lap_uninterruptible = false;
        }
        (
            step,
            self.profile.tuning.idle_square_walk_edge_studs,
        )
    }

    fn available_pattern_names(&self) -> Vec<String> {
        self.profile
            .patterns
            .iter()
            .filter(|pattern| self.resolve_pattern_entry(pattern).is_some())
            .cloned()
            .collect()
    }

    fn rule_context(
        &self,
        trigger: ActionRuleTrigger,
        sprinkler_available: bool,
        elapsed_secs: f32,
    ) -> RuleContext {
        RuleContext {
            trigger,
            field: self.field.clone(),
            active_buffs: self.active_buffs.clone(),
            recent_classes: self.recent_classes.clone(),
            class_id: None,
            flame_heat: if self.flame_heat > 0.0 {
                Some(self.flame_heat)
            } else {
                None
            },
            sprinkler_available,
            available_patterns: self.available_pattern_names(),
            elapsed_secs,
        }
    }

    fn try_execute_rule_pattern(
        &mut self,
        pattern: &str,
        now_ms: u64,
    ) -> Option<(GatherDecision, String)> {
        let entry = self.resolve_pattern_entry(pattern)?;
        match self.compile_entry(&entry) {
            Ok((pattern_name, steps)) => {
                self.last_pattern_ms = Some(now_ms);
                self.reset_idle_patrol();
                Some((
                    GatherDecision::ExecutePattern {
                        pattern_name,
                        steps,
                    },
                    format!("action rule pattern: {pattern}"),
                ))
            }
            Err(_) => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_rules(
        &mut self,
        state: &GatherState,
        best: Option<(usize, &RichScoreBreakdown)>,
        now_ms: u64,
        field_changed: bool,
    ) -> Option<(GatherDecision, String, Option<usize>, Option<f32>)> {
        let sprinkler_available = self.sprinkler_ready(now_ms);

        // 1. Flame heat triggers.
        if self.flame_heat > 0.0
            && self.flame_heat >= self.profile.tuning.red_gather.flame_heat_full_threshold
        {
            let rule_ctx = self.rule_context(
                ActionRuleTrigger::FlameHigh {
                    heat: self.flame_heat,
                },
                true,
                0.0,
            );
            let rules = self.scorer.evaluate_action_rules(&rule_ctx);
            if rules
                .iter()
                .any(|rule| matches!(rule, ActionRule::ReturnToSprinkler))
            {
                if let Some(position) = self.sprinkler {
                    self.last_sprinkler_return_ms = Some(now_ms);
                    self.sprinkler_returns = self.sprinkler_returns.saturating_add(1);
                    self.reset_idle_patrol();
                    return Some((
                        GatherDecision::ReturnToSprinkler {
                            position,
                            reason: "flame high".to_owned(),
                        },
                        "return_to_sprinkler (flame high)".to_owned(),
                        None,
                        None,
                    ));
                }
            }
            for rule in &rules {
                if let ActionRule::ExecutePattern { pattern } = rule {
                    if let Some((decision, reason)) = self.try_execute_rule_pattern(pattern, now_ms)
                    {
                        return Some((decision, reason, None, None));
                    }
                }
            }
        }

        // 2. Sprinkler ready: compare the synthetic return score with best token.
        if sprinkler_available {
            let elapsed_since = self.sprinkler_elapsed_secs(now_ms);
            if let Some(rts_score) = self
                .scorer
                .synthetic_sprinkler_score(elapsed_since, state)
            {
                let beats_best = best.map_or(true, |(_, score)| rts_score >= score.final_score);
                if beats_best {
                    let rule_ctx = self.rule_context(ActionRuleTrigger::SprinklerReady, true, 0.0);
                    let rules = self.scorer.evaluate_action_rules(&rule_ctx);
                    if rules
                        .iter()
                        .any(|rule| matches!(rule, ActionRule::ReturnToSprinkler))
                    {
                        if let Some(position) = self.sprinkler {
                            self.last_sprinkler_return_ms = Some(now_ms);
                            self.sprinkler_returns = self.sprinkler_returns.saturating_add(1);
                            self.reset_idle_patrol();
                            return Some((
                                GatherDecision::ReturnToSprinkler {
                                    position,
                                    reason: format!("sprinkler ready (synthetic score {rts_score:.2})"),
                                },
                                "return_to_sprinkler".to_owned(),
                                None,
                                None,
                            ));
                        }
                    }
                }
            }
        }

        // 3. Pattern rules when no token clears the threshold and a field
        //    change / periodic interval makes a pattern due.
        if best.is_none() && (field_changed || self.pattern_due(now_ms)) {
            let trigger = if field_changed {
                ActionRuleTrigger::FieldChanged {
                    field: self.field.clone(),
                }
            } else {
                ActionRuleTrigger::Periodic {
                    elapsed_secs: self.pattern_interval_secs,
                }
            };
            let rule_ctx =
                self.rule_context(trigger, sprinkler_available, self.pattern_interval_secs);
            let rules = self.scorer.evaluate_action_rules(&rule_ctx);
            for rule in &rules {
                if let ActionRule::ExecutePattern { pattern } = rule {
                    if let Some((decision, reason)) = self.try_execute_rule_pattern(pattern, now_ms)
                    {
                        return Some((decision, reason, None, None));
                    }
                }
            }
        }

        None
    }

    /// Apply a buff-gained or token-seen trigger and execute the first
    /// matching action rule (used by external collectors).
    pub fn trigger_action_rules(
        &mut self,
        trigger: ActionRuleTrigger,
        now_ms: u64,
    ) -> Option<GatherDecision> {
        let state = self.gather_state();
        let rule_ctx = self.rule_context(trigger, self.sprinkler_ready(now_ms), 0.0);
        let rules = self.scorer.evaluate_action_rules(&rule_ctx);
        for rule in &rules {
            match rule {
                ActionRule::ReturnToSprinkler => {
                    if let Some(position) = self.sprinkler {
                        self.last_sprinkler_return_ms = Some(now_ms);
                        self.sprinkler_returns = self.sprinkler_returns.saturating_add(1);
                        self.reset_idle_patrol();
                        let _ = state;
                        return Some(GatherDecision::ReturnToSprinkler {
                            position,
                            reason: "action rule: return_to_sprinkler".to_owned(),
                        });
                    }
                }
                ActionRule::ExecutePattern { pattern } => {
                    if let Some((decision, _reason)) =
                        self.try_execute_rule_pattern(pattern, now_ms)
                    {
                        return Some(decision);
                    }
                }
                ActionRule::PreferClass { .. } => {}
            }
        }
        None
    }

    fn gather_state(&self) -> GatherState {
        GatherState {
            field: self.field.clone(),
            hive: Some(self.hive),
            backpack_percent: self.backpack_percent,
            buffs: self
                .active_buffs
                .iter()
                .map(|name| ActiveBuff {
                    name: name.clone(),
                    multiplier: 1.0,
                    remaining_seconds: 30.0,
                })
                .collect(),
            active_target: None,
        }
    }

    // -----------------------------------------------------------------------
    // Tick
    // -----------------------------------------------------------------------

    /// Advance the gather controller by one tick.
    ///
    /// `vision_available == false` triggers a graceful fallback to the bundled
    /// Lua pattern for the field and emits [`EngineEvent::PatternFallback`].
    pub fn tick(
        &mut self,
        detections: &[Detection],
        vision_available: bool,
        ctx: &mut EngineContext,
        now_ms: u64,
    ) -> GatherDecision {
        // Flush any events queued by profile reloads or rule triggers so the
        // context observes them even when driving the controller standalone.
        for event in self.drain_events() {
            ctx.emit_event(event);
        }
        let elapsed_secs = self
            .last_tick_ms
            .map(|prev| now_ms.saturating_sub(prev) as f32 / 1000.0)
            .unwrap_or(0.0);
        if self.started_ms.is_none() {
            self.started_ms = Some(now_ms);
        }
        let field_changed = self
            .last_tick_field
            .as_deref()
            .is_some_and(|previous| previous != self.field.as_str());
        self.last_tick_field = Some(self.field.clone());
        self.last_tick_ms = Some(now_ms);
        self.tick = self.tick.saturating_add(1);
        let tick_no = self.tick;

        let gather_state = self.gather_state();
        let observations = self.build_observations(detections, now_ms, elapsed_secs);
        let per_observation_scores: Vec<Option<f32>> = observations
            .iter()
            .map(|observation| {
                self.scorer
                    .score_observation(observation, self.origin, &gather_state)
                    .map(|score| score.final_score)
            })
            .collect();

        let mut chosen_index: Option<usize> = None;
        let mut chosen_score: Option<f32> = None;
        let reason: String;
        let decision: GatherDecision;

        if !vision_available {
            let fallback_reason = "vision unavailable".to_owned();
            let key = (self.field.clone(), fallback_reason.clone());
            if self.fallback_key.as_ref() != Some(&key) {
                self.fallback_key = Some(key);
                self.fallback_active = true;
                ctx.emit_event(EngineEvent::PatternFallback {
                    field: self.field.clone(),
                    reason: fallback_reason.clone(),
                });
                ctx.log_warn(format!(
                    "AI gather unavailable on field {:?}; falling back to bundled Lua pattern",
                    self.field
                ));
            }
            let pattern_name = self
                .field_pattern_entry(&self.field)
                .map(|entry| entry.name)
                .unwrap_or_else(|| "squares_drift".to_owned());
            reason = format!("fallback to pattern {pattern_name}: {fallback_reason}");
            decision = GatherDecision::FallbackToPattern {
                pattern_name,
                reason: fallback_reason,
            };
        } else if self.mode == GatherMode::Pattern {
            self.fallback_key = None;
            self.fallback_active = false;
            match self.field_pattern_entry(&self.field) {
                Some(entry) => match self.compile_entry(&entry) {
                    Ok((pattern_name, steps)) => {
                        reason = format!("pattern mode: {pattern_name}");
                        decision = GatherDecision::ExecutePattern {
                            pattern_name,
                            steps,
                        };
                    }
                    Err(error) => {
                        reason = format!("pattern compile failed: {error}");
                        decision = GatherDecision::Wait {
                            ms: 500,
                            reason: reason.clone(),
                        };
                    }
                },
                None => {
                    reason = "no bundled pattern available".to_owned();
                    decision = GatherDecision::Wait {
                        ms: 500,
                        reason: reason.clone(),
                    };
                }
            }
        } else {
            self.fallback_key = None;
            self.fallback_active = false;

            if self.backpack_percent >= self.backpack_convert_percent || self.balloon_full {
                let why = if self.balloon_full {
                    "balloon full: convert backpack"
                } else {
                    "backpack full: convert backpack"
                };
                let percent = self.backpack_percent;
                self.balloon_full = false;
                self.reset_idle_patrol();
                reason = why.to_owned();
                decision = GatherDecision::ConvertBackpack { percent };
            } else if self.idle_active && self.idle_lap_uninterruptible {
                let (step, edge_studs) = self.next_idle_step();
                reason = "idle square patrol (uninterruptible lap)".to_owned();
                decision = GatherDecision::IdleSquarePatrol { step, edge_studs };
            } else {
                let best = self
                    .scorer
                    .select_best_observation(&observations, self.origin, &gather_state);
                let best_ref = best.as_ref().map(|(index, score)| (*index, score));
                if let Some((rule_decision, rule_reason, rule_index, rule_score)) =
                    self.evaluate_rules(&gather_state, best_ref, now_ms, field_changed)
                {
                    decision = rule_decision;
                    reason = rule_reason;
                    chosen_index = rule_index;
                    chosen_score = rule_score;
                } else if let Some((index, breakdown)) = best {
                    self.reset_idle_patrol();
                    let final_score = breakdown.final_score;
                    let class_id = breakdown.class_id.clone();
                    let target = observations[index].clone();
                    reason = format!("move to {class_id} (score {final_score:.3})");
                    chosen_index = Some(index);
                    chosen_score = Some(final_score);
                    decision = GatherDecision::MoveToToken {
                        target,
                        score: breakdown,
                    };
                } else {
                    let (step, edge_studs) = self.next_idle_step();
                    reason = "no candidate above threshold: idle square patrol".to_owned();
                    decision = GatherDecision::IdleSquarePatrol { step, edge_studs };
                }
            }
        }

        // Append a deterministic recording tick when enabled.
        if self.recording_enabled || ctx.recording.is_some() {
            if ctx.recording.is_none() {
                ctx.recording = Some(GatherRecording::new());
            }
            let recorded_detections = detections
                .iter()
                .enumerate()
                .map(|(index, detection)| RecordedDetection {
                    label: detection.label.clone(),
                    class_id: detection.class_id.clone(),
                    confidence: detection.confidence,
                    x: detection.bbox.x,
                    y: detection.bbox.y,
                    width: detection.bbox.width,
                    height: detection.bbox.height,
                    score: per_observation_scores.get(index).copied().flatten(),
                })
                .collect();
            let record = GatherTickRecord {
                tick: tick_no,
                timestamp_ms: now_ms,
                field: self.field.clone(),
                hive: hive_name(self.hive).to_owned(),
                backpack_percent: self.backpack_percent,
                detections: recorded_detections,
                chosen_index,
                chosen_score,
                reason: reason.clone(),
                action: decision.action_description(),
            };
            if let Some(recording) = ctx.recording.as_mut() {
                recording.append_tick(record);
            }
        }

        self.last_decision = Some(decision.clone());
        decision
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nectarpilot_core::config::AppConfig;
    use nectarpilot_core::profiles::{blue_profile, save_profile_json};
    use nectarpilot_vision::{demo_scene, ColorBlobDetector, Detector};

    fn demo_detections() -> Vec<Detection> {
        let detector = ColorBlobDetector::new(ColorBlobDetector::demo_classes());
        detector.detect(&demo_scene(0))
    }

    #[test]
    fn live_profile_reload_updates_hash_and_emits_event() {
        let dir = std::env::temp_dir().join(format!(
            "nectarpilot-engine-gather-profile-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("blue_custom.json");
        let mut profile = blue_profile();
        profile.name = "Blue Live Reloaded".to_owned();
        profile.tuning.idle_square_walk_edge_studs = 30.0;
        save_profile_json(&path, &profile).unwrap();

        let mut controller = GatherController::new(blue_profile());
        let old_hash = controller.profile_hash().to_owned();
        let new_hash = controller.reload_profile_path(&path).unwrap();
        assert_ne!(old_hash, new_hash);
        assert_eq!(controller.profile().name, "Blue Live Reloaded");
        assert_eq!(controller.profile_hash(), new_hash);
        let events = controller.drain_events();
        assert!(events.iter().any(|event| matches!(
            event,
            EngineEvent::ProfileReloaded { name, hash } if name == "Blue Live Reloaded" && *hash == new_hash
        )));
        assert!(controller.reload_profile_path(&dir.join("missing.yaml")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn demo_detections_produce_move_to_token_and_recording() {
        let detections = demo_detections();
        let mut controller = GatherController::new(blue_profile());
        controller.set_field("sunflower");
        controller.set_recording_enabled(true);
        let mut ctx = EngineContext::from_config(AppConfig::default());

        let decision = controller.tick(&detections, true, &mut ctx, 0);
        match &decision {
            GatherDecision::MoveToToken { target, score } => {
                assert!(score.final_score > 0.0);
                assert!(score.final_score >= controller.scorer().effective_movement_threshold(target.cluster_count));
                assert!(matches!(
                    target.detection.class_id.as_str(),
                    "pollen" | "honey"
                ));
            }
            other => panic!("expected MoveToToken, got {other:?}"),
        }
        let recording = ctx.recording.as_ref().expect("recording enabled");
        assert_eq!(recording.len(), 1);
        let tick = &recording.ticks()[0];
        assert_eq!(tick.tick, 1);
        assert_eq!(tick.field, "sunflower");
        assert_eq!(tick.action, "move_to_token");
        assert!(tick.chosen_index.is_some());
        assert_eq!(tick.detections.len(), detections.len());
        assert_eq!(controller.last_decision(), Some(&decision));
    }

    #[test]
    fn empty_detections_trigger_idle_square_patrol_and_uninterruptible_lap() {
        let mut profile = blue_profile();
        profile.tuning.idle_square_walk_edge_studs = 24.0;
        profile.tuning.idle_square_uninterruptible_every_n_laps = 2;
        let mut controller = GatherController::new(profile);
        let mut ctx = EngineContext::from_config(AppConfig::default());

        for (index, expected_step) in [0u32, 1, 2, 3].into_iter().enumerate() {
            let decision = controller.tick(&[], true, &mut ctx, index as u64 * 1000);
            match decision {
                GatherDecision::IdleSquarePatrol { step, edge_studs } => {
                    assert_eq!(step, expected_step);
                    assert_eq!(edge_studs, 24.0);
                }
                other => panic!("expected IdleSquarePatrol, got {other:?}"),
            }
        }
        assert_eq!(controller.idle_laps_completed(), 1);

        // Lap 2 is uninterruptible: the first empty tick starts it, then a
        // strong token detection cannot interrupt steps 1..=3.
        let decision = controller.tick(&[], true, &mut ctx, 4_000);
        assert!(matches!(
            decision,
            GatherDecision::IdleSquarePatrol { step: 0, .. }
        ));
        assert!(controller.idle_lap_uninterruptible());
        let detections = demo_detections();
        for (offset, expected_step) in [1u32, 2, 3].into_iter().enumerate() {
            let decision = controller.tick(&detections, true, &mut ctx, 5_000 + offset as u64 * 100);
            match decision {
                GatherDecision::IdleSquarePatrol { step, .. } => assert_eq!(step, expected_step),
                other => panic!("uninterruptible lap was interrupted: {other:?}"),
            }
        }
        assert!(!controller.idle_lap_uninterruptible());
        // Lap 3 is interruptible again.
        let decision = controller.tick(&detections, true, &mut ctx, 6_000);
        assert!(matches!(decision, GatherDecision::MoveToToken { .. }));
    }

    #[test]
    fn backpack_and_balloon_fullness_trigger_conversion() {
        let mut controller = GatherController::new(blue_profile());
        let mut ctx = EngineContext::from_config(AppConfig::default());
        controller.set_backpack_convert_percent(90.0);
        controller.set_backpack_percent(92.0);
        let decision = controller.tick(&[], true, &mut ctx, 0);
        match decision {
            GatherDecision::ConvertBackpack { percent } => assert!((percent - 92.0).abs() < 1e-6),
            other => panic!("expected ConvertBackpack, got {other:?}"),
        }
        controller.set_backpack_percent(10.0);
        controller.set_balloon_full(true);
        let decision = controller.tick(&[], true, &mut ctx, 1_000);
        assert!(matches!(decision, GatherDecision::ConvertBackpack { .. }));
        // Balloon latch clears after one conversion.
        let decision = controller.tick(&[], true, &mut ctx, 2_000);
        assert!(matches!(decision, GatherDecision::IdleSquarePatrol { .. }));
    }

    #[test]
    fn vision_unavailable_falls_back_to_bundled_lua_pattern() {
        let mut controller = GatherController::new(blue_profile());
        controller.set_field("pine_tree");
        let mut ctx = EngineContext::from_config(AppConfig::default());

        let decision = controller.tick(&[], false, &mut ctx, 1_000);
        match &decision {
            GatherDecision::FallbackToPattern {
                pattern_name,
                reason,
            } => {
                assert_eq!(pattern_name, "Pine Tree");
                assert!(reason.contains("vision"));
            }
            other => panic!("expected FallbackToPattern, got {other:?}"),
        }
        let fallback_events = ctx
            .events
            .iter()
            .filter(|event| matches!(event, EngineEvent::PatternFallback { .. }))
            .count();
        assert_eq!(fallback_events, 1);
        assert!(matches!(
            &ctx.events[0],
            EngineEvent::PatternFallback { field, reason } if field == "pine_tree" && reason.contains("vision")
        ));
        // The fallback pattern compiles through the Lua sandbox to real steps.
        let (name, steps) = controller.compile_field_pattern("pine_tree").unwrap();
        assert_eq!(name, "Pine Tree");
        assert!(!steps.is_empty());
        assert!(steps.iter().any(|step| matches!(step, FlatStep::Walk { .. })));

        // Repeated ticks on the same field do not spam fallback events.
        let _ = controller.tick(&[], false, &mut ctx, 2_000);
        assert_eq!(
            ctx.events
                .iter()
                .filter(|event| matches!(event, EngineEvent::PatternFallback { .. }))
                .count(),
            1
        );
        // Vision recovery resumes AI gather.
        let detections = demo_detections();
        let decision = controller.tick(&detections, true, &mut ctx, 3_000);
        assert!(matches!(decision, GatherDecision::MoveToToken { .. }));
        assert!(!controller.fallback_active());
    }

    #[test]
    fn field_change_executes_profile_pattern_rule_through_lua_sandbox() {
        let mut controller = GatherController::new(blue_profile());
        controller.set_field("sunflower");
        let mut ctx = EngineContext::from_config(AppConfig::default());
        let detections = demo_detections();
        let first = controller.tick(&detections, true, &mut ctx, 0);
        assert!(matches!(first, GatherDecision::MoveToToken { .. }));

        controller.set_field("pine_tree");
        let decision = controller.tick(&[], true, &mut ctx, 1_000);
        match decision {
            GatherDecision::ExecutePattern {
                pattern_name,
                steps,
            } => {
                assert_eq!(pattern_name, "Pine Tree");
                assert!(!steps.is_empty());
                assert!(steps.iter().any(|step| matches!(step, FlatStep::Walk { .. })));
            }
            other => panic!("expected ExecutePattern, got {other:?}"),
        }
    }

    #[test]
    fn sprinkler_tracking_returns_when_synthetic_score_wins() {
        let mut profile = blue_profile();
        profile.tuning.weighted_picker.base_movement_threshold = 5.0;
        let mut controller = GatherController::new(profile);
        controller.set_field("pine_tree");
        controller.set_sprinkler(Some(Point::new(44.0, 88.0)));
        let mut ctx = EngineContext::from_config(AppConfig::default());
        let detections = demo_detections();

        // At t=5s the sprinkler cooldown (2s) has elapsed and no token clears
        // the (raised) movement threshold, so the synthetic score wins.
        let decision = controller.tick(&detections, true, &mut ctx, 5_000);
        match decision {
            GatherDecision::ReturnToSprinkler { position, .. } => {
                assert_eq!(position, Point::new(44.0, 88.0));
            }
            other => panic!("expected ReturnToSprinkler, got {other:?}"),
        }
        assert_eq!(controller.sprinkler_returns(), 1);
        // Immediately afterwards the cooldown gates another return.
        let decision = controller.tick(&[], true, &mut ctx, 5_100);
        assert!(matches!(decision, GatherDecision::IdleSquarePatrol { .. }));
    }

    #[test]
    fn pattern_mode_executes_bundled_pattern_directly() {
        let mut controller = GatherController::new(blue_profile());
        controller.set_mode(GatherMode::Pattern);
        controller.set_field("blue_flower");
        let mut ctx = EngineContext::from_config(AppConfig::default());
        let decision = controller.tick(&[], true, &mut ctx, 0);
        match decision {
            GatherDecision::ExecutePattern {
                pattern_name,
                steps,
            } => {
                assert_eq!(pattern_name, "Blue Flower");
                assert!(!steps.is_empty());
            }
            other => panic!("expected ExecutePattern, got {other:?}"),
        }
    }

    #[test]
    fn drift_tracking_compensates_repeated_motion() {
        let mut controller = GatherController::new(blue_profile());
        let mut ctx = EngineContext::from_config(AppConfig::default());
        let mut detections = demo_detections();
        let _ = controller.tick(&detections, true, &mut ctx, 0);
        for tick in 1..=5u64 {
            for detection in &mut detections {
                detection.centroid.x += 4.0;
            }
            let _ = controller.tick(&detections, true, &mut ctx, tick * 100);
        }
        assert!(controller.drift_offset().x > 0.0);
        assert!(controller.drift_offset().x <= 250.0);
    }
}
