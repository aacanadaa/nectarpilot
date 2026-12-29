//! Auto Field Boost, HQ boosters, sticker stack, 7-slot hotbar, and auto-jelly
//! (Wave 2).
//!
//! * [`AutoFieldBoostController`] — dice / glitter / booster usage caps,
//!   `boost_every_secs` rate limit, and runtime state (`active`,
//!   `target_field`, `dice_used`, `glitter_used`, `last_method`,
//!   `deactivated_reason`).
//! * [`HqBoosterController`] — red / blue / mountain HQ boosters with
//!   per-kind cooldowns, `gather_boosted_field`, `stagger_boosts`, and
//!   `restricted_fields`.
//! * [`StickerStackController`] — ticket / sticker cycles every
//!   `stack_time_secs` (default 4200 s) with `interrupt` and `auto_detect`.
//! * [`HotbarScheduler`] — 7 hotbar slots (`1..=7`) with item bindings and
//!   per-slot interval/cooldown, emitting [`HotbarAction::UseSlot`].
//! * [`AutoJellyController`] — evaluates rolled bee / mutation / gifted /
//!   mythic observations against stop criteria and enforces a hard safety cap
//!   on the number of royal jellies that may ever be spent.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

// ===========================================================================
// Auto Field Boost
// ===========================================================================

/// Default interval between auto field boosts.
pub const DEFAULT_BOOST_EVERY_SECS: u32 = 750;
/// Maximum allowed boost limits.
pub const MAX_BOOST_LIMIT: u32 = 1_000;

/// Auto Field Boost configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoFieldBoostConfig {
    /// Master enable flag.
    pub enabled: bool,
    /// Allow using dice.
    pub use_dice: bool,
    /// Allow using glitter.
    pub use_glitter: bool,
    /// Allow using a booster.
    pub use_booster: bool,
    /// Maximum dice uses (`0` = unlimited).
    pub dice_limit: u32,
    /// Maximum glitter uses (`0` = unlimited).
    pub glitter_limit: u32,
    /// Enforce the total [`Self::boost_limit`].
    pub enable_boost_limit: bool,
    /// Maximum total boosts when [`Self::enable_boost_limit`] is set.
    pub boost_limit: u32,
    /// Minimum interval between boosts in seconds.
    pub boost_every_secs: u32,
}

impl Default for AutoFieldBoostConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            use_dice: true,
            use_glitter: true,
            use_booster: true,
            dice_limit: 0,
            glitter_limit: 0,
            enable_boost_limit: false,
            boost_limit: 0,
            boost_every_secs: DEFAULT_BOOST_EVERY_SECS,
        }
    }
}

impl AutoFieldBoostConfig {
    /// Validate interval and limit bounds.
    pub fn validate(&self) -> Result<(), BoostError> {
        if !(1..=86_400).contains(&self.boost_every_secs) {
            return Err(BoostError::InvalidConfig(
                "boost_every_secs must be between 1 and 86400".to_owned(),
            ));
        }
        if self.dice_limit > MAX_BOOST_LIMIT
            || self.glitter_limit > MAX_BOOST_LIMIT
            || self.boost_limit > MAX_BOOST_LIMIT
        {
            return Err(BoostError::InvalidConfig(
                "boost limits must be <= 1000".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Available boost consumables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BoostInventory {
    pub dice: u32,
    pub glitter: u32,
    pub booster: u32,
}

impl BoostInventory {
    /// Construct an inventory snapshot.
    pub fn new(dice: u32, glitter: u32, booster: u32) -> Self {
        Self {
            dice,
            glitter,
            booster,
        }
    }
}

/// Boost method selected by the auto field boost controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoBoostMethod {
    Dice,
    Glitter,
    Booster,
}

impl AutoBoostMethod {
    /// Stable key.
    pub const fn key(self) -> &'static str {
        match self {
            AutoBoostMethod::Dice => "dice",
            AutoBoostMethod::Glitter => "glitter",
            AutoBoostMethod::Booster => "booster",
        }
    }

    /// Human readable name.
    pub const fn display_name(self) -> &'static str {
        match self {
            AutoBoostMethod::Dice => "Dice",
            AutoBoostMethod::Glitter => "Glitter",
            AutoBoostMethod::Booster => "Booster",
        }
    }
}

/// Why auto field boost deactivated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoostDeactivatedReason {
    /// Configuration disabled the feature.
    Disabled,
    /// The total `boost_limit` was reached.
    BoostLimitReached,
    /// No `use_*` method flags are enabled.
    NoMethodsEnabled,
    /// Every enabled method reached its per-method limit.
    AllLimitsReached,
    /// Enabled methods have no supporting resources in inventory.
    NoResources,
    /// The last selected method failed to apply.
    MethodFailed,
}

impl BoostDeactivatedReason {
    /// Stable key suitable for runtime state (`deactivated_reason`).
    pub const fn key(self) -> &'static str {
        match self {
            BoostDeactivatedReason::Disabled => "disabled",
            BoostDeactivatedReason::BoostLimitReached => "boost_limit_reached",
            BoostDeactivatedReason::NoMethodsEnabled => "no_methods_enabled",
            BoostDeactivatedReason::AllLimitsReached => "all_limits_reached",
            BoostDeactivatedReason::NoResources => "no_resources",
            BoostDeactivatedReason::MethodFailed => "method_failed",
        }
    }

    /// Human readable description.
    pub const fn display_name(self) -> &'static str {
        match self {
            BoostDeactivatedReason::Disabled => "Auto field boost disabled",
            BoostDeactivatedReason::BoostLimitReached => "Boost limit reached",
            BoostDeactivatedReason::NoMethodsEnabled => "No boost methods enabled",
            BoostDeactivatedReason::AllLimitsReached => "All boost method limits reached",
            BoostDeactivatedReason::NoResources => "No boost items available",
            BoostDeactivatedReason::MethodFailed => "Boost method failed",
        }
    }
}

/// Actions emitted by [`AutoFieldBoostController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoBoostAction {
    UseDice { field: String },
    UseGlitter { field: String },
    UseBooster { field: String },
    Wait { wait_ms: i64 },
    Deactivated { reason: BoostDeactivatedReason },
    Idle,
}

/// Errors shared by the boost controllers.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BoostError {
    /// Configuration invalid.
    #[error("invalid boost config: {0}")]
    InvalidConfig(String),
}

/// Auto Field Boost controller.
#[derive(Debug, Clone)]
pub struct AutoFieldBoostController {
    config: AutoFieldBoostConfig,
    active: bool,
    target_field: String,
    dice_used: u32,
    glitter_used: u32,
    booster_used: u32,
    last_method: Option<AutoBoostMethod>,
    deactivated_reason: Option<BoostDeactivatedReason>,
    last_boost_at_ms: Option<i64>,
    boost_count: u32,
    announced_reason: Option<BoostDeactivatedReason>,
    last_inventory: Option<BoostInventory>,
    remaining_inventory: BoostInventory,
}

impl AutoFieldBoostController {
    /// Create a controller, validating the configuration.
    pub fn new(config: AutoFieldBoostConfig) -> Result<Self, BoostError> {
        config.validate()?;
        Ok(Self {
            config,
            active: false,
            target_field: String::new(),
            dice_used: 0,
            glitter_used: 0,
            booster_used: 0,
            last_method: None,
            deactivated_reason: None,
            last_boost_at_ms: None,
            boost_count: 0,
            announced_reason: None,
            last_inventory: None,
            remaining_inventory: BoostInventory::default(),
        })
    }

    /// Read-only configuration.
    pub fn config(&self) -> &AutoFieldBoostConfig {
        &self.config
    }

    /// Mutable configuration (caller keeps it valid).
    pub fn config_mut(&mut self) -> &mut AutoFieldBoostConfig {
        &mut self.config
    }

    /// Whether a boost is currently considered active.
    pub fn active(&self) -> bool {
        self.active
    }

    /// Field targeted by the current/last boost.
    pub fn target_field(&self) -> &str {
        &self.target_field
    }

    /// Dice uses.
    pub fn dice_used(&self) -> u32 {
        self.dice_used
    }

    /// Glitter uses.
    pub fn glitter_used(&self) -> u32 {
        self.glitter_used
    }

    /// Booster uses.
    pub fn booster_used(&self) -> u32 {
        self.booster_used
    }

    /// Total boosts (dice + glitter + booster).
    pub fn total_used(&self) -> u32 {
        self.dice_used
            .saturating_add(self.glitter_used)
            .saturating_add(self.booster_used)
    }

    /// Last selected boost method.
    pub fn last_method(&self) -> Option<AutoBoostMethod> {
        self.last_method
    }

    /// Reason the controller last deactivated.
    pub fn deactivated_reason(&self) -> Option<BoostDeactivatedReason> {
        self.deactivated_reason
    }

    /// Timestamp of the last boost selection.
    pub fn last_boost_at_ms(&self) -> Option<i64> {
        self.last_boost_at_ms
    }

    /// Number of boosts selected since creation / reset.
    pub fn boost_count(&self) -> u32 {
        self.boost_count
    }

