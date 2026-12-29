//! Quest scanning, skip lists, and turn-in state machine (Wave 2).
//!
//! Clean-room quest automation primitives:
//!
//! * [`BearGiver`] enumerates the eight quest givers.
//! * [`QuestOcrParser`] fuzzy-matches OCR'd quest text lines against
//!   [`QuestTemplate`] entries and groups objective lines underneath each
//!   matched quest title.
//! * [`ScrollCalibration`] and [`ScrollThumbTracker`] model the quest scroll
//!   track box and detect a stuck scroll thumb (calibration is invalidated
//!   after repeated stuck observations so the controller re-calibrates).
//! * [`QuestController`] applies per-giver enable flags and `skip_quests`
//!   lists, honours the gumdrop usage option, orders the queue by priority
//!   and interrupt flag, and emits typed [`QuestAction`] values.
//!
//! The module is self-contained: it does not depend on any sibling engine
//! module so it can be wired into the master state machine in Wave 3.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

/// Default lifetime of a scroll calibration before the controller requests a
/// fresh [`QuestAction::CalibrateScroll`].
pub const DEFAULT_CALIBRATION_TTL_MS: i64 = 6 * 60 * 60 * 1_000;
/// Default number of consecutive stuck observations that invalidates a
/// calibration.
pub const DEFAULT_SCROLL_STUCK_STEPS: u32 = 3;
/// Default fuzzy similarity threshold used to match OCR lines to templates.
pub const DEFAULT_FUZZY_THRESHOLD: f32 = 0.74;
/// Default tolerance (in pixels) for considering the scroll thumb "moved".
pub const DEFAULT_THUMB_TOLERANCE_PX: f32 = 2.0;
/// Default number of quest rows visible in the quest log viewport.
pub const DEFAULT_VISIBLE_ROWS: usize = 4;

/// Canonical field identifiers shared with `nectarpilot-core` planters.
pub const KNOWN_FIELDS: [&str; 15] = [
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

/// Quest givers that can hand out quests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BearGiver {
    PolarBear,
    BlackBear,
    BrownBear,
    MotherBear,
    PandaBear,
    SpiritBear,
    RileyBee,
    BuckoBee,
}

impl BearGiver {
    /// Every giver in canonical queue order.
    pub const ALL: [BearGiver; 8] = [
        BearGiver::PolarBear,
        BearGiver::BlackBear,
        BearGiver::BrownBear,
        BearGiver::MotherBear,
        BearGiver::PandaBear,
        BearGiver::SpiritBear,
        BearGiver::RileyBee,
        BearGiver::BuckoBee,
    ];

    /// All givers in canonical order.
    pub fn all() -> &'static [BearGiver] {
        &Self::ALL
    }

    /// Stable snake_case configuration key (matches `QuestBearsConfig`).
    pub const fn key(self) -> &'static str {
        match self {
            BearGiver::PolarBear => "polar_bear",
            BearGiver::BlackBear => "black_bear",
            BearGiver::BrownBear => "brown_bear",
            BearGiver::MotherBear => "mother_bear",
            BearGiver::PandaBear => "panda_bear",
            BearGiver::SpiritBear => "spirit_bear",
            BearGiver::RileyBee => "riley_bee",
            BearGiver::BuckoBee => "bucko_bee",
        }
    }

    /// Human readable name for UI/log output.
    pub const fn display_name(self) -> &'static str {
        match self {
            BearGiver::PolarBear => "Polar Bear",
            BearGiver::BlackBear => "Black Bear",
            BearGiver::BrownBear => "Brown Bear",
            BearGiver::MotherBear => "Mother Bear",
            BearGiver::PandaBear => "Panda Bear",
            BearGiver::SpiritBear => "Spirit Bear",
            BearGiver::RileyBee => "Riley Bee",
            BearGiver::BuckoBee => "Bucko Bee",
        }
    }

    /// Zero-based canonical queue position.
    pub const fn ordinal(self) -> usize {
        match self {
            BearGiver::PolarBear => 0,
            BearGiver::BlackBear => 1,
            BearGiver::BrownBear => 2,
            BearGiver::MotherBear => 3,
            BearGiver::PandaBear => 4,
            BearGiver::SpiritBear => 5,
            BearGiver::RileyBee => 6,
            BearGiver::BuckoBee => 7,
        }
    }

    /// Parse a configuration key, display name, or OCR label into a giver.
    pub fn from_key(raw: &str) -> Option<Self> {
        let normalized = raw
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect::<String>();
        let collapsed = collapse_underscores(&normalized);
        match collapsed.as_str() {
            "polar_bear" | "polar" | "onett" => Some(BearGiver::PolarBear),
            "black_bear" | "black" => Some(BearGiver::BlackBear),
            "brown_bear" | "brown" => Some(BearGiver::BrownBear),
            "mother_bear" | "mother" => Some(BearGiver::MotherBear),
            "panda_bear" | "panda" => Some(BearGiver::PandaBear),
            "spirit_bear" | "spirit" => Some(BearGiver::SpiritBear),
            "riley_bee" | "riley" => Some(BearGiver::RileyBee),
            "bucko_bee" | "bucko" => Some(BearGiver::BuckoBee),
            _ => None,
        }
    }
}

fn collapse_underscores(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_underscore = false;
    for ch in raw.chars() {
        if ch == '_' {
            if !last_underscore && !out.is_empty() {
                out.push('_');
            }
            last_underscore = true;
        } else {
            out.push(ch);
            last_underscore = false;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

/// Broad classification of the work a quest objective requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestWorkKind {
    Pollen,
    Tokens,
    Nectar,
    Bugs,
    Boss,
    FeedBees,
    UseGumdrops,
    HatchEgg,
    GoTo,
    Other,
}

impl QuestWorkKind {
    /// Stable snake_case label.
    pub const fn key(self) -> &'static str {
        match self {
            QuestWorkKind::Pollen => "pollen",
            QuestWorkKind::Tokens => "tokens",
            QuestWorkKind::Nectar => "nectar",
            QuestWorkKind::Bugs => "bugs",
            QuestWorkKind::Boss => "boss",
            QuestWorkKind::FeedBees => "feed_bees",
            QuestWorkKind::UseGumdrops => "use_gumdrops",
            QuestWorkKind::HatchEgg => "hatch_egg",
            QuestWorkKind::GoTo => "go_to",
            QuestWorkKind::Other => "other",
        }
    }

    /// Classify free-form objective text via keyword heuristics.
    pub fn from_text(text: &str) -> Self {
        let lower = text.to_ascii_lowercase();
        if lower.contains("gumdrop") {
            QuestWorkKind::UseGumdrops
        } else if lower.contains("nectar") {
            QuestWorkKind::Nectar
        } else if lower.contains("egg") {
            QuestWorkKind::HatchEgg
        } else if lower.contains("feed") {
            QuestWorkKind::FeedBees
        } else if lower.contains("defeat")
            || lower.contains("kill")
            || lower.contains("bug")
            || lower.contains("ladybug")
            || lower.contains("rhino beetle")
            || lower.contains("mantis")
            || lower.contains("scorpion")
            || lower.contains("werewolf")
            || lower.contains("spider")
        {
            QuestWorkKind::Bugs
        } else if lower.contains("boss")
            || lower.contains("stump snail")
            || lower.contains("mondo chick")
            || lower.contains("commando chick")
            || lower.contains("ant ")
        {
            QuestWorkKind::Boss
        } else if lower.contains("token") {
            QuestWorkKind::Tokens
        } else if lower.contains("pollen") {
            QuestWorkKind::Pollen
        } else if lower.contains("go to")
            || lower.contains("visit")
            || lower.contains("talk to")
            || lower.contains("find ")
        {
            QuestWorkKind::GoTo
        } else {
            QuestWorkKind::Other
        }
    }
}

/// Queue ordering policy for the quest controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum QuestPriority {
    /// Oldest ingested quest first (FIFO).
    Low,
    /// Canonical giver order, then ingestion order.
    #[default]
    Normal,
    /// Closest-to-complete quest first.
    High,
}

impl QuestPriority {
    /// Parse a config string (`low` / `normal` / `high`).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" => Some(QuestPriority::Low),
            "normal" => Some(QuestPriority::Normal),
            "high" => Some(QuestPriority::High),
            _ => None,
        }
    }

    /// Stable label.
    pub const fn key(self) -> &'static str {
        match self {
            QuestPriority::Low => "low",
            QuestPriority::Normal => "normal",
            QuestPriority::High => "high",
        }
    }
}

/// One concrete objective line of a quest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestObjective {
    /// Raw objective text as shown in the quest log.
    pub text: String,
    /// Current progress value.
    pub current: u32,
    /// Target value (0 when unknown).
    pub target: u32,
    /// Canonical field identifier the objective calls out, if any.
    pub field: Option<String>,
    /// Work classification.
    pub kind: QuestWorkKind,
}

impl QuestObjective {
    /// Build an objective with default progress (0 / target).
    pub fn new(text: impl Into<String>, kind: QuestWorkKind, target: u32) -> Self {
        Self {
            text: text.into(),
            current: 0,
            target,
            field: None,
            kind,
        }
    }

    /// Parse an OCR objective line into a typed objective.
    pub fn parse(text: &str) -> Self {
        let trimmed = text.trim();
        let field = extract_field(trimmed);
        let kind = QuestWorkKind::from_text(trimmed);
        let (current, target) = parse_progress(trimmed);
        Self {
            text: trimmed.to_owned(),
            current,
            target,
            field,
            kind,
        }
    }

    /// Whether this objective has reached its target.
    pub fn is_complete(&self) -> bool {
        self.target > 0 && self.current >= self.target
    }

