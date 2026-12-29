//! RBC Gather and Fuzzy Alt coordination (Wave 2).
//!
//! [`RbcController`] tracks the RBC round state machine for the `Main` role and
//! coordinates up to three Fuzzy Alts (`slot 1..=3`):
//!
//! * Pollen field targets: `any_pollen_field`, `white_pollen_field`, and
//!   `blue_pollen_field` (default `blueflower`).
//! * `field_navigation_mode`: `Manual` (never auto-switches),
//!   `EasyHard` (any → white → blue), `HardEasy` (blue → white → any).
//! * `switch_threshold`: number of completed rounds on a field before moving
//!   to the next field in the navigation order (`0` disables switching).
//! * `detect_quest_after_round`: every N completed rounds emits
//!   [`RbcAction::DetectQuest`] (Main only).
//! * Field Picker open / highlight / close / select state.
//! * Alt redirect dispatch ([`RbcAction::MoveAlt`], [`RbcAction::ResetAlt`]),
//!   per-slot strengths (`alt1..alt3`), and `max_alts_on_field` crowd control.
//! * Fuzzy Alt disconnect-recovery transitions controlled by
//!   `alt_rejoin_on_death` and `alt_reset_disabled`.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Number of Fuzzy Alt slots (`alt1..alt3`).
pub const ALT_SLOTS: usize = 3;
/// Highest selectable alt strength.
pub const MAX_ALT_STRENGTH: u8 = 10;

/// Role in the RBC squad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RbcRole {
    #[default]
    Main,
    FuzzyAlt,
}

impl RbcRole {
    /// Configuration key (`main` / `fuzzy`, matching the core config schema).
    pub const fn key(self) -> &'static str {
        match self {
            RbcRole::Main => "main",
            RbcRole::FuzzyAlt => "fuzzy",
        }
    }

    /// Human readable label.
    pub const fn display_name(self) -> &'static str {
        match self {
            RbcRole::Main => "Main",
            RbcRole::FuzzyAlt => "Fuzzy Alt",
        }
    }

    /// Parse a configuration string (`main`, `fuzzy`, `fuzzy_alt`, ...).
    pub fn from_key(raw: &str) -> Option<Self> {
        let normalized = raw.trim().to_ascii_lowercase().replace([' ', '-'], "_");
        match normalized.as_str() {
            "main" => Some(RbcRole::Main),
            "fuzzy" | "fuzzy_alt" | "alt" => Some(RbcRole::FuzzyAlt),
            _ => None,
        }
    }
}

/// Field navigation mode for rotating pollen fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum FieldNavigationMode {
    /// Stay on the selected field; switching only happens manually.
    #[default]
    Manual,
    /// Rotate any → white → blue.
    EasyHard,
    /// Rotate blue → white → any.
    HardEasy,
}

impl FieldNavigationMode {
    /// Configuration key.
    pub const fn key(self) -> &'static str {
        match self {
            FieldNavigationMode::Manual => "manual",
            FieldNavigationMode::EasyHard => "easy-hard",
            FieldNavigationMode::HardEasy => "hard-easy",
        }
    }

    /// Parse a configuration string.
    pub fn from_key(raw: &str) -> Option<Self> {
        let normalized = raw.trim().to_ascii_lowercase().replace('_', "-");
        match normalized.as_str() {
            "manual" => Some(FieldNavigationMode::Manual),
            "easy-hard" | "easyhard" => Some(FieldNavigationMode::EasyHard),
            "hard-easy" | "hardeasy" => Some(FieldNavigationMode::HardEasy),
            _ => None,
        }
    }
}

/// RBC configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RbcConfig {
    /// Master enable flag.
    pub enabled: bool,
    /// Main or Fuzzy Alt role.
    pub role: RbcRole,
    /// Field gathered when any pollen is needed.
    pub any_pollen_field: String,
    /// Field gathered when white pollen is needed.
    pub white_pollen_field: String,
    /// Field gathered when blue pollen is needed (default `blueflower`).
    pub blue_pollen_field: String,
    /// Field navigation mode.
    pub navigation_mode: FieldNavigationMode,
    /// Completed rounds on a field before switching (`0` = never).
    pub switch_threshold: u32,
    /// Rejoin the alt automatically when it disconnects / dies.
    pub alt_rejoin_on_death: bool,
    /// Disable resetting an alt after it disconnects.
    pub alt_reset_disabled: bool,
    /// Run quest detection every N completed rounds (`0` = never).
    pub detect_quest_after_round: u32,
    /// Per-alt strengths for slots 1..=3 (`1..=10`).
    pub alt_strengths: [u8; ALT_SLOTS],
    /// Maximum number of alts allowed on a single field (`0` = unlimited).
    pub max_alts_on_field: u32,
}

impl Default for RbcConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            role: RbcRole::Main,
            any_pollen_field: "dandelion".to_owned(),
            white_pollen_field: "pineapple".to_owned(),
            blue_pollen_field: "blueflower".to_owned(),
            navigation_mode: FieldNavigationMode::Manual,
            switch_threshold: 0,
            alt_rejoin_on_death: false,
            alt_reset_disabled: false,
            detect_quest_after_round: 5,
            alt_strengths: [MAX_ALT_STRENGTH; ALT_SLOTS],
            max_alts_on_field: 0,
        }
    }
}

impl RbcConfig {
    /// Validate thresholds, strengths, and field names.
    pub fn validate(&self) -> Result<(), RbcError> {
        if self.switch_threshold > 100 {
            return Err(RbcError::InvalidConfig(
                "switch_threshold must be <= 100".to_owned(),
            ));
        }
        if self.detect_quest_after_round > 100 {
            return Err(RbcError::InvalidConfig(
                "detect_quest_after_round must be <= 100".to_owned(),
            ));
        }
        if self.max_alts_on_field > 8 {
            return Err(RbcError::InvalidConfig(
                "max_alts_on_field must be <= 8".to_owned(),
            ));
        }
        for (index, strength) in self.alt_strengths.iter().enumerate() {
            if !(1..=MAX_ALT_STRENGTH).contains(strength) {
                return Err(RbcError::InvalidAltStrength {
                    slot: (index + 1) as u8,
                    strength: *strength,
                });
            }
        }
        for field in [
            &self.any_pollen_field,
            &self.white_pollen_field,
            &self.blue_pollen_field,
        ] {
            if !is_valid_field_name(field) {
                return Err(RbcError::EmptyField);
            }
        }
        Ok(())
    }
}