    /// Enable or disable the controller.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.config.enabled = enabled;
        if !enabled {
            self.active = false;
        }
    }

    /// Clear usage counters and state (configuration is kept).
    pub fn reset_counts(&mut self) {
        self.active = false;
        self.target_field.clear();
        self.dice_used = 0;
        self.glitter_used = 0;
        self.booster_used = 0;
        self.last_method = None;
        self.deactivated_reason = None;
        self.last_boost_at_ms = None;
        self.boost_count = 0;
        self.announced_reason = None;
        self.last_inventory = None;
        self.remaining_inventory = BoostInventory::default();
    }

    /// Adopt a new inventory snapshot from the caller when it differs from the
    /// previous one; identical snapshots keep the locally decremented
    /// remaining supply.
    fn sync_inventory(&mut self, inventory: BoostInventory) {
        if self.last_inventory != Some(inventory) {
            self.last_inventory = Some(inventory);
            self.remaining_inventory = inventory;
        }
    }

    /// Remaining boost items known to the controller (after local reservations).
    pub fn remaining_inventory(&self) -> BoostInventory {
        self.remaining_inventory
    }

    fn deactivate(&mut self, reason: BoostDeactivatedReason) -> AutoBoostAction {
        self.active = false;
        self.deactivated_reason = Some(reason);
        if self.announced_reason == Some(reason) {
            AutoBoostAction::Idle
        } else {
            self.announced_reason = Some(reason);
            AutoBoostAction::Deactivated { reason }
        }
    }

    fn method_under_limit(&self, method: AutoBoostMethod) -> bool {
        match method {
            AutoBoostMethod::Dice => {
                self.config.dice_limit == 0 || self.dice_used < self.config.dice_limit
            }
            AutoBoostMethod::Glitter => {
                self.config.glitter_limit == 0 || self.glitter_used < self.config.glitter_limit
            }
            AutoBoostMethod::Booster => true,
        }
    }

    fn method_enabled(&self, method: AutoBoostMethod) -> bool {
        match method {
            AutoBoostMethod::Dice => self.config.use_dice,
            AutoBoostMethod::Glitter => self.config.use_glitter,
            AutoBoostMethod::Booster => self.config.use_booster,
        }
    }

    fn method_in_inventory(inventory: &BoostInventory, method: AutoBoostMethod) -> bool {
        match method {
            AutoBoostMethod::Dice => inventory.dice > 0,
            AutoBoostMethod::Glitter => inventory.glitter > 0,
            AutoBoostMethod::Booster => inventory.booster > 0,
        }
    }

    /// Decide the next auto field boost action.
    ///
    /// Selection order is **Booster → Dice → Glitter**. The controller counts a
    /// method as used as soon as it returns a `Use*` action; if the action
    /// fails, call [`Self::on_boost_failed`] to roll the reservation back.
    pub fn next_action(
        &mut self,
        field: &str,
        inventory: &BoostInventory,
        now_ms: i64,
    ) -> AutoBoostAction {
        let field = field.trim();
        if !self.config.enabled {
            return self.deactivate(BoostDeactivatedReason::Disabled);
        }
        if field.is_empty() {
            return AutoBoostAction::Idle;
        }
        self.sync_inventory(*inventory);
        if self.config.enable_boost_limit && self.total_used() >= self.config.boost_limit {
            return self.deactivate(BoostDeactivatedReason::BoostLimitReached);
        }
        if self.active {
            // A boost is already running; wait for `on_boost_ended`.
            return AutoBoostAction::Idle;
        }
        if let Some(last) = self.last_boost_at_ms {
            let interval_ms = i64::from(self.config.boost_every_secs).saturating_mul(1_000);
            let next_allowed = last.saturating_add(interval_ms);
            if now_ms < next_allowed {
                return AutoBoostAction::Wait {
                    wait_ms: next_allowed - now_ms,
                };
            }
        }
        let methods = [
            AutoBoostMethod::Booster,
            AutoBoostMethod::Dice,
            AutoBoostMethod::Glitter,
        ];
        let any_enabled = methods.iter().any(|method| self.method_enabled(*method));
        if !any_enabled {
            return self.deactivate(BoostDeactivatedReason::NoMethodsEnabled);
        }
        for method in methods {
            if !self.method_enabled(method)
                || !self.method_under_limit(method)
                || !Self::method_in_inventory(&self.remaining_inventory, method)
            {
                continue;
            }
            match method {
                AutoBoostMethod::Booster => {
                    self.booster_used = self.booster_used.saturating_add(1);
                    self.remaining_inventory.booster =
                        self.remaining_inventory.booster.saturating_sub(1);
                }
                AutoBoostMethod::Dice => {
                    self.dice_used = self.dice_used.saturating_add(1);
                    self.remaining_inventory.dice = self.remaining_inventory.dice.saturating_sub(1);
                }
                AutoBoostMethod::Glitter => {
                    self.glitter_used = self.glitter_used.saturating_add(1);
                    self.remaining_inventory.glitter =
                        self.remaining_inventory.glitter.saturating_sub(1);
                }
            }
            self.active = true;
            self.target_field = field.to_owned();
            self.last_method = Some(method);
            self.last_boost_at_ms = Some(now_ms);
            self.boost_count = self.boost_count.saturating_add(1);
            self.deactivated_reason = None;
            self.announced_reason = None;
            let target = field.to_owned();
            return match method {
                AutoBoostMethod::Booster => AutoBoostAction::UseBooster { field: target },
                AutoBoostMethod::Dice => AutoBoostAction::UseDice { field: target },
                AutoBoostMethod::Glitter => AutoBoostAction::UseGlitter { field: target },
            };
        }
        // No method could fire. Distinguish exhausted limits from empty bags.
        let remaining = self.remaining_inventory;
        let any_inventory_for_enabled = methods.iter().any(|method| {
            self.method_enabled(*method) && Self::method_in_inventory(&remaining, *method)
        });
        if any_inventory_for_enabled {
            self.deactivate(BoostDeactivatedReason::AllLimitsReached)
        } else {
            self.deactivate(BoostDeactivatedReason::NoResources)
        }
    }

    /// Notify the controller that the active boost ended (the caller may now
    /// ask for the next boost once the rate limit allows).
    pub fn on_boost_ended(&mut self) {
        self.active = false;
    }

    /// Roll back the last reserved boost after it failed to apply. Returns
    /// `true` when a reservation was reverted.
    pub fn on_boost_failed(&mut self) -> bool {
        if !self.active {
            return false;
        }
        match self.last_method {
            Some(AutoBoostMethod::Dice) => {
                self.dice_used = self.dice_used.saturating_sub(1);
                self.remaining_inventory.dice = self.remaining_inventory.dice.saturating_add(1);
            }
            Some(AutoBoostMethod::Glitter) => {
                self.glitter_used = self.glitter_used.saturating_sub(1);
                self.remaining_inventory.glitter =
                    self.remaining_inventory.glitter.saturating_add(1);
            }
            Some(AutoBoostMethod::Booster) => {
                self.booster_used = self.booster_used.saturating_sub(1);
                self.remaining_inventory.booster =
                    self.remaining_inventory.booster.saturating_add(1);
            }
            None => {}
        }
        self.active = false;
        self.last_boost_at_ms = None;
        self.boost_count = self.boost_count.saturating_sub(1);
        self.deactivated_reason = Some(BoostDeactivatedReason::MethodFailed);
        self.announced_reason = None;
        true
    }
}

// ===========================================================================
// HQ Boosters
// ===========================================================================

/// HQ booster kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoosterKind {
    Red,
    Blue,
    Mountain,
}

impl BoosterKind {
    /// All booster kinds in usage order.
    pub const ALL: [BoosterKind; 3] = [BoosterKind::Red, BoosterKind::Blue, BoosterKind::Mountain];

    /// All booster kinds.
    pub fn all() -> &'static [BoosterKind] {
        &Self::ALL
    }

    /// Stable key.
    pub const fn key(self) -> &'static str {
        match self {
            BoosterKind::Red => "red",
            BoosterKind::Blue => "blue",
            BoosterKind::Mountain => "mountain",
        }
    }

    /// Human readable name.
    pub const fn display_name(self) -> &'static str {
        match self {
            BoosterKind::Red => "Red Booster",
            BoosterKind::Blue => "Blue Booster",
            BoosterKind::Mountain => "Mountain Booster",
        }
    }

    /// Canonical field gathered when `gather_boosted_field` is enabled.
    pub const fn default_field(self) -> &'static str {
        match self {
            BoosterKind::Red => "rose",
            BoosterKind::Blue => "blue_flower",
            BoosterKind::Mountain => "mountain_top",
        }
    }

    /// Default per-kind cooldown in seconds.
    pub const fn default_cooldown_secs(self) -> u64 {
        3_600
    }

    /// Default boost duration in seconds.
    pub const fn default_duration_secs(self) -> u64 {
        900
    }
}

/// HQ booster configuration. Every booster is disabled by default.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HqBoosterConfig {
    /// Use the red booster.
    pub red: bool,
    /// Use the blue booster.
    pub blue: bool,
    /// Use the mountain booster.
    pub mountain: bool,
    /// Gather the field associated with the booster that was used.
    pub gather_boosted_field: bool,
    /// Use only one booster at a time, waiting for its duration to elapse.
    pub stagger_boosts: bool,
    /// Fields where boosters must never be used.
    pub restricted_fields: Vec<String>,
}

impl HqBoosterConfig {
    /// Whether `kind` is enabled.
    pub fn is_enabled(&self, kind: BoosterKind) -> bool {
        match kind {
            BoosterKind::Red => self.red,
            BoosterKind::Blue => self.blue,
            BoosterKind::Mountain => self.mountain,
        }
    }

    /// Enabled kinds in canonical order.
    pub fn enabled_kinds(&self) -> Vec<BoosterKind> {
        BoosterKind::ALL
            .into_iter()
            .filter(|kind| self.is_enabled(*kind))
            .collect()
    }

    /// Whether `field` is restricted.
    pub fn is_restricted(&self, field: &str) -> bool {
        let needle = field_key(field);
        !needle.is_empty()
            && self
                .restricted_fields
                .iter()
                .any(|restricted| field_key(restricted) == needle)
    }
}

fn field_key(raw: &str) -> String {
    let mut key: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if let Some(stripped) = key.strip_suffix("field") {
        if !stripped.is_empty() {
            key = stripped.to_owned();
        }
    }
    key
}

/// Actions emitted by [`HqBoosterController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HqBoosterAction {
    UseBooster { kind: BoosterKind, field: String },
    Wait { wait_ms: i64 },
    Restricted { field: String },
    Idle,
}

/// HQ booster scheduler.
#[derive(Debug, Clone)]
pub struct HqBoosterController {
    config: HqBoosterConfig,
    cooldown_secs: u64,
    duration_secs: u64,
    last_used_ms: BTreeMap<BoosterKind, i64>,
    active_until_ms: BTreeMap<BoosterKind, i64>,
    use_count: BTreeMap<BoosterKind, u32>,
}

impl HqBoosterController {
    /// Create a controller with the default cooldown / duration timings.
    pub fn new(config: HqBoosterConfig) -> Self {
        Self::with_timings(
            config,
            BoosterKind::Red.default_cooldown_secs(),
            BoosterKind::Red.default_duration_secs(),
        )
    }

    /// Create a controller with custom cooldown and boost duration (seconds).
    pub fn with_timings(config: HqBoosterConfig, cooldown_secs: u64, duration_secs: u64) -> Self {
        Self {
            config,
            cooldown_secs: cooldown_secs.max(1),
            duration_secs: duration_secs.max(1),
            last_used_ms: BTreeMap::new(),
            active_until_ms: BTreeMap::new(),
            use_count: BTreeMap::new(),
        }
    }

    /// Read-only configuration.
    pub fn config(&self) -> &HqBoosterConfig {
        &self.config
    }

    /// Mutable configuration.
    pub fn config_mut(&mut self) -> &mut HqBoosterConfig {
        &mut self.config
    }

    /// Cooldown in seconds.
    pub fn cooldown_secs(&self) -> u64 {
        self.cooldown_secs
    }

    /// Boost duration in seconds.
    pub fn duration_secs(&self) -> u64 {
        self.duration_secs
    }

    /// Uses recorded for `kind`.
    pub fn use_count(&self, kind: BoosterKind) -> u32 {
        self.use_count.get(&kind).copied().unwrap_or(0)
    }

    /// Whether `kind`'s boost is currently active at `now_ms`.
    pub fn is_kind_boosting(&self, kind: BoosterKind, now_ms: i64) -> bool {
        self.active_until_ms
            .get(&kind)
            .is_some_and(|until| *until > now_ms)
    }

    /// Whether any booster boost is active at `now_ms`.
    pub fn is_boosting(&self, now_ms: i64) -> bool {
        self.active_until_ms.values().any(|until| *until > now_ms)
    }

    fn ready_at_ms(&self, kind: BoosterKind) -> i64 {
        match self.last_used_ms.get(&kind) {
            Some(last) => last.saturating_add(
                i64::try_from(self.cooldown_secs.saturating_mul(1_000)).unwrap_or(i64::MAX),
            ),
            None => 0,
        }
    }

    /// Milliseconds until `kind` is off cooldown (0 when ready).
    pub fn ms_until_ready(&self, kind: BoosterKind, now_ms: i64) -> i64 {
        (self.ready_at_ms(kind) - now_ms).max(0)
    }

