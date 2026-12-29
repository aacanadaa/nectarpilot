//! Local statistics and opt-in report rendering (Wave 2).
//!
//! * [`SessionTracker`] records a running session against
//!   `nectarpilot_core::statistics::{StatisticsState, SessionStats, HourlyBucket}`:
//!   honey gained, pollen/tokens, nectar snapshots, planter harvests, bug
//!   kills, and server hops. It computes honey/hr and folds the finished
//!   session into the hourly buckets exactly once.
//! * [`ReportPreview`] renders a **local-only** session report: a plain-text
//!   summary plus a Discord-compatible embed JSON payload. Every string passes
//!   through `nectarpilot_core::presets::redact_string_secrets` so tokens,
//!   webhook URLs, private-server links, and cookies can never leak into a
//!   report.
//! * [`WebhookConfig`] is **disabled by default** (`enabled: false`) and only
//!   validates `https://` Discord webhook URLs. [`WebhookConfig::send`] returns
//!   a dry-run preview unless the caller explicitly enables the webhook **and**
//!   passes a [`WebhookTransport`]; no network code lives in this module and
//!   secrets are redacted before formatting/logging.

use nectarpilot_core::presets::{redact_string_secrets, REDACTED};
use nectarpilot_core::statistics::{HourlyBucket, SessionStats, StatisticsState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fmt;
use thiserror::Error;

/// Maximum number of nectar snapshots retained in memory.
pub const MAX_NECTAR_HISTORY: usize = 512;
/// Maximum characters kept for account / preset names in reports.
pub const MAX_NAME_CHARS: usize = 64;
/// Discord embed description limit.
pub const DISCORD_DESCRIPTION_LIMIT: usize = 4_096;
/// Discord embed field value limit.
pub const DISCORD_FIELD_VALUE_LIMIT: usize = 1_024;
/// Discord embed title limit.
pub const DISCORD_TITLE_LIMIT: usize = 256;

/// The five nectar kinds tracked by a [`NectarSnapshot`].
pub const NECTAR_KINDS: [&str; 5] = [
    "comforting",
    "motivating",
    "refreshing",
    "satisfying",
    "invigorating",
];

// ===========================================================================
// Session tracking
// ===========================================================================

/// A point-in-time nectar reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NectarSnapshot {
    pub comforting: u64,
    pub motivating: u64,
    pub refreshing: u64,
    pub satisfying: u64,
    pub invigorating: u64,
    /// Unix epoch milliseconds when the snapshot was recorded.
    pub recorded_at_ms: i64,
}

impl NectarSnapshot {
    /// Construct a snapshot.
    pub fn new(
        comforting: u64,
        motivating: u64,
        refreshing: u64,
        satisfying: u64,
        invigorating: u64,
        recorded_at_ms: i64,
    ) -> Self {
        Self {
            comforting,
            motivating,
            refreshing,
            satisfying,
            invigorating,
            recorded_at_ms,
        }
    }

    /// Sum of all five nectar values.
    pub fn total(&self) -> u64 {
        self.comforting
            .saturating_add(self.motivating)
            .saturating_add(self.refreshing)
            .saturating_add(self.satisfying)
            .saturating_add(self.invigorating)
    }

    /// Look up a nectar value by kind name (case-insensitive).
    pub fn get(&self, kind: &str) -> Option<u64> {
        match kind.trim().to_ascii_lowercase().as_str() {
            "comforting" => Some(self.comforting),
            "motivating" => Some(self.motivating),
            "refreshing" => Some(self.refreshing),
            "satisfying" => Some(self.satisfying),
            "invigorating" => Some(self.invigorating),
            _ => None,
        }
    }
}

/// Records local session statistics against [`StatisticsState`].
#[derive(Debug, Clone)]
pub struct SessionTracker {
    stats: StatisticsState,
    now_ms: i64,
    started_at_ms: i64,
    last_honey_total: Option<u64>,
    latest_nectar: Option<NectarSnapshot>,
    nectar_history: Vec<NectarSnapshot>,
    finished: bool,
}

impl SessionTracker {
    /// Start a fresh session at `started_at_ms` using a new
    /// [`StatisticsState`].
    pub fn new(account: &str, preset: &str, started_at_ms: i64) -> Self {
        let started_at_secs = started_at_ms.div_euclid(1_000);
        let stats = StatisticsState {
            current_session: Some(SessionStats {
                started_at: started_at_secs,
                account: account.to_owned(),
                preset: preset.to_owned(),
                ..SessionStats::default()
            }),
            ..StatisticsState::default()
        };
        Self {
            stats,
            now_ms: started_at_ms,
            started_at_ms,
            last_honey_total: None,
            latest_nectar: None,
            nectar_history: Vec::new(),
            finished: false,
        }
    }

    /// Resume from existing statistics. If `stats.current_session` exists it
    /// is resumed; otherwise a new session starting at `now_ms` is opened.
    pub fn from_statistics(
        mut stats: StatisticsState,
        account: &str,
        preset: &str,
        now_ms: i64,
    ) -> Self {
        let (started_at_ms, finished) = match &stats.current_session {
            Some(session) => (session.started_at.saturating_mul(1_000), false),
            None => {
                let started_at_secs = now_ms.div_euclid(1_000);
                stats.current_session = Some(SessionStats {
                    started_at: started_at_secs,
                    account: account.to_owned(),
                    preset: preset.to_owned(),
                    ..SessionStats::default()
                });
                (now_ms, false)
            }
        };
        Self {
            stats,
            now_ms,
            started_at_ms,
            last_honey_total: None,
            latest_nectar: None,
            nectar_history: Vec::new(),
            finished,
        }
    }

    /// Read-only statistics state.
    pub fn stats(&self) -> &StatisticsState {
        &self.stats
    }

    /// Consume the tracker and return the underlying statistics state.
    pub fn into_statistics(self) -> StatisticsState {
        self.stats
    }

    /// The running (or last finished) session.
    pub fn current_session(&self) -> Option<&SessionStats> {
        self.stats
            .current_session
            .as_ref()
            .or_else(|| self.stats.sessions.last())
    }

    /// Whether [`Self::finish`] was already called.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Latest nectar snapshot.
    pub fn latest_nectar(&self) -> Option<&NectarSnapshot> {
        self.latest_nectar.as_ref()
    }

    /// All recorded nectar snapshots (oldest first).
    pub fn nectar_history(&self) -> &[NectarSnapshot] {
        &self.nectar_history
    }

    fn session_mut(&mut self) -> Option<&mut SessionStats> {
        if self.finished {
            return None;
        }
        self.stats.current_session.as_mut()
    }

    /// Elapsed session seconds at `now_ms` (frozen once finished).
    pub fn elapsed_secs(&self, now_ms: i64) -> u64 {
        if self.finished {
            return self
                .stats
                .sessions
                .last()
                .map(|session| session.duration_secs)
                .unwrap_or(0);
        }
        let elapsed_ms = now_ms.max(self.started_at_ms) - self.started_at_ms;
        (elapsed_ms / 1_000).max(0) as u64
    }

    /// Record honey gained (`amount` added to the session counter).
    pub fn record_honey_gain(&mut self, amount: u64, now_ms: i64) {
        self.now_ms = now_ms;
        if let Some(session) = self.session_mut() {
            session.honey_collected = session.honey_collected.saturating_add(amount);
        }
    }

    /// Observe a cumulative honey counter from the HUD.
    ///
    /// * The first observation establishes the baseline and returns `0`.
    /// * Increases since the last observation are recorded as gained honey.
    /// * A decrease is treated as a counter reset (e.g. a new server) and the
    ///   new total is recorded as gained.
    ///
    /// Returns the gained amount.
    pub fn observe_honey_total(&mut self, total: u64, now_ms: i64) -> u64 {
        let delta = match self.last_honey_total {
            None => 0,
            Some(last) if total >= last => total - last,
            Some(_) => total,
        };
        self.last_honey_total = Some(total);
        if delta > 0 {
            self.record_honey_gain(delta, now_ms);
        } else {
            self.now_ms = now_ms;
        }
        delta
    }

    /// Record pollen collected.
    pub fn record_pollen(&mut self, amount: u64, now_ms: i64) {
        self.now_ms = now_ms;
        if let Some(session) = self.session_mut() {
            session.pollen_collected = session.pollen_collected.saturating_add(amount);
        }
    }

    /// Record tokens collected.
    pub fn record_tokens(&mut self, amount: u64, now_ms: i64) {
        self.now_ms = now_ms;
        if let Some(session) = self.session_mut() {
            session.tokens_collected = session.tokens_collected.saturating_add(amount);
        }
    }

    /// Record a completed quest.
    pub fn record_quest_completed(&mut self, now_ms: i64) {
        self.now_ms = now_ms;
        if let Some(session) = self.session_mut() {
            session.quests_completed = session.quests_completed.saturating_add(1);
        }
    }

    /// Record a death.
    pub fn record_death(&mut self, now_ms: i64) {
        self.now_ms = now_ms;
        if let Some(session) = self.session_mut() {
            session.deaths = session.deaths.saturating_add(1);
        }
    }

    /// Update the `red_backpack` flag.
    pub fn set_red_backpack(&mut self, red_backpack: bool, now_ms: i64) {
        self.now_ms = now_ms;
        if let Some(session) = self.session_mut() {
            session.red_backpack = red_backpack;
        }
    }

    /// Record a planter harvest.
    pub fn record_planter_harvest(&mut self, now_ms: i64) {
        self.now_ms = now_ms;
        if let Some(session) = self.session_mut() {
            session.planters_harvested = session.planters_harvested.saturating_add(1);
        }
    }

