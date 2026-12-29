//! Rich AI movement profiles: tuning schema, action rules, validation,
//! content hashing, file I/O, and the five clean-room built-in defaults.
//!
//! All weights, curves, and notes here are original NectarPilot data authored
//! for this project. Profiles are plain YAML or JSON so users can inspect and
//! edit them without touching code.

use crate::curves::Curve;
use crate::error::CoreError;
use crate::model::{HiveColor, MovementProfile};
use crate::tokens::TokenClass;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Schema version understood by this crate.
pub const PROFILE_VERSION: u32 = 1;

/// Condition that caused an action-rule evaluation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActionRuleTrigger {
    /// Always evaluated.
    Always,
    /// A named buff became active or is currently active.
    BuffGained { buff: String },
    /// A token class was observed recently.
    TokenSeen { class_id: String },
    /// The gatherer moved to a new field.
    FieldChanged { field: String },
    /// Flame heat reached the given threshold.
    FlameHigh { heat: f32 },
    /// The sprinkler can be used again.
    SprinklerReady,
    /// Periodic re-evaluation after the given elapsed time.
    Periodic { elapsed_secs: f32 },
}

/// Declarative action emitted by a movement profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ActionRule {
    /// Walk back to the active sprinkler/bloom anchor.
    ReturnToSprinkler,
    /// Execute a named gather pattern.
    ExecutePattern { pattern: String },
    /// Bias scoring toward a token class by the given bonus.
    PreferClass { class_id: String, bonus: f32 },
}

/// Runtime context passed to [`crate::scoring::AiScorer::evaluate_action_rules`].
///
/// The default context is permissive: every rule in the profile is returned
/// unless a restriction (unavailable pattern, empty sprinkler availability,
/// or a class filter) excludes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleContext {
    pub trigger: ActionRuleTrigger,
    pub field: String,
    pub active_buffs: Vec<String>,
    pub recent_classes: Vec<String>,
    /// Optional candidate class being evaluated for a `PreferClass` rule.
    pub class_id: Option<String>,
    pub flame_heat: Option<f32>,
    pub sprinkler_available: bool,
    pub available_patterns: Vec<String>,
    pub elapsed_secs: f32,
}

impl Default for RuleContext {
    fn default() -> Self {
        Self {
            trigger: ActionRuleTrigger::Always,
            field: String::new(),
            active_buffs: Vec::new(),
            recent_classes: Vec::new(),
            class_id: None,
            flame_heat: None,
            sprinkler_available: true,
            available_patterns: Vec::new(),
            elapsed_secs: 0.0,
        }
    }
}

fn normalized(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

impl RuleContext {
    /// Whether the named buff is listed as active (tolerant matching).
    pub fn has_buff(&self, buff: &str) -> bool {
        let needle = normalized(buff);
        self.active_buffs.iter().any(|b| normalized(b) == needle)
    }

    /// Whether the token class was recently observed (tolerant matching).
    pub fn has_recent_class(&self, class_id: &str) -> bool {
        let needle = normalized(class_id);
        self.recent_classes.iter().any(|c| normalized(c) == needle)
    }

    /// Whether a gather pattern is allowed by the context.
    pub fn pattern_available(&self, pattern: &str) -> bool {
        self.available_patterns.is_empty()
            || self
                .available_patterns
                .iter()
                .any(|p| p.eq_ignore_ascii_case(pattern))
    }
}

impl ActionRuleTrigger {
    /// Evaluate whether this trigger is satisfied by the given context.
    pub fn is_satisfied(&self, ctx: &RuleContext) -> bool {
        match self {
            Self::Always => true,
            Self::BuffGained { buff } => ctx.has_buff(buff),
            Self::TokenSeen { class_id } => {
                ctx.has_recent_class(class_id)
                    || ctx
                        .class_id
                        .as_deref()
                        .is_some_and(|c| normalized(c) == normalized(class_id))
            }
            Self::FieldChanged { field } => {
                !ctx.field.is_empty() && normalized(&ctx.field) == normalized(field)
            }
            Self::FlameHigh { heat } => ctx.flame_heat.is_some_and(|h| h >= *heat),
            Self::SprinklerReady => ctx.sprinkler_available,
            Self::Periodic { elapsed_secs } => ctx.elapsed_secs >= *elapsed_secs,
        }
    }
}

/// Tuning for the weighted token picker used by the rich scorer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WeightedPickerTuning {
    /// Penalty curve evaluated at travel time in seconds.
    pub travel_penalty: Curve,
    /// Penalty curve evaluated at hub distance in hundreds of pixels.
    pub hub_reach_penalty: Curve,
    /// Decay curve evaluated at observation age in seconds.
    pub first_seen_decay: Curve,
    /// Decay curve evaluated at seconds since the observation was last seen.
    pub last_seen_decay: Curve,
    /// Urgency bonus curve evaluated at `age / default_lifespan`.
    pub urgency_curve: Curve,
    /// Cluster bonus curve evaluated at cluster count (bonus scales base score).
    pub cluster_curve: Curve,
    /// Radius in pixels used when counting nearby tokens into a cluster.
    pub cluster_radius: f32,
    /// Assumed movement speed in pixels per second.
    pub move_speed: f32,
    /// Fractional safety buffer added to travel time before curve evaluation.
    pub safety_margin: f32,
    /// Minimum detection confidence required to consider an observation.
    pub match_confidence: f32,
    /// Floor used when scaling the urgency bonus against small base weights.
    pub urgency_bonus_weight_min: f32,
    /// Fraction of the base score that can never be removed by hub penalty.
    pub hub_taper_floor: f32,
    /// Base score threshold required before moving to a token.
    pub base_movement_threshold: f32,
    /// Additional threshold curve evaluated at cluster count.
    pub movement_threshold_curve: Curve,
    /// Cooldown in seconds after returning to the sprinkler.
    pub sprinkler_cooldown_secs: f32,
    /// Synthetic return-to-sprinkler score curve evaluated at elapsed seconds.
    pub synthetic_rts_curve: Curve,
}

impl Default for WeightedPickerTuning {
    fn default() -> Self {
        Self {
            travel_penalty: Curve::linear_clamped(0.14, 0.0, 0.0, 0.85),
            hub_reach_penalty: Curve::linear_clamped(0.06, 0.0, 0.0, 0.8),
            first_seen_decay: Curve::exponential_clamped(1.0, -0.06, 0.0, 0.25, 1.0),
            last_seen_decay: Curve::exponential_clamped(1.0, -0.20, 0.0, 0.15, 1.0),
            urgency_curve: Curve::piecewise(vec![
                (0.0, 0.0),
                (0.25, 0.02),
                (0.5, 0.08),
                (0.8, 0.25),
                (1.0, 0.55),
            ]),
            cluster_curve: Curve::piecewise(vec![
                (0.0, 0.0),
                (1.0, 0.0),
                (2.0, 0.06),
                (4.0, 0.15),
                (8.0, 0.28),
                (16.0, 0.35),
            ]),
            cluster_radius: 16.0,
            move_speed: 300.0,
            safety_margin: 0.15,
            match_confidence: 0.5,
            urgency_bonus_weight_min: 0.6,
            hub_taper_floor: 0.3,
            base_movement_threshold: 0.35,
            movement_threshold_curve: Curve::constant(0.0),
            sprinkler_cooldown_secs: 2.0,
            synthetic_rts_curve: Curve::piecewise(vec![
                (0.0, 0.95),
                (1.0, 1.0),
                (2.5, 0.8),
                (5.0, 0.5),
                (10.0, 0.25),
            ]),
        }
    }
}