    /// Choose the next HQ booster action for the current field.
    pub fn next_action(&self, current_field: &str, now_ms: i64) -> HqBoosterAction {
        let enabled = self.config.enabled_kinds();
        if enabled.is_empty() {
            return HqBoosterAction::Idle;
        }
        let current = current_field.trim();
        if !current.is_empty() && self.config.is_restricted(current) {
            return HqBoosterAction::Restricted {
                field: current.to_owned(),
            };
        }
        // Resolve each enabled kind's target field and drop kinds whose target
        // is restricted (they are never used).
        let candidates: Vec<(BoosterKind, String)> = enabled
            .iter()
            .filter_map(|kind| {
                let target = if self.config.gather_boosted_field || current.is_empty() {
                    kind.default_field().to_owned()
                } else {
                    current.to_owned()
                };
                if self.config.is_restricted(&target) {
                    None
                } else {
                    Some((*kind, target))
                }
            })
            .collect();
        if candidates.is_empty() {
            return HqBoosterAction::Idle;
        }
        if self.config.stagger_boosts {
            if let Some(active_until) = self
                .active_until_ms
                .values()
                .copied()
                .filter(|until| *until > now_ms)
                .max()
            {
                return HqBoosterAction::Wait {
                    wait_ms: active_until - now_ms,
                };
            }
        }
        for (kind, target) in &candidates {
            if now_ms >= self.ready_at_ms(*kind) {
                return HqBoosterAction::UseBooster {
                    kind: *kind,
                    field: target.clone(),
                };
            }
        }
        // Nothing ready: report the shortest wait among usable kinds.
        let wait = candidates
            .iter()
            .map(|(kind, _)| (self.ready_at_ms(*kind) - now_ms).max(0))
            .min()
            .unwrap_or(0);
        if wait > 0 {
            HqBoosterAction::Wait { wait_ms: wait }
        } else {
            HqBoosterAction::Idle
        }
    }

    /// Record that `kind` was used at `now_ms`.
    pub fn mark_used(&mut self, kind: BoosterKind, now_ms: i64) {
        self.last_used_ms.insert(kind, now_ms);
        let duration_ms =
            i64::try_from(self.duration_secs.saturating_mul(1_000)).unwrap_or(i64::MAX);
        self.active_until_ms
            .insert(kind, now_ms.saturating_add(duration_ms));
        let count = self.use_count.entry(kind).or_insert(0);
        *count = count.saturating_add(1);
    }
}

// ===========================================================================
// Sticker Stack
// ===========================================================================

/// Default sticker stack interval (70 minutes).
pub const DEFAULT_STACK_TIME_SECS: u32 = 4_200;
/// Stack level at which `auto_detect` considers the stack full.
pub const DEFAULT_TARGET_STACK_LEVEL: u32 = 10;

/// Sticker stack configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StickerStackConfig {
    /// Master enable flag.
    pub enabled: bool,
    /// Use tickets when stacking.
    pub use_tickets: bool,
    /// Use stickers when stacking.
    pub use_stickers: bool,
    /// Allow stacking to interrupt other automation when due.
    pub interrupt: bool,
    /// Seconds between stack cycles (default 4200).
    pub stack_time_secs: u32,
    /// Detect an already-full stack and skip the cycle.
    pub auto_detect: bool,
}

impl Default for StickerStackConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            use_tickets: true,
            use_stickers: true,
            interrupt: false,
            stack_time_secs: DEFAULT_STACK_TIME_SECS,
            auto_detect: true,
        }
    }
}

impl StickerStackConfig {
    /// Validate timer bounds.
    pub fn validate(&self) -> Result<(), BoostError> {
        if !(1..=86_400).contains(&self.stack_time_secs) {
            return Err(BoostError::InvalidConfig(
                "stack_time_secs must be between 1 and 86400".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Actions emitted by [`StickerStackController`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StickerStackAction {
    UseTickets,
    UseStickers,
    Idle,
}

/// Sticker stack timer / cycle controller.
#[derive(Debug, Clone)]
pub struct StickerStackController {
    config: StickerStackConfig,
    next_due_ms: Option<i64>,
    last_stack_at_ms: Option<i64>,
    tickets_emitted: bool,
    stickers_emitted: bool,
    detected_stack_level: Option<u32>,
    target_stack_level: u32,
    cycles_completed: u32,
    skipped_for_detection: u32,
}

impl StickerStackController {
    /// Create a controller. `start_ms` anchors the first timer interval.
    pub fn new(config: StickerStackConfig, start_ms: i64) -> Self {
        let interval_ms = i64::from(config.stack_time_secs).saturating_mul(1_000);
        Self {
            config,
            next_due_ms: Some(start_ms.saturating_add(interval_ms)),
            last_stack_at_ms: None,
            tickets_emitted: false,
            stickers_emitted: false,
            detected_stack_level: None,
            target_stack_level: DEFAULT_TARGET_STACK_LEVEL,
            cycles_completed: 0,
            skipped_for_detection: 0,
        }
    }

    /// Read-only configuration.
    pub fn config(&self) -> &StickerStackConfig {
        &self.config
    }

    /// Mutable configuration.
    pub fn config_mut(&mut self) -> &mut StickerStackConfig {
        &mut self.config
    }

    /// Whether stacking may interrupt other automation.
    pub fn interrupt(&self) -> bool {
        self.config.interrupt
    }

    /// Next due timestamp in milliseconds.
    pub fn next_due_ms(&self) -> Option<i64> {
        self.next_due_ms
    }

    /// Last completed stack timestamp.
    pub fn last_stack_at_ms(&self) -> Option<i64> {
        self.last_stack_at_ms
    }

    /// Completed stack cycles.
    pub fn cycles_completed(&self) -> u32 {
        self.cycles_completed
    }

    /// Cycles skipped because auto-detect saw a full stack.
    pub fn skipped_for_detection(&self) -> u32 {
        self.skipped_for_detection
    }

    /// Last detected stack level.
    pub fn detected_stack_level(&self) -> Option<u32> {
        self.detected_stack_level
    }

    /// Stack level considered "full" by auto-detect.
    pub fn target_stack_level(&self) -> u32 {
        self.target_stack_level
    }

    /// Override the stack level considered "full" by auto-detect.
    pub fn set_target_stack_level(&mut self, level: u32) {
        self.target_stack_level = level;
    }

    /// Milliseconds until the next due cycle (0 when due).
    pub fn remaining_ms(&self, now_ms: i64) -> i64 {
        match self.next_due_ms {
            Some(due) => (due - now_ms).max(0),
            None => 0,
        }
    }

    /// Trigger the next cycle immediately.
    pub fn force_trigger(&mut self, now_ms: i64) {
        self.next_due_ms = Some(now_ms);
    }

    /// Feed an observed sticker stack level. With `auto_detect` enabled and the
    /// stack already at/above target, the timer is postponed by one interval
    /// so no cycle is wasted. Returns `true` when the timer was postponed.
    pub fn observe_stack_level(&mut self, level: u32, now_ms: i64) -> bool {
        self.detected_stack_level = Some(level);
        if self.config.enabled && self.config.auto_detect && level >= self.target_stack_level {
            let interval_ms = i64::from(self.config.stack_time_secs).saturating_mul(1_000);
            self.next_due_ms = Some(now_ms.saturating_add(interval_ms));
            return true;
        }
        false
    }

    fn complete_cycle(&mut self, now_ms: i64) {
        let interval_ms = i64::from(self.config.stack_time_secs).saturating_mul(1_000);
        self.last_stack_at_ms = Some(now_ms);
        self.next_due_ms = Some(now_ms.saturating_add(interval_ms));
        self.tickets_emitted = false;
        self.stickers_emitted = false;
        self.cycles_completed = self.cycles_completed.saturating_add(1);
    }

    /// Poll the controller. When `busy` is true and `interrupt` is disabled
    /// the due cycle is deferred until the caller is idle.
    pub fn next_action(&mut self, now_ms: i64, busy: bool) -> StickerStackAction {
        if !self.config.enabled {
            return StickerStackAction::Idle;
        }
        let Some(due) = self.next_due_ms else {
            return StickerStackAction::Idle;
        };
        if now_ms < due {
            return StickerStackAction::Idle;
        }
        if busy && !self.config.interrupt {
            return StickerStackAction::Idle;
        }
        if self.config.auto_detect
            && self
                .detected_stack_level
                .is_some_and(|level| level >= self.target_stack_level)
        {
            let interval_ms = i64::from(self.config.stack_time_secs).saturating_mul(1_000);
            self.next_due_ms = Some(now_ms.saturating_add(interval_ms));
            self.tickets_emitted = false;
            self.stickers_emitted = false;
            self.skipped_for_detection = self.skipped_for_detection.saturating_add(1);
            return StickerStackAction::Idle;
        }
        let need_tickets = self.config.use_tickets && !self.tickets_emitted;
        let need_stickers = self.config.use_stickers && !self.stickers_emitted;
        if need_tickets {
            self.tickets_emitted = true;
            if !need_stickers {
                self.complete_cycle(now_ms);
            }
            return StickerStackAction::UseTickets;
        }
        if need_stickers {
            self.stickers_emitted = true;
            self.complete_cycle(now_ms);
            return StickerStackAction::UseStickers;
        }
        // Nothing left to emit for this cycle (e.g. both usage flags off).
        self.complete_cycle(now_ms);
        StickerStackAction::Idle
    }
}

// ===========================================================================
// Hotbar
// ===========================================================================

/// Number of hotbar slots.
pub const HOTBAR_SLOTS: u8 = 7;

/// One bound hotbar slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotbarSlot {
    /// Slot number (`1..=7`).
    pub slot: u8,
    /// Bound consumable item name.
    pub item: String,
    /// Whether the slot participates in scheduled use.
    pub enabled: bool,
    /// Desired period between uses in seconds (`0` with `cooldown_secs == 0`
    /// makes the slot manual-only: use [`HotbarScheduler::trigger_slot`]).
    pub interval_secs: u32,
    /// Minimum cooldown after a use in seconds.
    pub cooldown_secs: u32,
    /// Last time the slot was used.
    pub last_used_ms: Option<i64>,
}

impl HotbarSlot {
    /// Effective period in milliseconds (`max(interval, cooldown)`).
    pub fn effective_period_ms(&self) -> i64 {
        i64::from(self.interval_secs.max(self.cooldown_secs)).saturating_mul(1_000)
    }

    /// Whether the slot participates in automatic scheduling (enabled, bound,
    /// and with a non-zero period).
    pub fn is_scheduled(&self) -> bool {
        self.enabled && !self.item.is_empty() && self.effective_period_ms() > 0
    }

    /// Timestamp at which the slot is next eligible (`0` = due immediately).
    pub fn due_at_ms(&self) -> i64 {
        let period = self.effective_period_ms();
        self.last_used_ms
            .map(|last| last.saturating_add(period))
            .unwrap_or(0)
    }
}

/// Actions emitted by [`HotbarScheduler`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotbarAction {
    UseSlot { slot: u8, item: String },
    Idle,
}

/// Hotbar errors.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HotbarError {
    /// Slot outside `1..=7`.
    #[error("invalid hotbar slot {0}; expected 1..=7")]
    InvalidSlot(u8),
    /// Empty item name.
    #[error("hotbar slot {0} item must not be empty")]
    EmptyItem(u8),
    /// Slot has no bound item.
    #[error("hotbar slot {0} is not bound")]
    SlotNotBound(u8),
}

/// 7-slot hotbar scheduler.
#[derive(Debug, Clone, Default)]
pub struct HotbarScheduler {
    slots: BTreeMap<u8, HotbarSlot>,
}

impl HotbarScheduler {
    /// Empty scheduler.
    pub fn new() -> Self {
        Self::default()
    }

    fn validate_slot(slot: u8) -> Result<(), HotbarError> {
        if (1..=HOTBAR_SLOTS).contains(&slot) {
            Ok(())
        } else {
            Err(HotbarError::InvalidSlot(slot))
        }
    }

    /// Bind an item to a slot with interval and cooldown (seconds). An existing
    /// slot keeps its `last_used_ms` when re-bound to the same item.
    pub fn bind(
        &mut self,
        slot: u8,
        item: &str,
        interval_secs: u32,
        cooldown_secs: u32,
    ) -> Result<(), HotbarError> {
        Self::validate_slot(slot)?;
        let item = item.trim();
        if item.is_empty() {
            return Err(HotbarError::EmptyItem(slot));
        }
        let previous_last = self
            .slots
            .get(&slot)
            .filter(|existing| existing.item == item)
            .and_then(|existing| existing.last_used_ms);
        self.slots.insert(
            slot,
            HotbarSlot {
                slot,
                item: item.to_owned(),
                enabled: true,
                interval_secs,
                cooldown_secs,
                last_used_ms: previous_last,
            },
        );
        Ok(())
    }

    /// Bind a list of items (typically `buffs.hotbar.slot1..slot7`) to slots
    /// `1..=7` in order. Blank entries are skipped. Returns the number bound.
    pub fn bind_from_items(
        &mut self,
        items: &[String],
        interval_secs: u32,
        cooldown_secs: u32,
    ) -> Result<usize, HotbarError> {
        let mut bound = 0;
        for (index, item) in items.iter().take(HOTBAR_SLOTS as usize).enumerate() {
            if item.trim().is_empty() {
                continue;
            }
            self.bind((index + 1) as u8, item, interval_secs, cooldown_secs)?;
            bound += 1;
        }
        Ok(bound)
    }

    /// Remove a slot binding.
    pub fn unbind(&mut self, slot: u8) -> Result<(), HotbarError> {
        Self::validate_slot(slot)?;
        self.slots.remove(&slot);
        Ok(())
    }

    /// Enable or disable a slot's scheduled use.
    pub fn set_enabled(&mut self, slot: u8, enabled: bool) -> Result<(), HotbarError> {
        let bound = self
            .slots
            .get_mut(&slot)
            .ok_or(HotbarError::SlotNotBound(slot))?;
        bound.enabled = enabled;
        Ok(())
    }

    /// Slot binding.
    pub fn slot(&self, slot: u8) -> Option<&HotbarSlot> {
        self.slots.get(&slot)
    }

    /// All bound slots in slot order.
    pub fn bound_slots(&self) -> impl Iterator<Item = &HotbarSlot> {
        self.slots.values()
    }

    /// Next scheduled hotbar action: the lowest-numbered enabled slot whose
    /// effective period has elapsed. Does not mark the slot used — call
    /// [`Self::mark_used`] after executing the action.
    pub fn next_action(&mut self, now_ms: i64) -> HotbarAction {
        for slot in self.slots.values() {
            if !slot.is_scheduled() {
                continue;
            }
            if now_ms >= slot.due_at_ms() {
                return HotbarAction::UseSlot {
                    slot: slot.slot,
                    item: slot.item.clone(),
                };
            }
        }
        HotbarAction::Idle
    }

    /// Record that a scheduled slot was used at `now_ms`.
    pub fn mark_used(&mut self, slot: u8, now_ms: i64) -> Result<(), HotbarError> {
        let bound = self
            .slots
            .get_mut(&slot)
            .ok_or(HotbarError::SlotNotBound(slot))?;
        bound.last_used_ms = Some(now_ms);
        Ok(())
    }

    /// Manual hotkey trigger: returns the slot's action and stamps the use
    /// (bypasses the interval wait, but still updates the cooldown clock).
    pub fn trigger_slot(&mut self, slot: u8, now_ms: i64) -> Result<HotbarAction, HotbarError> {
        let bound = self
            .slots
            .get_mut(&slot)
            .ok_or(HotbarError::SlotNotBound(slot))?;
        bound.last_used_ms = Some(now_ms);
        Ok(HotbarAction::UseSlot {
            slot: bound.slot,
            item: bound.item.clone(),
        })
    }

    /// Milliseconds until `slot` is eligible again.
    pub fn remaining_ms(&self, slot: u8, now_ms: i64) -> Result<i64, HotbarError> {
        let bound = self
            .slots
            .get(&slot)
            .ok_or(HotbarError::SlotNotBound(slot))?;
        Ok((bound.due_at_ms() - now_ms).max(0))
    }

    /// Earliest due timestamp among automatically scheduled slots.
    pub fn next_due_ms(&self) -> Option<i64> {
        self.slots
            .values()
            .filter(|slot| slot.is_scheduled())
            .map(HotbarSlot::due_at_ms)
            .min()
    }
}

// ===========================================================================
// Auto-Jelly
// ===========================================================================

/// Default auto-jelly safety cap.
pub const DEFAULT_MAX_JELLIES: u32 = 50;
/// Hard upper bound accepted for the safety cap.
pub const MAX_ALLOWED_JELLIES: u32 = 10_000;

/// Auto-Jelly configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoJellyConfig {
    /// Master enable flag.
    pub enabled: bool,
    /// Require a mutation on the rolled bee.
    pub require_mutation: bool,
    /// Acceptable bee types (empty = any).
    pub bee_types: Vec<String>,
    /// Acceptable mutations (empty = any mutation unless required).
    pub mutations: Vec<String>,
    /// Stop when a gifted bee rolls.
    pub stop_gifted: bool,
    /// Stop when a mythic bee rolls.
    pub stop_mythic: bool,
    /// Hard safety cap on royal jellies spent. Must be `1..=10_000`.
    pub max_jellies: u32,
}

impl Default for AutoJellyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            require_mutation: false,
            bee_types: Vec::new(),
            mutations: Vec::new(),
            stop_gifted: false,
            stop_mythic: false,
            max_jellies: DEFAULT_MAX_JELLIES,
        }
    }
}