    /// Record a bug kill (counts toward the session and `statistics.bug_kills`).
    pub fn record_bug_kill(&mut self, bug: &str, now_ms: i64) {
        self.record_bug_kill_detailed(bug, false, 0, now_ms);
    }

    /// Record a bug kill with loot and time details.
    pub fn record_bug_kill_detailed(
        &mut self,
        bug: &str,
        loot_collected: bool,
        time_secs: u64,
        now_ms: i64,
    ) {
        self.now_ms = now_ms;
        if self.finished {
            return;
        }
        let key = normalize_stat_key(bug, "unknown_bug");
        let display = bug.trim();
        let display = if display.is_empty() {
            key.clone()
        } else {
            display.to_owned()
        };
        if let Some(session) = self.session_mut() {
            session.bugs_killed = session.bugs_killed.saturating_add(1);
        }
        let entry = self.stats.bug_kills.entry(key).or_default();
        if entry.bug.is_empty() {
            entry.bug = display;
        }
        entry.kills = entry.kills.saturating_add(1);
        entry.total_time_secs = entry.total_time_secs.saturating_add(time_secs);
        if loot_collected {
            entry.loot_collected = entry.loot_collected.saturating_add(1);
        }
    }

    /// Record a server hop attempt. `failed` increments the failure counter for
    /// the reason and `wait_secs` accumulates wait time.
    pub fn record_hop(&mut self, reason: &str, wait_secs: u64, failed: bool, now_ms: i64) {
        self.now_ms = now_ms;
        if self.finished {
            return;
        }
        let key = normalize_stat_key(reason, "unknown");
        let display = reason.trim();
        let display = if display.is_empty() {
            key.clone()
        } else {
            display.to_owned()
        };
        if let Some(session) = self.session_mut() {
            session.server_hops = session.server_hops.saturating_add(1);
        }
        let entry = self.stats.hops.entry(key).or_default();
        if entry.reason.is_empty() {
            entry.reason = display;
        }
        entry.hops = entry.hops.saturating_add(1);
        if failed {
            entry.failures = entry.failures.saturating_add(1);
        }
        entry.total_wait_secs = entry.total_wait_secs.saturating_add(wait_secs);
    }

    /// Record a nectar snapshot (stored as latest and appended to history).
    pub fn record_nectar_snapshot(&mut self, snapshot: NectarSnapshot) {
        self.now_ms = snapshot.recorded_at_ms;
        self.latest_nectar = Some(snapshot);
        self.nectar_history.push(snapshot);
        if self.nectar_history.len() > MAX_NECTAR_HISTORY {
            let overflow = self.nectar_history.len() - MAX_NECTAR_HISTORY;
            self.nectar_history.drain(0..overflow);
        }
    }

    /// Honey per hour for the current session at `now_ms`. Returns `0.0` when
    /// no time has elapsed.
    pub fn honey_per_hour(&self, now_ms: i64) -> f64 {
        let elapsed = self.elapsed_secs(now_ms);
        if elapsed == 0 {
            return 0.0;
        }
        let honey = self
            .current_session()
            .map(|session| session.honey_collected)
            .unwrap_or(0);
        honey as f64 * 3_600.0 / elapsed as f64
    }

    /// Live hourly bucket preview for the running session's start hour. Once
    /// the tracker is finished the preview is built from the finished session;
    /// with no sessions at all an empty bucket for the current hour is returned.
    pub fn hourly_preview(&self, now_ms: i64) -> HourlyBucket {
        if let Some(session) = self.stats.current_session.as_ref() {
            return hourly_bucket_for(session, 1);
        }
        if let Some(session) = self.stats.sessions.last() {
            return hourly_bucket_for(session, 1);
        }
        let now_secs = now_ms.div_euclid(1_000);
        let hour_epoch = now_secs - now_secs.rem_euclid(3_600);
        HourlyBucket {
            hour_epoch,
            ..HourlyBucket::default()
        }
    }

    /// Finish the session at `ended_at_ms`: sets `ended_at` / `duration_secs`
    /// and folds the session into `StatisticsState` (sessions list + hourly
    /// bucket). Returns `None` when already finished.
    pub fn finish(&mut self, ended_at_ms: i64) -> Option<SessionStats> {
        if self.finished {
            return None;
        }
        self.now_ms = ended_at_ms;
        let duration_secs = self.elapsed_secs(ended_at_ms);
        let ended_secs = ended_at_ms
            .div_euclid(1_000)
            .max(self.started_at_ms.div_euclid(1_000));
        let mut session = self.stats.current_session.take()?;
        session.ended_at = Some(ended_secs);
        session.duration_secs = duration_secs;
        self.stats.record_session(session.clone());
        self.finished = true;
        Some(session)
    }
}

fn normalize_stat_key(raw: &str, fallback: &str) -> String {
    let mut key = String::new();
    let mut pending_sep = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_sep && !key.is_empty() {
                key.push('_');
            }
            key.push(ch.to_ascii_lowercase());
            pending_sep = false;
        } else {
            pending_sep = true;
        }
    }
    if key.is_empty() {
        fallback.to_owned()
    } else {
        key
    }
}

fn hourly_bucket_for(session: &SessionStats, sessions: u32) -> HourlyBucket {
    let hour_epoch = session.started_at - session.started_at.rem_euclid(3_600);
    HourlyBucket {
        hour_epoch,
        honey: session.honey_collected,
        pollen: session.pollen_collected,
        tokens: session.tokens_collected,
        quests: session.quests_completed,
        planters: session.planters_harvested,
        bugs: session.bugs_killed,
        hops: session.server_hops,
        sessions,
    }
}

// ===========================================================================
// Report theme & preview
// ===========================================================================

/// Colour palette for a [`ReportTheme`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    /// Primary accent colour used for the Discord embed colour.
    pub accent: u32,
    /// Suggested background colour.
    pub background: u32,
    /// Suggested body text colour.
    pub text: u32,
    /// Positive metric colour.
    pub positive: u32,
    /// Warning metric colour.
    pub warning: u32,
}

/// Report themes (mirrors the `report_theme` setting).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReportTheme {
    #[default]
    Midnight,
    Amber,
    Forest,
    Slate,
}

impl ReportTheme {
    /// All themes in canonical order.
    pub const ALL: [ReportTheme; 4] = [
        ReportTheme::Midnight,
        ReportTheme::Amber,
        ReportTheme::Forest,
        ReportTheme::Slate,
    ];

    /// All themes.
    pub fn all() -> &'static [ReportTheme] {
        &Self::ALL
    }

    /// Stable key (`midnight`, `amber`, `forest`, `slate`).
    pub const fn key(self) -> &'static str {
        match self {
            ReportTheme::Midnight => "midnight",
            ReportTheme::Amber => "amber",
            ReportTheme::Forest => "forest",
            ReportTheme::Slate => "slate",
        }
    }

    /// Display name.
    pub const fn display_name(self) -> &'static str {
        match self {
            ReportTheme::Midnight => "Midnight",
            ReportTheme::Amber => "Amber",
            ReportTheme::Forest => "Forest",
            ReportTheme::Slate => "Slate",
        }
    }

    /// Parse a configuration string.
    pub fn from_key(raw: &str) -> Option<Self> {
        let key = raw.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|theme| theme.key() == key)
    }

    /// Theme palette.
    pub const fn palette(self) -> ThemePalette {
        match self {
            ReportTheme::Midnight => ThemePalette {
                accent: 0x5865F2,
                background: 0x0F172A,
                text: 0xE2E8F0,
                positive: 0x22C55E,
                warning: 0xF59E0B,
            },
            ReportTheme::Amber => ThemePalette {
                accent: 0xF59E0B,
                background: 0x1C1917,
                text: 0xFEF3C7,
                positive: 0x84CC16,
                warning: 0xEF4444,
            },
            ReportTheme::Forest => ThemePalette {
                accent: 0x22C55E,
                background: 0x0B1F17,
                text: 0xDCFCE7,
                positive: 0x4ADE80,
                warning: 0xFACC15,
            },
            ReportTheme::Slate => ThemePalette {
                accent: 0x64748B,
                background: 0x0F172A,
                text: 0xF1F5F9,
                positive: 0x38BDF8,
                warning: 0xFB923C,
            },
        }
    }
}

