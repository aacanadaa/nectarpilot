//! Memory Match solver and state machine (Wave 2).
//!
//! The solver drives a full memory-match board read loop:
//!
//! * [`MemoryMatchTier`] describes the board grid, pair count, maximum turn
//!   (mismatch) budget, and the post-game cooldown for each table.
//! * [`MemoryMatchState`] tracks the tiles ([`TileState`]), turns used, retry
//!   budget, cooldown, loot filters (`disabled_loot` / `high_priority_loot`),
//!   and stuck-grid detection.
//! * [`MemoryMatchSolver`] emits one [`MemoryMatchMove`] per call. A turn
//!   consists of a first pick followed by a second pick; matching pairs do not
//!   consume a turn while a mismatch increments the turn counter (concentration
//!   style, matching the "max turns" budget of each tier).
//!
//! Solver priorities for the first pick of a turn:
//!
//! 1. A known matching pair (from tiles seen on previous turns), with
//!    `high_priority_loot` pairs first and `disabled_loot` pairs skipped.
//! 2. On the final turn (`turns_left == 1`) with no known pair, a gamble on a
//!    remembered single `high_priority_loot` tile ([`MemoryMatchMove::GambleFirstPick`]).
//! 3. Otherwise an unexplored tile.
//!
//! For the second pick: match the known twin when the first reveal matches
//! memory (unless the item is disabled loot, in which case the solver
//! deliberately explores an unknown tile); otherwise explore an unknown tile.
//!
//! Recovery outcomes: [`MemoryMatchMove::WaitCooldown`] while a cooldown is
//! active, [`MemoryMatchMove::ResetGrid`] when the grid closed during a reveal
//! or the board is stuck, and [`MemoryMatchMove::Retry`] while retries remain.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

/// Default retry budget per Memory Match attempt.
pub const DEFAULT_MAX_RETRIES: u32 = 3;
/// Default consecutive unchanged-grid observations before declaring the grid
/// stuck.
pub const DEFAULT_MAX_STUCK_OBSERVATIONS: u32 = 5;

/// Memory Match table tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryMatchTier {
    Basic,
    Extreme,
    Winter,
    Mega,
}

impl MemoryMatchTier {
    /// All tiers in canonical order.
    pub const ALL: [MemoryMatchTier; 4] = [
        MemoryMatchTier::Basic,
        MemoryMatchTier::Extreme,
        MemoryMatchTier::Winter,
        MemoryMatchTier::Mega,
    ];

    /// All tiers in canonical order.
    pub fn all() -> &'static [MemoryMatchTier] {
        &Self::ALL
    }

    /// Stable configuration key.
    pub const fn key(self) -> &'static str {
        match self {
            MemoryMatchTier::Basic => "basic",
            MemoryMatchTier::Extreme => "extreme",
            MemoryMatchTier::Winter => "winter",
            MemoryMatchTier::Mega => "mega",
        }
    }

    /// Parse a configuration key.
    pub fn from_key(raw: &str) -> Option<Self> {
        let key = raw.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|tier| tier.key() == key)
    }

    /// Board row count.
    pub const fn rows(self) -> usize {
        match self {
            MemoryMatchTier::Basic => 4,
            MemoryMatchTier::Extreme => 4,
            MemoryMatchTier::Winter => 4,
            MemoryMatchTier::Mega => 5,
        }
    }

    /// Board column count.
    pub const fn cols(self) -> usize {
        match self {
            MemoryMatchTier::Basic => 4,
            MemoryMatchTier::Extreme => 6,
            MemoryMatchTier::Winter => 7,
            MemoryMatchTier::Mega => 6,
        }
    }

    /// Total number of tiles on the board.
    pub const fn tile_count(self) -> usize {
        self.rows() * self.cols()
    }

    /// Number of matching pairs (half the tiles).
    pub const fn pairs(self) -> usize {
        self.tile_count() / 2
    }

    /// Maximum number of mismatched turns allowed per attempt.
    pub const fn max_turns(self) -> u32 {
        match self {
            MemoryMatchTier::Basic => 10,
            MemoryMatchTier::Extreme => 14,
            MemoryMatchTier::Winter => 16,
            MemoryMatchTier::Mega => 18,
        }
    }

    /// Clean-room default cooldown after an attempt finishes, in seconds.
    pub const fn cooldown_secs(self) -> u64 {
        match self {
            MemoryMatchTier::Basic => 600,
            MemoryMatchTier::Extreme => 900,
            MemoryMatchTier::Winter => 1_200,
            MemoryMatchTier::Mega => 1_800,
        }
    }

    /// Convert `(row, col)` to a row-major tile index, validating bounds.
    pub fn index(self, row: usize, col: usize) -> Option<usize> {
        if row < self.rows() && col < self.cols() {
            Some(row * self.cols() + col)
        } else {
            None
        }
    }

    /// Convert a tile index back to `(row, col)`.
    pub fn row_col(self, index: usize) -> Option<(usize, usize)> {
        if index < self.tile_count() {
            Some((index / self.cols(), index % self.cols()))
        } else {
            None
        }
    }
}

/// State of a single board tile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TileState {
    /// Face down, no current reveal.
    Closed,
    /// Currently face up (first pick of a turn).
    Revealed { item_id: String, confidence: f32 },
    /// Permanently matched and removed from play.
    Matched { item_id: String },
}

impl TileState {
    /// True when the tile is matched.
    pub fn is_matched(&self) -> bool {
        matches!(self, TileState::Matched { .. })
    }

    /// True when the tile is face down and unmatched.
    pub fn is_closed(&self) -> bool {
        matches!(self, TileState::Closed)
    }

    /// True when the tile is currently revealed.
    pub fn is_revealed(&self) -> bool {
        matches!(self, TileState::Revealed { .. })
    }

    /// Item id if the tile is revealed or matched.
    pub fn item_id(&self) -> Option<&str> {
        match self {
            TileState::Closed => None,
            TileState::Revealed { item_id, .. } | TileState::Matched { item_id } => {
                Some(item_id.as_str())
            }
        }
    }
}

/// Why the solver is asking for the board to be reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetReason {
    /// The grid closed (menu dismissed, or closed during a reveal).
    GridClosed,
    /// The grid stayed unchanged for too many observations.
    Stuck,
}

/// A single step chosen by [`MemoryMatchSolver::next_move`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoryMatchMove {
    /// Flip `tile` as the first pick of a turn.
    FirstPick { tile: usize },
    /// Flip `tile` as the second pick of the current turn.
    SecondPick { tile: usize },
    /// Final-turn high-priority gamble: flip the remembered `tile` (a single
    /// `high_priority_loot` item) first and then explore an unknown twin.
    GambleFirstPick { tile: usize, item_id: String },
    /// The tier cooldown is still active.
    WaitCooldown { remaining_ms: i64 },
    /// The grid closed or got stuck: close/reopen and resynchronize.
    ResetGrid { reason: ResetReason },
    /// The turn budget is exhausted; retry the attempt (`begin_retry`).
    Retry { attempt: u32 },
    /// Nothing to do (board cleared or no legal move).
    Idle,
}