    /// Progress fraction in `[0.0, 1.0]`.
    pub fn fraction(&self) -> f32 {
        if self.target == 0 {
            0.0
        } else {
            (self.current as f32 / self.target as f32).clamp(0.0, 1.0)
        }
    }
}

/// A parsed quest with its objectives and completion summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestRecord {
    /// Stable identifier (e.g. `polar_bear/polar_pollen_drive`).
    pub id: String,
    /// Giver that owns the quest.
    pub giver: BearGiver,
    /// Display title.
    pub title: String,
    /// Objective list in log order.
    pub objectives: Vec<QuestObjective>,
    /// Mean objective progress in `[0.0, 1.0]`.
    pub progress_ratio: f32,
    /// True when every objective is complete.
    pub complete: bool,
    /// True when the controller skipped this quest (skip list, disabled
    /// gumdrops, or manually marked).
    pub skipped: bool,
}

impl QuestRecord {
    /// Construct a record and compute progress / completion fields.
    pub fn new(
        id: impl Into<String>,
        giver: BearGiver,
        title: impl Into<String>,
        objectives: Vec<QuestObjective>,
    ) -> Self {
        let mut record = Self {
            id: id.into(),
            giver,
            title: title.into(),
            objectives,
            progress_ratio: 0.0,
            complete: false,
            skipped: false,
        };
        record.recompute_progress();
        record
    }

    /// Recompute [`Self::progress_ratio`] and [`Self::complete`].
    pub fn recompute_progress(&mut self) {
        if self.objectives.is_empty() {
            self.progress_ratio = 0.0;
            self.complete = false;
            return;
        }
        let total: f32 = self.objectives.iter().map(QuestObjective::fraction).sum();
        self.progress_ratio = (total / self.objectives.len() as f32).clamp(0.0, 1.0);
        self.complete = self.objectives.iter().all(QuestObjective::is_complete);
        if self.complete {
            self.progress_ratio = 1.0;
        }
    }

    /// First objective that is not yet complete.
    pub fn current_objective(&self) -> Option<&QuestObjective> {
        self.objectives.iter().find(|o| !o.is_complete())
    }

    /// True when any objective requires using gumdrops.
    pub fn requires_gumdrops(&self) -> bool {
        self.objectives
            .iter()
            .any(|o| o.kind == QuestWorkKind::UseGumdrops)
    }
}

/// Template describing a known quest title and its default objective.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestTemplate {
    /// Machine id (slug, unique per template).
    pub id: String,
    /// Giver that offers the quest.
    pub giver: BearGiver,
    /// Display title used for fuzzy OCR matching.
    pub title: String,
    /// Default work classification when no objective line is readable.
    pub kind: QuestWorkKind,
    /// Default field when no objective line is readable.
    pub field: Option<String>,
}

impl QuestTemplate {
    /// Construct a template.
    pub fn new(
        id: impl Into<String>,
        giver: BearGiver,
        title: impl Into<String>,
        kind: QuestWorkKind,
        field: Option<&str>,
    ) -> Self {
        Self {
            id: id.into(),
            giver,
            title: title.into(),
            kind,
            field: field.map(str::to_owned),
        }
    }
}

/// Clean-room built-in quest templates (generic functional titles).
pub fn builtin_quest_templates() -> Vec<QuestTemplate> {
    use BearGiver::*;
    use QuestWorkKind::*;
    vec![
        QuestTemplate::new(
            "polar_pollen_drive",
            PolarBear,
            "Polar Pollen Drive",
            Pollen,
            None,
        ),
        QuestTemplate::new(
            "frozen_nectar_run",
            PolarBear,
            "Frozen Nectar Run",
            Nectar,
            None,
        ),
        QuestTemplate::new("icy_bug_hunt", PolarBear, "Icy Bug Hunt", Bugs, None),
        QuestTemplate::new(
            "polar_token_trek",
            PolarBear,
            "Polar Token Trek",
            Tokens,
            None,
        ),
        QuestTemplate::new(
            "midnight_pollen_sweep",
            BlackBear,
            "Midnight Pollen Sweep",
            Pollen,
            None,
        ),
        QuestTemplate::new(
            "black_bear_token_test",
            BlackBear,
            "Black Bear Token Test",
            Tokens,
            None,
        ),
        QuestTemplate::new(
            "shadow_bug_patrol",
            BlackBear,
            "Shadow Bug Patrol",
            Bugs,
            None,
        ),
        QuestTemplate::new(
            "feeding_the_black_bear",
            BlackBear,
            "Feeding the Black Bear",
            FeedBees,
            None,
        ),
        QuestTemplate::new(
            "brown_bear_pollen_pile",
            BrownBear,
            "Brown Bear Pollen Pile",
            Pollen,
            None,
        ),
        QuestTemplate::new(
            "brown_bear_feed_bag",
            BrownBear,
            "Brown Bear Feed Bag",
            FeedBees,
            None,
        ),
        QuestTemplate::new(
            "brown_bear_nectar_cup",
            BrownBear,
            "Brown Bear Nectar Cup",
            Nectar,
            None,
        ),
        QuestTemplate::new(
            "brown_bear_gumdrop_game",
            BrownBear,
            "Brown Bear Gumdrop Game",
            UseGumdrops,
            None,
        ),
        QuestTemplate::new(
            "mother_bear_comfort",
            MotherBear,
            "Mother Bear Comfort",
            Nectar,
            None,
        ),
        QuestTemplate::new(
            "mother_bear_pollen_basket",
            MotherBear,
            "Mother Bear Pollen Basket",
            Pollen,
            None,
        ),
        QuestTemplate::new(
            "mother_bear_token_jar",
            MotherBear,
            "Mother Bear Token Jar",
            Tokens,
            None,
        ),
        QuestTemplate::new(
            "panda_bamboo_snack",
            PandaBear,
            "Panda Bamboo Snack",
            Pollen,
            Some("bamboo"),
        ),
        QuestTemplate::new(
            "panda_nectar_treat",
            PandaBear,
            "Panda Nectar Treat",
            Nectar,
            None,
        ),
        QuestTemplate::new(
            "panda_token_tumble",
            PandaBear,
            "Panda Token Tumble",
            Tokens,
            None,
        ),
        QuestTemplate::new(
            "panda_egg_roll",
            PandaBear,
            "Panda Egg Roll",
            HatchEgg,
            None,
        ),
        QuestTemplate::new(
            "spirit_bear_offering",
            SpiritBear,
            "Spirit Bear Offering",
            Pollen,
            None,
        ),
        QuestTemplate::new(
            "spirit_bear_nectar_blessing",
            SpiritBear,
            "Spirit Bear Nectar Blessing",
            Nectar,
            None,
        ),
        QuestTemplate::new(
            "spirit_bear_bug_trial",
            SpiritBear,
            "Spirit Bear Bug Trial",
            Bugs,
            None,
        ),
        QuestTemplate::new(
            "riley_red_booster",
            RileyBee,
            "Riley Red Booster",
            Other,
            None,
        ),
        QuestTemplate::new(
            "riley_token_dance",
            RileyBee,
            "Riley Token Dance",
            Tokens,
            None,
        ),
        QuestTemplate::new(
            "riley_pollen_party",
            RileyBee,
            "Riley Pollen Party",
            Pollen,
            None,
        ),
        QuestTemplate::new(
            "bucko_blue_booster",
            BuckoBee,
            "Bucko Blue Booster",
            Other,
            None,
        ),
        QuestTemplate::new(
            "bucko_token_dive",
            BuckoBee,
            "Bucko Token Dive",
            Tokens,
            None,
        ),
        QuestTemplate::new(
            "bucko_pollen_splash",
            BuckoBee,
            "Bucko Pollen Splash",
            Pollen,
            None,
        ),
    ]
}

