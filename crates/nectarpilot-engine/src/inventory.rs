//! Inventory scanning and item count tracking (Wave 2).
//!
//! The scanner models the full backpack read loop:
//!
//! 1. [`InventoryScannerState::begin_scan`] starts a scan and enters the
//!    scroll-to-top phase.
//! 2. [`InventoryScannerState::observe_scroll_to_top`] verifies the scroll
//!    thumb actually reaches the top (with stuck-thumb detection and a hard
//!    step limit). Only when the top is verified does the scanner enter the
//!    reading phase.
//! 3. [`InventoryScannerState::ingest_ocr`] ingests item count OCR rows,
//!    filtering by confidence, parsing compact counts (`1.2K`, `3M`, ...), and
//!    merging duplicate rows.
//! 4. [`InventoryScannerState::finish_scan`] freezes an [`InventorySnapshot`]
//!    and keeps the previous snapshot so [`InventoryScannerState::deltas`] can
//!    report what was gained or spent between scans.
//!
//! Consumable lookups (`count_of` / `has_at_least`) accept either item ids or
//! display names and are case/punctuation insensitive.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

/// Default minimum OCR confidence for an item row to be accepted.
pub const DEFAULT_MIN_CONFIDENCE: f32 = 0.6;
/// Default pixel tolerance for considering the scroll thumb "moved".
pub const DEFAULT_SCROLL_TOLERANCE_PX: f32 = 2.0;
/// Default pixel tolerance for considering the thumb "at the top".
pub const DEFAULT_TOP_TOLERANCE_PX: f32 = 4.0;
/// Default maximum consecutive stuck observations before a scan aborts.
pub const DEFAULT_MAX_STUCK_STEPS: u32 = 3;
/// Default maximum scroll observations allowed while seeking the top.
pub const DEFAULT_MAX_SCROLL_STEPS: u32 = 40;

/// A single item count captured from the inventory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InventoryItem {
    /// Stable item id (e.g. `blue_extract`).
    pub id: String,
    /// Human readable item name as shown by the game.
    pub display_name: String,
    /// Count read from OCR.
    pub count: u32,
    /// OCR confidence in `[0.0, 1.0]`.
    pub confidence: f32,
    /// Unix epoch milliseconds when the count was observed.
    pub updated_at_ms: i64,
}

/// A complete inventory read at one point in time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InventorySnapshot {
    /// Items keyed by id.
    pub items: BTreeMap<String, InventoryItem>,
    /// Unix epoch milliseconds when the scan finished.
    pub scanned_at_ms: i64,
    /// False when the scan produced no usable data (scroll stuck, OCR miss,
    /// unreadable inventory, ...).
    pub readable: bool,
    /// True when at least one OCR row or count was clipped (`1,234+`, ...).
    pub truncated: bool,
}

impl InventorySnapshot {
    /// Build an unreadable snapshot.
    pub fn unreadable(scanned_at_ms: i64) -> Self {
        Self {
            items: BTreeMap::new(),
            scanned_at_ms,
            readable: false,
            truncated: false,
        }
    }

    /// Number of items in the snapshot.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the snapshot contains no items.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Exact item lookup by map key.
    pub fn get(&self, id: &str) -> Option<&InventoryItem> {
        self.items.get(id)
    }

    /// Look up an item by id or display name (case/punctuation insensitive).
    pub fn find(&self, id_or_name: &str) -> Option<&InventoryItem> {
        if let Some(item) = self.items.get(id_or_name) {
            return Some(item);
        }
        let needle = lookup_key(id_or_name);
        if needle.is_empty() {
            return None;
        }
        self.items
            .values()
            .find(|item| lookup_key(&item.id) == needle || lookup_key(&item.display_name) == needle)
    }

    /// Count for an item id or display name, if present and readable.
    pub fn count_of(&self, id_or_name: &str) -> Option<u32> {
        if !self.readable {
            return None;
        }
        self.find(id_or_name).map(|item| item.count)
    }

    /// Whether at least `count` of an item is available.
    pub fn has_at_least(&self, id_or_name: &str, count: u32) -> bool {
        self.count_of(id_or_name)
            .is_some_and(|available| available >= count)
    }
}

/// One raw OCR row before filtering and merging.
#[derive(Debug, Clone, PartialEq)]
pub struct RawItemCount {
    /// Optional explicit id; otherwise derived from the display name.
    pub id: Option<String>,
    /// Item name as read by OCR.
    pub display_name: String,
    /// Parsed count.
    pub count: u32,
    /// OCR confidence in `[0.0, 1.0]`.
    pub confidence: f32,
    /// Whether the count was visibly clipped (e.g. `1,234+`).
    pub truncated: bool,
}