/// Red-hive gather overrides layered on top of [`WeightedPickerTuning`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RedGatherOverrides {
    /// Minimum matching observations of a class in one batch before picking it.
    pub min_matches_for_pick: u32,
    /// Scale applied to the synthetic return-to-sprinkler score in red hives.
    pub sprinkler_synthetic_score_scale: f32,
    /// Whether red gather skips the standard sprinkler cooldown gate.
    pub skip_sprinkler_cooldown: bool,
    /// Multiplier applied to the hub reach penalty in red hives.
    pub hub_reach_penalty: f32,
    /// Synthetic return-to-sprinkler curve for red hives.
    pub synthetic_rts_curve: Curve,
    /// Flame heat at or above which flame handling is fully active.
    pub flame_heat_full_threshold: f32,
    /// Flame heat at or below which flame handling is inactive.
    pub flame_heat_low_cut: f32,
}

impl Default for RedGatherOverrides {
    fn default() -> Self {
        Self {
            min_matches_for_pick: 2,
            sprinkler_synthetic_score_scale: 0.35,
            skip_sprinkler_cooldown: true,
            hub_reach_penalty: 1.95,
            synthetic_rts_curve: Curve::piecewise(vec![
                (0.0, 0.9),
                (2.0, 0.75),
                (5.0, 0.45),
                (10.0, 0.2),
            ]),
            flame_heat_full_threshold: 0.85,
            flame_heat_low_cut: 0.2,
        }
    }
}

/// Complete movement tuning block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProfileTuning {
    pub hub_stud_radius: f32,
    pub hub_wait_graph_clear_ms: u64,
    pub idle_square_walk_edge_studs: f32,
    pub idle_square_uninterruptible_every_n_laps: u32,
    pub interrupt_chase_max_distance: f32,
    pub camera_yaw_oscillation: f32,
    pub weighted_picker: WeightedPickerTuning,
    pub red_gather: RedGatherOverrides,
}

impl Default for ProfileTuning {
    fn default() -> Self {
        Self {
            hub_stud_radius: 8.0,
            hub_wait_graph_clear_ms: 1_000,
            idle_square_walk_edge_studs: 24.0,
            idle_square_uninterruptible_every_n_laps: 5,
            interrupt_chase_max_distance: 20.0,
            camera_yaw_oscillation: 12.0,
            weighted_picker: WeightedPickerTuning::default(),
            red_gather: RedGatherOverrides::default(),
        }
    }
}

/// Rich AI movement profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiMovementProfile {
    pub version: u32,
    pub name: String,
    pub hive: HiveColor,
    pub mode: String,
    pub notes: String,
    pub base_token_weights: BTreeMap<String, f32>,
    pub buff_curves: BTreeMap<String, Curve>,
    pub collection_gates: BTreeMap<String, bool>,
    pub tuning: ProfileTuning,
    pub action_rules: Vec<ActionRule>,
    pub patterns: Vec<String>,
}

impl Default for AiMovementProfile {
    fn default() -> Self {
        Self {
            version: PROFILE_VERSION,
            name: "Custom Profile".to_owned(),
            hive: HiveColor::Blue,
            mode: "balanced".to_owned(),
            notes: String::new(),
            base_token_weights: BTreeMap::new(),
            buff_curves: BTreeMap::new(),
            collection_gates: BTreeMap::new(),
            tuning: ProfileTuning::default(),
            action_rules: Vec::new(),
            patterns: Vec::new(),
        }
    }
}

impl AiMovementProfile {
    /// Convert this rich profile into the M0 [`MovementProfile`] shape so the
    /// legacy [`crate::scoring::PriorityScorer`] can consume it.
    pub fn to_basic_movement_profile(&self) -> MovementProfile {
        let picker = &self.tuning.weighted_picker;
        let mut base_weights = BTreeMap::new();
        let mut class_multipliers = BTreeMap::new();
        let mut target_classes = BTreeSet::new();
        let mut high_value_classes = BTreeSet::new();

        for (class_id, weight) in &self.base_token_weights {
            if !weight.is_finite() || *weight <= 0.0 {
                continue;
            }
            if self.collection_gates.get(class_id).copied() == Some(false) {
                continue;
            }
            base_weights.insert(class_id.clone(), *weight);
            class_multipliers.insert(class_id.clone(), 1.0);
            target_classes.insert(class_id.clone());
            let registry_high = TokenClass::from_id(class_id).is_some_and(|c| c.is_high_value());
            if registry_high || *weight >= 3.0 {
                high_value_classes.insert(class_id.clone());
            }
        }

        // Ensure classes preferred by action rules are always represented.
        for rule in &self.action_rules {
            if let ActionRule::PreferClass { class_id, bonus } = rule {
                if self.collection_gates.get(class_id).copied() == Some(false) {
                    continue;
                }
                if !base_weights.contains_key(class_id) {
                    let weight = self
                        .base_token_weights
                        .get(class_id)
                        .copied()
                        .filter(|w| w.is_finite() && *w > 0.0)
                        .unwrap_or(1.0);
                    base_weights.insert(class_id.clone(), weight);
                    class_multipliers.insert(class_id.clone(), 1.0);
                    target_classes.insert(class_id.clone());
                    if bonus.is_finite() && *bonus >= 1.0 {
                        high_value_classes.insert(class_id.clone());
                    }
                }
            }
        }

        let speed = picker.move_speed.max(1.0);
        let distance_penalty_per_100px = picker
            .travel_penalty
            .eval(100.0 / speed)
            .clamp(0.0, 10.0);
        let min_score = picker.base_movement_threshold.max(0.0);
        let max_target_distance_px = speed * 3.0;
        let special_urgency_bonus = picker.urgency_curve.eval(1.0).max(0.0);

        MovementProfile {
            name: self.name.clone(),
            hive: self.hive,
            base_weights,
            class_multipliers,
            target_classes,
            high_value_classes,
            distance_penalty_per_100px,
            min_score,
            max_target_distance_px,
            special_urgency_bonus,
        }
    }
}

