//! Planter Studio domain types and deterministic multi-nectar scheduler.
//!
//! The solver plans plant/harvest/loot cycles across the configured slots,
//! respecting nectar priorities and targets, disabled fields/planters, early
//! per-nectar slot caps, runtime inventory limits, existing plants, backoff
//! state, and loot-schedule combos with horizon prediction.

use crate::error::CoreError;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Five nectar types tracked by Planter Studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NectarType {
    #[default]
    Comforting,
    Motivating,
    Refreshing,
    Satisfying,
    Invigorating,
}

impl NectarType {
    pub const ALL: [NectarType; 5] = [
        NectarType::Comforting,
        NectarType::Motivating,
        NectarType::Refreshing,
        NectarType::Satisfying,
        NectarType::Invigorating,
    ];

    pub fn all() -> &'static [NectarType] {
        &Self::ALL
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Comforting => "comforting",
            Self::Motivating => "motivating",
            Self::Refreshing => "refreshing",
            Self::Satisfying => "satisfying",
            Self::Invigorating => "invigorating",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Comforting => "Comforting",
            Self::Motivating => "Motivating",
            Self::Refreshing => "Refreshing",
            Self::Satisfying => "Satisfying",
            Self::Invigorating => "Invigorating",
        }
    }

    pub fn from_id(raw: &str) -> Option<Self> {
        let needle = normalize_key(raw);
        Self::ALL.iter().copied().find(|n| normalize_key(n.id()) == needle)
    }
}

impl std::fmt::Display for NectarType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// Thirteen placeable planter kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanterKind {
    #[default]
    Paper,
    Ticket,
    Festive,
    Plastic,
    Candy,
    RedClay,
    BlueClay,
    Tacky,
    Pesticide,
    HeatTreated,
    Hydroponic,
    Petal,
    PlanterOfPlenty,
}

impl PlanterKind {
    pub const ALL: [PlanterKind; 13] = [
        PlanterKind::Paper,
        PlanterKind::Ticket,
        PlanterKind::Festive,
        PlanterKind::Plastic,
        PlanterKind::Candy,
        PlanterKind::RedClay,
        PlanterKind::BlueClay,
        PlanterKind::Tacky,
        PlanterKind::Pesticide,
        PlanterKind::HeatTreated,
        PlanterKind::Hydroponic,
        PlanterKind::Petal,
        PlanterKind::PlanterOfPlenty,
    ];

    pub fn all() -> &'static [PlanterKind] {
        &Self::ALL
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Paper => "paper",
            Self::Ticket => "ticket",
            Self::Festive => "festive",
            Self::Plastic => "plastic",
            Self::Candy => "candy",
            Self::RedClay => "red_clay",
            Self::BlueClay => "blue_clay",
            Self::Tacky => "tacky",
            Self::Pesticide => "pesticide",
            Self::HeatTreated => "heat_treated",
            Self::Hydroponic => "hydroponic",
            Self::Petal => "petal",
            Self::PlanterOfPlenty => "planter_of_plenty",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Paper => "Paper",
            Self::Ticket => "Ticket",
            Self::Festive => "Festive",
            Self::Plastic => "Plastic",
            Self::Candy => "Candy",
            Self::RedClay => "Red Clay",
            Self::BlueClay => "Blue Clay",
            Self::Tacky => "Tacky",
            Self::Pesticide => "Pesticide",
            Self::HeatTreated => "Heat-Treated",
            Self::Hydroponic => "Hydroponic",
            Self::Petal => "Petal",
            Self::PlanterOfPlenty => "Planter of Plenty",
        }
    }

    pub fn from_id(raw: &str) -> Option<Self> {
        let needle = normalize_key(raw);
        if needle.is_empty() {
            return None;
        }
        Self::ALL.iter().copied().find(|p| {
            normalize_key(p.id()) == needle
                || normalize_key(p.label()) == needle
                || matches!(
                    (needle.as_str(), p),
                    ("pop" | "plenty", Self::PlanterOfPlenty)
                        | ("redclay", Self::RedClay)
                        | ("blueclay", Self::BlueClay)
                        | ("hydro", Self::Hydroponic)
                )
        })
    }

    /// Hours for this planter to reach full growth in a neutral field.
    pub const fn base_growth_hours(self) -> f32 {
        match self {
            Self::Paper => 0.5,
            Self::Ticket => 1.0,
            Self::Festive => 2.0,
            Self::Plastic => 1.0,
            Self::Candy => 1.5,
            Self::RedClay => 1.25,
            Self::BlueClay => 1.25,
            Self::Tacky => 1.5,
            Self::Pesticide => 1.75,
            Self::HeatTreated => 1.5,
            Self::Hydroponic => 2.5,
            Self::Petal => 3.0,
            Self::PlanterOfPlenty => 4.0,
        }
    }

    /// Relative nectar yield used by the visible priority scoring model.
    pub const fn nectar_yield(self) -> f32 {
        match self {
            Self::Paper => 8.0,
            Self::Ticket => 12.0,
            Self::Festive => 18.0,
            Self::Plastic => 14.0,
            Self::Candy => 16.0,
            Self::RedClay => 15.0,
            Self::BlueClay => 15.0,
            Self::Tacky => 17.0,
            Self::Pesticide => 18.0,
            Self::HeatTreated => 20.0,
            Self::Hydroponic => 24.0,
            Self::Petal => 22.0,
            Self::PlanterOfPlenty => 30.0,
        }
    }
}

impl std::fmt::Display for PlanterKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.id())
    }
}

/// Static per-field metadata: nectar affinities and growth multiplier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldPlanterMeta {
    pub field: String,
    pub label: String,
    pub nectar_affinities: BTreeMap<NectarType, f32>,
    pub growth_rate_multiplier: f32,
}

impl FieldPlanterMeta {
    /// Nectar affinity for `nectar` (0.0 when unspecified).
    pub fn nectar_affinity(&self, nectar: NectarType) -> f32 {
        self.nectar_affinities.get(&nectar).copied().unwrap_or(0.0)
    }
}

/// The 15 canonical Bee Swarm field identifiers.
pub const FIELD_IDS: [&str; 15] = [
    "bamboo",
    "cactus",
    "clover",
    "coconut",
    "dandelion",
    "pepper",
    "pineapple",
    "pine_tree",
    "pumpkin",
    "rose",
    "spider",
    "stump",
    "sunflower",
    "blue_flower",
    "mountain_top",
];

fn normalize_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn canonical_field_id(raw: &str) -> Option<&'static str> {
    let needle = normalize_key(raw);
    if needle.is_empty() {
        return None;
    }
    match needle.as_str() {
        "bamboo" => Some("bamboo"),
        "cactus" => Some("cactus"),
        "clover" => Some("clover"),
        "coconut" => Some("coconut"),
        "dandelion" => Some("dandelion"),
        "pepper" => Some("pepper"),
        "pineapple" => Some("pineapple"),
        "pinetree" | "pine" => Some("pine_tree"),
        "pumpkin" => Some("pumpkin"),
        "rose" => Some("rose"),
        "spider" => Some("spider"),
        "stump" => Some("stump"),
        "sunflower" => Some("sunflower"),
        "blueflower" => Some("blue_flower"),
        "mountaintop" | "mountain" => Some("mountain_top"),
        _ => None,
    }
}

fn field_meta_entry(
    field: &str,
    label: &str,
    affinities: [f32; 5],
    growth_rate_multiplier: f32,
) -> FieldPlanterMeta {
    let mut map = BTreeMap::new();
    for (nectar, value) in NectarType::ALL.iter().zip(affinities) {
        map.insert(*nectar, value);
    }
    FieldPlanterMeta {
        field: field.to_owned(),
        label: label.to_owned(),
        nectar_affinities: map,
        growth_rate_multiplier,
    }
}

/// Metadata for all 15 fields.
pub fn all_field_meta() -> Vec<FieldPlanterMeta> {
    vec![
        field_meta_entry(
            "bamboo",
            "Bamboo",
            [0.4, 0.3, 0.9, 0.5, 0.2],
            1.0,
        ),
        field_meta_entry(
            "cactus",
            "Cactus",
            [0.2, 0.3, 0.5, 1.0, 0.4],
            0.8,
        ),
        field_meta_entry(
            "clover",
            "Clover",
            [0.8, 0.3, 0.6, 0.7, 0.2],
            1.1,
        ),
        field_meta_entry(
            "coconut",
            "Coconut",
            [0.3, 0.4, 1.0, 0.3, 0.5],
            0.9,
        ),
        field_meta_entry(
            "dandelion",
            "Dandelion",
            [0.7, 0.9, 0.5, 0.3, 0.2],
            1.2,
        ),
        field_meta_entry(
            "pepper",
            "Pepper",
            [0.2, 0.9, 0.2, 0.3, 1.0],
            0.85,
        ),
        field_meta_entry(
            "pineapple",
            "Pineapple",
            [0.3, 0.4, 0.3, 0.9, 0.6],
            0.95,
        ),
        field_meta_entry(
            "pine_tree",
            "Pine Tree",
            [0.4, 0.8, 0.3, 0.3, 0.7],
            0.9,
        ),
        field_meta_entry(
            "pumpkin",
            "Pumpkin",
            [0.6, 0.3, 0.4, 0.9, 0.3],
            0.8,
        ),
        field_meta_entry(
            "rose",
            "Rose",
            [0.2, 0.8, 0.2, 0.2, 1.0],
            0.85,
        ),
        field_meta_entry(
            "spider",
            "Spider",
            [0.3, 0.5, 0.8, 0.3, 0.7],
            0.75,
        ),
        field_meta_entry(
            "stump",
            "Stump",
            [0.8, 0.7, 0.3, 0.5, 0.3],
            0.8,
        ),
        field_meta_entry(
            "sunflower",
            "Sunflower",
            [1.0, 0.3, 0.4, 0.6, 0.2],
            1.2,
        ),
        field_meta_entry(
            "blue_flower",
            "Blue Flower",
            [0.8, 0.1, 1.0, 0.3, 0.1],
            1.15,
        ),
        field_meta_entry(
            "mountain_top",
            "Mountain Top",
            [0.3, 0.3, 0.3, 0.9, 1.0],
            0.7,
        ),
    ]
}

/// Look up metadata for a field id, label, or common alias.
pub fn field_meta(field: &str) -> Option<FieldPlanterMeta> {
    let canonical = canonical_field_id(field)?;
    all_field_meta()
        .into_iter()
        .find(|meta| meta.field == canonical)
}

// ---------------------------------------------------------------------------
// Targets, loot schedules, and runtime state
// ---------------------------------------------------------------------------

/// Nectar goal used to rank candidate planter cycles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NectarTarget {
    pub nectar: NectarType,
    pub target_percent: f32,
    pub priority: u32,
    pub min_blessing: f32,
}