/// Result of the second pick of a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondPickOutcome {
    /// The second pick matched the first; both tiles are now matched and no
    /// turn was consumed.
    Matched,
    /// The second pick did not match; both tiles closed, the turn counter
    /// incremented, and both locations are remembered.
    Mismatch,
}

/// Errors produced by solver observations.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MemoryMatchError {
    /// The grid is not open.
    #[error("memory match grid is closed")]
    GridClosed,
    /// Tile index out of range.
    #[error("tile index {tile} is out of bounds for a {tile_count}-tile board")]
    TileOutOfBounds { tile: usize, tile_count: usize },
    /// Tile was already matched.
    #[error("tile {0} is already matched")]
    TileAlreadyMatched(usize),
    /// The second pick referenced the first pick tile.
    #[error("tile {0} is already the pending first pick")]
    InvalidSecondPick(usize),
    /// `observe_first_pick` was called while a first pick is still pending.
    #[error("a first pick is already pending")]
    FirstPickAlreadyPending,
    /// `observe_second_pick` was called without a first pick.
    #[error("no first pick is pending")]
    NoPendingFirstPick,
    /// Item id was empty.
    #[error("item id must not be empty")]
    EmptyItemId,
    /// `begin_retry` was called with no retries remaining.
    #[error("no retries remaining")]
    RetriesExhausted,
}

/// Mutable Memory Match board state (without solver memory).
#[derive(Debug, Clone)]
pub struct MemoryMatchState {
    tier: MemoryMatchTier,
    tiles: Vec<TileState>,
    turns_used: u32,
    retry: u32,
    max_retries: u32,
    pairs_found: u32,
    cooldown_until_ms: Option<i64>,
    disabled_loot: Vec<String>,
    high_priority_loot: Vec<String>,
    grid_open: bool,
    reset_reason: Option<ResetReason>,
    stuck_observations: u32,
    max_stuck_observations: u32,
    last_signature: Option<u64>,
    now_ms: i64,
}

impl MemoryMatchState {
    /// Create an idle, closed state for `tier`.
    pub fn new(tier: MemoryMatchTier) -> Self {
        Self {
            tier,
            tiles: vec![TileState::Closed; tier.tile_count()],
            turns_used: 0,
            retry: 0,
            max_retries: DEFAULT_MAX_RETRIES,
            pairs_found: 0,
            cooldown_until_ms: None,
            disabled_loot: Vec::new(),
            high_priority_loot: Vec::new(),
            grid_open: false,
            reset_reason: Some(ResetReason::GridClosed),
            stuck_observations: 0,
            max_stuck_observations: DEFAULT_MAX_STUCK_OBSERVATIONS,
            last_signature: None,
            now_ms: 0,
        }
    }

    /// Board tier.
    pub fn tier(&self) -> MemoryMatchTier {
        self.tier
    }

    /// All tile states (row-major).
    pub fn tiles(&self) -> &[TileState] {
        &self.tiles
    }

    /// Tile state by index.
    pub fn tile(&self, index: usize) -> Option<&TileState> {
        self.tiles.get(index)
    }

    /// Configure the loot filter lists. `disabled_loot` items are never
    /// matched on purpose; `high_priority_loot` items are prioritized.
    pub fn set_loot_lists(
        &mut self,
        disabled: impl IntoIterator<Item = String>,
        high_priority: impl IntoIterator<Item = String>,
    ) {
        self.disabled_loot = disabled
            .into_iter()
            .map(|item| item.trim().to_ascii_lowercase())
            .filter(|item| !item.is_empty())
            .collect();
        self.high_priority_loot = high_priority
            .into_iter()
            .map(|item| item.trim().to_ascii_lowercase())
            .filter(|item| !item.is_empty())
            .collect();
    }

    /// Disabled loot list (lowercase).
    pub fn disabled_loot(&self) -> &[String] {
        &self.disabled_loot
    }

    /// High priority loot list (lowercase).
    pub fn high_priority_loot(&self) -> &[String] {
        &self.high_priority_loot
    }

    fn loot_matches(list: &[String], item_id: &str) -> bool {
        let needle = item_id.trim();
        !needle.is_empty() && list.iter().any(|entry| entry.eq_ignore_ascii_case(needle))
    }

    /// True when `item_id` is in the disabled loot list.
    pub fn is_disabled(&self, item_id: &str) -> bool {
        Self::loot_matches(&self.disabled_loot, item_id)
    }

    /// True when `item_id` is in the high priority loot list.
    pub fn is_high_priority(&self, item_id: &str) -> bool {
        Self::loot_matches(&self.high_priority_loot, item_id)
    }

    /// Turns (mismatches) consumed so far in this attempt.
    pub fn turns_used(&self) -> u32 {
        self.turns_used
    }

    /// Turns remaining in this attempt.
    pub fn turns_left(&self) -> u32 {
        self.tier.max_turns().saturating_sub(self.turns_used)
    }

    /// Retries consumed so far (persists across `open_grid` only until reset).
    pub fn retry(&self) -> u32 {
        self.retry
    }

    /// Retry budget.
    pub fn max_retries(&self) -> u32 {
        self.max_retries
    }

    /// Override the retry budget.
    pub fn set_max_retries(&mut self, max_retries: u32) {
        self.max_retries = max_retries;
    }

    /// Pairs matched in the current attempt.
    pub fn pairs_found(&self) -> u32 {
        self.pairs_found
    }

    /// Pairs still unmatched in the current attempt.
    pub fn pairs_remaining(&self) -> u32 {
        (self.tier.pairs() as u32).saturating_sub(self.pairs_found)
    }

    /// Cooldown deadline in milliseconds, if one is active or pending.
    pub fn cooldown_until_ms(&self) -> Option<i64> {
        self.cooldown_until_ms
    }

    /// Current solver clock.
    pub fn now_ms(&self) -> i64 {
        self.now_ms
    }

    /// Whether the grid is currently open.
    pub fn grid_open(&self) -> bool {
        self.grid_open
    }

    /// Pending reset reason, if the grid is not open.
    pub fn reset_reason(&self) -> Option<ResetReason> {
        self.reset_reason
    }

    /// True when repeated unchanged-grid observations declared the grid stuck.
    pub fn is_stuck(&self) -> bool {
        self.stuck_observations >= self.max_stuck_observations
    }

    /// Consecutive unchanged-grid observations.
    pub fn stuck_observations(&self) -> u32 {
        self.stuck_observations
    }