/// Validate a movement profile, returning a descriptive validation error.
pub fn validate_profile(profile: &AiMovementProfile) -> Result<(), CoreError> {
    if profile.version != PROFILE_VERSION {
        return Err(CoreError::Validation(format!(
            "profile.version must be {PROFILE_VERSION}, got {}",
            profile.version
        )));
    }
    if profile.name.trim().is_empty() {
        return Err(CoreError::Validation(
            "profile.name must not be empty".to_owned(),
        ));
    }
    if profile.mode.trim().is_empty() {
        return Err(CoreError::Validation(
            "profile.mode must not be empty".to_owned(),
        ));
    }

    for (class_id, weight) in &profile.base_token_weights {
        let Some(class) = TokenClass::from_id(class_id) else {
            return Err(CoreError::Validation(format!(
                "base_token_weights contains unknown token class {class_id:?}"
            )));
        };
        if class.id() != class_id {
            return Err(CoreError::Validation(format!(
                "base_token_weights key {class_id:?} must use canonical id {:?}",
                class.id()
            )));
        }
        if !weight.is_finite() || *weight < 0.0 || *weight > 1_000.0 {
            return Err(CoreError::Validation(format!(
                "base_token_weights[{class_id:?}] must be finite and in [0, 1000], got {weight}"
            )));
        }
    }

    for (buff, curve) in &profile.buff_curves {
        if buff.trim().is_empty() {
            return Err(CoreError::Validation(
                "buff_curves keys must not be empty".to_owned(),
            ));
        }
        curve
            .validate()
            .map_err(|err| CoreError::Validation(format!("buff_curves[{buff:?}]: {err}")))?;
    }

    for class_id in profile.collection_gates.keys() {
        let Some(class) = TokenClass::from_id(class_id) else {
            return Err(CoreError::Validation(format!(
                "collection_gates contains unknown token class {class_id:?}"
            )));
        };
        if class.id() != class_id {
            return Err(CoreError::Validation(format!(
                "collection_gates key {class_id:?} must use canonical id {:?}",
                class.id()
            )));
        }
    }

    validate_tuning(&profile.tuning)?;

    let mut pattern_set = BTreeSet::new();
    for pattern in &profile.patterns {
        if pattern.trim().is_empty() {
            return Err(CoreError::Validation(
                "profile.patterns entries must not be empty".to_owned(),
            ));
        }
        if !pattern_set.insert(pattern.clone()) {
            return Err(CoreError::Validation(format!(
                "profile.patterns contains duplicate pattern {pattern:?}"
            )));
        }
    }

    for (index, rule) in profile.action_rules.iter().enumerate() {
        match rule {
            ActionRule::ReturnToSprinkler => {}
            ActionRule::ExecutePattern { pattern } => {
                if pattern.trim().is_empty() {
                    return Err(CoreError::Validation(format!(
                        "action_rules[{index}]: ExecutePattern pattern must not be empty"
                    )));
                }
                if !pattern_set.is_empty() && !pattern_set.contains(pattern) {
                    return Err(CoreError::Validation(format!(
                        "action_rules[{index}]: ExecutePattern references unknown pattern {pattern:?}"
                    )));
                }
            }
            ActionRule::PreferClass { class_id, bonus } => {
                let Some(class) = TokenClass::from_id(class_id) else {
                    return Err(CoreError::Validation(format!(
                        "action_rules[{index}]: PreferClass references unknown token class {class_id:?}"
                    )));
                };
                if class.id() != class_id {
                    return Err(CoreError::Validation(format!(
                        "action_rules[{index}]: PreferClass class_id {class_id:?} must use canonical id {:?}",
                        class.id()
                    )));
                }
                if !bonus.is_finite() || *bonus < 0.0 || *bonus > 1_000.0 {
                    return Err(CoreError::Validation(format!(
                        "action_rules[{index}]: PreferClass bonus must be finite and in [0, 1000], got {bonus}"
                    )));
                }
            }
        }
    }

    Ok(())
}

fn validate_curve(label: &str, curve: &Curve) -> Result<(), CoreError> {
    curve
        .validate()
        .map_err(|err| CoreError::Validation(format!("{label}: {err}")))
}

fn validate_tuning(tuning: &ProfileTuning) -> Result<(), CoreError> {
    validate_finite_non_negative("hub_stud_radius", tuning.hub_stud_radius)?;
    if tuning.hub_stud_radius <= 0.0 {
        return Err(CoreError::Validation(
            "tuning.hub_stud_radius must be > 0".to_owned(),
        ));
    }
    validate_finite_non_negative(
        "idle_square_walk_edge_studs",
        tuning.idle_square_walk_edge_studs,
    )?;
    validate_finite_non_negative(
        "interrupt_chase_max_distance",
        tuning.interrupt_chase_max_distance,
    )?;
    validate_finite_non_negative("camera_yaw_oscillation", tuning.camera_yaw_oscillation)?;

    let picker = &tuning.weighted_picker;
    validate_curve("tuning.weighted_picker.travel_penalty", &picker.travel_penalty)?;
    validate_curve(
        "tuning.weighted_picker.hub_reach_penalty",
        &picker.hub_reach_penalty,
    )?;
    validate_curve(
        "tuning.weighted_picker.first_seen_decay",
        &picker.first_seen_decay,
    )?;
    validate_curve(
        "tuning.weighted_picker.last_seen_decay",
        &picker.last_seen_decay,
    )?;
    validate_curve("tuning.weighted_picker.urgency_curve", &picker.urgency_curve)?;
    validate_curve("tuning.weighted_picker.cluster_curve", &picker.cluster_curve)?;
    validate_curve(
        "tuning.weighted_picker.movement_threshold_curve",
        &picker.movement_threshold_curve,
    )?;
    validate_curve(
        "tuning.weighted_picker.synthetic_rts_curve",
        &picker.synthetic_rts_curve,
    )?;
    validate_finite_non_negative("cluster_radius", picker.cluster_radius)?;
    validate_finite_non_negative("safety_margin", picker.safety_margin)?;
    validate_finite_non_negative(
        "urgency_bonus_weight_min",
        picker.urgency_bonus_weight_min,
    )?;
    validate_finite_non_negative(
        "base_movement_threshold",
        picker.base_movement_threshold,
    )?;
    validate_finite_non_negative(
        "sprinkler_cooldown_secs",
        picker.sprinkler_cooldown_secs,
    )?;
    if !picker.move_speed.is_finite() || picker.move_speed <= 0.0 {
        return Err(CoreError::Validation(
            "tuning.weighted_picker.move_speed must be finite and > 0".to_owned(),
        ));
    }
    if !picker.match_confidence.is_finite() || !(0.0..=1.0).contains(&picker.match_confidence) {
        return Err(CoreError::Validation(
            "tuning.weighted_picker.match_confidence must be in [0, 1]".to_owned(),
        ));
    }
    if !picker.hub_taper_floor.is_finite() || !(0.0..=1.0).contains(&picker.hub_taper_floor) {
        return Err(CoreError::Validation(
            "tuning.weighted_picker.hub_taper_floor must be in [0, 1]".to_owned(),
        ));
    }

    let red = &tuning.red_gather;
    if red.min_matches_for_pick == 0 || red.min_matches_for_pick > 64 {
        return Err(CoreError::Validation(
            "tuning.red_gather.min_matches_for_pick must be between 1 and 64".to_owned(),
        ));
    }
    validate_finite_non_negative(
        "red_gather.sprinkler_synthetic_score_scale",
        red.sprinkler_synthetic_score_scale,
    )?;
    validate_finite_non_negative("red_gather.hub_reach_penalty", red.hub_reach_penalty)?;
    validate_curve("tuning.red_gather.synthetic_rts_curve", &red.synthetic_rts_curve)?;
    if !red.flame_heat_full_threshold.is_finite()
        || !(0.0..=1.0).contains(&red.flame_heat_full_threshold)
    {
        return Err(CoreError::Validation(
            "tuning.red_gather.flame_heat_full_threshold must be in [0, 1]".to_owned(),
        ));
    }
    if !red.flame_heat_low_cut.is_finite() || !(0.0..=1.0).contains(&red.flame_heat_low_cut) {
        return Err(CoreError::Validation(
            "tuning.red_gather.flame_heat_low_cut must be in [0, 1]".to_owned(),
        ));
    }
    if red.flame_heat_low_cut > red.flame_heat_full_threshold {
        return Err(CoreError::Validation(
            "tuning.red_gather.flame_heat_low_cut must be <= flame_heat_full_threshold".to_owned(),
        ));
    }
    Ok(())
}