impl AutoJellyConfig {
    /// Validate the mandatory safety cap.
    pub fn validate(&self) -> Result<(), AutoJellyError> {
        if !(1..=MAX_ALLOWED_JELLIES).contains(&self.max_jellies) {
            return Err(AutoJellyError::InvalidSafetyCap(self.max_jellies));
        }
        Ok(())
    }
}

/// One observed royal jelly roll.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JellyRollObservation {
    /// Rolled bee type.
    pub bee_type: String,
    /// Rolled mutation, if any.
    pub mutation: Option<String>,
    /// Whether the bee is gifted.
    pub gifted: bool,
    /// Whether the bee is mythic.
    pub mythic: bool,
    /// Detector confidence in `[0.0, 1.0]`.
    pub confidence: f32,
}

impl JellyRollObservation {
    /// Convenience constructor for a plain (non-gifted, non-mythic) roll.
    pub fn new(bee_type: impl Into<String>) -> Self {
        Self {
            bee_type: bee_type.into(),
            mutation: None,
            gifted: false,
            mythic: false,
            confidence: 1.0,
        }
    }

    /// Set the mutation.
    pub fn with_mutation(mut self, mutation: impl Into<String>) -> Self {
        self.mutation = Some(mutation.into());
        self
    }

    /// Set the gifted flag.
    pub fn with_gifted(mut self, gifted: bool) -> Self {
        self.gifted = gifted;
        self
    }

    /// Set the mythic flag.
    pub fn with_mythic(mut self, mythic: bool) -> Self {
        self.mythic = mythic;
        self
    }
}

/// Why auto-jelly stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JellyStopReason {
    /// Configuration disabled auto-jelly.
    Disabled,
    /// The mandatory safety cap was reached.
    SafetyCapReached { cap: u32 },
    /// A roll satisfied the configured requirement.
    MatchedRequirement {
        bee_type: String,
        mutation: Option<String>,
        gifted: bool,
        mythic: bool,
    },
    /// A gifted bee rolled while `stop_gifted` was set.
    RolledGifted { bee_type: String },
    /// A mythic bee rolled while `stop_mythic` was set.
    RolledMythic { bee_type: String },
}

impl JellyStopReason {
    /// Stable key.
    pub const fn key(&self) -> &'static str {
        match self {
            JellyStopReason::Disabled => "disabled",
            JellyStopReason::SafetyCapReached { .. } => "safety_cap_reached",
            JellyStopReason::MatchedRequirement { .. } => "matched_requirement",
            JellyStopReason::RolledGifted { .. } => "rolled_gifted",
            JellyStopReason::RolledMythic { .. } => "rolled_mythic",
        }
    }
}

/// Actions emitted by [`AutoJellyController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoJellyAction {
    /// Spend one royal jelly. `use_index` is the 1-based jelly number and
    /// `remaining_budget` the jellies still allowed afterwards.
    UseJelly {
        remaining_budget: u32,
        use_index: u32,
    },
    /// Terminal stop state.
    Stop { reason: JellyStopReason },
    /// Waiting for the pending roll observation.
    Idle,
}

/// Auto-Jelly errors.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AutoJellyError {
    /// Safety cap outside the accepted range.
    #[error("max_jellies safety cap must be between 1 and {MAX_ALLOWED_JELLIES}, got {0}")]
    InvalidSafetyCap(u32),
    /// Controller disabled.
    #[error("auto jelly is disabled")]
    Disabled,
    /// `observe_roll` called without a pending jelly.
    #[error("no jelly roll is pending")]
    NoPendingRoll,
}

/// Auto-Jelly state machine with a mandatory safety cap.
#[derive(Debug, Clone)]
pub struct AutoJellyController {
    config: AutoJellyConfig,
    jellies_used: u32,
    awaiting_roll: bool,
    stop_reason: Option<JellyStopReason>,
    rolls_observed: u32,
}

impl AutoJellyController {
    /// Create a controller, validating the mandatory safety cap.
    pub fn new(config: AutoJellyConfig) -> Result<Self, AutoJellyError> {
        config.validate()?;
        Ok(Self {
            config,
            jellies_used: 0,
            awaiting_roll: false,
            stop_reason: None,
            rolls_observed: 0,
        })
    }

    /// Read-only configuration.
    pub fn config(&self) -> &AutoJellyConfig {
        &self.config
    }

    /// Royal jellies spent (attempts) so far.
    pub fn jellies_used(&self) -> u32 {
        self.jellies_used
    }

    /// Safety cap.
    pub fn max_jellies(&self) -> u32 {
        self.config.max_jellies
    }

    /// Remaining budget under the safety cap.
    pub fn remaining_budget(&self) -> u32 {
        self.config.max_jellies.saturating_sub(self.jellies_used)
    }

    /// Whether a roll observation is awaited.
    pub fn is_awaiting_roll(&self) -> bool {
        self.awaiting_roll
    }

    /// Rolls observed.
    pub fn rolls_observed(&self) -> u32 {
        self.rolls_observed
    }

    /// Terminal stop reason, once stopped.
    pub fn stop_reason(&self) -> Option<&JellyStopReason> {
        self.stop_reason.as_ref()
    }

    /// Whether the controller reached a terminal state.
    pub fn is_stopped(&self) -> bool {
        self.stop_reason.is_some()
    }

    /// Reset to a fresh run (re-validating the safety cap).
    pub fn reset(&mut self) -> Result<(), AutoJellyError> {
        self.config.validate()?;
        self.jellies_used = 0;
        self.awaiting_roll = false;
        self.stop_reason = None;
        self.rolls_observed = 0;
        Ok(())
    }

    /// Poll for the next action. The first call spends one jelly from the
    /// budget and waits for [`Self::observe_roll`]; when the budget is
    /// exhausted the controller stops with [`JellyStopReason::SafetyCapReached`]
    /// before ever spending another jelly.
    pub fn next_action(&mut self) -> AutoJellyAction {
        if let Some(reason) = &self.stop_reason {
            return AutoJellyAction::Stop {
                reason: reason.clone(),
            };
        }
        if !self.config.enabled {
            self.stop_reason = Some(JellyStopReason::Disabled);
            return AutoJellyAction::Stop {
                reason: JellyStopReason::Disabled,
            };
        }
        if self.awaiting_roll {
            return AutoJellyAction::Idle;
        }
        if self.jellies_used >= self.config.max_jellies {
            let reason = JellyStopReason::SafetyCapReached {
                cap: self.config.max_jellies,
            };
            self.stop_reason = Some(reason.clone());
            return AutoJellyAction::Stop { reason };
        }
        self.jellies_used = self.jellies_used.saturating_add(1);
        self.awaiting_roll = true;
        AutoJellyAction::UseJelly {
            remaining_budget: self.config.max_jellies.saturating_sub(self.jellies_used),
            use_index: self.jellies_used,
        }
    }