impl Default for NectarTarget {
    fn default() -> Self {
        Self {
            nectar: NectarType::Comforting,
            target_percent: 100.0,
            priority: 1,
            min_blessing: 0.0,
        }
    }
}

impl NectarTarget {
    pub fn new(nectar: NectarType, target_percent: f32) -> Self {
        Self {
            nectar,
            target_percent,
            ..Self::default()
        }
    }

    pub fn with_priority(mut self, priority: u32) -> Self {
        self.priority = priority;
        self
    }

    pub fn with_min_blessing(mut self, min_blessing: f32) -> Self {
        self.min_blessing = min_blessing;
        self
    }
}

/// One point on a loot speed/weight curve: `load` in `[0, 1]`, `weight` in `(0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LootSchedulePoint {
    pub load: f32,
    pub weight: f32,
}

/// A preconfigured loot schedule for a planter/field pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LootScheduleCombo {
    pub id: String,
    pub planter: PlanterKind,
    pub field: String,
    pub duration_minutes: f32,
    pub expected_nectar: f32,
    pub points: Vec<LootSchedulePoint>,
}

impl Default for LootScheduleCombo {
    fn default() -> Self {
        Self {
            id: "combo".to_owned(),
            planter: PlanterKind::Candy,
            field: "clover".to_owned(),
            duration_minutes: 90.0,
            expected_nectar: 18.0,
            points: Self::default_points(),
        }
    }
}

impl LootScheduleCombo {
    /// Default load-to-weight curve.
    pub fn default_points() -> Vec<LootSchedulePoint> {
        vec![
            LootSchedulePoint {
                load: 0.0,
                weight: 0.9,
            },
            LootSchedulePoint {
                load: 0.25,
                weight: 1.0,
            },
            LootSchedulePoint {
                load: 0.6,
                weight: 0.9,
            },
            LootSchedulePoint {
                load: 1.0,
                weight: 0.7,
            },
        ]
    }

    fn sorted_points(&self) -> Vec<LootSchedulePoint> {
        let mut points: Vec<LootSchedulePoint> = self
            .points
            .iter()
            .copied()
            .filter(|p| p.load.is_finite() && p.weight.is_finite())
            .map(|p| LootSchedulePoint {
                load: p.load.clamp(0.0, 1.0),
                weight: p.weight.clamp(0.0001, 1.0),
            })
            .collect();
        points.sort_by(|a, b| a.load.total_cmp(&b.load));
        points
    }

    /// Weight curve evaluated at load fraction `load` (clamped to `[0, 1]`).
    pub fn weight_at_load(&self, load: f32) -> f32 {
        let points = self.sorted_points();
        if points.is_empty() {
            return 1.0;
        }
        let x = if load.is_finite() {
            load.clamp(0.0, 1.0)
        } else if load.is_nan() {
            0.0
        } else if load > 0.0 {
            1.0
        } else {
            0.0
        };
        let first = points[0];
        if x <= first.load {
            return first.weight;
        }
        let last = points[points.len() - 1];
        if x >= last.load {
            return last.weight;
        }
        for pair in points.windows(2) {
            let a = pair[0];
            let b = pair[1];
            if x >= a.load && x <= b.load {
                let span = b.load - a.load;
                if span.abs() <= f32::EPSILON {
                    return b.weight;
                }
                let t = (x - a.load) / span;
                return (a.weight + (b.weight - a.weight) * t).clamp(0.0001, 1.0);
            }
        }
        last.weight
    }

    /// Integral of the weight curve over `[0, load]`.
    pub fn cumulative_weight_integral(&self, load: f32) -> f32 {
        let target = if load.is_finite() {
            load.clamp(0.0, 1.0)
        } else if load > 0.0 {
            1.0
        } else {
            0.0
        };
        if target <= 0.0 {
            return 0.0;
        }
        let points = self.sorted_points();
        let mut total = 0.0f32;
        let mut prev_x = 0.0f32;
        let mut prev_w = self.weight_at_load(0.0);
        for point in points {
            if point.load <= prev_x + f32::EPSILON {
                continue;
            }
            if point.load >= target {
                break;
            }
            total += (point.load - prev_x) * (prev_w + point.weight) * 0.5;
            prev_x = point.load;
            prev_w = point.weight;
        }
        if target > prev_x {
            let end_w = self.weight_at_load(target);
            total += (target - prev_x) * (prev_w + end_w) * 0.5;
        }
        total.max(0.0)
    }

    /// Average weight over the complete `[0, 1]` load range.
    pub fn average_weight(&self) -> f32 {
        if self.points.is_empty() {
            return 1.0;
        }
        self.cumulative_weight_integral(1.0).clamp(0.0001, 1.0)
    }

    /// Expected nectar for one complete cycle (`expected_nectar * average_weight`).
    pub fn full_cycle_nectar(&self) -> f32 {
        if !self.expected_nectar.is_finite() || self.expected_nectar <= 0.0 {
            return 0.0;
        }
        self.expected_nectar * self.average_weight()
    }

    /// Cumulative nectar predicted by `horizon_minutes` into this combo,
    /// scaling from zero up to the full cycle yield.
    pub fn cumulative_nectar_at(&self, horizon_minutes: f32) -> f32 {
        if !horizon_minutes.is_finite()
            || horizon_minutes <= 0.0
            || !self.duration_minutes.is_finite()
            || self.duration_minutes <= 0.0
        {
            return 0.0;
        }
        let load = (horizon_minutes / self.duration_minutes).clamp(0.0, 1.0);
        self.expected_nectar.max(0.0) * self.cumulative_weight_integral(load)
    }

    fn validate(&self, index: usize) -> Result<(), CoreError> {
        if self.id.trim().is_empty() {
            return Err(CoreError::Validation(format!(
                "loot_schedules[{index}].id must not be empty"
            )));
        }
        if !self.duration_minutes.is_finite() || self.duration_minutes <= 0.0 {
            return Err(CoreError::Validation(format!(
                "loot_schedules[{index}].duration_minutes must be finite and > 0"
            )));
        }
        if !self.expected_nectar.is_finite() || self.expected_nectar < 0.0 {
            return Err(CoreError::Validation(format!(
                "loot_schedules[{index}].expected_nectar must be finite and >= 0"
            )));
        }
        if self.field.trim().is_empty() || canonical_field_id(&self.field).is_none() {
            return Err(CoreError::Validation(format!(
                "loot_schedules[{index}].field {:?} is not a known field",
                self.field
            )));
        }
        let mut previous_load = f32::NEG_INFINITY;
        for (point_index, point) in self.points.iter().enumerate() {
            if !point.load.is_finite() || !(0.0..=1.0).contains(&point.load) {
                return Err(CoreError::Validation(format!(
                    "loot_schedules[{index}].points[{point_index}].load must be in [0, 1], got {}",
                    point.load
                )));
            }
            if !point.weight.is_finite() || point.weight <= 0.0 || point.weight > 1.0 {
                return Err(CoreError::Validation(format!(
                    "loot_schedules[{index}].points[{point_index}].weight must be in (0, 1], got {}",
                    point.weight
                )));
            }
            if point.load < previous_load {
                return Err(CoreError::Validation(format!(
                    "loot_schedules[{index}].points must be sorted by load"
                )));
            }
            previous_load = point.load;
        }
        Ok(())
    }
}

/// A planter currently placed (or recently placed) in the world.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanterPlant {
    pub uid: String,
    pub planter: PlanterKind,
    pub field: String,
    pub loot: bool,
    pub seq: u32,
    pub harvested: bool,
    pub grown: bool,
    pub full_grown: bool,
    pub glitter: bool,
    pub placed_minute: f32,
}

impl Default for PlanterPlant {
    fn default() -> Self {
        Self {
            uid: String::new(),
            planter: PlanterKind::Paper,
            field: String::new(),
            loot: false,
            seq: 0,
            harvested: false,
            grown: false,
            full_grown: false,
            glitter: false,
            placed_minute: 0.0,
        }
    }
}

impl PlanterPlant {
    /// A plant is active until it has been harvested.
    pub fn is_active(&self) -> bool {
        !self.harvested
    }
}

/// Runtime chain/backoff record for a combo or planter/field chain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanterCycle {
    pub combo_id: String,
    pub chain_index: u32,
    pub next_eligible_minute: f32,
    pub in_flight_cycle: bool,
    pub chain_reset_at_minute: f32,
}

impl Default for PlanterCycle {
    fn default() -> Self {
        Self {
            combo_id: String::new(),
            chain_index: 0,
            next_eligible_minute: 0.0,
            in_flight_cycle: false,
            chain_reset_at_minute: 0.0,
        }
    }
}

/// Persistent track record describing where a planter has been cycling.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanterTrack {
    pub planter: PlanterKind,
    pub field: String,
    pub since_minute: f32,
    pub reason: String,
    pub visits: u32,
    pub next_visit_minute: f32,
}

impl Default for PlanterTrack {
    fn default() -> Self {
        Self {
            planter: PlanterKind::Paper,
            field: String::new(),
            since_minute: 0.0,
            reason: String::new(),
            visits: 0,
            next_visit_minute: 0.0,
        }
    }
}

/// Runtime inputs to [`PlanterSolver::solve`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanterRuntimeState {
    /// Current time in minutes; pre-existing plants use the same clock.
    pub now_minute: f32,
    /// Placed plants (active and historic).
    pub plants: Vec<PlanterPlant>,
    /// Number of each planter kind available for concurrent placement.
    /// An empty map means "unlimited" (only `max_planters` applies).
    pub inventory: BTreeMap<PlanterKind, u32>,
    /// Chain/backoff records keyed by combo id or `planter/field`.
    pub cycles: Vec<PlanterCycle>,
    /// Historical track placements (informational for the solver).
    pub tracks: Vec<PlanterTrack>,
    /// Absolute minute until which a combo/`planter/field` key is backing off.
    pub backoff_until: BTreeMap<String, f32>,
    /// Last loot minute per combo id (informational).
    pub last_loot_minute: BTreeMap<String, f32>,
}

impl PlanterRuntimeState {
    /// Concurrent availability for `kind`, or `None` when inventory is unconstrained.
    pub fn available_count(&self, kind: PlanterKind) -> Option<u32> {
        if self.inventory.is_empty() {
            None
        } else {
            Some(self.inventory.get(&kind).copied().unwrap_or(0))
        }
    }
}

/// Full Planter Studio configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanterStudioConfig {
    pub max_planters: u32,
    /// While `t < harvest_min_hours * 60`, at most this many slots may target
    /// the same nectar type.
    pub max_slots_per_nectar_early: u32,
    pub harvest_min_hours: f32,
    pub harvest_after_hours: f32,
    pub harvest_fully_grown: bool,
    pub harvest_automatically: bool,
    pub gather_in_planter_field: bool,
    pub only_gather_in_planter_field: bool,
    pub pathfind_when_planting: bool,
    pub use_time_as_cursor: bool,
    pub reset_when_harvesting: bool,
    pub convert_on_full_bag_harvest: bool,
    pub disabled_fields: Vec<String>,
    pub disabled_planters: Vec<PlanterKind>,
    pub nectar_targets: Vec<NectarTarget>,
    pub loot_schedules: Vec<LootScheduleCombo>,
    pub search_missing_planters: bool,
    pub screenshots_on_miss: bool,
}