fn validate_finite_non_negative(field: &str, value: f32) -> Result<(), CoreError> {
    if !value.is_finite() || value < 0.0 {
        return Err(CoreError::Validation(format!(
            "tuning.{field} must be finite and >= 0, got {value}"
        )));
    }
    Ok(())
}

/// SHA-256 hex digest of the profile's canonical JSON representation.
///
/// Canonical JSON is compact, uses alphabetically sorted map keys (`BTreeMap`),
/// and stable struct field ordering. Two profiles representing the same data
/// always hash identically.
pub fn profile_content_hash(profile: &AiMovementProfile) -> String {
    let canonical = serde_json::to_string(profile).unwrap_or_default();
    let digest = Sha256::digest(canonical.as_bytes());
    hex::encode(digest)
}

/// Canonical JSON string used for hashing and diffing profiles.
pub fn profile_canonical_json(profile: &AiMovementProfile) -> String {
    serde_json::to_string(profile).unwrap_or_default()
}

/// Load a profile from YAML (`.yaml`/`.yml`) or JSON (`.json`), validating it.
pub fn load_profile_file(path: &Path) -> Result<AiMovementProfile, CoreError> {
    let text = std::fs::read_to_string(path)?;
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .unwrap_or_default();
    let profile: AiMovementProfile = match extension.as_str() {
        "json" => serde_json::from_str(&text).map_err(|err| {
            CoreError::Config(format!(
                "failed to parse movement profile JSON {}: {err}",
                path.display()
            ))
        })?,
        "yaml" | "yml" => serde_yaml::from_str(&text)?,
        _ => {
            if text.trim_start().starts_with('{') {
                serde_json::from_str(&text).map_err(|err| {
                    CoreError::Config(format!(
                        "failed to parse movement profile JSON {}: {err}",
                        path.display()
                    ))
                })?
            } else {
                serde_yaml::from_str(&text)?
            }
        }
    };
    validate_profile(&profile)?;
    Ok(profile)
}

fn write_text(path: &Path, text: &str) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, text)?;
    Ok(())
}

/// Validate and save a profile as YAML.
pub fn save_profile_yaml(path: &Path, profile: &AiMovementProfile) -> Result<(), CoreError> {
    validate_profile(profile)?;
    let mut yaml = serde_yaml::to_string(profile)?;
    if !yaml.ends_with('\n') {
        yaml.push('\n');
    }
    write_text(path, &yaml)
}

/// Validate and save a profile as pretty-printed JSON.
pub fn save_profile_json(path: &Path, profile: &AiMovementProfile) -> Result<(), CoreError> {
    validate_profile(profile)?;
    let mut json = serde_json::to_string_pretty(profile)
        .map_err(|err| CoreError::Config(format!("failed to serialize movement profile: {err}")))?;
    if !json.ends_with('\n') {
        json.push('\n');
    }
    write_text(path, &json)
}

// ---------------------------------------------------------------------------
// Clean-room built-in profiles
// ---------------------------------------------------------------------------

fn rounded(value: f32) -> f32 {
    (value * 100.0).round() / 100.0
}

/// Baseline weight for every one of the 67 token classes (original data).
fn baseline_token_weights() -> BTreeMap<String, f32> {
    use TokenClass as T;
    let table: [(T, f32); 67] = [
        (T::Honey, 1.6),
        (T::Pollen, 1.2),
        (T::Treat, 0.9),
        (T::RoyalJelly, 1.5),
        (T::Blueberry, 1.0),
        (T::Strawberry, 1.0),
        (T::Pineapple, 1.0),
        (T::SunflowerSeed, 1.0),
        (T::Ticket, 1.8),
        (T::Gumdrop, 1.1),
        (T::RedBoost, 2.2),
        (T::BlueBoost, 2.2),
        (T::WhiteBoost, 1.8),
        (T::Focus, 2.0),
        (T::Melody, 2.6),
        (T::Haste, 2.0),
        (T::Rage, 2.0),
        (T::BabyLove, 1.9),
        (T::BearMorph, 1.5),
        (T::TokenLink, 2.4),
        (T::Inspire, 2.0),
        (T::Bomb, 2.2),
        (T::BombPlus, 2.6),
        (T::BuzzBomb, 2.0),
        (T::BlueBomb, 1.8),
        (T::RedBomb, 1.8),
        (T::FuzzyBomb, 2.0),
        (T::FuzzBall, 0.0),
        (T::PreciseMark, 4.0),
        (T::TargetPractice, 3.6),
        (T::SuperCrit, 3.8),
        (T::HoneyMark, 3.2),
        (T::PollenMark, 3.2),
        (T::FestiveMark, 3.0),
        (T::Flame, 2.8),
        (T::DarkFlame, 2.4),
        (T::FlameFuel, 1.6),
        (T::Bubble, 1.6),
        (T::GoldenBubble, 2.8),
        (T::PopStar, 3.2),
        (T::TideSurge, 3.2),
        (T::GuidingStar, 3.0),
        (T::StarShower, 3.0),
        (T::ScorchingStar, 3.2),
        (T::GummyStar, 2.8),
        (T::Balloon, 1.6),
        (T::GoldenBalloon, 2.8),
        (T::SurpriseParty, 3.0),
        (T::DupedToken, 3.6),
        (T::RareToken, 3.8),
        (T::GiftedEgg, 3.5),
        (T::Egg, 2.0),
        (T::Glitter, 1.7),
        (T::Dice, 1.7),
        (T::MicroConverter, 1.5),
        (T::Oil, 1.5),
        (T::Enzymes, 1.5),
        (T::TropicalDrink, 1.5),
        (T::Tornado, 1.4),
        (T::Impale, 2.4),
        (T::ViciousSpike, 0.0),
        (T::Sprinkler, 1.8),
        (T::Bloom, 2.6),
        (T::LootDrop, 3.0),
        (T::PollenHaze, 1.5),
        (T::Coconuts, 1.4),
        (T::Firefly, 1.4),
    ];
    table
        .iter()
        .map(|(class, weight)| (class.id().to_owned(), rounded(*weight)))
        .collect()
}

