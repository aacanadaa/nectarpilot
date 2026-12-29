//! Tad Sync and glitter extension coordination (Wave 2).
//!
//! `Main` broadcasts boosted-field redirects to `Alt` sessions. When an `Alt`
//! receives a redirect it is applied to the RBC gather field **unless the local
//! Auto Field Boost (AFB) matrix overrides it** — in that case the redirect is
//! suppressed so the alt never leaves the field its own AFB just boosted.
//!
//! Glitter extension is a small timer: `Main` tracks the boost window
//! (`track_boost_window`), and `glitter_lead_seconds` (default **70**) before
//! the boost expires [`TadSyncController::glitter_tick`] reports
//! [`GlitterAction::UseGlitter`]. With `glitter_hold` enabled the controller
//! emits [`GlitterAction::Hold`] before the trigger window and
//! [`TadSyncController::try_use_glitter_now`] refuses to fire early.
//!
//! Per-field alt pattern toggles (`use_pine_alt_pattern`,
//! `use_bamboo_alt_pattern`, `use_blue_flower_alt_pattern`) tell the alt which
//! gather pattern to run once a redirect lands.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use thiserror::Error;

/// Default lead time before boost expiry at which glitter is used.
pub const DEFAULT_GLITTER_LEAD_SECONDS: u32 = 70;
/// Maximum allowed glitter lead time in seconds.
pub const MAX_GLITTER_LEAD_SECONDS: u32 = 600;

/// Role in the Tad Sync squad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TadSyncRole {
    #[default]
    Main,
    Alt,
}

impl TadSyncRole {
    /// Stable configuration key (`main` / `alt`).
    pub const fn key(self) -> &'static str {
        match self {
            TadSyncRole::Main => "main",
            TadSyncRole::Alt => "alt",
        }
    }

    /// Human readable label.
    pub const fn display_name(self) -> &'static str {
        match self {
            TadSyncRole::Main => "Main",
            TadSyncRole::Alt => "Alt",
        }
    }

    /// Parse a configuration string. `tad` is accepted as an alias for the alt
    /// role (matching the core config role table).
    pub fn from_key(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "main" => Some(TadSyncRole::Main),
            "alt" | "tad" => Some(TadSyncRole::Alt),
            _ => None,
        }
    }
}

/// Tad Sync configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TadSyncConfig {
    /// Master enable flag.
    pub enabled: bool,
    /// Main or Alt role.
    pub role: TadSyncRole,
    /// Alt should run the pine-tree pattern when redirected there.
    pub use_pine_alt_pattern: bool,
    /// Alt should run the bamboo pattern when redirected there.
    pub use_bamboo_alt_pattern: bool,
    /// Alt should run the blue-flower pattern when redirected there.
    pub use_blue_flower_alt_pattern: bool,
    /// Enable the glitter extension timer.
    pub glitter_extension: bool,
    /// Seconds before boost expiry to trigger glitter (default 70).
    pub glitter_lead_seconds: u32,
    /// Hold glitter until the lead window opens instead of firing early.
    pub glitter_hold: bool,
}

impl Default for TadSyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            role: TadSyncRole::Main,
            use_pine_alt_pattern: false,
            use_bamboo_alt_pattern: false,
            use_blue_flower_alt_pattern: false,
            glitter_extension: false,
            glitter_lead_seconds: DEFAULT_GLITTER_LEAD_SECONDS,
            glitter_hold: false,
        }
    }
}

impl TadSyncConfig {
    /// Validate the glitter lead bound.
    pub fn validate(&self) -> Result<(), TadSyncError> {
        if self.glitter_lead_seconds > MAX_GLITTER_LEAD_SECONDS {
            return Err(TadSyncError::InvalidConfig(format!(
                "glitter_lead_seconds must be <= {MAX_GLITTER_LEAD_SECONDS}"
            )));
        }
        Ok(())
    }
}

/// Checked field normalization: returns `None` for empty, oversized, or
/// punctuation-only input.
pub fn normalize_field_checked(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 48 {
        return None;
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-'))
    {
        return None;
    }
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() {
            current.push(ch.to_ascii_lowercase());
        } else if !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    let joined = words.join("_");
    let canonical = match joined.as_str() {
        "blueflower" => "blue_flower".to_owned(),
        "pinetree" | "pine" => "pine_tree".to_owned(),
        "mountaintop" | "mountain" => "mountain_top".to_owned(),
        other => other.to_owned(),
    };
    if canonical.is_empty() {
        None
    } else {
        Some(canonical)
    }
}

/// Best-effort field normalization used by the AFB matrix.
pub fn normalize_field(raw: &str) -> String {
    normalize_field_checked(raw).unwrap_or_default()
}

/// Local Auto Field Boost state used to suppress conflicting Tad Sync
/// redirects.
///
/// A field is overridden when AFB is `active` and either the AFB target field
/// matches or the field is flagged in the boosted-field matrix.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AfbMatrix {
    active: bool,
    target_field: Option<String>,
    boosted_fields: BTreeSet<String>,
}

impl AfbMatrix {
    /// Empty, inactive matrix.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the active flag and target field. A blank target clears it.
    pub fn set_state(&mut self, active: bool, target_field: Option<&str>) {
        self.active = active;
        self.target_field = target_field.and_then(normalize_field_checked);
    }

    /// Mark or unmark an individual field in the boosted-field matrix.
    pub fn set_field_boosted(&mut self, field: &str, boosted: bool) {
        let Some(normalized) = normalize_field_checked(field) else {
            return;
        };
        if boosted {
            self.boosted_fields.insert(normalized);
        } else {
            self.boosted_fields.remove(&normalized);
        }
    }

    /// Whether AFB is active.
    pub fn active(&self) -> bool {
        self.active
    }

    /// AFB target field.
    pub fn target_field(&self) -> Option<&str> {
        self.target_field.as_deref()
    }

    /// Fields explicitly marked as boosted in the matrix.
    pub fn boosted_fields(&self) -> &BTreeSet<String> {
        &self.boosted_fields
    }