impl RawItemCount {
    /// Convenience constructor for an explicit display name and count.
    pub fn new(display_name: impl Into<String>, count: u32, confidence: f32) -> Self {
        Self {
            id: None,
            display_name: display_name.into(),
            count,
            confidence,
            truncated: false,
        }
    }

    /// Attach an explicit id.
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Mark the row as truncated.
    pub fn truncated(mut self, truncated: bool) -> Self {
        self.truncated = truncated;
        self
    }
}

/// Change in count for one item between two snapshots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemDelta {
    /// Item id.
    pub id: String,
    /// Display name (from whichever snapshot has the item).
    pub display_name: String,
    /// Count in the previous snapshot (0 when newly seen).
    pub previous_count: u32,
    /// Count in the current snapshot (0 when no longer present).
    pub current_count: u32,
    /// `current_count - previous_count`.
    pub delta: i64,
}

/// Normalize arbitrary text into a snake_case item id.
pub fn normalize_item_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_sep = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_sep && !out.is_empty() {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
            pending_sep = false;
        } else {
            pending_sep = true;
        }
    }
    out
}

/// Case/punctuation insensitive lookup key (`Blue Extract` → `blueextract`).
pub fn lookup_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Parse compact OCR counts such as `1,234`, `1.2K`, `3M`, `2B`, `950+`.
///
/// Returns `None` for empty or non-numeric input. A trailing `+` is ignored
/// here; use [`parse_item_count_line`] or [`RawItemCount::truncated`] to carry
/// the truncation flag.
pub fn parse_compact_count(text: &str) -> Option<u32> {
    let mut trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(stripped) = trimmed.strip_suffix('+') {
        trimmed = stripped.trim_end();
    }
    if trimmed.is_empty() {
        return None;
    }
    let last = trimmed.chars().last()?;
    let (number_part, multiplier): (&str, f64) = match last.to_ascii_uppercase() {
        'K' => (&trimmed[..trimmed.len() - 1], 1_000.0),
        'M' => (&trimmed[..trimmed.len() - 1], 1_000_000.0),
        'B' => (&trimmed[..trimmed.len() - 1], 1_000_000_000.0),
        _ => (trimmed, 1.0),
    };
    let number_part = number_part.trim();
    if number_part.is_empty() {
        return None;
    }
    let cleaned: String = number_part.chars().filter(|c| !matches!(c, ',')).collect();
    if !cleaned.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let value: f64 = cleaned.parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    let scaled = (value * multiplier).round();
    if scaled >= f64::from(u32::MAX) {
        Some(u32::MAX)
    } else {
        Some(scaled as u32)
    }
}

/// Parse one OCR line of the form `"<item name> <count>"`, e.g.
/// `"Blue Extract 1,234"` or `"Star Jelly 1.2K+"`.
///
/// The count is the trailing whitespace-separated token; everything before it
/// is the display name. Returns `None` when either part is missing or the
/// count cannot be parsed.
pub fn parse_item_count_line(line: &str) -> Option<RawItemCount> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let split_at = trimmed.rfind(char::is_whitespace)?;
    let name = trimmed[..split_at].trim();
    let count_token = trimmed[split_at..].trim();
    if name.is_empty() || count_token.is_empty() {
        return None;
    }
    let truncated = count_token.ends_with('+');
    let count = parse_compact_count(count_token)?;
    Some(RawItemCount {
        id: None,
        display_name: name.to_owned(),
        count,
        confidence: 1.0,
        truncated,
    })
}

/// Outcome of one scroll-to-top observation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScrollToTopOutcome {
    /// Thumb is at the top; the scanner moved to the reading phase.
    AtTop { thumb_top_y: f32 },
    /// Thumb moved but has not reached the top yet.
    KeepScrolling { thumb_top_y: f32, delta: f32 },
}

/// Scanner phases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanPhase {
    /// No scan running.
    Idle,
    /// Scrolling the inventory list back to the top and verifying the thumb.
    ScrollingToTop { started_at_ms: i64, steps: u32 },
    /// Reading item rows.
    Reading { started_at_ms: i64 },
    /// Scan finished; snapshot available.
    Finished,
}

/// Errors produced by inventory scanning.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum InventoryError {
    /// A scan is already in progress.
    #[error("inventory scan already active")]
    ScanAlreadyActive,
    /// The scanner was not in the phase required for this call.
    #[error("inventory scanner is not in the {expected} phase")]
    WrongPhase { expected: &'static str },
    /// The scroll thumb did not move for too many consecutive observations.
    #[error("inventory scroll stuck after {attempts} observations")]
    ScrollStuck { attempts: u32 },
    /// The scroll-to-top loop exceeded its step budget.
    #[error("inventory scroll did not reach the top within {steps} steps")]
    ScrollLimitExceeded { steps: u32 },
}