    /// Report the roll of the pending jelly. Returns the stop reason when the
    /// observation satisfies a stop criterion.
    pub fn observe_roll(
        &mut self,
        observation: &JellyRollObservation,
    ) -> Result<Option<JellyStopReason>, AutoJellyError> {
        if !self.awaiting_roll {
            return Err(AutoJellyError::NoPendingRoll);
        }
        self.awaiting_roll = false;
        self.rolls_observed = self.rolls_observed.saturating_add(1);
        let bee_type = observation.bee_type.trim().to_owned();
        let reason = if self.config.stop_gifted && observation.gifted {
            Some(JellyStopReason::RolledGifted {
                bee_type: bee_type.clone(),
            })
        } else if self.config.stop_mythic && observation.mythic {
            Some(JellyStopReason::RolledMythic {
                bee_type: bee_type.clone(),
            })
        } else if self.matches_requirements(observation) {
            Some(JellyStopReason::MatchedRequirement {
                bee_type,
                mutation: observation.mutation.clone(),
                gifted: observation.gifted,
                mythic: observation.mythic,
            })
        } else {
            None
        };
        if let Some(stop) = &reason {
            self.stop_reason = Some(stop.clone());
        }
        Ok(reason)
    }

    /// Whether a roll satisfies `bee_types` / `mutations` / `require_mutation`.
    pub fn matches_requirements(&self, observation: &JellyRollObservation) -> bool {
        let bee_type = observation.bee_type.trim();
        let mutation = observation
            .mutation
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty());
        if self.config.require_mutation && mutation.is_none() {
            return false;
        }
        if !self.config.bee_types.is_empty() {
            if bee_type.is_empty() {
                return false;
            }
            let matched = self
                .config
                .bee_types
                .iter()
                .any(|target| target.trim().eq_ignore_ascii_case(bee_type));
            if !matched {
                return false;
            }
        }
        if !self.config.mutations.is_empty() {
            let Some(mutation) = mutation else {
                return false;
            };
            let matched = self
                .config
                .mutations
                .iter()
                .any(|target| target.trim().eq_ignore_ascii_case(mutation));
            if !matched {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 10_000_000;

    // ----- Auto Field Boost ----------------------------------------------

    fn auto_boost(overrides: impl FnOnce(&mut AutoFieldBoostConfig)) -> AutoFieldBoostController {
        let mut config = AutoFieldBoostConfig {
            enabled: true,
            ..AutoFieldBoostConfig::default()
        };
        overrides(&mut config);
        AutoFieldBoostController::new(config).unwrap()
    }

    #[test]
    fn auto_field_boost_config_defaults_and_validation() {
        let config = AutoFieldBoostConfig::default();
        assert!(!config.enabled);
        assert!(config.use_dice && config.use_glitter && config.use_booster);
        assert_eq!(config.dice_limit, 0);
        assert_eq!(config.glitter_limit, 0);
        assert!(!config.enable_boost_limit);
        assert_eq!(config.boost_limit, 0);
        assert_eq!(config.boost_every_secs, 750);
        config.validate().unwrap();
        let parsed: AutoFieldBoostConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, config);
        let round: AutoFieldBoostConfig =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(round, config);

        let mut bad = config.clone();
        bad.boost_every_secs = 0;
        assert!(matches!(
            AutoFieldBoostController::new(bad),
            Err(BoostError::InvalidConfig(_))
        ));
        let mut bad = config.clone();
        bad.boost_every_secs = 86_401;
        assert!(AutoFieldBoostController::new(bad).is_err());
        let mut bad = config.clone();
        bad.dice_limit = 1_001;
        assert!(AutoFieldBoostController::new(bad).is_err());
        let mut bad = config;
        bad.boost_limit = 1_001;
        assert!(AutoFieldBoostController::new(bad).is_err());
    }

    #[test]
    fn auto_field_boost_disabled_deactivates_once_then_idles() {
        let mut ctl = AutoFieldBoostController::new(AutoFieldBoostConfig::default()).unwrap();
        let inventory = BoostInventory::new(5, 5, 5);
        assert_eq!(
            ctl.next_action("rose", &inventory, T0),
            AutoBoostAction::Deactivated {
                reason: BoostDeactivatedReason::Disabled
            }
        );
        assert_eq!(
            ctl.deactivated_reason(),
            Some(BoostDeactivatedReason::Disabled)
        );
        assert_eq!(ctl.deactivated_reason().unwrap().key(), "disabled");
        assert_eq!(
            ctl.next_action("rose", &inventory, T0),
            AutoBoostAction::Idle
        );
        assert!(!ctl.active());
        assert_eq!(ctl.total_used(), 0);
    }

    #[test]
    fn auto_field_boost_method_priority_is_booster_then_dice_then_glitter() {
        let mut ctl = auto_boost(|config| {
            config.boost_every_secs = 1;
        });
        // One booster, two dice, two glitter.
        let inventory = BoostInventory::new(2, 2, 1);

        // 1. Booster first.
        assert_eq!(
            ctl.next_action("rose", &inventory, T0),
            AutoBoostAction::UseBooster {
                field: "rose".to_owned()
            }
        );
        assert!(ctl.active());
        assert_eq!(ctl.target_field(), "rose");
        assert_eq!(ctl.last_method(), Some(AutoBoostMethod::Booster));
        assert_eq!(ctl.booster_used(), 1);
        assert_eq!(ctl.total_used(), 1);
        assert_eq!(ctl.boost_count(), 1);
        assert_eq!(ctl.deactivated_reason(), None);

        // 2. Active boost suppresses further boosts.
        assert_eq!(
            ctl.next_action("rose", &inventory, T0 + 500),
            AutoBoostAction::Idle
        );
        ctl.on_boost_ended();
        assert!(!ctl.active());
        // Booster exhausted (inventory has 1) → dice.
        assert_eq!(
            ctl.next_action("rose", &inventory, T0 + 1_000),
            AutoBoostAction::UseDice {
                field: "rose".to_owned()
            }
        );
        ctl.on_boost_ended();
        assert_eq!(
            ctl.next_action("rose", &inventory, T0 + 2_000),
            AutoBoostAction::UseDice {
                field: "rose".to_owned()
            }
        );
        ctl.on_boost_ended();
        // Dice exhausted → glitter.
        assert_eq!(
            ctl.next_action("rose", &inventory, T0 + 3_000),
            AutoBoostAction::UseGlitter {
                field: "rose".to_owned()
            }
        );
        assert_eq!(ctl.last_method().unwrap().key(), "glitter");
        assert_eq!(ctl.booster_used(), 1);
        assert_eq!(ctl.dice_used(), 2);
        assert_eq!(ctl.glitter_used(), 1);
        ctl.on_boost_ended();
        assert_eq!(
            ctl.next_action("rose", &inventory, T0 + 4_000),
            AutoBoostAction::UseGlitter {
                field: "rose".to_owned()
            }
        );
        ctl.on_boost_ended();
        // Everything empty → NoResources.
        assert_eq!(
            ctl.next_action("rose", &inventory, T0 + 5_000),
            AutoBoostAction::Deactivated {
                reason: BoostDeactivatedReason::NoResources
            }
        );
        assert_eq!(ctl.boost_count(), 5);
    }

    #[test]
    fn auto_field_boost_limits_caps_and_rate_limit() {
        // Per-method limits: dice_limit 1, glitter_limit 1, booster disabled.
        let mut ctl = auto_boost(|config| {
            config.use_booster = false;
            config.dice_limit = 1;
            config.glitter_limit = 1;
            config.boost_every_secs = 10;
        });
        let inventory = BoostInventory::new(5, 5, 5);
        assert_eq!(
            ctl.next_action("bamboo", &inventory, T0),
            AutoBoostAction::UseDice {
                field: "bamboo".to_owned()
            }
        );
        // Rate limit applies after the boost ends.
        ctl.on_boost_ended();
        assert_eq!(
            ctl.next_action("bamboo", &inventory, T0 + 4_000),
            AutoBoostAction::Wait { wait_ms: 6_000 }
        );
        // After the interval, dice limit is spent → glitter.
        assert_eq!(
            ctl.next_action("bamboo", &inventory, T0 + 10_000),
            AutoBoostAction::UseGlitter {
                field: "bamboo".to_owned()
            }
        );
        ctl.on_boost_ended();
        // Both enabled methods are at their limits although inventory exists.
        assert_eq!(
            ctl.next_action("bamboo", &inventory, T0 + 20_000),
            AutoBoostAction::Deactivated {
                reason: BoostDeactivatedReason::AllLimitsReached
            }
        );
        assert_eq!(
            ctl.next_action("bamboo", &inventory, T0 + 20_000),
            AutoBoostAction::Idle
        );
        assert_eq!(ctl.dice_used(), 1);
        assert_eq!(ctl.glitter_used(), 1);

        // Total boost limit: 2 total boosts regardless of method.
        let mut total = auto_boost(|config| {
            config.enable_boost_limit = true;
            config.boost_limit = 2;
            config.boost_every_secs = 1;
        });
        assert!(matches!(
            total.next_action("rose", &inventory, T0),
            AutoBoostAction::UseBooster { .. }
        ));
        total.on_boost_ended();
        assert!(matches!(
            total.next_action("rose", &inventory, T0 + 1_000),
            AutoBoostAction::UseBooster { .. }
        ));
        total.on_boost_ended();
        assert_eq!(
            total.next_action("rose", &inventory, T0 + 2_000),
            AutoBoostAction::Deactivated {
                reason: BoostDeactivatedReason::BoostLimitReached
            }
        );
        assert_eq!(
            total.next_action("rose", &inventory, T0 + 2_000),
            AutoBoostAction::Idle
        );
        assert_eq!(total.total_used(), 2);
    }

    #[test]
    fn auto_field_boost_no_methods_enabled_and_empty_inventory() {
        let inventory = BoostInventory::new(10, 10, 10);
        let mut none = auto_boost(|config| {
            config.use_dice = false;
            config.use_glitter = false;
            config.use_booster = false;
        });
        assert_eq!(
            none.next_action("rose", &inventory, T0),
            AutoBoostAction::Deactivated {
                reason: BoostDeactivatedReason::NoMethodsEnabled
            }
        );

        let mut empty = auto_boost(|_| {});
        let no_items = BoostInventory::default();
        assert_eq!(
            empty.next_action("rose", &no_items, T0),
            AutoBoostAction::Deactivated {
                reason: BoostDeactivatedReason::NoResources
            }
        );
        assert_eq!(
            empty.deactivated_reason(),
            Some(BoostDeactivatedReason::NoResources)
        );
        // Empty field name never boosts.
        assert_eq!(
            empty.next_action("   ", &inventory, T0),
            AutoBoostAction::Idle
        );
        assert!(!empty.active());
    }

    #[test]
    fn auto_field_boost_failure_rolls_back_reservation_and_allows_retry() {
        let mut ctl = auto_boost(|config| {
            config.use_booster = false;
            config.boost_every_secs = 30;
        });
        let inventory = BoostInventory::new(3, 0, 0);
        assert_eq!(
            ctl.next_action("cactus", &inventory, T0),
            AutoBoostAction::UseDice {
                field: "cactus".to_owned()
            }
        );
        assert_eq!(ctl.dice_used(), 1);
        assert!(ctl.on_boost_failed());
        assert_eq!(ctl.dice_used(), 0);
        assert_eq!(ctl.total_used(), 0);
        assert_eq!(ctl.boost_count(), 0);
        assert!(!ctl.active());
        assert_eq!(
            ctl.deactivated_reason(),
            Some(BoostDeactivatedReason::MethodFailed)
        );
        assert_eq!(ctl.deactivated_reason().unwrap().key(), "method_failed");
        // Retry is immediate (rate limit reset by the failure).
        assert_eq!(
            ctl.next_action("cactus", &inventory, T0 + 10),
            AutoBoostAction::UseDice {
                field: "cactus".to_owned()
            }
        );
        // Failure without an active reservation is a no-op.
        ctl.on_boost_ended();
        assert!(!ctl.on_boost_failed());
        assert_eq!(ctl.dice_used(), 1);
        // Reset clears everything.
        ctl.reset_counts();
        assert_eq!(ctl.dice_used(), 0);
        assert_eq!(ctl.boost_count(), 0);
        assert_eq!(ctl.last_method(), None);
        assert_eq!(ctl.deactivated_reason(), None);
        assert_eq!(ctl.target_field(), "");
        ctl.set_enabled(false);
        assert_eq!(
            ctl.next_action("cactus", &inventory, T0 + 100_000),
            AutoBoostAction::Deactivated {
                reason: BoostDeactivatedReason::Disabled
            }
        );
        assert_eq!(AutoBoostMethod::Glitter.key(), "glitter");
        assert_eq!(AutoBoostMethod::Booster.display_name(), "Booster");
        assert!(!BoostDeactivatedReason::NoResources
            .display_name()
            .is_empty());
    }

    // ----- HQ Boosters ----------------------------------------------------

    #[test]
    fn hq_booster_defaults_disabled_and_restricted_fields() {
        let config = HqBoosterConfig::default();
        assert!(!config.red && !config.blue && !config.mountain);
        assert!(!config.gather_boosted_field && !config.stagger_boosts);
        assert!(config.restricted_fields.is_empty());
        assert_eq!(config.enabled_kinds(), Vec::new());
        let parsed: HqBoosterConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, config);
        let round: HqBoosterConfig =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(round, config);

        // Disabled → Idle.
        let ctl = HqBoosterController::new(HqBoosterConfig::default());
        assert_eq!(ctl.next_action("rose", T0), HqBoosterAction::Idle);

        // Restricted field check is case/format insensitive.
        let restricted = HqBoosterConfig {
            red: true,
            restricted_fields: vec!["Sunflower Field".into(), "cactus".into()],
            ..HqBoosterConfig::default()
        };
        let ctl = HqBoosterController::new(restricted);
        assert_eq!(
            ctl.next_action("sunflower", T0),
            HqBoosterAction::Restricted {
                field: "sunflower".to_owned()
            }
        );
        assert_eq!(
            ctl.next_action("Sunflower Field", T0),
            HqBoosterAction::Restricted {
                field: "Sunflower Field".to_owned()
            }
        );
        assert!(matches!(
            ctl.next_action("Cactus", T0),
            HqBoosterAction::Restricted { .. }
        ));
        assert!(matches!(
            ctl.next_action("Rose", T0),
            HqBoosterAction::UseBooster { .. }
        ));
    }

