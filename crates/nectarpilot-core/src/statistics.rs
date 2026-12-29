//! Local statistics and local-only analytics schemas.
//!
//! These structures are intentionally local-only: they never contain cloud
//! endpoints, upload URLs, telemetry servers, or remote identifiers.

use crate::error::CoreError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const STATISTICS_SCHEMA_VERSION: u32 = 1;
pub const ANALYTICS_SCHEMA_VERSION: u32 = 1;

/// Key fragments that must never appear in local analytics state.
pub const FORBIDDEN_ANALYTICS_KEY_FRAGMENTS: &[&str] = &[
    "endpoint",
    "cloud",
    "upload",
    "remote_url",
    "server_url",
    "api_url",
    "telemetry",
    "ingest",
];

/// Aggregated metrics for one macro session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct SessionStats {
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub duration_secs: u64,
    pub account: String,
    pub preset: String,
    pub honey_collected: u64,
    pub pollen_collected: u64,
    pub tokens_collected: u64,
    pub quests_completed: u64,
    pub planters_harvested: u64,
    pub bugs_killed: u64,
    pub deaths: u64,
    pub server_hops: u64,
    pub red_backpack: bool,
}

/// Hourly rollup bucket keyed by the Unix epoch seconds of the hour start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct HourlyBucket {
    pub hour_epoch: i64,
    pub honey: u64,
    pub pollen: u64,
    pub tokens: u64,
    pub quests: u64,
    pub planters: u64,
    pub bugs: u64,
    pub hops: u64,
    pub sessions: u32,
}

/// Per-planter/field statistics entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct PlanterStatEntry {
    pub planter: String,
    pub field: String,
    pub planted: u64,
    pub harvested: u64,
    pub cycles_completed: u64,
    pub total_minutes: u64,
}

/// Per-bug kill statistics entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct BugKillStat {
    pub bug: String,
    pub kills: u64,
    pub total_time_secs: u64,
    pub loot_collected: u64,
}

/// Per-reason server hop statistics entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct HopStat {
    pub reason: String,
    pub hops: u64,
    pub failures: u64,
    pub total_wait_secs: u64,
}

/// Local statistics state persisted to `statistics.yaml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StatisticsState {
    pub schema_version: u32,
    pub current_session: Option<SessionStats>,
    pub sessions: Vec<SessionStats>,
    pub hourly: BTreeMap<i64, HourlyBucket>,
    pub planters: BTreeMap<String, PlanterStatEntry>,
    pub bug_kills: BTreeMap<String, BugKillStat>,
    pub hops: BTreeMap<String, HopStat>,
    pub updated_at: Option<i64>,
}

impl Default for StatisticsState {
    fn default() -> Self {
        Self {
            schema_version: STATISTICS_SCHEMA_VERSION,
            current_session: None,
            sessions: Vec::new(),
            hourly: BTreeMap::new(),
            planters: BTreeMap::new(),
            bug_kills: BTreeMap::new(),
            hops: BTreeMap::new(),
            updated_at: None,
        }
    }
}