/// Scanner configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct InventoryScannerConfig {
    /// Minimum OCR confidence for accepting a row.
    pub min_confidence: f32,
    /// Thumb movement tolerance in pixels.
    pub scroll_tolerance_px: f32,
    /// Distance from the track top that still counts as "at the top".
    pub top_tolerance_px: f32,
    /// Thumb top y coordinate that represents the top of the track.
    pub at_top_y: f32,
    /// Consecutive stuck observations that abort the scroll.
    pub max_stuck_steps: u32,
    /// Maximum scroll observations before aborting.
    pub max_scroll_steps: u32,
}

impl Default for InventoryScannerConfig {
    fn default() -> Self {
        Self {
            min_confidence: DEFAULT_MIN_CONFIDENCE,
            scroll_tolerance_px: DEFAULT_SCROLL_TOLERANCE_PX,
            top_tolerance_px: DEFAULT_TOP_TOLERANCE_PX,
            at_top_y: 0.0,
            max_stuck_steps: DEFAULT_MAX_STUCK_STEPS,
            max_scroll_steps: DEFAULT_MAX_SCROLL_STEPS,
        }
    }
}

/// Inventory scroll / OCR ingestion state machine.
#[derive(Debug, Clone)]
pub struct InventoryScannerState {
    config: InventoryScannerConfig,
    phase: ScanPhase,
    previous: Option<InventorySnapshot>,
    current: Option<InventorySnapshot>,
    pending: BTreeMap<String, InventoryItem>,
    pending_truncated: bool,
    accepted_rows: usize,
    last_thumb_y: Option<f32>,
    stuck_steps: u32,
    last_error: Option<InventoryError>,
    scans_completed: u64,
}

impl InventoryScannerState {
    /// Create a scanner with the given configuration.
    pub fn new(config: InventoryScannerConfig) -> Self {
        Self {
            config,
            phase: ScanPhase::Idle,
            previous: None,
            current: None,
            pending: BTreeMap::new(),
            pending_truncated: false,
            accepted_rows: 0,
            last_thumb_y: None,
            stuck_steps: 0,
            last_error: None,
            scans_completed: 0,
        }
    }

    /// Scanner configuration.
    pub fn config(&self) -> &InventoryScannerConfig {
        &self.config
    }

    /// Current phase.
    pub fn phase(&self) -> ScanPhase {
        self.phase
    }

    /// True while a scan is in progress.
    pub fn is_scanning(&self) -> bool {
        matches!(
            self.phase,
            ScanPhase::ScrollingToTop { .. } | ScanPhase::Reading { .. }
        )
    }

    /// Snapshot from the most recent completed scan (readable or not).
    pub fn current(&self) -> Option<&InventorySnapshot> {
        self.current.as_ref()
    }

    /// Snapshot from the scan before [`Self::current`].
    pub fn previous(&self) -> Option<&InventorySnapshot> {
        self.previous.as_ref()
    }

    /// Rows ingested so far in the active scan.
    pub fn pending(&self) -> &BTreeMap<String, InventoryItem> {
        &self.pending
    }

    /// Error that aborted the most recent scan, if any.
    pub fn last_error(&self) -> Option<&InventoryError> {
        self.last_error.as_ref()
    }

    /// Number of completed scans (successful or aborted).
    pub fn scans_completed(&self) -> u64 {
        self.scans_completed
    }

    /// Start a new scan. Fails when another scan is already running.
    pub fn begin_scan(&mut self, now_ms: i64) -> Result<(), InventoryError> {
        if self.is_scanning() {
            return Err(InventoryError::ScanAlreadyActive);
        }
        self.pending.clear();
        self.pending_truncated = false;
        self.accepted_rows = 0;
        self.last_thumb_y = None;
        self.stuck_steps = 0;
        self.last_error = None;
        self.phase = ScanPhase::ScrollingToTop {
            started_at_ms: now_ms,
            steps: 0,
        };
        Ok(())
    }

    fn abort_with(&mut self, error: InventoryError, now_ms: i64) {
        self.pending.clear();
        self.pending_truncated = false;
        self.accepted_rows = 0;
        self.last_thumb_y = None;
        self.stuck_steps = 0;
        self.previous = self.current.take();
        self.current = Some(InventorySnapshot::unreadable(now_ms));
        self.last_error = Some(error);
        self.scans_completed = self.scans_completed.saturating_add(1);
        self.phase = ScanPhase::Finished;
    }