fn is_valid_field_name(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= 48
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-'))
}

fn normalize_field(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// Typed RBC actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RbcAction {
    /// Gather the given field.
    GatherField { field: String },
    /// Redirect an alt slot (1..=3) to a field.
    MoveAlt { slot: u8, field: String },
    /// Reset an alt slot (1..=3) character.
    ResetAlt { slot: u8 },
    /// Run quest detection after the round (Main only).
    DetectQuest,
    /// Wait for the in-progress round to finish.
    WaitRound,
    /// Nothing to do.
    Idle,
}

/// Field Picker UI state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FieldPickerState {
    /// Whether the picker is open.
    pub open: bool,
    /// Highlighted field (keyboard navigation).
    pub highlighted: Option<String>,
    /// Last selected field.
    pub selected: Option<String>,
}

/// Outcome of an alt disconnect (Fuzzy Alt disconnect-recovery transition).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RbcAltRecovery {
    /// Reconnect the alt and send it back to its field.
    Rejoin { slot: u8, field: String },
    /// Reset the alt character after the disconnect.
    Reset { slot: u8 },
    /// Leave the alt offline (no rejoin or reset configured).
    Abandon { slot: u8 },
}

impl RbcAltRecovery {
    /// Map the recovery decision to the next [`RbcAction`].
    pub fn into_action(self) -> RbcAction {
        match self {
            RbcAltRecovery::Rejoin { slot, field } => RbcAction::MoveAlt { slot, field },
            RbcAltRecovery::Reset { slot } => RbcAction::ResetAlt { slot },
            RbcAltRecovery::Abandon { .. } => RbcAction::Idle,
        }
    }
}

/// Errors produced by RBC helpers.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RbcError {
    /// Controller disabled.
    #[error("rbc gather is disabled")]
    Disabled,
    /// Slot outside `1..=3`.
    #[error("invalid alt slot {0}; expected 1..=3")]
    InvalidSlot(u8),
    /// Empty or invalid field name.
    #[error("field name must not be empty or contain invalid characters")]
    EmptyField,
    /// Alt strength outside `1..=10`.
    #[error("alt strength {strength} out of range 1..=10 for slot {slot}")]
    InvalidAltStrength { slot: u8, strength: u8 },
    /// Configuration is invalid.
    #[error("invalid rbc config: {0}")]
    InvalidConfig(String),
    /// Field picker is not open.
    #[error("field picker is not open")]
    PickerClosed,
    /// A round is already running.
    #[error("a round is already in progress")]
    RoundInProgress,
    /// No round is running.
    #[error("no round is in progress")]
    NoRoundInProgress,
    /// No field is selected and navigation is manual.
    #[error("no gather field selected")]
    NoFieldSelected,
    /// `max_alts_on_field` would be exceeded.
    #[error("field {field} already has the maximum of {max} alts")]
    AltLimitReached { field: String, max: u32 },
}

fn slot_index(slot: u8) -> Result<usize, RbcError> {
    if (1..=ALT_SLOTS as u8).contains(&slot) {
        Ok(usize::from(slot - 1))
    } else {
        Err(RbcError::InvalidSlot(slot))
    }
}

/// RBC Gather / Fuzzy Alt coordinator.
#[derive(Debug, Clone)]
pub struct RbcController {
    config: RbcConfig,
    current_field: Option<String>,
    rounds_on_field: u32,
    round_count: u32,
    round_in_progress: bool,
    round_started_at_ms: Option<i64>,
    picker: FieldPickerState,
    alt_fields: [Option<String>; ALT_SLOTS],
    alt_connected: [bool; ALT_SLOTS],
    pending_rejoin: [bool; ALT_SLOTS],
}

impl RbcController {
    /// Create a controller, validating the configuration.
    pub fn new(config: RbcConfig) -> Result<Self, RbcError> {
        config.validate()?;
        Ok(Self {
            config,
            current_field: None,
            rounds_on_field: 0,
            round_count: 0,
            round_in_progress: false,
            round_started_at_ms: None,
            picker: FieldPickerState::default(),
            alt_fields: [None, None, None],
            alt_connected: [false; ALT_SLOTS],
            pending_rejoin: [false; ALT_SLOTS],
        })
    }

    /// Read-only configuration.
    pub fn config(&self) -> &RbcConfig {
        &self.config
    }

    /// Mutable configuration. Callers should keep values valid (strengths in
    /// `1..=10`, thresholds within bounds).
    pub fn config_mut(&mut self) -> &mut RbcConfig {
        &mut self.config
    }

    /// Role.
    pub fn role(&self) -> RbcRole {
        self.config.role
    }

    /// Currently selected gather field.
    pub fn current_field(&self) -> Option<&str> {
        self.current_field.as_deref()
    }

    /// Whether a round is currently in progress.
    pub fn is_round_in_progress(&self) -> bool {
        self.round_in_progress
    }

    /// Total rounds started.
    pub fn round_count(&self) -> u32 {
        self.round_count
    }

    /// Completed rounds on the current field since the last switch.
    pub fn rounds_on_field(&self) -> u32 {
        self.rounds_on_field
    }

    /// Timestamp of the round start, if a round is running.
    pub fn round_started_at_ms(&self) -> Option<i64> {
        self.round_started_at_ms
    }

    /// Current Field Picker state.
    pub fn picker(&self) -> &FieldPickerState {
        &self.picker
    }

    /// Ordered pollen-field rotation for the configured navigation mode.
    pub fn field_rotation(&self) -> Vec<String> {
        let mut base: Vec<String> = Vec::new();
        for field in [
            &self.config.any_pollen_field,
            &self.config.white_pollen_field,
            &self.config.blue_pollen_field,
        ] {
            let trimmed = field.trim();
            if trimmed.is_empty() {
                continue;
            }
            if base
                .iter()
                .any(|existing| normalize_field(existing) == normalize_field(trimmed))
            {
                continue;
            }
            base.push(trimmed.to_owned());
        }
        match self.config.navigation_mode {
            FieldNavigationMode::Manual | FieldNavigationMode::EasyHard => base,
            FieldNavigationMode::HardEasy => {
                base.reverse();
                base
            }
        }
    }