    #[test]
    fn hq_booster_cycles_cooldowns_and_stagger() {
        let mut config = HqBoosterConfig {
            red: true,
            blue: true,
            mountain: false,
            ..HqBoosterConfig::default()
        };
        config.stagger_boosts = true;
        let mut ctl = HqBoosterController::with_timings(config, 60, 30);
        // Red first on the current field.
        assert_eq!(
            ctl.next_action("rose", T0),
            HqBoosterAction::UseBooster {
                kind: BoosterKind::Red,
                field: "rose".to_owned()
            }
        );
        ctl.mark_used(BoosterKind::Red, T0);
        assert_eq!(ctl.use_count(BoosterKind::Red), 1);
        assert!(ctl.is_kind_boosting(BoosterKind::Red, T0 + 1));
        assert!(ctl.is_boosting(T0 + 1));
        // Stagger: while red boost is active, wait for it to finish.
        assert_eq!(
            ctl.next_action("rose", T0 + 10_000),
            HqBoosterAction::Wait { wait_ms: 20_000 }
        );
        // Boost duration elapsed: blue is next.
        assert_eq!(
            ctl.next_action("rose", T0 + 30_000),
            HqBoosterAction::UseBooster {
                kind: BoosterKind::Blue,
                field: "rose".to_owned()
            }
        );
        ctl.mark_used(BoosterKind::Blue, T0 + 30_000);
        // At T0+60s red is off cooldown again and its boost ended, so it fires.
        assert_eq!(
            ctl.next_action("rose", T0 + 60_000),
            HqBoosterAction::UseBooster {
                kind: BoosterKind::Red,
                field: "rose".to_owned()
            }
        );
        ctl.mark_used(BoosterKind::Red, T0 + 60_000);
        // While red is boosting, stagger waits even though blue is ready at
        // T0+90s; blue fires once the red boost duration elapses.
        assert_eq!(
            ctl.next_action("rose", T0 + 70_000),
            HqBoosterAction::Wait { wait_ms: 20_000 }
        );
        assert_eq!(ctl.ms_until_ready(BoosterKind::Red, T0 + 70_000), 50_000);
        assert_eq!(ctl.ms_until_ready(BoosterKind::Blue, T0 + 70_000), 20_000);
        assert_eq!(ctl.ms_until_ready(BoosterKind::Mountain, T0), 0);
        assert_eq!(
            ctl.next_action("rose", T0 + 90_000),
            HqBoosterAction::UseBooster {
                kind: BoosterKind::Blue,
                field: "rose".to_owned()
            }
        );
        ctl.mark_used(BoosterKind::Blue, T0 + 90_000);
        // Blue now boosts until T0+120s, so stagger waits again.
        assert_eq!(
            ctl.next_action("rose", T0 + 100_000),
            HqBoosterAction::Wait { wait_ms: 20_000 }
        );
        assert!(!ctl.is_boosting(T0 + 120_000));

        // Without stagger, the next booster fires as soon as its own cooldown
        // allows it, regardless of the previously used booster's duration.
        let mut config = HqBoosterConfig {
            red: true,
            blue: true,
            mountain: true,
            ..HqBoosterConfig::default()
        };
        config.gather_boosted_field = true;
        let mut no_stagger = HqBoosterController::with_timings(config, 60, 30);
        assert_eq!(
            no_stagger.next_action("cactus", T0),
            HqBoosterAction::UseBooster {
                kind: BoosterKind::Red,
                field: "rose".to_owned()
            }
        );
        no_stagger.mark_used(BoosterKind::Red, T0);
        assert_eq!(
            no_stagger.next_action("cactus", T0 + 1_000),
            HqBoosterAction::UseBooster {
                kind: BoosterKind::Blue,
                field: "blue_flower".to_owned()
            }
        );
        no_stagger.mark_used(BoosterKind::Blue, T0 + 1_000);
        assert_eq!(
            no_stagger.next_action("cactus", T0 + 2_000),
            HqBoosterAction::UseBooster {
                kind: BoosterKind::Mountain,
                field: "mountain_top".to_owned()
            }
        );
        no_stagger.mark_used(BoosterKind::Mountain, T0 + 2_000);
        assert_eq!(
            no_stagger.next_action("cactus", T0 + 3_000),
            HqBoosterAction::Wait { wait_ms: 57_000 }
        );
    }

    #[test]
    fn hq_booster_gather_boosted_field_skips_restricted_targets_and_defaults() {
        let config = HqBoosterConfig {
            red: true,
            blue: true,
            mountain: false,
            gather_boosted_field: true,
            stagger_boosts: false,
            restricted_fields: vec!["rose".into()],
        };
        let mut ctl = HqBoosterController::with_timings(config, 60, 30);
        // Red targets "rose" which is restricted → skipped; Blue targets
        // "blue_flower" → used instead.
        assert_eq!(
            ctl.next_action("bamboo", T0),
            HqBoosterAction::UseBooster {
                kind: BoosterKind::Blue,
                field: "blue_flower".to_owned()
            }
        );
        ctl.mark_used(BoosterKind::Blue, T0);
        // Only red remains but its target is restricted → Wait until blue's
        // cooldown (red is never returned).
        assert_eq!(
            ctl.next_action("bamboo", T0 + 1_000),
            HqBoosterAction::Wait { wait_ms: 59_000 }
        );

        // gather_boosted_field false with an empty current field falls back to
        // the booster's default field.
        let config = HqBoosterConfig {
            red: true,
            blue: false,
            mountain: false,
            gather_boosted_field: false,
            stagger_boosts: false,
            restricted_fields: vec!["sunflower".into()],
        };
        let ctl = HqBoosterController::new(config);
        assert_eq!(
            ctl.next_action("", T0),
            HqBoosterAction::UseBooster {
                kind: BoosterKind::Red,
                field: "rose".to_owned()
            }
        );
        // Current non-restricted field is used when not gathering the boosted field.
        assert_eq!(
            ctl.next_action("Bamboo", T0),
            HqBoosterAction::UseBooster {
                kind: BoosterKind::Red,
                field: "Bamboo".to_owned()
            }
        );
        assert_eq!(
            ctl.next_action("Sunflower Field", T0),
            HqBoosterAction::Restricted {
                field: "Sunflower Field".to_owned()
            }
        );
        assert_eq!(ctl.cooldown_secs(), 3_600);
        assert_eq!(ctl.duration_secs(), 900);
        assert_eq!(BoosterKind::Mountain.default_field(), "mountain_top");
        assert_eq!(BoosterKind::all().len(), 3);
        assert_eq!(BoosterKind::Red.default_cooldown_secs(), 3_600);
    }

    // ----- Sticker Stack --------------------------------------------------