    /// Whether the local AFB overrides a Tad Sync redirect to `field`.
    pub fn overrides(&self, field: &str) -> bool {
        if !self.active {
            return false;
        }
        let Some(normalized) = normalize_field_checked(field) else {
            return false;
        };
        self.target_field.as_deref() == Some(normalized.as_str())
            || self.boosted_fields.contains(&normalized)
    }

    /// Reset the matrix completely.
    pub fn clear(&mut self) {
        self.active = false;
        self.target_field = None;
        self.boosted_fields.clear();
    }
}

/// Broadcast emitted by `Main` for the relay to distribute to alts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TadSyncBroadcast {
    /// Redirect alts to `field`.
    Redirect { field: String, sent_at_ms: i64 },
    /// Clear the previous redirect.
    ClearRedirect {
        previous_field: String,
        sent_at_ms: i64,
    },
}

/// Action for an `Alt`'s RBC gather target, returned inside
/// [`TadSyncDecision::Applied`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TadAltAction {
    /// Point RBC gather at this field.
    RedirectRbc { field: String },
    /// Clear the RBC redirect and fall back to the default field.
    ClearRbcRedirect,
    /// No RBC change.
    None,
}

/// Outcome of an incoming message / AFB update on the controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TadSyncDecision {
    /// Redirect applied to the alt's RBC target.
    Applied { field: String, action: TadAltAction },
    /// Redirect skipped because the local AFB matrix overrides `field`.
    SuppressedByAfb {
        field: String,
        afb_field: Option<String>,
    },
    /// Incoming field was empty or malformed.
    RejectedInvalidField { raw: String },
    /// Active redirect cleared.
    RedirectCleared { previous_field: Option<String> },
    /// Message ignored (disabled controller or wrong role).
    Ignored { reason: &'static str },
}

/// Glitter extension actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlitterAction {
    /// Use glitter now to extend the boost (inside the lead window).
    UseGlitter {
        field: String,
        boost_expires_at_ms: i64,
        remaining_ms: i64,
    },
    /// Hold glitter until the lead window opens.
    Hold {
        field: String,
        until_ms: i64,
        remaining_ms: i64,
    },
    /// The tracked boost window expired without glitter being used.
    Expired { field: String },
}

/// Tracked boost window for glitter extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlitterWindow {
    /// Field whose boost is being extended.
    pub field: String,
    /// When the boost started.
    pub boost_started_at_ms: i64,
    /// When the boost expires.
    pub boost_expires_at_ms: i64,
}

/// Counters for observability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TadSyncCounters {
    pub broadcasts_sent: u64,
    pub redirects_received: u64,
    pub redirects_applied: u64,
    pub redirects_suppressed: u64,
    pub redirects_rejected: u64,
    pub redirects_cleared: u64,
}

/// Errors returned by Tad Sync helpers.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TadSyncError {
    /// Controller disabled.
    #[error("tad sync is disabled")]
    Disabled,
    /// Hook called from the wrong role.
    #[error("tad sync requires the {expected} role (current role is {actual})")]
    WrongRole {
        expected: &'static str,
        actual: &'static str,
    },
    /// Invalid field name.
    #[error("invalid field: {0:?}")]
    InvalidField(String),
    /// Configuration invalid.
    #[error("invalid tad sync config: {0}")]
    InvalidConfig(String),
    /// Glitter extension is disabled.
    #[error("glitter extension is disabled")]
    GlitterDisabled,
    /// No boost window is tracked.
    #[error("no boost window is tracked for glitter extension")]
    NoGlitterWindow,
    /// Glitter was already used for this window.
    #[error("glitter was already used for this boost window")]
    GlitterAlreadyUsed,
    /// The boost window expired.
    #[error("glitter boost window has expired")]
    GlitterExpired,
    /// Glitter is held until the lead window opens.
    #[error("glitter is held until {until_ms}")]
    GlitterHeld { until_ms: i64 },
}

/// Tad Sync controller (Main broadcast + Alt redirect/AFB suppression +
/// glitter extension timer).
#[derive(Debug, Clone)]
pub struct TadSyncController {
    config: TadSyncConfig,
    current_boosted: Option<String>,
    active_redirect: Option<String>,
    current_rbc_field: Option<String>,
    afb: AfbMatrix,
    counters: TadSyncCounters,
    glitter_window: Option<GlitterWindow>,
    glitter_used_at_ms: Option<i64>,
    glitter_expired_emitted: bool,
}

impl TadSyncController {
    /// Create a controller, validating the configuration.
    pub fn new(config: TadSyncConfig) -> Result<Self, TadSyncError> {
        config.validate()?;
        Ok(Self {
            config,
            current_boosted: None,
            active_redirect: None,
            current_rbc_field: None,
            afb: AfbMatrix::new(),
            counters: TadSyncCounters::default(),
            glitter_window: None,
            glitter_used_at_ms: None,
            glitter_expired_emitted: false,
        })
    }

    /// Create a controller with the default configuration (disabled).
    pub fn default_disabled() -> Self {
        Self::new(TadSyncConfig::default()).expect("default tad sync config is valid")
    }

    /// Read-only configuration.
    pub fn config(&self) -> &TadSyncConfig {
        &self.config
    }

    /// Mutable configuration.
    pub fn config_mut(&mut self) -> &mut TadSyncConfig {
        &mut self.config
    }

    /// Role.
    pub fn role(&self) -> TadSyncRole {
        self.config.role
    }