impl Default for PlanterStudioConfig {
    fn default() -> Self {
        Self {
            max_planters: 2,
            max_slots_per_nectar_early: 2,
            harvest_min_hours: 1.0,
            harvest_after_hours: 2.0,
            harvest_fully_grown: true,
            harvest_automatically: true,
            gather_in_planter_field: true,
            only_gather_in_planter_field: false,
            pathfind_when_planting: true,
            use_time_as_cursor: true,
            reset_when_harvesting: true,
            convert_on_full_bag_harvest: false,
            disabled_fields: Vec::new(),
            disabled_planters: Vec::new(),
            nectar_targets: Vec::new(),
            loot_schedules: Vec::new(),
            search_missing_planters: false,
            screenshots_on_miss: false,
        }
    }
}

/// Action kind scheduled for a planter slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanterScheduleAction {
    Plant,
    Harvest,
    Loot,
}

/// One scheduled planter event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanterScheduleItem {
    pub at_minute: u32,
    pub action: PlanterScheduleAction,
    pub planter: PlanterKind,
    pub field: String,
    pub nectar: NectarType,
    pub slot: u32,
    pub cycle_index: u32,
    pub combo_id: Option<String>,
    pub score: f32,
    pub expected_gain: f32,
    pub reason: String,
}

/// Predicted loot yield for one combo at the requested horizon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LootHorizonPrediction {
    pub combo_id: String,
    pub planter: PlanterKind,
    pub field: String,
    pub duration_minutes: f32,
    pub horizon_minutes: u32,
    pub load_at_horizon: f32,
    pub cumulative_nectar: f32,
    pub full_cycle_nectar: f32,
}

/// Complete deterministic planter schedule.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PlanterSchedule {
    pub horizon_minutes: u32,
    pub items: Vec<PlanterScheduleItem>,
    pub nectar_projection: BTreeMap<NectarType, f32>,
    pub loot_windows: Vec<LootHorizonPrediction>,
    pub planter_usage: BTreeMap<PlanterKind, u32>,
    pub field_usage: BTreeMap<String, u32>,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
    pub max_slots_used: u32,
}

impl PlanterSchedule {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Projected nectar gain for one nectar type.
    pub fn predicted_nectar(&self, nectar: NectarType) -> f32 {
        self.nectar_projection.get(&nectar).copied().unwrap_or(0.0)
    }

    /// Loot horizon prediction for a combo id.
    pub fn loot_prediction(&self, combo_id: &str) -> Option<&LootHorizonPrediction> {
        self.loot_windows
            .iter()
            .find(|prediction| prediction.combo_id == combo_id)
    }

    /// Items with a `Plant` action.
    pub fn plants(&self) -> impl Iterator<Item = &PlanterScheduleItem> {
        self.items
            .iter()
            .filter(|item| item.action == PlanterScheduleAction::Plant)
    }

    /// Items with a `Harvest` or `Loot` action.
    pub fn harvests(&self) -> impl Iterator<Item = &PlanterScheduleItem> {
        self.items.iter().filter(|item| {
            matches!(
                item.action,
                PlanterScheduleAction::Harvest | PlanterScheduleAction::Loot
            )
        })
    }

    /// All scheduled items for one field (case-insensitive canonical match).
    pub fn items_in_field(&self, field: &str) -> Vec<&PlanterScheduleItem> {
        let canonical = canonical_field_id(field).map(str::to_owned);
        let needle = normalize_key(field);
        self.items
            .iter()
            .filter(|item| {
                item.field == needle
                    || canonical
                        .as_deref()
                        .is_some_and(|id| item.field == id)
                    || normalize_key(&item.field) == needle
            })
            .collect()
    }
}

/// Result of reconciling runtime inventory against a freshly detected inventory.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct InventoryReconciliation {
    /// Counts present in both inventories (`min(expected, detected)`).
    pub matched: BTreeMap<PlanterKind, u32>,
    /// Counts expected from runtime state that were not detected.
    pub missing: BTreeMap<PlanterKind, u32>,
    /// Counts detected on screen that runtime state did not know about.
    pub extra: BTreeMap<PlanterKind, u32>,
    /// Whether the runtime inventory changed.
    pub changed: bool,
}

impl InventoryReconciliation {
    pub fn has_differences(&self) -> bool {
        !self.missing.is_empty() || !self.extra.is_empty()
    }
}

/// Reconcile `runtime.inventory` against detected counts, updating runtime
/// state to match the detection (the screen is the source of truth).
pub fn reconcile_inventory(
    runtime: &mut PlanterRuntimeState,
    detected: &BTreeMap<PlanterKind, u32>,
) -> InventoryReconciliation {
    let mut kinds: BTreeSet<PlanterKind> = BTreeSet::new();
    kinds.extend(runtime.inventory.keys().copied());
    kinds.extend(detected.keys().copied());

    let mut result = InventoryReconciliation::default();
    for kind in kinds {
        let expected = runtime.inventory.get(&kind).copied().unwrap_or(0);
        let found = detected.get(&kind).copied().unwrap_or(0);
        let matched = expected.min(found);
        if matched > 0 {
            result.matched.insert(kind, matched);
        }
        if expected > found {
            result.missing.insert(kind, expected - found);
        }
        if found > expected {
            result.extra.insert(kind, found - expected);
        }
    }
    result.changed = runtime.inventory != *detected;
    runtime.inventory = detected.clone();
    result
}

// ---------------------------------------------------------------------------
// Solver
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct SlotState {
    slot: u32,
    free_at: f32,
    busy_planter: Option<PlanterKind>,
    busy_nectar: Option<NectarType>,
    bus_from: f32,
    cycles_done: u32,
}

#[derive(Debug, Clone)]
struct Candidate {
    planter: PlanterKind,
    field: &'static str,
    nectar: NectarType,
    duration_minutes: f32,
    expected_gain: f32,
    score: f32,
    reason: String,
    combo_id: Option<String>,
    is_loot_combo: bool,
}

const EPS: f32 = 1e-4;

/// Deterministic Planter Studio solver.
pub struct PlanterSolver;

impl PlanterSolver {
    /// Reconcile runtime inventory with detected counts.
    pub fn reconcile_inventory(
        runtime: &mut PlanterRuntimeState,
        detected: &BTreeMap<PlanterKind, u32>,
    ) -> InventoryReconciliation {
        reconcile_inventory(runtime, detected)
    }

