//! Dispensers, bug runs, and bosses (Wave 2).
//!
//! [`CollectScheduler`] owns cooldown tables for timed dispensers, respawning
//! bugs, and world bosses. On every tick it selects the next due action:
//!
//! 1. Bosses (time-critical world spawns).
//! 2. Dispensers in canonical [`DispenserKind`] order.
//! 3. Bugs in canonical [`BugKind`] order, filtered by per-bug `enabled`,
//!    `loot`, `min_time_secs`, and `enabled_fields`.
//!
//! Success records the claim/kill timestamp and clears failure state. Failure
//! applies exponential backoff (base × 2^(consecutive-1), capped) so a broken
//! interaction or unreachable field never hot-loops.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

/// Default failure backoff before retrying the same collect target.
pub const DEFAULT_FAILURE_BACKOFF_SECS: u64 = 30;
/// Default cap for exponential failure backoff.
pub const DEFAULT_MAX_FAILURE_BACKOFF_SECS: u64 = 600;

/// Timed dispensers / claimable world objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispenserKind {
    WealthClock,
    Blueberry,
    Strawberry,
    Coconut,
    Glue,
    RoyalJelly,
    Honeystorm,
    StickerPrinter,
    BeesmasFeast,
    Samovar,
    Stockings,
    Candles,
}

impl DispenserKind {
    /// All dispensers in canonical claim order.
    pub const ALL: [DispenserKind; 12] = [
        DispenserKind::WealthClock,
        DispenserKind::Blueberry,
        DispenserKind::Strawberry,
        DispenserKind::Coconut,
        DispenserKind::Glue,
        DispenserKind::RoyalJelly,
        DispenserKind::Honeystorm,
        DispenserKind::StickerPrinter,
        DispenserKind::BeesmasFeast,
        DispenserKind::Samovar,
        DispenserKind::Stockings,
        DispenserKind::Candles,
    ];

    /// All dispensers in canonical order.
    pub fn all() -> &'static [DispenserKind] {
        &Self::ALL
    }

    /// Stable configuration key.
    pub const fn key(self) -> &'static str {
        match self {
            DispenserKind::WealthClock => "wealth_clock",
            DispenserKind::Blueberry => "blueberry",
            DispenserKind::Strawberry => "strawberry",
            DispenserKind::Coconut => "coconut",
            DispenserKind::Glue => "glue",
            DispenserKind::RoyalJelly => "royal_jelly",
            DispenserKind::Honeystorm => "honeystorm",
            DispenserKind::StickerPrinter => "sticker_printer",
            DispenserKind::BeesmasFeast => "beesmas_feast",
            DispenserKind::Samovar => "samovar",
            DispenserKind::Stockings => "stockings",
            DispenserKind::Candles => "candles",
        }
    }

    /// Human readable name.
    pub const fn display_name(self) -> &'static str {
        match self {
            DispenserKind::WealthClock => "Wealth Clock",
            DispenserKind::Blueberry => "Blueberry Dispenser",
            DispenserKind::Strawberry => "Strawberry Dispenser",
            DispenserKind::Coconut => "Coconut Dispenser",
            DispenserKind::Glue => "Glue Dispenser",
            DispenserKind::RoyalJelly => "Royal Jelly Dispenser",
            DispenserKind::Honeystorm => "Honeystorm",
            DispenserKind::StickerPrinter => "Sticker Printer",
            DispenserKind::BeesmasFeast => "Beesmas Feast",
            DispenserKind::Samovar => "Samovar",
            DispenserKind::Stockings => "Stockings",
            DispenserKind::Candles => "Candles",
        }
    }

    /// Clean-room default cooldown table in seconds.
    pub const fn default_cooldown_secs(self) -> u64 {
        match self {
            DispenserKind::WealthClock => 1_800,
            DispenserKind::Blueberry => 3_600,
            DispenserKind::Strawberry => 3_600,
            DispenserKind::Coconut => 7_200,
            DispenserKind::Glue => 7_200,
            DispenserKind::RoyalJelly => 14_400,
            DispenserKind::Honeystorm => 3_600,
            DispenserKind::StickerPrinter => 7_200,
            DispenserKind::BeesmasFeast => 43_200,
            DispenserKind::Samovar => 43_200,
            DispenserKind::Stockings => 43_200,
            DispenserKind::Candles => 43_200,
        }
    }

    /// Parse a configuration key or display name.
    pub fn from_key(raw: &str) -> Option<Self> {
        let key = normalize_ident(raw);
        Self::ALL
            .into_iter()
            .find(|kind| kind.key() == key || normalize_ident(kind.display_name()) == key)
    }
}

fn normalize_ident(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending && !out.is_empty() {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
            pending = false;
        } else {
            pending = true;
        }
    }
    out
}

/// Bug-run targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BugKind {
    Ladybug,
    RhinoBeetle,
    Mantis,
    Spider,
    Scorpion,
    Werewolf,
}

impl BugKind {
    /// All bugs in canonical order.
    pub const ALL: [BugKind; 6] = [
        BugKind::Ladybug,
        BugKind::RhinoBeetle,
        BugKind::Mantis,
        BugKind::Spider,
        BugKind::Scorpion,
        BugKind::Werewolf,
    ];

