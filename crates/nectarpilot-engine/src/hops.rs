//! Vic hop, Mondo hop, and server hop state machines (Wave 2).
//!
//! Three cooperating controllers:
//!
//! * [`ServerHopController`] — rate-limited server hopping with the full
//!   [`ServerHopFailure`] taxonomy, target server verification, `join_empty` /
//!   `stop_at_night` / `max_hops` gates, exponential failure backoff, and
//!   failure counters.
//! * [`VicHopController`] — `Main` / `Searcher` Vicious Bee hopping and
//!   searching with night detection, Vicious Bee detection broadcast/consume
//!   hooks, hop/search/battle timeouts, optional hive claim, and lifetime
//!   counters (`local_vics`, `lifetime_vics`, `lifetime_nights`,
//!   `lifetime_servers`).
//! * [`MondoHopController`] — minute-of-hour Mondo Chick window timer,
//!   `loot_seconds` / `loot_ai` / `loot_priority` filter, and a
//!   join → wait → kill → loot → finish state machine with `lifetime_mondos`
//!   and `lifetime_servers` counters.
//!
//! All three are pure state machines: they return typed actions and never
//! perform I/O themselves.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

/// Approximate join timeouts used by default configurations.
pub const DEFAULT_HOP_TIMEOUT_SECS: u32 = 30;
/// Default search timeout for Vicious Bee searching.
pub const DEFAULT_SEARCH_TIMEOUT_SECS: u32 = 90;
/// Default battle timeout for Vicious Bee fights.
pub const DEFAULT_BATTLE_TIMEOUT_SECS: u32 = 120;
/// Default Mondo Chick loot duration.
pub const DEFAULT_MONDO_LOOT_SECONDS: u32 = 30;
/// Default minute of the hour at which Mondo Chick spawns.
pub const DEFAULT_MONDO_SPAWN_MINUTE: u32 = 15;
/// Default delay between server hops in milliseconds.
pub const DEFAULT_MIN_DELAY_BETWEEN_HOPS_MS: u64 = 20_000;
/// Default base failure backoff for server hops in milliseconds.
pub const DEFAULT_HOP_BASE_BACKOFF_MS: u64 = 5_000;
/// Default cap for server hop failure backoff in milliseconds.
pub const DEFAULT_HOP_MAX_BACKOFF_MS: u64 = 300_000;
/// Default consecutive failure cap before hop logic stops.
pub const DEFAULT_MAX_CONSECUTIVE_HOP_FAILURES: u32 = 5;

/// Full server hop / join failure taxonomy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServerHopFailure {
    Unknown,
    JoinDenied,
    ServerFull,
    HopTimeout,
    LoadTimeout,
    WrongServer,
    LaunchFailed,
    CaptureFailed,
    StartupTimeout,
    WindowNotFound,
    PrivateLinkNoJoin,
    DisconnectedDuringLoad,
}

impl ServerHopFailure {
    /// Every failure kind.
    pub const ALL: [ServerHopFailure; 12] = [
        ServerHopFailure::Unknown,
        ServerHopFailure::JoinDenied,
        ServerHopFailure::ServerFull,
        ServerHopFailure::HopTimeout,
        ServerHopFailure::LoadTimeout,
        ServerHopFailure::WrongServer,
        ServerHopFailure::LaunchFailed,
        ServerHopFailure::CaptureFailed,
        ServerHopFailure::StartupTimeout,
        ServerHopFailure::WindowNotFound,
        ServerHopFailure::PrivateLinkNoJoin,
        ServerHopFailure::DisconnectedDuringLoad,
    ];

    /// Every failure kind.
    pub fn all() -> &'static [ServerHopFailure] {
        &Self::ALL
    }

    /// Kebab-case key matching the final segment of the failure code.
    pub const fn key(self) -> &'static str {
        match self {
            ServerHopFailure::Unknown => "unknown",
            ServerHopFailure::JoinDenied => "join-denied",
            ServerHopFailure::ServerFull => "server-full",
            ServerHopFailure::HopTimeout => "hop-timeout",
            ServerHopFailure::LoadTimeout => "load-timeout",
            ServerHopFailure::WrongServer => "wrong-server",
            ServerHopFailure::LaunchFailed => "launch-failed",
            ServerHopFailure::CaptureFailed => "capture-failed",
            ServerHopFailure::StartupTimeout => "startup-timeout",
            ServerHopFailure::WindowNotFound => "window-not-found",
            ServerHopFailure::PrivateLinkNoJoin => "private-link-no-join",
            ServerHopFailure::DisconnectedDuringLoad => "disconnected-during-load",
        }
    }

    /// Full failure code (`server.join.fail.<key>`).
    pub const fn code(self) -> &'static str {
        match self {
            ServerHopFailure::Unknown => "server.join.fail.unknown",
            ServerHopFailure::JoinDenied => "server.join.fail.join-denied",
            ServerHopFailure::ServerFull => "server.join.fail.server-full",
            ServerHopFailure::HopTimeout => "server.join.fail.hop-timeout",
            ServerHopFailure::LoadTimeout => "server.join.fail.load-timeout",
            ServerHopFailure::WrongServer => "server.join.fail.wrong-server",
            ServerHopFailure::LaunchFailed => "server.join.fail.launch-failed",
            ServerHopFailure::CaptureFailed => "server.join.fail.capture-failed",
            ServerHopFailure::StartupTimeout => "server.join.fail.startup-timeout",
            ServerHopFailure::WindowNotFound => "server.join.fail.window-not-found",
            ServerHopFailure::PrivateLinkNoJoin => "server.join.fail.private-link-no-join",
            ServerHopFailure::DisconnectedDuringLoad => "server.join.fail.disconnected-during-load",
        }
    }

    /// Human readable description.
    pub const fn display_name(self) -> &'static str {
        match self {
            ServerHopFailure::Unknown => "Unknown join failure",
            ServerHopFailure::JoinDenied => "Join denied",
            ServerHopFailure::ServerFull => "Server full",
            ServerHopFailure::HopTimeout => "Hop timed out",
            ServerHopFailure::LoadTimeout => "Load timed out",
            ServerHopFailure::WrongServer => "Joined the wrong server",
            ServerHopFailure::LaunchFailed => "Roblox launch failed",
            ServerHopFailure::CaptureFailed => "Capture failed after join",
            ServerHopFailure::StartupTimeout => "Startup timed out",
            ServerHopFailure::WindowNotFound => "Roblox window not found",
            ServerHopFailure::PrivateLinkNoJoin => "Private server link did not join",
            ServerHopFailure::DisconnectedDuringLoad => "Disconnected during load",
        }
    }

    /// Whether retrying the hop can reasonably succeed without user action.
    pub const fn is_retryable(self) -> bool {
        !matches!(
            self,
            ServerHopFailure::JoinDenied
                | ServerHopFailure::LaunchFailed
                | ServerHopFailure::CaptureFailed
                | ServerHopFailure::WindowNotFound
                | ServerHopFailure::PrivateLinkNoJoin
        )
    }

    /// Parse a full code (`server.join.fail.wrong-server`), a kebab key
    /// (`wrong-server`), or an enum name (`WrongServer`). Unknown input maps
    /// to [`ServerHopFailure::Unknown`].
    pub fn from_code(raw: &str) -> Self {
        let trimmed = raw.trim();
        let suffix = trimmed.strip_prefix("server.join.fail.").unwrap_or(trimmed);
        let compact: String = suffix
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let key_compact = |failure: ServerHopFailure| -> String {
            failure
                .key()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect()
        };
        Self::ALL
            .into_iter()
            .find(|failure| key_compact(*failure) == compact)
            .unwrap_or(ServerHopFailure::Unknown)
    }
}

/// Role within a hopping tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HopRole {
    #[default]
    Main,
    Searcher,
}

impl HopRole {
    /// Stable key.
    pub const fn key(self) -> &'static str {
        match self {
            HopRole::Main => "main",
            HopRole::Searcher => "searcher",
        }
    }

    /// Parse a config string.
    pub fn from_key(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "main" => Some(HopRole::Main),
            "searcher" => Some(HopRole::Searcher),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Server hop controller
// ---------------------------------------------------------------------------

/// Configuration for [`ServerHopController`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerHopConfig {
    /// Master enable flag.
    pub enabled: bool,
    /// Minimum time between hop attempts in milliseconds (rate limit).
    pub min_delay_between_hops_ms: u64,
    /// Maximum number of hops (`0` = unlimited).
    pub max_hops: u32,
    /// Prefer hopping into empty servers.
    pub join_empty: bool,
    /// Never hop while it is night in game.
    pub stop_at_night: bool,
    /// Expected server instance / job id for verifying the join.
    pub target_server: Option<String>,
    /// Base failure backoff in milliseconds.
    pub base_backoff_ms: u64,
    /// Maximum failure backoff in milliseconds.
    pub max_backoff_ms: u64,
    /// Stop after this many consecutive failures (`0` = unlimited).
    pub max_consecutive_failures: u32,
}

impl Default for ServerHopConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            min_delay_between_hops_ms: DEFAULT_MIN_DELAY_BETWEEN_HOPS_MS,
            max_hops: 0,
            join_empty: false,
            stop_at_night: true,
            target_server: None,
            base_backoff_ms: DEFAULT_HOP_BASE_BACKOFF_MS,
            max_backoff_ms: DEFAULT_HOP_MAX_BACKOFF_MS,
            max_consecutive_failures: DEFAULT_MAX_CONSECUTIVE_HOP_FAILURES,
        }
    }
}

