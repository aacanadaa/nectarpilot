use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The player's hive color. Used by movement profiles to pick target weights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HiveColor {
    #[default]
    Blue,
    Red,
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn distance_to(&self, other: &Point) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BoundingBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl BoundingBox {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn center(&self) -> Point {
        Point::new(self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    pub fn area(&self) -> f32 {
        (self.width.max(0.0)) * (self.height.max(0.0))
    }
}

/// Broad semantic category attached to a vision detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenKind {
    Pollen,
    Nectar,
    Honey,
    Special,
    Hazard,
    Unknown,
}

/// One detected object on the current screen frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Detection {
    pub class_id: String,
    pub label: String,
    pub kind: TokenKind,
    pub confidence: f32,
    pub bbox: BoundingBox,
    pub centroid: Point,
    pub area_px: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveBuff {
    pub name: String,
    pub multiplier: f32,
    pub remaining_seconds: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GatherState {
    pub field: String,
    pub hive: Option<HiveColor>,
    pub backpack_percent: f32,
    pub buffs: Vec<ActiveBuff>,
    pub active_target: Option<String>,
}

impl Default for GatherState {
    fn default() -> Self {
        Self {
            field: String::new(),
            hive: Some(HiveColor::Blue),
            backpack_percent: 0.0,
            buffs: Vec::new(),
            active_target: None,
        }
    }
}

/// Tunable weights for target selection. Profiles are data: users can add
/// their own YAML profiles without changing code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MovementProfile {
    pub name: String,
    pub hive: HiveColor,
    pub base_weights: BTreeMap<String, f32>,
    pub class_multipliers: BTreeMap<String, f32>,
    pub target_classes: BTreeSet<String>,
    pub high_value_classes: BTreeSet<String>,
    pub distance_penalty_per_100px: f32,
    pub min_score: f32,
    pub max_target_distance_px: f32,
    pub special_urgency_bonus: f32,
}

fn weight_map(items: &[(&str, f32)]) -> BTreeMap<String, f32> {
    items.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect()
}

fn class_set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

impl MovementProfile {
    /// Build a default profile for a hive color and mode.
    ///
    /// Modes are deliberately simple in the scaffold:
    /// - `balanced`: default weights and distance penalty
    /// - `eco`: cheaper movement, lower special-token bonus
    /// - `ultra`: higher value on special/high-value tokens, stricter distance limit
    pub fn for_mode(hive: HiveColor, mode: &str) -> Self {
        let base = weight_map(&[
            ("pollen", 1.0),
            ("nectar", 1.4),
            ("honey", 1.3),
            ("precise_mark", 3.0),
            ("duped_token", 2.8),
            ("flame", 2.6),
            ("rare", 3.5),
        ]);
        let targets = class_set(&[
            "pollen",
            "nectar",
            "honey",
            "precise_mark",
            "duped_token",
            "flame",
            "rare",
        ]);
        let high_value = class_set(&["precise_mark", "duped_token", "flame", "rare"]);

        match mode {
            "eco" => Self {
                name: format!("{hive:?} Eco (default)").to_lowercase(),
                hive,
                base_weights: base,
                class_multipliers: weight_map(&[
                    ("pollen", 1.1),
                    ("nectar", 1.2),
                    ("honey", 1.0),
                    ("precise_mark", 0.6),
                    ("duped_token", 0.7),
                    ("flame", 0.7),
                    ("rare", 0.8),
                ]),
                target_classes: targets,
                high_value_classes: high_value,
                distance_penalty_per_100px: 0.20,
                min_score: 0.30,
                max_target_distance_px: 1200.0,
                special_urgency_bonus: 0.45,
            },
            "ultra" => Self {
                name: format!("{hive:?} Ultra (default)").to_lowercase(),
                hive,
                base_weights: base,
                class_multipliers: weight_map(&[
                    ("pollen", 1.2),
                    ("nectar", 1.3),
                    ("honey", 1.3),
                    ("precise_mark", 1.2),
                    ("duped_token", 1.2),
                    ("flame", 1.2),
                    ("rare", 1.5),
                ]),
                target_classes: targets,
                high_value_classes: high_value,
                distance_penalty_per_100px: 0.50,
                min_score: 0.40,
                max_target_distance_px: 700.0,
                special_urgency_bonus: 1.1,
            },
            _ => Self {
                name: format!("{hive:?} Balanced (default)").to_lowercase(),
                hive,
                base_weights: base,
                class_multipliers: weight_map(&[
                    ("pollen", 1.0),
                    ("nectar", 1.0),
                    ("honey", 1.0),
                    ("precise_mark", 1.0),
                    ("duped_token", 1.0),
                    ("flame", 1.0),
                    ("rare", 1.0),
                ]),
                target_classes: targets,
                high_value_classes: high_value,
                distance_penalty_per_100px: 0.35,
                min_score: 0.35,
                max_target_distance_px: 900.0,
                special_urgency_bonus: 0.75,
            },
        }
    }

    pub fn balanced(hive: HiveColor) -> Self {
        Self::for_mode(hive, "balanced")
    }
}