/// Normalize free text into lowercase alphanumeric tokens joined by single
/// spaces. Used for fuzzy title matching.
pub fn normalize_text(input: &str) -> String {
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in input.chars() {
        if ch.is_alphanumeric() {
            current.push(ch.to_ascii_lowercase());
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens.join(" ")
}

/// Character-level Levenshtein distance.
pub fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    if a_chars.is_empty() {
        return b_chars.len();
    }
    if b_chars.is_empty() {
        return a_chars.len();
    }
    let mut previous: Vec<usize> = (0..=b_chars.len()).collect();
    let mut current = vec![0usize; b_chars.len() + 1];
    for (i, ca) in a_chars.iter().enumerate() {
        current[0] = i + 1;
        for (j, cb) in b_chars.iter().enumerate() {
            let cost = usize::from(ca != cb);
            let substitution = previous[j] + cost;
            let insertion = current[j] + 1;
            let deletion = previous[j + 1] + 1;
            current[j + 1] = substitution.min(insertion).min(deletion);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b_chars.len()]
}

/// Fuzzy similarity in `[0.0, 1.0]` after text normalization.
pub fn similarity(a: &str, b: &str) -> f32 {
    let na = normalize_text(a);
    let nb = normalize_text(b);
    if na.is_empty() && nb.is_empty() {
        return 1.0;
    }
    let max_len = na.chars().count().max(nb.chars().count());
    if max_len == 0 {
        return 1.0;
    }
    let distance = levenshtein_distance(&na, &nb);
    (1.0 - distance as f32 / max_len as f32).clamp(0.0, 1.0)
}

/// Normalize a field name to its canonical snake_case id when recognized.
pub fn canonical_field(raw: &str) -> Option<String> {
    let normalized = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect::<String>();
    let field = match normalized.as_str() {
        "bamboo" => "bamboo",
        "cactus" => "cactus",
        "clover" => "clover",
        "coconut" => "coconut",
        "dandelion" => "dandelion",
        "pepper" => "pepper",
        "pineapple" => "pineapple",
        "pinetree" | "pine" => "pine_tree",
        "pumpkin" => "pumpkin",
        "rose" => "rose",
        "spider" => "spider",
        "stump" => "stump",
        "sunflower" => "sunflower",
        "blueflower" => "blue_flower",
        "mountaintop" | "mountain" => "mountain_top",
        _ => return None,
    };
    Some(field.to_owned())
}

/// Extract the first canonical field name mentioned in `text`.
pub fn extract_field(text: &str) -> Option<String> {
    let normalized = normalize_text(text);
    if normalized.is_empty() {
        return None;
    }
    // Longest phrases first so "blue flower" wins over "flower".
    let aliases: [(&str, &str); 19] = [
        ("mountain top", "mountain_top"),
        ("mountaintop", "mountain_top"),
        ("pine tree", "pine_tree"),
        ("pinetree", "pine_tree"),
        ("blue flower", "blue_flower"),
        ("blueflower", "blue_flower"),
        ("sunflower", "sunflower"),
        ("dandelion", "dandelion"),
        ("pineapple", "pineapple"),
        ("pumpkin", "pumpkin"),
        ("strawberry", "strawberry"),
        ("coconut", "coconut"),
        ("bamboo", "bamboo"),
        ("cactus", "cactus"),
        ("clover", "clover"),
        ("pepper", "pepper"),
        ("spider", "spider"),
        ("stump", "stump"),
        ("rose", "rose"),
    ];
    let padded = format!(" {normalized} ");
    for (alias, canonical) in aliases {
        if padded.contains(&format!(" {alias} ")) {
            // "strawberry" is not one of the 15 canonical fields.
            if canonical == "strawberry" {
                continue;
            }
            return Some(canonical.to_owned());
        }
    }
    None
}

fn parse_number_token(raw: &str) -> Option<u32> {
    let cleaned: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if cleaned.is_empty() {
        return None;
    }
    let mut value: u64 = 0;
    for ch in cleaned.chars() {
        value = value
            .saturating_mul(10)
            .saturating_add(u64::from(ch.to_digit(10).unwrap_or(0)));
        if value > u64::from(u32::MAX) {
            return Some(u32::MAX);
        }
    }
    Some(value as u32)
}

/// Parse `"current/target"` progress or a standalone target number.
fn parse_progress(text: &str) -> (u32, u32) {
    let bytes: Vec<char> = text.chars().collect();
    // Look for "<number> / <number>".
    let mut slash_positions: Vec<usize> = Vec::new();
    for (idx, ch) in bytes.iter().enumerate() {
        if *ch == '/' {
            slash_positions.push(idx);
        }
    }
    for slash in slash_positions {
        let left: String = bytes[..slash]
            .iter()
            .rev()
            .take_while(|c| c.is_ascii_digit() || **c == ',' || **c == '.')
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        let right: String = bytes[slash + 1..]
            .iter()
            .take_while(|c| c.is_ascii_digit() || **c == ',' || **c == '.')
            .collect();
        if let (Some(current), Some(target)) =
            (parse_number_token(&left), parse_number_token(&right))
        {
            if target > 0 {
                return (current.min(target), target);
            }
        }
    }
    // Otherwise take the first standalone number as the target.
    let mut number = String::new();
    for ch in &bytes {
        if ch.is_ascii_digit() || *ch == ',' {
            if ch.is_ascii_digit() {
                number.push(*ch);
            }
        } else if !number.is_empty() {
            if let Some(target) = parse_number_token(&number) {
                return (0, target);
            }
            number.clear();
        }
    }
    if let Some(target) = parse_number_token(&number) {
        return (0, target);
    }
    (0, 0)
}

/// A quest parsed from OCR lines.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedQuest {
    /// Matched template id.
    pub template_id: String,
    /// Giver of the matched template.
    pub giver: BearGiver,
    /// Matched template title.
    pub title: String,
    /// Similarity score that produced the match.
    pub confidence: f32,
    /// Raw OCR lines that followed the title line.
    pub objective_lines: Vec<String>,
}

impl ParsedQuest {
    /// Stable quest id derived from giver + template id.
    pub fn quest_id(&self) -> String {
        format!("{}/{}", self.giver.key(), self.template_id)
    }

    /// Convert into a [`QuestRecord`] with parsed objectives. `templates` is
    /// consulted for the fallback objective metadata when OCR only captured
    /// the title line.
    pub fn into_record(self) -> QuestRecord {
        let mut objectives: Vec<QuestObjective> = self
            .objective_lines
            .iter()
            .filter(|line| !line.trim().is_empty())
            .map(|line| QuestObjective::parse(line))
            .collect();
        if objectives.is_empty() {
            let fallback = builtin_quest_templates()
                .into_iter()
                .find(|t| t.giver == self.giver && t.id == self.template_id);
            let (kind, field) = match fallback {
                Some(template) => (template.kind, template.field),
                None => (QuestWorkKind::Other, None),
            };
            let mut objective = QuestObjective::new(self.title.clone(), kind, 0);
            objective.field = field;
            objectives.push(objective);
        }
        let id = self.quest_id();
        QuestRecord::new(id, self.giver, self.title, objectives)
    }
}

/// OCR quest parser that fuzzy-matches title lines against templates.
#[derive(Debug, Clone)]
pub struct QuestOcrParser {
    templates: Vec<QuestTemplate>,
    threshold: f32,
    max_objective_lines: usize,
}

impl QuestOcrParser {
    /// Create a parser with custom templates and matching threshold.
    pub fn new(templates: Vec<QuestTemplate>, threshold: f32) -> Self {
        Self {
            templates,
            threshold: threshold.clamp(0.0, 1.0),
            max_objective_lines: 4,
        }
    }

    /// Parser pre-loaded with the clean-room built-in templates.
    pub fn builtin() -> Self {
        Self::new(builtin_quest_templates(), DEFAULT_FUZZY_THRESHOLD)
    }

    /// Templates known to this parser.
    pub fn templates(&self) -> &[QuestTemplate] {
        &self.templates
    }

    /// Similarity threshold used for title matching.
    pub fn threshold(&self) -> f32 {
        self.threshold
    }

    /// Append a template to the parser's template list.
    pub fn add_template(&mut self, template: QuestTemplate) {
        self.templates.push(template);
    }

    /// Best matching template for an OCR title line.
    pub fn match_title(&self, line: &str) -> Option<(&QuestTemplate, f32)> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let mut best: Option<(&QuestTemplate, f32)> = None;
        for template in &self.templates {
            let score = similarity(line, &template.title);
            if score >= self.threshold && best.map_or(true, |(_, s)| score > s) {
                best = Some((template, score));
            }
        }
        best
    }

    /// Group OCR lines into parsed quests. A line that fuzzy-matches a
    /// template title starts a new quest; subsequent non-matching lines are
    /// attached as objective lines (up to four).
    pub fn parse_lines(&self, lines: &[String]) -> Vec<ParsedQuest> {
        let mut parsed: Vec<ParsedQuest> = Vec::new();
        let mut current: Option<ParsedQuest> = None;
        for raw in lines {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            if let Some((template, confidence)) = self.match_title(line) {
                if let Some(done) = current.take() {
                    parsed.push(done);
                }
                current = Some(ParsedQuest {
                    template_id: template.id.clone(),
                    giver: template.giver,
                    title: template.title.clone(),
                    confidence,
                    objective_lines: Vec::new(),
                });
            } else if let Some(active) = current.as_mut() {
                if active.objective_lines.len() < self.max_objective_lines {
                    active.objective_lines.push(line.to_owned());
                }
            }
        }
        if let Some(done) = current {
            parsed.push(done);
        }
        parsed
    }
}

/// Scroll track calibration captured from a calibration pass.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScrollCalibration {
    /// Top y coordinate of the scroll track in pixels.
    pub track_top_y: f32,
    /// Bottom y coordinate of the scroll track in pixels.
    pub track_bottom_y: f32,
    /// Measured height of the scroll thumb in pixels.
    pub thumb_height_px: f32,
    /// Unix epoch milliseconds when calibration completed.
    pub calibrated_at_ms: i64,
}

impl ScrollCalibration {
    /// Validate geometry.
    pub fn validate(&self) -> Result<(), QuestError> {
        if !self.track_top_y.is_finite()
            || !self.track_bottom_y.is_finite()
            || !self.thumb_height_px.is_finite()
        {
            return Err(QuestError::InvalidCalibration(
                "coordinates must be finite".to_owned(),
            ));
        }
        if self.track_bottom_y <= self.track_top_y {
            return Err(QuestError::InvalidCalibration(
                "track_bottom_y must be greater than track_top_y".to_owned(),
            ));
        }
        if self.thumb_height_px <= 0.0 {
            return Err(QuestError::InvalidCalibration(
                "thumb_height_px must be positive".to_owned(),
            ));
        }
        if self.thumb_height_px > self.track_height() + 0.5 {
            return Err(QuestError::InvalidCalibration(
                "thumb_height_px exceeds the track height".to_owned(),
            ));
        }
        Ok(())
    }

    /// Total track height in pixels.
    pub fn track_height(&self) -> f32 {
        (self.track_bottom_y - self.track_top_y).max(0.0)
    }

    /// Maximum travel distance of the thumb top edge.
    pub fn max_thumb_travel(&self) -> f32 {
        (self.track_height() - self.thumb_height_px).max(0.0)
    }

    /// Scroll ratio in `[0.0, 1.0]` for a thumb top position.
    pub fn thumb_ratio(&self, thumb_top_y: f32) -> f32 {
        let travel = self.max_thumb_travel();
        if travel <= f32::EPSILON {
            return 0.0;
        }
        ((thumb_top_y - self.track_top_y) / travel).clamp(0.0, 1.0)
    }