    /// Enable or disable the controller.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.config.enabled = enabled;
    }

    /// Current AFB matrix.
    pub fn afb(&self) -> &AfbMatrix {
        &self.afb
    }

    /// Observability counters.
    pub fn counters(&self) -> TadSyncCounters {
        self.counters
    }

    /// Boosted field last announced by `Main`.
    pub fn current_boosted(&self) -> Option<&str> {
        self.current_boosted.as_deref()
    }

    /// Active redirect applied on `Alt`.
    pub fn active_redirect(&self) -> Option<&str> {
        self.active_redirect.as_deref()
    }

    /// Last RBC field reported by the alt.
    pub fn current_rbc_field(&self) -> Option<&str> {
        self.current_rbc_field.as_deref()
    }

    /// Record the alt's current RBC gather field (for logs/diagnostics).
    pub fn on_alt_rbc_field_changed(&mut self, field: &str) {
        if let Some(normalized) = normalize_field_checked(field) {
            self.current_rbc_field = Some(normalized);
        }
    }

    // ----- Main side ------------------------------------------------------

    /// `Main` observed a new boosted field. Returns a
    /// [`TadSyncBroadcast::Redirect`] only when the field changed (duplicate
    /// detections are ignored).
    pub fn on_main_boost_detected(
        &mut self,
        field: &str,
        now_ms: i64,
    ) -> Result<Option<TadSyncBroadcast>, TadSyncError> {
        if !self.config.enabled {
            return Err(TadSyncError::Disabled);
        }
        if self.config.role != TadSyncRole::Main {
            return Err(TadSyncError::WrongRole {
                expected: "main",
                actual: self.config.role.key(),
            });
        }
        let Some(normalized) = normalize_field_checked(field) else {
            return Err(TadSyncError::InvalidField(field.to_owned()));
        };
        if self.current_boosted.as_deref() == Some(normalized.as_str()) {
            return Ok(None);
        }
        self.current_boosted = Some(normalized.clone());
        self.counters.broadcasts_sent = self.counters.broadcasts_sent.saturating_add(1);
        Ok(Some(TadSyncBroadcast::Redirect {
            field: normalized,
            sent_at_ms: now_ms,
        }))
    }

    /// `Main` boost expired: broadcast a redirect clear.
    pub fn on_main_boost_expired(&mut self, now_ms: i64) -> Option<TadSyncBroadcast> {
        if !self.config.enabled || self.config.role != TadSyncRole::Main {
            return None;
        }
        let previous = self.current_boosted.take()?;
        self.counters.broadcasts_sent = self.counters.broadcasts_sent.saturating_add(1);
        Some(TadSyncBroadcast::ClearRedirect {
            previous_field: previous,
            sent_at_ms: now_ms,
        })
    }

    // ----- Alt side -------------------------------------------------------

    /// `Alt` received a redirect from `Main`. Applies it to the RBC target
    /// unless the local AFB matrix overrides the field (conflict suppression)
    /// or the field is invalid.
    pub fn on_redirect_received(&mut self, field: &str, _now_ms: i64) -> TadSyncDecision {
        if !self.config.enabled {
            return TadSyncDecision::Ignored { reason: "disabled" };
        }
        if self.config.role != TadSyncRole::Alt {
            return TadSyncDecision::Ignored {
                reason: "wrong_role",
            };
        }
        let Some(normalized) = normalize_field_checked(field) else {
            self.counters.redirects_rejected = self.counters.redirects_rejected.saturating_add(1);
            return TadSyncDecision::RejectedInvalidField {
                raw: field.to_owned(),
            };
        };
        self.counters.redirects_received = self.counters.redirects_received.saturating_add(1);
        if self.afb.overrides(&normalized) {
            self.counters.redirects_suppressed =
                self.counters.redirects_suppressed.saturating_add(1);
            return TadSyncDecision::SuppressedByAfb {
                field: normalized,
                afb_field: self.afb.target_field().map(str::to_owned),
            };
        }
        self.active_redirect = Some(normalized.clone());
        self.counters.redirects_applied = self.counters.redirects_applied.saturating_add(1);
        TadSyncDecision::Applied {
            action: TadAltAction::RedirectRbc {
                field: normalized.clone(),
            },
            field: normalized,
        }
    }

    /// `Alt` received a redirect-clear from `Main`.
    pub fn on_redirect_cleared(&mut self) -> TadSyncDecision {
        if !self.config.enabled {
            return TadSyncDecision::Ignored { reason: "disabled" };
        }
        if self.config.role != TadSyncRole::Alt {
            return TadSyncDecision::Ignored {
                reason: "wrong_role",
            };
        }
        let previous = self.active_redirect.take();
        self.counters.redirects_cleared = self.counters.redirects_cleared.saturating_add(1);
        TadSyncDecision::RedirectCleared {
            previous_field: previous,
        }
    }

    /// Update the local AFB state (`active`, `target_field`). When AFB becomes
    /// active on the field currently applied by Tad Sync, the redirect is
    /// cleared so AFB owns the field; a [`TadSyncDecision::RedirectCleared`] is
    /// returned in that case.
    pub fn set_afb_state(
        &mut self,
        active: bool,
        target_field: Option<&str>,
    ) -> Option<TadSyncDecision> {
        self.afb.set_state(active, target_field);
        self.reconcile_afb_conflict()
    }

    /// Update one field in the AFB boosted-field matrix. Clears the active
    /// redirect with [`TadSyncDecision::RedirectCleared`] when the matrix now
    /// overrides it.
    pub fn set_afb_field_boosted(&mut self, field: &str, boosted: bool) -> Option<TadSyncDecision> {
        self.afb.set_field_boosted(field, boosted);
        self.reconcile_afb_conflict()
    }

    /// Clear the AFB matrix. Returns the cleared redirect decision when the
    /// active redirect is released.
    pub fn clear_afb(&mut self) -> Option<TadSyncDecision> {
        self.afb.clear();
        None
    }

    fn reconcile_afb_conflict(&mut self) -> Option<TadSyncDecision> {
        if !self.config.enabled || self.config.role != TadSyncRole::Alt {
            return None;
        }
        let active = self.active_redirect.clone()?;
        if !self.afb.overrides(&active) {
            return None;
        }
        self.active_redirect = None;
        self.counters.redirects_cleared = self.counters.redirects_cleared.saturating_add(1);
        Some(TadSyncDecision::RedirectCleared {
            previous_field: Some(active),
        })
    }

    /// Whether the alt should run its dedicated pattern for `field` according
    /// to the `use_*_alt_pattern` flags.
    pub fn should_use_alt_pattern(&self, field: &str) -> bool {
        match normalize_field(field).as_str() {
            "pine_tree" => self.config.use_pine_alt_pattern,
            "bamboo" => self.config.use_bamboo_alt_pattern,
            "blue_flower" => self.config.use_blue_flower_alt_pattern,
            _ => false,
        }
    }

    // ----- Glitter extension ---------------------------------------------

    /// Start tracking a boost window for glitter extension.
    pub fn track_boost_window(
        &mut self,
        field: &str,
        started_at_ms: i64,
        boost_duration_secs: u32,
    ) -> Result<(), TadSyncError> {
        if !self.config.enabled {
            return Err(TadSyncError::Disabled);
        }
        let Some(normalized) = normalize_field_checked(field) else {
            return Err(TadSyncError::InvalidField(field.to_owned()));
        };
        let duration_ms = i64::from(boost_duration_secs).saturating_mul(1_000);
        self.glitter_window = Some(GlitterWindow {
            field: normalized,
            boost_started_at_ms: started_at_ms,
            boost_expires_at_ms: started_at_ms.saturating_add(duration_ms),
        });
        self.glitter_used_at_ms = None;
        self.glitter_expired_emitted = false;
        Ok(())
    }

    /// Currently tracked boost window.
    pub fn glitter_window(&self) -> Option<&GlitterWindow> {
        self.glitter_window.as_ref()
    }

    /// When the lead window opens for the tracked boost (`expiry - lead`).
    pub fn glitter_trigger_at_ms(&self) -> Option<i64> {
        let window = self.glitter_window.as_ref()?;
        let lead_ms = i64::from(self.config.glitter_lead_seconds).saturating_mul(1_000);
        Some(window.boost_expires_at_ms.saturating_sub(lead_ms))
    }

    /// When glitter was marked used for the current window.
    pub fn glitter_used_at_ms(&self) -> Option<i64> {
        self.glitter_used_at_ms
    }

    /// Stop tracking the boost window.
    pub fn clear_glitter_window(&mut self) {
        self.glitter_window = None;
        self.glitter_used_at_ms = None;
        self.glitter_expired_emitted = false;
    }

    /// Mark glitter as used for the current window. Returns `false` when no
    /// window is tracked or glitter was already used.
    pub fn mark_glitter_used(&mut self, now_ms: i64) -> bool {
        if self.glitter_window.is_none() || self.glitter_used_at_ms.is_some() {
            return false;
        }
        self.glitter_used_at_ms = Some(now_ms);
        true
    }

    /// Periodic timer query. Emits:
    ///
    /// * `None` when the extension is disabled, no window is tracked, glitter
    ///   was already used, or (without `glitter_hold`) the lead window is not
    ///   open yet.
    /// * [`GlitterAction::Hold`] before the lead window when `glitter_hold` is
    ///   enabled.
    /// * [`GlitterAction::UseGlitter`] from the lead window until expiry.
    /// * [`GlitterAction::Expired`] once after expiry.
    pub fn glitter_tick(&mut self, now_ms: i64) -> Option<GlitterAction> {
        if !self.config.enabled || !self.config.glitter_extension {
            return None;
        }
        if self.glitter_used_at_ms.is_some() {
            return None;
        }
        let (field, expires_at_ms) = {
            let window = self.glitter_window.as_ref()?;
            (window.field.clone(), window.boost_expires_at_ms)
        };
        if now_ms >= expires_at_ms {
            if self.glitter_expired_emitted {
                return None;
            }
            self.glitter_expired_emitted = true;
            return Some(GlitterAction::Expired { field });
        }
        let lead_ms = i64::from(self.config.glitter_lead_seconds).saturating_mul(1_000);
        let trigger_at_ms = expires_at_ms.saturating_sub(lead_ms);
        if now_ms >= trigger_at_ms {
            Some(GlitterAction::UseGlitter {
                field,
                boost_expires_at_ms: expires_at_ms,
                remaining_ms: expires_at_ms - now_ms,
            })
        } else if self.config.glitter_hold {
            Some(GlitterAction::Hold {
                field,
                until_ms: trigger_at_ms,
                remaining_ms: trigger_at_ms - now_ms,
            })
        } else {
            None
        }
    }

    /// Attempt to use glitter immediately. With `glitter_hold` enabled this
    /// fails with [`TadSyncError::GlitterHeld`] until the lead window opens;
    /// otherwise glitter is consumed and [`GlitterAction::UseGlitter`] is
    /// returned.
    pub fn try_use_glitter_now(&mut self, now_ms: i64) -> Result<GlitterAction, TadSyncError> {
        if !self.config.enabled {
            return Err(TadSyncError::Disabled);
        }
        if !self.config.glitter_extension {
            return Err(TadSyncError::GlitterDisabled);
        }
        let (field, expires_at_ms) = match self.glitter_window.as_ref() {
            Some(window) => (window.field.clone(), window.boost_expires_at_ms),
            None => return Err(TadSyncError::NoGlitterWindow),
        };
        if self.glitter_used_at_ms.is_some() {
            return Err(TadSyncError::GlitterAlreadyUsed);
        }
        if now_ms >= expires_at_ms {
            return Err(TadSyncError::GlitterExpired);
        }
        let lead_ms = i64::from(self.config.glitter_lead_seconds).saturating_mul(1_000);
        let trigger_at_ms = expires_at_ms.saturating_sub(lead_ms);
        if self.config.glitter_hold && now_ms < trigger_at_ms {
            return Err(TadSyncError::GlitterHeld {
                until_ms: trigger_at_ms,
            });
        }
        self.glitter_used_at_ms = Some(now_ms);
        Ok(GlitterAction::UseGlitter {
            field,
            boost_expires_at_ms: expires_at_ms,
            remaining_ms: expires_at_ms - now_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 5_000_000;

    fn alt_controller(overrides: impl FnOnce(&mut TadSyncConfig)) -> TadSyncController {
        let mut config = TadSyncConfig {
            enabled: true,
            role: TadSyncRole::Alt,
            ..TadSyncConfig::default()
        };
        overrides(&mut config);
        TadSyncController::new(config).unwrap()
    }

    fn main_controller(overrides: impl FnOnce(&mut TadSyncConfig)) -> TadSyncController {
        let mut config = TadSyncConfig {
            enabled: true,
            role: TadSyncRole::Main,
            ..TadSyncConfig::default()
        };
        overrides(&mut config);
        TadSyncController::new(config).unwrap()
    }

    #[test]
    fn role_keys_and_config_defaults_round_trip() {
        assert_eq!(TadSyncRole::Main.key(), "main");
        assert_eq!(TadSyncRole::Alt.key(), "alt");
        assert_eq!(TadSyncRole::from_key("main"), Some(TadSyncRole::Main));
        assert_eq!(TadSyncRole::from_key("alt"), Some(TadSyncRole::Alt));
        assert_eq!(TadSyncRole::from_key("tad"), Some(TadSyncRole::Alt));
        assert_eq!(TadSyncRole::from_key("searcher"), None);
        assert_eq!(TadSyncRole::Alt.display_name(), "Alt");
        assert_eq!(serde_json::to_string(&TadSyncRole::Alt).unwrap(), "\"alt\"");

        let config = TadSyncConfig::default();
        assert!(!config.enabled);
        assert_eq!(config.role, TadSyncRole::Main);
        assert!(!config.use_pine_alt_pattern);
        assert!(!config.use_bamboo_alt_pattern);
        assert!(!config.use_blue_flower_alt_pattern);
        assert!(!config.glitter_extension);
        assert_eq!(config.glitter_lead_seconds, 70);
        assert!(!config.glitter_hold);
        config.validate().unwrap();

        let parsed: TadSyncConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, config);
        let round: TadSyncConfig =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(round, config);

        let mut bad = config.clone();
        bad.glitter_lead_seconds = MAX_GLITTER_LEAD_SECONDS + 1;
        assert!(matches!(
            TadSyncController::new(bad),
            Err(TadSyncError::InvalidConfig(_))
        ));
    }

    #[test]
    fn field_normalization_handles_aliases_and_invalid_input() {
        assert_eq!(
            normalize_field_checked("Pine Tree"),
            Some("pine_tree".to_owned())
        );
        assert_eq!(
            normalize_field_checked("pinetree"),
            Some("pine_tree".to_owned())
        );
        assert_eq!(
            normalize_field_checked("Blue Flower"),
            Some("blue_flower".to_owned())
        );
        assert_eq!(
            normalize_field_checked("BlueFlower"),
            Some("blue_flower".to_owned())
        );
        assert_eq!(
            normalize_field_checked("  bamboo "),
            Some("bamboo".to_owned())
        );
        assert_eq!(
            normalize_field_checked("mountain"),
            Some("mountain_top".to_owned())
        );
        assert_eq!(normalize_field_checked("rose"), Some("rose".to_owned()));
        assert_eq!(normalize_field_checked(""), None);
        assert_eq!(normalize_field_checked("   "), None);
        assert_eq!(normalize_field_checked("bad/field"), None);
        assert_eq!(normalize_field_checked("!!!"), None);
        assert_eq!(normalize_field_checked(&"a".repeat(49)), None);
        assert_eq!(normalize_field("pine tree"), "pine_tree");
    }

    #[test]
    fn main_broadcast_redirects_deduplicates_and_clears() {
        let mut ctl = main_controller(|_| {});
        assert_eq!(
            ctl.on_main_boost_detected("Pine Tree", T0).unwrap(),
            Some(TadSyncBroadcast::Redirect {
                field: "pine_tree".to_owned(),
                sent_at_ms: T0
            })
        );
        assert_eq!(ctl.current_boosted(), Some("pine_tree"));
        assert_eq!(ctl.counters().broadcasts_sent, 1);
        // Same field again: no re-broadcast.
        assert_eq!(
            ctl.on_main_boost_detected("pine_tree", T0 + 1_000).unwrap(),
            None
        );
        assert_eq!(ctl.counters().broadcasts_sent, 1);
        // Different field broadcasts again.
        assert_eq!(
            ctl.on_main_boost_detected("bamboo", T0 + 2_000).unwrap(),
            Some(TadSyncBroadcast::Redirect {
                field: "bamboo".to_owned(),
                sent_at_ms: T0 + 2_000
            })
        );
        assert_eq!(ctl.counters().broadcasts_sent, 2);
        // Expiry clears once.
        assert_eq!(
            ctl.on_main_boost_expired(T0 + 3_000),
            Some(TadSyncBroadcast::ClearRedirect {
                previous_field: "bamboo".to_owned(),
                sent_at_ms: T0 + 3_000
            })
        );
        assert_eq!(ctl.current_boosted(), None);
        assert_eq!(ctl.on_main_boost_expired(T0 + 4_000), None);
        assert_eq!(ctl.counters().broadcasts_sent, 3);

        // Invalid & disabled & wrong role.
        assert_eq!(
            ctl.on_main_boost_detected("  ", T0).unwrap_err(),
            TadSyncError::InvalidField("  ".to_owned())
        );
        let mut alt = alt_controller(|_| {});
        assert_eq!(
            alt.on_main_boost_detected("rose", T0).unwrap_err(),
            TadSyncError::WrongRole {
                expected: "main",
                actual: "alt"
            }
        );
        let mut disabled = TadSyncController::default_disabled();
        assert_eq!(
            disabled.on_main_boost_detected("rose", T0).unwrap_err(),
            TadSyncError::Disabled
        );
        assert_eq!(disabled.on_main_boost_expired(T0), None);
    }

    #[test]
    fn alt_applies_redirect_and_tracks_counters() {
        let mut ctl = alt_controller(|_| {});
        assert_eq!(
            ctl.on_redirect_received("Pine Tree", T0),
            TadSyncDecision::Applied {
                field: "pine_tree".to_owned(),
                action: TadAltAction::RedirectRbc {
                    field: "pine_tree".to_owned()
                }
            }
        );
        assert_eq!(ctl.active_redirect(), Some("pine_tree"));
        let counters = ctl.counters();
        assert_eq!(counters.redirects_received, 1);
        assert_eq!(counters.redirects_applied, 1);
        assert_eq!(counters.redirects_suppressed, 0);
        assert_eq!(counters.redirects_rejected, 0);

        // Another redirect switches the active field.
        assert_eq!(
            ctl.on_redirect_received("bamboo", T0 + 500),
            TadSyncDecision::Applied {
                field: "bamboo".to_owned(),
                action: TadAltAction::RedirectRbc {
                    field: "bamboo".to_owned()
                }
            }
        );
        assert_eq!(ctl.active_redirect(), Some("bamboo"));
        assert_eq!(ctl.counters().redirects_applied, 2);

        // Clearing the redirect reports the previous field.
        assert_eq!(
            ctl.on_redirect_cleared(),
            TadSyncDecision::RedirectCleared {
                previous_field: Some("bamboo".to_owned())
            }
        );
        assert_eq!(ctl.active_redirect(), None);
        assert_eq!(ctl.counters().redirects_cleared, 1);
        assert_eq!(
            ctl.on_redirect_cleared(),
            TadSyncDecision::RedirectCleared {
                previous_field: None
            }
        );
        assert_eq!(ctl.counters().redirects_cleared, 2);

        // Invalid fields are rejected and counted without touching state.
        for bad in ["", "   ", "bad/field", "!!!"] {
            assert_eq!(
                ctl.on_redirect_received(bad, T0),
                TadSyncDecision::RejectedInvalidField {
                    raw: bad.to_owned()
                }
            );
        }
        assert_eq!(ctl.counters().redirects_rejected, 4);
        assert_eq!(ctl.active_redirect(), None);

        // Wrong role and disabled controllers ignore incoming redirects.
        let mut main = main_controller(|_| {});
        assert_eq!(
            main.on_redirect_received("rose", T0),
            TadSyncDecision::Ignored {
                reason: "wrong_role"
            }
        );
        assert_eq!(
            main.on_redirect_cleared(),
            TadSyncDecision::Ignored {
                reason: "wrong_role"
            }
        );
        let mut disabled = TadSyncController::default_disabled();
        assert_eq!(
            disabled.on_redirect_received("rose", T0),
            TadSyncDecision::Ignored { reason: "disabled" }
        );
        assert_eq!(
            disabled.on_redirect_cleared(),
            TadSyncDecision::Ignored { reason: "disabled" }
        );
    }

    #[test]
    fn afb_matrix_conflict_suppresses_incoming_redirect() {
        let mut ctl = alt_controller(|_| {});
        // AFB is active on rose locally.
        assert_eq!(ctl.set_afb_state(true, Some("Rose")), None);
        assert!(ctl.afb().overrides("rose"));
        assert!(!ctl.afb().overrides("bamboo"));
        // Incoming rose redirect is suppressed and no redirect is applied.
        assert_eq!(
            ctl.on_redirect_received("rose", T0),
            TadSyncDecision::SuppressedByAfb {
                field: "rose".to_owned(),
                afb_field: Some("rose".to_owned())
            }
        );
        assert_eq!(ctl.active_redirect(), None);
        let counters = ctl.counters();
        assert_eq!(counters.redirects_received, 1);
        assert_eq!(counters.redirects_suppressed, 1);
        assert_eq!(counters.redirects_applied, 0);

        // Non-conflicting fields still apply.
        assert_eq!(
            ctl.on_redirect_received("bamboo", T0 + 100),
            TadSyncDecision::Applied {
                field: "bamboo".to_owned(),
                action: TadAltAction::RedirectRbc {
                    field: "bamboo".to_owned()
                }
            }
        );
        assert_eq!(ctl.active_redirect(), Some("bamboo"));
        // A conflicting incoming redirect does not disturb the active redirect.
        assert!(matches!(
            ctl.on_redirect_received("rose", T0 + 200),
            TadSyncDecision::SuppressedByAfb { .. }
        ));
        assert_eq!(ctl.active_redirect(), Some("bamboo"));
        assert_eq!(ctl.counters().redirects_suppressed, 2);

        // AFB inactive: the matrix no longer overrides.
        assert_eq!(ctl.set_afb_state(false, Some("rose")), None);
        assert!(!ctl.afb().overrides("rose"));
        assert!(matches!(
            ctl.on_redirect_received("rose", T0 + 300),
            TadSyncDecision::Applied { .. }
        ));
        assert_eq!(ctl.active_redirect(), Some("rose"));

        // AFB active without a target field only overrides matrix entries.
        let mut matrix = alt_controller(|_| {});
        matrix.set_afb_state(true, None);
        assert!(!matrix.afb().overrides("rose"));
        assert_eq!(matrix.set_afb_field_boosted("Rose", true), None);
        assert!(matrix.afb().overrides("rose"));
        assert_eq!(
            matrix.on_redirect_received("rose", T0),
            TadSyncDecision::SuppressedByAfb {
                field: "rose".to_owned(),
                afb_field: None
            }
        );
        // Removing the matrix entry allows the redirect again.
        assert_eq!(matrix.set_afb_field_boosted("rose", false), None);
        assert!(matches!(
            matrix.on_redirect_received("rose", T0 + 1),
            TadSyncDecision::Applied { .. }
        ));
        assert_eq!(matrix.afb().boosted_fields().len(), 0);
    }

    #[test]
    fn afb_becoming_active_on_active_redirect_clears_it() {
        let mut ctl = alt_controller(|_| {});
        assert!(matches!(
            ctl.on_redirect_received("bamboo", T0),
            TadSyncDecision::Applied { .. }
        ));
        assert_eq!(ctl.active_redirect(), Some("bamboo"));
        // AFB starts on a different field: redirect stays.
        assert_eq!(ctl.set_afb_state(true, Some("rose")), None);
        assert_eq!(ctl.active_redirect(), Some("bamboo"));
        // AFB now targets bamboo: redirect is cleared so AFB owns the field.
        assert_eq!(
            ctl.set_afb_state(true, Some("bamboo")),
            Some(TadSyncDecision::RedirectCleared {
                previous_field: Some("bamboo".to_owned())
            })
        );
        assert_eq!(ctl.active_redirect(), None);
        assert_eq!(ctl.counters().redirects_cleared, 1);

        // Matrix entry for the active redirect also clears it.
        assert!(matches!(
            ctl.on_redirect_received("pine_tree", T0 + 100),
            TadSyncDecision::Applied { .. }
        ));
        assert_eq!(ctl.set_afb_state(true, Some("rose")), None);
        assert_eq!(
            ctl.set_afb_field_boosted("Pine Tree", true),
            Some(TadSyncDecision::RedirectCleared {
                previous_field: Some("pine_tree".to_owned())
            })
        );
        assert_eq!(ctl.active_redirect(), None);
        assert_eq!(ctl.counters().redirects_cleared, 2);

        // Clearing AFB never produces a redirect-clear decision.
        assert_eq!(ctl.clear_afb(), None);
        assert!(!ctl.afb().active());

        // Main role ignores AFB reconciliation.
        let mut main = main_controller(|_| {});
        assert_eq!(main.set_afb_state(true, Some("rose")), None);
        assert_eq!(main.set_afb_field_boosted("rose", true), None);
    }

    #[test]
    fn alt_pattern_flags_match_only_configured_fields() {
        let ctl = alt_controller(|config| {
            config.use_pine_alt_pattern = true;
            config.use_blue_flower_alt_pattern = true;
        });
        assert!(ctl.should_use_alt_pattern("pine_tree"));
        assert!(ctl.should_use_alt_pattern("Pine Tree"));
        assert!(ctl.should_use_alt_pattern("pinetree"));
        assert!(ctl.should_use_alt_pattern("Blue Flower"));
        assert!(ctl.should_use_alt_pattern("blueflower"));
        assert!(!ctl.should_use_alt_pattern("bamboo"));
        assert!(!ctl.should_use_alt_pattern("rose"));
        assert!(!ctl.should_use_alt_pattern(""));

        let bamboo = alt_controller(|config| {
            config.use_bamboo_alt_pattern = true;
        });
        assert!(bamboo.should_use_alt_pattern("bamboo"));
        assert!(!bamboo.should_use_alt_pattern("pine_tree"));
        assert!(!bamboo.should_use_alt_pattern("blue_flower"));

        // All flags default off.
        let default = alt_controller(|_| {});
        assert!(!default.should_use_alt_pattern("pine_tree"));
        assert!(!default.should_use_alt_pattern("bamboo"));
        assert!(!default.should_use_alt_pattern("blue_flower"));
    }

    #[test]
    fn alt_rbc_field_tracking_normalizes_valid_fields() {
        let mut ctl = alt_controller(|_| {});
        assert_eq!(ctl.current_rbc_field(), None);
        ctl.on_alt_rbc_field_changed("Pine Tree");
        assert_eq!(ctl.current_rbc_field(), Some("pine_tree"));
        ctl.on_alt_rbc_field_changed("bamboo");
        assert_eq!(ctl.current_rbc_field(), Some("bamboo"));
        // Invalid values are ignored, keeping the previous field.
        ctl.on_alt_rbc_field_changed("bad/field");
        ctl.on_alt_rbc_field_changed("  ");
        assert_eq!(ctl.current_rbc_field(), Some("bamboo"));
    }

    #[test]
    fn glitter_extension_tick_timeline_without_hold() {
        let mut ctl = main_controller(|config| {
            config.glitter_extension = true;
        });
        // Disabled extension returns None even with a window.
        ctl.track_boost_window("bamboo", T0, 600).unwrap();
        let mut no_ext = alt_controller(|_| {});
        assert_eq!(no_ext.glitter_tick(T0), None);
        no_ext.track_boost_window("bamboo", T0, 600).unwrap();
        assert_eq!(no_ext.glitter_tick(T0 + 590_000), None);

        // Boost window: 10 minutes → expires at T0 + 600_000, lead 70s.
        let expires = T0 + 600_000;
        let trigger = expires - 70_000;
        assert_eq!(ctl.glitter_window().unwrap().field, "bamboo");
        assert_eq!(ctl.glitter_window().unwrap().boost_started_at_ms, T0);
        assert_eq!(ctl.glitter_window().unwrap().boost_expires_at_ms, expires);
        assert_eq!(ctl.glitter_trigger_at_ms(), Some(trigger));
        // Before the lead window: no action without hold.
        assert_eq!(ctl.glitter_tick(T0), None);
        assert_eq!(ctl.glitter_tick(trigger - 1), None);
        // Lead window opens: use glitter.
        assert_eq!(
            ctl.glitter_tick(trigger),
            Some(GlitterAction::UseGlitter {
                field: "bamboo".to_owned(),
                boost_expires_at_ms: expires,
                remaining_ms: 70_000
            })
        );
        assert_eq!(
            ctl.glitter_tick(trigger + 10_000),
            Some(GlitterAction::UseGlitter {
                field: "bamboo".to_owned(),
                boost_expires_at_ms: expires,
                remaining_ms: 60_000
            })
        );
        // Still not consumed until marked used.
        assert!(ctl.mark_glitter_used(trigger + 10_000));
        assert_eq!(ctl.glitter_used_at_ms(), Some(trigger + 10_000));
        assert!(!ctl.mark_glitter_used(trigger + 20_000));
        assert_eq!(ctl.glitter_tick(trigger + 11_000), None);
        assert_eq!(ctl.glitter_tick(expires), None);
    }

    #[test]
    fn glitter_extension_hold_mode_and_expiry() {
        let mut ctl = main_controller(|config| {
            config.glitter_extension = true;
            config.glitter_hold = true;
        });
        ctl.track_boost_window("rose", T0, 300).unwrap();
        let expires = T0 + 300_000;
        let trigger = expires - 70_000;
        // Hold before the lead window.
        assert_eq!(
            ctl.glitter_tick(T0),
            Some(GlitterAction::Hold {
                field: "rose".to_owned(),
                until_ms: trigger,
                remaining_ms: trigger - T0
            })
        );
        assert_eq!(
            ctl.glitter_tick(trigger - 1),
            Some(GlitterAction::Hold {
                field: "rose".to_owned(),
                until_ms: trigger,
                remaining_ms: 1
            })
        );
        // Lead window opens: use glitter.
        assert_eq!(
            ctl.glitter_tick(trigger),
            Some(GlitterAction::UseGlitter {
                field: "rose".to_owned(),
                boost_expires_at_ms: expires,
                remaining_ms: 70_000
            })
        );
        // Expiry without using glitter is reported exactly once.
        assert_eq!(
            ctl.glitter_tick(expires),
            Some(GlitterAction::Expired {
                field: "rose".to_owned()
            })
        );
        assert_eq!(ctl.glitter_tick(expires + 1), None);
        assert_eq!(ctl.glitter_tick(expires + 50_000), None);

        // No window: tick is None even with extension enabled.
        let mut empty = main_controller(|config| {
            config.glitter_extension = true;
            config.glitter_hold = true;
        });
        assert_eq!(empty.glitter_tick(T0), None);
    }

    #[test]
    fn try_use_glitter_now_respects_hold_window_and_usage() {
        // Hold disabled: can fire early, then refuses reuse and expiry.
        let mut early = main_controller(|config| {
            config.glitter_extension = true;
        });
        assert_eq!(
            early.try_use_glitter_now(T0),
            Err(TadSyncError::NoGlitterWindow)
        );
        early.track_boost_window("bamboo", T0, 600).unwrap();
        let expires = T0 + 600_000;
        assert_eq!(
            early.try_use_glitter_now(T0 + 1_000),
            Ok(GlitterAction::UseGlitter {
                field: "bamboo".to_owned(),
                boost_expires_at_ms: expires,
                remaining_ms: 599_000
            })
        );
        assert_eq!(early.glitter_used_at_ms(), Some(T0 + 1_000));
        assert_eq!(
            early.try_use_glitter_now(T0 + 2_000),
            Err(TadSyncError::GlitterAlreadyUsed)
        );
        assert_eq!(early.glitter_tick(expires - 10_000), None);

        // Hold enabled: refuses before the lead window, allows inside it.
        let mut held = main_controller(|config| {
            config.glitter_extension = true;
            config.glitter_hold = true;
        });
        held.track_boost_window("bamboo", T0, 600).unwrap();
        let trigger = expires - 70_000;
        assert_eq!(
            held.try_use_glitter_now(T0 + 100),
            Err(TadSyncError::GlitterHeld { until_ms: trigger })
        );
        assert_eq!(held.glitter_used_at_ms(), None);
        assert_eq!(
            held.try_use_glitter_now(trigger),
            Ok(GlitterAction::UseGlitter {
                field: "bamboo".to_owned(),
                boost_expires_at_ms: expires,
                remaining_ms: 70_000
            })
        );

        // Expired window refuses.
        let mut expired = main_controller(|config| {
            config.glitter_extension = true;
        });
        expired.track_boost_window("rose", T0, 60).unwrap();
        assert_eq!(
            expired.try_use_glitter_now(T0 + 60_000),
            Err(TadSyncError::GlitterExpired)
        );
        expired.try_use_glitter_now(T0 + 10_000).unwrap();
        assert_eq!(
            expired.try_use_glitter_now(T0 + 11_000),
            Err(TadSyncError::GlitterAlreadyUsed)
        );

        // Extension disabled / controller disabled.
        let mut no_ext = main_controller(|_| {});
        assert_eq!(
            no_ext.try_use_glitter_now(T0),
            Err(TadSyncError::GlitterDisabled)
        );
        let mut disabled = TadSyncController::default_disabled();
        assert_eq!(
            disabled.try_use_glitter_now(T0),
            Err(TadSyncError::Disabled)
        );
        assert_eq!(
            disabled.track_boost_window("rose", T0, 60),
            Err(TadSyncError::Disabled)
        );
    }

    #[test]
    fn track_boost_window_validates_and_resets_previous_state() {
        let mut ctl = main_controller(|config| {
            config.glitter_extension = true;
        });
        assert_eq!(
            ctl.track_boost_window("  ", T0, 60),
            Err(TadSyncError::InvalidField("  ".to_owned()))
        );
        assert_eq!(
            ctl.track_boost_window("bad/field", T0, 60),
            Err(TadSyncError::InvalidField("bad/field".to_owned()))
        );
        // Default lead time is 70 seconds.
        assert_eq!(ctl.config().glitter_lead_seconds, 70);
        ctl.track_boost_window("pine tree", T0, 100).unwrap();
        assert_eq!(ctl.glitter_window().unwrap().field, "pine_tree");
        assert!(ctl.mark_glitter_used(T0 + 10_000));
        assert_eq!(ctl.glitter_used_at_ms(), Some(T0 + 10_000));
        // A new window clears the used/expired state.
        ctl.track_boost_window("bamboo", T0 + 200_000, 100).unwrap();
        assert_eq!(ctl.glitter_used_at_ms(), None);
        assert_eq!(
            ctl.glitter_tick(T0 + 200_000 + 100_000 - 70_000),
            Some(GlitterAction::UseGlitter {
                field: "bamboo".to_owned(),
                boost_expires_at_ms: T0 + 300_000,
                remaining_ms: 70_000
            })
        );
        ctl.clear_glitter_window();
        assert_eq!(ctl.glitter_window(), None);
        assert_eq!(ctl.glitter_trigger_at_ms(), None);
        assert_eq!(ctl.glitter_tick(T0), None);
        assert!(!ctl.mark_glitter_used(T0));
    }

    #[test]
    fn main_and_alt_round_trip_through_broadcast_and_decision() {
        // Simulate the relay hop between Main and Alt.
        let mut main = main_controller(|_| {});
        let mut alt = alt_controller(|_| {});
        let broadcast = main
            .on_main_boost_detected("Blue Flower", T0)
            .unwrap()
            .unwrap();
        let field = match broadcast {
            TadSyncBroadcast::Redirect { field, .. } => field,
            other => panic!("expected redirect, got {other:?}"),
        };
        assert_eq!(field, "blue_flower");
        match alt.on_redirect_received(&field, T0 + 50) {
            TadSyncDecision::Applied { field, action } => {
                assert_eq!(field, "blue_flower");
                assert_eq!(
                    action,
                    TadAltAction::RedirectRbc {
                        field: "blue_flower".into()
                    }
                );
            }
            other => panic!("expected applied, got {other:?}"),
        }
        // Local AFB on the alt now takes over the field.
        assert_eq!(
            alt.set_afb_state(true, Some("blue_flower")),
            Some(TadSyncDecision::RedirectCleared {
                previous_field: Some("blue_flower".to_owned())
            })
        );
        // Main's next redirect for the same (deduplicated) field never comes;
        // a redirect clear still clears nothing.
        let clear = main.on_main_boost_expired(T0 + 100).unwrap();
        assert_eq!(
            clear,
            TadSyncBroadcast::ClearRedirect {
                previous_field: "blue_flower".to_owned(),
                sent_at_ms: T0 + 100
            }
        );
        assert_eq!(
            alt.on_redirect_cleared(),
            TadSyncDecision::RedirectCleared {
                previous_field: None
            }
        );
    }
}