    /// All bugs in canonical order.
    pub fn all() -> &'static [BugKind] {
        &Self::ALL
    }

    /// Stable configuration key.
    pub const fn key(self) -> &'static str {
        match self {
            BugKind::Ladybug => "ladybug",
            BugKind::RhinoBeetle => "rhino_beetle",
            BugKind::Mantis => "mantis",
            BugKind::Spider => "spider",
            BugKind::Scorpion => "scorpion",
            BugKind::Werewolf => "werewolf",
        }
    }

    /// Human readable name.
    pub const fn display_name(self) -> &'static str {
        match self {
            BugKind::Ladybug => "Ladybug",
            BugKind::RhinoBeetle => "Rhino Beetle",
            BugKind::Mantis => "Mantis",
            BugKind::Spider => "Spider",
            BugKind::Scorpion => "Scorpion",
            BugKind::Werewolf => "Werewolf",
        }
    }

    /// Clean-room default respawn timer in seconds.
    pub const fn default_respawn_secs(self) -> u64 {
        match self {
            BugKind::Ladybug => 30,
            BugKind::RhinoBeetle => 60,
            BugKind::Mantis => 60,
            BugKind::Spider => 90,
            BugKind::Scorpion => 120,
            BugKind::Werewolf => 180,
        }
    }

    /// Clean-room default fields (canonical field ids) where the bug spawns.
    pub fn default_fields(self) -> &'static [&'static str] {
        match self {
            BugKind::Ladybug => &["sunflower", "dandelion"],
            BugKind::RhinoBeetle => &["cactus"],
            BugKind::Mantis => &["bamboo"],
            BugKind::Spider => &["spider", "rose"],
            BugKind::Scorpion => &["cactus"],
            BugKind::Werewolf => &["pine_tree"],
        }
    }

    /// Parse a configuration key or display name.
    pub fn from_key(raw: &str) -> Option<Self> {
        let key = normalize_ident(raw);
        Self::ALL
            .into_iter()
            .find(|kind| kind.key() == key || normalize_ident(kind.display_name()) == key)
    }
}

/// World bosses tracked by the collect scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BossKind {
    StumpSnail,
    MondoChick,
}

impl BossKind {
    /// All bosses in canonical order.
    pub const ALL: [BossKind; 2] = [BossKind::StumpSnail, BossKind::MondoChick];

    /// All bosses in canonical order.
    pub fn all() -> &'static [BossKind] {
        &Self::ALL
    }

    /// Stable configuration key.
    pub const fn key(self) -> &'static str {
        match self {
            BossKind::StumpSnail => "stump_snail",
            BossKind::MondoChick => "mondo_chick",
        }
    }

    /// Human readable name.
    pub const fn display_name(self) -> &'static str {
        match self {
            BossKind::StumpSnail => "Stump Snail",
            BossKind::MondoChick => "Mondo Chick",
        }
    }

    /// Canonical field id where the boss is fought.
    pub const fn default_field(self) -> &'static str {
        match self {
            BossKind::StumpSnail => "stump",
            BossKind::MondoChick => "mountain_top",
        }
    }

    /// Clean-room default respawn timer in seconds.
    pub const fn default_respawn_secs(self) -> u64 {
        match self {
            BossKind::StumpSnail => 86_400,
            BossKind::MondoChick => 3_600,
        }
    }

    /// Parse a configuration key or display name.
    pub fn from_key(raw: &str) -> Option<Self> {
        let key = normalize_ident(raw);
        Self::ALL
            .into_iter()
            .find(|kind| kind.key() == key || normalize_ident(kind.display_name()) == key)
    }
}

/// Per-dispenser configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DispenserSetting {
    /// Whether this dispenser is collected.
    pub enabled: bool,
    /// Cooldown override in seconds (defaults to the built-in table).
    pub cooldown_secs: u64,
}

impl DispenserSetting {
    /// Disabled setting using the built-in cooldown.
    pub fn disabled(kind: DispenserKind) -> Self {
        Self {
            enabled: false,
            cooldown_secs: kind.default_cooldown_secs(),
        }
    }

    /// Enabled setting with an explicit cooldown.
    pub fn enabled(cooldown_secs: u64) -> Self {
        Self {
            enabled: true,
            cooldown_secs,
        }
    }
}

/// Per-bug configuration (`kill.bug_run.<bug>`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BugSetting {
    /// Whether the bug is hunted.
    pub enabled: bool,
    /// Whether loot is picked up after the kill.
    pub loot: bool,
    /// Minimum time between kills in seconds (combined with the respawn timer
    /// via `max`).
    pub min_time_secs: u32,
    /// Restrict hunting to these canonical field ids. Empty means any field
    /// (the current field if set, otherwise the bug's first native field).
    pub enabled_fields: Vec<String>,
}

impl Default for BugSetting {
    fn default() -> Self {
        Self {
            enabled: false,
            loot: true,
            min_time_secs: 0,
            enabled_fields: Vec::new(),
        }
    }
}

impl BugSetting {
    /// Enabled setting with loot on and no field restriction.
    pub fn enabled() -> Self {
        Self {
            enabled: true,
            ..Self::default()
        }
    }

    /// Set the loot flag.
    pub fn with_loot(mut self, loot: bool) -> Self {
        self.loot = loot;
        self
    }

    /// Set the minimum time between kills.
    pub fn with_min_time_secs(mut self, secs: u32) -> Self {
        self.min_time_secs = secs;
        self
    }

    /// Restrict the bug to these fields.
    pub fn with_fields(mut self, fields: &[&str]) -> Self {
        self.enabled_fields = fields.iter().map(|f| (*f).to_owned()).collect();
        self
    }
}

/// Per-boss configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BossSetting {
    /// Whether the boss is fought.
    pub enabled: bool,
    /// Whether loot is collected.
    pub loot: bool,
    /// Minimum time between kills in seconds.
    pub min_time_secs: u32,
}