    /// Whether the calibration is older than `ttl_ms` at `now_ms`.
    pub fn is_expired(&self, now_ms: i64, ttl_ms: i64) -> bool {
        ttl_ms <= 0 || now_ms.saturating_sub(self.calibrated_at_ms) > ttl_ms
    }

    /// Whether a thumb observation lies inside the calibrated track.
    pub fn contains_thumb(&self, thumb_top_y: f32, tolerance_px: f32) -> bool {
        let min_y = self.track_top_y - tolerance_px;
        let max_y = self.track_top_y + self.max_thumb_travel() + tolerance_px;
        thumb_top_y.is_finite() && thumb_top_y >= min_y && thumb_top_y <= max_y + 0.5
    }
}

/// Outcome of observing one scroll thumb position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScrollStepResult {
    /// The thumb moved (or this is the first baseline observation).
    Moved { from_y: f32, to_y: f32, delta: f32 },
    /// The thumb did not move beyond tolerance.
    Stuck { at_y: f32, attempts: u32 },
    /// The observed thumb position lies outside the calibrated track.
    ThumbOutOfTrack { y: f32 },
    /// No calibration is available yet.
    NotCalibrated,
}

/// Stuck-thumb detector tracking consecutive non-moving observations.
#[derive(Debug, Clone)]
pub struct ScrollThumbTracker {
    calibration: Option<ScrollCalibration>,
    last_thumb_y: Option<f32>,
    stuck_steps: u32,
    tolerance_px: f32,
    max_stuck_steps: u32,
}

impl ScrollThumbTracker {
    /// Create a tracker with pixel tolerance and stuck threshold.
    pub fn new(tolerance_px: f32, max_stuck_steps: u32) -> Self {
        Self {
            calibration: None,
            last_thumb_y: None,
            stuck_steps: 0,
            tolerance_px: tolerance_px.max(0.01),
            max_stuck_steps: max_stuck_steps.max(1),
        }
    }

    /// Install a calibration (does not reset the previous thumb position).
    pub fn set_calibration(&mut self, calibration: ScrollCalibration) {
        self.calibration = Some(calibration);
    }

    /// Drop the calibration and the last observed position.
    pub fn clear_calibration(&mut self) {
        self.calibration = None;
        self.last_thumb_y = None;
        self.stuck_steps = 0;
    }

    /// Reset the stuck counter and last observed thumb position.
    pub fn reset(&mut self) {
        self.last_thumb_y = None;
        self.stuck_steps = 0;
    }

    /// Current calibration, if any.
    pub fn calibration(&self) -> Option<&ScrollCalibration> {
        self.calibration.as_ref()
    }

    /// Consecutive stuck observations since the last movement.
    pub fn stuck_steps(&self) -> u32 {
        self.stuck_steps
    }

    /// Configured stuck threshold.
    pub fn max_stuck_steps(&self) -> u32 {
        self.max_stuck_steps
    }

    /// True when the stuck threshold has been reached.
    pub fn is_stuck(&self) -> bool {
        self.stuck_steps >= self.max_stuck_steps
    }

    /// Observe the current thumb top y position and classify the step.
    pub fn observe(&mut self, thumb_top_y: f32) -> ScrollStepResult {
        let Some(calibration) = self.calibration else {
            return ScrollStepResult::NotCalibrated;
        };
        if !calibration.contains_thumb(thumb_top_y, self.tolerance_px) {
            return ScrollStepResult::ThumbOutOfTrack { y: thumb_top_y };
        }
        match self.last_thumb_y {
            None => {
                self.last_thumb_y = Some(thumb_top_y);
                self.stuck_steps = 0;
                ScrollStepResult::Moved {
                    from_y: thumb_top_y,
                    to_y: thumb_top_y,
                    delta: 0.0,
                }
            }
            Some(previous) => {
                let delta = thumb_top_y - previous;
                if delta.abs() < self.tolerance_px {
                    self.stuck_steps = self.stuck_steps.saturating_add(1);
                    ScrollStepResult::Stuck {
                        at_y: thumb_top_y,
                        attempts: self.stuck_steps,
                    }
                } else {
                    self.stuck_steps = 0;
                    self.last_thumb_y = Some(thumb_top_y);
                    ScrollStepResult::Moved {
                        from_y: previous,
                        to_y: thumb_top_y,
                        delta,
                    }
                }
            }
        }
    }
}

/// Configuration for [`QuestController`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestSettings {
    /// Master enable flag.
    pub enabled: bool,
    /// Automatically turn in completed quests.
    pub auto_turn_in: bool,
    /// Queue ordering policy.
    pub priority: QuestPriority,
    /// Allow quest actions to interrupt other automation.
    pub interrupt: bool,
    /// Allow objectives that consume gumdrops; when false such quests are
    /// skipped.
    pub use_gumdrops: bool,
    /// Maximum number of incomplete quests worked concurrently (queue depth).
    pub max_active: u32,
    /// Per-giver enable flags. Missing entries default to `true`.
    pub bear_enabled: BTreeMap<BearGiver, bool>,
    /// Per-giver skip lists (title, id, template id, or fuzzy title match).
    pub skip_quests: BTreeMap<BearGiver, Vec<String>>,
    /// Calibration lifetime in milliseconds.
    pub calibration_ttl_ms: i64,
    /// Number of quest rows visible at once.
    pub visible_rows: usize,
    /// Templates used for fuzzy OCR matching.
    pub templates: Vec<QuestTemplate>,
    /// Fuzzy score threshold.
    pub fuzzy_threshold: f32,
}

impl Default for QuestSettings {
    fn default() -> Self {
        let bear_enabled = BearGiver::ALL.iter().map(|g| (*g, true)).collect();
        Self {
            enabled: false,
            auto_turn_in: true,
            priority: QuestPriority::Normal,
            interrupt: false,
            use_gumdrops: false,
            max_active: 3,
            bear_enabled,
            skip_quests: BTreeMap::new(),
            calibration_ttl_ms: DEFAULT_CALIBRATION_TTL_MS,
            visible_rows: DEFAULT_VISIBLE_ROWS,
            templates: builtin_quest_templates(),
            fuzzy_threshold: DEFAULT_FUZZY_THRESHOLD,
        }
    }
}

impl QuestSettings {
    /// Whether a giver is enabled (defaults to true).
    pub fn is_giver_enabled(&self, giver: BearGiver) -> bool {
        self.bear_enabled.get(&giver).copied().unwrap_or(true)
    }

    /// Skip entries configured for a giver.
    pub fn skip_list(&self, giver: BearGiver) -> &[String] {
        self.skip_quests
            .get(&giver)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

/// Typed action emitted by [`QuestController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestAction {
    /// Scroll calibration is missing, invalid, expired, or was invalidated by
    /// a stuck thumb.
    CalibrateScroll,
    /// Scroll the quest log so `row` (0-based OCR row) is visible.
    ScrollToRow { row: usize },
    /// Work the current objective of the selected quest. `field` is empty when
    /// the objective does not call out a field.
    WorkObjective { field: String, kind: QuestWorkKind },
    /// Turn in a completed quest to `giver`.
    TurnIn { giver: BearGiver },
    /// Skip a filtered quest so the caller can dismiss it.
    Skip { quest_id: String },
    /// Nothing to do right now.
    Idle,
}

/// Errors produced by quest controller helpers.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum QuestError {
    /// Calibration geometry is invalid.
    #[error("invalid scroll calibration: {0}")]
    InvalidCalibration(String),
    /// No quest with the given id is tracked.
    #[error("unknown quest id: {0}")]
    UnknownQuest(String),
}

/// Quest queue controller and OCR ingestion state machine.
#[derive(Debug, Clone)]
pub struct QuestController {
    settings: QuestSettings,
    parser: QuestOcrParser,
    quests: Vec<QuestRecord>,
    rows: BTreeMap<String, usize>,
    calibration: Option<ScrollCalibration>,
    thumb_tracker: ScrollThumbTracker,
    current_scroll_row: usize,
    skip_emitted: BTreeSet<String>,
    turned_in: BTreeSet<String>,
    gumdrops_used: u32,
    last_scan_ms: Option<i64>,
}

impl QuestController {
    /// Create a controller from settings.
    pub fn new(settings: QuestSettings) -> Self {
        let parser = QuestOcrParser::new(settings.templates.clone(), settings.fuzzy_threshold);
        let thumb_tracker =
            ScrollThumbTracker::new(DEFAULT_THUMB_TOLERANCE_PX, DEFAULT_SCROLL_STUCK_STEPS);
        Self {
            settings,
            parser,
            quests: Vec::new(),
            rows: BTreeMap::new(),
            calibration: None,
            thumb_tracker,
            current_scroll_row: 0,
            skip_emitted: BTreeSet::new(),
            turned_in: BTreeSet::new(),
            gumdrops_used: 0,
            last_scan_ms: None,
        }
    }

    /// Read-only access to the settings.
    pub fn settings(&self) -> &QuestSettings {
        &self.settings
    }