    /// Open the grid with a fresh board: clears tiles, turn counter, retry
    /// counter, stuck detection, and any active cooldown.
    pub fn open_grid(&mut self, now_ms: i64) {
        self.now_ms = now_ms;
        self.tiles = vec![TileState::Closed; self.tier.tile_count()];
        self.turns_used = 0;
        self.retry = 0;
        self.pairs_found = 0;
        self.cooldown_until_ms = None;
        self.grid_open = true;
        self.reset_reason = None;
        self.stuck_observations = 0;
        self.last_signature = None;
    }

    /// Close the grid (menu dismissed or capture lost). Returns whether the
    /// grid was open before closing.
    pub fn close_grid(&mut self) -> bool {
        let was_open = self.grid_open;
        self.grid_open = false;
        self.reset_reason = Some(ResetReason::GridClosed);
        was_open
    }

    /// Start a cooldown lasting `remaining_ms` from the current clock.
    pub fn enter_cooldown(&mut self, remaining_ms: u64) {
        let remaining = i64::try_from(remaining_ms).unwrap_or(i64::MAX);
        self.cooldown_until_ms = Some(self.now_ms.saturating_add(remaining));
    }

    /// Advance the internal clock without changing board state.
    pub fn set_now(&mut self, now_ms: i64) {
        self.now_ms = now_ms;
    }

    /// Begin a retry after the turn budget was exhausted. Resets the board and
    /// clears memory (the new attempt has a fresh board). Returns
    /// [`MemoryMatchError::RetriesExhausted`] and starts the tier cooldown
    /// when the retry budget is spent.
    pub fn begin_retry(&mut self, now_ms: i64) -> Result<(), MemoryMatchError> {
        self.now_ms = now_ms;
        if self.retry >= self.max_retries {
            self.exhaust_attempt();
            return Err(MemoryMatchError::RetriesExhausted);
        }
        self.retry = self.retry.saturating_add(1);
        self.tiles = vec![TileState::Closed; self.tier.tile_count()];
        self.turns_used = 0;
        self.pairs_found = 0;
        self.cooldown_until_ms = None;
        self.grid_open = true;
        self.reset_reason = None;
        self.stuck_observations = 0;
        self.last_signature = None;
        Ok(())
    }

    /// Close the grid and start the full tier cooldown because the retry
    /// budget is spent.
    pub fn exhaust_attempt(&mut self) {
        self.grid_open = false;
        self.reset_reason = Some(ResetReason::GridClosed);
        let cooldown_ms = self.tier.cooldown_secs().saturating_mul(1_000);
        self.cooldown_until_ms = Some(
            self.now_ms
                .saturating_add(i64::try_from(cooldown_ms).unwrap_or(i64::MAX)),
        );
    }

    /// Observe a grid signature. Identical consecutive signatures accumulate
    /// stuck observations; a different signature resets the counter. Returns
    /// the current stuck status.
    pub fn observe_grid(&mut self, signature: u64) -> bool {
        if self.last_signature == Some(signature) {
            self.stuck_observations = self.stuck_observations.saturating_add(1);
        } else {
            self.last_signature = Some(signature);
            self.stuck_observations = 1;
        }
        if self.is_stuck() {
            self.reset_reason = Some(ResetReason::Stuck);
            self.grid_open = false;
        }
        self.is_stuck()
    }

    fn reset_tile(&mut self, index: usize) {
        if let Some(tile) = self.tiles.get_mut(index) {
            *tile = TileState::Closed;
        }
    }

    fn matched_count(&self) -> usize {
        self.tiles.iter().filter(|t| t.is_matched()).count()
    }
}

/// Memory Match solver holding remembered tile locations and turn state.
#[derive(Debug, Clone)]
pub struct MemoryMatchSolver {
    state: MemoryMatchState,
    /// Locations of closed unmatched tiles seen on earlier turns.
    remembered: BTreeMap<usize, String>,
    active_first: Option<usize>,
    active_first_item: Option<String>,
}

impl MemoryMatchSolver {
    /// Create a solver for `tier` with the default loot lists.
    pub fn new(tier: MemoryMatchTier) -> Self {
        Self {
            state: MemoryMatchState::new(tier),
            remembered: BTreeMap::new(),
            active_first: None,
            active_first_item: None,
        }
    }

    /// Create a solver wrapping an existing state (e.g. hydrated from runtime
    /// state). Solver memory starts empty.
    pub fn with_state(state: MemoryMatchState) -> Self {
        Self {
            state,
            remembered: BTreeMap::new(),
            active_first: None,
            active_first_item: None,
        }
    }

    /// Read-only state access.
    pub fn state(&self) -> &MemoryMatchState {
        &self.state
    }

    /// Mutable state access (e.g. loot list updates, clock advances).
    pub fn state_mut(&mut self) -> &mut MemoryMatchState {
        &mut self.state
    }

    /// Remembered closed tile locations (tile index → item id).
    pub fn remembered(&self) -> &BTreeMap<usize, String> {
        &self.remembered
    }

    /// Tile index of the pending first pick, if a turn is in progress.
    pub fn pending_first(&self) -> Option<usize> {
        self.active_first
    }

    /// Configure loot priority lists (forwards to the state).
    pub fn set_loot_lists(
        &mut self,
        disabled: impl IntoIterator<Item = String>,
        high_priority: impl IntoIterator<Item = String>,
    ) {
        self.state.set_loot_lists(disabled, high_priority);
    }

    /// Open the grid with a fresh board and clear solver memory.
    pub fn open_grid(&mut self, now_ms: i64) {
        self.state.open_grid(now_ms);
        self.remembered.clear();
        self.active_first = None;
        self.active_first_item = None;
    }

    /// Retry the attempt after the turn budget was exhausted. Clears memory
    /// when the retry is accepted.
    pub fn begin_retry(&mut self, now_ms: i64) -> Result<(), MemoryMatchError> {
        let result = self.state.begin_retry(now_ms);
        if result.is_ok() {
            self.remembered.clear();
            self.active_first = None;
            self.active_first_item = None;
        }
        result
    }

    /// Close the grid (e.g. menu dismissed during a reveal). Any pending
    /// reveal is discarded so the next move asks for a grid reset.
    pub fn close_grid(&mut self) -> bool {
        let was_open = self.state.close_grid();
        self.active_first = None;
        self.active_first_item = None;
        was_open
    }

    /// Start a cooldown lasting `remaining_ms` from the current clock.
    pub fn enter_cooldown(&mut self, remaining_ms: u64) {
        self.state.enter_cooldown(remaining_ms);
    }

    /// Advance the solver clock (used for cooldown checks).
    pub fn set_now(&mut self, now_ms: i64) {
        self.state.set_now(now_ms);
    }

    /// Feed a grid signature observation for stuck detection. Returns true
    /// when the grid is declared stuck.
    pub fn record_grid_observation(&mut self, signature: u64) -> bool {
        self.state.observe_grid(signature)
    }

