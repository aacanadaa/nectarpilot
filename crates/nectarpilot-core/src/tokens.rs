//! 67-class token and field-object taxonomy for Bee Swarm Simulator.
//!
//! Every class is described by clean-room metadata authored for NectarPilot:
//! a stable snake_case identifier, a human-readable label, a coarse category,
//! value flags, and a default on-screen lifespan used by age-decay scoring.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Broad semantic grouping used by filtering, overlays, and profile tuning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenCategory {
    /// Basic collectible resource tokens.
    Standard,
    /// Ability tokens that grant a buff while active.
    Buff,
    /// Marks and crit-enabling tokens.
    Mark,
    /// Blue-hive flavoured field tokens.
    Blue,
    /// Red-hive flavoured field tokens.
    Red,
    /// Colour-neutral consumable and event tokens.
    Colorless,
    /// Persistent field effects and scenery objects.
    FieldEffect,
    /// Rare, duped, or special-event tokens.
    Special,
    /// Objects that should normally be avoided or treated carefully.
    Hazard,
    /// Event objectives and loot containers.
    Objective,
}

impl TokenCategory {
    /// Stable lowercase identifier for serialization and UI keys.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Buff => "buff",
            Self::Mark => "mark",
            Self::Blue => "blue",
            Self::Red => "red",
            Self::Colorless => "colorless",
            Self::FieldEffect => "field_effect",
            Self::Special => "special",
            Self::Hazard => "hazard",
            Self::Objective => "objective",
        }
    }
}

impl std::fmt::Display for TokenCategory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Exactly 67 distinct token and field-object classes.
///
/// The variant order matches [`TokenClass::all`] and is stable for tests and
/// exported profile keys (`snake_case` identifiers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenClass {
    Honey,
    Pollen,
    Treat,
    RoyalJelly,
    Blueberry,
    Strawberry,
    Pineapple,
    SunflowerSeed,
    Ticket,
    Gumdrop,
    RedBoost,
    BlueBoost,
    WhiteBoost,
    Focus,
    Melody,
    Haste,
    Rage,
    BabyLove,
    BearMorph,
    TokenLink,
    Inspire,
    Bomb,
    BombPlus,
    BuzzBomb,
    BlueBomb,
    RedBomb,
    FuzzyBomb,
    FuzzBall,
    PreciseMark,
    TargetPractice,
    SuperCrit,
    HoneyMark,
    PollenMark,
    FestiveMark,
    Flame,
    DarkFlame,
    FlameFuel,
    Bubble,
    GoldenBubble,
    PopStar,
    TideSurge,
    GuidingStar,
    StarShower,
    ScorchingStar,
    GummyStar,
    Balloon,
    GoldenBalloon,
    SurpriseParty,
    DupedToken,
    RareToken,
    GiftedEgg,
    Egg,
    Glitter,
    Dice,
    MicroConverter,
    Oil,
    Enzymes,
    TropicalDrink,
    Tornado,
    Impale,
    ViciousSpike,
    Sprinkler,
    Bloom,
    LootDrop,
    PollenHaze,
    Coconuts,
    Firefly,
}

/// Static metadata describing one token class.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TokenClassMeta {
    pub id: &'static str,
    pub label: &'static str,
    pub category: TokenCategory,
    pub high_value: bool,
    pub duped: bool,
    pub default_lifespan_secs: f32,
}