    /// Build a deterministic schedule for the given horizon.
    pub fn solve(
        config: &PlanterStudioConfig,
        runtime: &PlanterRuntimeState,
        horizon_minutes: u32,
    ) -> Result<PlanterSchedule, CoreError> {
        validate_config(config, horizon_minutes)?;
        let horizon = horizon_minutes as f32;
        let now = if runtime.now_minute.is_finite() {
            runtime.now_minute
        } else {
            0.0
        };
        let early_window = config.harvest_min_hours * 60.0;
        let targets = effective_targets(config);

        let mut schedule = PlanterSchedule {
            horizon_minutes,
            ..PlanterSchedule::default()
        };

        let field_map: BTreeMap<&'static str, FieldPlanterMeta> = all_field_meta()
            .into_iter()
            .map(|meta| {
                let id = canonical_field_id(&meta.field).unwrap_or("bamboo");
                (id, meta)
            })
            .collect();

        let disabled_fields = disabled_field_set(config);
        let disabled_planters: BTreeSet<PlanterKind> =
            config.disabled_planters.iter().copied().collect();

        // Combo pairs are authoritative for their planter/field pair.
        let mut combo_pairs: BTreeSet<(PlanterKind, &'static str)> = BTreeSet::new();
        let mut valid_combos: Vec<&LootScheduleCombo> = Vec::new();
        for combo in &config.loot_schedules {
            let Some(field_id) = canonical_field_id(&combo.field) else {
                continue;
            };
            if disabled_fields.contains(field_id)
                || disabled_planters.contains(&combo.planter)
            {
                schedule.warnings.push(format!(
                    "loot combo {:?} skipped: {} is disabled",
                    combo.id,
                    if disabled_fields.contains(field_id) {
                        format!("field {field_id}")
                    } else {
                        format!("planter {}", combo.planter.id())
                    }
                ));
                continue;
            }
            combo_pairs.insert((combo.planter, field_id));
            valid_combos.push(combo);
        }

        // Initialize slots and existing-plant events.
        let mut slots: Vec<SlotState> = (0..config.max_planters)
            .map(|slot| SlotState {
                slot,
                free_at: 0.0,
                busy_planter: None,
                busy_nectar: None,
                bus_from: 0.0,
                cycles_done: 0,
            })
            .collect();

        let mut active_existing: Vec<(f32, PlanterKind)> = Vec::new();
        for (index, plant) in runtime.plants.iter().enumerate() {
            if plant.harvested {
                continue;
            }
            let Some(field_id) = canonical_field_id(&plant.field) else {
                schedule.warnings.push(format!(
                    "existing plant {:?} references unknown field {:?}",
                    plant.uid, plant.field
                ));
                continue;
            };
            let meta = field_map.get(field_id).expect("known field metadata");
            let duration = cycle_duration_minutes(config, plant.planter, meta);
            let placed = if plant.placed_minute.is_finite() {
                plant.placed_minute
            } else {
                now
            };
            let ready_abs = placed + duration;
            let ready_rel = (ready_abs - now).max(0.0);
            if ready_rel > EPS {
                active_existing.push((ready_rel, plant.planter));
            }
            if config.harvest_automatically && ready_rel <= horizon + EPS {
                let nectar = primary_nectar_for_field(field_id, &targets, &field_map);
                let affinity = field_map
                    .get(field_id)
                    .map(|m| m.nectar_affinity(nectar))
                    .unwrap_or(0.0);
                schedule.items.push(PlanterScheduleItem {
                    at_minute: minute_of(ready_rel),
                    action: if plant.loot {
                        PlanterScheduleAction::Loot
                    } else {
                        PlanterScheduleAction::Harvest
                    },
                    planter: plant.planter,
                    field: field_id.to_owned(),
                    nectar,
                    slot: (index as u32) % config.max_planters.max(1),
                    cycle_index: plant.seq,
                    combo_id: None,
                    score: 0.0,
                    expected_gain: plant.planter.nectar_yield() * affinity,
                    reason: format!("existing plant {} ready for harvest", plant.uid),
                });
            }
        }
        active_existing.sort_by(|a, b| a.0.total_cmp(&b.0));
        if active_existing.len() > config.max_planters as usize {
            schedule.warnings.push(format!(
                "{} active plants exceed max_planters {}; extra plants still produce harvest events",
                active_existing.len(),
                config.max_planters
            ));
        }
        for (index, (ready_rel, planter)) in active_existing.iter().enumerate() {
            if index < slots.len() {
                slots[index].free_at = *ready_rel;
                slots[index].busy_planter = Some(*planter);
                slots[index].busy_nectar = None;
                slots[index].bus_from = 0.0;
            }
        }

        // Loot horizon predictions for every enabled combo.
        for combo in &valid_combos {
            let load_at_horizon = (horizon / combo.duration_minutes.max(EPS)).clamp(0.0, 1.0);
            schedule.loot_windows.push(LootHorizonPrediction {
                combo_id: combo.id.clone(),
                planter: combo.planter,
                field: canonical_field_id(&combo.field).unwrap_or("bamboo").to_owned(),
                duration_minutes: combo.duration_minutes,
                horizon_minutes,
                load_at_horizon,
                cumulative_nectar: combo.cumulative_nectar_at(horizon),
                full_cycle_nectar: combo.full_cycle_nectar(),
            });
        }

        let max_items = 20_000usize;
        let mut projected: BTreeMap<NectarType, f32> = BTreeMap::new();
        let mut slots_used: BTreeSet<u32> = BTreeSet::new();

        // Pick the earliest free slot each iteration.
        while let Some((slot_index, slot_time)) = slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.free_at < horizon - EPS)
            .min_by(|(ia, sa), (ib, sb)| {
                sa.free_at
                    .total_cmp(&sb.free_at)
                    .then_with(|| ia.cmp(ib))
            })
            .map(|(i, s)| (i, s.free_at))
        {
            let t = slot_time.max(0.0);

            let chosen = choose_candidate(
                config,
                runtime,
                &slots,
                &active_existing,
                &targets,
                &projected,
                &field_map,
                &disabled_fields,
                &disabled_planters,
                &combo_pairs,
                &valid_combos,
                t,
                now,
                early_window,
                horizon,
            );

            match chosen {
                Some(candidate) => {
                    let slot = &mut slots[slot_index];
                    let cycle_index = slot.cycles_done;
                    let start_item = PlanterScheduleItem {
                        at_minute: minute_of(t),
                        action: PlanterScheduleAction::Plant,
                        planter: candidate.planter,
                        field: candidate.field.to_owned(),
                        nectar: candidate.nectar,
                        slot: slot.slot,
                        cycle_index,
                        combo_id: candidate.combo_id.clone(),
                        score: candidate.score,
                        expected_gain: 0.0,
                        reason: candidate.reason.clone(),
                    };
                    let harvest_time = t + candidate.duration_minutes;
                    let finish_item = PlanterScheduleItem {
                        at_minute: minute_of(harvest_time),
                        action: if candidate.is_loot_combo {
                            PlanterScheduleAction::Loot
                        } else {
                            PlanterScheduleAction::Harvest
                        },
                        planter: candidate.planter,
                        field: candidate.field.to_owned(),
                        nectar: candidate.nectar,
                        slot: slot.slot,
                        cycle_index,
                        combo_id: candidate.combo_id.clone(),
                        score: candidate.score,
                        expected_gain: candidate.expected_gain,
                        reason: if candidate.is_loot_combo {
                            format!(
                                "loot combo {} completes after {:.1}m",
                                candidate.combo_id.as_deref().unwrap_or("?"),
                                candidate.duration_minutes
                            )
                        } else {
                            candidate.reason.clone()
                        },
                    };
                    schedule.items.push(start_item);
                    schedule.items.push(finish_item);
                    *projected.entry(candidate.nectar).or_insert(0.0) += candidate.expected_gain;
                    slots_used.insert(slot.slot);
                    slot.cycles_done += 1;
                    slot.busy_planter = Some(candidate.planter);
                    slot.busy_nectar = Some(candidate.nectar);
                    slot.bus_from = t;
                    slot.free_at = harvest_time;
                    if !config.harvest_automatically {
                        // Without automatic harvesting the slot is never freed.
                        slot.free_at = horizon + 1.0;
                    }
                    if schedule.items.len() > max_items {
                        return Err(CoreError::Validation(
                            "planter schedule exceeds 20000 items; reduce horizon or cycle".to_owned(),
                        ));
                    }
                }
                None => {
                    // Nothing is currently eligible for this slot; wake it at
                    // the next unblocking minute (early cap end, backoff end,
                    // inventory freed by another slot) or retire it.
                    let next = next_unblock_minute(
                        runtime,
                        &slots,
                        early_window,
                        t,
                        now,
                        horizon,
                    );
                    if let Some(next_time) = next {
                        if next_time > t + EPS && next_time < horizon - EPS {
                            slots[slot_index].free_at = next_time;
                        } else {
                            slots[slot_index].free_at = horizon + 1.0;
                        }
                    } else {
                        slots[slot_index].free_at = horizon + 1.0;
                    }
                }
            }
        }

        schedule.items.sort_by(|a, b| {
            a.at_minute
                .cmp(&b.at_minute)
                .then_with(|| action_order(a.action).cmp(&action_order(b.action)))
                .then_with(|| a.slot.cmp(&b.slot))
                .then_with(|| a.field.cmp(&b.field))
                .then_with(|| a.planter.id().cmp(b.planter.id()))
                .then_with(|| a.nectar.cmp(&b.nectar))
                .then_with(|| a.cycle_index.cmp(&b.cycle_index))
        });

        for item in &schedule.items {
            if item.action == PlanterScheduleAction::Plant {
                *schedule.planter_usage.entry(item.planter).or_insert(0) += 1;
                *schedule.field_usage.entry(item.field.clone()).or_insert(0) += 1;
            }
        }
        schedule.max_slots_used = slots_used.len() as u32;
        schedule.nectar_projection = projected;

        let cycle_count = schedule.plants().count();
        schedule.notes.push(format!(
            "scheduled {cycle_count} cycles across {} slot(s)",
            schedule.max_slots_used
        ));
        if !config.harvest_automatically {
            schedule
                .notes
                .push("harvest_automatically is false; only one planting per slot".to_owned());
        }
        if config.harvest_fully_grown {
            schedule.notes.push(format!(
                "cycle duration waits for full growth within [{:.2}h, {:.2}h]",
                config.harvest_min_hours, config.harvest_after_hours
            ));
        } else {
            schedule.notes.push(format!(
                "cycles harvest at minimum age {:.2}h without waiting for full growth",
                config.harvest_min_hours
            ));
        }
        if config.gather_in_planter_field {
            let scope = if config.only_gather_in_planter_field {
                "only"
            } else {
                "also"
            };
            schedule
                .notes
                .push(format!("gather in planter field enabled ({scope} in-field)"));
        }
        if config.convert_on_full_bag_harvest {
            schedule
                .notes
                .push("convert on full-bag harvest enabled".to_owned());
        }
        Ok(schedule)
    }
}

fn action_order(action: PlanterScheduleAction) -> u8 {
    match action {
        PlanterScheduleAction::Harvest | PlanterScheduleAction::Loot => 0,
        PlanterScheduleAction::Plant => 1,
    }
}

fn minute_of(minutes: f32) -> u32 {
    if !minutes.is_finite() || minutes <= 0.0 {
        0
    } else {
        minutes.round() as u32
    }
}

fn validate_config(
    config: &PlanterStudioConfig,
    horizon_minutes: u32,
) -> Result<(), CoreError> {
    if !(1..=12).contains(&config.max_planters) {
        return Err(CoreError::Validation(
            "max_planters must be between 1 and 12".to_owned(),
        ));
    }
    if config.max_slots_per_nectar_early == 0
        || config.max_slots_per_nectar_early > config.max_planters
    {
        return Err(CoreError::Validation(
            "max_slots_per_nectar_early must be between 1 and max_planters".to_owned(),
        ));
    }
    if !config.harvest_min_hours.is_finite()
        || config.harvest_min_hours <= 0.0
        || config.harvest_min_hours > 24.0
    {
        return Err(CoreError::Validation(
            "harvest_min_hours must be finite and in (0, 24]".to_owned(),
        ));
    }
    if !config.harvest_after_hours.is_finite()
        || config.harvest_after_hours < config.harvest_min_hours
        || config.harvest_after_hours > 72.0
    {
        return Err(CoreError::Validation(
            "harvest_after_hours must be finite, >= harvest_min_hours, and <= 72".to_owned(),
        ));
    }
    if horizon_minutes == 0 || horizon_minutes > 10_080 {
        return Err(CoreError::Validation(
            "horizon_minutes must be between 1 and 10080".to_owned(),
        ));
    }
    for (index, target) in config.nectar_targets.iter().enumerate() {
        if !target.target_percent.is_finite()
            || target.target_percent <= 0.0
            || target.target_percent > 1_000_000.0
        {
            return Err(CoreError::Validation(format!(
                "nectar_targets[{index}].target_percent must be finite and in (0, 1000000]"
            )));
        }
        if !target.min_blessing.is_finite() || target.min_blessing < 0.0 {
            return Err(CoreError::Validation(format!(
                "nectar_targets[{index}].min_blessing must be finite and >= 0"
            )));
        }
        if target.priority > 1_000 {
            return Err(CoreError::Validation(format!(
                "nectar_targets[{index}].priority must be <= 1000"
            )));
        }
    }
    for (index, field) in config.disabled_fields.iter().enumerate() {
        if field.trim().is_empty() {
            return Err(CoreError::Validation(format!(
                "disabled_fields[{index}] must not be empty"
            )));
        }
    }
    let mut combo_ids = BTreeSet::new();
    for (index, combo) in config.loot_schedules.iter().enumerate() {
        combo.validate(index)?;
        if !combo_ids.insert(combo.id.clone()) {
            return Err(CoreError::Validation(format!(
                "loot_schedules contains duplicate id {:?}",
                combo.id
            )));
        }
    }
    Ok(())
}

fn effective_targets(config: &PlanterStudioConfig) -> BTreeMap<NectarType, NectarTarget> {
    let mut targets: BTreeMap<NectarType, NectarTarget> = BTreeMap::new();
    if config.nectar_targets.is_empty() {
        for nectar in NectarType::ALL {
            targets.insert(
                nectar,
                NectarTarget {
                    nectar,
                    target_percent: 100.0,
                    priority: 1,
                    min_blessing: 0.0,
                },
            );
        }
        return targets;
    }
    for target in &config.nectar_targets {
        if target.priority == 0 {
            continue;
        }
        let entry = targets.entry(target.nectar).or_insert_with(|| target.clone());
        // Merge duplicate entries by keeping the stronger priority/target pair.
        if target.priority > entry.priority
            || (target.priority == entry.priority
                && target.target_percent > entry.target_percent)
        {
            *entry = target.clone();
        }
    }
    targets
}