    fn ensure_open_and_in_bounds(&self, tile: usize) -> Result<(), MemoryMatchError> {
        if !self.state.grid_open {
            return Err(MemoryMatchError::GridClosed);
        }
        if tile >= self.state.tiles.len() {
            return Err(MemoryMatchError::TileOutOfBounds {
                tile,
                tile_count: self.state.tiles.len(),
            });
        }
        if self.state.tiles[tile].is_matched() {
            return Err(MemoryMatchError::TileAlreadyMatched(tile));
        }
        Ok(())
    }

    /// Report the outcome of the first pick of a turn. The tile becomes
    /// [`TileState::Revealed`]; the next [`Self::next_move`] chooses the
    /// second pick.
    pub fn observe_first_pick(
        &mut self,
        tile: usize,
        item_id: &str,
        confidence: f32,
    ) -> Result<(), MemoryMatchError> {
        self.ensure_open_and_in_bounds(tile)?;
        if self.active_first.is_some() {
            return Err(MemoryMatchError::FirstPickAlreadyPending);
        }
        let trimmed = item_id.trim();
        if trimmed.is_empty() {
            return Err(MemoryMatchError::EmptyItemId);
        }
        self.state.tiles[tile] = TileState::Revealed {
            item_id: trimmed.to_owned(),
            confidence,
        };
        self.active_first = Some(tile);
        self.active_first_item = Some(trimmed.to_owned());
        Ok(())
    }

    /// Report the outcome of the second pick of a turn.
    ///
    /// * Matching items mark both tiles [`TileState::Matched`], remove them
    ///   from memory, and do **not** consume a turn.
    /// * Different items close both tiles, remember both locations, and
    ///   consume one turn.
    pub fn observe_second_pick(
        &mut self,
        tile: usize,
        item_id: &str,
        confidence: f32,
    ) -> Result<SecondPickOutcome, MemoryMatchError> {
        self.ensure_open_and_in_bounds(tile)?;
        let Some(first) = self.active_first else {
            return Err(MemoryMatchError::NoPendingFirstPick);
        };
        let Some(first_item) = self.active_first_item.clone() else {
            return Err(MemoryMatchError::NoPendingFirstPick);
        };
        if tile == first {
            return Err(MemoryMatchError::InvalidSecondPick(tile));
        }
        let trimmed = item_id.trim();
        if trimmed.is_empty() {
            return Err(MemoryMatchError::EmptyItemId);
        }
        if first_item.eq_ignore_ascii_case(trimmed) {
            let canonical = self
                .state
                .tiles
                .get(first)
                .and_then(TileState::item_id)
                .map(str::to_owned)
                .unwrap_or(first_item);
            self.state.tiles[first] = TileState::Matched {
                item_id: canonical.clone(),
            };
            self.state.tiles[tile] = TileState::Matched { item_id: canonical };
            self.remembered.remove(&first);
            self.remembered.remove(&tile);
            self.state.pairs_found = self.state.pairs_found.saturating_add(1);
            self.active_first = None;
            self.active_first_item = None;
            Ok(SecondPickOutcome::Matched)
        } else {
            self.state.reset_tile(first);
            self.state.reset_tile(tile);
            self.remembered.insert(first, first_item);
            self.remembered.insert(tile, trimmed.to_owned());
            let _ = confidence;
            self.state.turns_used = self.state.turns_used.saturating_add(1);
            self.active_first = None;
            self.active_first_item = None;
            Ok(SecondPickOutcome::Mismatch)
        }
    }

    fn is_available_closed(&self, tile: usize) -> bool {
        self.state.tiles.get(tile).is_some_and(TileState::is_closed)
    }

    /// Remembered twin of `item` that is still closed and not `exclude`.
    fn remembered_twin(&self, item: &str, exclude: usize) -> Option<usize> {
        self.remembered
            .iter()
            .find(|(index, remembered_item)| {
                **index != exclude
                    && remembered_item.eq_ignore_ascii_case(item)
                    && self.is_available_closed(**index)
            })
            .map(|(index, _)| *index)
    }

    /// Known matching pairs from memory, excluding disabled loot. High
    /// priority pairs come first, then lower tile indices.
    fn known_pairs(&self) -> Vec<(usize, usize, String)> {
        let mut grouped: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (index, item) in &self.remembered {
            if !self.is_available_closed(*index) || self.state.is_disabled(item) {
                continue;
            }
            grouped
                .entry(item.to_ascii_lowercase())
                .or_default()
                .push(*index);
        }
        let mut pairs: Vec<(usize, usize, String)> = Vec::new();
        for indices in grouped.values_mut() {
            indices.sort_unstable();
            let mut cursor = 0;
            while cursor + 1 < indices.len() {
                let first = indices[cursor];
                let second = indices[cursor + 1];
                if let Some(item) = self.remembered.get(&first) {
                    pairs.push((first, second, item.clone()));
                }
                cursor += 2;
            }
        }
        pairs.sort_by(|a, b| {
            (!self.state.is_high_priority(&a.2), a.0)
                .cmp(&(!self.state.is_high_priority(&b.2), b.0))
                .then_with(|| a.1.cmp(&b.1))
        });
        pairs
    }

    /// Remembered high priority single tiles (seen exactly once, unmatched).
    fn high_priority_singletons(&self) -> Vec<(usize, String)> {
        let mut grouped: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (index, item) in &self.remembered {
            if self.is_available_closed(*index) {
                grouped
                    .entry(item.to_ascii_lowercase())
                    .or_default()
                    .push(*index);
            }
        }
        let mut singles: Vec<(usize, String)> = Vec::new();
        for indices in grouped.values() {
            if indices.len() == 1 {
                let index = indices[0];
                if let Some(item) = self.remembered.get(&index) {
                    if self.state.is_high_priority(item) && !self.state.is_disabled(item) {
                        singles.push((index, item.clone()));
                    }
                }
            }
        }
        singles.sort_by_key(|(index, _)| *index);
        singles
    }

    fn unused_unknown_tile(
        &self,
        exclude: Option<usize>,
        avoid_item: Option<&str>,
    ) -> Option<usize> {
        (0..self.state.tiles.len()).find(|index| {
            Some(*index) != exclude
                && self.is_available_closed(*index)
                && !self.remembered.contains_key(index)
                && match avoid_item {
                    Some(item) => !self
                        .remembered
                        .get(index)
                        .is_some_and(|known| known.eq_ignore_ascii_case(item)),
                    None => true,
                }
        })
    }