    /// Observe the scroll thumb while seeking the top of the inventory list.
    ///
    /// * Reaching `at_top_y` within `top_tolerance_px` transitions to
    ///   [`ScanPhase::Reading`] and returns [`ScrollToTopOutcome::AtTop`].
    /// * Moving but not yet at the top returns [`ScrollToTopOutcome::KeepScrolling`].
    /// * Sticking for `max_stuck_steps` observations fails with
    ///   [`InventoryError::ScrollStuck`] and records an unreadable snapshot.
    /// * Exceeding `max_scroll_steps` fails with
    ///   [`InventoryError::ScrollLimitExceeded`] and records an unreadable snapshot.
    pub fn observe_scroll_to_top(
        &mut self,
        thumb_top_y: f32,
        now_ms: i64,
    ) -> Result<ScrollToTopOutcome, InventoryError> {
        let (started_at_ms, steps) = match self.phase {
            ScanPhase::ScrollingToTop {
                started_at_ms,
                steps,
            } => (started_at_ms, steps),
            _ => {
                return Err(InventoryError::WrongPhase {
                    expected: "ScrollingToTop",
                })
            }
        };
        if thumb_top_y <= self.config.at_top_y + self.config.top_tolerance_px {
            self.last_thumb_y = Some(thumb_top_y);
            self.stuck_steps = 0;
            self.phase = ScanPhase::Reading { started_at_ms };
            return Ok(ScrollToTopOutcome::AtTop { thumb_top_y });
        }
        let delta = match self.last_thumb_y {
            Some(previous) => thumb_top_y - previous,
            None => 0.0,
        };
        if let Some(previous) = self.last_thumb_y {
            if (thumb_top_y - previous).abs() < self.config.scroll_tolerance_px {
                self.stuck_steps = self.stuck_steps.saturating_add(1);
                if self.stuck_steps >= self.config.max_stuck_steps.max(1) {
                    let error = InventoryError::ScrollStuck {
                        attempts: self.stuck_steps,
                    };
                    self.abort_with(error.clone(), now_ms);
                    return Err(error);
                }
            } else {
                self.stuck_steps = 0;
            }
        }
        self.last_thumb_y = Some(thumb_top_y);
        let next_steps = steps.saturating_add(1);
        self.phase = ScanPhase::ScrollingToTop {
            started_at_ms,
            steps: next_steps,
        };
        if next_steps > self.config.max_scroll_steps {
            let error = InventoryError::ScrollLimitExceeded { steps: next_steps };
            self.abort_with(error.clone(), now_ms);
            return Err(error);
        }
        Ok(ScrollToTopOutcome::KeepScrolling { thumb_top_y, delta })
    }

    /// Ingest OCR item rows while in the reading phase. Rows below
    /// `min_confidence`, with empty names, or non-finite confidence are
    /// dropped. Duplicate rows for the same item keep the larger count and
    /// the higher confidence. Returns the number of accepted rows.
    pub fn ingest_ocr(
        &mut self,
        rows: &[RawItemCount],
        now_ms: i64,
    ) -> Result<usize, InventoryError> {
        if !matches!(self.phase, ScanPhase::Reading { .. }) {
            return Err(InventoryError::WrongPhase {
                expected: "Reading",
            });
        }
        let mut accepted = 0usize;
        for row in rows {
            let name = row.display_name.trim();
            if name.is_empty() {
                continue;
            }
            if !row.confidence.is_finite() || row.confidence < self.config.min_confidence {
                continue;
            }
            let id = match row.id.as_deref() {
                Some(explicit) if !explicit.trim().is_empty() => normalize_item_id(explicit),
                _ => normalize_item_id(name),
            };
            if id.is_empty() {
                continue;
            }
            if row.truncated {
                self.pending_truncated = true;
            }
            accepted += 1;
            match self.pending.get_mut(&id) {
                Some(existing) => {
                    if row.count >= existing.count {
                        existing.count = row.count;
                        existing.display_name = name.to_owned();
                    }
                    if row.confidence > existing.confidence {
                        existing.confidence = row.confidence;
                    }
                    existing.updated_at_ms = existing.updated_at_ms.max(now_ms);
                }
                None => {
                    self.pending.insert(
                        id.clone(),
                        InventoryItem {
                            id,
                            display_name: name.to_owned(),
                            count: row.count,
                            confidence: row.confidence,
                            updated_at_ms: now_ms,
                        },
                    );
                }
            }
        }
        self.accepted_rows = self.accepted_rows.saturating_add(accepted);
        Ok(accepted)
    }

    /// Finish the active scan, freeze the snapshot, and roll the previous
    /// snapshot forward. A scan that accepted zero rows is stored with
    /// `readable = false` so callers never mistake an OCR miss for an empty
    /// inventory.
    pub fn finish_scan(&mut self, now_ms: i64) -> Result<InventorySnapshot, InventoryError> {
        if !matches!(self.phase, ScanPhase::Reading { .. }) {
            return Err(InventoryError::WrongPhase {
                expected: "Reading",
            });
        }
        let items = std::mem::take(&mut self.pending);
        let readable = self.accepted_rows > 0 && !items.is_empty();
        let snapshot = InventorySnapshot {
            items,
            scanned_at_ms: now_ms,
            readable,
            truncated: self.pending_truncated,
        };
        self.pending_truncated = false;
        self.accepted_rows = 0;
        self.previous = self.current.take();
        self.current = Some(snapshot.clone());
        self.scans_completed = self.scans_completed.saturating_add(1);
        self.phase = ScanPhase::Finished;
        Ok(snapshot)
    }