/// Why the server hop controller refuses to hop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerHopStopReason {
    Disabled,
    Night,
    MaxHopsReached { max: u32 },
    MaxConsecutiveFailures { failures: u32 },
}

/// Decision returned by [`ServerHopController::next_hop`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerHopDecision {
    /// Start a hop now. The controller has reserved this attempt and is now
    /// awaiting `record_success` / `record_failure`.
    Hop {
        attempt: u32,
        target: Option<String>,
    },
    /// A hop is already in flight; wait for its result record.
    AwaitingResult,
    /// Rate limit between hops has not elapsed.
    RateLimited { wait_ms: i64 },
    /// Failure backoff has not elapsed.
    Backoff { wait_ms: i64 },
    /// Hopping is stopped by configuration / limits.
    Stopped { reason: ServerHopStopReason },
}

/// Result of verifying an observed server id against the configured target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinVerification {
    /// No target server was configured.
    NoTarget,
    /// Observed server matches the target.
    Match,
    /// Observed server differs from the target.
    WrongServer { expected: String, observed: String },
}

/// Server hop state machine.
#[derive(Debug, Clone)]
pub struct ServerHopController {
    config: ServerHopConfig,
    hops_started: u32,
    hop_successes: u32,
    total_failures: u32,
    consecutive_failures: u32,
    failure_counts: BTreeMap<ServerHopFailure, u32>,
    last_failure: Option<ServerHopFailure>,
    last_hop_at_ms: Option<i64>,
    backoff_until_ms: i64,
    awaiting_result: bool,
}

impl ServerHopController {
    /// Create a controller from configuration.
    pub fn new(config: ServerHopConfig) -> Self {
        Self {
            config,
            hops_started: 0,
            hop_successes: 0,
            total_failures: 0,
            consecutive_failures: 0,
            failure_counts: BTreeMap::new(),
            last_failure: None,
            last_hop_at_ms: None,
            backoff_until_ms: 0,
            awaiting_result: false,
        }
    }

    /// Read-only configuration.
    pub fn config(&self) -> &ServerHopConfig {
        &self.config
    }

    /// Mutable configuration (e.g. runtime toggle).
    pub fn config_mut(&mut self) -> &mut ServerHopConfig {
        &mut self.config
    }

    fn backoff_for(&self, consecutive_failures: u32) -> i64 {
        let base = self.config.base_backoff_ms.max(1);
        let max = self.config.max_backoff_ms.max(base);
        let exponent = consecutive_failures.saturating_sub(1).min(32);
        let factor = 1u64.checked_shl(exponent).unwrap_or(u64::MAX);
        let backoff_ms = base.saturating_mul(factor).min(max);
        i64::try_from(backoff_ms).unwrap_or(i64::MAX)
    }

    /// Ask to start the next hop. On [`ServerHopDecision::Hop`] the attempt is
    /// reserved (counted, timestamped, and marked in flight).
    pub fn next_hop(&mut self, now_ms: i64, is_night: bool) -> ServerHopDecision {
        if !self.config.enabled {
            return ServerHopDecision::Stopped {
                reason: ServerHopStopReason::Disabled,
            };
        }
        if self.config.stop_at_night && is_night {
            return ServerHopDecision::Stopped {
                reason: ServerHopStopReason::Night,
            };
        }
        if self.config.max_hops > 0 && self.hops_started >= self.config.max_hops {
            return ServerHopDecision::Stopped {
                reason: ServerHopStopReason::MaxHopsReached {
                    max: self.config.max_hops,
                },
            };
        }
        if self.config.max_consecutive_failures > 0
            && self.consecutive_failures >= self.config.max_consecutive_failures
        {
            return ServerHopDecision::Stopped {
                reason: ServerHopStopReason::MaxConsecutiveFailures {
                    failures: self.consecutive_failures,
                },
            };
        }
        if self.awaiting_result {
            return ServerHopDecision::AwaitingResult;
        }
        if now_ms < self.backoff_until_ms {
            return ServerHopDecision::Backoff {
                wait_ms: self.backoff_until_ms - now_ms,
            };
        }
        if let Some(last) = self.last_hop_at_ms {
            let min_delay =
                i64::try_from(self.config.min_delay_between_hops_ms).unwrap_or(i64::MAX);
            let next_allowed = last.saturating_add(min_delay);
            if now_ms < next_allowed {
                return ServerHopDecision::RateLimited {
                    wait_ms: next_allowed - now_ms,
                };
            }
        }
        self.hops_started = self.hops_started.saturating_add(1);
        self.last_hop_at_ms = Some(now_ms);
        self.awaiting_result = true;
        ServerHopDecision::Hop {
            attempt: self.hops_started,
            target: self.config.target_server.clone(),
        }
    }

    /// Cancel an in-flight hop reservation (e.g. the hop was never actually
    /// launched). Restores the hop counter and clears the timestamp.
    pub fn cancel_pending_hop(&mut self) {
        if self.awaiting_result {
            self.awaiting_result = false;
            self.hops_started = self.hops_started.saturating_sub(1);
            self.last_hop_at_ms = None;
        }
    }

    /// Record that the in-flight hop joined successfully.
    pub fn record_success(&mut self, _now_ms: i64) {
        self.awaiting_result = false;
        self.hop_successes = self.hop_successes.saturating_add(1);
        self.consecutive_failures = 0;
        self.backoff_until_ms = 0;
    }

    /// Record a failed hop and apply exponential backoff. Returns the applied
    /// backoff in milliseconds.
    pub fn record_failure(&mut self, failure: ServerHopFailure, now_ms: i64) -> i64 {
        self.awaiting_result = false;
        self.total_failures = self.total_failures.saturating_add(1);
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        self.last_failure = Some(failure);
        *self.failure_counts.entry(failure).or_insert(0) += 1;
        let backoff = self.backoff_for(self.consecutive_failures);
        self.backoff_until_ms = now_ms.saturating_add(backoff);
        backoff
    }

    /// Verify an observed server id against the configured target.
    pub fn verify_joined_server(&self, observed: &str) -> JoinVerification {
        let Some(expected) = self.config.target_server.as_deref() else {
            return JoinVerification::NoTarget;
        };
        let expected = expected.trim();
        let observed = observed.trim();
        if expected.is_empty() {
            return JoinVerification::NoTarget;
        }
        if expected.eq_ignore_ascii_case(observed) {
            JoinVerification::Match
        } else {
            JoinVerification::WrongServer {
                expected: expected.to_owned(),
                observed: observed.to_owned(),
            }
        }
    }

    /// Confirm the join against the target server. On a wrong server the
    /// failure is recorded as [`ServerHopFailure::WrongServer`] with backoff;
    /// otherwise the hop is recorded as a success.
    pub fn confirm_joined(
        &mut self,
        observed: &str,
        now_ms: i64,
    ) -> Result<JoinVerification, ServerHopFailure> {
        match self.verify_joined_server(observed) {
            JoinVerification::WrongServer { .. } => {
                self.record_failure(ServerHopFailure::WrongServer, now_ms);
                Err(ServerHopFailure::WrongServer)
            }
            other => {
                self.record_success(now_ms);
                Ok(other)
            }
        }
    }

    /// Whether the controller should hop because the current server is not
    /// empty (`join_empty` option).
    pub fn should_hop_for_empty(&self, player_count: u32) -> bool {
        self.config.join_empty && player_count > 0
    }

    /// Hops started (reserved attempts).
    pub fn hops_started(&self) -> u32 {
        self.hops_started
    }

    /// Successful hops.
    pub fn hop_successes(&self) -> u32 {
        self.hop_successes
    }

    /// Total failures.
    pub fn total_failures(&self) -> u32 {
        self.total_failures
    }

    /// Consecutive failures since the last success.
    pub fn consecutive_failures(&self) -> u32 {
        self.consecutive_failures
    }

    /// Failures recorded for a specific failure kind.
    pub fn failure_count(&self, failure: ServerHopFailure) -> u32 {
        self.failure_counts.get(&failure).copied().unwrap_or(0)
    }

    /// All failure counts.
    pub fn failure_counts(&self) -> &BTreeMap<ServerHopFailure, u32> {
        &self.failure_counts
    }

    /// Most recent failure kind.
    pub fn last_failure(&self) -> Option<ServerHopFailure> {
        self.last_failure
    }

    /// Timestamp of the last started hop.
    pub fn last_hop_at_ms(&self) -> Option<i64> {
        self.last_hop_at_ms
    }

    /// Backoff deadline in milliseconds.
    pub fn backoff_until_ms(&self) -> i64 {
        self.backoff_until_ms
    }

    /// Whether a hop result is awaited.
    pub fn is_awaiting_result(&self) -> bool {
        self.awaiting_result
    }

    /// Clear consecutive failure state and backoff (counters are kept).
    pub fn reset_failures(&mut self) {
        self.consecutive_failures = 0;
        self.backoff_until_ms = 0;
    }
}

// ---------------------------------------------------------------------------
// Vic hop controller
// ---------------------------------------------------------------------------