    /// Choose an exploration tile for the second pick. Prefers never-seen
    /// tiles; when `avoid_item` is set (disabled loot first pick), known
    /// twins of that item are avoided so the pair is not completed.
    fn choose_second_explore(&self, first: usize, avoid_item: Option<&str>) -> Option<usize> {
        if let Some(tile) = self.unused_unknown_tile(Some(first), None) {
            return Some(tile);
        }
        let allowed = |index: usize| -> bool {
            match avoid_item {
                Some(item) => !self
                    .remembered
                    .get(&index)
                    .is_some_and(|known| known.eq_ignore_ascii_case(item)),
                None => true,
            }
        };
        // No unseen tiles: prefer a remembered tile that is not the avoided
        // twin, preferring non-disabled items and high priority singles.
        let mut remembered_candidates: Vec<usize> = (0..self.state.tiles.len())
            .filter(|index| {
                *index != first
                    && self.is_available_closed(*index)
                    && self.remembered.contains_key(index)
                    && allowed(*index)
            })
            .collect();
        remembered_candidates.sort_by_key(|index| {
            let item = self.remembered.get(index).map(String::as_str).unwrap_or("");
            (
                self.state.is_disabled(item),
                !self.state.is_high_priority(item),
                *index,
            )
        });
        if let Some(index) = remembered_candidates.first() {
            return Some(*index);
        }
        // Last resort: any closed tile other than the first pick that still
        // respects the avoided item (so a disabled pair is never completed).
        (0..self.state.tiles.len())
            .find(|index| *index != first && self.is_available_closed(*index) && allowed(*index))
    }

    /// Choose the first pick when there is no known pair and no gamble.
    fn choose_first_explore(&self) -> Option<usize> {
        let unknown = (0..self.state.tiles.len())
            .find(|index| self.is_available_closed(*index) && !self.remembered.contains_key(index));
        if unknown.is_some() {
            return unknown;
        }
        // Every closed tile is known: prefer a high priority non-disabled
        // remembered single, then lowest index.
        let mut closed: Vec<usize> = (0..self.state.tiles.len())
            .filter(|index| self.is_available_closed(*index))
            .collect();
        closed.sort_by_key(|index| {
            let item = self.remembered.get(index).map(String::as_str).unwrap_or("");
            (
                self.state.is_disabled(item),
                !self.state.is_high_priority(item),
                *index,
            )
        });
        closed.first().copied()
    }