/// Format an integer with thousands separators (`1234567` → `1,234,567`).
pub fn format_count(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    let len = digits.len();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (len - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Format a duration in seconds as `1h 02m 03s` / `2m 03s` / `45s`.
pub fn format_duration(total_secs: u64) -> String {
    let hours = total_secs / 3_600;
    let minutes = (total_secs % 3_600) / 60;
    let seconds = total_secs % 60;
    if hours > 0 {
        format!("{hours}h {minutes:02}m {seconds:02}s")
    } else if minutes > 0 {
        format!("{minutes}m {seconds:02}s")
    } else {
        format!("{seconds}s")
    }
}

/// Format honey per hour.
pub fn format_rate(honey: u64, duration_secs: u64) -> String {
    if duration_secs == 0 {
        return "0/hr".to_owned();
    }
    let per_hour = (honey as f64 * 3_600.0 / duration_secs as f64).round() as u64;
    format!("{}/hr", format_count(per_hour))
}

/// Truncate to at most `max_chars` characters (never splitting a UTF-8 code
/// point), appending `…` when truncated.
pub fn truncate_chars(input: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = input.chars().count();
    if count <= max_chars {
        return input.to_owned();
    }
    let mut out: String = input.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn sanitize_component(raw: &str) -> (String, bool) {
    let redacted = redact_string_secrets(raw);
    let changed = redacted != raw;
    (truncate_chars(redacted.trim(), MAX_NAME_CHARS), changed)
}

/// Recursively scrub secret substrings from every string value in a JSON
/// document. Returns `true` when any string changed.
fn scrub_value_strings(value: &mut Value) -> bool {
    match value {
        Value::String(text) => {
            let cleaned = redact_string_secrets(text);
            if cleaned != *text {
                *text = cleaned;
                true
            } else {
                false
            }
        }
        Value::Array(items) => {
            let mut changed = false;
            for item in items {
                changed |= scrub_value_strings(item);
            }
            changed
        }
        Value::Object(map) => {
            let mut changed = false;
            for child in map.values_mut() {
                changed |= scrub_value_strings(child);
            }
            changed
        }
        _ => false,
    }
}

fn iso_timestamp(generated_at_ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(generated_at_ms)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_owned())
}

/// Local report preview: plain-text summary + Discord-compatible embed.
///
/// All strings are redacted with
/// `nectarpilot_core::presets::redact_string_secrets`; [`Self::redacted`] tells
/// whether any secret pattern was found and scrubbed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportPreview {
    /// Theme used to render the embed.
    pub theme: ReportTheme,
    /// Unix epoch milliseconds when the report was generated.
    pub generated_at_ms: i64,
    /// Embed title.
    pub title: String,
    /// Plain-text summary (already redacted).
    pub text: String,
    /// Discord embed object (already redacted).
    pub embed: Value,
    /// Whether any secret pattern was scrubbed while building the preview.
    pub redacted: bool,
}

impl ReportPreview {
    /// Build a report preview from raw session statistics. `hourly` and
    /// `nectar` are optional context fields.
    pub fn build(
        theme: ReportTheme,
        session: &SessionStats,
        hourly: Option<&HourlyBucket>,
        nectar: Option<&NectarSnapshot>,
        include_text_in_embed: bool,
        generated_at_ms: i64,
    ) -> Self {
        let (account, account_redacted) = sanitize_component(&session.account);
        let (preset, preset_redacted) = sanitize_component(&session.preset);
        let account = if account.is_empty() {
            "Unnamed".to_owned()
        } else {
            account
        };
        let preset = if preset.is_empty() {
            "Default".to_owned()
        } else {
            preset
        };
        let mut redacted = account_redacted || preset_redacted;

        let palette = theme.palette();
        let duration = format_duration(session.duration_secs);
        let honey = format_count(session.honey_collected);
        let rate = format_rate(session.honey_collected, session.duration_secs);
        let nectar_line = nectar.map(|snapshot| {
            let parts: Vec<String> = NECTAR_KINDS
                .iter()
                .map(|kind| {
                    let value = snapshot.get(kind).unwrap_or(0);
                    format!("{} {}", capitalize(kind), format_count(value))
                })
                .collect();
            parts.join(" · ")
        });

        let mut text_lines = vec![
            format!("NectarPilot Session Report ({})", theme.display_name()),
            format!("Account: {account} | Preset: {preset}"),
            format!("Duration: {duration}"),
            format!("Honey: {honey} (+{rate})"),
            format!(
                "Pollen: {} | Tokens: {}",
                format_count(session.pollen_collected),
                format_count(session.tokens_collected)
            ),
            format!(
                "Quests: {} | Planters: {} | Bugs: {} | Hops: {} | Deaths: {}",
                session.quests_completed,
                session.planters_harvested,
                session.bugs_killed,
                session.server_hops,
                session.deaths
            ),
        ];
        if let Some(line) = &nectar_line {
            text_lines.push(format!("Nectar: {line}"));
        }
        if let Some(bucket) = hourly {
            text_lines.push(format!(
                "This hour: {} honey | {} pollen | {} bugs",
                format_count(bucket.honey),
                format_count(bucket.pollen),
                bucket.bugs
            ));
        }
        let mut text = text_lines.join("\n");
        let scrubbed_text = redact_string_secrets(&text);
        if scrubbed_text != text {
            redacted = true;
            text = scrubbed_text;
        }
        text = truncate_chars(&text, DISCORD_DESCRIPTION_LIMIT);

        let mut fields: Vec<Value> = Vec::new();
        let mut push_field = |name: &str, value: String, inline: bool| {
            fields.push(json!({
                "name": truncate_chars(name, DISCORD_TITLE_LIMIT),
                "value": truncate_chars(&value, DISCORD_FIELD_VALUE_LIMIT),
                "inline": inline,
            }));
        };
        push_field("Honey", honey.clone(), true);
        push_field("Honey / hour", rate.clone(), true);
        push_field("Duration", duration.clone(), true);
        push_field("Pollen", format_count(session.pollen_collected), true);
        push_field("Tokens", format_count(session.tokens_collected), true);
        push_field("Quests", session.quests_completed.to_string(), true);
        push_field(
            "Planters harvested",
            session.planters_harvested.to_string(),
            true,
        );
        push_field("Bugs killed", session.bugs_killed.to_string(), true);
        push_field("Server hops", session.server_hops.to_string(), true);
        push_field("Deaths", session.deaths.to_string(), true);
        if let Some(line) = &nectar_line {
            push_field("Nectar", line.clone(), false);
        }
        if let Some(bucket) = hourly {
            push_field(
                "This hour",
                format!(
                    "{} honey · {} pollen · {} quests · {} planters · {} bugs · {} hops",
                    format_count(bucket.honey),
                    format_count(bucket.pollen),
                    bucket.quests,
                    bucket.planters,
                    bucket.bugs,
                    bucket.hops
                ),
                false,
            );
        }

        let mut embed = json!({
            "title": "NectarPilot Session Report",
            "color": palette.accent,
            "fields": fields,
            "footer": {
                "text": format!("NectarPilot local statistics • {}", theme.key())
            },
            "timestamp": iso_timestamp(generated_at_ms),
        });
        if include_text_in_embed {
            if let Some(object) = embed.as_object_mut() {
                object.insert(
                    "description".to_owned(),
                    Value::String(truncate_chars(&text, DISCORD_DESCRIPTION_LIMIT)),
                );
            }
        }
        if scrub_value_strings(&mut embed) {
            redacted = true;
        }

        Self {
            theme,
            generated_at_ms,
            title: "NectarPilot Session Report".to_owned(),
            text,
            embed,
            redacted,
        }
    }

    /// Build a preview from a [`SessionTracker`], using its current session,
    /// live hourly bucket preview, and latest nectar snapshot.
    pub fn from_tracker(
        tracker: &SessionTracker,
        theme: ReportTheme,
        include_text_in_embed: bool,
        now_ms: i64,
    ) -> Self {
        let mut session = tracker.current_session().cloned().unwrap_or_else(|| {
            let started = now_ms.div_euclid(1_000);
            SessionStats {
                started_at: started,
                ended_at: None,
                duration_secs: tracker.elapsed_secs(now_ms),
                ..SessionStats::default()
            }
        });
        if session.ended_at.is_none() {
            // Live session: derive duration so honey/hr and duration render
            // correctly before `finish` stamps it.
            session.duration_secs = tracker.elapsed_secs(now_ms);
        }
        let hourly = tracker.hourly_preview(now_ms);
        Self::build(
            theme,
            &session,
            Some(&hourly),
            tracker.latest_nectar(),
            include_text_in_embed,
            now_ms,
        )
    }

    /// Discord-compatible webhook payload `{ "embeds": [embed] }`, scrubbed
    /// again before returning.
    pub fn payload(&self) -> Value {
        let mut embed = self.embed.clone();
        scrub_value_strings(&mut embed);
        json!({ "embeds": [embed] })
    }

    /// Serialized [`Self::payload`].
    pub fn payload_json(&self) -> String {
        serde_json::to_string(&self.payload()).unwrap_or_else(|_| "{\"embeds\":[]}".to_owned())
    }
}

fn capitalize(raw: &str) -> String {
    let mut chars = raw.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

// ===========================================================================
// Opt-in webhook delivery
// ===========================================================================

/// Destination a [`WebhookTransport`] may post to. Never contains the webhook
/// token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedWebhook {
    /// Discord host (e.g. `discord.com`, `ptb.discord.com`).
    pub host: String,
    /// Numeric webhook id from the URL path.
    pub webhook_id: String,
}

/// Errors from webhook URL validation and delivery.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WebhookError {
    /// Empty URL.
    #[error("webhook URL must not be empty")]
    EmptyUrl,
    /// Plain `http://` URLs are refused.
    #[error("webhook URL must use https (http is not allowed)")]
    InsecureScheme,
    /// Any other scheme (or missing scheme).
    #[error("unsupported webhook URL scheme: {0}")]
    UnsupportedScheme(String),
    /// Structurally invalid URL.
    #[error("invalid webhook URL: {0}")]
    InvalidUrl(String),
    /// Host is not a Discord host.
    #[error("webhook host is not a Discord host: {0}")]
    NotDiscordHost(String),
    /// Path is not `/api/webhooks/<id>/<token>` or `/api/v<N>/webhooks/<id>/<token>`.
    #[error("webhook URL path is not a Discord webhook path")]
    InvalidPath,
    /// Deliveries are disabled.
    #[error("webhook deliveries are disabled")]
    Disabled,
    /// The transport failed (message is redacted).
    #[error("webhook transport failed: {0}")]
    Transport(String),
}