    /// Abort the active scan (or record an external failure) and store an
    /// unreadable snapshot. Useful when capture or OCR fails mid-scan.
    pub fn abort_scan(&mut self, error: InventoryError, now_ms: i64) {
        self.abort_with(error, now_ms);
    }

    /// Item count deltas between [`Self::previous`] and [`Self::current`].
    /// Empty until two snapshots exist.
    pub fn deltas(&self) -> Vec<ItemDelta> {
        match (&self.previous, &self.current) {
            (Some(previous), Some(current)) => deltas_between(previous, current),
            _ => Vec::new(),
        }
    }

    /// Count of an item id or display name in the current snapshot.
    pub fn count_of(&self, id_or_name: &str) -> Option<u32> {
        self.current.as_ref()?.count_of(id_or_name)
    }

    /// Whether the current snapshot has at least `count` of an item.
    pub fn has_at_least(&self, id_or_name: &str, count: u32) -> bool {
        self.current
            .as_ref()
            .is_some_and(|snapshot| snapshot.has_at_least(id_or_name, count))
    }
}

/// Compute per-item count deltas between two snapshots. Unchanged items are
/// omitted; items appearing or disappearing are reported against a zero count.
pub fn deltas_between(previous: &InventorySnapshot, current: &InventorySnapshot) -> Vec<ItemDelta> {
    let mut ids: Vec<&String> = previous
        .items
        .keys()
        .chain(current.items.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    ids.sort();
    let mut deltas = Vec::new();
    for id in ids {
        let before = previous.items.get(id);
        let after = current.items.get(id);
        let previous_count = before.map(|item| item.count).unwrap_or(0);
        let current_count = after.map(|item| item.count).unwrap_or(0);
        if previous_count == current_count {
            continue;
        }
        let display_name = after
            .map(|item| item.display_name.clone())
            .or_else(|| before.map(|item| item.display_name.clone()))
            .unwrap_or_else(|| id.clone());
        deltas.push(ItemDelta {
            id: id.clone(),
            display_name,
            previous_count,
            current_count,
            delta: i64::from(current_count) - i64::from(previous_count),
        });
    }
    deltas
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> InventoryScannerConfig {
        InventoryScannerConfig::default()
    }

    fn reading_scanner(now: i64) -> InventoryScannerState {
        let mut scanner = InventoryScannerState::new(config());
        scanner.begin_scan(now).unwrap();
        let outcome = scanner.observe_scroll_to_top(2.0, now).unwrap();
        assert!(matches!(outcome, ScrollToTopOutcome::AtTop { .. }));
        scanner
    }

    #[test]
    fn compact_count_parsing_handles_commas_suffixes_and_truncation() {
        assert_eq!(parse_compact_count("1,234"), Some(1234));
        assert_eq!(parse_compact_count("42"), Some(42));
        assert_eq!(parse_compact_count("1.2K"), Some(1200));
        assert_eq!(parse_compact_count("3M"), Some(3_000_000));
        assert_eq!(parse_compact_count("2B"), Some(2_000_000_000));
        assert_eq!(parse_compact_count("2.5b"), Some(2_500_000_000));
        assert_eq!(parse_compact_count("950+"), Some(950));
        assert_eq!(parse_compact_count("9999999999B"), Some(u32::MAX));
        assert_eq!(parse_compact_count(""), None);
        assert_eq!(parse_compact_count("+"), None);
        assert_eq!(parse_compact_count("K"), None);
        assert_eq!(parse_compact_count("abc"), None);
        assert_eq!(parse_compact_count("12x"), None);
    }

    #[test]
    fn item_count_line_parsing_splits_trailing_count() {
        let row = parse_item_count_line("Blue Extract 1,234").unwrap();
        assert_eq!(row.display_name, "Blue Extract");
        assert_eq!(row.count, 1234);
        assert!(!row.truncated);
        assert_eq!(row.id, None);

        let clipped = parse_item_count_line("  Star Jelly   1.2K+ ").unwrap();
        assert_eq!(clipped.display_name, "Star Jelly");
        assert_eq!(clipped.count, 1200);
        assert!(clipped.truncated);

        assert!(parse_item_count_line("NoCount").is_none());
        assert!(parse_item_count_line("").is_none());
        assert!(parse_item_count_line(" 1234").is_none());
        assert!(parse_item_count_line("item abc").is_none());
    }

    #[test]
    fn item_ids_and_lookup_keys_normalize_punctuation() {
        assert_eq!(normalize_item_id("Blue Extract"), "blue_extract");
        assert_eq!(normalize_item_id("  Star-Jelly!! "), "star_jelly");
        assert_eq!(normalize_item_id(""), "");
        assert_eq!(lookup_key("Blue  Extract"), "blueextract");
        assert_eq!(lookup_key("blueextract"), "blueextract");
        assert_eq!(lookup_key("!!!"), "");
    }

    #[test]
    fn happy_path_scan_scrolls_to_top_ingests_and_finishes() {
        let mut scanner = InventoryScannerState::new(config());
        assert!(!scanner.is_scanning());
        assert_eq!(scanner.phase(), ScanPhase::Idle);
        scanner.begin_scan(1_000).unwrap();
        assert!(scanner.is_scanning());
        assert!(matches!(scanner.phase(), ScanPhase::ScrollingToTop { .. }));

        // First observation away from the top is the baseline move.
        let first = scanner.observe_scroll_to_top(120.0, 1_100).unwrap();
        assert_eq!(
            first,
            ScrollToTopOutcome::KeepScrolling {
                thumb_top_y: 120.0,
                delta: 0.0
            }
        );
        let second = scanner.observe_scroll_to_top(60.0, 1_200).unwrap();
        assert_eq!(
            second,
            ScrollToTopOutcome::KeepScrolling {
                thumb_top_y: 60.0,
                delta: -60.0
            }
        );
        let top = scanner.observe_scroll_to_top(1.0, 1_300).unwrap();
        assert_eq!(top, ScrollToTopOutcome::AtTop { thumb_top_y: 1.0 });
        assert!(matches!(scanner.phase(), ScanPhase::Reading { .. }));

        let rows = vec![
            RawItemCount::new("Blue Extract", 120, 0.95),
            RawItemCount::new("Star Jelly", 6, 0.8),
            RawItemCount::new("Gumdrops", 250, 0.99).with_id("gumdrop"),
        ];
        let accepted = scanner.ingest_ocr(&rows, 1_400).unwrap();
        assert_eq!(accepted, 3);
        let snapshot = scanner.finish_scan(2_000).unwrap();
        assert!(snapshot.readable);
        assert!(!snapshot.truncated);
        assert_eq!(snapshot.scanned_at_ms, 2_000);
        assert_eq!(snapshot.len(), 3);
        assert_eq!(snapshot.items["blue_extract"].count, 120);
        assert_eq!(snapshot.items["blue_extract"].updated_at_ms, 1_400);
        assert_eq!(snapshot.items["star_jelly"].display_name, "Star Jelly");
        assert_eq!(snapshot.items["gumdrop"].count, 250);
        assert_eq!(scanner.current(), Some(&snapshot));
        assert_eq!(scanner.phase(), ScanPhase::Finished);
        assert!(!scanner.is_scanning());
        assert_eq!(scanner.scans_completed(), 1);
    }

    #[test]
    fn confidence_filter_truncation_and_unreadable_scans() {
        let mut scanner = reading_scanner(1_000);
        let rows = vec![
            RawItemCount::new("Weak Item", 50, 0.2),
            RawItemCount::new("Edge Item", 50, 0.59),
            RawItemCount::new("NaN Confidence", 50, f32::NAN),
            RawItemCount::new("   ", 50, 0.99),
            RawItemCount::new("Good Item", 7, 0.6).truncated(true),
        ];
        let accepted = scanner.ingest_ocr(&rows, 1_100).unwrap();
        assert_eq!(accepted, 1);
        let snapshot = scanner.finish_scan(1_200).unwrap();
        assert!(snapshot.readable);
        assert!(snapshot.truncated);
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot.items["good_item"].count, 7);

        // Zero accepted rows yields an unreadable snapshot.
        let mut scanner = reading_scanner(2_000);
        let accepted = scanner
            .ingest_ocr(&[RawItemCount::new("Low", 1, 0.1)], 2_100)
            .unwrap();
        assert_eq!(accepted, 0);
        let snapshot = scanner.finish_scan(2_200).unwrap();
        assert!(!snapshot.readable);
        assert!(snapshot.is_empty());
        assert_eq!(snapshot.count_of("Low"), None);
        assert!(!snapshot.has_at_least("Low", 0));
    }

    #[test]
    fn duplicate_rows_merge_with_max_count_and_confidence() {
        let mut scanner = reading_scanner(1_000);
        let rows = vec![
            RawItemCount::new("Blue Extract", 100, 0.9),
            RawItemCount {
                id: Some("Blue Extract".into()),
                display_name: "Blue Extract".into(),
                count: 140,
                confidence: 0.95,
                truncated: false,
            },
            RawItemCount::new("Blue Extract", 90, 0.99),
            RawItemCount::new("Blue Extract", 130, 0.7).truncated(true),
        ];
        assert_eq!(scanner.ingest_ocr(&rows, 1_100).unwrap(), 4);
        let snapshot = scanner.finish_scan(1_200).unwrap();
        let item = &snapshot.items["blue_extract"];
        assert_eq!(item.count, 140);
        assert!((item.confidence - 0.99).abs() < 1e-6);
        assert!(snapshot.truncated);
        assert_eq!(snapshot.len(), 1);
    }

    #[test]
    fn stuck_scroll_aborts_scan_with_unreadable_snapshot() {
        let mut scanner = InventoryScannerState::new(InventoryScannerConfig {
            max_stuck_steps: 2,
            ..config()
        });
        scanner.begin_scan(1_000).unwrap();
        assert!(matches!(
            scanner.observe_scroll_to_top(200.0, 1_100),
            Ok(ScrollToTopOutcome::KeepScrolling { .. })
        ));
        // First non-move increments stuck count to 1, under threshold.
        assert!(matches!(
            scanner.observe_scroll_to_top(200.5, 1_200),
            Ok(ScrollToTopOutcome::KeepScrolling { .. })
        ));
        let error = scanner.observe_scroll_to_top(200.2, 1_300).unwrap_err();
        assert_eq!(error, InventoryError::ScrollStuck { attempts: 2 });
        assert_eq!(
            scanner.last_error(),
            Some(&InventoryError::ScrollStuck { attempts: 2 })
        );
        assert!(!scanner.is_scanning());
        assert_eq!(scanner.phase(), ScanPhase::Finished);
        let snapshot = scanner.current().unwrap();
        assert!(!snapshot.readable);
        assert!(snapshot.is_empty());
        assert_eq!(snapshot.scanned_at_ms, 1_300);
        assert_eq!(scanner.scans_completed(), 1);

        // A fresh scan can start afterwards and recovers normally.
        scanner.begin_scan(2_000).unwrap();
        scanner.observe_scroll_to_top(0.0, 2_100).unwrap();
        scanner
            .ingest_ocr(&[RawItemCount::new("Recovered", 3, 0.9)], 2_200)
            .unwrap();
        let snapshot = scanner.finish_scan(2_300).unwrap();
        assert!(snapshot.readable);
        assert_eq!(scanner.last_error(), None);
    }

    #[test]
    fn movement_resets_stuck_streak_and_step_limit_is_enforced() {
        let mut scanner = InventoryScannerState::new(InventoryScannerConfig {
            max_stuck_steps: 2,
            max_scroll_steps: 5,
            ..config()
        });
        scanner.begin_scan(0).unwrap();
        scanner.observe_scroll_to_top(300.0, 10).unwrap(); // step 1
        scanner.observe_scroll_to_top(301.0, 20).unwrap(); // stuck 1, step 2
        scanner.observe_scroll_to_top(260.0, 30).unwrap(); // moved, resets, step 3
        scanner.observe_scroll_to_top(261.0, 40).unwrap(); // stuck 1 again, step 4
        scanner.observe_scroll_to_top(220.0, 50).unwrap(); // moved, resets, step 5
        let error = scanner.observe_scroll_to_top(180.0, 60).unwrap_err();
        assert_eq!(error, InventoryError::ScrollLimitExceeded { steps: 6 });
        assert!(!scanner.current().unwrap().readable);
    }

    #[test]
    fn phase_errors_are_reported_for_out_of_order_calls() {
        let mut scanner = InventoryScannerState::new(config());
        assert_eq!(
            scanner.ingest_ocr(&[], 0).unwrap_err(),
            InventoryError::WrongPhase {
                expected: "Reading"
            }
        );
        assert_eq!(
            scanner.finish_scan(0).unwrap_err(),
            InventoryError::WrongPhase {
                expected: "Reading"
            }
        );
        assert_eq!(
            scanner.observe_scroll_to_top(0.0, 0).unwrap_err(),
            InventoryError::WrongPhase {
                expected: "ScrollingToTop"
            }
        );
        scanner.begin_scan(10).unwrap();
        assert_eq!(
            scanner.begin_scan(20).unwrap_err(),
            InventoryError::ScanAlreadyActive
        );
        assert_eq!(
            scanner.finish_scan(30).unwrap_err(),
            InventoryError::WrongPhase {
                expected: "Reading"
            }
        );
        scanner.observe_scroll_to_top(0.0, 40).unwrap();
        assert_eq!(
            scanner.observe_scroll_to_top(0.0, 50).unwrap_err(),
            InventoryError::WrongPhase {
                expected: "ScrollingToTop"
            }
        );
        scanner.abort_scan(InventoryError::ScanAlreadyActive, 60);
        assert_eq!(scanner.phase(), ScanPhase::Finished);
        assert!(!scanner.current().unwrap().readable);
    }

    #[test]
    fn deltas_track_gains_spending_and_new_items_across_scans() {
        let mut scanner = reading_scanner(1_000);
        scanner
            .ingest_ocr(
                &[
                    RawItemCount::new("Blue Extract", 100, 0.9),
                    RawItemCount::new("Star Jelly", 10, 0.9),
                    RawItemCount::new("Gumdrops", 50, 0.9),
                    RawItemCount::new("Old Ticket", 2, 0.9),
                ],
                1_100,
            )
            .unwrap();
        let first = scanner.finish_scan(1_200).unwrap();
        assert!(scanner.deltas().is_empty());
        assert!(first.readable);

        scanner.begin_scan(2_000).unwrap();
        scanner.observe_scroll_to_top(0.0, 2_100).unwrap();
        scanner
            .ingest_ocr(
                &[
                    RawItemCount::new("Blue Extract", 80, 0.9),
                    RawItemCount::new("Star Jelly", 11, 0.9),
                    RawItemCount::new("Gumdrops", 50, 0.9),
                    RawItemCount::new("New Egg", 1, 0.9),
                ],
                2_200,
            )
            .unwrap();
        scanner.finish_scan(2_300).unwrap();
        assert_eq!(scanner.previous(), Some(&first));
        let deltas = scanner.deltas();
        let by_id: BTreeMap<&str, &ItemDelta> = deltas.iter().map(|d| (d.id.as_str(), d)).collect();
        assert_eq!(deltas.len(), 4);
        assert_eq!(by_id["blue_extract"].delta, -20);
        assert_eq!(by_id["blue_extract"].previous_count, 100);
        assert_eq!(by_id["blue_extract"].current_count, 80);
        assert_eq!(by_id["star_jelly"].delta, 1);
        assert_eq!(by_id["old_ticket"].delta, -2);
        assert_eq!(by_id["new_egg"].delta, 1);
        assert_eq!(by_id["new_egg"].display_name, "New Egg");
        // Unchanged gumdrops are omitted.
        assert!(!by_id.contains_key("gumdrops"));
    }

    #[test]
    fn snapshot_lookup_helpers_accept_ids_names_and_case_variants() {
        let mut scanner = reading_scanner(1_000);
        scanner
            .ingest_ocr(
                &[
                    RawItemCount::new("Blue Extract", 120, 0.9),
                    RawItemCount::new("Star Jelly", 6, 0.9),
                    RawItemCount::new("Gumdrops", 0, 0.9),
                ],
                1_100,
            )
            .unwrap();
        let snapshot = scanner.finish_scan(1_200).unwrap();
        assert_eq!(snapshot.count_of("blue_extract"), Some(120));
        assert_eq!(snapshot.count_of("Blue Extract"), Some(120));
        assert_eq!(snapshot.count_of("BLUE   EXTRACT"), Some(120));
        assert_eq!(snapshot.count_of("star jelly"), Some(6));
        assert_eq!(snapshot.count_of("gumdrops"), Some(0));
        assert_eq!(snapshot.count_of("missing"), None);
        assert!(snapshot.has_at_least("Blue Extract", 120));
        assert!(snapshot.has_at_least("Blue Extract", 0));
        assert!(!snapshot.has_at_least("Blue Extract", 121));
        assert!(!snapshot.has_at_least("Gumdrops", 1));
        assert!(!snapshot.has_at_least("Missing", 1));

        // Scanner-level helpers delegate to the current snapshot.
        assert_eq!(scanner.count_of("Star Jelly"), Some(6));
        assert!(scanner.has_at_least("blueextract", 100));
        assert!(!scanner.has_at_least("blueextract", 500));

        // No snapshot yet: helpers return None/false.
        let fresh = InventoryScannerState::new(config());
        assert_eq!(fresh.count_of("Blue Extract"), None);
        assert!(!fresh.has_at_least("Blue Extract", 1));
        assert!(fresh.deltas().is_empty());
    }

    #[test]
    fn snapshot_and_item_round_trip_through_json() {
        let mut scanner = reading_scanner(1_000);
        scanner
            .ingest_ocr(&[RawItemCount::new("Blue Extract", 10, 0.9)], 1_100)
            .unwrap();
        let snapshot = scanner.finish_scan(1_200).unwrap();
        let json = serde_json::to_string(&snapshot).unwrap();
        let parsed: InventorySnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, snapshot);
        assert_eq!(parsed.items["blue_extract"].display_name, "Blue Extract");
    }
}