    /// Next field after `current` in the rotation, or `None` in `Manual` mode
    /// (or when the rotation has fewer than two distinct fields).
    pub fn next_field_after(&self, current: &str) -> Option<String> {
        if self.config.navigation_mode == FieldNavigationMode::Manual {
            return None;
        }
        let rotation = self.field_rotation();
        if rotation.len() < 2 {
            return None;
        }
        let needle = normalize_field(current);
        let position = rotation
            .iter()
            .position(|field| normalize_field(field) == needle);
        let next_index = match position {
            Some(index) => (index + 1) % rotation.len(),
            None => 0,
        };
        Some(rotation[next_index].clone())
    }

    /// Explicitly select a gather field (hotkey / field picker result).
    pub fn select_field(&mut self, field: &str) -> Result<RbcAction, RbcError> {
        if !is_valid_field_name(field) {
            return Err(RbcError::EmptyField);
        }
        let field = field.trim().to_owned();
        self.current_field = Some(field.clone());
        self.rounds_on_field = 0;
        self.picker.open = false;
        self.picker.highlighted = None;
        self.picker.selected = Some(field.clone());
        Ok(RbcAction::GatherField { field })
    }

    /// Whether the `switch_threshold` has been reached on the current field.
    pub fn should_switch(&self) -> bool {
        self.config.navigation_mode != FieldNavigationMode::Manual
            && self.config.switch_threshold > 0
            && self.rounds_on_field >= self.config.switch_threshold
    }

    /// Open the Field Picker. Highlights the current field (or the first field
    /// in the rotation).
    pub fn open_field_picker(&mut self) -> bool {
        let was_open = self.picker.open;
        self.picker.open = true;
        if self.picker.highlighted.is_none() {
            let highlight = self
                .current_field
                .clone()
                .or_else(|| self.field_rotation().into_iter().next());
            self.picker.highlighted = highlight;
        }
        was_open
    }

    /// Close the Field Picker (keeps the last selection).
    pub fn close_field_picker(&mut self) -> bool {
        let was_open = self.picker.open;
        self.picker.open = false;
        self.picker.highlighted = None;
        was_open
    }

    /// Move the Field Picker highlight.
    pub fn picker_highlight(&mut self, field: &str) -> Result<(), RbcError> {
        if !self.picker.open {
            return Err(RbcError::PickerClosed);
        }
        if !is_valid_field_name(field) {
            return Err(RbcError::EmptyField);
        }
        self.picker.highlighted = Some(field.trim().to_owned());
        Ok(())
    }

    /// Select the highlighted picker entry.
    pub fn picker_select_highlighted(&mut self) -> Result<RbcAction, RbcError> {
        if !self.picker.open {
            return Err(RbcError::PickerClosed);
        }
        let field = self
            .picker
            .highlighted
            .clone()
            .ok_or(RbcError::NoFieldSelected)?;
        self.select_field(&field)
    }

    /// Select a field through the Field Picker. Requires the picker to be
    /// open; on success the picker closes and [`RbcAction::GatherField`] is
    /// returned for both roles.
    pub fn picker_select(&mut self, field: &str) -> Result<RbcAction, RbcError> {
        if !self.picker.open {
            return Err(RbcError::PickerClosed);
        }
        let action = self.select_field(field)?;
        self.picker.open = false;
        Ok(action)
    }

    /// Compute the current declarative action without mutating round state.
    pub fn next_action(&mut self) -> RbcAction {
        if !self.config.enabled {
            return RbcAction::Idle;
        }
        if self.round_in_progress {
            return RbcAction::WaitRound;
        }
        if self.current_field.is_none() {
            if self.config.role == RbcRole::FuzzyAlt {
                return RbcAction::Idle;
            }
            if self.config.navigation_mode == FieldNavigationMode::Manual {
                return RbcAction::Idle;
            }
            if let Some(first) = self.field_rotation().into_iter().next() {
                self.current_field = Some(first);
            } else {
                return RbcAction::Idle;
            }
        }
        match &self.current_field {
            Some(field) => RbcAction::GatherField {
                field: field.clone(),
            },
            None => RbcAction::Idle,
        }
    }

    /// Start a round: returns [`RbcAction::WaitRound`] while the round runs.
    pub fn start_round(&mut self, now_ms: i64) -> Result<RbcAction, RbcError> {
        if !self.config.enabled {
            return Err(RbcError::Disabled);
        }
        if self.round_in_progress {
            return Err(RbcError::RoundInProgress);
        }
        if self.current_field.is_none()
            && self.config.role == RbcRole::Main
            && self.config.navigation_mode != FieldNavigationMode::Manual
        {
            self.current_field = self.field_rotation().into_iter().next();
        }
        if self.current_field.is_none() {
            return Err(RbcError::NoFieldSelected);
        }
        self.round_in_progress = true;
        self.round_started_at_ms = Some(now_ms);
        self.round_count = self.round_count.saturating_add(1);
        Ok(RbcAction::WaitRound)
    }

    /// Complete the in-progress round and return the follow-up actions:
    ///
    /// * [`RbcAction::DetectQuest`] when `detect_quest_after_round` divides the
    ///   round count (Main only).
    /// * [`RbcAction::GatherField`] with the next field when `switch_threshold`
    ///   was reached in a non-manual navigation mode.
    pub fn on_round_completed(&mut self, _now_ms: i64) -> Result<Vec<RbcAction>, RbcError> {
        if !self.config.enabled {
            return Err(RbcError::Disabled);
        }
        if !self.round_in_progress {
            return Err(RbcError::NoRoundInProgress);
        }
        self.round_in_progress = false;
        self.round_started_at_ms = None;
        self.rounds_on_field = self.rounds_on_field.saturating_add(1);
        let mut actions = Vec::new();
        if self.config.role == RbcRole::Main
            && self.config.detect_quest_after_round > 0
            && self.round_count % self.config.detect_quest_after_round == 0
        {
            actions.push(RbcAction::DetectQuest);
        }
        if self.should_switch() {
            if let Some(current) = self.current_field.clone() {
                if let Some(next) = self.next_field_after(&current) {
                    self.current_field = Some(next.clone());
                    self.rounds_on_field = 0;
                    actions.push(RbcAction::GatherField { field: next });
                }
            }
        }
        Ok(actions)
    }