const ALL_TOKEN_CLASSES: [TokenClass; 67] = [
    TokenClass::Honey,
    TokenClass::Pollen,
    TokenClass::Treat,
    TokenClass::RoyalJelly,
    TokenClass::Blueberry,
    TokenClass::Strawberry,
    TokenClass::Pineapple,
    TokenClass::SunflowerSeed,
    TokenClass::Ticket,
    TokenClass::Gumdrop,
    TokenClass::RedBoost,
    TokenClass::BlueBoost,
    TokenClass::WhiteBoost,
    TokenClass::Focus,
    TokenClass::Melody,
    TokenClass::Haste,
    TokenClass::Rage,
    TokenClass::BabyLove,
    TokenClass::BearMorph,
    TokenClass::TokenLink,
    TokenClass::Inspire,
    TokenClass::Bomb,
    TokenClass::BombPlus,
    TokenClass::BuzzBomb,
    TokenClass::BlueBomb,
    TokenClass::RedBomb,
    TokenClass::FuzzyBomb,
    TokenClass::FuzzBall,
    TokenClass::PreciseMark,
    TokenClass::TargetPractice,
    TokenClass::SuperCrit,
    TokenClass::HoneyMark,
    TokenClass::PollenMark,
    TokenClass::FestiveMark,
    TokenClass::Flame,
    TokenClass::DarkFlame,
    TokenClass::FlameFuel,
    TokenClass::Bubble,
    TokenClass::GoldenBubble,
    TokenClass::PopStar,
    TokenClass::TideSurge,
    TokenClass::GuidingStar,
    TokenClass::StarShower,
    TokenClass::ScorchingStar,
    TokenClass::GummyStar,
    TokenClass::Balloon,
    TokenClass::GoldenBalloon,
    TokenClass::SurpriseParty,
    TokenClass::DupedToken,
    TokenClass::RareToken,
    TokenClass::GiftedEgg,
    TokenClass::Egg,
    TokenClass::Glitter,
    TokenClass::Dice,
    TokenClass::MicroConverter,
    TokenClass::Oil,
    TokenClass::Enzymes,
    TokenClass::TropicalDrink,
    TokenClass::Tornado,
    TokenClass::Impale,
    TokenClass::ViciousSpike,
    TokenClass::Sprinkler,
    TokenClass::Bloom,
    TokenClass::LootDrop,
    TokenClass::PollenHaze,
    TokenClass::Coconuts,
    TokenClass::Firefly,
];