impl Default for BossSetting {
    fn default() -> Self {
        Self {
            enabled: false,
            loot: true,
            min_time_secs: 0,
        }
    }
}

impl BossSetting {
    /// Enabled boss setting.
    pub fn enabled() -> Self {
        Self {
            enabled: true,
            ..Self::default()
        }
    }

    /// Set the loot flag.
    pub fn with_loot(mut self, loot: bool) -> Self {
        self.loot = loot;
        self
    }

    /// Set the minimum time between kills.
    pub fn with_min_time_secs(mut self, secs: u32) -> Self {
        self.min_time_secs = secs;
        self
    }
}

/// Scheduler configuration. Everything is disabled by default (opt-in).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CollectConfig {
    /// Per-dispenser settings.
    pub dispensers: BTreeMap<DispenserKind, DispenserSetting>,
    /// Per-bug settings.
    pub bugs: BTreeMap<BugKind, BugSetting>,
    /// Per-boss settings.
    pub bosses: BTreeMap<BossKind, BossSetting>,
    /// Base failure backoff in seconds.
    pub failure_backoff_secs: u64,
    /// Maximum failure backoff in seconds.
    pub max_failure_backoff_secs: u64,
}

impl Default for CollectConfig {
    fn default() -> Self {
        Self {
            dispensers: DispenserKind::ALL
                .into_iter()
                .map(|kind| (kind, DispenserSetting::disabled(kind)))
                .collect(),
            bugs: BugKind::ALL
                .into_iter()
                .map(|kind| (kind, BugSetting::default()))
                .collect(),
            bosses: BossKind::ALL
                .into_iter()
                .map(|kind| (kind, BossSetting::default()))
                .collect(),
            failure_backoff_secs: DEFAULT_FAILURE_BACKOFF_SECS,
            max_failure_backoff_secs: DEFAULT_MAX_FAILURE_BACKOFF_SECS,
        }
    }
}

impl CollectConfig {
    /// Validate backoff bounds.
    pub fn validate(&self) -> Result<(), CollectError> {
        if self.failure_backoff_secs == 0 {
            return Err(CollectError::InvalidConfig(
                "failure_backoff_secs must be greater than zero".to_owned(),
            ));
        }
        if self.max_failure_backoff_secs < self.failure_backoff_secs {
            return Err(CollectError::InvalidConfig(
                "max_failure_backoff_secs must be >= failure_backoff_secs".to_owned(),
            ));
        }
        Ok(())
    }

    /// Enable a dispenser with its default cooldown.
    pub fn enable_dispenser(&mut self, kind: DispenserKind) {
        let cooldown = self
            .dispensers
            .get(&kind)
            .map(|setting| setting.cooldown_secs)
            .unwrap_or_else(|| kind.default_cooldown_secs());
        self.dispensers
            .insert(kind, DispenserSetting::enabled(cooldown));
    }

    /// Enable a bug with loot, default min time, and no field restriction.
    pub fn enable_bug(&mut self, kind: BugKind) {
        self.bugs.insert(kind, BugSetting::enabled());
    }

    /// Enable a boss with default min time.
    pub fn enable_boss(&mut self, kind: BossKind) {
        self.bosses.insert(kind, BossSetting::enabled());
    }
}

/// A schedulable collect target (used for failure/backoff state).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CollectTarget {
    Dispenser(DispenserKind),
    Bug(BugKind),
    Boss(BossKind),
}

/// Action chosen by the scheduler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollectAction {
    /// Claim a dispenser.
    CollectDispenser { dispenser: DispenserKind },
    /// Travel to/fight a bug in `field` and optionally loot it.
    RunBug {
        bug: BugKind,
        field: String,
        loot: bool,
    },
    /// Fight a boss in its field.
    FightBoss { boss: BossKind, field: String },
    /// Nothing is due.
    Idle,
}

impl CollectAction {
    /// Target associated with this action (`None` for [`CollectAction::Idle`]).
    pub fn target(&self) -> Option<CollectTarget> {
        match self {
            CollectAction::CollectDispenser { dispenser } => {
                Some(CollectTarget::Dispenser(*dispenser))
            }
            CollectAction::RunBug { bug, .. } => Some(CollectTarget::Bug(*bug)),
            CollectAction::FightBoss { boss, .. } => Some(CollectTarget::Boss(*boss)),
            CollectAction::Idle => None,
        }
    }

    /// Stable string key suitable for stats/logs.
    pub fn key(&self) -> String {
        match self {
            CollectAction::CollectDispenser { dispenser } => {
                format!("dispenser:{}", dispenser.key())
            }
            CollectAction::RunBug { bug, .. } => format!("bug:{}", bug.key()),
            CollectAction::FightBoss { boss, .. } => format!("boss:{}", boss.key()),
            CollectAction::Idle => "idle".to_owned(),
        }
    }
}