fn adjusted_weights(scale: impl Fn(TokenClass, f32) -> f32) -> BTreeMap<String, f32> {
    baseline_token_weights()
        .into_iter()
        .map(|(id, weight)| {
            let class = TokenClass::from_id(&id).expect("baseline ids are canonical");
            let scaled = (scale(class, weight) * 100.0).round() / 100.0;
            (id, scaled.max(0.0))
        })
        .collect()
}

fn blue_weight_scale(class: TokenClass, weight: f32) -> f32 {
    use crate::tokens::TokenCategory as C;
    match class.category() {
        C::Blue => weight * 1.35,
        C::Red => weight * 0.35,
        C::Buff if matches!(class, TokenClass::RedBoost | TokenClass::RedBomb) => weight * 0.45,
        C::Buff if class == TokenClass::BlueBoost => weight * 1.15,
        _ => weight,
    }
}

fn blue_eco_weight_scale(class: TokenClass, weight: f32) -> f32 {
    use crate::tokens::TokenCategory as C;
    let base = blue_weight_scale(class, weight);
    if class.is_high_value() {
        base * 0.55
    } else {
        match class.category() {
            C::Standard => base * 1.15,
            C::Blue => base * 1.1,
            _ => base,
        }
    }
}

fn red_weight_scale(class: TokenClass, weight: f32) -> f32 {
    use crate::tokens::TokenCategory as C;
    match class.category() {
        C::Red => weight * 1.35,
        C::Blue => weight * 0.35,
        C::Buff if matches!(class, TokenClass::BlueBoost | TokenClass::BlueBomb) => weight * 0.45,
        C::Buff if class == TokenClass::RedBoost => weight * 1.15,
        C::FieldEffect
            if matches!(
                class,
                TokenClass::Flame | TokenClass::DarkFlame | TokenClass::FlameFuel
            ) =>
        {
            weight * 1.2
        }
        _ => weight,
    }
}

fn mixed_weight_scale(class: TokenClass, weight: f32) -> f32 {
    use crate::tokens::TokenCategory as C;
    match class.category() {
        C::Blue | C::Red => weight * 1.1,
        C::Colorless => weight * 1.05,
        _ => weight,
    }
}

fn all_hives_weight_scale(class: TokenClass, weight: f32) -> f32 {
    if class.is_high_value() {
        weight * 1.1
    } else {
        weight
    }
}

fn buff_factor_curve(peak: f32) -> Curve {
    Curve::piecewise(vec![
        (0.0, 0.8),
        (5.0, 1.0),
        (15.0, peak.min(1.15)),
        (30.0, peak),
    ])
}

fn buff_curve_map(keys: &[&str]) -> BTreeMap<String, Curve> {
    let mut map = BTreeMap::new();
    map.insert("honey_made".to_owned(), buff_factor_curve(1.10));
    for key in keys {
        let peak = match *key {
            "pop_star" | "tide_surge" | "guiding_star" | "scorching_star" | "gummy_star"
            | "star_shower" => 1.25,
            "flame" | "dark_flame" => 1.20,
            "melody" | "token_link" => 1.18,
            _ => 1.15,
        };
        map.insert((*key).to_owned(), buff_factor_curve(peak));
    }
    map
}

fn gate_map(keys: &[(&str, bool)]) -> BTreeMap<String, bool> {
    keys.iter()
        .map(|(key, value)| ((*key).to_owned(), *value))
        .collect()
}

fn base_tuning() -> ProfileTuning {
    ProfileTuning::default()
}

/// `Blue Gather (Default)` — balanced blue-hive gathering.
pub fn blue_profile() -> AiMovementProfile {
    AiMovementProfile {
        version: PROFILE_VERSION,
        name: "Blue Gather (Default)".to_owned(),
        hive: HiveColor::Blue,
        mode: "balanced".to_owned(),
        notes: "Balanced blue-hive gather focusing on bubbles, stars, and blue field tokens.".to_owned(),
        base_token_weights: adjusted_weights(blue_weight_scale),
        buff_curves: buff_curve_map(&[
            "blue_boost",
            "pop_star",
            "tide_surge",
            "guiding_star",
            "melody",
            "focus",
        ]),
        collection_gates: gate_map(&[
            ("duped_token", true),
            ("rare_token", true),
            ("surprise_party", true),
            ("fuzz_ball", false),
            ("vicious_spike", false),
            ("dark_flame", false),
        ]),
        tuning: base_tuning(),
        action_rules: vec![
            ActionRule::ReturnToSprinkler,
            ActionRule::ExecutePattern {
                pattern: "sprinkler_shift".to_owned(),
            },
            ActionRule::PreferClass {
                class_id: "pop_star".to_owned(),
                bonus: 1.5,
            },
            ActionRule::PreferClass {
                class_id: "tide_surge".to_owned(),
                bonus: 1.5,
            },
            ActionRule::PreferClass {
                class_id: "golden_bubble".to_owned(),
                bonus: 0.8,
            },
        ],
        patterns: vec!["sprinkler_shift".to_owned(), "field_sweep".to_owned()],
    }
}

/// `Blue Eco Gather (Default)` — economical blue-hive gathering.
pub fn blue_eco_profile() -> AiMovementProfile {
    let mut tuning = base_tuning();
    tuning.weighted_picker.travel_penalty = Curve::linear_clamped(0.18, 0.0, 0.0, 0.9);
    tuning.weighted_picker.move_speed = 260.0;
    tuning.weighted_picker.base_movement_threshold = 0.4;
    tuning.weighted_picker.match_confidence = 0.55;
    tuning.weighted_picker.sprinkler_cooldown_secs = 3.0;
    tuning.weighted_picker.urgency_curve = Curve::piecewise(vec![
        (0.0, 0.0),
        (0.3, 0.01),
        (0.6, 0.05),
        (0.85, 0.15),
        (1.0, 0.35),
    ]);
    AiMovementProfile {
        version: PROFILE_VERSION,
        name: "Blue Eco Gather (Default)".to_owned(),
        hive: HiveColor::Blue,
        mode: "eco".to_owned(),
        notes: "Low-travel blue-hive gather that favours nearby pollen and standard tokens over long chases.".to_owned(),
        base_token_weights: adjusted_weights(blue_eco_weight_scale),
        buff_curves: buff_curve_map(&["blue_boost", "melody", "focus"]),
        collection_gates: gate_map(&[
            ("duped_token", false),
            ("rare_token", false),
            ("surprise_party", false),
            ("festive_mark", false),
            ("dark_flame", false),
            ("fuzz_ball", false),
            ("vicious_spike", false),
        ]),
        tuning,
        action_rules: vec![
            ActionRule::ReturnToSprinkler,
            ActionRule::ExecutePattern {
                pattern: "field_sweep".to_owned(),
            },
            ActionRule::PreferClass {
                class_id: "pollen".to_owned(),
                bonus: 0.5,
            },
            ActionRule::PreferClass {
                class_id: "blueberry".to_owned(),
                bonus: 0.5,
            },
        ],
        patterns: vec!["field_sweep".to_owned()],
    }
}