const fn meta_const(class: TokenClass) -> TokenClassMeta {
    use TokenCategory as C;
    use TokenClass as T;
    match class {
        T::Honey => TokenClassMeta { id: "honey", label: "Honey", category: C::Standard, high_value: false, duped: false, default_lifespan_secs: 12.0 },
        T::Pollen => TokenClassMeta { id: "pollen", label: "Pollen", category: C::Standard, high_value: false, duped: false, default_lifespan_secs: 12.0 },
        T::Treat => TokenClassMeta { id: "treat", label: "Treat", category: C::Standard, high_value: false, duped: false, default_lifespan_secs: 12.0 },
        T::RoyalJelly => TokenClassMeta { id: "royal_jelly", label: "Royal Jelly", category: C::Standard, high_value: false, duped: false, default_lifespan_secs: 12.0 },
        T::Blueberry => TokenClassMeta { id: "blueberry", label: "Blueberry", category: C::Standard, high_value: false, duped: false, default_lifespan_secs: 12.0 },
        T::Strawberry => TokenClassMeta { id: "strawberry", label: "Strawberry", category: C::Standard, high_value: false, duped: false, default_lifespan_secs: 12.0 },
        T::Pineapple => TokenClassMeta { id: "pineapple", label: "Pineapple", category: C::Standard, high_value: false, duped: false, default_lifespan_secs: 12.0 },
        T::SunflowerSeed => TokenClassMeta { id: "sunflower_seed", label: "Sunflower Seed", category: C::Standard, high_value: false, duped: false, default_lifespan_secs: 12.0 },
        T::Ticket => TokenClassMeta { id: "ticket", label: "Ticket", category: C::Standard, high_value: false, duped: false, default_lifespan_secs: 12.0 },
        T::Gumdrop => TokenClassMeta { id: "gumdrop", label: "Gumdrop", category: C::Standard, high_value: false, duped: false, default_lifespan_secs: 12.0 },
        T::RedBoost => TokenClassMeta { id: "red_boost", label: "Red Boost", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 10.0 },
        T::BlueBoost => TokenClassMeta { id: "blue_boost", label: "Blue Boost", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 10.0 },
        T::WhiteBoost => TokenClassMeta { id: "white_boost", label: "White Boost", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 10.0 },
        T::Focus => TokenClassMeta { id: "focus", label: "Focus", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 10.0 },
        T::Melody => TokenClassMeta { id: "melody", label: "Melody", category: C::Buff, high_value: true, duped: false, default_lifespan_secs: 10.0 },
        T::Haste => TokenClassMeta { id: "haste", label: "Haste", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 10.0 },
        T::Rage => TokenClassMeta { id: "rage", label: "Rage", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 10.0 },
        T::BabyLove => TokenClassMeta { id: "baby_love", label: "Baby Love", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 10.0 },
        T::BearMorph => TokenClassMeta { id: "bear_morph", label: "Bear Morph", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 10.0 },
        T::TokenLink => TokenClassMeta { id: "token_link", label: "Token Link", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 10.0 },
        T::Inspire => TokenClassMeta { id: "inspire", label: "Inspire", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 10.0 },
        T::Bomb => TokenClassMeta { id: "bomb", label: "Bomb", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 8.0 },
        T::BombPlus => TokenClassMeta { id: "bomb_plus", label: "Bomb+", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 8.0 },
        T::BuzzBomb => TokenClassMeta { id: "buzz_bomb", label: "Buzz Bomb", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 8.0 },
        T::BlueBomb => TokenClassMeta { id: "blue_bomb", label: "Blue Bomb", category: C::Blue, high_value: false, duped: false, default_lifespan_secs: 8.0 },
        T::RedBomb => TokenClassMeta { id: "red_bomb", label: "Red Bomb", category: C::Red, high_value: false, duped: false, default_lifespan_secs: 8.0 },
        T::FuzzyBomb => TokenClassMeta { id: "fuzzy_bomb", label: "Fuzzy Bomb", category: C::Buff, high_value: false, duped: false, default_lifespan_secs: 8.0 },
        T::FuzzBall => TokenClassMeta { id: "fuzz_ball", label: "Fuzz Ball", category: C::Hazard, high_value: false, duped: false, default_lifespan_secs: 6.0 },
        T::PreciseMark => TokenClassMeta { id: "precise_mark", label: "Precise Mark", category: C::Mark, high_value: true, duped: false, default_lifespan_secs: 8.0 },
        T::TargetPractice => TokenClassMeta { id: "target_practice", label: "Target Practice", category: C::Mark, high_value: true, duped: false, default_lifespan_secs: 8.0 },
        T::SuperCrit => TokenClassMeta { id: "super_crit", label: "Super Crit", category: C::Mark, high_value: true, duped: false, default_lifespan_secs: 8.0 },
        T::HoneyMark => TokenClassMeta { id: "honey_mark", label: "Honey Mark", category: C::Mark, high_value: true, duped: false, default_lifespan_secs: 8.0 },
        T::PollenMark => TokenClassMeta { id: "pollen_mark", label: "Pollen Mark", category: C::Mark, high_value: true, duped: false, default_lifespan_secs: 8.0 },
        T::FestiveMark => TokenClassMeta { id: "festive_mark", label: "Festive Mark", category: C::Mark, high_value: true, duped: false, default_lifespan_secs: 8.0 },
        T::Flame => TokenClassMeta { id: "flame", label: "Flame", category: C::FieldEffect, high_value: true, duped: false, default_lifespan_secs: 10.0 },
        T::DarkFlame => TokenClassMeta { id: "dark_flame", label: "Dark Flame", category: C::FieldEffect, high_value: true, duped: false, default_lifespan_secs: 10.0 },
        T::FlameFuel => TokenClassMeta { id: "flame_fuel", label: "Flame Fuel", category: C::FieldEffect, high_value: false, duped: false, default_lifespan_secs: 10.0 },
        T::Bubble => TokenClassMeta { id: "bubble", label: "Bubble", category: C::Blue, high_value: false, duped: false, default_lifespan_secs: 10.0 },
        T::GoldenBubble => TokenClassMeta { id: "golden_bubble", label: "Golden Bubble", category: C::Blue, high_value: true, duped: false, default_lifespan_secs: 10.0 },
        T::PopStar => TokenClassMeta { id: "pop_star", label: "Pop Star", category: C::Blue, high_value: true, duped: false, default_lifespan_secs: 10.0 },
        T::TideSurge => TokenClassMeta { id: "tide_surge", label: "Tide Surge", category: C::Blue, high_value: true, duped: false, default_lifespan_secs: 10.0 },
        T::GuidingStar => TokenClassMeta { id: "guiding_star", label: "Guiding Star", category: C::Blue, high_value: true, duped: false, default_lifespan_secs: 10.0 },
        T::StarShower => TokenClassMeta { id: "star_shower", label: "Star Shower", category: C::Red, high_value: true, duped: false, default_lifespan_secs: 10.0 },
        T::ScorchingStar => TokenClassMeta { id: "scorching_star", label: "Scorching Star", category: C::Red, high_value: true, duped: false, default_lifespan_secs: 10.0 },
        T::GummyStar => TokenClassMeta { id: "gummy_star", label: "Gummy Star", category: C::Colorless, high_value: true, duped: false, default_lifespan_secs: 10.0 },
        T::Balloon => TokenClassMeta { id: "balloon", label: "Balloon", category: C::Objective, high_value: false, duped: false, default_lifespan_secs: 20.0 },
        T::GoldenBalloon => TokenClassMeta { id: "golden_balloon", label: "Golden Balloon", category: C::Objective, high_value: true, duped: false, default_lifespan_secs: 20.0 },
        T::SurpriseParty => TokenClassMeta { id: "surprise_party", label: "Surprise Party", category: C::Special, high_value: true, duped: false, default_lifespan_secs: 12.0 },
        T::DupedToken => TokenClassMeta { id: "duped_token", label: "Duped Token", category: C::Special, high_value: true, duped: true, default_lifespan_secs: 8.0 },
        T::RareToken => TokenClassMeta { id: "rare_token", label: "Rare Token", category: C::Special, high_value: true, duped: false, default_lifespan_secs: 10.0 },
        T::GiftedEgg => TokenClassMeta { id: "gifted_egg", label: "Gifted Egg", category: C::Objective, high_value: true, duped: false, default_lifespan_secs: 30.0 },
        T::Egg => TokenClassMeta { id: "egg", label: "Egg", category: C::Objective, high_value: false, duped: false, default_lifespan_secs: 30.0 },
        T::Glitter => TokenClassMeta { id: "glitter", label: "Glitter", category: C::Colorless, high_value: false, duped: false, default_lifespan_secs: 15.0 },
        T::Dice => TokenClassMeta { id: "dice", label: "Dice", category: C::Colorless, high_value: false, duped: false, default_lifespan_secs: 15.0 },
        T::MicroConverter => TokenClassMeta { id: "micro_converter", label: "Micro Converter", category: C::Colorless, high_value: false, duped: false, default_lifespan_secs: 15.0 },
        T::Oil => TokenClassMeta { id: "oil", label: "Oil", category: C::Colorless, high_value: false, duped: false, default_lifespan_secs: 15.0 },
        T::Enzymes => TokenClassMeta { id: "enzymes", label: "Enzymes", category: C::Colorless, high_value: false, duped: false, default_lifespan_secs: 15.0 },
        T::TropicalDrink => TokenClassMeta { id: "tropical_drink", label: "Tropical Drink", category: C::Colorless, high_value: false, duped: false, default_lifespan_secs: 15.0 },
        T::Tornado => TokenClassMeta { id: "tornado", label: "Tornado", category: C::FieldEffect, high_value: false, duped: false, default_lifespan_secs: 15.0 },
        T::Impale => TokenClassMeta { id: "impale", label: "Impale", category: C::Red, high_value: true, duped: false, default_lifespan_secs: 8.0 },
        T::ViciousSpike => TokenClassMeta { id: "vicious_spike", label: "Vicious Spike", category: C::Hazard, high_value: false, duped: false, default_lifespan_secs: 8.0 },
        T::Sprinkler => TokenClassMeta { id: "sprinkler", label: "Sprinkler", category: C::FieldEffect, high_value: false, duped: false, default_lifespan_secs: 30.0 },
        T::Bloom => TokenClassMeta { id: "bloom", label: "Bloom", category: C::FieldEffect, high_value: true, duped: false, default_lifespan_secs: 20.0 },
        T::LootDrop => TokenClassMeta { id: "loot_drop", label: "Loot Drop", category: C::Objective, high_value: true, duped: false, default_lifespan_secs: 15.0 },
        T::PollenHaze => TokenClassMeta { id: "pollen_haze", label: "Pollen Haze", category: C::FieldEffect, high_value: false, duped: false, default_lifespan_secs: 15.0 },
        T::Coconuts => TokenClassMeta { id: "coconuts", label: "Coconuts", category: C::FieldEffect, high_value: false, duped: false, default_lifespan_secs: 15.0 },
        T::Firefly => TokenClassMeta { id: "firefly", label: "Firefly", category: C::FieldEffect, high_value: false, duped: false, default_lifespan_secs: 15.0 },
    }
}