/// Errors returned by collect helpers.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum CollectError {
    /// Configuration is invalid.
    #[error("invalid collect config: {0}")]
    InvalidConfig(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct TargetState {
    last_success_ms: Option<i64>,
    backoff_until_ms: i64,
    consecutive_failures: u32,
    total_failures: u32,
    successes: u64,
}

impl TargetState {
    fn success(&mut self, now_ms: i64) {
        self.last_success_ms = Some(now_ms);
        self.backoff_until_ms = 0;
        self.consecutive_failures = 0;
        self.successes = self.successes.saturating_add(1);
    }

    fn failure(&mut self, now_ms: i64, base_secs: u64, max_secs: u64) -> i64 {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        self.total_failures = self.total_failures.saturating_add(1);
        let exponent = self.consecutive_failures.saturating_sub(1).min(32);
        let factor = 1u64.checked_shl(exponent).unwrap_or(u64::MAX);
        let backoff_secs = base_secs
            .saturating_mul(factor)
            .min(max_secs.max(base_secs));
        let backoff_ms = i64::try_from(backoff_secs.saturating_mul(1_000)).unwrap_or(i64::MAX);
        self.backoff_until_ms = now_ms.saturating_add(backoff_ms);
        backoff_ms
    }
}

/// Cooldown-aware scheduler for dispensers, bug runs, and bosses.
#[derive(Debug, Clone)]
pub struct CollectScheduler {
    config: CollectConfig,
    states: BTreeMap<CollectTarget, TargetState>,
}

impl CollectScheduler {
    /// Create a scheduler. Returns an error when the backoff configuration is
    /// invalid.
    pub fn new(config: CollectConfig) -> Result<Self, CollectError> {
        config.validate()?;
        Ok(Self {
            config,
            states: BTreeMap::new(),
        })
    }

    /// Create a scheduler, clamping invalid backoff values to safe defaults
    /// instead of failing (useful when hydrating from older config files).
    pub fn with_sanitized_config(mut config: CollectConfig) -> Self {
        if config.failure_backoff_secs == 0 {
            config.failure_backoff_secs = DEFAULT_FAILURE_BACKOFF_SECS;
        }
        if config.max_failure_backoff_secs < config.failure_backoff_secs {
            config.max_failure_backoff_secs =
                DEFAULT_MAX_FAILURE_BACKOFF_SECS.max(config.failure_backoff_secs);
        }
        Self {
            config,
            states: BTreeMap::new(),
        }
    }

    /// Read-only configuration access.
    pub fn config(&self) -> &CollectConfig {
        &self.config
    }

    /// Mutable configuration access (e.g. toggling dispensers at runtime).
    pub fn config_mut(&mut self) -> &mut CollectConfig {
        &mut self.config
    }

    fn state(&self, target: CollectTarget) -> TargetState {
        self.states.get(&target).copied().unwrap_or_default()
    }

    /// Whether a target is enabled in configuration.
    pub fn is_enabled(&self, target: CollectTarget) -> bool {
        match target {
            CollectTarget::Dispenser(kind) => self
                .config
                .dispensers
                .get(&kind)
                .is_some_and(|setting| setting.enabled),
            CollectTarget::Bug(kind) => self
                .config
                .bugs
                .get(&kind)
                .is_some_and(|setting| setting.enabled),
            CollectTarget::Boss(kind) => self
                .config
                .bosses
                .get(&kind)
                .is_some_and(|setting| setting.enabled),
        }
    }

    fn base_cooldown_ms(&self, target: CollectTarget) -> i64 {
        let secs = match target {
            CollectTarget::Dispenser(kind) => self
                .config
                .dispensers
                .get(&kind)
                .map(|setting| setting.cooldown_secs)
                .unwrap_or_else(|| kind.default_cooldown_secs()),
            CollectTarget::Bug(kind) => {
                let min_time = self
                    .config
                    .bugs
                    .get(&kind)
                    .map(|setting| u64::from(setting.min_time_secs))
                    .unwrap_or(0);
                kind.default_respawn_secs().max(min_time)
            }
            CollectTarget::Boss(kind) => {
                let min_time = self
                    .config
                    .bosses
                    .get(&kind)
                    .map(|setting| u64::from(setting.min_time_secs))
                    .unwrap_or(0);
                kind.default_respawn_secs().max(min_time)
            }
        };
        i64::try_from(secs.saturating_mul(1_000)).unwrap_or(i64::MAX)
    }

    /// Absolute timestamp (ms) at which `target` becomes ready again,
    /// including any failure backoff. Returns `0` when ready immediately.
    pub fn next_ready_at(&self, target: CollectTarget) -> i64 {
        let state = self.state(target);
        let cooldown_ready = state
            .last_success_ms
            .map(|last| last.saturating_add(self.base_cooldown_ms(target)))
            .unwrap_or(0);
        cooldown_ready.max(state.backoff_until_ms)
    }

    /// Milliseconds until `target` is ready at `now_ms` (0 when already due).
    pub fn time_until_ready(&self, target: CollectTarget, now_ms: i64) -> i64 {
        (self.next_ready_at(target) - now_ms).max(0)
    }

    /// Milliseconds of failure backoff remaining at `now_ms`.
    pub fn backoff_remaining_ms(&self, target: CollectTarget, now_ms: i64) -> i64 {
        (self.state(target).backoff_until_ms - now_ms).max(0)
    }

    /// Consecutive failures recorded for a target.
    pub fn consecutive_failures(&self, target: CollectTarget) -> u32 {
        self.state(target).consecutive_failures
    }

    /// Total failures recorded for a target.
    pub fn total_failures(&self, target: CollectTarget) -> u32 {
        self.state(target).total_failures
    }

    /// Successful claims/kills recorded for a target.
    pub fn successes(&self, target: CollectTarget) -> u64 {
        self.state(target).successes
    }

    /// Last successful claim/kill timestamp for a target.
    pub fn last_success_ms(&self, target: CollectTarget) -> Option<i64> {
        self.state(target).last_success_ms
    }

    fn is_ready(&self, target: CollectTarget, now_ms: i64) -> bool {
        self.is_enabled(target) && now_ms >= self.next_ready_at(target)
    }

    /// Pick the field to hunt `bug` in given the current field. Returns `None`
    /// when the bug's `enabled_fields` do not include any field where it
    /// spawns.
    pub fn bug_field(&self, bug: BugKind, current_field: &str) -> Option<String> {
        let setting = self.config.bugs.get(&bug)?;
        let current = current_field.trim();
        if setting.enabled_fields.is_empty() {
            if !current.is_empty() {
                return Some(canonical_field_or_raw(current));
            }
            return bug.default_fields().first().map(|f| (*f).to_owned());
        }
        let enabled: Vec<String> = setting
            .enabled_fields
            .iter()
            .map(|f| canonical_field_or_raw(f))
            .collect();
        if !current.is_empty() {
            let canonical_current = canonical_field_or_raw(current);
            if enabled.contains(&canonical_current) {
                return Some(canonical_current);
            }
        }
        enabled
            .iter()
            .find(|field| bug.default_fields().contains(&field.as_str()))
            .cloned()
    }

    /// Select the next collectible action at `now_ms` while standing in
    /// `current_field`.
    pub fn next_action(&mut self, now_ms: i64, current_field: &str) -> CollectAction {
        // 1. Bosses first: world spawns are time-critical.
        for boss in BossKind::ALL {
            let target = CollectTarget::Boss(boss);
            if self.is_ready(target, now_ms) {
                return CollectAction::FightBoss {
                    boss,
                    field: boss.default_field().to_owned(),
                };
            }
        }
        // 2. Dispensers in canonical order.
        for dispenser in DispenserKind::ALL {
            let target = CollectTarget::Dispenser(dispenser);
            if self.is_ready(target, now_ms) {
                return CollectAction::CollectDispenser { dispenser };
            }
        }
        // 3. Bugs in canonical order, filtered by field constraints.
        for bug in BugKind::ALL {
            let target = CollectTarget::Bug(bug);
            if !self.is_ready(target, now_ms) {
                continue;
            }
            let Some(field) = self.bug_field(bug, current_field) else {
                continue;
            };
            let loot = self
                .config
                .bugs
                .get(&bug)
                .map(|setting| setting.loot)
                .unwrap_or(false);
            return CollectAction::RunBug { bug, field, loot };
        }
        CollectAction::Idle
    }

    /// Record a successful action: stamp the claim/kill time and clear
    /// failure state.
    pub fn mark_success(&mut self, action: &CollectAction, now_ms: i64) -> bool {
        let Some(target) = action.target() else {
            return false;
        };
        self.states.entry(target).or_default().success(now_ms);
        true
    }

    /// Record a failed action: increment failure counters and apply
    /// exponential backoff. Returns the applied backoff in milliseconds.
    pub fn mark_failure(&mut self, action: &CollectAction, now_ms: i64) -> i64 {
        let Some(target) = action.target() else {
            return 0;
        };
        self.mark_failure_for(target, now_ms)
    }

    /// Record a failure for a target directly. Returns applied backoff ms.
    pub fn mark_failure_for(&mut self, target: CollectTarget, now_ms: i64) -> i64 {
        let base = self.config.failure_backoff_secs;
        let max = self.config.max_failure_backoff_secs;
        self.states
            .entry(target)
            .or_default()
            .failure(now_ms, base, max)
    }

    /// Clear all tracked cooldown / failure state (configuration is kept).
    pub fn reset_state(&mut self) {
        self.states.clear();
    }
}

/// Map a raw field label to its canonical snake_case id when recognized,
/// otherwise return the trimmed raw value.
fn canonical_field_or_raw(raw: &str) -> String {
    let squashed: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let mut key = squashed.clone();
    for suffix in ["field", "forest", "patch"] {
        if let Some(stripped) = squashed.strip_suffix(suffix) {
            if !stripped.is_empty() {
                key = stripped.to_owned();
                break;
            }
        }
    }
    match key.as_str() {
        "bamboo" => "bamboo".to_owned(),
        "cactus" => "cactus".to_owned(),
        "clover" => "clover".to_owned(),
        "coconut" => "coconut".to_owned(),
        "dandelion" => "dandelion".to_owned(),
        "pepper" => "pepper".to_owned(),
        "pineapple" => "pineapple".to_owned(),
        "pinetree" | "pine" => "pine_tree".to_owned(),
        "pumpkin" => "pumpkin".to_owned(),
        "rose" => "rose".to_owned(),
        "spider" => "spider".to_owned(),
        "stump" => "stump".to_owned(),
        "sunflower" => "sunflower".to_owned(),
        "blueflower" => "blue_flower".to_owned(),
        "mountaintop" | "mountain" => "mountain_top".to_owned(),
        _ => raw.trim().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;

    const T0: i64 = 1_000_000;

    fn scheduler(config: CollectConfig) -> CollectScheduler {
        CollectScheduler::new(config).unwrap()
    }

    #[test]
    fn dispenser_table_has_unique_keys_and_clean_room_cooldowns() {
        assert_eq!(DispenserKind::ALL.len(), 12);
        let mut keys = std::collections::BTreeSet::new();
        for kind in DispenserKind::ALL {
            assert!(keys.insert(kind.key()), "duplicate key {}", kind.key());
            assert_eq!(DispenserKind::from_key(kind.key()), Some(kind));
            assert_eq!(DispenserKind::from_key(kind.display_name()), Some(kind));
            assert!(kind.default_cooldown_secs() > 0);
        }
        assert_eq!(DispenserKind::WealthClock.default_cooldown_secs(), 1_800);
        assert_eq!(DispenserKind::RoyalJelly.default_cooldown_secs(), 14_400);
        assert_eq!(DispenserKind::BeesmasFeast.default_cooldown_secs(), 43_200);
        assert_eq!(DispenserKind::Candles.default_cooldown_secs(), 43_200);
        assert_eq!(DispenserKind::from_key("unknown"), None);
    }

    #[test]
    fn bug_and_boss_tables_expose_respawns_and_fields() {
        assert_eq!(BugKind::ALL.len(), 6);
        for bug in BugKind::ALL {
            assert_eq!(BugKind::from_key(bug.key()), Some(bug));
            assert_eq!(BugKind::from_key(bug.display_name()), Some(bug));
            assert!(bug.default_respawn_secs() > 0);
            assert!(!bug.default_fields().is_empty());
        }
        assert_eq!(
            BugKind::Ladybug.default_fields(),
            &["sunflower", "dandelion"]
        );
        assert_eq!(BugKind::Werewolf.default_fields(), &["pine_tree"]);
        assert_eq!(BugKind::Werewolf.default_respawn_secs(), 180);
        assert_eq!(
            BugKind::from_key("Rhino Beetle"),
            Some(BugKind::RhinoBeetle)
        );
        assert_eq!(BugKind::from_key("nope"), None);

        assert_eq!(BossKind::ALL.len(), 2);
        assert_eq!(BossKind::StumpSnail.default_field(), "stump");
        assert_eq!(BossKind::MondoChick.default_field(), "mountain_top");
        for boss in BossKind::ALL {
            assert_eq!(BossKind::from_key(boss.key()), Some(boss));
            assert!(boss.default_respawn_secs() > 0);
        }
    }

    #[test]
    fn default_config_is_fully_disabled() {
        let config = CollectConfig::default();
        assert_eq!(config.dispensers.len(), 12);
        assert_eq!(config.bugs.len(), 6);
        assert_eq!(config.bosses.len(), 2);
        assert!(config.dispensers.values().all(|setting| !setting.enabled));
        assert!(config.bugs.values().all(|setting| !setting.enabled));
        assert!(config.bosses.values().all(|setting| !setting.enabled));
        config.validate().unwrap();

        // A default-serialized config is also disabled.
        let parsed: CollectConfig = serde_json::from_str("{}").unwrap();
        assert!(!parsed.dispensers[&DispenserKind::WealthClock].enabled);
        assert_eq!(
            parsed.dispensers[&DispenserKind::WealthClock].cooldown_secs,
            1_800
        );

        let mut sched = scheduler(config);
        assert_eq!(sched.next_action(T0, "sunflower"), CollectAction::Idle);
    }

    #[test]
    fn dispenser_cooldown_lifecycle() {
        let mut config = CollectConfig::default();
        config.enable_dispenser(DispenserKind::WealthClock);
        let mut sched = scheduler(config);
        let target = CollectTarget::Dispenser(DispenserKind::WealthClock);

        // Enabled and never claimed: due immediately.
        let action = sched.next_action(T0, "");
        assert_eq!(
            action,
            CollectAction::CollectDispenser {
                dispenser: DispenserKind::WealthClock
            }
        );
        assert_eq!(action.key(), "dispenser:wealth_clock");
        assert_eq!(action.target(), Some(target));

        assert!(sched.mark_success(&action, T0));
        assert_eq!(sched.successes(target), 1);
        assert_eq!(sched.last_success_ms(target), Some(T0));
        // 30 minutes later (1_800 s) minus 1 ms: still cooling down.
        assert_eq!(sched.next_action(T0 + 1_799_999, ""), CollectAction::Idle);
        assert_eq!(sched.time_until_ready(target, T0 + 1_800_000), 0);
        assert_eq!(sched.time_until_ready(target, T0), 1_800_000);
        // Exactly at cooldown: due again.
        assert_eq!(
            sched.next_action(T0 + 1_800_000, ""),
            CollectAction::CollectDispenser {
                dispenser: DispenserKind::WealthClock
            }
        );
        assert!(sched.mark_success(&action, T0 + 1_800_000));
        assert_eq!(sched.successes(target), 2);
    }

    #[test]
    fn canonical_priority_is_boss_then_dispenser_then_bug() {
        let mut config = CollectConfig::default();
        config.enable_boss(BossKind::MondoChick);
        config.enable_dispenser(DispenserKind::Strawberry);
        config.enable_dispenser(DispenserKind::Blueberry);
        config.enable_bug(BugKind::Ladybug);
        let mut sched = scheduler(config);

        let first = sched.next_action(T0, "sunflower");
        assert_eq!(
            first,
            CollectAction::FightBoss {
                boss: BossKind::MondoChick,
                field: "mountain_top".to_owned()
            }
        );
        sched.mark_success(&first, T0);
        // Boss is now cooling down: dispensers next, Blueberry before Strawberry.
        let second = sched.next_action(T0, "sunflower");
        assert_eq!(
            second,
            CollectAction::CollectDispenser {
                dispenser: DispenserKind::Blueberry
            }
        );
        sched.mark_success(&second, T0);
        let third = sched.next_action(T0, "sunflower");
        assert_eq!(
            third,
            CollectAction::CollectDispenser {
                dispenser: DispenserKind::Strawberry
            }
        );
        sched.mark_success(&third, T0);
        let fourth = sched.next_action(T0, "sunflower");
        assert_eq!(
            fourth,
            CollectAction::RunBug {
                bug: BugKind::Ladybug,
                field: "sunflower".to_owned(),
                loot: true
            }
        );
        sched.mark_success(&fourth, T0);
        assert_eq!(sched.next_action(T0, "sunflower"), CollectAction::Idle);
        // Boss (defeated at T0) is ready again after its 1h respawn.
        assert_eq!(
            sched.next_action(T0 + 3_600_000, "sunflower"),
            CollectAction::FightBoss {
                boss: BossKind::MondoChick,
                field: "mountain_top".to_owned()
            }
        );
    }

    #[test]
    fn bug_field_filtering_respects_enabled_fields_and_native_fields() {
        let mut config = CollectConfig::default();
        // Ladybug natively spawns in sunflower/dandelion.
        config.bugs.insert(
            BugKind::Ladybug,
            BugSetting::enabled().with_fields(&["rose", "dandelion", "sunflower"]),
        );
        let sched = scheduler(config);
        // Current field enabled: stay.
        assert_eq!(
            sched.bug_field(BugKind::Ladybug, "dandelion").as_deref(),
            Some("dandelion")
        );
        assert_eq!(
            sched
                .bug_field(BugKind::Ladybug, "Sunflower Field")
                .as_deref(),
            Some("sunflower")
        );
        // The current field stays selected whenever it is in enabled_fields,
        // even for fields outside the bug's native list (user opt-in).
        assert_eq!(
            sched.bug_field(BugKind::Ladybug, "rose").as_deref(),
            Some("rose")
        );
        // Current field not enabled: pick the first enabled field native to
        // the bug (dandelion is native, rose is not).
        assert_eq!(
            sched.bug_field(BugKind::Ladybug, "clover").as_deref(),
            Some("dandelion")
        );
        // Current field empty: same fallback.
        assert_eq!(
            sched.bug_field(BugKind::Ladybug, "").as_deref(),
            Some("dandelion")
        );

        // No intersection with native fields: bug is skipped.
        let mut config = CollectConfig::default();
        config.bugs.insert(
            BugKind::Mantis,
            BugSetting::enabled().with_fields(&["rose"]),
        );
        config.enable_bug(BugKind::Ladybug);
        let mut sched = scheduler(config);
        // Current field enabled: stays there even if not native.
        assert_eq!(
            sched.bug_field(BugKind::Mantis, "rose").as_deref(),
            Some("rose")
        );
        // No enabled field intersects the bug's native fields → skipped.
        assert_eq!(sched.bug_field(BugKind::Mantis, "clover"), None);
        // Ladybug has no field restriction: uses the current field, or the
        // first native field when the current field is unknown.
        let action = sched.next_action(T0, "rose");
        assert_eq!(
            action,
            CollectAction::RunBug {
                bug: BugKind::Ladybug,
                field: "rose".to_owned(),
                loot: true
            }
        );
        assert_eq!(
            sched.next_action(T0, ""),
            CollectAction::RunBug {
                bug: BugKind::Ladybug,
                field: "sunflower".to_owned(),
                loot: true
            }
        );
    }

    #[test]
    fn bug_loot_min_time_and_disabled_bugs_are_honoured() {
        let mut config = CollectConfig::default();
        config.bugs.insert(
            BugKind::Werewolf,
            BugSetting::enabled()
                .with_loot(false)
                .with_min_time_secs(600),
        );
        config.bugs.insert(
            BugKind::Spider,
            BugSetting {
                enabled: false,
                ..BugSetting::enabled()
            },
        );
        let mut sched = scheduler(config);
        let target = CollectTarget::Bug(BugKind::Werewolf);
        let action = sched.next_action(T0, "");
        assert_eq!(
            action,
            CollectAction::RunBug {
                bug: BugKind::Werewolf,
                field: "pine_tree".to_owned(),
                loot: false
            }
        );
        sched.mark_success(&action, T0);
        // min_time_secs (600) overrides the default 180s respawn.
        assert_eq!(sched.next_action(T0 + 599_999, ""), CollectAction::Idle);
        assert_eq!(
            sched.next_action(T0 + 600_000, ""),
            CollectAction::RunBug {
                bug: BugKind::Werewolf,
                field: "pine_tree".to_owned(),
                loot: false
            }
        );
        assert_eq!(sched.next_ready_at(target), T0 + 600_000);
        assert_eq!(sched.successes(target), 1);

        // Disabled spider is never selected.
        assert!(!sched.config().bugs[&BugKind::Spider].enabled);
    }

    #[test]
    fn failure_applies_capped_exponential_backoff_and_success_resets_it() {
        let mut config = CollectConfig::default();
        config.failure_backoff_secs = 10;
        config.max_failure_backoff_secs = 50;
        config.enable_dispenser(DispenserKind::Glue);
        let mut sched = scheduler(config);
        let action = CollectAction::CollectDispenser {
            dispenser: DispenserKind::Glue,
        };
        let target = CollectTarget::Dispenser(DispenserKind::Glue);

        let backoff1 = sched.mark_failure(&action, T0);
        assert_eq!(backoff1, 10_000);
        assert_eq!(sched.consecutive_failures(target), 1);
        assert_eq!(sched.total_failures(target), 1);
        assert_eq!(sched.backoff_remaining_ms(target, T0 + 4_000), 6_000);
        // Still backing off.
        assert_eq!(sched.next_action(T0 + 9_999, ""), CollectAction::Idle);
        // Backoff elapsed: due again.
        assert_eq!(sched.next_action(T0 + 10_000, ""), action);

        // Second consecutive failure doubles: 20s.
        let backoff2 = sched.mark_failure(&action, T0 + 10_000);
        assert_eq!(backoff2, 20_000);
        assert_eq!(sched.consecutive_failures(target), 2);
        // Third: 40s. Fourth: capped at 50s. Fifth: still capped.
        assert_eq!(sched.mark_failure_for(target, T0 + 30_000), 40_000);
        assert_eq!(sched.mark_failure_for(target, T0 + 70_000), 50_000);
        assert_eq!(sched.mark_failure_for(target, T0 + 120_000), 50_000);
        assert_eq!(sched.total_failures(target), 5);

        // Success clears consecutive failures and backoff.
        assert!(sched.mark_success(&action, T0 + 170_000));
        assert_eq!(sched.consecutive_failures(target), 0);
        assert_eq!(sched.total_failures(target), 5);
        assert_eq!(sched.backoff_remaining_ms(target, T0 + 170_000), 0);
        // Next failure starts back at the base backoff.
        assert_eq!(sched.mark_failure(&action, T0 + 200_000), 10_000);

        // Idle actions are ignored.
        assert!(!sched.mark_success(&CollectAction::Idle, T0));
        assert_eq!(sched.mark_failure(&CollectAction::Idle, T0), 0);
    }

    #[test]
    fn boss_min_time_extends_respawn_and_failure_backoff_applies() {
        let mut config = CollectConfig::default();
        config.bosses.insert(
            BossKind::StumpSnail,
            BossSetting::enabled()
                .with_min_time_secs(100_000)
                .with_loot(false),
        );
        let mut sched = scheduler(config);
        let action = CollectAction::FightBoss {
            boss: BossKind::StumpSnail,
            field: "stump".to_owned(),
        };
        assert_eq!(sched.next_action(T0, ""), action);
        assert_eq!(sched.mark_failure(&action, T0), 30_000);
        assert_eq!(sched.next_action(T0 + 29_999, ""), CollectAction::Idle);
        assert_eq!(sched.next_action(T0 + 30_000, ""), action);
        sched.mark_success(&action, T0 + 30_000);
        // min_time (100_000s) wins over the default 86_400s respawn.
        assert_eq!(
            sched.next_action(T0 + 30_000 + 99_999_999, ""),
            CollectAction::Idle
        );
        assert_eq!(sched.next_action(T0 + 30_000 + 100_000_000, ""), action);
    }

    #[test]
    fn invalid_backoff_config_is_rejected_and_sanitizer_recovers() {
        let mut config = CollectConfig::default();
        config.failure_backoff_secs = 0;
        assert!(matches!(
            CollectScheduler::new(config.clone()),
            Err(CollectError::InvalidConfig(_))
        ));
        let sanitized = CollectScheduler::with_sanitized_config(config);
        assert_eq!(
            sanitized.config().failure_backoff_secs,
            DEFAULT_FAILURE_BACKOFF_SECS
        );

        let mut config = CollectConfig::default();
        config.failure_backoff_secs = 100;
        config.max_failure_backoff_secs = 50;
        assert!(CollectScheduler::new(config.clone()).is_err());
        let sanitized = CollectScheduler::with_sanitized_config(config);
        assert!(sanitized.config().max_failure_backoff_secs >= 100);
    }

    #[test]
    fn config_round_trips_through_json_and_reset_state_clears_cooldowns() {
        let mut config = CollectConfig::default();
        config.enable_dispenser(DispenserKind::Coconut);
        config.bugs.insert(
            BugKind::Mantis,
            BugSetting::enabled()
                .with_loot(false)
                .with_fields(&["bamboo"]),
        );
        config.enable_boss(BossKind::StumpSnail);
        let json = serde_json::to_string(&config).unwrap();
        let parsed: CollectConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, config);

        let mut sched = scheduler(config);
        let action = sched.next_action(T0, "bamboo");
        assert_eq!(
            action,
            CollectAction::FightBoss {
                boss: BossKind::StumpSnail,
                field: "stump".to_owned()
            }
        );
        sched.mark_success(&action, T0);
        sched.mark_failure(
            &CollectAction::CollectDispenser {
                dispenser: DispenserKind::Coconut,
            },
            T0,
        );
        assert_ne!(sched.next_action(T0, "bamboo"), action);
        sched.reset_state();
        assert_eq!(sched.next_action(T0, "bamboo"), action);
        assert_eq!(
            sched.successes(CollectTarget::Boss(BossKind::StumpSnail)),
            0
        );
    }

    #[test]
    fn all_bug_kinds_round_trip_and_runtime_enable_helpers_work() {
        for bug in BugKind::ALL {
            let json = serde_json::to_string(&bug).unwrap();
            let parsed: BugKind = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, bug);
        }
        for dispenser in DispenserKind::ALL {
            let json = serde_json::to_string(&dispenser).unwrap();
            let parsed: DispenserKind = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, dispenser);
        }
        let mut config = CollectConfig::default();
        config.enable_bug(BugKind::Spider);
        config.enable_boss(BossKind::StumpSnail);
        let mut sched = scheduler(config);
        sched.config_mut().enable_dispenser(DispenserKind::Candles);
        assert_eq!(
            sched.next_action(T0, "spider"),
            CollectAction::FightBoss {
                boss: BossKind::StumpSnail,
                field: "stump".to_owned()
            }
        );
        let targets = [
            CollectTarget::Dispenser(DispenserKind::Candles),
            CollectTarget::Bug(BugKind::Spider),
            CollectTarget::Boss(BossKind::StumpSnail),
        ];
        assert!(targets.iter().all(|target| sched.is_enabled(*target)));
    }
}