impl StatisticsState {
    /// Validate schema version and local-only keys.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.schema_version != STATISTICS_SCHEMA_VERSION {
            return Err(CoreError::Validation(format!(
                "unsupported statistics schema_version {} (expected {STATISTICS_SCHEMA_VERSION})",
                self.schema_version
            )));
        }
        if let Some(session) = &self.current_session {
            validate_session(session)?;
        }
        for session in &self.sessions {
            validate_session(session)?;
        }
        Ok(())
    }

    /// Record a completed session and fold its counters into the hourly bucket
    /// for the session start hour.
    pub fn record_session(&mut self, session: SessionStats) {
        let hour_epoch = session.started_at - session.started_at.rem_euclid(3_600);
        let bucket = self
            .hourly
            .entry(hour_epoch)
            .or_insert_with(|| HourlyBucket {
                hour_epoch,
                ..HourlyBucket::default()
            });
        bucket.honey = bucket.honey.saturating_add(session.honey_collected);
        bucket.pollen = bucket.pollen.saturating_add(session.pollen_collected);
        bucket.tokens = bucket.tokens.saturating_add(session.tokens_collected);
        bucket.quests = bucket.quests.saturating_add(session.quests_completed);
        bucket.planters = bucket.planters.saturating_add(session.planters_harvested);
        bucket.bugs = bucket.bugs.saturating_add(session.bugs_killed);
        bucket.hops = bucket.hops.saturating_add(session.server_hops);
        bucket.sessions = bucket.sessions.saturating_add(1);
        self.updated_at = Some(session.ended_at.unwrap_or(session.started_at));
        self.sessions.push(session);
    }

    /// Whether the state currently holds a running session.
    pub fn has_active_session(&self) -> bool {
        self.current_session.is_some()
    }
}

/// Total lifetime local metrics persisted to `analytics.yaml`.
///
/// Strictly local-only: there are deliberately no endpoint, upload, cloud, or
/// telemetry configuration fields on this type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AnalyticsState {
    pub schema_version: u32,
    pub first_seen_at: Option<i64>,
    pub last_updated_at: Option<i64>,
    pub total_play_secs: u64,
    pub total_sessions: u64,
    pub lifetime_honey: u64,
    pub lifetime_pollen: u64,
    pub lifetime_tokens: u64,
    pub lifetime_quests: u64,
    pub lifetime_bug_kills: u64,
    pub field_visits: BTreeMap<String, u64>,
    pub preset_usage: BTreeMap<String, u64>,
}

impl Default for AnalyticsState {
    fn default() -> Self {
        Self {
            schema_version: ANALYTICS_SCHEMA_VERSION,
            first_seen_at: None,
            last_updated_at: None,
            total_play_secs: 0,
            total_sessions: 0,
            lifetime_honey: 0,
            lifetime_pollen: 0,
            lifetime_tokens: 0,
            lifetime_quests: 0,
            lifetime_bug_kills: 0,
            field_visits: BTreeMap::new(),
            preset_usage: BTreeMap::new(),
        }
    }
}

impl AnalyticsState {
    /// Validate schema version and ensure no cloud/upload keys slipped in.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.schema_version != ANALYTICS_SCHEMA_VERSION {
            return Err(CoreError::Validation(format!(
                "unsupported analytics schema_version {} (expected {ANALYTICS_SCHEMA_VERSION})",
                self.schema_version
            )));
        }
        let value = serde_json::to_value(self).map_err(|error| {
            CoreError::Config(format!("failed to inspect analytics state: {error}"))
        })?;
        validate_local_only_value(&value)
    }

    /// Fold one completed session into lifetime analytics counters.
    pub fn record_session(&mut self, session: &SessionStats) {
        if self.first_seen_at.is_none() {
            self.first_seen_at = Some(session.started_at);
        }
        self.last_updated_at = Some(session.ended_at.unwrap_or(session.started_at));
        self.total_play_secs = self.total_play_secs.saturating_add(session.duration_secs);
        self.total_sessions = self.total_sessions.saturating_add(1);
        self.lifetime_honey = self.lifetime_honey.saturating_add(session.honey_collected);
        self.lifetime_pollen = self
            .lifetime_pollen
            .saturating_add(session.pollen_collected);
        self.lifetime_tokens = self
            .lifetime_tokens
            .saturating_add(session.tokens_collected);
        self.lifetime_quests = self
            .lifetime_quests
            .saturating_add(session.quests_completed);
        self.lifetime_bug_kills = self.lifetime_bug_kills.saturating_add(session.bugs_killed);
        if !session.preset.is_empty() {
            *self.preset_usage.entry(session.preset.clone()).or_insert(0) += 1;
        }
    }
}