    /// Enable or disable the controller.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.settings.enabled = enabled;
    }

    /// Set the queue ordering policy.
    pub fn set_priority(&mut self, priority: QuestPriority) {
        self.settings.priority = priority;
    }

    /// Set whether quest actions may interrupt other automation.
    pub fn set_interrupt(&mut self, interrupt: bool) {
        self.settings.interrupt = interrupt;
    }

    /// Set whether objectives that consume gumdrops are allowed.
    pub fn set_use_gumdrops(&mut self, use_gumdrops: bool) {
        self.settings.use_gumdrops = use_gumdrops;
        self.reevaluate_filters();
    }

    /// Enable or disable a giver.
    pub fn set_giver_enabled(&mut self, giver: BearGiver, enabled: bool) {
        self.settings.bear_enabled.insert(giver, enabled);
        self.reevaluate_filters();
    }

    /// Replace the skip list for a giver.
    pub fn set_skip_quests(&mut self, giver: BearGiver, entries: Vec<String>) {
        self.settings.skip_quests.insert(giver, entries);
        self.reevaluate_filters();
    }

    /// Add a single entry to a giver's skip list.
    pub fn add_to_skip_list(&mut self, giver: BearGiver, entry: impl Into<String>) {
        self.settings
            .skip_quests
            .entry(giver)
            .or_default()
            .push(entry.into());
        self.reevaluate_filters();
    }

    /// Add a custom quest template.
    pub fn add_template(&mut self, template: QuestTemplate) {
        self.parser.add_template(template.clone());
        self.settings.templates.push(template);
    }

    /// Currently installed scroll calibration.
    pub fn calibration(&self) -> Option<&ScrollCalibration> {
        self.calibration.as_ref()
    }

    /// Install a scroll calibration. Validates geometry before storing it.
    pub fn set_calibration(&mut self, calibration: ScrollCalibration) -> Result<(), QuestError> {
        calibration.validate()?;
        self.calibration = Some(calibration);
        self.thumb_tracker.set_calibration(calibration);
        self.current_scroll_row = 0;
        Ok(())
    }

    /// Feed one OCR title line directly (convenience wrapper around the
    /// parser's [`QuestOcrParser::match_title`]).
    pub fn parser(&self) -> &QuestOcrParser {
        &self.parser
    }

    /// Ingest OCR quest log lines, fuzzy-match them to templates, apply
    /// per-giver enable flags, skip lists, and the gumdrop option.
    ///
    /// Returns the records created or refreshed by this scan.
    pub fn apply_ocr_lines(&mut self, lines: &[String], now_ms: i64) -> Vec<QuestRecord> {
        self.last_scan_ms = Some(now_ms);
        let parsed = self.parser.parse_lines(lines);
        let mut touched: Vec<QuestRecord> = Vec::new();
        for (row_index, parsed_quest) in parsed.into_iter().enumerate() {
            let quest_id = parsed_quest.quest_id();
            if self.turned_in.contains(&quest_id) {
                // Stale OCR of an already turned-in quest: ignore until cycle
                // reset so turn-ins do not loop.
                continue;
            }
            if !self.settings.is_giver_enabled(parsed_quest.giver) {
                continue;
            }
            let mut record = parsed_quest.into_record();
            if self.matches_skip_list(&record) {
                record.skipped = true;
            }
            if record.requires_gumdrops() && !self.settings.use_gumdrops {
                record.skipped = true;
            }
            self.rows.insert(record.id.clone(), row_index);
            let skip_emitted = self.skip_emitted.contains(&record.id);
            if let Some(existing) = self.quests.iter_mut().find(|q| q.id == record.id) {
                *existing = record.clone();
                if !existing.skipped && skip_emitted {
                    // The quest became un-skipped on a rescan; allow a future
                    // Skip action to fire again if it is skipped later.
                    self.skip_emitted.remove(&record.id);
                }
            } else {
                self.quests.push(record.clone());
            }
            touched.push(record);
        }
        touched
    }

    fn matches_skip_list(&self, record: &QuestRecord) -> bool {
        self_quest_matches_skip_list(&self.settings, record)
    }

    fn reevaluate_filters(&mut self) {
        let settings = self.settings.clone();
        let mut unskipped: Vec<String> = Vec::new();
        for quest in &mut self.quests {
            let mut skipped = !settings.is_giver_enabled(quest.giver);
            if !skipped {
                skipped = self_quest_matches_skip_list(&settings, quest);
            }
            if !skipped && quest.requires_gumdrops() && !settings.use_gumdrops {
                skipped = true;
            }
            let was_skipped = quest.skipped;
            quest.skipped = skipped;
            if was_skipped && !skipped {
                unskipped.push(quest.id.clone());
            }
        }
        for id in unskipped {
            self.skip_emitted.remove(&id);
        }
    }

    /// Tracked quests in ingestion order.
    pub fn quests(&self) -> &[QuestRecord] {
        &self.quests
    }

    /// Look up a tracked quest by id.
    pub fn quest(&self, quest_id: &str) -> Option<&QuestRecord> {
        self.quests.iter().find(|q| q.id == quest_id)
    }

    /// Override the UI row for a quest.
    pub fn set_quest_row(&mut self, quest_id: &str, row: usize) -> Result<(), QuestError> {
        if !self.quests.iter().any(|q| q.id == quest_id) {
            return Err(QuestError::UnknownQuest(quest_id.to_owned()));
        }
        self.rows.insert(quest_id.to_owned(), row);
        Ok(())
    }

    /// Manually mark a tracked quest as skipped.
    pub fn mark_skipped(&mut self, quest_id: &str) -> Result<(), QuestError> {
        let quest = self
            .quests
            .iter_mut()
            .find(|q| q.id == quest_id)
            .ok_or_else(|| QuestError::UnknownQuest(quest_id.to_owned()))?;
        quest.skipped = true;
        self.skip_emitted.remove(quest_id);
        Ok(())
    }

    /// Clear the skipped flag of a tracked quest.
    pub fn unskip(&mut self, quest_id: &str) -> Result<(), QuestError> {
        let quest = self
            .quests
            .iter_mut()
            .find(|q| q.id == quest_id)
            .ok_or_else(|| QuestError::UnknownQuest(quest_id.to_owned()))?;
        quest.skipped = false;
        self.skip_emitted.remove(quest_id);
        Ok(())
    }

    /// Remove a quest after the caller turned it in. Subsequent OCR scans
    /// ignore the quest until [`Self::reset_cycle`] is called.
    pub fn mark_turned_in(&mut self, quest_id: &str) -> bool {
        let before = self.quests.len();
        self.quests.retain(|q| q.id != quest_id);
        self.rows.remove(quest_id);
        self.skip_emitted.remove(quest_id);
        if self.quests.len() != before {
            self.turned_in.insert(quest_id.to_owned());
            true
        } else {
            false
        }
    }

    /// Count one gumdrop consumed while working a `UseGumdrops` objective.
    pub fn consume_gumdrop(&mut self) {
        self.gumdrops_used = self.gumdrops_used.saturating_add(1);
    }

    /// Gumdrops consumed since the last cycle reset.
    pub fn gumdrops_used(&self) -> u32 {
        self.gumdrops_used
    }

    /// Row the quest log is currently scrolled to.
    pub fn current_scroll_row(&self) -> usize {
        self.current_scroll_row
    }

    /// Notify the controller that a [`QuestAction::ScrollToRow`] finished.
    pub fn note_scroll_completed(&mut self, row: usize) {
        self.current_scroll_row = row;
    }

    /// Observe the quest scroll thumb position. Returns the step result; when
    /// the stuck threshold is reached the calibration is invalidated so the
    /// next action is [`QuestAction::CalibrateScroll`].
    pub fn observe_scroll(&mut self, thumb_top_y: f32) -> ScrollStepResult {
        let result = self.thumb_tracker.observe(thumb_top_y);
        if let ScrollStepResult::Stuck { attempts, .. } = result {
            if attempts >= self.thumb_tracker.max_stuck_steps() {
                self.calibration = None;
                self.thumb_tracker.clear_calibration();
            }
        }
        result
    }

    /// Reset per-cycle state (quests, rows, skip/turn-in guards, scroll row).
    /// Calibration and settings are preserved.
    pub fn reset_cycle(&mut self) {
        self.quests.clear();
        self.rows.clear();
        self.skip_emitted.clear();
        self.turned_in.clear();
        self.current_scroll_row = 0;
        self.gumdrops_used = 0;
    }

    /// Timestamp of the last OCR scan.
    pub fn last_scan_ms(&self) -> Option<i64> {
        self.last_scan_ms
    }

    fn calibration_ready(&self, now_ms: i64) -> bool {
        match &self.calibration {
            Some(calibration) => {
                calibration.validate().is_ok()
                    && !calibration.is_expired(now_ms, self.settings.calibration_ttl_ms)
            }
            None => false,
        }
    }

    /// Quests that are candidates for action, ordered by Skip priority, then
    /// turn-in readiness, then the configured priority policy.
    ///
    /// * Skipped quests that have not yet emitted [`QuestAction::Skip`] come
    ///   first; already-emitted skips are dropped from the queue.
    /// * Completed quests eligible for turn-in come next.
    /// * Incomplete quests follow in priority order, limited to
    ///   `max_active` candidates.
    /// * Completed quests that are not auto-turned-in are kept at the end.
    pub fn ordered_queue(&self) -> Vec<&QuestRecord> {
        let mut indexed: Vec<(usize, &QuestRecord)> = self
            .quests
            .iter()
            .enumerate()
            .filter(|(_, q)| {
                !self.turned_in.contains(&q.id) && !(q.skipped && self.skip_emitted.contains(&q.id))
            })
            .collect();
        let priority = self.settings.priority;
        let auto_turn_in = self.settings.auto_turn_in;
        indexed.sort_by(|(ia, a), (ib, b)| {
            let bucket = |q: &QuestRecord| -> u8 {
                if q.skipped {
                    0
                } else if q.complete && auto_turn_in {
                    1
                } else if !q.complete {
                    2
                } else {
                    3
                }
            };
            bucket(a).cmp(&bucket(b)).then_with(|| match priority {
                QuestPriority::Low => ia.cmp(ib),
                QuestPriority::Normal => a
                    .giver
                    .ordinal()
                    .cmp(&b.giver.ordinal())
                    .then_with(|| ia.cmp(ib)),
                QuestPriority::High => b
                    .progress_ratio
                    .partial_cmp(&a.progress_ratio)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.giver.ordinal().cmp(&b.giver.ordinal()))
                    .then_with(|| ia.cmp(ib)),
            })
        });
        let max_work = self.settings.max_active.max(1) as usize;
        let mut work_kept = 0usize;
        let mut result = Vec::with_capacity(indexed.len());
        for (_, quest) in indexed {
            if !quest.skipped && !quest.complete {
                if work_kept >= max_work {
                    continue;
                }
                work_kept += 1;
            }
            result.push(quest);
        }
        result
    }

    /// Compute the next action assuming the caller is idle.
    pub fn next_action(&mut self, now_ms: i64) -> QuestAction {
        self.tick(false, now_ms)
    }

    /// Compute the next action. When `busy` is true, actions are only emitted
    /// if the interrupt flag is enabled.
    pub fn tick(&mut self, busy: bool, now_ms: i64) -> QuestAction {
        if !self.settings.enabled {
            return QuestAction::Idle;
        }
        if busy && !self.settings.interrupt {
            return QuestAction::Idle;
        }
        if !self.calibration_ready(now_ms) {
            return QuestAction::CalibrateScroll;
        }
        let ordered: Vec<QuestRecord> = self.ordered_queue().into_iter().cloned().collect();
        for quest in &ordered {
            if quest.skipped {
                self.skip_emitted.insert(quest.id.clone());
                return QuestAction::Skip {
                    quest_id: quest.id.clone(),
                };
            }
            if quest.complete {
                if self.settings.auto_turn_in {
                    return QuestAction::TurnIn { giver: quest.giver };
                }
                continue;
            }
            let row = self.rows.get(&quest.id).copied().unwrap_or(0);
            let visible_rows = self.settings.visible_rows.max(1);
            let window_end = self.current_scroll_row + visible_rows;
            if row < self.current_scroll_row || row >= window_end {
                return QuestAction::ScrollToRow { row };
            }
            if let Some(objective) = quest.current_objective() {
                return QuestAction::WorkObjective {
                    field: objective.field.clone().unwrap_or_default(),
                    kind: objective.kind,
                };
            }
        }
        QuestAction::Idle
    }
}