/// Validate a Discord webhook URL:
///
/// * Must be `https://` (plain `http://` and all other schemes are refused).
/// * Host must be `discord.com`, `discordapp.com`, or a subdomain under one of
///   those domains (for example `ptb.discord.com` / `canary.discord.com`).
/// * No userinfo (`user@host`) and no non-standard port.
/// * Path must be `/api/webhooks/<numeric id>/<token>` or
///   `/api/v<N>/webhooks/<numeric id>/<token>`.
///
/// The returned [`ValidatedWebhook`] deliberately omits the token.
pub fn validate_webhook_url(raw: &str) -> Result<ValidatedWebhook, WebhookError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(WebhookError::EmptyUrl);
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(WebhookError::InvalidUrl(
            "URL must not contain whitespace".to_owned(),
        ));
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err(WebhookError::UnsupportedScheme("none".to_owned()));
    };
    let scheme_lower = scheme.to_ascii_lowercase();
    if scheme_lower == "http" {
        return Err(WebhookError::InsecureScheme);
    }
    if scheme_lower != "https" {
        return Err(WebhookError::UnsupportedScheme(scheme_lower));
    }
    // Strip fragment and query.
    let without_fragment = rest.split('#').next().unwrap_or(rest);
    let without_query = without_fragment
        .split('?')
        .next()
        .unwrap_or(without_fragment);
    let (authority, path) = match without_query.find('/') {
        Some(index) => (&without_query[..index], &without_query[index..]),
        None => (without_query, ""),
    };
    if authority.is_empty() {
        return Err(WebhookError::InvalidUrl("missing host".to_owned()));
    }
    if authority.contains('@') {
        return Err(WebhookError::InvalidUrl(
            "userinfo is not allowed in webhook URLs".to_owned(),
        ));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    if let Some(port) = port {
        if port != "443" {
            return Err(WebhookError::InvalidUrl(
                "only the default https port is allowed".to_owned(),
            ));
        }
    }
    let host_lower = host.to_ascii_lowercase();
    if !is_discord_host(&host_lower) {
        return Err(WebhookError::NotDiscordHost(host_lower));
    }
    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let (id, token) = match segments.as_slice() {
        ["api", "webhooks", id, token] => (*id, *token),
        ["api", version, "webhooks", id, token] if is_api_version(version) => (*id, *token),
        _ => return Err(WebhookError::InvalidPath),
    };
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
        return Err(WebhookError::InvalidPath);
    }
    if token.len() < 8
        || !token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err(WebhookError::InvalidPath);
    }
    Ok(ValidatedWebhook {
        host: host_lower,
        webhook_id: id.to_owned(),
    })
}

fn is_discord_host(host: &str) -> bool {
    host == "discord.com"
        || host == "discordapp.com"
        || host.ends_with(".discord.com")
        || host.ends_with(".discordapp.com")
}

fn is_api_version(segment: &str) -> bool {
    let Some(rest) = segment.strip_prefix('v') else {
        return false;
    };
    !rest.is_empty() && rest.len() <= 3 && rest.chars().all(|c| c.is_ascii_digit())
}

/// Transport abstraction for webhook delivery. This crate never performs
/// network I/O itself: a caller must explicitly opt in by enabling the webhook
/// and providing a transport implementation.
pub trait WebhookTransport {
    /// POST `payload` as JSON to `webhook_url`.
    fn post_json(&self, webhook_url: &str, payload: &Value) -> Result<(), WebhookError>;
}

/// Result of attempting to deliver a report.
#[derive(Debug, Clone, PartialEq)]
pub enum WebhookDelivery {
    /// No network call was made; `payload` is the preview that would be sent.
    DryRun {
        payload: Value,
        reason: &'static str,
    },
    /// The transport accepted the payload.
    Sent { payload: Value },
}

impl WebhookDelivery {
    /// Payload associated with the delivery (dry-run or sent).
    pub fn payload(&self) -> &Value {
        match self {
            WebhookDelivery::DryRun { payload, .. } | WebhookDelivery::Sent { payload } => payload,
        }
    }

    /// Whether a transport actually sent the payload.
    pub fn was_sent(&self) -> bool {
        matches!(self, WebhookDelivery::Sent { .. })
    }
}

/// Opt-in Discord webhook configuration. **Disabled by default.**
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebhookConfig {
    /// Master opt-in flag (`false` by default).
    pub enabled: bool,
    /// Discord webhook URL (secret; redacted in `Debug` output and reports).
    pub webhook_url: String,
    /// Include the plain-text summary inside the embed description.
    pub include_text_in_hourly_embed: bool,
}

impl Default for WebhookConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            webhook_url: String::new(),
            include_text_in_hourly_embed: true,
        }
    }
}

impl fmt::Debug for WebhookConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WebhookConfig")
            .field("enabled", &self.enabled)
            .field("webhook_url", &self.redacted_url())
            .field(
                "include_text_in_hourly_embed",
                &self.include_text_in_hourly_embed,
            )
            .finish()
    }
}

impl WebhookConfig {
    /// Create a disabled config with the given URL (still opt-in).
    pub fn new(webhook_url: impl Into<String>) -> Self {
        Self {
            enabled: false,
            webhook_url: webhook_url.into(),
            include_text_in_hourly_embed: true,
        }
    }

    /// Enable or disable delivery.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// The webhook URL with every secret pattern scrubbed — safe to log.
    pub fn redacted_url(&self) -> String {
        let redacted = redact_string_secrets(self.webhook_url.trim());
        if redacted.trim().is_empty() {
            String::new()
        } else {
            redacted
        }
    }

    /// Validate the configured URL (independent of the `enabled` flag).
    pub fn validate(&self) -> Result<ValidatedWebhook, WebhookError> {
        validate_webhook_url(&self.webhook_url)
    }

    /// Prepare the scrubbed payload for `preview`.
    pub fn build_payload(preview: &ReportPreview) -> Value {
        let mut payload = preview.payload();
        scrub_value_strings(&mut payload);
        payload
    }

    /// Attempt to send `preview`.
    ///
    /// * When `enabled` is `false` (the default) a [`WebhookDelivery::DryRun`]
    ///   is returned and `transport` is **never called**.
    /// * When enabled but `transport` is `None`, a dry-run payload is returned.
    /// * When enabled with a transport, the URL is validated first, the
    ///   payload is scrubbed again, and the transport is invoked. Transport
    ///   error messages are redacted before being returned.
    pub fn send(
        &self,
        preview: &ReportPreview,
        transport: Option<&dyn WebhookTransport>,
    ) -> Result<WebhookDelivery, WebhookError> {
        let payload = Self::build_payload(preview);
        if !self.enabled {
            return Ok(WebhookDelivery::DryRun {
                payload,
                reason: "webhook disabled",
            });
        }
        let validated = self.validate()?;
        let Some(transport) = transport else {
            return Ok(WebhookDelivery::DryRun {
                payload,
                reason: "no transport provided",
            });
        };
        transport
            .post_json(self.webhook_url.trim(), &payload)
            .map_err(|error| match error {
                WebhookError::Transport(message) => {
                    WebhookError::Transport(redact_string_secrets(&message))
                }
                other => other,
            })?;
        tracing::debug!(
            host = %validated.host,
            webhook_id = %validated.webhook_id,
            "report webhook delivered"
        );
        Ok(WebhookDelivery::Sent { payload })
    }

    /// Render a report preview from session data using this config's
    /// `include_text_in_hourly_embed` flag and attempt delivery.
    #[allow(clippy::too_many_arguments)]
    pub fn deliver_report(
        &self,
        theme: ReportTheme,
        session: &SessionStats,
        hourly: Option<&HourlyBucket>,
        nectar: Option<&NectarSnapshot>,
        generated_at_ms: i64,
        transport: Option<&dyn WebhookTransport>,
    ) -> Result<WebhookDelivery, WebhookError> {
        let preview = ReportPreview::build(
            theme,
            session,
            hourly,
            nectar,
            self.include_text_in_hourly_embed,
            generated_at_ms,
        );
        self.send(&preview, transport)
    }
}

/// A [`WebhookTransport`] that records deliveries in memory instead of making
/// network calls. Useful for UI previews and tests.
#[derive(Debug, Default)]
pub struct RecordingWebhookTransport {
    delivered: std::cell::RefCell<Vec<(String, Value)>>,
    fail_with: Option<String>,
}

impl RecordingWebhookTransport {
    /// Empty recording transport.
    pub fn new() -> Self {
        Self::default()
    }

    /// A transport that fails every delivery with `message`.
    pub fn failing(message: impl Into<String>) -> Self {
        Self {
            delivered: std::cell::RefCell::new(Vec::new()),
            fail_with: Some(message.into()),
        }
    }

    /// Deliveries recorded so far.
    pub fn deliveries(&self) -> Vec<(String, Value)> {
        self.delivered.borrow().clone()
    }

    /// Number of delivery attempts.
    pub fn count(&self) -> usize {
        self.delivered.borrow().len()
    }
}

impl WebhookTransport for RecordingWebhookTransport {
    fn post_json(&self, webhook_url: &str, payload: &Value) -> Result<(), WebhookError> {
        if let Some(message) = &self.fail_with {
            return Err(WebhookError::Transport(message.clone()));
        }
        self.delivered
            .borrow_mut()
            .push((webhook_url.to_owned(), payload.clone()));
        Ok(())
    }
}

/// Convenience: redact an arbitrary diagnostic string before logging.
pub fn redact_for_log(input: &str) -> String {
    redact_string_secrets(input)
}