/// Configuration for [`VicHopController`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VicHopConfig {
    /// Master enable flag.
    pub enabled: bool,
    /// Main or Searcher role.
    pub role: HopRole,
    /// Whether this role participates in server hopping.
    pub server_hop: bool,
    /// Timeout for a pending server join, in seconds.
    pub hop_timeout_secs: u32,
    /// Timeout for each search field, in seconds.
    pub search_timeout_secs: u32,
    /// Timeout for a battle, in seconds.
    pub battle_timeout_secs: u32,
    /// Claim a hive after joining a server.
    pub claim_hive: bool,
    /// Fields searched in rotation.
    pub fields: Vec<String>,
    /// Stop after this many local Vicious Bee kills (`0` = unlimited).
    pub all_vics: u32,
    /// Stop after this many nights (`0` = unlimited).
    pub all_nights: u32,
    /// Stop after this many joined servers (`0` = unlimited).
    pub all_servers: u32,
}

impl Default for VicHopConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            role: HopRole::Main,
            server_hop: false,
            hop_timeout_secs: DEFAULT_HOP_TIMEOUT_SECS,
            search_timeout_secs: DEFAULT_SEARCH_TIMEOUT_SECS,
            battle_timeout_secs: DEFAULT_BATTLE_TIMEOUT_SECS,
            claim_hive: false,
            fields: vec![
                "cactus".to_owned(),
                "rose".to_owned(),
                "pine_tree".to_owned(),
                "mountain_top".to_owned(),
            ],
            all_vics: 0,
            all_nights: 0,
            all_servers: 0,
        }
    }
}

/// Phase of the Vic hop state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VicHopPhase {
    Idle,
    Searching { field: String, started_at_ms: i64 },
    Joining { server: String, started_at_ms: i64 },
    Battling { field: String, started_at_ms: i64 },
}

/// Which Vic hop timeout elapsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VicTimeoutKind {
    Hop,
    Search,
    Battle,
}

/// Why the Vic hop controller stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VicHopStopReason {
    Disabled,
    AllVicsReached { limit: u32 },
    AllNightsReached { limit: u32 },
    AllServersReached { limit: u32 },
}

/// Actions emitted by [`VicHopController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VicHopAction {
    /// Search this field for a Vicious Bee.
    Search { field: String },
    /// Broadcast the detection to the relay so other roles can join.
    BroadcastDetection { field: String, message: String },
    /// Join a server where a Vicious Bee was detected.
    JoinServer { server: String },
    /// Fight the Vicious Bee in this field.
    Fight { field: String },
    /// Claim a hive on the freshly joined server.
    ClaimHive,
    /// Request a server hop (caller hands off to `ServerHopController`).
    HopServer,
    /// Wait for the given number of milliseconds.
    Wait { wait_ms: i64 },
    /// A hop/search/battle timed out.
    TimedOut { kind: VicTimeoutKind },
    /// The controller is stopped.
    Stopped { reason: VicHopStopReason },
}

/// Errors from Vic hop input hooks.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VicHopError {
    /// Controller disabled.
    #[error("vic hop is disabled")]
    Disabled,
    /// Empty field name.
    #[error("field must not be empty")]
    EmptyField,
    /// Empty server id.
    #[error("server must not be empty")]
    EmptyServer,
}

/// Vicious Bee hopping / searching state machine.
#[derive(Debug, Clone)]
pub struct VicHopController {
    config: VicHopConfig,
    phase: VicHopPhase,
    field_index: usize,
    is_night: bool,
    hive_claimed: bool,
    local_vics: u32,
    lifetime_vics: u64,
    lifetime_nights: u64,
    lifetime_servers: u64,
    joined_servers: BTreeSet<String>,
}

impl VicHopController {
    /// Create a controller from configuration.
    pub fn new(config: VicHopConfig) -> Self {
        Self {
            config,
            phase: VicHopPhase::Idle,
            field_index: 0,
            is_night: false,
            hive_claimed: false,
            local_vics: 0,
            lifetime_vics: 0,
            lifetime_nights: 0,
            lifetime_servers: 0,
            joined_servers: BTreeSet::new(),
        }
    }

    /// Read-only configuration.
    pub fn config(&self) -> &VicHopConfig {
        &self.config
    }

    /// Mutable configuration.
    pub fn config_mut(&mut self) -> &mut VicHopConfig {
        &mut self.config
    }

    /// Current phase.
    pub fn phase(&self) -> &VicHopPhase {
        &self.phase
    }

    /// Local kills this session.
    pub fn local_vics(&self) -> u32 {
        self.local_vics
    }

    /// Lifetime kills.
    pub fn lifetime_vics(&self) -> u64 {
        self.lifetime_vics
    }

    /// Lifetime nights (day→night transitions observed).
    pub fn lifetime_nights(&self) -> u64 {
        self.lifetime_nights
    }

    /// Lifetime joined servers.
    pub fn lifetime_servers(&self) -> u64 {
        self.lifetime_servers
    }

    /// Whether the controller currently believes it is night.
    pub fn is_night(&self) -> bool {
        self.is_night
    }

    /// Whether the hive was already claimed this session.
    pub fn hive_claimed(&self) -> bool {
        self.hive_claimed
    }

    /// Observe the in-game night flag. Returns `true` when a new night just
    /// started (incrementing `lifetime_nights` exactly once per night).
    pub fn observe_night(&mut self, is_night: bool) -> bool {
        let entered = is_night && !self.is_night;
        if entered {
            self.lifetime_nights = self.lifetime_nights.saturating_add(1);
        }
        self.is_night = is_night;
        entered
    }

    /// Reset the joined-server dedupe list (e.g. on a new session).
    pub fn clear_joined_servers(&mut self) {
        self.joined_servers.clear();
    }

    /// Forget one server from the dedupe list.
    pub fn forget_server(&mut self, server: &str) -> bool {
        self.joined_servers.remove(server.trim())
    }

    fn stop_reason(&self) -> Option<VicHopStopReason> {
        if !self.config.enabled {
            return Some(VicHopStopReason::Disabled);
        }
        if self.config.all_vics > 0 && self.local_vics >= self.config.all_vics {
            return Some(VicHopStopReason::AllVicsReached {
                limit: self.config.all_vics,
            });
        }
        if self.config.all_nights > 0 && self.lifetime_nights >= u64::from(self.config.all_nights) {
            return Some(VicHopStopReason::AllNightsReached {
                limit: self.config.all_nights,
            });
        }
        if self.config.all_servers > 0
            && self.lifetime_servers >= u64::from(self.config.all_servers)
        {
            return Some(VicHopStopReason::AllServersReached {
                limit: self.config.all_servers,
            });
        }
        None
    }

    fn next_search_field(&mut self) -> String {
        if self.config.fields.is_empty() {
            return "cactus".to_owned();
        }
        let field = self.config.fields[self.field_index % self.config.fields.len()].clone();
        self.field_index = self.field_index.wrapping_add(1) % self.config.fields.len();
        field
    }

    /// Drive the state machine. `is_night` is fed into night detection.
    pub fn tick(&mut self, now_ms: i64, is_night: bool) -> VicHopAction {
        self.observe_night(is_night);
        if let Some(reason) = self.stop_reason() {
            self.phase = VicHopPhase::Idle;
            return VicHopAction::Stopped { reason };
        }
        match self.phase.clone() {
            VicHopPhase::Idle => {
                let field = self.next_search_field();
                self.phase = VicHopPhase::Searching {
                    field: field.clone(),
                    started_at_ms: now_ms,
                };
                VicHopAction::Search { field }
            }
            VicHopPhase::Searching {
                field,
                started_at_ms,
            } => {
                let timeout_ms = i64::from(self.config.search_timeout_secs.max(1)) * 1_000;
                let elapsed = now_ms.saturating_sub(started_at_ms);
                if elapsed >= timeout_ms {
                    self.phase = VicHopPhase::Idle;
                    VicHopAction::TimedOut {
                        kind: VicTimeoutKind::Search,
                    }
                } else {
                    let _ = field;
                    VicHopAction::Wait {
                        wait_ms: timeout_ms - elapsed,
                    }
                }
            }
            VicHopPhase::Joining {
                server: _,
                started_at_ms,
            } => {
                let timeout_ms = i64::from(self.config.hop_timeout_secs.max(1)) * 1_000;
                let elapsed = now_ms.saturating_sub(started_at_ms);
                if elapsed >= timeout_ms {
                    self.phase = VicHopPhase::Idle;
                    VicHopAction::TimedOut {
                        kind: VicTimeoutKind::Hop,
                    }
                } else {
                    VicHopAction::Wait {
                        wait_ms: timeout_ms - elapsed,
                    }
                }
            }
            VicHopPhase::Battling {
                field: _,
                started_at_ms,
            } => {
                let timeout_ms = i64::from(self.config.battle_timeout_secs.max(1)) * 1_000;
                let elapsed = now_ms.saturating_sub(started_at_ms);
                if elapsed >= timeout_ms {
                    self.phase = VicHopPhase::Idle;
                    VicHopAction::TimedOut {
                        kind: VicTimeoutKind::Battle,
                    }
                } else {
                    VicHopAction::Wait {
                        wait_ms: timeout_ms - elapsed,
                    }
                }
            }
        }
    }