fn disabled_field_set(config: &PlanterStudioConfig) -> BTreeSet<&'static str> {
    let mut set = BTreeSet::new();
    for field in &config.disabled_fields {
        if let Some(id) = canonical_field_id(field) {
            set.insert(id);
        }
    }
    set
}

fn cycle_duration_minutes(
    config: &PlanterStudioConfig,
    planter: PlanterKind,
    field: &FieldPlanterMeta,
) -> f32 {
    let growth_hours = planter.base_growth_hours() / field.growth_rate_multiplier.max(0.01);
    let min_minutes = config.harvest_min_hours * 60.0;
    let max_minutes = config.harvest_after_hours.max(config.harvest_min_hours) * 60.0;
    if config.harvest_fully_grown {
        (growth_hours * 60.0).clamp(min_minutes, max_minutes)
    } else {
        min_minutes
    }
}

fn primary_nectar_for_field(
    field_id: &str,
    targets: &BTreeMap<NectarType, NectarTarget>,
    field_map: &BTreeMap<&'static str, FieldPlanterMeta>,
) -> NectarType {
    let Some(meta) = field_map.get(field_id) else {
        return targets
            .keys()
            .next()
            .copied()
            .unwrap_or(NectarType::Comforting);
    };
    targets
        .values()
        .max_by(|a, b| {
            let sa = a.priority as f32 * meta.nectar_affinity(a.nectar);
            let sb = b.priority as f32 * meta.nectar_affinity(b.nectar);
            sa.total_cmp(&sb)
                .then_with(|| b.nectar.cmp(&a.nectar))
        })
        .map(|target| target.nectar)
        .unwrap_or(NectarType::Comforting)
}

fn active_planter_use(
    kind: PlanterKind,
    slots: &[SlotState],
    active_existing: &[(f32, PlanterKind)],
    t: f32,
) -> u32 {
    let mut count = 0u32;
    for slot in slots {
        if slot.free_at > t + EPS && slot.busy_planter == Some(kind) {
            count += 1;
        }
    }
    for (ready_rel, planter) in active_existing {
        if *planter == kind && *ready_rel > t + EPS {
            count += 1;
        }
    }
    count
}

fn early_nectar_in_use(
    nectar: NectarType,
    slots: &[SlotState],
    t: f32,
    early_window: f32,
) -> u32 {
    slots
        .iter()
        .filter(|slot| {
            slot.busy_nectar == Some(nectar)
                && slot.bus_from < early_window - EPS
                && slot.free_at > t + EPS
        })
        .count() as u32
}

fn blocked_until_abs(runtime: &PlanterRuntimeState, keys: &[&str]) -> f32 {
    let mut until = f32::NEG_INFINITY;
    for key in keys {
        if let Some(value) = runtime.backoff_until.get(*key) {
            if value.is_finite() {
                until = until.max(*value);
            }
        }
        for cycle in &runtime.cycles {
            if cycle.combo_id == *key {
                let mut cycle_until = if cycle.next_eligible_minute.is_finite() {
                    cycle.next_eligible_minute
                } else {
                    f32::NEG_INFINITY
                };
                if cycle.in_flight_cycle && cycle.chain_reset_at_minute.is_finite() {
                    cycle_until = cycle_until.max(cycle.chain_reset_at_minute);
                }
                until = until.max(cycle_until);
            }
        }
    }
    until
}