/// Normalize a human-readable or camelCase identifier for tolerant lookups.
fn normalize_id(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

impl TokenClass {
    /// All 67 classes in stable order.
    pub fn all() -> &'static [TokenClass] {
        &ALL_TOKEN_CLASSES
    }

    /// Look up a class by canonical `snake_case` id, accepting tolerant aliases
    /// such as `"PreciseMark"`, `"precise-mark"`, or `"Precise Mark"`.
    pub fn from_id(id: &str) -> Option<TokenClass> {
        let needle = normalize_id(id);
        if needle.is_empty() {
            return None;
        }
        Self::all()
            .iter()
            .copied()
            .find(|class| normalize_id(class.id()) == needle)
    }

    /// Look up a class by its display label (case-insensitive).
    pub fn from_label(label: &str) -> Option<TokenClass> {
        let needle = normalize_id(label);
        if needle.is_empty() {
            return None;
        }
        Self::all()
            .iter()
            .copied()
            .find(|class| normalize_id(class.meta().label) == needle)
    }

    /// Stable canonical `snake_case` identifier.
    pub fn id(&self) -> &'static str {
        self.meta().id
    }

    /// Human-readable label.
    pub fn label(&self) -> &'static str {
        self.meta().label
    }

    /// Coarse semantic category.
    pub fn category(&self) -> TokenCategory {
        self.meta().category
    }

    /// Whether the class is considered high value by default.
    pub fn is_high_value(&self) -> bool {
        self.meta().high_value
    }

    /// Whether the class represents a duped token.
    pub fn is_duped(&self) -> bool {
        self.meta().duped
    }

    /// Default on-screen lifespan in seconds.
    pub fn default_lifespan_secs(&self) -> f32 {
        self.meta().default_lifespan_secs
    }

    /// Full static metadata record.
    pub fn meta(&self) -> TokenClassMeta {
        meta_const(*self)
    }
}