    /// Local Vicious Bee detection hook. Enters the battling phase and emits a
    /// [`VicHopAction::BroadcastDetection`] for the relay.
    pub fn on_vicious_detected(&mut self, field: &str, now_ms: i64) -> VicHopAction {
        let field = field.trim();
        if !self.config.enabled {
            return VicHopAction::Stopped {
                reason: VicHopStopReason::Disabled,
            };
        }
        if field.is_empty() {
            return VicHopAction::Wait { wait_ms: 0 };
        }
        if matches!(self.phase, VicHopPhase::Battling { .. }) {
            // Already fighting: do not reset the battle timer.
            return VicHopAction::Wait { wait_ms: 0 };
        }
        self.phase = VicHopPhase::Battling {
            field: field.to_owned(),
            started_at_ms: now_ms,
        };
        VicHopAction::BroadcastDetection {
            field: field.to_owned(),
            message: "Vicious Bee Detected!".to_owned(),
        }
    }

    /// Begin fighting a detected Vicious Bee (after joining its server).
    pub fn on_battle_started(
        &mut self,
        field: &str,
        now_ms: i64,
    ) -> Result<VicHopAction, VicHopError> {
        if !self.config.enabled {
            return Err(VicHopError::Disabled);
        }
        let field = field.trim();
        if field.is_empty() {
            return Err(VicHopError::EmptyField);
        }
        self.phase = VicHopPhase::Battling {
            field: field.to_owned(),
            started_at_ms: now_ms,
        };
        Ok(VicHopAction::Fight {
            field: field.to_owned(),
        })
    }

    /// Consume a remote Vicious Bee detection broadcast. Returns
    /// [`VicHopAction::JoinServer`] unless the server was already joined or a
    /// battle is already in progress.
    pub fn on_remote_detection(
        &mut self,
        field: &str,
        server: &str,
        now_ms: i64,
    ) -> Result<VicHopAction, VicHopError> {
        if !self.config.enabled {
            return Err(VicHopError::Disabled);
        }
        let field = field.trim();
        let server = server.trim();
        if field.is_empty() {
            return Err(VicHopError::EmptyField);
        }
        if server.is_empty() {
            return Err(VicHopError::EmptyServer);
        }
        if matches!(self.phase, VicHopPhase::Battling { .. })
            || self.joined_servers.contains(server)
        {
            return Ok(VicHopAction::Wait { wait_ms: 0 });
        }
        if matches!(&self.phase, VicHopPhase::Joining { server: current, .. } if current == server)
        {
            return Ok(VicHopAction::Wait { wait_ms: 0 });
        }
        let _ = field;
        self.phase = VicHopPhase::Joining {
            server: server.to_owned(),
            started_at_ms: now_ms,
        };
        Ok(VicHopAction::JoinServer {
            server: server.to_owned(),
        })
    }

    /// Notify the controller that a server join completed. Increments
    /// `lifetime_servers`, remembers the server for dedupe, and returns
    /// [`VicHopAction::ClaimHive`] the first time when `claim_hive` is set.
    pub fn on_server_joined(&mut self, server: &str, _now_ms: i64) -> Option<VicHopAction> {
        let server = server.trim();
        if !server.is_empty() {
            self.joined_servers.insert(server.to_owned());
        }
        self.lifetime_servers = self.lifetime_servers.saturating_add(1);
        self.phase = VicHopPhase::Idle;
        if self.config.claim_hive && !self.hive_claimed {
            self.hive_claimed = true;
            return Some(VicHopAction::ClaimHive);
        }
        None
    }

    /// Notify the controller that the current battle ended. A kill increments
    /// `local_vics` and `lifetime_vics`; either way the phase returns to
    /// `Idle`. Returns the updated local kill count.
    pub fn on_battle_finished(&mut self, killed: bool, _now_ms: i64) -> u32 {
        if killed {
            self.local_vics = self.local_vics.saturating_add(1);
            self.lifetime_vics = self.lifetime_vics.saturating_add(1);
        }
        self.phase = VicHopPhase::Idle;
        self.local_vics
    }
}

// ---------------------------------------------------------------------------
// Mondo hop controller
// ---------------------------------------------------------------------------

/// Configuration for [`MondoHopController`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MondoHopConfig {
    /// Master enable flag.
    pub enabled: bool,
    /// Main or Searcher role.
    pub role: HopRole,
    /// Seconds spent looting after the kill.
    pub loot_seconds: u32,
    /// Whether loot collection uses the loot AI.
    pub loot_ai: bool,
    /// Prioritized loot item names (case-insensitive); empty means collect
    /// everything.
    pub loot_priority: Vec<String>,
    /// Minute of the hour (0–59) at which Mondo Chick spawns.
    pub spawn_minute: u32,
    /// Seconds before the spawn during which the join window is already open.
    pub join_lead_secs: u32,
    /// Seconds after the spawn during which a missing Mondo is still awaited.
    pub window_secs: u32,
    /// Kill timeout in seconds.
    pub kill_timeout_secs: u32,
}

impl Default for MondoHopConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            role: HopRole::Main,
            loot_seconds: DEFAULT_MONDO_LOOT_SECONDS,
            loot_ai: false,
            loot_priority: Vec::new(),
            spawn_minute: DEFAULT_MONDO_SPAWN_MINUTE,
            join_lead_secs: 30,
            window_secs: 180,
            kill_timeout_secs: 180,
        }
    }
}

/// Minute-of-hour Mondo Chick spawn window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MondoWindow {
    /// Whether `now_ms` lies inside the join/wait window.
    pub in_window: bool,
    /// Spawn timestamp in milliseconds.
    pub spawn_at_ms: i64,
    /// When the join window opens (before spawn) in milliseconds.
    pub window_opens_ms: i64,
    /// When the window closes (after spawn) in milliseconds.
    pub window_closes_ms: i64,
}

/// Phase of the Mondo hop state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MondoHopPhase {
    Idle,
    WaitingForSpawn {
        since_ms: i64,
        window_closes_ms: i64,
    },
    Killing {
        since_ms: i64,
    },
    Looting {
        since_ms: i64,
    },
}

/// Why the Mondo hop controller stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MondoHopStopReason {
    Disabled,
}

/// Actions emitted by [`MondoHopController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MondoHopAction {
    /// Hop to a fresh Mondo server (window is open).
    JoinMondoServer,
    /// Wait until the next window opens / spawn happens / window closes.
    WaitForMondo { wait_ms: i64 },
    /// Attack Mondo Chick.
    Kill,
    /// Loot for `seconds` with the given AI flag and priority list.
    Loot {
        seconds: u32,
        use_ai: bool,
        priority: Vec<String>,
    },
    /// Looting finished; the kill has been counted.
    LootingFinished,
    /// Leave the current server (window missed or kill timed out).
    LeaveServer { missed: bool },
    /// The controller is stopped.
    Stopped { reason: MondoHopStopReason },
    /// Nothing to do this tick.
    Idle,
}

/// Mondo Chick hop state machine.
#[derive(Debug, Clone)]
pub struct MondoHopController {
    config: MondoHopConfig,
    phase: MondoHopPhase,
    lifetime_mondos: u64,
    lifetime_servers: u64,
    local_mondos: u32,
}

impl MondoHopController {
    /// Create a controller from configuration.
    pub fn new(config: MondoHopConfig) -> Self {
        Self {
            config,
            phase: MondoHopPhase::Idle,
            lifetime_mondos: 0,
            lifetime_servers: 0,
            local_mondos: 0,
        }
    }

    /// Read-only configuration.
    pub fn config(&self) -> &MondoHopConfig {
        &self.config
    }

    /// Mutable configuration.
    pub fn config_mut(&mut self) -> &mut MondoHopConfig {
        &mut self.config
    }

    /// Current phase.
    pub fn phase(&self) -> &MondoHopPhase {
        &self.phase
    }

    /// Lifetime Mondo kills (loot cycles completed).
    pub fn lifetime_mondos(&self) -> u64 {
        self.lifetime_mondos
    }

    /// Lifetime joined servers.
    pub fn lifetime_servers(&self) -> u64 {
        self.lifetime_servers
    }

    /// Local Mondo kills this session.
    pub fn local_mondos(&self) -> u32 {
        self.local_mondos
    }

    /// Compute the Mondo window covering (or preceding) `now_ms`.
    pub fn window_at(&self, now_ms: i64) -> MondoWindow {
        let now_ms = now_ms.max(0);
        let cycle_ms: i64 = 3_600_000;
        let hour_start = now_ms - now_ms.rem_euclid(cycle_ms);
        let spawn_minute = i64::from(self.config.spawn_minute.min(59));
        let lead_ms = i64::from(self.config.join_lead_secs) * 1_000;
        let window_ms = i64::from(self.config.window_secs) * 1_000;
        let mut spawn = hour_start + spawn_minute * 60_000;
        let mut opens = spawn - lead_ms;
        let mut closes = spawn + window_ms;
        if now_ms > closes {
            spawn += cycle_ms;
            opens += cycle_ms;
            closes += cycle_ms;
        }
        MondoWindow {
            in_window: now_ms >= opens && now_ms <= closes,
            spawn_at_ms: spawn,
            window_opens_ms: opens,
            window_closes_ms: closes,
        }
    }

    /// Whether `now_ms` is inside the join/wait window.
    pub fn in_window(&self, now_ms: i64) -> bool {
        self.window_at(now_ms).in_window
    }

    /// Milliseconds until the next join window opens (0 when already open).
    pub fn ms_until_window_opens(&self, now_ms: i64) -> i64 {
        let window = self.window_at(now_ms);
        if window.in_window {
            0
        } else {
            (window.window_opens_ms - now_ms).max(0)
        }
    }