/// `Red Gather (Default)` — red-hive gathering with flame-aware tuning.
pub fn red_profile() -> AiMovementProfile {
    let mut tuning = base_tuning();
    tuning.weighted_picker.travel_penalty = Curve::linear_clamped(0.16, 0.0, 0.0, 0.85);
    tuning.weighted_picker.hub_reach_penalty = Curve::linear_clamped(0.05, 0.0, 0.0, 0.8);
    tuning.weighted_picker.move_speed = 310.0;
    tuning.weighted_picker.match_confidence = 0.45;
    AiMovementProfile {
        version: PROFILE_VERSION,
        name: "Red Gather (Default)".to_owned(),
        hive: HiveColor::Red,
        mode: "balanced".to_owned(),
        notes: "Red-hive gather with doubled hub caution, flame heat gating, and multi-match token confirmation.".to_owned(),
        base_token_weights: adjusted_weights(red_weight_scale),
        buff_curves: buff_curve_map(&[
            "red_boost",
            "flame",
            "dark_flame",
            "scorching_star",
            "star_shower",
            "melody",
            "rage",
            "focus",
        ]),
        collection_gates: gate_map(&[
            ("dark_flame", true),
            ("duped_token", true),
            ("rare_token", true),
            ("surprise_party", true),
            ("fuzz_ball", false),
            ("vicious_spike", false),
        ]),
        tuning,
        action_rules: vec![
            ActionRule::ReturnToSprinkler,
            ActionRule::ExecutePattern {
                pattern: "red_sweep".to_owned(),
            },
            ActionRule::ExecutePattern {
                pattern: "sprinkler_shift".to_owned(),
            },
            ActionRule::PreferClass {
                class_id: "flame".to_owned(),
                bonus: 2.0,
            },
            ActionRule::PreferClass {
                class_id: "dark_flame".to_owned(),
                bonus: 1.5,
            },
            ActionRule::PreferClass {
                class_id: "scorching_star".to_owned(),
                bonus: 1.5,
            },
        ],
        patterns: vec!["red_sweep".to_owned(), "sprinkler_shift".to_owned()],
    }
}

/// `Mixed Gather (Default)` — balanced mixed-hive gathering.
pub fn mixed_profile() -> AiMovementProfile {
    AiMovementProfile {
        version: PROFILE_VERSION,
        name: "Mixed Gather (Default)".to_owned(),
        hive: HiveColor::Mixed,
        mode: "balanced".to_owned(),
        notes: "Mixed-hive gather weighting blue and red tokens evenly with shared buff curves.".to_owned(),
        base_token_weights: adjusted_weights(mixed_weight_scale),
        buff_curves: buff_curve_map(&[
            "blue_boost",
            "red_boost",
            "pop_star",
            "tide_surge",
            "scorching_star",
            "guiding_star",
            "gummy_star",
            "melody",
        ]),
        collection_gates: gate_map(&[
            ("duped_token", true),
            ("rare_token", true),
            ("surprise_party", true),
            ("fuzz_ball", false),
            ("vicious_spike", false),
        ]),
        tuning: base_tuning(),
        action_rules: vec![
            ActionRule::ReturnToSprinkler,
            ActionRule::ExecutePattern {
                pattern: "bloom_return".to_owned(),
            },
            ActionRule::ExecutePattern {
                pattern: "field_sweep".to_owned(),
            },
            ActionRule::PreferClass {
                class_id: "guiding_star".to_owned(),
                bonus: 1.0,
            },
            ActionRule::PreferClass {
                class_id: "gummy_star".to_owned(),
                bonus: 1.0,
            },
        ],
        patterns: vec!["bloom_return".to_owned(), "field_sweep".to_owned()],
    }
}

/// `Gather (All Hives)` — general-purpose profile usable on any hive colour.
pub fn all_hives_profile() -> AiMovementProfile {
    let mut tuning = base_tuning();
    tuning.weighted_picker.base_movement_threshold = 0.3;
    tuning.weighted_picker.cluster_radius = 18.0;
    tuning.weighted_picker.move_speed = 320.0;
    tuning.hub_stud_radius = 9.0;
    AiMovementProfile {
        version: PROFILE_VERSION,
        name: "Gather (All Hives)".to_owned(),
        hive: HiveColor::Mixed,
        mode: "balanced".to_owned(),
        notes: "Hive-agnostic gather profile with broad token coverage and pattern rules for every field type.".to_owned(),
        base_token_weights: adjusted_weights(all_hives_weight_scale),
        buff_curves: buff_curve_map(&[
            "blue_boost",
            "red_boost",
            "white_boost",
            "focus",
            "melody",
            "haste",
            "rage",
            "pop_star",
            "tide_surge",
            "guiding_star",
            "scorching_star",
            "gummy_star",
            "flame",
            "dark_flame",
        ]),
        collection_gates: gate_map(&[
            ("duped_token", true),
            ("rare_token", true),
            ("surprise_party", true),
            ("dark_flame", true),
            ("fuzz_ball", false),
            ("vicious_spike", false),
        ]),
        tuning,
        action_rules: vec![
            ActionRule::ReturnToSprinkler,
            ActionRule::ExecutePattern {
                pattern: "sprinkler_shift".to_owned(),
            },
            ActionRule::ExecutePattern {
                pattern: "red_sweep".to_owned(),
            },
            ActionRule::PreferClass {
                class_id: "precise_mark".to_owned(),
                bonus: 1.5,
            },
            ActionRule::PreferClass {
                class_id: "duped_token".to_owned(),
                bonus: 1.0,
            },
        ],
        patterns: vec![
            "sprinkler_shift".to_owned(),
            "red_sweep".to_owned(),
            "field_sweep".to_owned(),
        ],
    }
}

/// All five built-in profiles in stable order.
pub fn builtin_profiles() -> Vec<AiMovementProfile> {
    vec![
        blue_profile(),
        blue_eco_profile(),
        red_profile(),
        mixed_profile(),
        all_hives_profile(),
    ]
}