    /// Handle an external "RBC reset received" command: cancels the running
    /// round and resets the per-field round counter (alt assignments stay).
    pub fn on_reset_received(&mut self) {
        self.round_in_progress = false;
        self.round_started_at_ms = None;
        self.rounds_on_field = 0;
    }

    /// Alt slot's assigned field.
    pub fn alt_field(&self, slot: u8) -> Result<Option<&str>, RbcError> {
        let index = slot_index(slot)?;
        Ok(self.alt_fields[index].as_deref())
    }

    /// Whether the alt slot is currently connected.
    pub fn alt_connected(&self, slot: u8) -> Result<bool, RbcError> {
        let index = slot_index(slot)?;
        Ok(self.alt_connected[index])
    }

    /// Whether the alt slot is waiting for a reconnect.
    pub fn pending_rejoin(&self, slot: u8) -> Result<bool, RbcError> {
        let index = slot_index(slot)?;
        Ok(self.pending_rejoin[index])
    }

    /// Number of connected alts assigned to `field`.
    pub fn alts_on_field(&self, field: &str) -> usize {
        let needle = normalize_field(field);
        self.alt_fields
            .iter()
            .enumerate()
            .filter(|(index, assigned)| {
                self.alt_connected[*index]
                    && assigned
                        .as_deref()
                        .is_some_and(|value| normalize_field(value) == needle)
            })
            .count()
    }

    /// Strength configured for an alt slot.
    pub fn alt_strength(&self, slot: u8) -> Result<u8, RbcError> {
        let index = slot_index(slot)?;
        Ok(self.config.alt_strengths[index])
    }

    /// Update an alt slot's strength (`1..=10`).
    pub fn set_alt_strength(&mut self, slot: u8, strength: u8) -> Result<(), RbcError> {
        let index = slot_index(slot)?;
        if !(1..=MAX_ALT_STRENGTH).contains(&strength) {
            return Err(RbcError::InvalidAltStrength { slot, strength });
        }
        self.config.alt_strengths[index] = strength;
        Ok(())
    }

    /// Assign an alt slot to a field (Main dispatch). Enforces
    /// `max_alts_on_field` when set.
    pub fn assign_alt(&mut self, slot: u8, field: &str) -> Result<RbcAction, RbcError> {
        if !self.config.enabled {
            return Err(RbcError::Disabled);
        }
        let index = slot_index(slot)?;
        if !is_valid_field_name(field) {
            return Err(RbcError::EmptyField);
        }
        let field = field.trim().to_owned();
        let max = self.config.max_alts_on_field;
        if max > 0 {
            let already_on_field = self.alt_connected[index]
                && self.alt_fields[index]
                    .as_deref()
                    .is_some_and(|assigned| normalize_field(assigned) == normalize_field(&field));
            if !already_on_field {
                let occupied = self.alts_on_field(&field);
                if occupied >= max as usize {
                    return Err(RbcError::AltLimitReached { field, max });
                }
            }
        }
        self.alt_fields[index] = Some(field.clone());
        self.alt_connected[index] = true;
        self.pending_rejoin[index] = false;
        Ok(RbcAction::MoveAlt { slot, field })
    }

    /// Release an alt slot's field assignment and mark it offline.
    pub fn release_alt(&mut self, slot: u8) -> Result<(), RbcError> {
        let index = slot_index(slot)?;
        self.alt_fields[index] = None;
        self.alt_connected[index] = false;
        self.pending_rejoin[index] = false;
        Ok(())
    }

    /// Handle an alt disconnect / death and return the configured recovery.
    ///
    /// * `alt_rejoin_on_death` → [`RbcAltRecovery::Rejoin`] (keeps the field
    ///   assignment and marks the slot for rejoin once it reconnects).
    /// * otherwise, when resets are allowed (`alt_reset_disabled == false`) →
    ///   [`RbcAltRecovery::Reset`] (clears the field assignment).
    /// * otherwise (resets disabled) → [`RbcAltRecovery::Abandon`].
    /// * disabled controller → [`RbcAltRecovery::Abandon`].
    pub fn on_alt_disconnected(&mut self, slot: u8) -> Result<RbcAltRecovery, RbcError> {
        let index = slot_index(slot)?;
        self.alt_connected[index] = false;
        if !self.config.enabled {
            return Ok(RbcAltRecovery::Abandon { slot });
        }
        if self.config.alt_rejoin_on_death {
            if let Some(field) = self.alt_fields[index].clone() {
                self.pending_rejoin[index] = true;
                return Ok(RbcAltRecovery::Rejoin { slot, field });
            }
            return Ok(RbcAltRecovery::Abandon { slot });
        }
        if !self.config.alt_reset_disabled {
            self.alt_fields[index] = None;
            self.pending_rejoin[index] = false;
            return Ok(RbcAltRecovery::Reset { slot });
        }
        self.alt_fields[index] = None;
        self.pending_rejoin[index] = false;
        Ok(RbcAltRecovery::Abandon { slot })
    }