impl std::fmt::Display for TokenClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.id())
    }
}

impl std::str::FromStr for TokenClass {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_id(s).ok_or_else(|| format!("unknown token class: {s:?}"))
    }
}

/// Default registry keyed by canonical class id.
pub fn default_token_registry() -> BTreeMap<String, TokenClassMeta> {
    TokenClass::all()
        .iter()
        .map(|class| (class.id().to_owned(), class.meta()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn exactly_67_unique_token_classes() {
        let all = TokenClass::all();
        assert_eq!(all.len(), 67);
        let ids: BTreeSet<&'static str> = all.iter().map(|c| c.id()).collect();
        assert_eq!(ids.len(), 67, "token class ids must be unique");
        let labels: BTreeSet<&'static str> = all.iter().map(|c| c.label()).collect();
        assert_eq!(labels.len(), 67, "token class labels must be unique");
        assert_eq!(default_token_registry().len(), 67);
    }

    #[test]
    fn metadata_is_sane_for_every_class() {
        for class in TokenClass::all() {
            let meta = class.meta();
            assert!(!meta.id.is_empty());
            assert!(!meta.label.is_empty());
            assert!(meta.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'));
            assert!(meta.default_lifespan_secs.is_finite());
            assert!(meta.default_lifespan_secs > 0.0);
        }
        assert!(TokenClass::all().iter().any(|c| c.is_duped()));
        assert_eq!(
            TokenClass::all().iter().filter(|c| c.is_duped()).count(),
            1,
            "only DupedToken should carry the duped flag"
        );
        for category in [
            TokenCategory::Standard,
            TokenCategory::Buff,
            TokenCategory::Mark,
            TokenCategory::Blue,
            TokenCategory::Red,
            TokenCategory::Colorless,
            TokenCategory::FieldEffect,
            TokenCategory::Special,
            TokenCategory::Hazard,
            TokenCategory::Objective,
        ] {
            assert!(
                TokenClass::all().iter().any(|c| c.category() == category),
                "category {category} should be populated"
            );
        }
    }

    #[test]
    fn lookup_accepts_canonical_and_alias_forms() {
        assert_eq!(TokenClass::from_id("honey"), Some(TokenClass::Honey));
        assert_eq!(TokenClass::from_id("precise_mark"), Some(TokenClass::PreciseMark));
        assert_eq!(TokenClass::from_id("PreciseMark"), Some(TokenClass::PreciseMark));
        assert_eq!(TokenClass::from_id("precise-mark"), Some(TokenClass::PreciseMark));
        assert_eq!(TokenClass::from_id("Royal Jelly"), Some(TokenClass::RoyalJelly));
        assert_eq!(TokenClass::from_label("Golden Balloon"), Some(TokenClass::GoldenBalloon));
        assert_eq!(TokenClass::from_id("not_a_token"), None);
        assert_eq!(TokenClass::from_id(""), None);
        for class in TokenClass::all() {
            assert_eq!(TokenClass::from_id(class.id()), Some(*class));
            assert_eq!(class.id().parse::<TokenClass>().ok(), Some(*class));
        }
    }

    #[test]
    fn serde_round_trip_uses_snake_case_ids() {
        let json = serde_json::to_string(&TokenClass::RoyalJelly).unwrap();
        assert_eq!(json, "\"royal_jelly\"");
        let back: TokenClass = serde_json::from_str(&json).unwrap();
        assert_eq!(back, TokenClass::RoyalJelly);
        let registry = default_token_registry();
        let meta = registry.get("duped_token").unwrap();
        assert!(meta.duped && meta.high_value);
        assert_eq!(meta.category, TokenCategory::Special);
    }
}