    /// Filter `available` loot by `loot_priority`: prioritized items come first
    /// in priority order, then the remaining items in their original order.
    /// An empty priority list returns `available` unchanged.
    pub fn filter_loot<'a>(&self, available: &[&'a str]) -> Vec<&'a str> {
        if self.config.loot_priority.is_empty() {
            return available.to_vec();
        }
        let mut result: Vec<&'a str> = Vec::new();
        let mut used: Vec<bool> = vec![false; available.len()];
        for priority in &self.config.loot_priority {
            let needle = priority.trim();
            if needle.is_empty() {
                continue;
            }
            for (index, item) in available.iter().enumerate() {
                if !used[index] && item.eq_ignore_ascii_case(needle) {
                    used[index] = true;
                    result.push(*item);
                }
            }
        }
        for (index, item) in available.iter().enumerate() {
            if !used[index] {
                result.push(*item);
            }
        }
        result
    }

    fn join_window_wait(&self, now_ms: i64) -> MondoHopAction {
        let window = self.window_at(now_ms);
        if window.in_window {
            MondoHopAction::JoinMondoServer
        } else {
            MondoHopAction::WaitForMondo {
                wait_ms: (window.window_opens_ms - now_ms).max(0),
            }
        }
    }

    /// Drive the state machine.
    pub fn tick(&mut self, now_ms: i64) -> MondoHopAction {
        if !self.config.enabled {
            return MondoHopAction::Stopped {
                reason: MondoHopStopReason::Disabled,
            };
        }
        match self.phase {
            MondoHopPhase::Idle => self.join_window_wait(now_ms),
            MondoHopPhase::WaitingForSpawn {
                since_ms: _,
                window_closes_ms,
            } => {
                if now_ms > window_closes_ms {
                    self.phase = MondoHopPhase::Idle;
                    return MondoHopAction::LeaveServer { missed: true };
                }
                let window = self.window_at(now_ms);
                let wait_ms = if now_ms < window.spawn_at_ms {
                    window.spawn_at_ms - now_ms
                } else {
                    (window_closes_ms - now_ms).max(0)
                };
                MondoHopAction::WaitForMondo { wait_ms }
            }
            MondoHopPhase::Killing { since_ms } => {
                let timeout_ms = i64::from(self.config.kill_timeout_secs.max(1)) * 1_000;
                if now_ms.saturating_sub(since_ms) >= timeout_ms {
                    self.phase = MondoHopPhase::Idle;
                    MondoHopAction::LeaveServer { missed: false }
                } else {
                    MondoHopAction::Idle
                }
            }
            MondoHopPhase::Looting { since_ms } => {
                let loot_ms = i64::from(self.config.loot_seconds) * 1_000;
                if now_ms.saturating_sub(since_ms) >= loot_ms {
                    self.phase = MondoHopPhase::Idle;
                    self.lifetime_mondos = self.lifetime_mondos.saturating_add(1);
                    self.local_mondos = self.local_mondos.saturating_add(1);
                    MondoHopAction::LootingFinished
                } else {
                    MondoHopAction::Idle
                }
            }
        }
    }

    /// Notify the controller that a server join completed. Increments
    /// `lifetime_servers` and starts waiting for the spawn.
    pub fn on_server_joined(&mut self, now_ms: i64) -> MondoHopAction {
        if !self.config.enabled {
            return MondoHopAction::Stopped {
                reason: MondoHopStopReason::Disabled,
            };
        }
        self.lifetime_servers = self.lifetime_servers.saturating_add(1);
        let window = self.window_at(now_ms);
        self.phase = MondoHopPhase::WaitingForSpawn {
            since_ms: now_ms,
            window_closes_ms: window.window_closes_ms,
        };
        let wait_ms = (window.spawn_at_ms - now_ms).max(0);
        MondoHopAction::WaitForMondo { wait_ms }
    }

    /// Mondo Chick was detected: start fighting.
    pub fn on_mondo_detected(&mut self, now_ms: i64) -> MondoHopAction {
        if !self.config.enabled {
            return MondoHopAction::Stopped {
                reason: MondoHopStopReason::Disabled,
            };
        }
        match self.phase {
            MondoHopPhase::Idle | MondoHopPhase::WaitingForSpawn { .. } => {
                self.phase = MondoHopPhase::Killing { since_ms: now_ms };
                MondoHopAction::Kill
            }
            MondoHopPhase::Killing { .. } | MondoHopPhase::Looting { .. } => MondoHopAction::Idle,
        }
    }

    /// Mondo Chick was killed: start the loot timer and return the loot action.
    pub fn on_mondo_killed(&mut self, now_ms: i64) -> MondoHopAction {
        if !self.config.enabled {
            return MondoHopAction::Stopped {
                reason: MondoHopStopReason::Disabled,
            };
        }
        match self.phase {
            MondoHopPhase::Idle
            | MondoHopPhase::WaitingForSpawn { .. }
            | MondoHopPhase::Killing { .. } => {
                self.phase = MondoHopPhase::Looting { since_ms: now_ms };
                MondoHopAction::Loot {
                    seconds: self.config.loot_seconds,
                    use_ai: self.config.loot_ai,
                    priority: self.config.loot_priority.clone(),
                }
            }
            MondoHopPhase::Looting { .. } => MondoHopAction::Idle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_000_000;

    // ----- Server hop -----------------------------------------------------

    #[test]
    fn failure_taxonomy_has_all_variants_with_codes_and_retry_flags() {
        assert_eq!(ServerHopFailure::ALL.len(), 12);
        let mut keys = BTreeSet::new();
        for failure in ServerHopFailure::ALL {
            assert!(keys.insert(failure.key()));
            assert_eq!(
                failure.code(),
                format!("server.join.fail.{}", failure.key())
            );
            assert_eq!(ServerHopFailure::from_code(failure.code()), failure);
            assert_eq!(ServerHopFailure::from_code(failure.key()), failure);
            assert!(!failure.display_name().is_empty());
            // Every failure except join-denied is retryable or explicitly
            // non-retryable; check the specific classifications.
            let expected_retryable = !matches!(
                failure,
                ServerHopFailure::JoinDenied
                    | ServerHopFailure::LaunchFailed
                    | ServerHopFailure::CaptureFailed
                    | ServerHopFailure::WindowNotFound
                    | ServerHopFailure::PrivateLinkNoJoin
            );
            assert_eq!(failure.is_retryable(), expected_retryable, "{failure:?}");
        }
        assert_eq!(
            ServerHopFailure::from_code("server.join.fail.something-new"),
            ServerHopFailure::Unknown
        );
        assert_eq!(
            ServerHopFailure::from_code("WRONG-SERVER"),
            ServerHopFailure::WrongServer
        );
        assert_eq!(
            ServerHopFailure::from_code("DisconnectedDuringLoad"),
            ServerHopFailure::DisconnectedDuringLoad
        );
        assert_eq!(
            serde_json::to_string(&ServerHopFailure::PrivateLinkNoJoin).unwrap(),
            "\"private-link-no-join\""
        );
        assert_eq!(HopRole::from_key("main"), Some(HopRole::Main));
        assert_eq!(HopRole::from_key("searcher"), Some(HopRole::Searcher));
        assert_eq!(HopRole::from_key("fuzzy"), None);
        assert_eq!(HopRole::Searcher.key(), "searcher");
    }

    #[test]
    fn server_hop_disabled_night_and_max_hops_gates() {
        let mut ctl = ServerHopController::new(ServerHopConfig::default());
        assert_eq!(
            ctl.next_hop(T0, false),
            ServerHopDecision::Stopped {
                reason: ServerHopStopReason::Disabled
            }
        );

        let mut config = ServerHopConfig {
            enabled: true,
            stop_at_night: true,
            max_hops: 2,
            ..ServerHopConfig::default()
        };
        config.min_delay_between_hops_ms = 0;
        let mut ctl = ServerHopController::new(config);
        assert_eq!(
            ctl.next_hop(T0, true),
            ServerHopDecision::Stopped {
                reason: ServerHopStopReason::Night
            }
        );
        // Daytime: hop 1 and 2 are allowed, hop 3 is capped.
        assert!(matches!(
            ctl.next_hop(T0, false),
            ServerHopDecision::Hop { attempt: 1, .. }
        ));
        ctl.record_success(T0);
        assert!(matches!(
            ctl.next_hop(T0 + 1_000, false),
            ServerHopDecision::Hop { attempt: 2, .. }
        ));
        ctl.record_success(T0 + 1_000);
        assert_eq!(
            ctl.next_hop(T0 + 2_000, false),
            ServerHopDecision::Stopped {
                reason: ServerHopStopReason::MaxHopsReached { max: 2 }
            }
        );
        assert_eq!(ctl.hops_started(), 2);
        assert_eq!(ctl.hop_successes(), 2);
    }

    #[test]
    fn server_hop_rate_limit_and_inflight_tracking() {
        let config = ServerHopConfig {
            enabled: true,
            min_delay_between_hops_ms: 10_000,
            stop_at_night: false,
            ..ServerHopConfig::default()
        };
        let mut ctl = ServerHopController::new(config);
        assert_eq!(
            ctl.next_hop(T0, false),
            ServerHopDecision::Hop {
                attempt: 1,
                target: None
            }
        );
        assert!(ctl.is_awaiting_result());
        // A second request while the first is in flight is refused.
        assert_eq!(
            ctl.next_hop(T0 + 5_000, false),
            ServerHopDecision::AwaitingResult
        );
        ctl.record_success(T0 + 2_000);
        assert!(!ctl.is_awaiting_result());
        // Rate limit is measured from the hop start timestamp.
        assert_eq!(
            ctl.next_hop(T0 + 4_000, false),
            ServerHopDecision::RateLimited { wait_ms: 6_000 }
        );
        assert_eq!(
            ctl.next_hop(T0 + 10_000, false),
            ServerHopDecision::Hop {
                attempt: 2,
                target: None
            }
        );
        // Cancelling a reservation restores the attempt counter.
        ctl.record_success(T0 + 11_000);
        assert_eq!(
            ctl.next_hop(T0 + 20_000, false),
            ServerHopDecision::Hop {
                attempt: 3,
                target: None
            }
        );
        ctl.cancel_pending_hop();
        assert!(!ctl.is_awaiting_result());
        assert_eq!(ctl.hops_started(), 2);
        assert!(matches!(
            ctl.next_hop(T0 + 20_000, false),
            ServerHopDecision::Hop { attempt: 3, .. }
        ));
    }

    #[test]
    fn server_hop_failure_backoff_counters_and_consecutive_cap() {
        let config = ServerHopConfig {
            enabled: true,
            min_delay_between_hops_ms: 0,
            stop_at_night: false,
            base_backoff_ms: 1_000,
            max_backoff_ms: 3_500,
            max_consecutive_failures: 4,
            ..ServerHopConfig::default()
        };
        let mut ctl = ServerHopController::new(config);
        assert!(matches!(
            ctl.next_hop(T0, false),
            ServerHopDecision::Hop { .. }
        ));
        assert_eq!(ctl.record_failure(ServerHopFailure::ServerFull, T0), 1_000);
        assert_eq!(ctl.total_failures(), 1);
        assert_eq!(ctl.consecutive_failures(), 1);
        assert_eq!(ctl.failure_count(ServerHopFailure::ServerFull), 1);
        assert_eq!(ctl.last_failure(), Some(ServerHopFailure::ServerFull));
        assert_eq!(ctl.backoff_until_ms(), T0 + 1_000);
        // Backoff gate.
        assert_eq!(
            ctl.next_hop(T0 + 999, false),
            ServerHopDecision::Backoff { wait_ms: 1 }
        );
        // Second failure: 2s backoff.
        assert!(matches!(
            ctl.next_hop(T0 + 1_000, false),
            ServerHopDecision::Hop { attempt: 2, .. }
        ));
        assert_eq!(
            ctl.record_failure(ServerHopFailure::LoadTimeout, T0 + 1_000),
            2_000
        );
        // Third failure: 4s capped to 3.5s.
        assert!(matches!(
            ctl.next_hop(T0 + 3_000, false),
            ServerHopDecision::Hop { attempt: 3, .. }
        ));
        assert_eq!(
            ctl.record_failure(ServerHopFailure::HopTimeout, T0 + 3_000),
            3_500
        );
        // Fourth failure: cap again, then the consecutive cap stops hopping.
        assert!(matches!(
            ctl.next_hop(T0 + 6_500, false),
            ServerHopDecision::Hop { attempt: 4, .. }
        ));
        assert_eq!(
            ctl.record_failure(ServerHopFailure::HopTimeout, T0 + 6_500),
            3_500
        );
        assert_eq!(ctl.total_failures(), 4);
        assert_eq!(ctl.failure_count(ServerHopFailure::HopTimeout), 2);
        assert_eq!(ctl.failure_counts().len(), 3);
        assert_eq!(
            ctl.next_hop(T0 + 10_000, false),
            ServerHopDecision::Stopped {
                reason: ServerHopStopReason::MaxConsecutiveFailures { failures: 4 }
            }
        );
        // A success resets the consecutive counter and lets hopping continue.
        ctl.reset_failures();
        assert!(matches!(
            ctl.next_hop(T0 + 10_000, false),
            ServerHopDecision::Hop { attempt: 5, .. }
        ));
        ctl.record_success(T0 + 10_000);
        assert_eq!(ctl.consecutive_failures(), 0);
        assert_eq!(ctl.total_failures(), 4);
        assert_eq!(ctl.backoff_until_ms(), 0);
        let backoff = ctl.record_failure(ServerHopFailure::WrongServer, T0 + 11_000);
        assert_eq!(backoff, 1_000);
    }

    #[test]
    fn server_hop_target_verification_and_empty_server_logic() {
        let config = ServerHopConfig {
            enabled: true,
            join_empty: true,
            target_server: Some("job-abc123".to_owned()),
            ..ServerHopConfig::default()
        };
        let mut ctl = ServerHopController::new(config);
        assert_eq!(
            ctl.verify_joined_server("job-abc123"),
            JoinVerification::Match
        );
        assert_eq!(
            ctl.verify_joined_server(" JOB-ABC123 "),
            JoinVerification::Match
        );
        assert_eq!(
            ctl.verify_joined_server("job-other"),
            JoinVerification::WrongServer {
                expected: "job-abc123".to_owned(),
                observed: "job-other".to_owned()
            }
        );
        assert!(ctl.should_hop_for_empty(12));
        assert!(!ctl.should_hop_for_empty(0));
        assert_eq!(
            ctl.next_hop(T0, false),
            ServerHopDecision::Hop {
                attempt: 1,
                target: Some("job-abc123".to_owned())
            }
        );
        // Joining the wrong server is recorded as a WrongServer failure.
        assert_eq!(
            ctl.confirm_joined("job-other", T0 + 500),
            Err(ServerHopFailure::WrongServer)
        );
        assert_eq!(ctl.failure_count(ServerHopFailure::WrongServer), 1);
        assert!(!ctl.is_awaiting_result());
        // The default 20s rate limit is measured from the hop start at T0.
        assert_eq!(
            ctl.next_hop(T0 + 15_000, false),
            ServerHopDecision::RateLimited { wait_ms: 5_000 }
        );
        // Joining the right server after the rate limit records a success.
        assert!(matches!(
            ctl.next_hop(T0 + 20_000, false),
            ServerHopDecision::Hop { .. }
        ));
        assert_eq!(
            ctl.confirm_joined("job-abc123", T0 + 20_500),
            Ok(JoinVerification::Match)
        );
        assert_eq!(ctl.hop_successes(), 1);
        assert_eq!(ctl.consecutive_failures(), 0);

        // No target configured: verification is a no-op match.
        let mut plain = ServerHopController::new(ServerHopConfig {
            enabled: true,
            join_empty: false,
            ..ServerHopConfig::default()
        });
        assert_eq!(
            plain.verify_joined_server("anything"),
            JoinVerification::NoTarget
        );
        assert!(!plain.should_hop_for_empty(5));
        plain.record_failure(ServerHopFailure::Unknown, T0);
        assert_eq!(
            plain.confirm_joined("anything", T0 + 5_000),
            Ok(JoinVerification::NoTarget)
        );
    }

    // ----- Vic hop --------------------------------------------------------

    fn vic_controller(overrides: impl FnOnce(&mut VicHopConfig)) -> VicHopController {
        let mut config = VicHopConfig {
            enabled: true,
            ..VicHopConfig::default()
        };
        overrides(&mut config);
        VicHopController::new(config)
    }

    #[test]
    fn vic_disabled_returns_stopped_and_empty_inputs_error() {
        let mut disabled = VicHopController::new(VicHopConfig::default());
        assert_eq!(
            disabled.tick(T0, false),
            VicHopAction::Stopped {
                reason: VicHopStopReason::Disabled
            }
        );
        assert_eq!(
            disabled.on_vicious_detected("cactus", T0),
            VicHopAction::Stopped {
                reason: VicHopStopReason::Disabled
            }
        );
        assert_eq!(
            disabled.on_battle_started("cactus", T0),
            Err(VicHopError::Disabled)
        );
        assert_eq!(
            disabled.on_remote_detection("cactus", "srv", T0),
            Err(VicHopError::Disabled)
        );

        let mut ctl = vic_controller(|_| {});
        assert_eq!(
            ctl.on_battle_started("  ", T0),
            Err(VicHopError::EmptyField)
        );
        assert_eq!(
            ctl.on_remote_detection("", "srv", T0),
            Err(VicHopError::EmptyField)
        );
        assert_eq!(
            ctl.on_remote_detection("cactus", "  ", T0),
            Err(VicHopError::EmptyServer)
        );
        // Empty field on detection is ignored with a zero wait.
        assert_eq!(
            ctl.on_vicious_detected("   ", T0),
            VicHopAction::Wait { wait_ms: 0 }
        );
    }

    #[test]
    fn vic_search_rotation_and_search_timeout() {
        let mut ctl = vic_controller(|config| {
            config.search_timeout_secs = 10;
        });
        assert_eq!(
            ctl.tick(T0, false),
            VicHopAction::Search {
                field: "cactus".to_owned()
            }
        );
        assert!(matches!(ctl.phase(), VicHopPhase::Searching { field, .. } if field == "cactus"));
        assert_eq!(
            ctl.tick(T0 + 4_000, false),
            VicHopAction::Wait { wait_ms: 6_000 }
        );
        assert_eq!(
            ctl.tick(T0 + 10_000, false),
            VicHopAction::TimedOut {
                kind: VicTimeoutKind::Search
            }
        );
        assert_eq!(*ctl.phase(), VicHopPhase::Idle);
        // Next field in rotation.
        assert_eq!(
            ctl.tick(T0 + 10_001, false),
            VicHopAction::Search {
                field: "rose".to_owned()
            }
        );
        ctl.tick(T0 + 20_001, false);
        assert_eq!(
            ctl.tick(T0 + 20_002, false),
            VicHopAction::Search {
                field: "pine_tree".to_owned()
            }
        );
        ctl.tick(T0 + 30_002, false);
        assert_eq!(
            ctl.tick(T0 + 30_003, false),
            VicHopAction::Search {
                field: "mountain_top".to_owned()
            }
        );
        ctl.tick(T0 + 40_003, false);
        // Wraps back around to the first field.
        assert_eq!(
            ctl.tick(T0 + 40_004, false),
            VicHopAction::Search {
                field: "cactus".to_owned()
            }
        );
    }

    #[test]
    fn vic_detection_broadcast_battle_timeout_and_kill_counter() {
        let mut ctl = vic_controller(|config| {
            config.battle_timeout_secs = 30;
        });
        ctl.tick(T0, false);
        let detected = ctl.on_vicious_detected("rose", T0 + 1_000);
        assert_eq!(
            detected,
            VicHopAction::BroadcastDetection {
                field: "rose".to_owned(),
                message: "Vicious Bee Detected!".to_owned()
            }
        );
        assert!(matches!(ctl.phase(), VicHopPhase::Battling { field, .. } if field == "rose"));
        // A second detection during battle does not reset the timer.
        assert_eq!(
            ctl.on_vicious_detected("cactus", T0 + 20_000),
            VicHopAction::Wait { wait_ms: 0 }
        );
        assert_eq!(
            ctl.tick(T0 + 11_000, false),
            VicHopAction::Wait { wait_ms: 20_000 }
        );
        assert_eq!(
            ctl.tick(T0 + 31_000, false),
            VicHopAction::TimedOut {
                kind: VicTimeoutKind::Battle
            }
        );
        assert_eq!(*ctl.phase(), VicHopPhase::Idle);

        // A fresh battle that finishes with a kill increments both counters.
        let fight = ctl.on_battle_started("cactus", T0 + 40_000).unwrap();
        assert_eq!(
            fight,
            VicHopAction::Fight {
                field: "cactus".to_owned()
            }
        );
        assert_eq!(ctl.on_battle_finished(true, T0 + 50_000), 1);
        assert_eq!(ctl.local_vics(), 1);
        assert_eq!(ctl.lifetime_vics(), 1);
        assert_eq!(*ctl.phase(), VicHopPhase::Idle);
        // A failed battle ends the phase without counting a kill.
        ctl.on_battle_started("rose", T0 + 60_000).unwrap();
        assert_eq!(ctl.on_battle_finished(false, T0 + 61_000), 1);
        assert_eq!(ctl.lifetime_vics(), 1);
        assert_eq!(*ctl.phase(), VicHopPhase::Idle);
    }

    #[test]
    fn vic_remote_detection_join_timeout_dedupe_and_hive_claim() {
        let mut ctl = vic_controller(|config| {
            config.hop_timeout_secs = 20;
            config.claim_hive = true;
        });
        assert_eq!(
            ctl.on_remote_detection("rose", "server-1", T0),
            Ok(VicHopAction::JoinServer {
                server: "server-1".to_owned()
            })
        );
        assert!(matches!(ctl.phase(), VicHopPhase::Joining { server, .. } if server == "server-1"));
        // Same server while joining is deduped.
        assert_eq!(
            ctl.on_remote_detection("rose", "server-1", T0 + 1_000),
            Ok(VicHopAction::Wait { wait_ms: 0 })
        );
        assert_eq!(
            ctl.tick(T0 + 5_000, false),
            VicHopAction::Wait { wait_ms: 15_000 }
        );
        assert_eq!(
            ctl.tick(T0 + 20_000, false),
            VicHopAction::TimedOut {
                kind: VicTimeoutKind::Hop
            }
        );
        assert_eq!(*ctl.phase(), VicHopPhase::Idle);

        // Joining the server increments lifetime_servers and claims the hive once.
        assert_eq!(
            ctl.on_server_joined("server-1", T0 + 21_000),
            Some(VicHopAction::ClaimHive)
        );
        assert!(ctl.hive_claimed());
        assert_eq!(ctl.lifetime_servers(), 1);
        assert_eq!(*ctl.phase(), VicHopPhase::Idle);
        // Already-joined server is deduped.
        assert_eq!(
            ctl.on_remote_detection("rose", "server-1", T0 + 22_000),
            Ok(VicHopAction::Wait { wait_ms: 0 })
        );
        // A new server joins without claiming the hive again.
        assert_eq!(
            ctl.on_remote_detection("cactus", "server-2", T0 + 23_000),
            Ok(VicHopAction::JoinServer {
                server: "server-2".to_owned()
            })
        );
        assert_eq!(ctl.on_server_joined("server-2", T0 + 24_000), None);
        assert_eq!(ctl.lifetime_servers(), 2);
        // Forgetting a server allows rejoining it.
        assert!(ctl.forget_server("server-1"));
        assert!(!ctl.forget_server("server-1"));
        assert!(matches!(
            ctl.on_remote_detection("rose", "server-1", T0 + 25_000),
            Ok(VicHopAction::JoinServer { .. })
        ));
        ctl.clear_joined_servers();
        assert!(ctl.joined_servers.is_empty());
    }

    #[test]
    fn vic_remote_detection_ignored_while_battling() {
        let mut ctl = vic_controller(|_| {});
        ctl.on_vicious_detected("cactus", T0);
        assert_eq!(
            ctl.on_remote_detection("rose", "server-9", T0 + 500),
            Ok(VicHopAction::Wait { wait_ms: 0 })
        );
        assert!(matches!(ctl.phase(), VicHopPhase::Battling { .. }));
    }

    #[test]
    fn vic_night_detection_counts_once_per_night() {
        let mut ctl = vic_controller(|_| {});
        assert!(!ctl.observe_night(false));
        assert!(ctl.observe_night(true));
        assert_eq!(ctl.lifetime_nights(), 1);
        assert!(ctl.is_night());
        // Staying in night does not double count.
        assert!(!ctl.observe_night(true));
        assert_eq!(ctl.lifetime_nights(), 1);
        assert!(!ctl.observe_night(false));
        assert!(ctl.observe_night(true));
        assert_eq!(ctl.lifetime_nights(), 2);
        // tick feeds the same detection and counts a new night too.
        ctl.tick(T0, false);
        ctl.tick(T0 + 1, true);
        assert_eq!(ctl.lifetime_nights(), 3);
    }

    #[test]
    fn vic_limits_stop_by_vics_nights_and_servers() {
        let mut ctl = vic_controller(|config| {
            config.all_vics = 1;
            config.all_nights = 1;
            config.all_servers = 1;
        });
        // Night limit stops first if it triggers.
        assert_eq!(
            ctl.tick(T0, true),
            VicHopAction::Stopped {
                reason: VicHopStopReason::AllNightsReached { limit: 1 }
            }
        );
        // New controller: vic limit.
        let mut ctl = vic_controller(|config| {
            config.all_vics = 1;
        });
        ctl.on_battle_started("cactus", T0).unwrap();
        ctl.on_battle_finished(true, T0 + 1_000);
        assert_eq!(
            ctl.tick(T0 + 2_000, false),
            VicHopAction::Stopped {
                reason: VicHopStopReason::AllVicsReached { limit: 1 }
            }
        );
        // New controller: server limit.
        let mut ctl = vic_controller(|config| {
            config.all_servers = 2;
        });
        assert!(matches!(ctl.tick(T0, false), VicHopAction::Search { .. }));
        ctl.on_server_joined("s1", T0 + 10);
        ctl.on_server_joined("s2", T0 + 20);
        assert_eq!(
            ctl.tick(T0 + 30, false),
            VicHopAction::Stopped {
                reason: VicHopStopReason::AllServersReached { limit: 2 }
            }
        );
    }

    #[test]
    fn vic_and_mondo_configs_round_trip_with_expected_defaults() {
        let vic = VicHopConfig::default();
        assert_eq!(vic.role, HopRole::Main);
        assert_eq!(vic.hop_timeout_secs, 30);
        assert_eq!(vic.search_timeout_secs, 90);
        assert!(vic.fields.contains(&"cactus".to_owned()));
        assert!(!vic.enabled);
        let parsed: VicHopConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, vic);
        let round: VicHopConfig =
            serde_json::from_str(&serde_json::to_string(&vic).unwrap()).unwrap();
        assert_eq!(round, vic);

        let mondo = MondoHopConfig::default();
        assert_eq!(mondo.loot_seconds, 30);
        assert_eq!(mondo.spawn_minute, 15);
        assert!(!mondo.loot_ai);
        assert!(mondo.loot_priority.is_empty());
        let parsed: MondoHopConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, mondo);

        let hop = ServerHopConfig::default();
        assert!(!hop.enabled);
        assert_eq!(hop.max_hops, 0);
        assert!(hop.stop_at_night);
        assert!(!hop.join_empty);
        assert_eq!(
            hop.min_delay_between_hops_ms,
            DEFAULT_MIN_DELAY_BETWEEN_HOPS_MS
        );
        let parsed: ServerHopConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, hop);
    }

    // ----- Mondo hop ------------------------------------------------------

    /// 2026-01-01T00:00:00Z in milliseconds.
    const HOUR_START_MS: i64 = 1_767_225_600_000;
    const MINUTE_MS: i64 = 60_000;

    fn mondo_controller(overrides: impl FnOnce(&mut MondoHopConfig)) -> MondoHopController {
        let mut config = MondoHopConfig {
            enabled: true,
            loot_ai: true,
            loot_priority: vec!["egg".to_owned(), "strawberry".to_owned()],
            ..MondoHopConfig::default()
        };
        overrides(&mut config);
        MondoHopController::new(config)
    }

    #[test]
    fn mondo_disabled_returns_stopped() {
        let mut ctl = MondoHopController::new(MondoHopConfig::default());
        assert_eq!(
            ctl.tick(HOUR_START_MS),
            MondoHopAction::Stopped {
                reason: MondoHopStopReason::Disabled
            }
        );
        assert_eq!(
            ctl.on_mondo_detected(HOUR_START_MS),
            MondoHopAction::Stopped {
                reason: MondoHopStopReason::Disabled
            }
        );
        assert_eq!(
            ctl.on_mondo_killed(HOUR_START_MS),
            MondoHopAction::Stopped {
                reason: MondoHopStopReason::Disabled
            }
        );
        assert_eq!(
            ctl.on_server_joined(HOUR_START_MS),
            MondoHopAction::Stopped {
                reason: MondoHopStopReason::Disabled
            }
        );
    }

    #[test]
    fn mondo_minute_of_hour_window_timer() {
        let mut ctl = mondo_controller(|_| {});
        // Spawn is at :15:00, window opens at :14:30 and closes at :18:00.
        let at_14_00 = HOUR_START_MS + 14 * MINUTE_MS;
        let window = ctl.window_at(at_14_00);
        assert!(!window.in_window);
        assert_eq!(window.spawn_at_ms, HOUR_START_MS + 15 * MINUTE_MS);
        assert_eq!(
            window.window_opens_ms,
            HOUR_START_MS + 15 * MINUTE_MS - 30_000
        );
        assert_eq!(
            window.window_closes_ms,
            HOUR_START_MS + 15 * MINUTE_MS + 180_000
        );
        assert_eq!(ctl.ms_until_window_opens(at_14_00), 30_000);
        assert_eq!(
            ctl.tick(at_14_00),
            MondoHopAction::WaitForMondo { wait_ms: 30_000 }
        );

        // Inside the window: join.
        let at_14_40 = HOUR_START_MS + 14 * MINUTE_MS + 40_000;
        let window = ctl.window_at(at_14_40);
        assert!(window.in_window);
        assert_eq!(ctl.ms_until_window_opens(at_14_40), 0);
        assert_eq!(ctl.tick(at_14_40), MondoHopAction::JoinMondoServer);

        // After the window closes the next hour's window is targeted.
        let at_19_00 = HOUR_START_MS + 19 * MINUTE_MS;
        let window = ctl.window_at(at_19_00);
        assert!(!window.in_window);
        assert_eq!(
            window.spawn_at_ms,
            HOUR_START_MS + 60 * MINUTE_MS + 15 * MINUTE_MS
        );
        assert_eq!(
            window.window_opens_ms,
            HOUR_START_MS + 60 * MINUTE_MS + 15 * MINUTE_MS - 30_000
        );
        assert_eq!(
            ctl.tick(at_19_00),
            MondoHopAction::WaitForMondo {
                wait_ms: 55 * MINUTE_MS + 30_000
            }
        );
    }

    #[test]
    fn mondo_join_wait_kill_loot_finish_cycle() {
        let mut ctl = mondo_controller(|config| {
            config.loot_seconds = 10;
            config.kill_timeout_secs = 60;
        });
        let join_at = HOUR_START_MS + 14 * MINUTE_MS + 40_000;
        assert_eq!(ctl.tick(join_at), MondoHopAction::JoinMondoServer);
        assert_eq!(ctl.lifetime_servers(), 0);
        // Server joined: count it and wait for the spawn at :15:00 (20s later).
        assert_eq!(
            ctl.on_server_joined(join_at),
            MondoHopAction::WaitForMondo { wait_ms: 20_000 }
        );
        assert_eq!(ctl.lifetime_servers(), 1);
        assert!(matches!(ctl.phase(), MondoHopPhase::WaitingForSpawn { .. }));
        // Waiting before spawn reports time until spawn.
        assert_eq!(
            ctl.tick(join_at + 5_000),
            MondoHopAction::WaitForMondo { wait_ms: 15_000 }
        );
        // After spawn, tick waits for the remainder of the window.
        let after_spawn = HOUR_START_MS + 15 * MINUTE_MS + 10_000;
        assert_eq!(
            ctl.tick(after_spawn),
            MondoHopAction::WaitForMondo { wait_ms: 170_000 }
        );
        // Detection → kill.
        assert_eq!(ctl.on_mondo_detected(after_spawn), MondoHopAction::Kill);
        assert!(matches!(ctl.phase(), MondoHopPhase::Killing { .. }));
        // Duplicate detection is ignored during the kill.
        assert_eq!(
            ctl.on_mondo_detected(after_spawn + 1_000),
            MondoHopAction::Idle
        );
        assert_eq!(ctl.tick(after_spawn + 5_000), MondoHopAction::Idle);
        // Kill finishes → loot action with configured parameters.
        let killed_at = after_spawn + 20_000;
        assert_eq!(
            ctl.on_mondo_killed(killed_at),
            MondoHopAction::Loot {
                seconds: 10,
                use_ai: true,
                priority: vec!["egg".to_owned(), "strawberry".to_owned()]
            }
        );
        assert!(matches!(ctl.phase(), MondoHopPhase::Looting { .. }));
        assert_eq!(ctl.on_mondo_killed(killed_at + 100), MondoHopAction::Idle);
        assert_eq!(ctl.tick(killed_at + 9_999), MondoHopAction::Idle);
        assert_eq!(
            ctl.tick(killed_at + 10_000),
            MondoHopAction::LootingFinished
        );
        assert_eq!(ctl.lifetime_mondos(), 1);
        assert_eq!(ctl.local_mondos(), 1);
        assert_eq!(*ctl.phase(), MondoHopPhase::Idle);
        // After loot, the phase is Idle; the window is still open until :18:00.
        assert_eq!(
            ctl.tick(killed_at + 10_001),
            MondoHopAction::JoinMondoServer
        );
    }

    #[test]
    fn mondo_window_miss_and_kill_timeout_return_leave_server() {
        let mut ctl = mondo_controller(|config| {
            config.kill_timeout_secs = 30;
        });
        let join_at = HOUR_START_MS + 14 * MINUTE_MS + 40_000;
        ctl.on_server_joined(join_at);
        // The window closes at :18:00 without a Mondo detection.
        let close_at = HOUR_START_MS + 15 * MINUTE_MS + 180_000;
        assert_eq!(
            ctl.tick(close_at + 1),
            MondoHopAction::LeaveServer { missed: true }
        );
        assert_eq!(*ctl.phase(), MondoHopPhase::Idle);
        assert_eq!(ctl.lifetime_mondos(), 0);
        assert_eq!(ctl.lifetime_servers(), 1);

        // Kill timeout path.
        ctl.on_server_joined(close_at + 2);
        ctl.on_mondo_detected(close_at + 3);
        assert_eq!(ctl.tick(close_at + 3 + 29_999), MondoHopAction::Idle);
        assert_eq!(
            ctl.tick(close_at + 3 + 30_000),
            MondoHopAction::LeaveServer { missed: false }
        );
        assert_eq!(*ctl.phase(), MondoHopPhase::Idle);
    }

    #[test]
    fn mondo_kill_without_prior_wait_is_accepted() {
        // A detection/kill in Idle still transitions properly.
        let mut ctl = mondo_controller(|_| {});
        assert_eq!(ctl.on_mondo_detected(HOUR_START_MS), MondoHopAction::Kill);
        assert!(matches!(ctl.phase(), MondoHopPhase::Killing { .. }));
        assert!(matches!(
            ctl.on_mondo_killed(HOUR_START_MS + 5_000),
            MondoHopAction::Loot { .. }
        ));
    }

    #[test]
    fn mondo_loot_priority_filter_orders_and_dedupes() {
        let ctl = mondo_controller(|config| {
            config.loot_priority = vec![
                "Strawberry".to_owned(),
                "egg".to_owned(),
                "missing".to_owned(),
            ];
        });
        let available = ["honey", "egg", "pollen", "strawberry", "nectar"];
        assert_eq!(
            ctl.filter_loot(&available),
            vec!["strawberry", "egg", "honey", "pollen", "nectar"]
        );
        // Items are never duplicated even if the priority list repeats them.
        let ctl = mondo_controller(|config| {
            config.loot_priority = vec!["egg".to_owned(), "EGG".to_owned()];
        });
        assert_eq!(
            ctl.filter_loot(&available),
            vec!["egg", "honey", "pollen", "strawberry", "nectar"]
        );
        // Empty priority leaves the order untouched.
        let ctl = mondo_controller(|config| {
            config.loot_priority.clear();
        });
        assert_eq!(ctl.filter_loot(&available), available.to_vec());
    }

    #[test]
    fn server_hop_failure_counts_serialize_in_maps() {
        let mut counts: BTreeMap<ServerHopFailure, u32> = BTreeMap::new();
        counts.insert(ServerHopFailure::JoinDenied, 2);
        counts.insert(ServerHopFailure::CaptureFailed, 1);
        let json = serde_json::to_string(&counts).unwrap();
        let parsed: BTreeMap<ServerHopFailure, u32> = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, counts);
    }
}