    /// Handle an alt reconnect. Returns [`RbcAction::MoveAlt`] when a rejoin is
    /// pending for the slot, otherwise `None`.
    pub fn on_alt_reconnected(&mut self, slot: u8) -> Result<Option<RbcAction>, RbcError> {
        let index = slot_index(slot)?;
        self.alt_connected[index] = true;
        if self.pending_rejoin[index] {
            if let Some(field) = self.alt_fields[index].clone() {
                self.pending_rejoin[index] = false;
                return Ok(Some(RbcAction::MoveAlt { slot, field }));
            }
            self.pending_rejoin[index] = false;
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled_config(overrides: impl FnOnce(&mut RbcConfig)) -> RbcConfig {
        let mut config = RbcConfig {
            enabled: true,
            ..RbcConfig::default()
        };
        overrides(&mut config);
        config
    }

    fn controller(overrides: impl FnOnce(&mut RbcConfig)) -> RbcController {
        RbcController::new(enabled_config(overrides)).unwrap()
    }

    #[test]
    fn role_and_navigation_mode_keys_round_trip() {
        assert_eq!(RbcRole::Main.key(), "main");
        assert_eq!(RbcRole::FuzzyAlt.key(), "fuzzy");
        assert_eq!(RbcRole::from_key("main"), Some(RbcRole::Main));
        assert_eq!(RbcRole::from_key("fuzzy"), Some(RbcRole::FuzzyAlt));
        assert_eq!(RbcRole::from_key("Fuzzy Alt"), Some(RbcRole::FuzzyAlt));
        assert_eq!(RbcRole::from_key("other"), None);
        assert_eq!(RbcRole::FuzzyAlt.display_name(), "Fuzzy Alt");
        assert_eq!(
            serde_json::to_string(&RbcRole::FuzzyAlt).unwrap(),
            "\"fuzzy_alt\""
        );

        assert_eq!(FieldNavigationMode::Manual.key(), "manual");
        assert_eq!(FieldNavigationMode::EasyHard.key(), "easy-hard");
        assert_eq!(FieldNavigationMode::HardEasy.key(), "hard-easy");
        for mode in [
            FieldNavigationMode::Manual,
            FieldNavigationMode::EasyHard,
            FieldNavigationMode::HardEasy,
        ] {
            assert_eq!(FieldNavigationMode::from_key(mode.key()), Some(mode));
        }
        assert_eq!(
            FieldNavigationMode::from_key("easy_hard"),
            Some(FieldNavigationMode::EasyHard)
        );
        assert_eq!(FieldNavigationMode::from_key("nope"), None);
        assert_eq!(
            serde_json::to_string(&FieldNavigationMode::HardEasy).unwrap(),
            "\"hard-easy\""
        );
    }

    #[test]
    fn config_defaults_validation_and_serde() {
        let config = RbcConfig::default();
        assert!(!config.enabled);
        assert_eq!(config.role, RbcRole::Main);
        assert_eq!(config.blue_pollen_field, "blueflower");
        assert_eq!(config.white_pollen_field, "pineapple");
        assert_eq!(config.any_pollen_field, "dandelion");
        assert_eq!(config.navigation_mode, FieldNavigationMode::Manual);
        assert_eq!(config.switch_threshold, 0);
        assert!(!config.alt_rejoin_on_death);
        assert!(!config.alt_reset_disabled);
        assert_eq!(config.detect_quest_after_round, 5);
        assert_eq!(config.alt_strengths, [10, 10, 10]);
        assert_eq!(config.max_alts_on_field, 0);
        config.validate().unwrap();

        let parsed: RbcConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, config);
        let round: RbcConfig =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(round, config);

        let mut bad_strength = config.clone();
        bad_strength.alt_strengths[1] = 0;
        assert_eq!(
            RbcController::new(bad_strength).unwrap_err(),
            RbcError::InvalidAltStrength {
                slot: 2,
                strength: 0
            }
        );
        let mut bad_threshold = config.clone();
        bad_threshold.switch_threshold = 101;
        assert!(matches!(
            RbcController::new(bad_threshold),
            Err(RbcError::InvalidConfig(_))
        ));
        let mut bad_max = config.clone();
        bad_max.max_alts_on_field = 9;
        assert!(matches!(
            RbcController::new(bad_max),
            Err(RbcError::InvalidConfig(_))
        ));
        let mut bad_field = config.clone();
        bad_field.any_pollen_field = "  ".into();
        assert_eq!(
            RbcController::new(bad_field).unwrap_err(),
            RbcError::EmptyField
        );
        let mut bad_detect = config.clone();
        bad_detect.detect_quest_after_round = 101;
        assert!(matches!(
            RbcController::new(bad_detect),
            Err(RbcError::InvalidConfig(_))
        ));
    }

    #[test]
    fn field_rotation_respects_navigation_mode() {
        let easy_hard = controller(|config| {
            config.navigation_mode = FieldNavigationMode::EasyHard;
        });
        assert_eq!(
            easy_hard.field_rotation(),
            vec![
                "dandelion".to_owned(),
                "pineapple".to_owned(),
                "blueflower".to_owned()
            ]
        );
        assert_eq!(
            easy_hard.next_field_after("dandelion").as_deref(),
            Some("pineapple")
        );
        assert_eq!(
            easy_hard.next_field_after("pineapple").as_deref(),
            Some("blueflower")
        );
        // Wraps around to the first field.
        assert_eq!(
            easy_hard.next_field_after("blueflower").as_deref(),
            Some("dandelion")
        );
        // Case-insensitive matching.
        assert_eq!(
            easy_hard.next_field_after("PINEAPPLE").as_deref(),
            Some("blueflower")
        );
        // Unknown current field starts at the head of the rotation.
        assert_eq!(
            easy_hard.next_field_after("cactus").as_deref(),
            Some("dandelion")
        );

        let hard_easy = controller(|config| {
            config.navigation_mode = FieldNavigationMode::HardEasy;
        });
        assert_eq!(
            hard_easy.field_rotation(),
            vec![
                "blueflower".to_owned(),
                "pineapple".to_owned(),
                "dandelion".to_owned()
            ]
        );
        assert_eq!(
            hard_easy.next_field_after("blueflower").as_deref(),
            Some("pineapple")
        );
        assert_eq!(
            hard_easy.next_field_after("dandelion").as_deref(),
            Some("blueflower")
        );

        // Manual never auto-switches.
        let manual = controller(|_| {});
        assert_eq!(manual.next_field_after("dandelion"), None);

        // Duplicate fields collapse to a single rotation entry
        // (case-insensitive comparison keeps the first spelling).
        let dedup = controller(|config| {
            config.white_pollen_field = "BlueFlower".to_owned();
            config.navigation_mode = FieldNavigationMode::EasyHard;
        });
        assert_eq!(
            dedup.field_rotation(),
            vec!["dandelion".to_owned(), "BlueFlower".to_owned()]
        );
        // Two distinct entries remain (case-insensitive duplicates removed).
        assert_eq!(
            controller(|config| {
                config.any_pollen_field = "sunflower".into();
                config.white_pollen_field = "sunflower".into();
                config.navigation_mode = FieldNavigationMode::EasyHard;
            })
            .field_rotation(),
            vec!["sunflower".to_owned(), "blueflower".to_owned()]
        );
    }

    #[test]
    fn round_lifecycle_and_errors() {
        let mut ctl = controller(|config| {
            config.detect_quest_after_round = 0;
        });
        // Disabled controller is idle and rejects rounds.
        let mut disabled = RbcController::new(RbcConfig::default()).unwrap();
        assert_eq!(disabled.next_action(), RbcAction::Idle);
        assert_eq!(disabled.start_round(0), Err(RbcError::Disabled));

        // Manual mode without a field cannot start.
        assert_eq!(ctl.next_action(), RbcAction::Idle);
        assert_eq!(ctl.start_round(1_000), Err(RbcError::NoFieldSelected));
        assert_eq!(
            ctl.on_round_completed(1_000),
            Err(RbcError::NoRoundInProgress)
        );

        // Select a field then run two rounds.
        assert_eq!(
            ctl.select_field("sunflower"),
            Ok(RbcAction::GatherField {
                field: "sunflower".to_owned()
            })
        );
        assert_eq!(ctl.current_field(), Some("sunflower"));
        assert_eq!(
            ctl.next_action(),
            RbcAction::GatherField {
                field: "sunflower".to_owned()
            }
        );
        assert_eq!(ctl.start_round(2_000), Ok(RbcAction::WaitRound));
        assert!(ctl.is_round_in_progress());
        assert_eq!(ctl.next_action(), RbcAction::WaitRound);
        assert_eq!(ctl.round_count(), 1);
        assert_eq!(ctl.round_started_at_ms(), Some(2_000));
        assert_eq!(ctl.start_round(2_100), Err(RbcError::RoundInProgress));
        let follow_up = ctl.on_round_completed(5_000).unwrap();
        assert!(follow_up.is_empty());
        assert!(!ctl.is_round_in_progress());
        assert_eq!(ctl.round_started_at_ms(), None);
        assert_eq!(ctl.rounds_on_field(), 1);
        assert_eq!(
            ctl.next_action(),
            RbcAction::GatherField {
                field: "sunflower".to_owned()
            }
        );

        // Selecting an empty/invalid field fails.
        assert_eq!(ctl.select_field("   "), Err(RbcError::EmptyField));
        assert_eq!(ctl.select_field("bad/field"), Err(RbcError::EmptyField));

        // Reset received cancels the running round.
        ctl.start_round(6_000).unwrap();
        ctl.on_reset_received();
        assert!(!ctl.is_round_in_progress());
        assert_eq!(ctl.rounds_on_field(), 0);
    }

    #[test]
    fn auto_selects_first_rotation_field_for_main_in_non_manual_mode() {
        let mut ctl = controller(|config| {
            config.navigation_mode = FieldNavigationMode::EasyHard;
            config.detect_quest_after_round = 0;
        });
        assert_eq!(
            ctl.next_action(),
            RbcAction::GatherField {
                field: "dandelion".to_owned()
            }
        );
        assert_eq!(ctl.current_field(), Some("dandelion"));
        // A fuzzy alt waits for a redirect instead of picking a field.
        let mut alt = controller(|config| {
            config.role = RbcRole::FuzzyAlt;
            config.navigation_mode = FieldNavigationMode::HardEasy;
        });
        assert_eq!(alt.next_action(), RbcAction::Idle);
        assert_eq!(alt.start_round(0), Err(RbcError::NoFieldSelected));
        alt.select_field("blueflower").unwrap();
        assert_eq!(alt.start_round(10), Ok(RbcAction::WaitRound));
    }

    #[test]
    fn detect_quest_after_round_runs_on_main_only() {
        let mut ctl = controller(|config| {
            config.detect_quest_after_round = 2;
            config.navigation_mode = FieldNavigationMode::Manual;
        });
        ctl.select_field("rose").unwrap();
        // Round 1: no detect.
        ctl.start_round(0).unwrap();
        assert_eq!(ctl.on_round_completed(1).unwrap(), vec![]);
        // Round 2: detect quest fires.
        ctl.start_round(2).unwrap();
        assert_eq!(
            ctl.on_round_completed(3).unwrap(),
            vec![RbcAction::DetectQuest]
        );
        // Round 3: no detect; round 4: detect.
        ctl.start_round(4).unwrap();
        assert_eq!(ctl.on_round_completed(5).unwrap(), vec![]);
        ctl.start_round(6).unwrap();
        assert_eq!(
            ctl.on_round_completed(7).unwrap(),
            vec![RbcAction::DetectQuest]
        );

        // Fuzzy alt never runs quest detection.
        let mut alt = controller(|config| {
            config.role = RbcRole::FuzzyAlt;
            config.detect_quest_after_round = 1;
        });
        alt.select_field("rose").unwrap();
        alt.start_round(0).unwrap();
        assert!(alt.on_round_completed(1).unwrap().is_empty());

        // detect_quest_after_round == 0 disables detection entirely.
        let mut never = controller(|config| {
            config.detect_quest_after_round = 0;
        });
        never.select_field("rose").unwrap();
        for round in 0..10 {
            never.start_round(round).unwrap();
            assert!(never.on_round_completed(round + 1).unwrap().is_empty());
        }
    }

    #[test]
    fn switch_threshold_rotates_fields_and_wraps() {
        let mut ctl = controller(|config| {
            config.navigation_mode = FieldNavigationMode::EasyHard;
            config.switch_threshold = 2;
            config.detect_quest_after_round = 0;
        });
        // First round auto-selects dandelion.
        ctl.start_round(0).unwrap();
        assert!(ctl.on_round_completed(1).unwrap().is_empty());
        assert_eq!(ctl.rounds_on_field(), 1);
        assert!(!ctl.should_switch());
        // Second round reaches the threshold and switches to pineapple.
        ctl.start_round(2).unwrap();
        assert_eq!(
            ctl.on_round_completed(3).unwrap(),
            vec![RbcAction::GatherField {
                field: "pineapple".to_owned()
            }]
        );
        assert_eq!(ctl.current_field(), Some("pineapple"));
        assert_eq!(ctl.rounds_on_field(), 0);
        // Two more rounds switch to blueflower.
        ctl.start_round(4).unwrap();
        ctl.on_round_completed(5).unwrap();
        ctl.start_round(6).unwrap();
        assert_eq!(
            ctl.on_round_completed(7).unwrap(),
            vec![RbcAction::GatherField {
                field: "blueflower".to_owned()
            }]
        );
        // Two more rounds wrap back to dandelion.
        ctl.start_round(8).unwrap();
        ctl.on_round_completed(9).unwrap();
        ctl.start_round(10).unwrap();
        assert_eq!(
            ctl.on_round_completed(11).unwrap(),
            vec![RbcAction::GatherField {
                field: "dandelion".to_owned()
            }]
        );
        assert_eq!(ctl.round_count(), 6);
    }

    #[test]
    fn switch_threshold_never_fires_in_manual_mode_or_when_zero() {
        let mut manual = controller(|config| {
            config.navigation_mode = FieldNavigationMode::Manual;
            config.switch_threshold = 1;
            config.detect_quest_after_round = 0;
        });
        manual.select_field("rose").unwrap();
        for round in 0..4 {
            manual.start_round(round).unwrap();
            assert!(manual.on_round_completed(round + 1).unwrap().is_empty());
        }
        assert_eq!(manual.current_field(), Some("rose"));
        assert_eq!(manual.rounds_on_field(), 4);
        assert!(!manual.should_switch());

        let mut zero = controller(|config| {
            config.navigation_mode = FieldNavigationMode::HardEasy;
            config.switch_threshold = 0;
            config.detect_quest_after_round = 0;
        });
        for round in 0..10 {
            zero.start_round(round).unwrap();
            assert!(zero.on_round_completed(round + 1).unwrap().is_empty());
        }
        assert_eq!(zero.current_field(), Some("blueflower"));
    }

    #[test]
    fn combined_detect_and_switch_actions_are_returned_in_order() {
        let mut ctl = controller(|config| {
            config.navigation_mode = FieldNavigationMode::HardEasy;
            config.switch_threshold = 1;
            config.detect_quest_after_round = 1;
        });
        ctl.start_round(0).unwrap();
        assert_eq!(
            ctl.on_round_completed(1).unwrap(),
            vec![
                RbcAction::DetectQuest,
                RbcAction::GatherField {
                    field: "pineapple".to_owned()
                }
            ]
        );
    }

    #[test]
    fn field_picker_open_highlight_select_close_state() {
        let mut ctl = controller(|config| {
            config.navigation_mode = FieldNavigationMode::EasyHard;
        });
        assert!(!ctl.picker().open);
        assert_eq!(ctl.picker_select("rose"), Err(RbcError::PickerClosed));
        assert_eq!(ctl.picker_highlight("rose"), Err(RbcError::PickerClosed));

        // Opening highlights the first rotation field when nothing is selected.
        assert!(!ctl.open_field_picker());
        assert!(ctl.picker().open);
        assert_eq!(ctl.picker().highlighted.as_deref(), Some("dandelion"));
        assert!(ctl.open_field_picker()); // already open
        ctl.picker_highlight("pineapple").unwrap();
        assert_eq!(ctl.picker().highlighted.as_deref(), Some("pineapple"));
        assert_eq!(ctl.picker_highlight(" "), Err(RbcError::EmptyField));
        // Selecting the highlighted entry closes the picker & selects the field.
        assert_eq!(
            ctl.picker_select_highlighted().unwrap(),
            RbcAction::GatherField {
                field: "pineapple".to_owned()
            }
        );
        assert!(!ctl.picker().open);
        assert_eq!(ctl.picker().selected.as_deref(), Some("pineapple"));
        assert_eq!(ctl.current_field(), Some("pineapple"));

        // Reopen: now highlights the current field.
        ctl.open_field_picker();
        assert_eq!(ctl.picker().highlighted.as_deref(), Some("pineapple"));
        // Select directly and ensure the picker closes.
        assert_eq!(
            ctl.picker_select("blueflower").unwrap(),
            RbcAction::GatherField {
                field: "blueflower".to_owned()
            }
        );
        assert!(!ctl.picker().open);
        assert_eq!(ctl.current_field(), Some("blueflower"));
        assert_eq!(ctl.rounds_on_field(), 0);

        // Closing clears the highlight but keeps selection.
        ctl.open_field_picker();
        assert!(ctl.close_field_picker());
        assert!(!ctl.picker().open);
        assert_eq!(ctl.picker().highlighted, None);
        assert_eq!(ctl.picker().selected.as_deref(), Some("blueflower"));
        assert!(!ctl.close_field_picker());
        // Selecting without an open picker is rejected.
        assert_eq!(ctl.picker_select("rose"), Err(RbcError::PickerClosed));
    }

    #[test]
    fn field_picker_select_without_highlight_cannot_select_highlighted() {
        let mut ctl = controller(|config| {
            config.navigation_mode = FieldNavigationMode::Manual;
            config.any_pollen_field = "rose".into();
        });
        // Manual mode with no selection: opening highlights first rotation field.
        ctl.open_field_picker();
        assert_eq!(ctl.picker().highlighted.as_deref(), Some("rose"));
        ctl.picker_highlight("cactus").unwrap();
        assert_eq!(
            ctl.picker_select_highlighted().unwrap(),
            RbcAction::GatherField {
                field: "cactus".to_owned()
            }
        );
    }

    #[test]
    fn alt_assignment_and_max_alts_on_field_enforcement() {
        let mut ctl = controller(|config| {
            config.max_alts_on_field = 2;
        });
        assert_eq!(
            ctl.assign_alt(1, "rose"),
            Ok(RbcAction::MoveAlt {
                slot: 1,
                field: "rose".to_owned()
            })
        );
        assert_eq!(
            ctl.assign_alt(2, "Rose"),
            Ok(RbcAction::MoveAlt {
                slot: 2,
                field: "Rose".to_owned()
            })
        );
        assert_eq!(ctl.alts_on_field("rose"), 2);
        // Third alt is rejected by max_alts_on_field.
        assert_eq!(
            ctl.assign_alt(3, "rose"),
            Err(RbcError::AltLimitReached {
                field: "rose".to_owned(),
                max: 2
            })
        );
        assert_eq!(ctl.alt_field(3).unwrap(), None);
        // Reassigning an alt already on the field is allowed (no extra slot).
        assert_eq!(
            ctl.assign_alt(1, "rose"),
            Ok(RbcAction::MoveAlt {
                slot: 1,
                field: "rose".to_owned()
            })
        );
        // Moving alt 1 to another field frees a slot on rose for alt 3.
        assert_eq!(
            ctl.assign_alt(1, "cactus"),
            Ok(RbcAction::MoveAlt {
                slot: 1,
                field: "cactus".to_owned()
            })
        );
        assert_eq!(ctl.alts_on_field("rose"), 1);
        assert!(ctl.assign_alt(3, "rose").is_ok());
        assert_eq!(ctl.alts_on_field("rose"), 2);

        // Invalid slot / field.
        assert_eq!(ctl.assign_alt(0, "rose"), Err(RbcError::InvalidSlot(0)));
        assert_eq!(ctl.assign_alt(4, "rose"), Err(RbcError::InvalidSlot(4)));
        assert_eq!(ctl.assign_alt(1, " "), Err(RbcError::EmptyField));

        // max_alts_on_field == 0 means unlimited.
        let mut unlimited = controller(|config| {
            config.max_alts_on_field = 0;
        });
        for slot in 1..=3 {
            unlimited.assign_alt(slot, "rose").unwrap();
        }
        assert_eq!(unlimited.alts_on_field("rose"), 3);

        // Disabled controller rejects assignments.
        let mut disabled = RbcController::new(RbcConfig::default()).unwrap();
        assert_eq!(disabled.assign_alt(1, "rose"), Err(RbcError::Disabled));
    }

    #[test]
    fn alt_strengths_are_per_slot_and_validated() {
        let mut ctl = controller(|_| {});
        assert_eq!(ctl.alt_strength(1), Ok(10));
        ctl.set_alt_strength(1, 4).unwrap();
        ctl.set_alt_strength(2, 7).unwrap();
        ctl.set_alt_strength(3, 9).unwrap();
        assert_eq!(ctl.config().alt_strengths, [4, 7, 9]);
        assert_eq!(ctl.alt_strength(2), Ok(7));
        assert_eq!(
            ctl.set_alt_strength(2, 0),
            Err(RbcError::InvalidAltStrength {
                slot: 2,
                strength: 0
            })
        );
        assert_eq!(
            ctl.set_alt_strength(2, 11),
            Err(RbcError::InvalidAltStrength {
                slot: 2,
                strength: 11
            })
        );
        assert_eq!(ctl.set_alt_strength(4, 5), Err(RbcError::InvalidSlot(4)));
        assert_eq!(ctl.alt_strength(0), Err(RbcError::InvalidSlot(0)));
    }

    #[test]
    fn fuzzy_alt_disconnect_recovery_transitions() {
        // 1. alt_rejoin_on_death wins: keep the field, mark for rejoin.
        let mut rejoin = controller(|config| {
            config.alt_rejoin_on_death = true;
        });
        rejoin.assign_alt(1, "rose").unwrap();
        assert_eq!(
            rejoin.on_alt_disconnected(1).unwrap(),
            RbcAltRecovery::Rejoin {
                slot: 1,
                field: "rose".to_owned()
            }
        );
        assert!(!rejoin.alt_connected(1).unwrap());
        assert!(rejoin.pending_rejoin(1).unwrap());
        assert_eq!(rejoin.alt_field(1).unwrap(), Some("rose"));
        assert_eq!(rejoin.alts_on_field("rose"), 0);
        // Reconnect dispatches MoveAlt back to the assigned field.
        assert_eq!(
            rejoin.on_alt_reconnected(1).unwrap(),
            Some(RbcAction::MoveAlt {
                slot: 1,
                field: "rose".to_owned()
            })
        );
        assert!(rejoin.alt_connected(1).unwrap());
        assert!(!rejoin.pending_rejoin(1).unwrap());
        // A second reconnect without a new disconnect does nothing.
        assert_eq!(rejoin.on_alt_reconnected(1).unwrap(), None);
        // Recovery maps to the same action.
        rejoin.on_alt_disconnected(1).unwrap();
        let recovery = rejoin.on_alt_disconnected(1).unwrap();
        assert_eq!(
            recovery.clone().into_action(),
            RbcAction::MoveAlt {
                slot: 1,
                field: "rose".to_owned()
            }
        );
        // Disconnect with no assignment: nothing to rejoin.
        assert_eq!(
            rejoin.on_alt_disconnected(2).unwrap(),
            RbcAltRecovery::Abandon { slot: 2 }
        );
        assert_eq!(rejoin.on_alt_disconnected(9), Err(RbcError::InvalidSlot(9)));

        // 2. Resets allowed (default): clear the field assignment and reset.
        let mut reset = controller(|_| {});
        reset.assign_alt(2, "cactus").unwrap();
        let recovery = reset.on_alt_disconnected(2).unwrap();
        assert_eq!(recovery, RbcAltRecovery::Reset { slot: 2 });
        assert_eq!(
            recovery.clone().into_action(),
            RbcAction::ResetAlt { slot: 2 }
        );
        assert_eq!(reset.alt_field(2).unwrap(), None);
        assert!(!reset.alt_connected(2).unwrap());
        assert!(!reset.pending_rejoin(2).unwrap());
        // Reconnect after a reset does not move the alt anywhere.
        assert_eq!(reset.on_alt_reconnected(2).unwrap(), None);

        // 3. alt_reset_disabled: abandon without resetting.
        let mut abandon = controller(|config| {
            config.alt_reset_disabled = true;
        });
        abandon.assign_alt(3, "bamboo").unwrap();
        let recovery = abandon.on_alt_disconnected(3).unwrap();
        assert_eq!(recovery, RbcAltRecovery::Abandon { slot: 3 });
        assert_eq!(recovery.into_action(), RbcAction::Idle);
        assert_eq!(abandon.alt_field(3).unwrap(), None);
        assert!(!abandon.alt_connected(3).unwrap());

        // 4. Disabled controller abandons.
        let mut disabled = RbcController::new(RbcConfig::default()).unwrap();
        assert_eq!(
            disabled.on_alt_disconnected(1).unwrap(),
            RbcAltRecovery::Abandon { slot: 1 }
        );
    }

    #[test]
    fn release_alt_and_pending_rejoin_state() {
        let mut ctl = controller(|config| {
            config.alt_rejoin_on_death = true;
        });
        ctl.assign_alt(1, "rose").unwrap();
        ctl.assign_alt(2, "rose").unwrap();
        assert_eq!(ctl.alts_on_field("rose"), 2);
        ctl.on_alt_disconnected(2).unwrap();
        assert_eq!(ctl.alts_on_field("rose"), 1);
        ctl.release_alt(1).unwrap();
        assert_eq!(ctl.alt_field(1).unwrap(), None);
        assert_eq!(ctl.alts_on_field("rose"), 0);
        assert_eq!(ctl.release_alt(5), Err(RbcError::InvalidSlot(5)));
        // Releasing slot 2 clears the pending rejoin.
        ctl.release_alt(2).unwrap();
        assert!(!ctl.pending_rejoin(2).unwrap());
    }
}