fn validate_session(session: &SessionStats) -> Result<(), CoreError> {
    if session.duration_secs > 0 && session.ended_at.is_some() {
        let ended = session.ended_at.unwrap_or(session.started_at);
        if ended < session.started_at {
            return Err(CoreError::Validation(
                "session ended_at must not be before started_at".to_owned(),
            ));
        }
    }
    Ok(())
}

fn validate_local_only_value(value: &Value) -> Result<(), CoreError> {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let lower = key.to_ascii_lowercase();
                if FORBIDDEN_ANALYTICS_KEY_FRAGMENTS
                    .iter()
                    .any(|fragment| lower.contains(fragment))
                {
                    return Err(CoreError::Validation(format!(
                        "analytics state is local-only; forbidden key {key:?}"
                    )));
                }
                validate_local_only_value(child)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                validate_local_only_value(item)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;

    fn sample_session() -> SessionStats {
        SessionStats {
            started_at: 1_700_000_000,
            ended_at: Some(1_700_001_200),
            duration_secs: 1200,
            account: "Main".into(),
            preset: "Default".into(),
            honey_collected: 500,
            pollen_collected: 10_000,
            tokens_collected: 42,
            quests_completed: 2,
            planters_harvested: 3,
            bugs_killed: 4,
            deaths: 0,
            server_hops: 1,
            red_backpack: false,
        }
    }

    #[test]
    fn statistics_defaults_and_validation() {
        let stats = StatisticsState::default();
        assert_eq!(stats.schema_version, STATISTICS_SCHEMA_VERSION);
        assert!(stats.validate().is_ok());
        assert!(!stats.has_active_session());
        let mut stats = StatisticsState::default();
        stats.schema_version = 2;
        assert!(stats.validate().is_err());
        let mut stats = StatisticsState::default();
        stats.sessions.push(SessionStats {
            started_at: 100,
            ended_at: Some(50),
            duration_secs: 10,
            ..SessionStats::default()
        });
        assert!(stats.validate().is_err());
    }

    #[test]
    fn statistics_record_session_and_round_trip() {
        let mut stats = StatisticsState::default();
        stats.record_session(sample_session());
        assert_eq!(stats.sessions.len(), 1);
        let hour = 1_700_000_000 - 1_700_000_000_i64.rem_euclid(3600);
        let bucket = stats.hourly.get(&hour).unwrap();
        assert_eq!(bucket.hour_epoch, hour);
        assert_eq!(bucket.honey, 500);
        assert_eq!(bucket.sessions, 1);

        let json = serde_json::to_string_pretty(&stats).unwrap();
        let parsed: StatisticsState = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, stats);

        let yaml = serde_yaml::to_string(&stats).unwrap();
        let parsed: StatisticsState = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(parsed, stats);
    }

    #[test]
    fn analytics_is_local_only_and_round_trips() {
        let mut analytics = AnalyticsState::default();
        assert_eq!(analytics.schema_version, ANALYTICS_SCHEMA_VERSION);
        analytics.validate().unwrap();
        analytics.record_session(&sample_session());
        assert_eq!(analytics.total_sessions, 1);
        assert_eq!(analytics.lifetime_honey, 500);
        assert_eq!(analytics.preset_usage.get("Default"), Some(&1));
        assert_eq!(analytics.field_visits.len(), 0);
        analytics.field_visits.insert("meadow".into(), 2);
        analytics.validate().unwrap();

        let json = serde_json::to_string(&analytics).unwrap();
        let lower = json.to_ascii_lowercase();
        for forbidden in [
            "endpoint",
            "cloud",
            "upload",
            "server_url",
            "api_url",
            "telemetry",
            "ingest",
        ] {
            assert!(!lower.contains(forbidden), "found {forbidden} in {json}");
        }
        let parsed: AnalyticsState = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, analytics);

        let mut bad = AnalyticsState::default();
        bad.schema_version = 9;
        assert!(bad.validate().is_err());
    }
}