#[allow(clippy::too_many_arguments)]
fn choose_candidate(
    config: &PlanterStudioConfig,
    runtime: &PlanterRuntimeState,
    slots: &[SlotState],
    active_existing: &[(f32, PlanterKind)],
    targets: &BTreeMap<NectarType, NectarTarget>,
    projected: &BTreeMap<NectarType, f32>,
    field_map: &BTreeMap<&'static str, FieldPlanterMeta>,
    disabled_fields: &BTreeSet<&'static str>,
    disabled_planters: &BTreeSet<PlanterKind>,
    combo_pairs: &BTreeSet<(PlanterKind, &'static str)>,
    valid_combos: &[&LootScheduleCombo],
    t: f32,
    now: f32,
    early_window: f32,
    horizon: f32,
) -> Option<Candidate> {
    if targets.is_empty() {
        return None;
    }
    let t_abs = now + t;
    let in_early_phase = t < early_window - EPS;
    let mut best: Option<Candidate> = None;

    let mut consider = |candidate: Candidate| {
        if !candidate.score.is_finite() || candidate.score <= 0.0 {
            return;
        }
        match &best {
            Some(current) if candidate.score <= current.score + 1e-9 => {}
            _ => best = Some(candidate),
        }
    };

    // Loot combos first (fixed planter/field/duration).
    for combo in valid_combos {
        let Some(field_id) = canonical_field_id(&combo.field) else {
            continue;
        };
        let Some(meta) = field_map.get(field_id) else {
            continue;
        };
        if disabled_fields.contains(field_id) || disabled_planters.contains(&combo.planter) {
            continue;
        }
        if combo.duration_minutes > (horizon - t) + EPS {
            continue;
        }
        let pair_key = format!("{}/{}", combo.planter.id(), field_id);
        let blocked_until = blocked_until_abs(runtime, &[&combo.id, &pair_key]);
        if blocked_until > t_abs + EPS {
            continue;
        }
        if let Some(available) = runtime.available_count(combo.planter) {
            if available <= active_planter_use(combo.planter, slots, active_existing, t) {
                continue;
            }
        }
        // Choose the highest priority unmet nectar target weighted by field affinity.
        let Some(target) = targets
            .values()
            .filter(|target| {
                projected.get(&target.nectar).copied().unwrap_or(0.0)
                    < target.target_percent - EPS
            })
            .filter(|target| meta.nectar_affinity(target.nectar) > 0.0)
            .max_by(|a, b| {
                let sa = a.priority as f32 * meta.nectar_affinity(a.nectar);
                let sb = b.priority as f32 * meta.nectar_affinity(b.nectar);
                sa.total_cmp(&sb)
                    .then_with(|| b.nectar.cmp(&a.nectar))
            })
        else {
            continue;
        };
        let nectar = target.nectar;
        if in_early_phase
            && early_nectar_in_use(nectar, slots, t, early_window)
                >= config.max_slots_per_nectar_early
        {
            continue;
        }
        let expected_gain = combo.full_cycle_nectar();
        let remaining = (target.target_percent
            - projected.get(&nectar).copied().unwrap_or(0.0))
        .max(0.0);
        let need_factor = (remaining / target.target_percent).clamp(0.0, 1.0).max(0.05);
        let hours = (combo.duration_minutes / 60.0).max(1e-3);
        let rate = expected_gain / hours;
        let score = rate
            * target.priority.max(1) as f32
            * (0.25 + need_factor)
            * (1.0 + target.min_blessing)
            * 1.15;
        let reason = format!(
            "loot combo {} -> {} {} for {} (priority {}, gain {:.2}, need {:.0}%)",
            combo.id,
            combo.planter.id(),
            field_id,
            nectar,
            target.priority,
            expected_gain,
            need_factor * 100.0
        );
        consider(Candidate {
            planter: combo.planter,
            field: field_id,
            nectar,
            duration_minutes: combo.duration_minutes,
            expected_gain,
            score,
            reason,
            combo_id: Some(combo.id.clone()),
            is_loot_combo: true,
        });
    }

    // Regular planter/field cycles.
    for target in targets.values() {
        let projected_so_far = projected.get(&target.nectar).copied().unwrap_or(0.0);
        if projected_so_far >= target.target_percent - EPS {
            continue; // target met
        }
        let remaining = (target.target_percent - projected_so_far).max(0.0);
        let need_factor = (remaining / target.target_percent).clamp(0.0, 1.0).max(0.05);
        if in_early_phase
            && early_nectar_in_use(target.nectar, slots, t, early_window)
                >= config.max_slots_per_nectar_early
        {
            continue;
        }
        for (field_id, meta) in field_map {
            if disabled_fields.contains(field_id) {
                continue;
            }
            let affinity = meta.nectar_affinity(target.nectar);
            if affinity <= 0.0 {
                continue;
            }
            for planter in PlanterKind::ALL {
                if disabled_planters.contains(&planter) {
                    continue;
                }
                if combo_pairs.contains(&(planter, *field_id)) {
                    continue;
                }
                if let Some(available) = runtime.available_count(planter) {
                    if available <= active_planter_use(planter, slots, active_existing, t) {
                        continue;
                    }
                }
                let duration = cycle_duration_minutes(config, planter, meta);
                if duration > (horizon - t) + EPS {
                    continue;
                }
                let pair_key = format!("{}/{}", planter.id(), field_id);
                let blocked_until = blocked_until_abs(runtime, &[&pair_key]);
                if blocked_until > t_abs + EPS {
                    continue;
                }
                let expected_gain = planter.nectar_yield() * affinity;
                let rate = expected_gain / (duration / 60.0).max(1e-3);
                let score = rate
                    * target.priority.max(1) as f32
                    * (0.25 + need_factor)
                    * (1.0 + target.min_blessing);
                let reason = format!(
                    "{} on {} targets {} (priority {}, affinity {:.2}, gain {:.2}, need {:.0}%)",
                    planter.id(),
                    field_id,
                    target.nectar,
                    target.priority,
                    affinity,
                    expected_gain,
                    need_factor * 100.0
                );
                consider(Candidate {
                    planter,
                    field: field_id,
                    nectar: target.nectar,
                    duration_minutes: duration,
                    expected_gain,
                    score,
                    reason,
                    combo_id: None,
                    is_loot_combo: false,
                });
            }
        }
    }

    best
}

fn next_unblock_minute(
    runtime: &PlanterRuntimeState,
    slots: &[SlotState],
    early_window: f32,
    t: f32,
    now: f32,
    horizon: f32,
) -> Option<f32> {
    let t_abs = now + t;
    let mut next: Option<f32> = None;
    let mut propose = |candidate: f32| {
        if candidate.is_finite()
            && candidate > t + EPS
            && candidate < horizon - EPS
            && next.map_or(true, |current| candidate < current)
        {
            next = Some(candidate);
        }
    };

    // Early cap lifts at the end of the early window.
    if t < early_window - EPS {
        propose(early_window);
    }
    // Backoff entries expire.
    for value in runtime.backoff_until.values() {
        if value.is_finite() && *value > t_abs + EPS {
            propose(t + (*value - t_abs));
        }
    }
    // Cycle eligibility timestamps arrive.
    for cycle in &runtime.cycles {
        let mut until = cycle.next_eligible_minute;
        if cycle.in_flight_cycle {
            until = until.max(cycle.chain_reset_at_minute);
        }
        if until.is_finite() && until > t_abs + EPS {
            propose(t + (until - t_abs));
        }
    }
    // Another slot freeing a constrained planter.
    let inventory_constrained = runtime.available_count(PlanterKind::Paper).is_some();
    if inventory_constrained {
        for slot in slots {
            if slot.free_at > t + EPS {
                propose(slot.free_at);
            }
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn single_target(nectar: NectarType, target: f32, priority: u32) -> Vec<NectarTarget> {
        vec![NectarTarget::new(nectar, target).with_priority(priority)]
    }

    fn basic_config() -> PlanterStudioConfig {
        PlanterStudioConfig {
            max_planters: 1,
            max_slots_per_nectar_early: 1,
            harvest_min_hours: 1.0,
            harvest_after_hours: 1.0,
            harvest_fully_grown: false,
            nectar_targets: single_target(NectarType::Refreshing, 100.0, 1),
            ..PlanterStudioConfig::default()
        }
    }

    #[test]
    fn domain_enums_cover_expected_variants() {
        assert_eq!(NectarType::all().len(), 5);
        assert_eq!(PlanterKind::all().len(), 13);
        assert_eq!(FIELD_IDS.len(), 15);
        let metas = all_field_meta();
        assert_eq!(metas.len(), 15);
        for id in FIELD_IDS {
            let meta = field_meta(id).unwrap_or_else(|| panic!("missing field {id}"));
            assert_eq!(meta.field, id);
            assert!(meta.growth_rate_multiplier > 0.0);
            assert!(NectarType::ALL
                .iter()
                .any(|n| meta.nectar_affinity(*n) > 0.0));
        }
        assert!(field_meta("Pine Tree").is_some());
        assert!(field_meta("BlueFlower").is_some());
        assert!(field_meta("mountain").is_some());
        assert!(field_meta("Mountain Top").is_some());
        assert!(field_meta("not_a_field").is_none());
        for nectar in NectarType::ALL {
            assert_eq!(NectarType::from_id(nectar.id()), Some(nectar));
        }
        for planter in PlanterKind::ALL {
            assert_eq!(PlanterKind::from_id(planter.id()), Some(planter));
            assert_eq!(PlanterKind::from_id(planter.label()), Some(planter));
            assert!(planter.base_growth_hours() > 0.0);
            assert!(planter.nectar_yield() > 0.0);
        }
        assert_eq!(PlanterKind::from_id("red_clay"), Some(PlanterKind::RedClay));
        assert_eq!(PlanterKind::from_id("POP"), Some(PlanterKind::PlanterOfPlenty));
        assert_eq!(PlanterKind::from_id("bogus"), None);
    }

    #[test]
    fn config_and_enum_serde_round_trip() {
        let config = PlanterStudioConfig {
            disabled_fields: vec!["clover".to_owned()],
            disabled_planters: vec![PlanterKind::Paper, PlanterKind::Candy],
            nectar_targets: vec![
                NectarTarget::new(NectarType::Comforting, 80.0)
                    .with_priority(3)
                    .with_min_blessing(0.25),
                NectarTarget::new(NectarType::Satisfying, 40.0).with_priority(1),
            ],
            loot_schedules: vec![LootScheduleCombo {
                id: "clover_candy".to_owned(),
                planter: PlanterKind::Candy,
                field: "clover".to_owned(),
                duration_minutes: 90.0,
                expected_nectar: 24.0,
                points: vec![
                    LootSchedulePoint {
                        load: 0.0,
                        weight: 1.0,
                    },
                    LootSchedulePoint {
                        load: 1.0,
                        weight: 0.8,
                    },
                ],
            }],
            search_missing_planters: true,
            screenshots_on_miss: true,
            ..PlanterStudioConfig::default()
        };
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains("\"comforting\""));
        assert!(json.contains("\"red_clay\"") || json.contains("\"paper\""));
        let back: PlanterStudioConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back, config);
        let yaml = serde_yaml::to_string(&config).unwrap();
        let back_yaml: PlanterStudioConfig = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(back_yaml, config);

        // Minimal YAML gets defaults.
        let minimal: PlanterStudioConfig = serde_yaml::from_str("max_planters: 3\n").unwrap();
        assert_eq!(minimal.max_planters, 3);
        assert!(minimal.harvest_automatically);
        assert_eq!(minimal.harvest_min_hours, 1.0);
        assert!(minimal.disabled_fields.is_empty());
    }

    #[test]
    fn solver_schedules_plant_and_harvest_cycles_within_horizon() {
        let config = basic_config();
        let runtime = PlanterRuntimeState::default();
        let schedule = PlanterSolver::solve(&config, &runtime, 180).unwrap();
        assert!(!schedule.is_empty());
        assert!(schedule
            .items
            .iter()
            .all(|item| item.at_minute <= 180));
        assert!(schedule
            .items
            .iter()
            .all(|item| item.cycle_index < 4));
        assert!(schedule.items.windows(2).all(|w| {
            w[0].at_minute < w[1].at_minute
                || (w[0].at_minute == w[1].at_minute
                    && action_order(w[0].action) <= action_order(w[1].action))
        }));
        let plants = schedule.plants().count();
        let harvests = schedule.harvests().count();
        assert_eq!(plants, 3, "180-minute horizon / 60-minute cycles = 3 plants");
        assert_eq!(harvests, 3);
        assert_eq!(schedule.max_slots_used, 1);
        assert_eq!(
            schedule.plants().map(|i| i.at_minute).collect::<Vec<_>>(),
            vec![0, 60, 120]
        );
        assert_eq!(
            schedule
                .harvests()
                .map(|i| i.at_minute)
                .collect::<Vec<_>>(),
            vec![60, 120, 180]
        );
        // Every plant is followed by a matching harvest in the same field.
        for plant in schedule.plants() {
            assert!(schedule.harvests().any(|h| h.field == plant.field
                && h.planter == plant.planter
                && h.slot == plant.slot
                && h.cycle_index == plant.cycle_index
                && h.nectar == plant.nectar
                && h.expected_gain > 0.0));
            assert_eq!(plant.expected_gain, 0.0);
        }
        // Highest-rate refresh nectar field/planter combination wins:
        // blue_flower has refreshing affinity 1.0 and planter_of_plenty has max yield.
        let first = schedule.plants().next().unwrap();
        assert_eq!(first.field, "blue_flower");
        assert_eq!(first.planter, PlanterKind::PlanterOfPlenty);
        assert_eq!(first.nectar, NectarType::Refreshing);
        assert!(schedule.predicted_nectar(NectarType::Refreshing) > 0.0);
        assert_eq!(
            schedule.planter_usage.get(&PlanterKind::PlanterOfPlenty),
            Some(&3)
        );
        assert_eq!(schedule.field_usage.get("blue_flower"), Some(&3));
        assert!(!schedule.notes.is_empty());
    }

    #[test]
    fn solver_validates_config_and_horizon() {
        let runtime = PlanterRuntimeState::default();
        let mut config = basic_config();
        assert!(PlanterSolver::solve(&config, &runtime, 0).is_err());
        assert!(PlanterSolver::solve(&config, &runtime, 20_000).is_err());
        config.max_planters = 0;
        assert!(PlanterSolver::solve(&config, &runtime, 60).is_err());

        let mut config = basic_config();
        config.max_planters = 4;
        config.max_slots_per_nectar_early = 5;
        assert!(PlanterSolver::solve(&config, &runtime, 60).is_err());

        let mut config = basic_config();
        config.harvest_min_hours = 0.0;
        assert!(PlanterSolver::solve(&config, &runtime, 60).is_err());

        let mut config = basic_config();
        config.harvest_after_hours = 0.5;
        assert!(PlanterSolver::solve(&config, &runtime, 60).is_err());

        let mut config = basic_config();
        config.nectar_targets = vec![NectarTarget::new(NectarType::Comforting, 0.0)];
        assert!(PlanterSolver::solve(&config, &runtime, 60).is_err());

        let mut config = basic_config();
        config.nectar_targets = vec![NectarTarget::new(NectarType::Comforting, 50.0)
            .with_min_blessing(-1.0)];
        assert!(PlanterSolver::solve(&config, &runtime, 60).is_err());

        let mut config = basic_config();
        config.loot_schedules = vec![LootScheduleCombo {
            id: String::new(),
            ..LootScheduleCombo::default()
        }];
        assert!(PlanterSolver::solve(&config, &runtime, 60).is_err());

        let mut config = basic_config();
        config.loot_schedules = vec![
            LootScheduleCombo {
                id: "dup".to_owned(),
                ..LootScheduleCombo::default()
            },
            LootScheduleCombo {
                id: "dup".to_owned(),
                ..LootScheduleCombo::default()
            },
        ];
        assert!(PlanterSolver::solve(&config, &runtime, 60).is_err());

        let mut config = basic_config();
        config.loot_schedules = vec![LootScheduleCombo {
            id: "bad_load".to_owned(),
            points: vec![LootSchedulePoint {
                load: 1.5,
                weight: 1.0,
            }],
            ..LootScheduleCombo::default()
        }];
        assert!(PlanterSolver::solve(&config, &runtime, 60).is_err());

        let mut config = basic_config();
        config.loot_schedules = vec![LootScheduleCombo {
            id: "bad_weight".to_owned(),
            points: vec![LootSchedulePoint {
                load: 0.5,
                weight: 0.0,
            }],
            ..LootScheduleCombo::default()
        }];
        assert!(PlanterSolver::solve(&config, &runtime, 60).is_err());

        let mut config = basic_config();
        config.loot_schedules = vec![LootScheduleCombo {
            id: "unsorted".to_owned(),
            points: vec![
                LootSchedulePoint {
                    load: 0.8,
                    weight: 0.9,
                },
                LootSchedulePoint {
                    load: 0.2,
                    weight: 0.8,
                },
            ],
            ..LootScheduleCombo::default()
        }];
        assert!(PlanterSolver::solve(&config, &runtime, 60).is_err());

        let mut config = basic_config();
        config.loot_schedules = vec![LootScheduleCombo {
            id: "bad_field".to_owned(),
            field: "nowhere".to_owned(),
            ..LootScheduleCombo::default()
        }];
        assert!(PlanterSolver::solve(&config, &runtime, 60).is_err());
    }

    #[test]
    fn multi_nectar_priority_fills_highest_priority_target_first() {
        let config = PlanterStudioConfig {
            max_planters: 1,
            max_slots_per_nectar_early: 1,
            harvest_min_hours: 1.0,
            harvest_after_hours: 1.0,
            harvest_fully_grown: false,
            nectar_targets: vec![
                NectarTarget::new(NectarType::Refreshing, 100.0).with_priority(1),
                NectarTarget::new(NectarType::Comforting, 10.0).with_priority(10),
            ],
            ..PlanterStudioConfig::default()
        };
        let runtime = PlanterRuntimeState::default();
        let schedule = PlanterSolver::solve(&config, &runtime, 180).unwrap();
        let plants: Vec<_> = schedule.plants().collect();
        assert_eq!(plants.len(), 3);
        // Comforting has target 10, met after the first cycle (30 yield).
        assert_eq!(plants[0].nectar, NectarType::Comforting);
        assert_eq!(plants[0].field, "sunflower");
        // Remaining cycles go to Refreshing (priority 1) after Comforting is met.
        assert_eq!(plants[1].nectar, NectarType::Refreshing);
        assert_eq!(plants[1].field, "blue_flower");
        assert_eq!(plants[2].nectar, NectarType::Refreshing);
        assert!(schedule.predicted_nectar(NectarType::Comforting) >= 10.0);
        assert!(schedule.predicted_nectar(NectarType::Refreshing) > 0.0);
        assert!(plants[0].reason.contains("priority 10"));
    }

    #[test]
    fn multi_slot_assigns_highest_priority_targets_across_slots() {
        let config = PlanterStudioConfig {
            max_planters: 2,
            max_slots_per_nectar_early: 1,
            harvest_min_hours: 2.0,
            harvest_after_hours: 2.0,
            harvest_fully_grown: false,
            nectar_targets: vec![
                NectarTarget::new(NectarType::Comforting, 100.0).with_priority(10),
                NectarTarget::new(NectarType::Motivating, 100.0).with_priority(5),
            ],
            ..PlanterStudioConfig::default()
        };
        let runtime = PlanterRuntimeState::default();
        let schedule = PlanterSolver::solve(&config, &runtime, 120).unwrap();
        let zero_plants: Vec<_> = schedule.plants().filter(|p| p.at_minute == 0).collect();
        assert_eq!(zero_plants.len(), 2);
        let nectars: BTreeSet<NectarType> = zero_plants.iter().map(|p| p.nectar).collect();
        // Early per-nectar cap of 1 forces the second slot onto the next nectar.
        assert_eq!(nectars.len(), 2);
        assert!(nectars.contains(&NectarType::Comforting));
        assert!(nectars.contains(&NectarType::Motivating));
        assert_eq!(schedule.max_slots_used, 2);
    }

    #[test]
    fn early_slot_cap_limits_same_nectar_at_start() {
        let config = PlanterStudioConfig {
            max_planters: 3,
            max_slots_per_nectar_early: 1,
            harvest_min_hours: 1.0,
            harvest_after_hours: 1.0,
            harvest_fully_grown: false,
            nectar_targets: single_target(NectarType::Comforting, 1_000.0, 5),
            ..PlanterStudioConfig::default()
        };
        let runtime = PlanterRuntimeState::default();
        let schedule = PlanterSolver::solve(&config, &runtime, 180).unwrap();
        let plants: Vec<_> = schedule.plants().collect();
        assert_eq!(
            plants.iter().filter(|p| p.at_minute == 0).count(),
            1,
            "early cap allows only one slot to start on the same nectar at t=0"
        );
        // Remaining slots wake up when the early window ends at minute 60,
        // at which point all three slots are free again and restart together.
        assert_eq!(plants.iter().filter(|p| p.at_minute == 60).count(), 3);
        assert_eq!(plants.iter().filter(|p| p.at_minute == 120).count(), 3);
        assert!(plants.iter().all(|p| p.nectar == NectarType::Comforting));
        // Confirm the cap would have allowed three at t=0 without the early cap.
        let mut relaxed = config.clone();
        relaxed.max_slots_per_nectar_early = 3;
        let relaxed_schedule = PlanterSolver::solve(&relaxed, &runtime, 180).unwrap();
        assert_eq!(
            relaxed_schedule
                .plants()
                .filter(|p| p.at_minute == 0)
                .count(),
            3
        );
    }

    #[test]
    fn disabled_fields_and_planters_are_excluded() {
        let mut config = basic_config();
        config.max_planters = 2;
        config.max_slots_per_nectar_early = 1;
        config.disabled_fields = vec!["Blue Flower".to_owned(), "pine".to_owned()];
        config.disabled_planters = vec![PlanterKind::PlanterOfPlenty, PlanterKind::Hydroponic];
        // Disable every field except bamboo to force a known field choice.
        for field in FIELD_IDS {
            if field != "bamboo" {
                config.disabled_fields.push(field.to_owned());
            }
        }
        let runtime = PlanterRuntimeState::default();
        let schedule = PlanterSolver::solve(&config, &runtime, 120).unwrap();
        assert!(!schedule.is_empty());
        assert!(schedule.items.iter().all(|item| item.field == "bamboo"));
        assert!(schedule
            .items
            .iter()
            .all(|item| item.planter != PlanterKind::PlanterOfPlenty
                && item.planter != PlanterKind::Hydroponic));
        assert!(schedule.items_in_field("blue_flower").is_empty());
        assert!(!schedule
            .planter_usage
            .contains_key(&PlanterKind::PlanterOfPlenty));
        assert!(schedule.field_usage.keys().all(|f| f == "bamboo"));
        // Best remaining planter by yield is Petal (22) in bamboo.
        let best_planter = schedule.plants().next().unwrap().planter;
        assert_eq!(best_planter, PlanterKind::Petal);
        // Disabling every field yields an empty schedule.
        let mut none = config.clone();
        none.disabled_fields = FIELD_IDS.iter().map(|f| (*f).to_owned()).collect();
        assert!(PlanterSolver::solve(&none, &runtime, 120).unwrap().is_empty());
    }

    #[test]
    fn disabled_planter_excludes_combo_and_warns() {
        let config = PlanterStudioConfig {
            max_planters: 1,
            max_slots_per_nectar_early: 1,
            harvest_min_hours: 1.0,
            harvest_after_hours: 1.0,
            harvest_fully_grown: false,
            nectar_targets: single_target(NectarType::Satisfying, 100.0, 1),
            disabled_planters: vec![PlanterKind::Candy],
            disabled_fields: vec!["sunflower".to_owned()],
            loot_schedules: vec![LootScheduleCombo {
                id: "sugar_clover".to_owned(),
                planter: PlanterKind::Candy,
                field: "clover".to_owned(),
                duration_minutes: 60.0,
                expected_nectar: 50.0,
                points: vec![LootSchedulePoint {
                    load: 0.0,
                    weight: 1.0,
                }],
            }],
            ..PlanterStudioConfig::default()
        };
        let runtime = PlanterRuntimeState::default();
        let schedule = PlanterSolver::solve(&config, &runtime, 120).unwrap();
        assert!(schedule
            .items
            .iter()
            .all(|item| item.planter != PlanterKind::Candy));
        assert!(schedule.loot_windows.is_empty());
        assert!(schedule
            .warnings
            .iter()
            .any(|w| w.contains("sugar_clover")));
    }

    #[test]
    fn loot_combo_curve_and_horizon_prediction() {
        let combo = LootScheduleCombo {
            id: "test".to_owned(),
            planter: PlanterKind::Candy,
            field: "clover".to_owned(),
            duration_minutes: 120.0,
            expected_nectar: 20.0,
            points: vec![
                LootSchedulePoint {
                    load: 0.0,
                    weight: 1.0,
                },
                LootSchedulePoint {
                    load: 1.0,
                    weight: 1.0,
                },
            ],
        };
        assert_eq!(combo.weight_at_load(0.0), 1.0);
        assert_eq!(combo.weight_at_load(0.5), 1.0);
        assert_eq!(combo.weight_at_load(2.0), 1.0);
        assert!((combo.average_weight() - 1.0).abs() < 1e-5);
        assert!((combo.full_cycle_nectar() - 20.0).abs() < 1e-4);
        assert_eq!(combo.cumulative_nectar_at(0.0), 0.0);
        assert!((combo.cumulative_nectar_at(60.0) - 10.0).abs() < 1e-3);
        assert!((combo.cumulative_nectar_at(120.0) - 20.0).abs() < 1e-3);
        assert!((combo.cumulative_nectar_at(500.0) - 20.0).abs() < 1e-3);

        // A sloped weight curve integrates by trapezoids.
        let sloped = LootScheduleCombo {
            points: vec![
                LootSchedulePoint {
                    load: 0.0,
                    weight: 1.0,
                },
                LootSchedulePoint {
                    load: 1.0,
                    weight: 0.5,
                },
            ],
            ..combo.clone()
        };
        assert!((sloped.average_weight() - 0.75).abs() < 1e-4);
        assert!((sloped.cumulative_nectar_at(60.0) - 20.0 * 0.4375).abs() < 1e-3);
        assert!((sloped.full_cycle_nectar() - 15.0).abs() < 1e-3);

        // Combo with points only in the middle clamps at the ends.
        let middle = LootScheduleCombo {
            points: vec![
                LootSchedulePoint {
                    load: 0.25,
                    weight: 0.8,
                },
                LootSchedulePoint {
                    load: 0.75,
                    weight: 0.4,
                },
            ],
            ..combo.clone()
        };
        assert!((middle.weight_at_load(0.0) - 0.8).abs() < 1e-5);
        assert!((middle.weight_at_load(0.5) - 0.6).abs() < 1e-5);
        assert!((middle.weight_at_load(1.0) - 0.4).abs() < 1e-5);
        assert!((middle.average_weight() - 0.6).abs() < 1e-4);

        // Solver emits plant + loot for the combo and predicts partial horizon yield.
        let config = PlanterStudioConfig {
            max_planters: 1,
            max_slots_per_nectar_early: 1,
            harvest_min_hours: 2.0,
            harvest_after_hours: 2.0,
            harvest_fully_grown: false,
            nectar_targets: single_target(NectarType::Satisfying, 1_000.0, 1),
            loot_schedules: vec![combo.clone()],
            disabled_fields: FIELD_IDS
                .iter()
                .copied()
                .filter(|f| *f != "clover")
                .map(str::to_owned)
                .collect(),
            disabled_planters: PlanterKind::ALL
                .iter()
                .copied()
                .filter(|p| *p != PlanterKind::Candy)
                .collect(),
            ..PlanterStudioConfig::default()
        };
        let runtime = PlanterRuntimeState::default();
        let short = PlanterSolver::solve(&config, &runtime, 60).unwrap();
        // Regular cycles take 2h; combo takes 2h, so nothing fits a 1h horizon.
        assert!(short.items.is_empty());
        let prediction = short.loot_prediction("test").unwrap();
        assert_eq!(prediction.horizon_minutes, 60);
        assert!((prediction.load_at_horizon - 0.5).abs() < 1e-5);
        assert!((prediction.cumulative_nectar - 10.0).abs() < 1e-3);
        assert!((prediction.full_cycle_nectar - 20.0).abs() < 1e-3);

        let full = PlanterSolver::solve(&config, &runtime, 120).unwrap();
        let plants: Vec<_> = full.plants().collect();
        assert_eq!(plants.len(), 1);
        assert_eq!(plants[0].at_minute, 0);
        assert_eq!(plants[0].planter, PlanterKind::Candy);
        assert_eq!(plants[0].field, "clover");
        assert_eq!(plants[0].combo_id.as_deref(), Some("test"));
        assert_eq!(plants[0].nectar, NectarType::Satisfying);
        let loot: Vec<_> = full.harvests().collect();
        assert_eq!(loot.len(), 1);
        assert_eq!(loot[0].action, PlanterScheduleAction::Loot);
        assert_eq!(loot[0].at_minute, 120);
        assert_eq!(loot[0].combo_id.as_deref(), Some("test"));
        assert!((loot[0].expected_gain - 20.0).abs() < 1e-3);
        let prediction = full.loot_prediction("test").unwrap();
        assert_eq!(prediction.horizon_minutes, 120);
        assert!((prediction.cumulative_nectar - 20.0).abs() < 1e-3);
        assert!((full.predicted_nectar(NectarType::Satisfying) - 20.0).abs() < 1e-3);
    }

    #[test]
    fn loot_combo_takes_precedence_over_regular_pair() {
        let config = PlanterStudioConfig {
            max_planters: 1,
            max_slots_per_nectar_early: 1,
            harvest_min_hours: 1.0,
            harvest_after_hours: 1.0,
            harvest_fully_grown: false,
            nectar_targets: single_target(NectarType::Comforting, 1_000.0, 1),
            loot_schedules: vec![LootScheduleCombo {
                id: "sunflower_paper".to_owned(),
                planter: PlanterKind::Paper,
                field: "sunflower".to_owned(),
                duration_minutes: 45.0,
                expected_nectar: 9.0,
                points: vec![LootSchedulePoint {
                    load: 0.0,
                    weight: 1.0,
                }],
            }],
            disabled_fields: FIELD_IDS
                .iter()
                .copied()
                .filter(|f| *f != "sunflower")
                .map(str::to_owned)
                .collect(),
            disabled_planters: PlanterKind::ALL
                .iter()
                .copied()
                .filter(|p| *p != PlanterKind::Paper)
                .collect(),
            ..PlanterStudioConfig::default()
        };
        let runtime = PlanterRuntimeState::default();
        let schedule = PlanterSolver::solve(&config, &runtime, 135).unwrap();
        let plants: Vec<_> = schedule.plants().collect();
        // 135 / 45 = 3 combo cycles; regular sunflower/paper pair is replaced by the combo.
        assert_eq!(plants.len(), 3);
        assert!(plants
            .iter()
            .all(|p| p.combo_id.as_deref() == Some("sunflower_paper")));
        assert_eq!(
            plants.iter().map(|p| p.at_minute).collect::<Vec<_>>(),
            vec![0, 45, 90]
        );
        assert_eq!(
            schedule
                .harvests()
                .map(|i| (i.at_minute, i.action))
                .collect::<Vec<_>>(),
            vec![
                (45, PlanterScheduleAction::Loot),
                (90, PlanterScheduleAction::Loot),
                (135, PlanterScheduleAction::Loot),
            ]
        );
    }

    #[test]
    fn runtime_inventory_limits_concurrent_planters_and_backoff_delays_start() {
        // Inventory limits: only one Paper planter available, all other kinds excluded.
        let config = PlanterStudioConfig {
            max_planters: 2,
            max_slots_per_nectar_early: 2,
            harvest_min_hours: 1.0,
            harvest_after_hours: 1.0,
            harvest_fully_grown: false,
            nectar_targets: single_target(NectarType::Refreshing, 1_000.0, 1),
            disabled_planters: PlanterKind::ALL
                .iter()
                .copied()
                .filter(|p| *p != PlanterKind::Paper)
                .collect(),
            ..PlanterStudioConfig::default()
        };
        let mut runtime = PlanterRuntimeState::default();
        runtime.inventory.insert(PlanterKind::Paper, 1);
        let schedule = PlanterSolver::solve(&config, &runtime, 120).unwrap();
        let plants: Vec<_> = schedule.plants().collect();
        // Only one Paper can be active at a time: starts at 0 and 60.
        assert_eq!(
            plants.iter().map(|p| p.at_minute).collect::<Vec<_>>(),
            vec![0, 60]
        );
        assert!(plants.iter().all(|p| p.planter == PlanterKind::Paper));
        // Zero inventory for a planter excludes it entirely.
        runtime.inventory.insert(PlanterKind::Paper, 0);
        assert!(PlanterSolver::solve(&config, &runtime, 120)
            .unwrap()
            .is_empty());

        // Backoff delays a constrained planter/field pair.
        let mut config = basic_config();
        config.disabled_fields = FIELD_IDS
            .iter()
            .copied()
            .filter(|f| *f != "blue_flower")
            .map(str::to_owned)
            .collect();
        config.disabled_planters = PlanterKind::ALL
            .iter()
            .copied()
            .filter(|p| *p != PlanterKind::PlanterOfPlenty)
            .collect();
        let mut runtime = PlanterRuntimeState::default();
        runtime
            .backoff_until
            .insert("planter_of_plenty/blue_flower".to_owned(), 60.0);
        let schedule = PlanterSolver::solve(&config, &runtime, 240).unwrap();
        let plants: Vec<_> = schedule.plants().collect();
        assert_eq!(
            plants.iter().map(|p| p.at_minute).collect::<Vec<_>>(),
            vec![60, 120, 180]
        );
        // Cycle record backoff works the same way.
        let mut runtime2 = PlanterRuntimeState::default();
        runtime2.cycles.push(PlanterCycle {
            combo_id: "planter_of_plenty/blue_flower".to_owned(),
            chain_index: 0,
            next_eligible_minute: 30.0,
            in_flight_cycle: false,
            chain_reset_at_minute: 0.0,
        });
        let schedule2 = PlanterSolver::solve(&config, &runtime2, 120).unwrap();
        let first_plant = schedule2.plants().next().unwrap();
        assert_eq!(first_plant.at_minute, 30);
    }

    #[test]
    fn existing_plants_generate_harvest_events_and_occupy_slots() {
        let mut config = basic_config();
        config.harvest_min_hours = 1.0;
        config.harvest_after_hours = 2.0;
        config.harvest_fully_grown = true;
        let runtime = PlanterRuntimeState {
            now_minute: 40.0,
            plants: vec![
                PlanterPlant {
                    uid: "old-1".to_owned(),
                    planter: PlanterKind::Paper,
                    field: "sunflower".to_owned(),
                    // Paper grows 0.5h / 1.2 = 25m, clamped up to min 60m -> ready at 60.
                    placed_minute: 0.0,
                    seq: 4,
                    loot: false,
                    ..PlanterPlant::default()
                },
                PlanterPlant {
                    uid: "done-1".to_owned(),
                    planter: PlanterKind::Paper,
                    field: "sunflower".to_owned(),
                    harvested: true,
                    ..PlanterPlant::default()
                },
                PlanterPlant {
                    uid: "loot-1".to_owned(),
                    planter: PlanterKind::Candy,
                    field: "clover".to_owned(),
                    loot: true,
                    // Candy grows 1.5h / 1.1 = 81.818m -> ready at 101.818 abs.
                    placed_minute: 20.0,
                    seq: 1,
                    ..PlanterPlant::default()
                },
            ],
            ..PlanterRuntimeState::default()
        };
        let short = PlanterSolver::solve(&config, &runtime, 60).unwrap();
        let old_harvest = short
            .items
            .iter()
            .find(|item| item.reason.contains("old-1"))
            .unwrap();
        assert_eq!(old_harvest.action, PlanterScheduleAction::Harvest);
        assert_eq!(old_harvest.at_minute, 20);
        assert_eq!(old_harvest.planter, PlanterKind::Paper);
        assert_eq!(old_harvest.field, "sunflower");
        assert_eq!(old_harvest.cycle_index, 4);
        assert!(old_harvest.expected_gain > 0.0);
        // Harvested plant is ignored; loot plant beyond horizon is not emitted.
        assert!(!short.items.iter().any(|i| i.reason.contains("done-1")));
        assert!(!short.items.iter().any(|i| i.reason.contains("loot-1")));
        // No new cycle fits the remaining 40 minutes of a 60-minute horizon.
        assert_eq!(short.plants().count(), 0);

        // Longer horizon: the freed slot restarts at minute 20 and the residual
        // loot plant becomes a Loot event at its ready minute.
        let long = PlanterSolver::solve(&config, &runtime, 120).unwrap();
        let new_plant = long.plants().next().unwrap();
        assert_eq!(new_plant.at_minute, 20);
        let loot = long
            .items
            .iter()
            .find(|item| item.reason.contains("loot-1"))
            .unwrap();
        assert_eq!(loot.action, PlanterScheduleAction::Loot);
        assert_eq!(
            loot.at_minute,
            minute_of(20.0 + (1.5 * 60.0 / 1.1) - 40.0)
        );
    }

    #[test]
    fn harvest_automatically_false_plans_only_one_round() {
        let mut config = basic_config();
        config.harvest_automatically = false;
        let runtime = PlanterRuntimeState::default();
        let schedule = PlanterSolver::solve(&config, &runtime, 240).unwrap();
        assert_eq!(schedule.plants().count(), 1);
        assert_eq!(schedule.harvests().count(), 1);
        assert_eq!(schedule.plants().next().unwrap().at_minute, 0);
        assert!(schedule
            .notes
            .iter()
            .any(|note| note.contains("harvest_automatically is false")));
    }

    #[test]
    fn reconcile_inventory_reports_differences_and_updates_runtime() {
        let mut runtime = PlanterRuntimeState::default();
        runtime.inventory.insert(PlanterKind::Candy, 2);
        runtime.inventory.insert(PlanterKind::Paper, 1);
        let mut detected = BTreeMap::new();
        detected.insert(PlanterKind::Candy, 1);
        detected.insert(PlanterKind::Paper, 1);
        detected.insert(PlanterKind::Hydroponic, 1);

        let diff = reconcile_inventory(&mut runtime, &detected);
        assert!(diff.changed);
        assert!(diff.has_differences());
        assert_eq!(diff.matched.get(&PlanterKind::Candy), Some(&1));
        assert_eq!(diff.matched.get(&PlanterKind::Paper), Some(&1));
        assert_eq!(diff.missing.get(&PlanterKind::Candy), Some(&1));
        assert!(!diff.missing.contains_key(&PlanterKind::Paper));
        assert_eq!(diff.extra.get(&PlanterKind::Hydroponic), Some(&1));
        assert_eq!(runtime.inventory, detected);

        // Repeating with the same detection yields no differences.
        let again = PlanterSolver::reconcile_inventory(&mut runtime, &detected);
        assert!(!again.changed);
        assert!(!again.has_differences());
        assert!(again.missing.is_empty());
        assert!(again.extra.is_empty());
        assert_eq!(again.matched.get(&PlanterKind::Hydroponic), Some(&1));

        // Detecting an empty inventory marks everything missing.
        let empty = BTreeMap::new();
        let cleared = reconcile_inventory(&mut runtime, &empty);
        assert!(cleared.changed);
        assert_eq!(cleared.missing.values().sum::<u32>(), 3);
        assert!(runtime.inventory.is_empty());
    }
}