/// The placeholder used for redacted values (re-exported for tests/UI).
pub fn redacted_placeholder() -> &'static str {
    REDACTED
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;
    use std::cell::RefCell;

    const T0_MS: i64 = 1_700_000_000_000; // 2023-11-14T22:13:20Z
    const EXPLICIT_WEBHOOK: &str = "https://discord.com/api/webhooks/123456789/abcdefTOKENvalue";
    const OTHER_WEBHOOK: &str = "https://discordapp.com/api/webhooks/987654321/zyxwvutSECRET";

    fn sample_session() -> SessionStats {
        SessionStats {
            started_at: 1_700_000_000,
            ended_at: Some(1_700_003_600),
            duration_secs: 3_600,
            account: "Main".into(),
            preset: "Default".into(),
            honey_collected: 1_234_567,
            pollen_collected: 50_000_000,
            tokens_collected: 420,
            quests_completed: 7,
            planters_harvested: 12,
            bugs_killed: 34,
            deaths: 2,
            server_hops: 3,
            red_backpack: false,
        }
    }

    // ----- SessionTracker -------------------------------------------------

    #[test]
    fn session_tracker_records_counters_and_honey_per_hour() {
        let mut tracker = SessionTracker::new("Main", "Default", T0_MS);
        assert!(!tracker.is_finished());
        let session = tracker.current_session().unwrap();
        assert_eq!(session.account, "Main");
        assert_eq!(session.preset, "Default");
        assert_eq!(session.started_at, 1_700_000_000);
        assert_eq!(session.ended_at, None);
        assert_eq!(tracker.honey_per_hour(T0_MS), 0.0);
        assert_eq!(tracker.elapsed_secs(T0_MS + 500), 0);

        tracker.record_honey_gain(300, T0_MS + 1_000);
        tracker.record_pollen(1_000, T0_MS + 1_000);
        tracker.record_tokens(15, T0_MS + 1_000);
        tracker.record_quest_completed(T0_MS + 2_000);
        tracker.record_death(T0_MS + 2_000);
        tracker.record_planter_harvest(T0_MS + 3_000);
        tracker.set_red_backpack(true, T0_MS + 3_000);
        tracker.record_honey_gain(300, T0_MS + 3_600_000);

        let session = tracker.current_session().unwrap();
        assert_eq!(session.honey_collected, 600);
        assert_eq!(session.pollen_collected, 1_000);
        assert_eq!(session.tokens_collected, 15);
        assert_eq!(session.quests_completed, 1);
        assert_eq!(session.planters_harvested, 1);
        assert_eq!(session.deaths, 1);
        assert!(session.red_backpack);
        assert_eq!(tracker.elapsed_secs(T0_MS + 1_800_000), 1_800);
        // 600 honey over half an hour → 1200/hr.
        let rate = tracker.honey_per_hour(T0_MS + 1_800_000);
        assert!((rate - 1_200.0).abs() < 1e-6);
        assert!((tracker.honey_per_hour(T0_MS + 3_600_000) - 600.0).abs() < 1e-6);
    }

    #[test]
    fn observe_honey_total_tracks_baseline_increases_and_reset() {
        let mut tracker = SessionTracker::new("Main", "Default", T0_MS);
        // First observation is the baseline, not a gain.
        assert_eq!(tracker.observe_honey_total(10_000, T0_MS), 0);
        assert_eq!(tracker.current_session().unwrap().honey_collected, 0);
        // Increase counts as gained.
        assert_eq!(tracker.observe_honey_total(10_750, T0_MS + 1_000), 750);
        assert_eq!(tracker.observe_honey_total(11_000, T0_MS + 2_000), 250);
        assert_eq!(tracker.current_session().unwrap().honey_collected, 1_000);
        // Same value: no gain.
        assert_eq!(tracker.observe_honey_total(11_000, T0_MS + 3_000), 0);
        // Counter reset (e.g. new server): new total is treated as gained.
        assert_eq!(tracker.observe_honey_total(400, T0_MS + 4_000), 400);
        assert_eq!(tracker.current_session().unwrap().honey_collected, 1_400);
        assert_eq!(tracker.observe_honey_total(900, T0_MS + 5_000), 500);
        assert_eq!(tracker.current_session().unwrap().honey_collected, 1_900);
    }

    #[test]
    fn session_tracker_records_bugs_hops_and_nectar_snapshots() {
        let mut tracker = SessionTracker::new("Main", "Default", T0_MS);
        tracker.record_bug_kill("Ladybug", T0_MS + 1_000);
        tracker.record_bug_kill("Ladybug", T0_MS + 2_000);
        tracker.record_bug_kill_detailed("Werewolf", true, 42, T0_MS + 3_000);
        assert_eq!(tracker.current_session().unwrap().bugs_killed, 3);
        let ladybug = tracker.stats().bug_kills.get("ladybug").unwrap();
        assert_eq!(ladybug.kills, 2);
        assert_eq!(ladybug.bug, "Ladybug");
        assert_eq!(ladybug.loot_collected, 0);
        let werewolf = tracker.stats().bug_kills.get("werewolf").unwrap();
        assert_eq!(werewolf.kills, 1);
        assert_eq!(werewolf.loot_collected, 1);
        assert_eq!(werewolf.total_time_secs, 42);

        tracker.record_hop("Server full", 5, true, T0_MS + 4_000);
        tracker.record_hop("server full", 7, false, T0_MS + 5_000);
        tracker.record_hop("", 0, false, T0_MS + 6_000);
        assert_eq!(tracker.current_session().unwrap().server_hops, 3);
        let hop = tracker.stats().hops.get("server_full").unwrap();
        assert_eq!(hop.hops, 2);
        assert_eq!(hop.failures, 1);
        assert_eq!(hop.total_wait_secs, 12);
        assert_eq!(hop.reason, "Server full");
        let unknown = tracker.stats().hops.get("unknown").unwrap();
        assert_eq!(unknown.hops, 1);
        assert_eq!(unknown.failures, 0);

        assert!(tracker.latest_nectar().is_none());
        let first = NectarSnapshot::new(10, 20, 30, 40, 50, T0_MS + 10_000);
        assert_eq!(first.total(), 150);
        assert_eq!(first.get("Comforting"), Some(10));
        assert_eq!(first.get("unknown"), None);
        tracker.record_nectar_snapshot(first);
        assert_eq!(tracker.latest_nectar(), Some(&first));
        for index in 0..(MAX_NECTAR_HISTORY + 5) {
            tracker.record_nectar_snapshot(NectarSnapshot::new(
                index as u64,
                1,
                2,
                3,
                4,
                T0_MS + 20_000 + index as i64,
            ));
        }
        // History is capped and keeps the newest snapshots.
        assert_eq!(tracker.nectar_history().len(), MAX_NECTAR_HISTORY);
        assert_eq!(
            tracker.nectar_history().last().unwrap().comforting,
            MAX_NECTAR_HISTORY as u64 + 4
        );
        assert_eq!(tracker.nectar_history()[0].comforting, 5);
    }

    #[test]
    fn finish_folds_session_into_statistics_and_hourly_bucket_once() {
        let mut tracker = SessionTracker::new("Main", "Preset A", T0_MS);
        tracker.record_honey_gain(3_600, T0_MS + 1_000);
        tracker.record_pollen(5_000, T0_MS + 1_000);
        tracker.record_tokens(9, T0_MS + 1_000);
        tracker.record_quest_completed(T0_MS + 2_000);
        tracker.record_planter_harvest(T0_MS + 2_000);
        tracker.record_bug_kill("Mantis", T0_MS + 2_000);
        tracker.record_hop("ServerFull", 10, true, T0_MS + 2_000);

        // Live preview before finishing.
        let preview = tracker.hourly_preview(T0_MS + 1_800_000);
        let hour_epoch = 1_700_000_000 - 1_700_000_000_i64.rem_euclid(3_600);
        assert_eq!(preview.hour_epoch, hour_epoch);
        assert_eq!(preview.honey, 3_600);
        assert_eq!(preview.pollen, 5_000);
        assert_eq!(preview.tokens, 9);
        assert_eq!(preview.quests, 1);
        assert_eq!(preview.planters, 1);
        assert_eq!(preview.bugs, 1);
        assert_eq!(preview.hops, 1);
        // Nothing folded into statistics.hourly yet.
        assert!(tracker.stats().hourly.is_empty());
        assert!(tracker.stats().sessions.is_empty());

        // Finish after 30 minutes.
        let finished = tracker.finish(T0_MS + 1_800_000).unwrap();
        assert_eq!(finished.duration_secs, 1_800);
        assert_eq!(finished.ended_at, Some(1_700_001_800));
        assert_eq!(finished.honey_collected, 3_600);
        assert_eq!(finished.account, "Main");
        assert!(tracker.is_finished());
        // No running session remains; `current_session` falls back to the
        // finished session for reporting purposes.
        assert!(tracker.stats().current_session.is_none());
        assert_eq!(tracker.current_session().unwrap().honey_collected, 3_600);
        assert_eq!(tracker.stats().sessions.len(), 1);
        let bucket = tracker.stats().hourly.get(&hour_epoch).unwrap();
        assert_eq!(bucket.honey, 3_600);
        assert_eq!(bucket.pollen, 5_000);
        assert_eq!(bucket.tokens, 9);
        assert_eq!(bucket.quests, 1);
        assert_eq!(bucket.planters, 1);
        assert_eq!(bucket.bugs, 1);
        assert_eq!(bucket.hops, 1);
        assert_eq!(bucket.sessions, 1);
        // The post-finish hourly preview is built from the finished session.
        let post_finish = tracker.hourly_preview(T0_MS + 1_800_000);
        assert_eq!(post_finish.hour_epoch, hour_epoch);
        assert_eq!(post_finish.honey, 3_600);
        assert_eq!(post_finish.bugs, 1);
        // Frozen elapsed time and honey/hr.
        assert_eq!(tracker.elapsed_secs(T0_MS + 9_000_000), 1_800);
        assert!((tracker.honey_per_hour(T0_MS + 9_000_000) - 7_200.0).abs() < 1e-6);

        // Second finish is a no-op; finished tracker ignores further records.
        assert!(tracker.finish(T0_MS + 2_000_000).is_none());
        tracker.record_honey_gain(999, T0_MS + 2_000_000);
        tracker.record_bug_kill("Spider", T0_MS + 2_000_000);
        tracker.record_hop("x", 1, true, T0_MS + 2_000_000);
        assert_eq!(tracker.stats().sessions.len(), 1);
        assert_eq!(tracker.stats().sessions[0].honey_collected, 3_600);
        assert_eq!(tracker.stats().bug_kills.len(), 1);
        assert_eq!(tracker.stats().hops.len(), 1);
        // The resulting statistics state is valid.
        tracker.stats().validate().unwrap();
    }

    #[test]
    fn from_statistics_resumes_active_session_or_starts_new_one() {
        // Resume: stats already has a current session.
        let mut stats = StatisticsState::default();
        stats.current_session = Some(SessionStats {
            started_at: 1_700_000_000,
            account: "Alt".into(),
            preset: "Blue".into(),
            honey_collected: 500,
            ..SessionStats::default()
        });
        let mut resumed =
            SessionTracker::from_statistics(stats, "Ignored", "Ignored", T0_MS + 60_000);
        assert!(!resumed.is_finished());
        assert_eq!(resumed.current_session().unwrap().account, "Alt");
        assert_eq!(resumed.current_session().unwrap().honey_collected, 500);
        assert_eq!(resumed.elapsed_secs(T0_MS + 60_000), 60);
        resumed.record_honey_gain(100, T0_MS + 60_000);
        let done = resumed.finish(T0_MS + 120_000).unwrap();
        assert_eq!(done.honey_collected, 600);
        assert_eq!(done.duration_secs, 120);
        assert_eq!(resumed.stats().sessions.len(), 1);

        // No current session: a fresh one starts at now_ms.
        let empty = StatisticsState::default();
        let fresh = SessionTracker::from_statistics(empty, "Main", "Default", T0_MS);
        assert_eq!(fresh.current_session().unwrap().account, "Main");
        assert_eq!(fresh.current_session().unwrap().started_at, 1_700_000_000);
        assert_eq!(fresh.elapsed_secs(T0_MS + 5_000), 5);
    }

    // ----- Themes & formatting -------------------------------------------

    #[test]
    fn themes_round_trip_and_have_distinct_palettes() {
        for theme in ReportTheme::ALL {
            assert_eq!(ReportTheme::from_key(theme.key()), Some(theme));
            assert_eq!(
                ReportTheme::from_key(&theme.display_name().to_uppercase()),
                Some(theme)
            );
            assert!(!theme.display_name().is_empty());
            let palette = theme.palette();
            assert!(palette.accent > 0);
            assert_ne!(palette.accent, palette.background);
            assert_ne!(palette.text, palette.background);
            let json = serde_json::to_string(&theme).unwrap();
            let parsed: ReportTheme = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, theme);
        }
        assert_eq!(ReportTheme::from_key("neon"), None);
        assert_eq!(ReportTheme::default(), ReportTheme::Midnight);
        let accents: std::collections::BTreeSet<u32> = ReportTheme::ALL
            .iter()
            .map(|theme| theme.palette().accent)
            .collect();
        assert_eq!(accents.len(), 4);
    }

    #[test]
    fn formatting_helpers() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1_000), "1,000");
        assert_eq!(format_count(1_234_567), "1,234,567");
        assert_eq!(format_count(1_000_000_000), "1,000,000,000");

        assert_eq!(format_duration(0), "0s");
        assert_eq!(format_duration(45), "45s");
        assert_eq!(format_duration(125), "2m 05s");
        assert_eq!(format_duration(3_600), "1h 00m 00s");
        assert_eq!(format_duration(3_723), "1h 02m 03s");

        assert_eq!(format_rate(0, 0), "0/hr");
        assert_eq!(format_rate(1_800, 3_600), "1,800/hr");
        assert_eq!(format_rate(1_800, 0), "0/hr");
        assert_eq!(format_rate(500, 1_800), "1,000/hr");

        assert_eq!(truncate_chars("hello", 10), "hello");
        assert_eq!(truncate_chars("hello", 5), "hello");
        assert_eq!(truncate_chars("hello world", 6), "hello…");
        assert_eq!(truncate_chars("hello", 0), "");
        // Never splits multi-byte characters.
        assert_eq!(truncate_chars("héllo wörld", 7), "héllo …");
        assert_eq!(truncate_chars("日本語テスト", 4), "日本語…");
    }

    // ----- ReportPreview --------------------------------------------------

    #[test]
    fn preview_renders_text_and_embed_with_and_without_description() {
        let session = sample_session();
        let hourly = HourlyBucket {
            hour_epoch: 1_699_999_200,
            honey: 1_000_000,
            pollen: 40_000_000,
            tokens: 300,
            quests: 5,
            planters: 9,
            bugs: 20,
            hops: 2,
            sessions: 1,
        };
        let nectar = NectarSnapshot::new(120, 80, 60, 40, 20, T0_MS);
        let preview = ReportPreview::build(
            ReportTheme::Amber,
            &session,
            Some(&hourly),
            Some(&nectar),
            true,
            T0_MS,
        );
        assert_eq!(preview.theme, ReportTheme::Amber);
        assert_eq!(preview.generated_at_ms, T0_MS);
        assert_eq!(preview.title, "NectarPilot Session Report");
        assert!(!preview.redacted);
        assert!(preview.text.contains("NectarPilot Session Report (Amber)"));
        assert!(preview.text.contains("Account: Main | Preset: Default"));
        assert!(preview.text.contains("Duration: 1h 00m 00s"));
        assert!(preview.text.contains("Honey: 1,234,567 (+1,234,567/hr)"));
        assert!(preview.text.contains("Pollen: 50,000,000 | Tokens: 420"));
        assert!(preview
            .text
            .contains("Quests: 7 | Planters: 12 | Bugs: 34 | Hops: 3 | Deaths: 2"));
        assert!(preview.text.contains("Nectar: Comforting 120 · Motivating 80 · Refreshing 60 · Satisfying 40 · Invigorating 20"));
        assert!(preview
            .text
            .contains("This hour: 1,000,000 honey | 40,000,000 pollen | 20 bugs"));

        assert_eq!(preview.embed["title"], "NectarPilot Session Report");
        assert_eq!(preview.embed["color"], ReportTheme::Amber.palette().accent);
        assert_eq!(preview.embed["timestamp"], "2023-11-14T22:13:20Z");
        assert_eq!(
            preview.embed["footer"]["text"],
            "NectarPilot local statistics • amber"
        );
        assert_eq!(
            preview.embed["description"],
            serde_json::Value::String(preview.text.clone())
        );
        let fields = preview.embed["fields"].as_array().unwrap();
        let field = |name: &str| -> &Value {
            fields
                .iter()
                .find(|field| field["name"] == name)
                .unwrap_or_else(|| panic!("missing field {name}"))
        };
        assert_eq!(field("Honey")["value"], "1,234,567");
        assert_eq!(field("Honey / hour")["value"], "1,234,567/hr");
        assert_eq!(field("Duration")["value"], "1h 00m 00s");
        assert_eq!(field("Pollen")["value"], "50,000,000");
        assert_eq!(field("Tokens")["value"], "420");
        assert_eq!(field("Quests")["value"], "7");
        assert_eq!(field("Planters harvested")["value"], "12");
        assert_eq!(field("Bugs killed")["value"], "34");
        assert_eq!(field("Server hops")["value"], "3");
        assert_eq!(field("Deaths")["value"], "2");
        assert_eq!(field("Nectar")["inline"], false);
        assert!(!field("This hour")["value"]
            .as_str()
            .unwrap()
            .contains("300 tokens"));
        assert_eq!(field("Honey")["inline"], true);

        // Payload shape is Discord-compatible.
        let payload = preview.payload();
        let embeds = payload["embeds"].as_array().unwrap();
        assert_eq!(embeds.len(), 1);
        assert_eq!(embeds[0], preview.embed);
        let json = preview.payload_json();
        let parsed: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, payload);

        // Without include_text_in_embed the description is omitted.
        let compact = ReportPreview::build(ReportTheme::Forest, &session, None, None, false, T0_MS);
        assert!(compact.embed.get("description").is_none());
        assert!(!compact.text.contains("This hour:"));
        assert!(!compact.text.contains("Nectar:"));
        let fields = compact.embed["fields"].as_array().unwrap();
        assert!(!fields.iter().any(|field| field["name"] == "Nectar"));
        assert!(!fields.iter().any(|field| field["name"] == "This hour"));
        assert_eq!(compact.theme, ReportTheme::Forest);

        // Preview round-trips through JSON.
        let serialized = serde_json::to_string(&preview).unwrap();
        let round: ReportPreview = serde_json::from_str(&serialized).unwrap();
        assert_eq!(round, preview);
    }

    #[test]
    fn preview_redacts_secrets_from_names_text_and_embed() {
        let mut session = sample_session();
        session.account = format!("Main {EXPLICIT_WEBHOOK}");
        session.preset =
            "Bearer superSecretToken123 https://www.roblox.com/games/1?privateServerLinkCode=TOPSECRET"
                .to_owned();
        let preview =
            ReportPreview::build(ReportTheme::Midnight, &session, None, None, true, T0_MS);
        assert!(preview.redacted);
        let payload_json = preview.payload_json();
        for haystack in [&preview.text, &payload_json, &preview.embed.to_string()] {
            assert!(
                !haystack.contains("abcdefTOKENvalue"),
                "webhook token leaked: {haystack}"
            );
            assert!(
                !haystack.contains("123456789/abcdef"),
                "webhook id/token leaked"
            );
            assert!(
                !haystack.contains("superSecretToken123"),
                "bearer token leaked: {haystack}"
            );
            assert!(
                !haystack.contains("TOPSECRET"),
                "private server code leaked: {haystack}"
            );
            assert!(
                !haystack.contains("discord.com/api/webhooks"),
                "webhook URL leaked"
            );
            assert!(
                haystack.contains(REDACTED),
                "expected redaction placeholder: {haystack}"
            );
        }
        // The sanitized pieces are present and the report still renders.
        assert!(preview.text.contains("Account: Main"));
        assert!(preview.text.contains("Hops: 3"));
        let description = preview.embed["description"].as_str().unwrap();
        assert!(description.contains(REDACTED));
        // The title and footer are untouched.
        assert_eq!(preview.embed["title"], "NectarPilot Session Report");
        assert_eq!(
            preview.embed["footer"]["text"],
            "NectarPilot local statistics • midnight"
        );

        // A rollback / cookie style secret in the account name is scrubbed too.
        let mut cookie_session = sample_session();
        cookie_session.account = "Cookie: .ROBLOSECURITY=evil-cookie-value; path=/".into();
        let preview =
            ReportPreview::build(ReportTheme::Slate, &cookie_session, None, None, true, T0_MS);
        assert!(preview.redacted);
        assert!(!preview.payload_json().contains("evil-cookie-value"));
        assert!(preview.text.contains(".ROBLOSECURITY=[REDACTED]"));
    }

    #[test]
    fn preview_from_tracker_uses_live_session_hourly_and_nectar() {
        let mut tracker = SessionTracker::new("Main", "Default", T0_MS);
        tracker.record_honey_gain(7_200, T0_MS + 1_000);
        tracker.record_bug_kill("Ladybug", T0_MS + 1_000);
        tracker.record_nectar_snapshot(NectarSnapshot::new(5, 4, 3, 2, 1, T0_MS + 2_000));
        let preview =
            ReportPreview::from_tracker(&tracker, ReportTheme::Forest, true, T0_MS + 1_800_000);
        assert_eq!(preview.theme, ReportTheme::Forest);
        assert_eq!(preview.generated_at_ms, T0_MS + 1_800_000);
        assert!(preview.text.contains("Honey: 7,200 (+14,400/hr)"));
        assert!(preview.text.contains("Bugs: 1"));
        assert!(preview.text.contains("This hour: 7,200 honey"));
        let fields = preview.embed["fields"].as_array().unwrap();
        let nectar_field = fields.iter().find(|f| f["name"] == "Nectar").unwrap();
        assert_eq!(
            nectar_field["value"],
            "Comforting 5 · Motivating 4 · Refreshing 3 · Satisfying 2 · Invigorating 1"
        );
        assert!(!preview.redacted);
    }

    #[test]
    fn preview_truncates_long_components_and_fields() {
        let mut session = sample_session();
        session.account = "A".repeat(500);
        session.preset = "P".repeat(500);
        let preview =
            ReportPreview::build(ReportTheme::Midnight, &session, None, None, true, T0_MS);
        // Components are truncated to MAX_NAME_CHARS including the ellipsis.
        let account_line = preview
            .text
            .lines()
            .find(|line| line.starts_with("Account: "))
            .unwrap();
        assert!(account_line.chars().count() < 200);
        assert!(preview.text.contains('…'));
        assert!(!preview.redacted); // truncation alone is not redaction
        let fields = preview.embed["fields"].as_array().unwrap();
        for field in fields {
            assert!(field["name"].as_str().unwrap().chars().count() <= DISCORD_TITLE_LIMIT);
            assert!(field["value"].as_str().unwrap().chars().count() <= DISCORD_FIELD_VALUE_LIMIT);
        }
        assert!(
            preview.embed["description"]
                .as_str()
                .unwrap()
                .chars()
                .count()
                <= DISCORD_DESCRIPTION_LIMIT
        );
    }

    // ----- WebhookConfig --------------------------------------------------

    #[test]
    fn webhook_config_is_disabled_by_default_and_debug_redacts_url() {
        let config = WebhookConfig::default();
        assert!(!config.enabled);
        assert_eq!(config.webhook_url, "");
        assert!(config.include_text_in_hourly_embed);
        let parsed: WebhookConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, config);

        let secret_config = WebhookConfig::new(EXPLICIT_WEBHOOK);
        assert!(!secret_config.enabled);
        let debug = format!("{secret_config:?}");
        assert!(debug.contains("enabled: false"));
        assert!(
            !debug.contains("abcdefTOKENvalue"),
            "debug output leaked token: {debug}"
        );
        assert!(
            !debug.contains("123456789"),
            "debug output leaked webhook id: {debug}"
        );
        assert!(debug.contains(REDACTED));
        assert_eq!(secret_config.redacted_url(), REDACTED);
        assert_eq!(WebhookConfig::default().redacted_url(), "");
        // Config persistence round-trips the raw URL (it is stored, not logged).
        let json = serde_json::to_string(&secret_config).unwrap();
        let round: WebhookConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(round, secret_config);
        // Secrets in arbitrary diagnostic strings are redacted too.
        let line = format!("posting to {OTHER_WEBHOOK} with Bearer tok123secret");
        let redacted = redact_for_log(&line);
        assert!(!redacted.contains("zyxwvutSECRET"));
        assert!(!redacted.contains("tok123secret"));
        assert_eq!(redacted_placeholder(), "[REDACTED]");
    }

    #[test]
    fn webhook_url_validation_accepts_only_https_discord_webhooks() {
        // Valid variants.
        let valid = [
            "https://discord.com/api/webhooks/123456789/abcdefTOKENvalue",
            "https://discordapp.com/api/webhooks/987654321/zyxwvutSECRET",
            "https://ptb.discord.com/api/webhooks/123/abcdEFGH1234",
            "https://canary.discord.com/api/webhooks/123/abcdEFGH1234?wait=true",
            "https://discord.com/api/v10/webhooks/123/abcdEFGH1234",
            "https://discord.com/api/v9/webhooks/123/abcdEFGH1234",
            "HTTPS://DISCORD.COM/api/webhooks/123/abcdEFGH1234",
            "https://discord.com:443/api/webhooks/123/abcdEFGH1234",
            "  https://discord.com/api/webhooks/123/abcd-EFGH_1234  ",
        ];
        for url in valid {
            let validated = validate_webhook_url(url)
                .unwrap_or_else(|error| panic!("expected valid {url}: {error}"));
            assert!(
                validated.host.ends_with("discord.com")
                    || validated.host.ends_with("discordapp.com")
            );
            assert_eq!(
                validated.webhook_id,
                if url.contains("/987654321/") {
                    "987654321"
                } else if url.contains("/123/") {
                    "123"
                } else {
                    "123456789"
                }
            );
            // The validated value never stores the token.
            assert!(!format!("{validated:?}").contains("abcdEFGH1234"));
            assert!(!format!("{validated:?}").contains("abcdefTOKENvalue"));
        }

        // Invalid variants.
        assert_eq!(validate_webhook_url(""), Err(WebhookError::EmptyUrl));
        assert_eq!(validate_webhook_url("   "), Err(WebhookError::EmptyUrl));
        assert_eq!(
            validate_webhook_url("http://discord.com/api/webhooks/123/abcdEFGH1234"),
            Err(WebhookError::InsecureScheme)
        );
        assert_eq!(
            validate_webhook_url("ftp://discord.com/api/webhooks/123/abcdEFGH1234"),
            Err(WebhookError::UnsupportedScheme("ftp".to_owned()))
        );
        assert_eq!(
            validate_webhook_url("discord.com/api/webhooks/123/abcdEFGH1234"),
            Err(WebhookError::UnsupportedScheme("none".to_owned()))
        );
        assert_eq!(
            validate_webhook_url("https://evil-discord.com/api/webhooks/123/abcdEFGH1234"),
            Err(WebhookError::NotDiscordHost("evil-discord.com".to_owned()))
        );
        assert_eq!(
            validate_webhook_url("https://discord.com.evil.example/api/webhooks/123/abcdEFGH1234"),
            Err(WebhookError::NotDiscordHost(
                "discord.com.evil.example".to_owned()
            ))
        );
        assert_eq!(
            validate_webhook_url("https://example.com/api/webhooks/123/abcdEFGH1234"),
            Err(WebhookError::NotDiscordHost("example.com".to_owned()))
        );
        assert!(matches!(
            validate_webhook_url("https://user:pass@discord.com/api/webhooks/123/abcdEFGH1234"),
            Err(WebhookError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_webhook_url("https://discord.com:8443/api/webhooks/123/abcdEFGH1234"),
            Err(WebhookError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_webhook_url("https://discord.com/api/webhooks/123/abcd EFGH1234"),
            Err(WebhookError::InvalidUrl(_))
        ));
        assert_eq!(
            validate_webhook_url("https://discord.com/api/webhooks/notnumeric/abcdEFGH1234"),
            Err(WebhookError::InvalidPath)
        );
        assert_eq!(
            validate_webhook_url("https://discord.com/api/webhooks/123"),
            Err(WebhookError::InvalidPath)
        );
        assert_eq!(
            validate_webhook_url("https://discord.com/api/webhooks/123/short"),
            Err(WebhookError::InvalidPath)
        );
        assert_eq!(
            validate_webhook_url("https://discord.com/api/webhooks/123/abcdEFGH1234/extra"),
            Err(WebhookError::InvalidPath)
        );
        assert_eq!(
            validate_webhook_url("https://discord.com/api/v10x/webhooks/123/abcdEFGH1234"),
            Err(WebhookError::InvalidPath)
        );
        assert_eq!(
            validate_webhook_url("https://discord.com/other/path"),
            Err(WebhookError::InvalidPath)
        );
        // Error rendering never echoes the token.
        let error = validate_webhook_url("http://discord.com/api/webhooks/123/secretTOKENvalue99")
            .unwrap_err();
        assert!(!error.to_string().contains("secretTOKENvalue99"));
    }

    #[test]
    fn webhook_send_is_dry_run_by_default_and_never_calls_transport_when_disabled() {
        let session = sample_session();
        let preview =
            ReportPreview::build(ReportTheme::Midnight, &session, None, None, true, T0_MS);
        let transport = RecordingWebhookTransport::new();

        // Default config (disabled) even with a transport: dry run, zero calls.
        let disabled = WebhookConfig::default();
        let delivery = disabled.send(&preview, Some(&transport)).unwrap();
        assert!(!delivery.was_sent());
        assert_eq!(transport.count(), 0);
        match &delivery {
            WebhookDelivery::DryRun { payload, reason } => {
                assert_eq!(*reason, "webhook disabled");
                assert_eq!(payload["embeds"].as_array().unwrap().len(), 1);
                assert_eq!(payload["embeds"][0], preview.embed);
            }
            other => panic!("expected dry run, got {other:?}"),
        }

        // A disabled config with an invalid URL still dry-runs (no validation
        // is performed because no request is ever made).
        let disabled_bad = WebhookConfig::new("http://insecure.example/hook");
        let delivery = disabled_bad.send(&preview, Some(&transport)).unwrap();
        assert!(!delivery.was_sent());
        assert_eq!(transport.count(), 0);
    }

    #[test]
    fn webhook_send_requires_transport_and_validates_url_when_enabled() {
        let session = sample_session();
        let preview =
            ReportPreview::build(ReportTheme::Midnight, &session, None, None, false, T0_MS);

        // Enabled without transport: dry run payload.
        let mut config = WebhookConfig::new(EXPLICIT_WEBHOOK);
        config.set_enabled(true);
        assert!(config.enabled);
        let delivery = config.send(&preview, None).unwrap();
        assert!(!delivery.was_sent());
        match &delivery {
            WebhookDelivery::DryRun { reason, .. } => assert_eq!(*reason, "no transport provided"),
            other => panic!("expected dry run, got {other:?}"),
        }

        // Enabled with a bad URL: validation error, transport untouched.
        let transport = RecordingWebhookTransport::new();
        let mut bad = WebhookConfig::new("http://discord.com/api/webhooks/123/abcdEFGH1234");
        bad.set_enabled(true);
        assert_eq!(bad.validate(), Err(WebhookError::InsecureScheme));
        assert_eq!(
            bad.send(&preview, Some(&transport)),
            Err(WebhookError::InsecureScheme)
        );
        assert_eq!(transport.count(), 0);

        let mut non_discord =
            WebhookConfig::new("https://example.com/api/webhooks/123/abcdEFGH1234");
        non_discord.set_enabled(true);
        assert!(matches!(
            non_discord.send(&preview, Some(&transport)),
            Err(WebhookError::NotDiscordHost(_))
        ));
        assert_eq!(transport.count(), 0);
    }

    #[test]
    fn webhook_send_opt_in_delivers_scrubbed_payload_and_redacts_transport_errors() {
        let mut session = sample_session();
        session.preset = format!("Preset {EXPLICIT_WEBHOOK}");
        let mut config = WebhookConfig::new(EXPLICIT_WEBHOOK);
        config.set_enabled(true);
        let preview = ReportPreview::build(
            ReportTheme::Slate,
            &session,
            None,
            None,
            config.include_text_in_hourly_embed,
            T0_MS,
        );
        assert!(preview.redacted);

        let transport = RecordingWebhookTransport::new();
        let delivery = config.send(&preview, Some(&transport)).unwrap();
        assert!(delivery.was_sent());
        assert_eq!(transport.count(), 1);
        let deliveries = transport.deliveries();
        let (url, payload) = &deliveries[0];
        assert_eq!(url, EXPLICIT_WEBHOOK);
        // Delivered payload never contains the webhook URL/token.
        let payload_json = serde_json::to_string(payload).unwrap();
        assert!(!payload_json.contains("abcdefTOKENvalue"));
        assert!(!payload_json.contains("discord.com/api/webhooks"));
        assert!(payload_json.contains(REDACTED));
        assert_eq!(
            payload["embeds"][0]["description"],
            serde_json::Value::String(preview.text.clone())
        );
        // The returned payload matches what the transport received.
        assert_eq!(delivery.payload(), payload);

        // Transport errors are redacted before being returned.
        let failing = RecordingWebhookTransport::failing(format!(
            "POST {EXPLICIT_WEBHOOK} failed: Bearer topSecretTransportToken"
        ));
        let error = config.send(&preview, Some(&failing)).unwrap_err();
        let rendered = error.to_string();
        assert!(matches!(error, WebhookError::Transport(_)));
        assert!(
            !rendered.contains("abcdefTOKENvalue"),
            "token leaked in error: {rendered}"
        );
        assert!(
            !rendered.contains("topSecretTransportToken"),
            "bearer leaked in error: {rendered}"
        );
        assert!(rendered.contains(REDACTED));
    }

    #[test]
    fn deliver_report_uses_include_text_flag_and_honours_default_disabled() {
        let session = sample_session();
        let hourly = HourlyBucket {
            hour_epoch: 1_699_999_200,
            honey: 10,
            ..HourlyBucket::default()
        };

        // Default disabled: dry-run preview, no transport call.
        let transport = RecordingWebhookTransport::new();
        let disabled = WebhookConfig::default();
        let delivery = disabled
            .deliver_report(
                ReportTheme::Forest,
                &session,
                Some(&hourly),
                None,
                T0_MS,
                Some(&transport),
            )
            .unwrap();
        assert!(!delivery.was_sent());
        assert_eq!(transport.count(), 0);
        assert!(delivery.payload()["embeds"][0].get("description").is_some());

        // Opt-in with include_text_in_hourly_embed = false: no description.
        let mut config = WebhookConfig::new(EXPLICIT_WEBHOOK);
        config.set_enabled(true);
        config.include_text_in_hourly_embed = false;
        let delivery = config
            .deliver_report(
                ReportTheme::Amber,
                &session,
                Some(&hourly),
                None,
                T0_MS,
                Some(&transport),
            )
            .unwrap();
        assert!(delivery.was_sent());
        assert_eq!(transport.count(), 1);
        let sent = &transport.deliveries()[0].1;
        assert!(sent["embeds"][0].get("description").is_none());
        assert_eq!(
            sent["embeds"][0]["color"],
            ReportTheme::Amber.palette().accent
        );
    }

    #[test]
    fn recording_transport_and_redact_helpers() {
        struct EchoTransport {
            calls: RefCell<Vec<String>>,
        }
        impl WebhookTransport for EchoTransport {
            fn post_json(&self, webhook_url: &str, payload: &Value) -> Result<(), WebhookError> {
                assert!(payload["embeds"].is_array());
                self.calls.borrow_mut().push(webhook_url.to_owned());
                Ok(())
            }
        }
        let calls = EchoTransport {
            calls: RefCell::new(Vec::new()),
        };
        let mut config =
            WebhookConfig::new("https://ptb.discord.com/api/webhooks/42/validTOKEN1234");
        config.set_enabled(true);
        let preview = ReportPreview::build(
            ReportTheme::Midnight,
            &sample_session(),
            None,
            None,
            false,
            T0_MS,
        );
        let delivery = config.send(&preview, Some(&calls)).unwrap();
        assert!(delivery.was_sent());
        assert_eq!(calls.calls.borrow().len(), 1);

        assert_eq!(redact_for_log("nothing secret here"), "nothing secret here");
        let note = format!("see {EXPLICIT_WEBHOOK}");
        let bearer = "Bearer abcdefSECRETtoken".to_owned();
        let nested = json!({
            "note": note,
            "items": [bearer, 5, true, null],
        });
        let mut cloned = nested.clone();
        assert!(scrub_value_strings(&mut cloned));
        let text = cloned.to_string();
        assert!(!text.contains("abcdefTOKENvalue"));
        assert!(!text.contains("abcdefSECRETtoken"));
        assert!(text.contains(REDACTED));
        // A second scrub is a no-op.
        let mut again = cloned.clone();
        assert!(!scrub_value_strings(&mut again));
        assert_eq!(again, cloned);
    }
}