    #[test]
    fn sticker_stack_config_defaults_and_validation() {
        let config = StickerStackConfig::default();
        assert!(!config.enabled);
        assert!(config.use_tickets);
        assert!(config.use_stickers);
        assert!(!config.interrupt);
        assert_eq!(config.stack_time_secs, 4_200);
        assert!(config.auto_detect);
        config.validate().unwrap();
        let parsed: StickerStackConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, config);
        let round: StickerStackConfig =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(round, config);
        let mut bad = config;
        bad.stack_time_secs = 0;
        assert!(bad.validate().is_err());
    }

    #[test]
    fn sticker_stack_timer_cycle_emits_tickets_then_stickers_and_reschedules() {
        let config = StickerStackConfig {
            enabled: true,
            ..StickerStackConfig::default()
        };
        let mut ctl = StickerStackController::new(config, T0);
        // Timer is 4200s out.
        assert_eq!(ctl.next_due_ms(), Some(T0 + 4_200_000));
        assert_eq!(ctl.remaining_ms(T0), 4_200_000);
        assert_eq!(ctl.next_action(T0, false), StickerStackAction::Idle);
        assert_eq!(
            ctl.next_action(T0 + 4_199_999, false),
            StickerStackAction::Idle
        );
        // Due: tickets first, then stickers.
        assert_eq!(
            ctl.next_action(T0 + 4_200_000, false),
            StickerStackAction::UseTickets
        );
        assert_eq!(ctl.cycles_completed(), 0);
        assert_eq!(
            ctl.next_action(T0 + 4_200_001, false),
            StickerStackAction::UseStickers
        );
        assert_eq!(ctl.cycles_completed(), 1);
        assert_eq!(ctl.last_stack_at_ms(), Some(T0 + 4_200_001));
        // Next cycle is one interval later.
        assert_eq!(ctl.next_due_ms(), Some(T0 + 4_200_001 + 4_200_000));
        assert_eq!(
            ctl.next_action(T0 + 4_200_002, false),
            StickerStackAction::Idle
        );
        // Force trigger runs the next cycle immediately.
        ctl.force_trigger(T0 + 5_000_000);
        assert_eq!(ctl.remaining_ms(T0 + 5_000_000), 0);
        assert_eq!(
            ctl.next_action(T0 + 5_000_000, false),
            StickerStackAction::UseTickets
        );
        assert_eq!(
            ctl.next_action(T0 + 5_000_000, false),
            StickerStackAction::UseStickers
        );
        assert_eq!(ctl.cycles_completed(), 2);
    }

    #[test]
    fn sticker_stack_single_item_modes_and_disabled_controller() {
        // Tickets only: one action completes the cycle.
        let mut tickets_only = StickerStackController::new(
            StickerStackConfig {
                enabled: true,
                use_stickers: false,
                ..StickerStackConfig::default()
            },
            T0,
        );
        tickets_only.force_trigger(T0);
        assert_eq!(
            tickets_only.next_action(T0, false),
            StickerStackAction::UseTickets
        );
        assert_eq!(tickets_only.cycles_completed(), 1);
        assert_eq!(
            tickets_only.next_action(T0, false),
            StickerStackAction::Idle
        );

        // Stickers only: one action completes the cycle.
        let mut stickers_only = StickerStackController::new(
            StickerStackConfig {
                enabled: true,
                use_tickets: false,
                ..StickerStackConfig::default()
            },
            T0,
        );
        stickers_only.force_trigger(T0);
        assert_eq!(
            stickers_only.next_action(T0, false),
            StickerStackAction::UseStickers
        );
        assert_eq!(stickers_only.cycles_completed(), 1);

        // Both usage flags off: idle and reschedules.
        let mut none = StickerStackController::new(
            StickerStackConfig {
                enabled: true,
                use_tickets: false,
                use_stickers: false,
                ..StickerStackConfig::default()
            },
            T0,
        );
        none.force_trigger(T0);
        assert_eq!(none.next_action(T0, false), StickerStackAction::Idle);
        assert_eq!(none.next_due_ms(), Some(T0 + 4_200_000));

        // Disabled controller never acts.
        let mut disabled = StickerStackController::new(StickerStackConfig::default(), T0);
        disabled.force_trigger(T0);
        assert_eq!(disabled.next_action(T0, false), StickerStackAction::Idle);
        assert_eq!(disabled.cycles_completed(), 0);
    }

    #[test]
    fn sticker_stack_interrupt_and_auto_detect_behaviour() {
        let mut ctl = StickerStackController::new(
            StickerStackConfig {
                enabled: true,
                interrupt: false,
                ..StickerStackConfig::default()
            },
            T0,
        );
        ctl.force_trigger(T0);
        // Busy and interrupt disabled: deferred.
        assert_eq!(ctl.next_action(T0, true), StickerStackAction::Idle);
        assert!(ctl.next_action(T0, false) == StickerStackAction::UseTickets);
        // Enabling interrupt lets the cycle run while busy.
        ctl.config_mut().interrupt = true;
        assert!(ctl.interrupt());
        assert_eq!(ctl.next_action(T0, true), StickerStackAction::UseStickers);

        // Auto-detect: observing a full stack postpones the timer.
        let mut detect = StickerStackController::new(
            StickerStackConfig {
                enabled: true,
                ..StickerStackConfig::default()
            },
            T0,
        );
        detect.force_trigger(T0);
        assert!(detect.observe_stack_level(10, T0));
        assert_eq!(detect.next_due_ms(), Some(T0 + 4_200_000));
        assert_eq!(detect.next_action(T0, false), StickerStackAction::Idle);
        // Under full: no postpone; scheduled cycle runs normally.
        assert!(!detect.observe_stack_level(4, T0));
        detect.force_trigger(T0 + 10);
        assert_eq!(
            detect.next_action(T0 + 10, false),
            StickerStackAction::UseTickets
        );
        // Feed a full level before stickers: observing it postpones the timer.
        assert!(detect.observe_stack_level(12, T0 + 11));
        assert_eq!(detect.next_due_ms(), Some(T0 + 11 + 4_200_000));
        // When the timer fires while the detected level is full, the pending
        // cycle is skipped instead of emitting the second sticker action.
        detect.force_trigger(T0 + 11);
        assert_eq!(detect.next_action(T0 + 11, false), StickerStackAction::Idle);
        assert_eq!(detect.skipped_for_detection(), 1);
        assert_eq!(detect.cycles_completed(), 0);
        // Turning auto_detect off ignores the detected level.
        detect.config_mut().auto_detect = false;
        detect.force_trigger(T0 + 20);
        assert_eq!(
            detect.next_action(T0 + 20, false),
            StickerStackAction::UseTickets
        );
        assert_eq!(
            detect.next_action(T0 + 20, false),
            StickerStackAction::UseStickers
        );
        assert_eq!(detect.cycles_completed(), 1);
        assert_eq!(detect.detected_stack_level(), Some(12));
        detect.set_target_stack_level(15);
        assert_eq!(detect.target_stack_level(), 15);
    }

    // ----- Hotbar ---------------------------------------------------------

    #[test]
    fn hotbar_bind_validation_and_helpers() {
        let mut scheduler = HotbarScheduler::new();
        assert_eq!(
            scheduler.bind(0, "item", 10, 5),
            Err(HotbarError::InvalidSlot(0))
        );
        assert_eq!(
            scheduler.bind(8, "item", 10, 5),
            Err(HotbarError::InvalidSlot(8))
        );
        assert_eq!(
            scheduler.bind(1, "  ", 10, 5),
            Err(HotbarError::EmptyItem(1))
        );
        scheduler.bind(1, "Star Jelly", 60, 30).unwrap();
        scheduler.bind(7, "Gumdrop", 10, 0).unwrap();
        assert_eq!(scheduler.bound_slots().count(), 2);
        assert_eq!(scheduler.slot(1).unwrap().item, "Star Jelly");
        assert_eq!(scheduler.slot(1).unwrap().effective_period_ms(), 60_000);
        assert_eq!(scheduler.slot(7).unwrap().effective_period_ms(), 10_000);
        assert!(scheduler.slot(3).is_none());
        assert_eq!(
            scheduler.mark_used(3, T0),
            Err(HotbarError::SlotNotBound(3))
        );
        assert_eq!(
            scheduler.trigger_slot(3, T0),
            Err(HotbarError::SlotNotBound(3))
        );
        assert_eq!(
            scheduler.remaining_ms(3, T0),
            Err(HotbarError::SlotNotBound(3))
        );

        // bind_from_items maps slot1..slot7, skipping blanks.
        let mut from_cfg = HotbarScheduler::new();
        let items: Vec<String> = ["Star Jelly", "", "Gumdrop", "  ", "Smoothie"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!(from_cfg.bind_from_items(&items, 45, 15).unwrap(), 3);
        assert_eq!(from_cfg.slot(1).unwrap().item, "Star Jelly");
        assert!(from_cfg.slot(2).is_none());
        assert_eq!(from_cfg.slot(3).unwrap().item, "Gumdrop");
        assert!(from_cfg.slot(4).is_none());
        assert_eq!(from_cfg.slot(5).unwrap().item, "Smoothie");
        // Rebinding the same item keeps the last-used timestamp.
        from_cfg.mark_used(1, T0).unwrap();
        from_cfg.bind(1, "Star Jelly", 90, 30).unwrap();
        assert_eq!(from_cfg.slot(1).unwrap().last_used_ms, Some(T0));
        assert_eq!(from_cfg.slot(1).unwrap().interval_secs, 90);
        // Rebinding a different item resets it.
        from_cfg.bind(1, "Smoothie", 90, 30).unwrap();
        assert_eq!(from_cfg.slot(1).unwrap().last_used_ms, None);
        // Unbind.
        from_cfg.unbind(1).unwrap();
        assert!(from_cfg.slot(1).is_none());
        assert_eq!(from_cfg.unbind(0), Err(HotbarError::InvalidSlot(0)));
    }

    #[test]
    fn hotbar_scheduler_uses_slots_in_order_with_interval_and_manual_trigger() {
        let mut scheduler = HotbarScheduler::new();
        scheduler.bind(2, "Star Jelly", 30, 10).unwrap(); // period 30s
        scheduler.bind(1, "Gumdrop", 5, 20).unwrap(); // effective 20s (cooldown > interval)
        scheduler.bind(3, "Smoothie", 60, 60).unwrap();
        scheduler.set_enabled(3, false).unwrap();

        // All enabled slots are due initially; lowest slot wins.
        assert_eq!(
            scheduler.next_action(T0),
            HotbarAction::UseSlot {
                slot: 1,
                item: "Gumdrop".to_owned()
            }
        );
        scheduler.mark_used(1, T0).unwrap();
        assert_eq!(scheduler.remaining_ms(1, T0 + 5_000).unwrap(), 15_000);
        // Slot 1 now cooling down → slot 2.
        assert_eq!(
            scheduler.next_action(T0 + 1_000),
            HotbarAction::UseSlot {
                slot: 2,
                item: "Star Jelly".to_owned()
            }
        );
        scheduler.mark_used(2, T0 + 1_000).unwrap();
        // Slot 3 disabled → nothing else due.
        assert_eq!(scheduler.next_action(T0 + 2_000), HotbarAction::Idle);
        assert_eq!(scheduler.next_due_ms(), Some(T0 + 20_000));
        // Slot 1 cut short and cooldown (20s) respected at exactly T0+20s.
        assert_eq!(scheduler.next_action(T0 + 19_999), HotbarAction::Idle);
        assert_eq!(
            scheduler.next_action(T0 + 20_000),
            HotbarAction::UseSlot {
                slot: 1,
                item: "Gumdrop".to_owned()
            }
        );
        scheduler.mark_used(1, T0 + 20_000).unwrap();
        // At T0+31s slot 2 (30s period) is due again; slot 1 is due at T0+40s.
        assert_eq!(
            scheduler.next_action(T0 + 31_000),
            HotbarAction::UseSlot {
                slot: 2,
                item: "Star Jelly".to_owned()
            }
        );

        // Enabling slot 3 makes it eligible immediately.
        scheduler.set_enabled(3, true).unwrap();
        assert_eq!(
            scheduler.next_action(T0 + 31_000),
            HotbarAction::UseSlot {
                slot: 2,
                item: "Star Jelly".to_owned()
            }
        );
        scheduler.mark_used(2, T0 + 31_000).unwrap();
        scheduler.mark_used(1, T0 + 31_000).unwrap();
        assert_eq!(
            scheduler.next_action(T0 + 31_000),
            HotbarAction::UseSlot {
                slot: 3,
                item: "Smoothie".to_owned()
            }
        );

        // Manual trigger ignores the interval but stamps the cooldown clock.
        let manual = scheduler.trigger_slot(3, T0 + 40_000).unwrap();
        assert_eq!(
            manual,
            HotbarAction::UseSlot {
                slot: 3,
                item: "Smoothie".to_owned()
            }
        );
        assert_eq!(scheduler.remaining_ms(3, T0 + 45_000).unwrap(), 55_000);
        assert_eq!(
            scheduler.trigger_slot(2, T0 + 40_000).unwrap(),
            HotbarAction::UseSlot {
                slot: 2,
                item: "Star Jelly".to_owned()
            }
        );
        assert_eq!(scheduler.next_due_ms(), Some(T0 + 51_000));

        // A slot with zero interval and zero cooldown is manual-only: it is
        // never selected automatically but trigger_slot still works.
        let mut manual_only = HotbarScheduler::new();
        manual_only.bind(4, "Manual Item", 0, 0).unwrap();
        assert!(!manual_only.slot(4).unwrap().is_scheduled());
        assert_eq!(manual_only.next_due_ms(), None);
        assert_eq!(manual_only.next_action(T0 + 1_000_000), HotbarAction::Idle);
        assert_eq!(
            manual_only.trigger_slot(4, T0).unwrap(),
            HotbarAction::UseSlot {
                slot: 4,
                item: "Manual Item".to_owned()
            }
        );
        assert_eq!(manual_only.next_action(T0 + 1_000_000), HotbarAction::Idle);
    }

    // ----- Auto-Jelly -----------------------------------------------------

    fn auto_jelly(overrides: impl FnOnce(&mut AutoJellyConfig)) -> AutoJellyController {
        let mut config = AutoJellyConfig {
            enabled: true,
            ..AutoJellyConfig::default()
        };
        overrides(&mut config);
        AutoJellyController::new(config).unwrap()
    }

    #[test]
    fn auto_jelly_config_defaults_and_mandatory_safety_cap() {
        let config = AutoJellyConfig::default();
        assert!(!config.enabled);
        assert!(!config.require_mutation);
        assert!(config.bee_types.is_empty());
        assert!(config.mutations.is_empty());
        assert!(!config.stop_gifted);
        assert!(!config.stop_mythic);
        assert_eq!(config.max_jellies, DEFAULT_MAX_JELLIES);
        config.validate().unwrap();
        let parsed: AutoJellyConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, config);
        let round: AutoJellyConfig =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(round, config);

        // A zero or oversized safety cap is refused.
        let mut zero = config.clone();
        zero.max_jellies = 0;
        assert_eq!(
            AutoJellyController::new(zero).err(),
            Some(AutoJellyError::InvalidSafetyCap(0))
        );
        let mut huge = config;
        huge.max_jellies = MAX_ALLOWED_JELLIES + 1;
        assert_eq!(
            AutoJellyController::new(huge).err(),
            Some(AutoJellyError::InvalidSafetyCap(MAX_ALLOWED_JELLIES + 1))
        );
    }

    #[test]
    fn auto_jelly_disabled_stops_immediately() {
        let mut ctl = AutoJellyController::new(AutoJellyConfig::default()).unwrap();
        assert_eq!(
            ctl.next_action(),
            AutoJellyAction::Stop {
                reason: JellyStopReason::Disabled
            }
        );
        assert!(ctl.is_stopped());
        assert_eq!(ctl.jellies_used(), 0);
        assert_eq!(
            ctl.next_action(),
            AutoJellyAction::Stop {
                reason: JellyStopReason::Disabled
            }
        );
        assert_eq!(ctl.stop_reason().unwrap().key(), "disabled");
    }

    #[test]
    fn auto_jelly_safety_cap_hard_stops_even_when_rolls_never_match() {
        let mut ctl = auto_jelly(|config| {
            config.max_jellies = 2;
            config.bee_types = vec!["Tadpole".into()];
        });
        // Jelly 1.
        assert_eq!(
            ctl.next_action(),
            AutoJellyAction::UseJelly {
                use_index: 1,
                remaining_budget: 1
            }
        );
        assert!(ctl.is_awaiting_roll());
        // Repeated polls while waiting do not spend more jellies.
        assert_eq!(ctl.next_action(), AutoJellyAction::Idle);
        assert_eq!(ctl.jellies_used(), 1);
        assert_eq!(
            ctl.observe_roll(&JellyRollObservation::new("Basic Bee")),
            Ok(None)
        );
        assert!(!ctl.is_awaiting_roll());
        // Jelly 2 — budget now zero.
        assert_eq!(
            ctl.next_action(),
            AutoJellyAction::UseJelly {
                use_index: 2,
                remaining_budget: 0
            }
        );
        assert_eq!(
            ctl.observe_roll(&JellyRollObservation::new("Basic Bee")),
            Ok(None)
        );
        assert_eq!(ctl.remaining_budget(), 0);
        // Safety cap reached: never a third jelly even though the roll did not match.
        assert_eq!(
            ctl.next_action(),
            AutoJellyAction::Stop {
                reason: JellyStopReason::SafetyCapReached { cap: 2 }
            }
        );
        assert_eq!(ctl.jellies_used(), 2);
        assert_eq!(ctl.rolls_observed(), 2);
        assert!(ctl.is_stopped());
        assert_eq!(ctl.stop_reason().unwrap().key(), "safety_cap_reached");
        // Terminal state persists and never spends more.
        for _ in 0..5 {
            assert_eq!(
                ctl.next_action(),
                AutoJellyAction::Stop {
                    reason: JellyStopReason::SafetyCapReached { cap: 2 }
                }
            );
        }
        assert_eq!(ctl.jellies_used(), 2);
        // Reset starts a fresh budget.
        ctl.reset().unwrap();
        assert!(!ctl.is_stopped());
        assert_eq!(ctl.jellies_used(), 0);
        assert_eq!(ctl.remaining_budget(), 2);
        assert_eq!(
            ctl.next_action(),
            AutoJellyAction::UseJelly {
                use_index: 1,
                remaining_budget: 1
            }
        );
    }

    #[test]
    fn auto_jelly_requirement_matching_bee_types_and_mutations() {
        // Require mutation + specific bee types + specific mutations.
        let mut ctl = auto_jelly(|config| {
            config.require_mutation = true;
            config.bee_types = vec!["Tadpole".into(), "Buoyant Bee".into()];
            config.mutations = vec!["Caustic".into()];
            config.max_jellies = 100;
        });
        let cases: [(&JellyRollObservation, bool); 6] = [
            // Wrong bee type.
            (
                &JellyRollObservation::new("Basic Bee").with_mutation("Caustic"),
                false,
            ),
            // Right bee type, no mutation.
            (&JellyRollObservation::new("Tadpole"), false),
            // Right bee, wrong mutation.
            (
                &JellyRollObservation::new("Tadpole").with_mutation("Electric"),
                false,
            ),
            // Right bee (case-insensitive), right mutation (case-insensitive).
            (
                &JellyRollObservation::new("tadpole").with_mutation("caustic"),
                true,
            ),
            (
                &JellyRollObservation::new("Buoyant Bee").with_mutation("Caustic"),
                true,
            ),
            (
                &JellyRollObservation::new("  Tadpole ").with_mutation(" Caustic "),
                true,
            ),
        ];
        for (observation, expected) in cases {
            assert_eq!(
                ctl.matches_requirements(observation),
                expected,
                "{observation:?}"
            );
        }

        // Walk through a stop on match.
        assert_eq!(
            ctl.next_action(),
            AutoJellyAction::UseJelly {
                use_index: 1,
                remaining_budget: 99
            }
        );
        assert_eq!(
            ctl.observe_roll(&JellyRollObservation::new("Basic Bee").with_mutation("Caustic")),
            Ok(None)
        );
        assert_eq!(
            ctl.next_action(),
            AutoJellyAction::UseJelly {
                use_index: 2,
                remaining_budget: 98
            }
        );
        let reason = ctl
            .observe_roll(&JellyRollObservation::new("Tadpole").with_mutation("Caustic"))
            .unwrap();
        assert_eq!(
            reason,
            Some(JellyStopReason::MatchedRequirement {
                bee_type: "Tadpole".into(),
                mutation: Some("Caustic".into()),
                gifted: false,
                mythic: false,
            })
        );
        assert_eq!(
            ctl.next_action(),
            AutoJellyAction::Stop {
                reason: JellyStopReason::MatchedRequirement {
                    bee_type: "Tadpole".into(),
                    mutation: Some("Caustic".into()),
                    gifted: false,
                    mythic: false,
                }
            }
        );
        assert_eq!(ctl.stop_reason().unwrap().key(), "matched_requirement");
    }

    #[test]
    fn auto_jelly_empty_criteria_accept_any_mask_and_stop_gifted_mythic() {
        // require_mutation alone: any mutation, any bee type.
        let ctl = auto_jelly(|config| config.require_mutation = true);
        assert!(!ctl.matches_requirements(&JellyRollObservation::new("Basic Bee")));
        assert!(ctl.matches_requirements(
            &JellyRollObservation::new("Basic Bee").with_mutation("Radioactive")
        ));
        assert!(
            ctl.matches_requirements(&JellyRollObservation::new("").with_mutation("Radioactive"))
        );

        // bee_types only.
        let ctl = auto_jelly(|config| config.bee_types = vec!["Tadpole".into()]);
        assert!(ctl.matches_requirements(&JellyRollObservation::new("tadpole")));
        assert!(!ctl.matches_requirements(&JellyRollObservation::new("Basic Bee")));
        assert!(!ctl.matches_requirements(&JellyRollObservation::new("")));

        // mutations list without require_mutation still requires a mutation.
        let ctl = auto_jelly(|config| config.mutations = vec!["Caustic".into()]);
        assert!(!ctl.matches_requirements(&JellyRollObservation::new("Tadpole")));
        assert!(ctl
            .matches_requirements(&JellyRollObservation::new("Tadpole").with_mutation("Caustic")));

        // stop_gifted fires before requirement match.
        let mut gifted = auto_jelly(|config| {
            config.stop_gifted = true;
            config.stop_mythic = true;
            config.bee_types = vec!["Tadpole".into()];
        });
        gifted.next_action();
        assert_eq!(
            gifted.observe_roll(&JellyRollObservation::new("Tadpole").with_gifted(true)),
            Ok(Some(JellyStopReason::RolledGifted {
                bee_type: "Tadpole".into()
            }))
        );
        assert_eq!(gifted.stop_reason().unwrap().key(), "rolled_gifted");

        let mut mythic = auto_jelly(|config| {
            config.stop_gifted = true;
            config.stop_mythic = true;
        });
        mythic.next_action();
        assert_eq!(
            mythic.observe_roll(&JellyRollObservation::new("Tadpole").with_mythic(true)),
            Ok(Some(JellyStopReason::RolledMythic {
                bee_type: "Tadpole".into()
            }))
        );
        // Gifted takes precedence when both flags are set on one roll.
        mythic.reset().unwrap();
        mythic.next_action();
        assert_eq!(
            mythic.observe_roll(
                &JellyRollObservation::new("Tadpole")
                    .with_gifted(true)
                    .with_mythic(true)
            ),
            Ok(Some(JellyStopReason::RolledGifted {
                bee_type: "Tadpole".into()
            }))
        );

        // No criteria at all: the first roll satisfies requirements.
        let mut plain = auto_jelly(|_| {});
        plain.next_action();
        assert!(matches!(
            plain.observe_roll(&JellyRollObservation::new("Basic Bee")),
            Ok(Some(JellyStopReason::MatchedRequirement { .. }))
        ));
    }

    #[test]
    fn auto_jelly_observe_without_pending_roll_errors_and_observation_round_trips() {
        let mut ctl = auto_jelly(|config| config.stop_gifted = true);
        assert_eq!(
            ctl.observe_roll(&JellyRollObservation::new("Basic Bee")),
            Err(AutoJellyError::NoPendingRoll)
        );
        ctl.next_action();
        // After observing once, a second observation without a new jelly errors.
        ctl.observe_roll(&JellyRollObservation::new("Basic Bee"))
            .unwrap();
        assert_eq!(
            ctl.observe_roll(&JellyRollObservation::new("Basic Bee")),
            Err(AutoJellyError::NoPendingRoll)
        );
        assert_eq!(ctl.rolls_observed(), 1);
        assert_eq!(ctl.jellies_used(), 1);

        let observation = JellyRollObservation::new("Tadpole")
            .with_mutation("Caustic")
            .with_gifted(true)
            .with_mythic(false);
        let json = serde_json::to_string(&observation).unwrap();
        let parsed: JellyRollObservation = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, observation);
        assert_eq!(observation.bee_type, "Tadpole");
        assert_eq!(observation.mutation.as_deref(), Some("Caustic"));
        assert!(observation.gifted);
        assert!(!observation.mythic);
        assert_eq!(observation.confidence, 1.0);
    }
}