/// Look up a built-in profile by id (`blue`, `blue_eco`, `red`, `mixed`,
/// `all_hives`) or by its display name. Tolerant to case and separators.
pub fn builtin_profile(id: &str) -> Option<AiMovementProfile> {
    let normalized_id = normalized(id);
    if normalized_id.is_empty() {
        return None;
    }
    builtin_profiles().into_iter().find(|profile| {
        let name_key = normalized(&profile.name);
        match normalized_id.as_str() {
            "blue" | "bluegather" | "bluegatherdefault" => name_key == "bluegatherdefault",
            "blueeco" | "blueecogather" | "blueecogatherdefault" => {
                name_key == "blueecogatherdefault"
            }
            "red" | "redgather" | "redgatherdefault" => name_key == "redgatherdefault",
            "mixed" | "mixedgather" | "mixedgatherdefault" => name_key == "mixedgatherdefault",
            "allhives" | "gather" | "gatherallhives" => name_key == "gatherallhives",
            _ => name_key == normalized_id,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nectarpilot_profiles_{}_{}",
            tag,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const EMBEDDED_BLUE: &str = include_str!("../../../config/profiles/blue.yaml");
    const EMBEDDED_BLUE_ECO: &str = include_str!("../../../config/profiles/blue_eco.yaml");
    const EMBEDDED_RED: &str = include_str!("../../../config/profiles/red.yaml");
    const EMBEDDED_MIXED: &str = include_str!("../../../config/profiles/mixed.yaml");
    const EMBEDDED_ALL_HIVES: &str = include_str!("../../../config/profiles/all_hives.yaml");

    fn builtin_pairs() -> Vec<(&'static str, &'static str, AiMovementProfile)> {
        vec![
            ("blue", EMBEDDED_BLUE, blue_profile()),
            ("blue_eco", EMBEDDED_BLUE_ECO, blue_eco_profile()),
            ("red", EMBEDDED_RED, red_profile()),
            ("mixed", EMBEDDED_MIXED, mixed_profile()),
            ("all_hives", EMBEDDED_ALL_HIVES, all_hives_profile()),
        ]
    }

    #[test]
    fn five_builtin_profiles_with_expected_names() {
        let profiles = builtin_profiles();
        assert_eq!(profiles.len(), 5);
        let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "Blue Gather (Default)",
                "Blue Eco Gather (Default)",
                "Red Gather (Default)",
                "Mixed Gather (Default)",
                "Gather (All Hives)",
            ]
        );
        assert_eq!(profiles[0].hive, HiveColor::Blue);
        assert_eq!(profiles[1].hive, HiveColor::Blue);
        assert_eq!(profiles[1].mode, "eco");
        assert_eq!(profiles[2].hive, HiveColor::Red);
        assert_eq!(profiles[3].hive, HiveColor::Mixed);
        assert_eq!(profiles[4].hive, HiveColor::Mixed);
        for profile in &profiles {
            validate_profile(profile).unwrap();
            assert_eq!(profile.version, PROFILE_VERSION);
            assert_eq!(
                profile.base_token_weights.len(),
                67,
                "{} should declare weights for all 67 classes",
                profile.name
            );
            assert!(!profile.action_rules.is_empty());
            assert!(!profile.patterns.is_empty());
        }
        // Distinct profiles must have distinct content hashes.
        let hashes: BTreeSet<String> = profiles.iter().map(profile_content_hash).collect();
        assert_eq!(hashes.len(), 5);
    }

    #[test]
    fn builtin_profile_lookup_handles_ids_and_names() {
        assert_eq!(builtin_profile("blue").unwrap().name, "Blue Gather (Default)");
        assert_eq!(
            builtin_profile("blue-eco").unwrap().name,
            "Blue Eco Gather (Default)"
        );
        assert_eq!(builtin_profile("BlueEco").unwrap().name, "Blue Eco Gather (Default)");
        assert_eq!(builtin_profile("red").unwrap().name, "Red Gather (Default)");
        assert_eq!(builtin_profile("mixed").unwrap().name, "Mixed Gather (Default)");
        assert_eq!(
            builtin_profile("all_hives").unwrap().name,
            "Gather (All Hives)"
        );
        assert_eq!(
            builtin_profile("Gather (All Hives)").unwrap().name,
            "Gather (All Hives)"
        );
        assert!(builtin_profile("does-not-exist").is_none());
        assert!(builtin_profile("").is_none());
    }

    #[test]
    fn yaml_profiles_parse_validate_and_hash_identically_to_constructors() {
        for (id, yaml_text, constructed) in builtin_pairs() {
            let parsed: AiMovementProfile = serde_yaml::from_str(yaml_text)
                .unwrap_or_else(|err| panic!("failed to parse {id}.yaml: {err}"));
            validate_profile(&parsed).unwrap_or_else(|err| panic!("{id}.yaml invalid: {err}"));
            assert_eq!(parsed, constructed, "{id}.yaml drifted from constructor");
            assert_eq!(
                profile_content_hash(&parsed),
                profile_content_hash(&constructed),
                "{id}.yaml hash mismatch"
            );
            let found = builtin_profile(id).unwrap();
            assert_eq!(profile_content_hash(&found), profile_content_hash(&parsed));
        }
        // JSON round-trip produces the same canonical hash as YAML.
        for profile in builtin_profiles() {
            let json = serde_json::to_string(&profile).unwrap();
            let back: AiMovementProfile = serde_json::from_str(&json).unwrap();
            assert_eq!(back, profile);
            assert_eq!(profile_content_hash(&back), profile_content_hash(&profile));
        }
    }

    #[test]
    fn hash_is_canonical_order_independent_and_sensitive() {
        let mut a = blue_profile();
        let mut b = blue_profile();
        // Rebuild maps in reverse insertion order; BTreeMap ordering must normalize it.
        let entries: Vec<(String, f32)> = a.base_token_weights.clone().into_iter().collect();
        a.base_token_weights.clear();
        b.base_token_weights.clear();
        for (k, v) in entries.iter() {
            a.base_token_weights.insert(k.clone(), *v);
        }
        for (k, v) in entries.iter().rev() {
            b.base_token_weights.insert(k.clone(), *v);
        }
        assert_eq!(profile_content_hash(&a), profile_content_hash(&b));
        assert_eq!(profile_content_hash(&a).len(), 64);
        assert!(profile_content_hash(&a)
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));

        let mut changed = a.clone();
        changed.base_token_weights.insert("pollen".to_owned(), 9.5);
        assert_ne!(profile_content_hash(&a), profile_content_hash(&changed));
        changed = a.clone();
        changed.notes.push_str(" edited");
        assert_ne!(profile_content_hash(&a), profile_content_hash(&changed));
    }

    #[test]
    fn save_and_load_yaml_and_json_round_trip() {
        let dir = temp_dir("io");
        for profile in builtin_profiles() {
            let yaml_path = dir.join("profile.yaml");
            let json_path = dir.join("profile.json");
            save_profile_yaml(&yaml_path, &profile).unwrap();
            save_profile_json(&json_path, &profile).unwrap();
            let from_yaml = load_profile_file(&yaml_path).unwrap();
            let from_json = load_profile_file(&json_path).unwrap();
            assert_eq!(from_yaml, profile);
            assert_eq!(from_json, profile);
            assert_eq!(
                profile_content_hash(&from_yaml),
                profile_content_hash(&profile)
            );
            assert_eq!(
                profile_content_hash(&from_json),
                profile_content_hash(&profile)
            );
        }
        // Loading the repo files validates too.
        let loaded = load_profile_file(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/profiles/red.yaml"),
        )
        .unwrap();
        assert_eq!(loaded.name, "Red Gather (Default)");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_rejects_unknown_fields_and_invalid_profiles() {
        let dir = temp_dir("invalid");
        let path = dir.join("bad.yaml");
        let bad_yaml = "version: 1\nname: Bad\nmode: balanced\nunknown_field: true\n";
        std::fs::write(&path, bad_yaml).unwrap();
        assert!(load_profile_file(&path).is_err());

        let invalid = AiMovementProfile {
            version: 99,
            ..AiMovementProfile::default()
        };
        assert!(validate_profile(&invalid).is_err());
        assert!(save_profile_yaml(&dir.join("nope.yaml"), &invalid).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validation_rejects_malformed_profile_fields() {
        let base = blue_profile();
        assert!(validate_profile(&base).is_ok());

        let mut p = base.clone();
        p.name = "   ".to_owned();
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.mode = String::new();
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.base_token_weights.insert("not_a_token".to_owned(), 1.0);
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.base_token_weights.insert("PreciseMark".to_owned(), 1.0);
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.base_token_weights.insert("pollen".to_owned(), -1.0);
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.base_token_weights.insert("pollen".to_owned(), f32::NAN);
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.base_token_weights.insert("pollen".to_owned(), 100_000.0);
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.collection_gates.insert("bogus".to_owned(), false);
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.buff_curves
            .insert("broken".to_owned(), Curve::linear(f32::NAN, 0.0));
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.buff_curves
            .insert("bad_knots".to_owned(), Curve::piecewise(vec![]));
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.patterns.push("sprinkler_shift".to_owned());
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.action_rules.push(ActionRule::ExecutePattern {
            pattern: "missing_pattern".to_owned(),
        });
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.action_rules.push(ActionRule::PreferClass {
            class_id: "bogus_class".to_owned(),
            bonus: 1.0,
        });
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.action_rules.push(ActionRule::PreferClass {
            class_id: "pollen".to_owned(),
            bonus: f32::INFINITY,
        });
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.tuning.weighted_picker.move_speed = 0.0;
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.tuning.weighted_picker.match_confidence = 1.5;
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.tuning.weighted_picker.hub_taper_floor = -0.1;
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.tuning.red_gather.min_matches_for_pick = 0;
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.tuning.red_gather.flame_heat_low_cut = 0.9;
        p.tuning.red_gather.flame_heat_full_threshold = 0.5;
        assert!(validate_profile(&p).is_err());

        let mut p = base.clone();
        p.tuning.hub_stud_radius = 0.0;
        assert!(validate_profile(&p).is_err());

        let mut p = base;
        p.tuning.weighted_picker.travel_penalty = Curve::piecewise(vec![]);
        assert!(validate_profile(&p).is_err());
    }

    #[test]
    fn basic_movement_profile_conversion_preserves_targets_and_gates() {
        let blue = blue_profile();
        let basic = blue.to_basic_movement_profile();
        assert_eq!(basic.name, blue.name);
        assert_eq!(basic.hive, HiveColor::Blue);
        assert!(basic.target_classes.contains("pop_star"));
        assert!(basic.target_classes.contains("precise_mark"));
        // Gated-off classes are excluded.
        assert!(!basic.target_classes.contains("fuzz_ball"));
        assert!(!basic.target_classes.contains("dark_flame"));
        assert!(!basic.base_weights.contains_key("fuzz_ball"));
        // High value metadata is carried over.
        assert!(basic.high_value_classes.contains("precise_mark"));
        assert!(basic.high_value_classes.contains("duped_token"));
        assert!(basic.distance_penalty_per_100px > 0.0);
        assert!(basic.max_target_distance_px > 0.0);
        assert!(basic.min_score > 0.0);
        assert!(basic.special_urgency_bonus > 0.0);
        for class_id in &basic.target_classes {
            assert!(basic.base_weights.get(class_id).copied().unwrap_or(0.0) > 0.0);
            assert!(basic.class_multipliers.contains_key(class_id));
        }

        let eco = blue_eco_profile().to_basic_movement_profile();
        assert!(!eco.target_classes.contains("duped_token"));
        assert!(!eco.target_classes.contains("rare_token"));
        assert!(eco.target_classes.contains("pollen"));
        // Eco profile has a higher travel penalty than the balanced blue profile.
        assert!(eco.distance_penalty_per_100px > basic.distance_penalty_per_100px);
    }

    #[test]
    fn trigger_satisfaction_matches_context() {
        let mut ctx = RuleContext::default();
        assert!(ActionRuleTrigger::Always.is_satisfied(&ctx));
        assert!(!ActionRuleTrigger::BuffGained {
            buff: "pop_star".to_owned()
        }
        .is_satisfied(&ctx));
        ctx.active_buffs.push("Pop Star".to_owned());
        assert!(ActionRuleTrigger::BuffGained {
            buff: "pop_star".to_owned()
        }
        .is_satisfied(&ctx));
        ctx.recent_classes.push("flame".to_owned());
        assert!(ActionRuleTrigger::TokenSeen {
            class_id: "flame".to_owned()
        }
        .is_satisfied(&ctx));
        ctx.field = "Pine Tree".to_owned();
        assert!(ActionRuleTrigger::FieldChanged {
            field: "pine_tree".to_owned()
        }
        .is_satisfied(&ctx));
        ctx.flame_heat = Some(0.9);
        assert!(ActionRuleTrigger::FlameHigh { heat: 0.85 }.is_satisfied(&ctx));
        assert!(!ActionRuleTrigger::FlameHigh { heat: 0.95 }.is_satisfied(&ctx));
        assert!(ActionRuleTrigger::SprinklerReady.is_satisfied(&ctx));
        ctx.sprinkler_available = false;
        assert!(!ActionRuleTrigger::SprinklerReady.is_satisfied(&ctx));
        ctx.elapsed_secs = 12.0;
        assert!(ActionRuleTrigger::Periodic { elapsed_secs: 10.0 }.is_satisfied(&ctx));
        assert!(!ActionRuleTrigger::Periodic { elapsed_secs: 20.0 }.is_satisfied(&ctx));
    }

    /// Developer helper: regenerate `config/profiles/*.yaml` from the
    /// constructors. Run with `cargo test -p nectarpilot-core export_builtin_profiles -- --ignored`.
    #[test]
    #[ignore]
    fn export_builtin_profiles() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/profiles");
        std::fs::create_dir_all(&root).unwrap();
        let files = [
            ("blue.yaml", blue_profile()),
            ("blue_eco.yaml", blue_eco_profile()),
            ("red.yaml", red_profile()),
            ("mixed.yaml", mixed_profile()),
            ("all_hives.yaml", all_hives_profile()),
        ];
        for (name, profile) in files {
            save_profile_yaml(&root.join(name), &profile).unwrap();
        }
    }
}
