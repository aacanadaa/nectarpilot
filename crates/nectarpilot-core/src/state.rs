//! Runtime state schema and default root initialization for the reactive path
//! store.

use crate::accounts::AccountDatabase;
use crate::config::{AppConfig, HotbarConfig, KNOWN_BUGS};
use crate::statistics::{AnalyticsState, StatisticsState};
use crate::store::PathStore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StateConfig {
    pub default_preset: String,
    pub active_account: String,
    pub available_patterns: Vec<String>,
    pub available_tasks: Vec<String>,
}

impl Default for StateConfig {
    fn default() -> Self {
        Self {
            default_preset: "Default".to_owned(),
            active_account: "Default".to_owned(),
            available_patterns: Vec::new(),
            available_tasks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct HotbarRuntimeState {
    pub slot1: String,
    pub slot2: String,
    pub slot3: String,
    pub slot4: String,
    pub slot5: String,
    pub slot6: String,
    pub slot7: String,
}

impl HotbarRuntimeState {
    /// Copy configured hotbar labels into runtime slots.
    pub fn from_hotbar_config(config: &HotbarConfig) -> Self {
        Self {
            slot1: config.slot1.clone(),
            slot2: config.slot2.clone(),
            slot3: config.slot3.clone(),
            slot4: config.slot4.clone(),
            slot5: config.slot5.clone(),
            slot6: config.slot6.clone(),
            slot7: config.slot7.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SavedRelay {
    pub name: String,
    pub address: String,
    pub join_link: Option<String>,
    pub role: String,
}

impl Default for SavedRelay {
    fn default() -> Self {
        Self {
            name: String::new(),
            address: String::new(),
            join_link: None,
            role: "alt".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ConnectedIdentity {
    pub identity: String,
    pub role: String,
    pub user_id: String,
    pub connected_since: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct PendingJoinRequest {
    pub request_id: String,
    pub identity: String,
    pub role: String,
    pub requested_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NetworkingState {
    pub role: String,
    pub connected: bool,
    pub connecting_address: String,
    pub relay_name: String,
    pub saved_relays: Vec<SavedRelay>,
    pub connected_identities: BTreeMap<String, ConnectedIdentity>,
    pub pending_requests: BTreeMap<String, PendingJoinRequest>,
    pub available_relays: BTreeMap<String, SavedRelay>,
}

impl Default for NetworkingState {
    fn default() -> Self {
        Self {
            role: "main".to_owned(),
            connected: false,
            connecting_address: String::new(),
            relay_name: String::new(),
            saved_relays: Vec::new(),
            connected_identities: BTreeMap::new(),
            pending_requests: BTreeMap::new(),
            available_relays: BTreeMap::new(),
        }
    }
}

/// Per-account runtime state mirrored under `state.macros[<account>]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MacroRuntimeState {
    pub account_name: String,
    pub preset: String,
    pub active_field: String,
    pub hive: String,
    pub backpack_percent: f32,
    pub status: String,
    pub dry_run: bool,
    pub kill_switch: bool,
    pub role: String,
    pub networking: NetworkingState,
    pub hotbar: HotbarRuntimeState,
    pub updated_at: Option<i64>,
}

impl Default for MacroRuntimeState {
    fn default() -> Self {
        Self {
            account_name: String::new(),
            preset: "Default".to_owned(),
            active_field: String::new(),
            hive: "blue".to_owned(),
            backpack_percent: 0.0,
            status: "idle".to_owned(),
            dry_run: true,
            kill_switch: false,
            role: "main".to_owned(),
            networking: NetworkingState::default(),
            hotbar: HotbarRuntimeState::default(),
            updated_at: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct VicHopState {
    pub battling: bool,
    pub searching: bool,
    pub battle_end: Option<i64>,
    pub join_new_battle: bool,
    pub claim_hive: bool,
    pub local_vics: u32,
    pub lifetime_vics: u64,
    pub lifetime_nights: u64,
    pub lifetime_servers: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct MondoHopState {
    pub killing: bool,
    pub looting: bool,
    pub active_mondo: bool,
    pub all_mondos: u32,
    pub lifetime_mondos: u64,
    pub lifetime_servers: u64,
    pub last_loot_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct AutoFieldBoostState {
    pub active: bool,
    pub target_field: String,
    pub dice_used: u32,
    pub glitter_used: u32,
    pub booster_used: u32,
    pub last_method: String,
    pub deactivated_reason: String,
    pub boost_started_at: Option<i64>,
    pub boost_expires_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct RbcRuntimeState {
    pub gather_field: Option<String>,
    pub gather_field_at: Option<i64>,
    pub alt_next_fields: BTreeMap<String, String>,
    pub round_in_progress: bool,
    pub round_count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct TadSyncState {
    pub boosted_field: Option<String>,
    pub glitter_active: bool,
    pub glitter_started_at: Option<i64>,
    pub glitter_expires_at: Option<i64>,
    pub last_redirect: Option<String>,
    pub redirect_cleared_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct BugRuntimeEntry {
    pub enabled: bool,
    pub last_kill: Option<i64>,
    pub kills: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BugRuntimeState {
    pub bugs: BTreeMap<String, BugRuntimeEntry>,
    pub active_bug: Option<String>,
}

impl Default for BugRuntimeState {
    fn default() -> Self {
        let bugs = KNOWN_BUGS
            .iter()
            .map(|bug| ((*bug).to_owned(), BugRuntimeEntry::default()))
            .collect();
        Self {
            bugs,
            active_bug: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiState {
    pub theme: String,
    pub color_scheme: String,
    pub active_tab: String,
    pub selected_account: String,
    pub selected_preset: String,
    pub sidebar_collapsed: bool,
    pub reduced_motion: bool,
    pub open_windows: Vec<String>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            theme: "dark".to_owned(),
            color_scheme: "amber".to_owned(),
            active_tab: "gather".to_owned(),
            selected_account: "Default".to_owned(),
            selected_preset: "Default".to_owned(),
            sidebar_collapsed: false,
            reduced_motion: false,
            open_windows: vec!["main".to_owned()],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CaptureState {
    pub preferred_mode: String,
    pub active_mode: String,
    pub last_fallback_mode: Option<String>,
    pub failure_count: u32,
    pub paused: bool,
    pub last_frame_at: Option<i64>,
    pub orphan_streak: u32,
}

impl Default for CaptureState {
    fn default() -> Self {
        Self {
            preferred_mode: "auto".to_owned(),
            active_mode: "auto".to_owned(),
            last_fallback_mode: None,
            failure_count: 0,
            paused: false,
            last_frame_at: None,
            orphan_streak: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ReportState {
    pub last_report_at: Option<i64>,
    pub next_report_at: Option<i64>,
    pub reports_sent: u64,
    pub last_error: Option<String>,
}

/// Root `state` object persisted to `state.json` and mirrored reactively.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct RuntimeState {
    pub config: StateConfig,
    pub macros: BTreeMap<String, MacroRuntimeState>,
    pub hotbar: HotbarRuntimeState,
    pub vic_hop: VicHopState,
    pub mondo_hop: MondoHopState,
    pub auto_field_boost: AutoFieldBoostState,
    pub rbc: RbcRuntimeState,
    pub tad_sync: TadSyncState,
    pub bugs: BugRuntimeState,
    pub ui: UiState,
    pub capture: CaptureState,
    pub report: ReportState,
}

impl RuntimeState {
    /// Derive a fresh runtime state from configuration defaults.
    pub fn from_config(config: &AppConfig) -> Self {
        let mut state = Self {
            hotbar: HotbarRuntimeState::from_hotbar_config(&config.buffs.hotbar),
            capture: CaptureState {
                preferred_mode: config.graphics.preferred_capture_mode.clone(),
                active_mode: config.graphics.preferred_capture_mode.clone(),
                ..CaptureState::default()
            },
            ui: UiState {
                theme: config.appearance.theme.clone(),
                color_scheme: config.appearance.color_scheme.clone(),
                reduced_motion: config.appearance.reduced_motion,
                ..UiState::default()
            },
            ..Self::default()
        };
        for (bug, bug_config) in &config.kill.bug_run {
            state.bugs.bugs.entry(bug.clone()).or_default().enabled = bug_config.enabled;
        }

        let active_account = state.config.active_account.clone();
        let default_preset = state.config.default_preset.clone();
        let mut macro_state = MacroRuntimeState {
            account_name: active_account.clone(),
            preset: default_preset,
            dry_run: config.capture.dry_run,
            hotbar: state.hotbar.clone(),
            ..MacroRuntimeState::default()
        };
        macro_state.networking.role = macro_state.role.clone();
        state.macros.insert(active_account, macro_state);
        state
    }
}

fn to_json<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// Build a fresh reactive store populated with all canonical roots from
/// `AppConfig`, ready for UI/IPC preload (`preload_ops`).
pub fn default_state_roots(config: &AppConfig) -> PathStore {
    let runtime_state = RuntimeState::from_config(config);
    let account_database = AccountDatabase::default();
    let statistics = StatisticsState::default();
    let analytics = AnalyticsState::default();
    let planter_accounts = json!({
        "accounts": [],
        "intro_showed": false,
        "settings_migrated": false
    });
    let pathtest = json!({
        "routes": [],
        "last_run": null
    });
    let roots: [(&str, Value); 7] = [
        ("settings", to_json(config)),
        ("state", to_json(&runtime_state)),
        ("accounts", to_json(&account_database)),
        ("planters", planter_accounts),
        ("statistics", to_json(&statistics)),
        ("analytics", to_json(&analytics)),
        ("pathtest", pathtest),
    ];

    let mut store = PathStore::new();
    for (name, value) in roots {
        let _ = store.with_root(name, value);
    }
    store
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;
    use crate::store::ROOT_NAMES;

    #[test]
    fn runtime_state_defaults_are_safe() {
        let state = RuntimeState::default();
        assert_eq!(state.config.default_preset, "Default");
        assert_eq!(state.config.active_account, "Default");
        assert!(state.macros.is_empty());
        assert_eq!(state.ui.theme, "dark");
        assert_eq!(state.ui.color_scheme, "amber");
        assert_eq!(state.capture.preferred_mode, "auto");
        assert_eq!(state.vic_hop.lifetime_vics, 0);
        assert_eq!(state.mondo_hop.lifetime_mondos, 0);
        assert!(!state.auto_field_boost.active);
        assert_eq!(state.rbc.gather_field, None);
        assert_eq!(state.tad_sync.boosted_field, None);
        assert!(state.bugs.bugs.contains_key("ladybug"));
        assert_eq!(state.hotbar.slot1, "");
    }

    #[test]
    fn runtime_state_from_config_mirrors_settings() {
        let mut config = AppConfig::default();
        config.buffs.hotbar.slot1 = "dice".into();
        config.buffs.hotbar.slot7 = "glitter".into();
        config.graphics.preferred_capture_mode = "wgc".into();
        config.appearance.theme = "light".into();
        config.appearance.reduced_motion = true;
        config.kill.bug_run.get_mut("ladybug").unwrap().enabled = true;

        let state = RuntimeState::from_config(&config);
        assert_eq!(state.hotbar.slot1, "dice");
        assert_eq!(state.hotbar.slot7, "glitter");
        assert_eq!(state.capture.preferred_mode, "wgc");
        assert_eq!(state.capture.active_mode, "wgc");
        assert_eq!(state.ui.theme, "light");
        assert!(state.ui.reduced_motion);
        assert!(state.bugs.bugs["ladybug"].enabled);
        assert!(!state.bugs.bugs["mantis"].enabled);
        let macro_state = &state.macros["Default"];
        assert_eq!(macro_state.account_name, "Default");
        assert_eq!(macro_state.preset, "Default");
        assert_eq!(macro_state.status, "idle");
        assert!(macro_state.dry_run);
        assert!(!macro_state.kill_switch);
        assert_eq!(macro_state.hotbar.slot1, "dice");
        assert_eq!(macro_state.networking.role, "main");
    }

    #[test]
    fn runtime_state_serializes_full_schema() {
        let config = AppConfig::default();
        let state = RuntimeState::from_config(&config);
        let json = serde_json::to_string(&state).unwrap();
        let parsed: RuntimeState = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, state);
        let yaml = serde_yaml::to_string(&state).unwrap();
        let parsed: RuntimeState = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(parsed, state);

        let mut state = RuntimeState::default();
        state.vic_hop.battling = true;
        state.mondo_hop.looting = true;
        state.auto_field_boost.active = true;
        state.auto_field_boost.target_field = "pine".into();
        state.rbc.gather_field = Some("clover".into());
        state.tad_sync.boosted_field = Some("bamboo".into());
        state.report.reports_sent = 3;
        let parsed: RuntimeState =
            serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(parsed, state);
    }

    #[test]
    fn default_state_roots_populates_all_namespaces() {
        let config = AppConfig::default();
        let store = default_state_roots(&config);
        for root in ROOT_NAMES {
            assert!(
                store.snapshot_root(root).is_some(),
                "expected root {root} to be populated"
            );
        }
        assert_eq!(
            store.get_path("settings.capture.dry_run"),
            Some(json!(true))
        );
        assert_eq!(
            store.get_path("settings.graphics.preferred_capture_mode"),
            Some(json!("auto"))
        );
        assert_eq!(
            store.get_path("settings.relay.bind_addr"),
            Some(json!("127.0.0.1"))
        );
        assert_eq!(
            store.get_path("state.config.default_preset"),
            Some(json!("Default"))
        );
        assert_eq!(
            store.get_path("state.macros[Default].status"),
            Some(json!("idle"))
        );
        assert_eq!(
            store.get_path("state.macros[Default].dry_run"),
            Some(json!(true))
        );
        assert_eq!(
            store.get_path("state.macros[Default].networking.role"),
            Some(json!("main"))
        );
        assert_eq!(store.get_path("accounts.accounts"), Some(json!([])));
        assert_eq!(store.get_path("statistics.schema_version"), Some(json!(1)));
        assert_eq!(store.get_path("analytics.schema_version"), Some(json!(1)));
        assert_eq!(store.get_path("pathtest.routes"), Some(json!([])));

        let ops = store.preload_ops();
        assert_eq!(ops.len(), ROOT_NAMES.len());
        assert!(ops.iter().all(|op| op.op == crate::store::PathOpKind::Set));
        assert_eq!(store.counter(), ROOT_NAMES.len() as u64);

        // Reactive subscriptions work against the populated store.
        let mut store = store;
        let hits = std::sync::Arc::new(std::sync::Mutex::new(0u32));
        let sink = std::sync::Arc::clone(&hits);
        store.subscribe("state.macros[*].networking.**", move |_| {
            *sink.lock().unwrap() += 1;
        });
        store
            .set_path("state.macros[Default].networking.connected", json!(true))
            .unwrap();
        assert_eq!(*hits.lock().unwrap(), 1);
    }
}