    /// Compute the next solver move.
    pub fn next_move(&mut self) -> MemoryMatchMove {
        let now_ms = self.state.now_ms;
        // 1. Active cooldown.
        if let Some(until) = self.state.cooldown_until_ms {
            if now_ms < until {
                return MemoryMatchMove::WaitCooldown {
                    remaining_ms: until - now_ms,
                };
            }
        }
        // 2. Grid closed (or closed during a reveal).
        if !self.state.grid_open {
            return MemoryMatchMove::ResetGrid {
                reason: self.state.reset_reason.unwrap_or(ResetReason::GridClosed),
            };
        }
        // 3. Stuck grid.
        if self.state.is_stuck() {
            return MemoryMatchMove::ResetGrid {
                reason: ResetReason::Stuck,
            };
        }
        // 4. Resolve the second pick of an in-progress turn.
        if let (Some(first), Some(first_item)) = (self.active_first, self.active_first_item.clone())
        {
            if self.state.is_disabled(&first_item) {
                // Never complete a disabled-loot pair: deliberately avoid its
                // known twin.
                return match self.choose_second_explore(first, Some(&first_item)) {
                    Some(tile) => MemoryMatchMove::SecondPick { tile },
                    None => MemoryMatchMove::Idle,
                };
            }
            if let Some(twin) = self.remembered_twin(&first_item, first) {
                return MemoryMatchMove::SecondPick { tile: twin };
            }
            return match self.choose_second_explore(first, None) {
                Some(tile) => MemoryMatchMove::SecondPick { tile },
                None => MemoryMatchMove::Idle,
            };
        }
        // 5. Board finished.
        let closed_count = self
            .state
            .tiles
            .iter()
            .filter(|tile| tile.is_closed())
            .count();
        if closed_count == 0 || self.state.pairs_remaining() == 0 {
            return MemoryMatchMove::Idle;
        }
        debug_assert_eq!(self.state.matched_count() % 2, 0);
        // 6. Turn budget exhausted.
        if self.state.turns_left() == 0 {
            if self.state.retry < self.state.max_retries {
                return MemoryMatchMove::Retry {
                    attempt: self.state.retry + 1,
                };
            }
            self.state.exhaust_attempt();
            let cooldown_ms = self.state.tier.cooldown_secs().saturating_mul(1_000);
            let remaining_ms = i64::try_from(cooldown_ms).unwrap_or(i64::MAX);
            return MemoryMatchMove::WaitCooldown { remaining_ms };
        }
        // 7. Known pair from memory (high priority first, disabled skipped).
        if let Some((first, _second, _item)) = self.known_pairs().into_iter().next() {
            return MemoryMatchMove::FirstPick { tile: first };
        }
        // 8. Final-turn high priority gamble.
        if self.state.turns_left() == 1 {
            if let Some((tile, item_id)) = self.high_priority_singletons().into_iter().next() {
                return MemoryMatchMove::GambleFirstPick { tile, item_id };
            }
        }
        // 9. Explore an unexplored tile.
        match self.choose_first_explore() {
            Some(tile) => MemoryMatchMove::FirstPick { tile },
            None => MemoryMatchMove::Idle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solver(tier: MemoryMatchTier, now_ms: i64) -> MemoryMatchSolver {
        let mut solver = MemoryMatchSolver::new(tier);
        solver.open_grid(now_ms);
        solver
    }

    #[test]
    fn tiers_expose_grid_shape_pairs_turns_and_cooldowns() {
        for tier in MemoryMatchTier::ALL {
            assert_eq!(MemoryMatchTier::from_key(tier.key()), Some(tier));
            let tiles = tier.tile_count();
            assert_eq!(tiles, tier.rows() * tier.cols());
            assert_eq!(tiles % 2, 0);
            assert_eq!(tier.pairs(), tiles / 2);
            assert!(tier.max_turns() > 0);
            assert!(tier.cooldown_secs() > 0);
            // Row/col round trip for every tile.
            for index in 0..tiles {
                let (row, col) = tier.row_col(index).unwrap();
                assert_eq!(tier.index(row, col), Some(index));
            }
            assert_eq!(tier.row_col(tiles), None);
            assert_eq!(tier.index(tier.rows(), 0), None);
        }
        assert_eq!(MemoryMatchTier::Basic.tile_count(), 16);
        assert_eq!(MemoryMatchTier::Extreme.tile_count(), 24);
        assert_eq!(MemoryMatchTier::Winter.tile_count(), 28);
        assert_eq!(MemoryMatchTier::Mega.tile_count(), 30);
        assert_eq!(
            MemoryMatchTier::from_key("Mega"),
            Some(MemoryMatchTier::Mega)
        );
        assert_eq!(MemoryMatchTier::from_key("nope"), None);
        assert_eq!(
            serde_json::to_string(&MemoryMatchTier::Basic).unwrap(),
            "\"basic\""
        );
    }

    #[test]
    fn tile_state_helpers_and_serde_round_trip() {
        assert!(TileState::Closed.is_closed());
        assert!(!TileState::Closed.is_matched());
        let revealed = TileState::Revealed {
            item_id: "apple".into(),
            confidence: 0.9,
        };
        assert!(revealed.is_revealed());
        assert_eq!(revealed.item_id(), Some("apple"));
        let matched = TileState::Matched {
            item_id: "apple".into(),
        };
        assert!(matched.is_matched());
        assert_eq!(matched.item_id(), Some("apple"));
        let json = serde_json::to_string(&revealed).unwrap();
        let parsed: TileState = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, revealed);
    }

    #[test]
    fn fresh_solver_requests_reset_and_cooldown_waits() {
        let mut fresh = MemoryMatchSolver::new(MemoryMatchTier::Basic);
        assert_eq!(
            fresh.next_move(),
            MemoryMatchMove::ResetGrid {
                reason: ResetReason::GridClosed
            }
        );
        fresh.open_grid(1_000);
        assert_eq!(fresh.next_move(), MemoryMatchMove::FirstPick { tile: 0 });

        let mut cooling = solver(MemoryMatchTier::Basic, 5_000);
        cooling.enter_cooldown(60_000);
        assert_eq!(
            cooling.next_move(),
            MemoryMatchMove::WaitCooldown {
                remaining_ms: 60_000
            }
        );
        cooling.set_now(34_000);
        assert_eq!(
            cooling.next_move(),
            MemoryMatchMove::WaitCooldown {
                remaining_ms: 31_000
            }
        );
        cooling.set_now(65_000);
        assert_eq!(cooling.next_move(), MemoryMatchMove::FirstPick { tile: 0 });
    }

    #[test]
    fn explore_first_pick_then_second_pick_explores_unknown_on_mismatch() {
        let mut s = solver(MemoryMatchTier::Basic, 0);
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 0 });
        s.observe_first_pick(0, "apple", 0.95).unwrap();
        assert_eq!(s.next_move(), MemoryMatchMove::SecondPick { tile: 1 });
        let outcome = s.observe_second_pick(1, "banana", 0.9).unwrap();
        assert_eq!(outcome, SecondPickOutcome::Mismatch);
        // Mismatch consumes a turn and remembers both tiles.
        assert_eq!(s.state().turns_used(), 1);
        assert_eq!(
            s.state().turns_left(),
            MemoryMatchTier::Basic.max_turns() - 1
        );
        assert_eq!(s.remembered().get(&0).map(String::as_str), Some("apple"));
        assert_eq!(s.remembered().get(&1).map(String::as_str), Some("banana"));
        assert!(s.state().tile(0).unwrap().is_closed());
        assert!(s.pending_first().is_none());
        // Next turn explores the next unseen tile.
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 2 });
    }

    #[test]
    fn matching_pair_does_not_consume_a_turn_and_counts_pair() {
        let mut s = solver(MemoryMatchTier::Basic, 0);
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 0 });
        s.observe_first_pick(0, "apple", 0.9).unwrap();
        assert!(s.state().tile(0).unwrap().is_revealed());
        assert_eq!(s.next_move(), MemoryMatchMove::SecondPick { tile: 1 });
        let outcome = s.observe_second_pick(1, "Apple", 0.85).unwrap();
        assert_eq!(outcome, SecondPickOutcome::Matched);
        assert_eq!(s.state().turns_used(), 0);
        assert_eq!(s.state().pairs_found(), 1);
        assert_eq!(s.state().pairs_remaining(), 7);
        assert_eq!(
            s.state().tile(0),
            Some(&TileState::Matched {
                item_id: "apple".into()
            })
        );
        assert_eq!(
            s.state().tile(1),
            Some(&TileState::Matched {
                item_id: "apple".into()
            })
        );
        assert!(s.remembered().is_empty());
        // Next move starts a fresh turn on the next closed tile.
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 2 });
    }

    #[test]
    fn second_pick_matches_known_twin_when_first_reveal_matches_memory() {
        let mut s = solver(MemoryMatchTier::Basic, 0);
        // Turn 1: reveal 0 = apple, 1 = banana (mismatch) → both remembered.
        s.observe_first_pick(0, "apple", 0.9).unwrap();
        s.observe_second_pick(1, "banana", 0.9).unwrap();
        // Turn 2: first pick unknown tile 2 reveals apple → twin 0 is known.
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 2 });
        s.observe_first_pick(2, "apple", 0.9).unwrap();
        assert_eq!(s.next_move(), MemoryMatchMove::SecondPick { tile: 0 });
        assert_eq!(
            s.observe_second_pick(0, "apple", 0.9).unwrap(),
            SecondPickOutcome::Matched
        );
        assert_eq!(s.state().turns_used(), 1);
        assert_eq!(s.state().pairs_found(), 1);
        assert_eq!(s.remembered().len(), 1); // tile 1 (banana) still remembered
        assert_eq!(s.remembered().get(&1).map(String::as_str), Some("banana"));
    }

    #[test]
    fn known_pairs_prioritize_high_priority_loot_and_skip_disabled() {
        let mut s = solver(MemoryMatchTier::Basic, 0);
        s.set_loot_lists(vec!["rare_candy".to_owned()], vec!["golden_egg".to_owned()]);
        // Seed memory: 0/1 disabled pair, 2/3 apple pair, 4/5 golden_egg pair.
        for (index, item) in [
            (0usize, "rare_candy"),
            (1, "rare_candy"),
            (2, "apple"),
            (3, "apple"),
            (4, "golden_egg"),
            (5, "golden_egg"),
        ] {
            s.remembered.insert(index, item.to_owned());
        }
        // High priority pair (4,5) is chosen first, despite higher indices.
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 4 });
        s.observe_first_pick(4, "golden_egg", 0.95).unwrap();
        assert_eq!(s.next_move(), MemoryMatchMove::SecondPick { tile: 5 });
        s.observe_second_pick(5, "golden_egg", 0.95).unwrap();
        assert_eq!(s.state().pairs_found(), 1);
        assert_eq!(s.state().turns_used(), 0);
        // Next known pair is apple (2,3); the disabled pair is skipped.
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 2 });
        s.observe_first_pick(2, "apple", 0.9).unwrap();
        assert_eq!(s.next_move(), MemoryMatchMove::SecondPick { tile: 3 });
        s.observe_second_pick(3, "apple", 0.9).unwrap();
        assert_eq!(s.state().pairs_found(), 2);
        // Only the disabled pair is remembered now: solver explores unknown
        // tiles (6) instead of completing the disabled pair.
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 6 });
    }

    #[test]
    fn disabled_first_pick_deliberately_avoids_its_known_twin() {
        let mut s = solver(MemoryMatchTier::Basic, 0);
        s.set_loot_lists(vec!["rare_candy".to_owned()], Vec::new());
        // rare_candy was seen at tile 7 earlier.
        s.remembered.insert(7, "rare_candy".to_owned());
        // The solver explores tile 0 (unseen) and it turns out to be the
        // disabled item.
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 0 });
        s.observe_first_pick(0, "rare_candy", 0.9).unwrap();
        // Instead of matching tile 7, it explores the next unknown tile (1).
        assert_eq!(s.next_move(), MemoryMatchMove::SecondPick { tile: 1 });
        assert_eq!(
            s.observe_second_pick(1, "apple", 0.9).unwrap(),
            SecondPickOutcome::Mismatch
        );
        assert_eq!(s.state().turns_used(), 1);
    }

    #[test]
    fn last_turn_gambles_on_remembered_high_priority_single() {
        let mut s = solver(MemoryMatchTier::Basic, 0);
        s.set_loot_lists(Vec::new(), vec!["golden_egg".to_owned()]);
        // Spend all but one turn.
        s.state.turns_used = MemoryMatchTier::Basic.max_turns() - 1;
        s.remembered.insert(3, "golden_egg".to_owned());
        s.remembered.insert(1, "apple".to_owned());
        assert_eq!(
            s.next_move(),
            MemoryMatchMove::GambleFirstPick {
                tile: 3,
                item_id: "golden_egg".to_owned()
            }
        );
        s.observe_first_pick(3, "golden_egg", 0.95).unwrap();
        // Second pick explores the lowest unseen tile (0), not a remembered single.
        assert_eq!(s.next_move(), MemoryMatchMove::SecondPick { tile: 0 });
        s.observe_second_pick(0, "banana", 0.9).unwrap();
        assert_eq!(s.state().turns_left(), 0);
        // Attempt exhausted → retry.
        assert_eq!(s.next_move(), MemoryMatchMove::Retry { attempt: 1 });
    }

    #[test]
    fn last_turn_gamble_requires_high_priority_single() {
        let mut s = solver(MemoryMatchTier::Basic, 0);
        s.set_loot_lists(Vec::new(), vec!["golden_egg".to_owned()]);
        s.state.turns_used = MemoryMatchTier::Basic.max_turns() - 1;
        // Only a low priority single remembered: normal exploration (tile 0).
        s.remembered.insert(1, "apple".to_owned());
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 0 });

        // Disabled+high priority item is not gambled on.
        let mut s = solver(MemoryMatchTier::Basic, 0);
        s.set_loot_lists(vec!["golden_egg".to_owned()], vec!["golden_egg".to_owned()]);
        s.state.turns_used = MemoryMatchTier::Basic.max_turns() - 1;
        s.remembered.insert(3, "golden_egg".to_owned());
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 0 });

        // A high priority item remembered twice is a known pair, which is
        // preferred over a gamble.
        let mut s = solver(MemoryMatchTier::Basic, 0);
        s.set_loot_lists(Vec::new(), vec!["golden_egg".to_owned()]);
        s.state.turns_used = MemoryMatchTier::Basic.max_turns() - 1;
        s.remembered.insert(3, "golden_egg".to_owned());
        s.remembered.insert(9, "golden_egg".to_owned());
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 3 });
        s.observe_first_pick(3, "golden_egg", 0.9).unwrap();
        assert_eq!(s.next_move(), MemoryMatchMove::SecondPick { tile: 9 });
    }

    #[test]
    fn retries_run_out_then_cooldown_then_reset_and_fresh_grid() {
        let mut s = solver(MemoryMatchTier::Basic, 10_000);
        s.state.set_max_retries(2);
        // Exhaust the turn budget.
        s.state.turns_used = MemoryMatchTier::Basic.max_turns();
        assert_eq!(s.next_move(), MemoryMatchMove::Retry { attempt: 1 });
        // Retry is idempotent until the caller begins it.
        assert_eq!(s.next_move(), MemoryMatchMove::Retry { attempt: 1 });
        s.begin_retry(20_000).unwrap();
        assert_eq!(s.state().retry(), 1);
        assert_eq!(s.state().turns_used(), 0);
        assert_eq!(s.state().retry(), 1);
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 0 });

        // Exhaust again → second retry.
        s.state.turns_used = MemoryMatchTier::Basic.max_turns();
        assert_eq!(s.next_move(), MemoryMatchMove::Retry { attempt: 2 });
        s.begin_retry(30_000).unwrap();
        assert_eq!(s.state().retry(), 2);

        // Third exhaustion: retry budget spent → tier cooldown starts.
        s.state.turns_used = MemoryMatchTier::Basic.max_turns();
        let cooldown_ms = MemoryMatchTier::Basic.cooldown_secs() as i64 * 1_000;
        assert_eq!(
            s.next_move(),
            MemoryMatchMove::WaitCooldown {
                remaining_ms: cooldown_ms
            }
        );
        assert!(!s.state().grid_open());
        assert_eq!(
            s.next_move(),
            MemoryMatchMove::WaitCooldown {
                remaining_ms: cooldown_ms
            }
        );
        // Mid-cooldown.
        s.set_now(30_000 + cooldown_ms / 2);
        assert_eq!(
            s.next_move(),
            MemoryMatchMove::WaitCooldown {
                remaining_ms: cooldown_ms / 2
            }
        );
        // Cooldown elapsed: grid reset requested.
        s.set_now(30_000 + cooldown_ms);
        assert_eq!(
            s.next_move(),
            MemoryMatchMove::ResetGrid {
                reason: ResetReason::GridClosed
            }
        );
        // Retrying past the budget is refused and restarts the tier cooldown.
        assert_eq!(
            s.begin_retry(30_000 + cooldown_ms).unwrap_err(),
            MemoryMatchError::RetriesExhausted
        );
        // Reopening resets retries and cooldown.
        s.open_grid(30_000 + cooldown_ms);
        assert_eq!(s.state().retry(), 0);
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 0 });
    }

    #[test]
    fn grid_closed_during_reveal_requests_reset_and_clears_pending_pick() {
        let mut s = solver(MemoryMatchTier::Basic, 0);
        s.observe_first_pick(0, "apple", 0.9).unwrap();
        assert!(s.pending_first().is_some());
        assert!(s.close_grid());
        assert!(s.pending_first().is_none());
        assert_eq!(
            s.next_move(),
            MemoryMatchMove::ResetGrid {
                reason: ResetReason::GridClosed
            }
        );
        // Observing while closed is rejected.
        assert_eq!(
            s.observe_second_pick(1, "apple", 0.9).unwrap_err(),
            MemoryMatchError::GridClosed
        );
        s.open_grid(500);
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 0 });
    }

    #[test]
    fn stuck_grid_detection_requests_reset() {
        let mut s = solver(MemoryMatchTier::Basic, 0);
        // The first four identical observations keep the grid open.
        for _ in 0..DEFAULT_MAX_STUCK_OBSERVATIONS - 1 {
            assert!(!s.record_grid_observation(0xDEAD_BEEF));
        }
        assert!(s.record_grid_observation(0xDEAD_BEEF));
        assert!(s.state().is_stuck());
        assert_eq!(
            s.next_move(),
            MemoryMatchMove::ResetGrid {
                reason: ResetReason::Stuck
            }
        );
        // Reopening clears stuck state.
        s.open_grid(100);
        assert!(!s.state().is_stuck());
        assert_eq!(s.state().stuck_observations(), 0);
        assert_eq!(s.next_move(), MemoryMatchMove::FirstPick { tile: 0 });

        // A changed signature resets the stuck streak.
        for _ in 0..DEFAULT_MAX_STUCK_OBSERVATIONS - 1 {
            s.record_grid_observation(1);
        }
        assert!(!s.record_grid_observation(2));
        assert_eq!(s.state().stuck_observations(), 1);
    }

    #[test]
    fn cleared_board_is_idle() {
        let mut s = solver(MemoryMatchTier::Basic, 0);
        s.state.pairs_found = MemoryMatchTier::Basic.pairs() as u32;
        for tile in &mut s.state.tiles {
            *tile = TileState::Matched {
                item_id: "apple".into(),
            };
        }
        assert_eq!(s.next_move(), MemoryMatchMove::Idle);
    }

    #[test]
    fn observation_validation_errors() {
        let mut s = solver(MemoryMatchTier::Basic, 0);
        assert_eq!(
            s.observe_first_pick(99, "apple", 0.9).unwrap_err(),
            MemoryMatchError::TileOutOfBounds {
                tile: 99,
                tile_count: 16
            }
        );
        assert_eq!(
            s.observe_second_pick(0, "apple", 0.9).unwrap_err(),
            MemoryMatchError::NoPendingFirstPick
        );
        assert_eq!(
            s.observe_first_pick(0, "   ", 0.9).unwrap_err(),
            MemoryMatchError::EmptyItemId
        );
        s.observe_first_pick(0, "apple", 0.9).unwrap();
        assert_eq!(
            s.observe_first_pick(1, "apple", 0.9).unwrap_err(),
            MemoryMatchError::FirstPickAlreadyPending
        );
        assert_eq!(
            s.observe_second_pick(0, "apple", 0.9).unwrap_err(),
            MemoryMatchError::InvalidSecondPick(0)
        );
        assert_eq!(
            s.observe_second_pick(1, " ", 0.9).unwrap_err(),
            MemoryMatchError::EmptyItemId
        );
        s.observe_second_pick(0, "apple", 0.9).ok();
        // Clean up the pending turn then match tiles 2 & 3.
        s.observe_second_pick(1, "apple", 0.9).unwrap();
        assert_eq!(
            s.observe_first_pick(0, "apple", 0.9).unwrap_err(),
            MemoryMatchError::TileAlreadyMatched(0)
        );
        assert_eq!(
            s.observe_first_pick(16, "apple", 0.9).unwrap_err(),
            MemoryMatchError::TileOutOfBounds {
                tile: 16,
                tile_count: 16
            }
        );

        // Closed grid rejects observations.
        let mut closed = MemoryMatchSolver::new(MemoryMatchTier::Mega);
        assert_eq!(
            closed.observe_first_pick(0, "apple", 0.9).unwrap_err(),
            MemoryMatchError::GridClosed
        );
    }

    #[test]
    fn forced_mismatch_when_only_remembered_tiles_remain() {
        // 4x4 board: reveal 14 tiles pairwise mismatched so only two tiles are
        // remembered/unknown; verify the second-pick explorer never picks the
        // disabled twin and falls back to remembered tiles.
        let mut s = solver(MemoryMatchTier::Basic, 0);
        s.set_loot_lists(vec!["rare".to_owned()], Vec::new());
        // Every tile except 0 and 5 is matched away.
        for (index, tile) in s.state.tiles.iter_mut().enumerate() {
            if index != 0 && index != 5 {
                *tile = TileState::Matched {
                    item_id: "done".into(),
                };
            }
        }
        s.state.pairs_found = 7;
        s.remembered.insert(5, "rare".to_owned());
        s.observe_first_pick(0, "rare", 0.9).unwrap();
        // Only remaining closed tile is 5, the known twin of the disabled
        // item. Avoidance leaves no candidate, so the solver idles rather than
        // completing a disabled pair.
        assert_eq!(s.next_move(), MemoryMatchMove::Idle);

        // With a known non-disabled tile remaining, it is used instead.
        let mut s = solver(MemoryMatchTier::Basic, 0);
        s.set_loot_lists(vec!["rare".to_owned()], Vec::new());
        for (index, tile) in s.state.tiles.iter_mut().enumerate() {
            if !matches!(index, 0 | 5 | 6) {
                *tile = TileState::Matched {
                    item_id: "done".into(),
                };
            }
        }
        s.state.pairs_found = 6;
        s.remembered.insert(5, "rare".to_owned());
        s.remembered.insert(6, "apple".to_owned());
        s.observe_first_pick(0, "rare", 0.9).unwrap();
        assert_eq!(s.next_move(), MemoryMatchMove::SecondPick { tile: 6 });
    }

    #[test]
    fn full_basic_board_can_be_cleared_by_the_solver() {
        // Simulate a complete game on a Basic board with 8 pairs arranged so a
        // perfect memory solver clears it within the turn budget.
        let mut s = solver(MemoryMatchTier::Basic, 0);
        s.set_loot_lists(Vec::new(), vec!["golden_egg".to_owned()]);
        let board: [&str; 16] = [
            "a", "b", "c", "d", "e", "f", "g", "h", "a", "b", "c", "d", "e", "f", "g", "h",
        ];
        let mut moves = 0;
        loop {
            moves += 1;
            assert!(moves < 500, "solver failed to converge");
            match s.next_move() {
                MemoryMatchMove::FirstPick { tile } => {
                    assert!(s.state().tile(tile).unwrap().is_closed());
                    s.observe_first_pick(tile, board[tile], 0.95).unwrap();
                }
                MemoryMatchMove::SecondPick { tile } => {
                    assert!(s.state().tile(tile).unwrap().is_closed());
                    s.observe_second_pick(tile, board[tile], 0.95).unwrap();
                }
                MemoryMatchMove::Idle => break,
                other => panic!("unexpected move during clean board: {other:?}"),
            }
        }
        assert_eq!(s.state().pairs_found(), 8);
        assert_eq!(s.state().pairs_remaining(), 0);
        // A perfect solver never mismatches a pair it has already seen twice
        // after the initial exploration turns.
        assert!(s.state().turns_used() <= MemoryMatchTier::Basic.max_turns());
        assert!(s.state().tiles().iter().all(TileState::is_matched));
    }
}