fn self_quest_matches_skip_list(settings: &QuestSettings, record: &QuestRecord) -> bool {
    let threshold = settings.fuzzy_threshold;
    settings.skip_list(record.giver).iter().any(|entry| {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            return false;
        }
        if trimmed.eq_ignore_ascii_case(&record.id)
            || trimmed.eq_ignore_ascii_case(&record.title)
            || record
                .id
                .rsplit('/')
                .next()
                .is_some_and(|slug| slug.eq_ignore_ascii_case(trimmed))
        {
            return true;
        }
        if similarity(trimmed, &record.title) >= threshold {
            return true;
        }
        record
            .id
            .rsplit('/')
            .next()
            .is_some_and(|slug| similarity(trimmed, slug) >= threshold)
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;

    fn calibration(now_ms: i64) -> ScrollCalibration {
        ScrollCalibration {
            track_top_y: 100.0,
            track_bottom_y: 500.0,
            thumb_height_px: 80.0,
            calibrated_at_ms: now_ms,
        }
    }

    fn controller(enabled: bool, now_ms: i64) -> QuestController {
        let mut settings = QuestSettings::default();
        settings.enabled = enabled;
        let mut controller = QuestController::new(settings);
        controller.set_calibration(calibration(now_ms)).unwrap();
        controller
    }

    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn bear_giver_keys_and_parsing_round_trip() {
        assert_eq!(BearGiver::ALL.len(), 8);
        for giver in BearGiver::all() {
            assert_eq!(BearGiver::from_key(giver.key()), Some(*giver));
            assert_eq!(
                BearGiver::from_key(&giver.display_name().to_ascii_uppercase()),
                Some(*giver)
            );
            assert!(!giver.display_name().is_empty());
            assert!(giver.ordinal() < 8);
        }
        assert_eq!(BearGiver::from_key("Riley Bee"), Some(BearGiver::RileyBee));
        assert_eq!(BearGiver::from_key("Onett"), Some(BearGiver::PolarBear));
        assert_eq!(BearGiver::from_key("not a bear"), None);
        assert_eq!(
            serde_json::to_string(&BearGiver::PolarBear).unwrap(),
            "\"polar_bear\""
        );
    }

    #[test]
    fn normalize_and_similarity_handle_ocr_noise() {
        assert_eq!(
            normalize_text("  Polar   Pollen-Drive!! "),
            "polar pollen drive"
        );
        assert_eq!(similarity("Polar Pollen Drive", "polar pollen drive"), 1.0);
        assert!(similarity("Polar Pollen Drive", "PoIar PoIIen Drlve") >= 0.74);
        assert!(similarity("Polar Pollen Drive", "Completely Different Thing") < 0.4);
        assert_eq!(levenshtein_distance("kitten", "sitting"), 3);
        assert_eq!(similarity("", ""), 1.0);
    }

    #[test]
    fn field_extraction_maps_aliases_to_canonical_ids() {
        assert_eq!(
            extract_field("Collect 500 Pollen in Sunflower Field").as_deref(),
            Some("sunflower")
        );
        assert_eq!(
            extract_field("Collect pollen from the Blue Flower field").as_deref(),
            Some("blue_flower")
        );
        assert_eq!(
            extract_field("Defeat bugs in Pine Tree Forest").as_deref(),
            Some("pine_tree")
        );
        assert_eq!(
            extract_field("Go to Mountain Top").as_deref(),
            Some("mountain_top")
        );
        assert_eq!(
            extract_field("Collect Pineapple tokens").as_deref(),
            Some("pineapple")
        );
        assert_eq!(extract_field("Feed the bees"), None);
        assert_eq!(
            canonical_field("BlueFlower").as_deref(),
            Some("blue_flower")
        );
        assert_eq!(canonical_field("strawberry"), None);
    }

    #[test]
    fn objective_parsing_classifies_kind_field_and_progress() {
        let pollen =
            QuestObjective::parse("Collect 50,000 Pollen in Sunflower Field (12,500/50,000)");
        assert_eq!(pollen.kind, QuestWorkKind::Pollen);
        assert_eq!(pollen.field.as_deref(), Some("sunflower"));
        assert_eq!(pollen.target, 50_000);
        assert_eq!(pollen.current, 12_500);
        assert!((pollen.fraction() - 0.25).abs() < 1e-6);
        assert!(!pollen.is_complete());

        let bugs = QuestObjective::parse("Defeat 5 Ladybugs");
        assert_eq!(bugs.kind, QuestWorkKind::Bugs);
        assert_eq!(bugs.target, 5);
        assert_eq!(bugs.current, 0);

        let gumdrop = QuestObjective::parse("Use 3 Gumdrops");
        assert_eq!(gumdrop.kind, QuestWorkKind::UseGumdrops);

        let nectar = QuestObjective::parse("Collect 10 Nectar");
        assert_eq!(nectar.kind, QuestWorkKind::Nectar);

        let feed = QuestObjective::parse("Feed 3 Bees");
        assert_eq!(feed.kind, QuestWorkKind::FeedBees);

        let tokens = QuestObjective::parse("Collect 250 Tokens");
        assert_eq!(tokens.kind, QuestWorkKind::Tokens);

        let egg = QuestObjective::parse("Hatch an Egg");
        assert_eq!(egg.kind, QuestWorkKind::HatchEgg);

        let unknown = QuestObjective::parse("Wave at the bear");
        assert_eq!(unknown.kind, QuestWorkKind::Other);
        assert_eq!(unknown.target, 0);
        assert_eq!(unknown.fraction(), 0.0);
    }

    #[test]
    fn parser_groups_lines_and_matches_fuzzy_titles() {
        let parser = QuestOcrParser::builtin();
        let parsed = parser.parse_lines(&lines(&[
            "random noise header",
            "PoIar PoIIen Drlve",
            "Collect 50,000 Pollen in Sunflower Field (10,000/50,000)",
            "Feeding the BIack Bear",
            "Feed 3 Bees (0/3)",
        ]));
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].template_id, "polar_pollen_drive");
        assert_eq!(parsed[0].giver, BearGiver::PolarBear);
        assert_eq!(parsed[0].objective_lines.len(), 1);
        assert_eq!(parsed[1].template_id, "feeding_the_black_bear");
        assert_eq!(parsed[1].giver, BearGiver::BlackBear);
        assert_eq!(parsed[1].objective_lines.len(), 1);

        let record = parsed[0].clone().into_record();
        assert_eq!(record.id, "polar_bear/polar_pollen_drive");
        assert_eq!(record.objectives[0].field.as_deref(), Some("sunflower"));
        assert_eq!(record.progress_ratio, 0.2);
        assert!(!record.complete);

        // A title-only match falls back to template metadata.
        let title_only = parser.parse_lines(&lines(&["Panda Bamboo Snack"]));
        assert_eq!(title_only.len(), 1);
        let record = title_only[0].clone().into_record();
        assert_eq!(record.objectives.len(), 1);
        assert_eq!(record.objectives[0].kind, QuestWorkKind::Pollen);
        assert_eq!(record.objectives[0].field.as_deref(), Some("bamboo"));
    }

    #[test]
    fn calibration_validation_and_expiry() {
        let cal = calibration(1_000);
        cal.validate().unwrap();
        assert_eq!(cal.track_height(), 400.0);
        assert_eq!(cal.max_thumb_travel(), 320.0);
        assert!((cal.thumb_ratio(260.0) - 0.5).abs() < 1e-6);
        assert!(!cal.is_expired(
            1_000 + DEFAULT_CALIBRATION_TTL_MS,
            DEFAULT_CALIBRATION_TTL_MS
        ));
        assert!(cal.is_expired(
            1_001 + DEFAULT_CALIBRATION_TTL_MS,
            DEFAULT_CALIBRATION_TTL_MS
        ));

        let bad = ScrollCalibration {
            track_bottom_y: 50.0,
            ..cal
        };
        assert!(matches!(
            bad.validate(),
            Err(QuestError::InvalidCalibration(_))
        ));
        let bad_thumb = ScrollCalibration {
            thumb_height_px: 500.0,
            ..cal
        };
        assert!(bad_thumb.validate().is_err());
        let negative = ScrollCalibration {
            thumb_height_px: -1.0,
            ..cal
        };
        assert!(negative.validate().is_err());
    }

    #[test]
    fn thumb_tracker_detects_moved_stuck_and_out_of_track() {
        let cal = calibration(0);
        let mut tracker = ScrollThumbTracker::new(2.0, 2);
        assert!(matches!(
            tracker.observe(110.0),
            ScrollStepResult::NotCalibrated
        ));
        tracker.set_calibration(cal);
        assert!(matches!(
            tracker.observe(110.0),
            ScrollStepResult::Moved { delta, .. } if delta == 0.0
        ));
        assert!(
            matches!(tracker.observe(140.0), ScrollStepResult::Moved { delta, .. } if (delta - 30.0).abs() < 1e-6)
        );
        assert!(matches!(
            tracker.observe(141.0),
            ScrollStepResult::Stuck { attempts: 1, .. }
        ));
        assert!(!tracker.is_stuck());
        assert!(matches!(
            tracker.observe(141.5),
            ScrollStepResult::Stuck { attempts: 2, .. }
        ));
        assert!(tracker.is_stuck());
        // Movement resets stuck counter.
        assert!(matches!(
            tracker.observe(200.0),
            ScrollStepResult::Moved { .. }
        ));
        assert_eq!(tracker.stuck_steps(), 0);
        assert!(matches!(
            tracker.observe(900.0),
            ScrollStepResult::ThumbOutOfTrack { .. }
        ));
    }

    #[test]
    fn disabled_controller_is_idle_and_missing_calibration_requests_calibration() {
        let now = 1_000_000;
        let settings = QuestSettings::default();
        let mut disabled = QuestController::new(settings);
        assert_eq!(disabled.next_action(now), QuestAction::Idle);

        let mut enabled = QuestController::new(QuestSettings {
            enabled: true,
            ..QuestSettings::default()
        });
        enabled.apply_ocr_lines(
            &lines(&["Polar Pollen Drive", "Collect 500 Pollen (0/500)"]),
            now,
        );
        assert_eq!(enabled.next_action(now), QuestAction::CalibrateScroll);
        enabled.set_calibration(calibration(now)).unwrap();
        assert_eq!(
            enabled.next_action(now),
            QuestAction::WorkObjective {
                field: String::new(),
                kind: QuestWorkKind::Pollen
            }
        );
        // Expired calibration triggers a fresh calibration request.
        assert_eq!(
            enabled.next_action(now + DEFAULT_CALIBRATION_TTL_MS + 1),
            QuestAction::CalibrateScroll
        );
    }

    #[test]
    fn per_giver_enable_flags_filter_quests() {
        let now = 1_000;
        let mut ctl = controller(true, now);
        ctl.set_giver_enabled(BearGiver::PolarBear, false);
        let touched = ctl.apply_ocr_lines(
            &lines(&[
                "Polar Pollen Drive",
                "Collect 500 Pollen (0/500)",
                "Panda Bamboo Snack",
                "Collect 300 Pollen in Bamboo Field (0/300)",
            ]),
            now,
        );
        assert_eq!(touched.len(), 1);
        assert_eq!(touched[0].giver, BearGiver::PandaBear);
        assert_eq!(ctl.quests().len(), 1);
        assert_eq!(
            ctl.next_action(now),
            QuestAction::WorkObjective {
                field: "bamboo".to_owned(),
                kind: QuestWorkKind::Pollen
            }
        );

        // Disabling a giver after ingestion marks existing quests skipped.
        ctl.set_giver_enabled(BearGiver::PandaBear, false);
        assert_eq!(
            ctl.next_action(now),
            QuestAction::Skip {
                quest_id: "panda_bear/panda_bamboo_snack".to_owned()
            }
        );
        // Skip is emitted once; afterwards the queue drains to Idle.
        assert_eq!(ctl.next_action(now), QuestAction::Idle);
    }

    #[test]
    fn skip_lists_match_exact_and_fuzzy_titles_and_emit_skip_once() {
        let now = 1_000;
        let mut ctl = controller(true, now);
        ctl.add_to_skip_list(BearGiver::PolarBear, "Polar Token Trek");
        ctl.add_to_skip_list(BearGiver::BlackBear, "Midnight PoIlen Sweep");
        ctl.apply_ocr_lines(
            &lines(&[
                "Polar Token Trek",
                "Collect 100 Tokens (0/100)",
                "Midnight Pollen Sweep",
                "Collect 1,000 Pollen (0/1,000)",
                "Polar Pollen Drive",
                "Collect 500 Pollen (100/500)",
            ]),
            now,
        );
        let skipped: Vec<&str> = ctl
            .quests()
            .iter()
            .filter(|q| q.skipped)
            .map(|q| q.id.as_str())
            .collect();
        assert_eq!(
            skipped,
            vec![
                "polar_bear/polar_token_trek",
                "black_bear/midnight_pollen_sweep"
            ]
        );

        let first = ctl.next_action(now);
        let second = ctl.next_action(now);
        let mut skipped_ids = vec![];
        for action in [first, second] {
            match action {
                QuestAction::Skip { quest_id } => skipped_ids.push(quest_id),
                other => panic!("expected Skip, got {other:?}"),
            }
        }
        skipped_ids.sort();
        assert_eq!(
            skipped_ids,
            vec![
                "black_bear/midnight_pollen_sweep".to_owned(),
                "polar_bear/polar_token_trek".to_owned()
            ]
        );
        // Third call reaches the real work objective.
        assert_eq!(
            ctl.next_action(now),
            QuestAction::WorkObjective {
                field: String::new(),
                kind: QuestWorkKind::Pollen
            }
        );
    }

    #[test]
    fn gumdrop_option_controls_gumdrop_quests() {
        let now = 1_000;
        let mut ctl = controller(true, now);
        let ocr = lines(&[
            "Brown Bear Gumdrop Game",
            "Use 3 Gumdrops (0/3)",
            "Brown Bear Feed Bag",
            "Feed 5 Bees (0/5)",
        ]);
        ctl.apply_ocr_lines(&ocr, now);
        // Gumdrops disabled: the gumdrop quest is skipped, the feed quest runs.
        assert!(
            ctl.quest("brown_bear/brown_bear_gumdrop_game")
                .unwrap()
                .skipped
        );
        assert_eq!(
            ctl.next_action(now),
            QuestAction::Skip {
                quest_id: "brown_bear/brown_bear_gumdrop_game".to_owned()
            }
        );
        assert_eq!(
            ctl.next_action(now),
            QuestAction::WorkObjective {
                field: String::new(),
                kind: QuestWorkKind::FeedBees
            }
        );

        // Enabling gumdrops later re-activates a fresh quest.
        ctl.reset_cycle();
        ctl.set_use_gumdrops(true);
        ctl.apply_ocr_lines(&ocr, now);
        assert!(
            !ctl.quest("brown_bear/brown_bear_gumdrop_game")
                .unwrap()
                .skipped
        );
        assert_eq!(
            ctl.next_action(now),
            QuestAction::WorkObjective {
                field: String::new(),
                kind: QuestWorkKind::UseGumdrops
            }
        );
        ctl.consume_gumdrop();
        ctl.consume_gumdrop();
        assert_eq!(ctl.gumdrops_used(), 2);

        // Disabling the option mid-cycle marks the quest skipped.
        ctl.set_use_gumdrops(false);
        assert!(
            ctl.quest("brown_bear/brown_bear_gumdrop_game")
                .unwrap()
                .skipped
        );
        assert_eq!(
            ctl.next_action(now),
            QuestAction::Skip {
                quest_id: "brown_bear/brown_bear_gumdrop_game".to_owned()
            }
        );
    }

    #[test]
    fn priority_policies_order_the_queue_differently() {
        let now = 1_000;
        let ocr = lines(&[
            "Polar Pollen Drive",
            "Collect 100 Pollen (10/100)",
            "Panda Bamboo Snack",
            "Collect 100 Pollen in Bamboo Field (90/100)",
            "Black Bear Token Test",
            "Collect 100 Tokens (50/100)",
        ]);

        let mut high = controller(true, now);
        high.set_priority(QuestPriority::High);
        high.apply_ocr_lines(&ocr, now);
        assert_eq!(
            high.next_action(now),
            QuestAction::WorkObjective {
                field: "bamboo".to_owned(),
                kind: QuestWorkKind::Pollen
            }
        );
        assert_eq!(
            high.ordered_queue()
                .iter()
                .map(|q| q.id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "panda_bear/panda_bamboo_snack",
                "black_bear/black_bear_token_test",
                "polar_bear/polar_pollen_drive"
            ]
        );

        let mut normal = controller(true, now);
        normal.set_priority(QuestPriority::Normal);
        normal.apply_ocr_lines(&ocr, now);
        assert_eq!(
            normal.ordered_queue()[0].id,
            "polar_bear/polar_pollen_drive"
        );
        assert_eq!(
            normal.next_action(now),
            QuestAction::WorkObjective {
                field: String::new(),
                kind: QuestWorkKind::Pollen
            }
        );

        let mut low = controller(true, now);
        low.set_priority(QuestPriority::Low);
        low.apply_ocr_lines(&ocr, now);
        assert_eq!(low.ordered_queue()[0].id, "polar_bear/polar_pollen_drive");
        assert_eq!(
            low.ordered_queue()[2].id,
            "black_bear/black_bear_token_test"
        );
    }

    #[test]
    fn interrupt_flag_controls_busy_ticks() {
        let now = 1_000;
        let mut ctl = controller(true, now);
        ctl.apply_ocr_lines(
            &lines(&["Polar Pollen Drive", "Collect 100 Pollen (0/100)"]),
            now,
        );
        assert_eq!(ctl.tick(true, now), QuestAction::Idle);
        assert_ne!(ctl.tick(false, now), QuestAction::Idle);
        ctl.set_interrupt(true);
        assert_eq!(
            ctl.tick(true, now),
            QuestAction::WorkObjective {
                field: String::new(),
                kind: QuestWorkKind::Pollen
            }
        );
    }

    #[test]
    fn scroll_to_row_then_note_scroll_completed_reaches_work() {
        let now = 1_000;
        let mut ctl = controller(true, now);
        ctl.apply_ocr_lines(
            &lines(&[
                "Polar Pollen Drive",
                "Collect 100 Pollen (0/100)",
                "Panda Bamboo Snack",
                "Collect 100 Pollen (0/100)",
                "Black Bear Token Test",
                "Collect 100 Tokens (0/100)",
                "Riley Pollen Party",
                "Collect 100 Pollen (0/100)",
                "Bucko Pollen Splash",
                "Collect 100 Pollen (0/100)",
            ]),
            now,
        );
        // Default priority is Normal: Polar Bear is first with row 0.
        assert_eq!(
            ctl.next_action(now),
            QuestAction::WorkObjective {
                field: String::new(),
                kind: QuestWorkKind::Pollen
            }
        );
        // Skip the first quest by turning it in (complete) to reach row 4+.
        let _ = ctl.mark_turned_in("polar_bear/polar_pollen_drive");
        let _ = ctl.mark_turned_in("panda_bear/panda_bamboo_snack");
        let _ = ctl.mark_turned_in("black_bear/black_bear_token_test");
        let _ = ctl.mark_turned_in("riley_bee/riley_pollen_party");
        // Bucko at row 4 is outside visible rows 0..4, so scroll first.
        assert_eq!(ctl.next_action(now), QuestAction::ScrollToRow { row: 4 });
        ctl.note_scroll_completed(4);
        assert_eq!(
            ctl.next_action(now),
            QuestAction::WorkObjective {
                field: String::new(),
                kind: QuestWorkKind::Pollen
            }
        );
        // Scrolling back up is requested when the target is above the window.
        ctl.note_scroll_completed(10);
        assert_eq!(ctl.next_action(now), QuestAction::ScrollToRow { row: 4 });
    }

    #[test]
    fn turn_in_flow_and_stale_ocr_guard() {
        let now = 1_000;
        let mut ctl = controller(true, now);
        let ocr = lines(&["Polar Pollen Drive", "Collect 100 Pollen (100/100)"]);
        ctl.apply_ocr_lines(&ocr, now);
        let record = ctl.quest("polar_bear/polar_pollen_drive").unwrap();
        assert!(record.complete);
        assert_eq!(record.progress_ratio, 1.0);
        assert_eq!(
            ctl.next_action(now),
            QuestAction::TurnIn {
                giver: BearGiver::PolarBear
            }
        );
        assert!(ctl.mark_turned_in("polar_bear/polar_pollen_drive"));
        assert!(!ctl.mark_turned_in("polar_bear/polar_pollen_drive"));
        assert_eq!(ctl.next_action(now), QuestAction::Idle);

        // Stale OCR output does not re-add the quest in the same cycle.
        let touched = ctl.apply_ocr_lines(&ocr, now + 500);
        assert!(touched.is_empty());
        assert_eq!(ctl.next_action(now + 500), QuestAction::Idle);

        // A new cycle clears the guard and the quest is picked up again.
        ctl.reset_cycle();
        let touched = ctl.apply_ocr_lines(&ocr, now + 1_000);
        assert_eq!(touched.len(), 1);
        assert_eq!(
            ctl.next_action(now + 1_000),
            QuestAction::TurnIn {
                giver: BearGiver::PolarBear
            }
        );
    }

    #[test]
    fn complete_quest_without_auto_turn_in_is_not_worked_or_turned_in() {
        let now = 1_000;
        let mut settings = QuestSettings {
            enabled: true,
            auto_turn_in: false,
            ..QuestSettings::default()
        };
        settings.bear_enabled.insert(BearGiver::PolarBear, true);
        let mut ctl = QuestController::new(settings);
        ctl.set_calibration(calibration(now)).unwrap();
        ctl.apply_ocr_lines(
            &lines(&[
                "Polar Pollen Drive",
                "Collect 100 Pollen (100/100)",
                "Panda Bamboo Snack",
                "Collect 100 Pollen in Bamboo Field (10/100)",
            ]),
            now,
        );
        assert_eq!(
            ctl.next_action(now),
            QuestAction::WorkObjective {
                field: "bamboo".to_owned(),
                kind: QuestWorkKind::Pollen
            }
        );
    }

    #[test]
    fn stuck_scroll_invalidates_calibration_until_recalibrated() {
        let now = 1_000;
        let mut ctl = controller(true, now);
        ctl.apply_ocr_lines(
            &lines(&["Polar Pollen Drive", "Collect 100 Pollen (0/100)"]),
            now,
        );
        assert!(matches!(
            ctl.observe_scroll(120.0),
            ScrollStepResult::Moved { .. }
        ));
        assert!(matches!(
            ctl.observe_scroll(121.0),
            ScrollStepResult::Stuck { attempts: 1, .. }
        ));
        assert!(ctl.observe_scroll(121.2).eq(&ScrollStepResult::Stuck {
            at_y: 121.2,
            attempts: 2
        }));
        assert!(ctl.calibration().is_some());
        let third = ctl.observe_scroll(121.0);
        assert!(matches!(third, ScrollStepResult::Stuck { attempts: 3, .. }));
        assert!(ctl.calibration().is_none());
        assert_eq!(ctl.next_action(now), QuestAction::CalibrateScroll);
        ctl.set_calibration(calibration(now + 10)).unwrap();
        assert_eq!(
            ctl.next_action(now + 10),
            QuestAction::WorkObjective {
                field: String::new(),
                kind: QuestWorkKind::Pollen
            }
        );
    }

    #[test]
    fn max_active_limits_work_candidates_but_not_turn_ins() {
        let now = 1_000;
        let mut settings = QuestSettings {
            enabled: true,
            max_active: 1,
            priority: QuestPriority::High,
            ..QuestSettings::default()
        };
        settings.bear_enabled.insert(BearGiver::PolarBear, true);
        let mut ctl = QuestController::new(settings);
        ctl.set_calibration(calibration(now)).unwrap();
        ctl.apply_ocr_lines(
            &lines(&[
                "Polar Pollen Drive",
                "Collect 100 Pollen (80/100)",
                "Panda Bamboo Snack",
                "Collect 100 Pollen in Bamboo Field (40/100)",
                "Black Bear Token Test",
                "Collect 10 Tokens (10/10)",
            ]),
            now,
        );
        // max_active == 1 keeps only the highest-progress incomplete quest in
        // the work queue, while the completed quest stays eligible for turn-in.
        let queued: Vec<&str> = ctl.ordered_queue().iter().map(|q| q.id.as_str()).collect();
        assert_eq!(
            queued,
            vec![
                "black_bear/black_bear_token_test",
                "polar_bear/polar_pollen_drive"
            ]
        );
        assert_eq!(
            ctl.next_action(now),
            QuestAction::TurnIn {
                giver: BearGiver::BlackBear
            }
        );
        assert!(ctl.mark_turned_in("black_bear/black_bear_token_test"));
        // Top work candidate is Polar (80%), not Panda (40%) which is parked.
        assert_eq!(
            ctl.next_action(now),
            QuestAction::WorkObjective {
                field: String::new(),
                kind: QuestWorkKind::Pollen
            }
        );
        let _ = ctl.mark_turned_in("polar_bear/polar_pollen_drive");
        // Removing the top candidate lets the parked Panda quest advance.
        assert_eq!(
            ctl.next_action(now),
            QuestAction::WorkObjective {
                field: "bamboo".to_owned(),
                kind: QuestWorkKind::Pollen
            }
        );
    }

    #[test]
    fn custom_template_and_manual_skip_controls_work() {
        let now = 1_000;
        let mut ctl = controller(true, now);
        ctl.add_template(QuestTemplate::new(
            "custom_cactus_job",
            BearGiver::BlackBear,
            "Custom Cactus Job",
            QuestWorkKind::Pollen,
            Some("cactus"),
        ));
        ctl.apply_ocr_lines(
            &lines(&[
                "Custom Cactus Job",
                "Collect 200 Pollen in Cactus Field (0/200)",
            ]),
            now,
        );
        assert_eq!(
            ctl.next_action(now),
            QuestAction::WorkObjective {
                field: "cactus".to_owned(),
                kind: QuestWorkKind::Pollen
            }
        );
        let id = "black_bear/custom_cactus_job";
        ctl.mark_skipped(id).unwrap();
        assert_eq!(
            ctl.next_action(now),
            QuestAction::Skip {
                quest_id: id.to_owned()
            }
        );
        ctl.unskip(id).unwrap();
        assert_eq!(
            ctl.next_action(now),
            QuestAction::WorkObjective {
                field: "cactus".to_owned(),
                kind: QuestWorkKind::Pollen
            }
        );
        assert!(matches!(
            ctl.mark_skipped("missing/quest"),
            Err(QuestError::UnknownQuest(_))
        ));
        ctl.set_quest_row(id, 7).unwrap();
        assert_eq!(ctl.next_action(now), QuestAction::ScrollToRow { row: 7 });
    }
}
