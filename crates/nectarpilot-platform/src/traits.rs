//! Shared platform DTOs, safety types, traits and pure-Rust helpers.
//!
//! Everything in this module is platform independent so it can be used and
//! unit-tested on every OS without touching native APIs.

use crate::error::PlatformError;
use nectarpilot_vision::RgbFrame;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Window description
// ---------------------------------------------------------------------------

/// Geometry and identity of a candidate game window (client area in screen
/// pixels, DPI scale relative to 96 DPI).
#[derive(Debug, Clone, PartialEq)]
pub struct GameWindowInfo {
    pub hwnd: u64,
    pub pid: u32,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub dpi_scale: f32,
    pub is_minimized: bool,
    pub is_elevated: bool,
}

impl GameWindowInfo {
    /// Client area in pixels.
    pub fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    /// Returns true when the window has a non-empty client area.
    pub fn has_client_area(&self) -> bool {
        self.width > 0 && self.height > 0
    }

    /// Aspect ratio of the client area, or `None` for an empty window.
    pub fn aspect_ratio(&self) -> Option<f32> {
        if self.height == 0 {
            None
        } else {
            Some(self.width as f32 / self.height as f32)
        }
    }

    pub fn client_origin(&self) -> (i32, i32) {
        (self.x, self.y)
    }
}

// ---------------------------------------------------------------------------
// Region of interest
// ---------------------------------------------------------------------------

/// A crop rectangle that is either normalized (`0.0..=1.0` fractions of the
/// frame) or expressed in raw pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoiRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub normalized: bool,
}

/// An integer pixel rectangle guaranteed to lie inside a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl RoiRect {
    /// Full-frame normalized rectangle.
    pub fn full() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            normalized: true,
        }
    }

    /// Create a normalized rectangle. Validation happens in [`Self::validate`]
    /// / [`Self::clamp_to`]; prefer this constructor so obvious mistakes fail
    /// early.
    pub fn normalized(x: f32, y: f32, width: f32, height: f32) -> Result<Self, PlatformError> {
        let rect = Self {
            x,
            y,
            width,
            height,
            normalized: true,
        };
        rect.validate()?;
        Ok(rect)
    }

    /// Create a pixel rectangle. Zero width/height is rejected.
    pub fn pixels(x: u32, y: u32, width: u32, height: u32) -> Result<Self, PlatformError> {
        let rect = Self {
            x: x as f32,
            y: y as f32,
            width: width as f32,
            height: height as f32,
            normalized: false,
        };
        rect.validate()?;
        Ok(rect)
    }

    /// Validate finite geometry and positive size.
    pub fn validate(&self) -> Result<(), PlatformError> {
        let values = [self.x, self.y, self.width, self.height];
        if values.iter().any(|v| !v.is_finite()) {
            return Err(PlatformError::InvalidInput(
                "ROI coordinates must be finite".to_owned(),
            ));
        }
        if self.x < 0.0 || self.y < 0.0 {
            return Err(PlatformError::InvalidInput(
                "ROI origin must be non-negative".to_owned(),
            ));
        }
        if self.width <= 0.0 || self.height <= 0.0 {
            return Err(PlatformError::InvalidInput(
                "ROI width and height must be positive".to_owned(),
            ));
        }
        if self.normalized && (self.x > 1.0 || self.y > 1.0) {
            return Err(PlatformError::InvalidInput(
                "normalized ROI origin must be within 0.0..=1.0".to_owned(),
            ));
        }
        Ok(())
    }

    /// Convert to a pixel rectangle and clamp it to the given frame size.
    ///
    /// A rectangle that lies completely outside the frame (or collapses to zero
    /// pixels) is rejected.
    pub fn clamp_to(&self, frame_w: u32, frame_h: u32) -> Result<PixelRect, PlatformError> {
        self.validate()?;
        if frame_w == 0 || frame_h == 0 {
            return Err(PlatformError::InvalidInput(
                "frame dimensions must be non-zero".to_owned(),
            ));
        }

        let (x1, y1, x2, y2): (u64, u64, u64, u64) = if self.normalized {
            let fw = f64::from(frame_w);
            let fh = f64::from(frame_h);
            let x1 = (f64::from(self.x) * fw).floor().max(0.0);
            let y1 = (f64::from(self.y) * fh).floor().max(0.0);
            let x2 = (f64::from(self.x + self.width) * fw).ceil().max(0.0);
            let y2 = (f64::from(self.y + self.height) * fh).ceil().max(0.0);
            (
                (x1 as u64).min(u64::from(frame_w)),
                (y1 as u64).min(u64::from(frame_h)),
                (x2 as u64).min(u64::from(frame_w)),
                (y2 as u64).min(u64::from(frame_h)),
            )
        } else {
            let x1 = (self.x.floor() as u64).min(u64::from(frame_w));
            let y1 = (self.y.floor() as u64).min(u64::from(frame_h));
            let x2 = ((self.x + self.width).ceil() as u64).min(u64::from(frame_w));
            let y2 = ((self.y + self.height).ceil() as u64).min(u64::from(frame_h));
            (x1, y1, x2, y2)
        };

        if x2 <= x1 || y2 <= y1 {
            return Err(PlatformError::InvalidInput(
                "ROI does not intersect the frame".to_owned(),
            ));
        }

        Ok(PixelRect {
            x: x1 as u32,
            y: y1 as u32,
            width: (x2 - x1) as u32,
            height: (y2 - y1) as u32,
        })
    }
}

/// Copy a sub-rectangle out of an [`RgbFrame`].
pub fn crop_rgb_frame(frame: &RgbFrame, rect: PixelRect) -> Result<RgbFrame, PlatformError> {
    if rect.width == 0 || rect.height == 0 {
        return Err(PlatformError::InvalidInput(
            "crop rectangle must be non-empty".to_owned(),
        ));
    }
    let x_end = rect
        .x
        .checked_add(rect.width)
        .ok_or_else(|| PlatformError::InvalidInput("crop rectangle overflow".to_owned()))?;
    let y_end = rect
        .y
        .checked_add(rect.height)
        .ok_or_else(|| PlatformError::InvalidInput("crop rectangle overflow".to_owned()))?;
    if x_end > frame.width() || y_end > frame.height() {
        return Err(PlatformError::InvalidInput(
            "crop rectangle exceeds frame bounds".to_owned(),
        ));
    }

    let src = frame.as_rgb();
    let src_stride = frame.width() as usize * 3;
    let row_bytes = rect.width as usize * 3;
    let mut out = Vec::with_capacity(row_bytes * rect.height as usize);
    for row in 0..rect.height as usize {
        let y = rect.y as usize + row;
        let start = y * src_stride + rect.x as usize * 3;
        out.extend_from_slice(&src[start..start + row_bytes]);
    }
    RgbFrame::from_rgb(rect.width, rect.height, out)
        .map_err(|err| PlatformError::Capture(format!("failed to build cropped frame: {err}")))
}

// ---------------------------------------------------------------------------
// Capture mode selection / demotion
// ---------------------------------------------------------------------------

/// Capture backend preference. `Auto` walks the full fallback chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaptureMode {
    Auto,
    WindowWgc,
    DxgiDuplication,
    BitBlt,
    PrintWindow,
}

impl CaptureMode {
    pub fn name(self) -> &'static str {
        match self {
            CaptureMode::Auto => "auto",
            CaptureMode::WindowWgc => "window-wgc",
            CaptureMode::DxgiDuplication => "dxgi-duplication",
            CaptureMode::BitBlt => "bitblt",
            CaptureMode::PrintWindow => "printwindow",
        }
    }

    /// Ordered list of concrete modes to try for this preference. Always
    /// contains at least one concrete (non-`Auto`) mode.
    pub fn fallback_chain(self) -> &'static [CaptureMode] {
        const AUTO: &[CaptureMode] = &[
            CaptureMode::WindowWgc,
            CaptureMode::DxgiDuplication,
            CaptureMode::PrintWindow,
            CaptureMode::BitBlt,
        ];
        const WGC: &[CaptureMode] = &[
            CaptureMode::WindowWgc,
            CaptureMode::DxgiDuplication,
            CaptureMode::PrintWindow,
            CaptureMode::BitBlt,
        ];
        const DXGI: &[CaptureMode] = &[
            CaptureMode::DxgiDuplication,
            CaptureMode::PrintWindow,
            CaptureMode::BitBlt,
        ];
        const PRINT_WINDOW: &[CaptureMode] = &[CaptureMode::PrintWindow, CaptureMode::BitBlt];
        const BITBLT: &[CaptureMode] = &[CaptureMode::BitBlt];
        match self {
            CaptureMode::Auto => AUTO,
            CaptureMode::WindowWgc => WGC,
            CaptureMode::DxgiDuplication => DXGI,
            CaptureMode::PrintWindow => PRINT_WINDOW,
            CaptureMode::BitBlt => BITBLT,
        }
    }
}

/// One entry in the demotion history of a [`CaptureModeSelector`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureDemotion {
    pub from: CaptureMode,
    pub to: CaptureMode,
    pub reason: String,
    /// Number of consecutive failures that triggered the demotion (0 for an
    /// immediate availability probe failure).
    pub consecutive_failures: u32,
    /// `true` when the mode was probed and is unavailable for the lifetime of
    /// the selector (never retried during cooldown recovery).
    pub permanent: bool,
}

/// Small deterministic state machine that tracks consecutive capture failures,
/// demotes to the next mode in the fallback chain, and allows recovery back to
/// the preferred mode after a cooldown.
#[derive(Debug)]
pub struct CaptureModeSelector {
    requested: CaptureMode,
    chain: Vec<CaptureMode>,
    index: usize,
    consecutive_failures: u32,
    failures_by_mode: HashMap<CaptureMode, u32>,
    total_failures: u64,
    failure_threshold: u32,
    cooldown: Duration,
    demoted_at: Option<Instant>,
    unavailable: HashSet<CaptureMode>,
    history: Vec<CaptureDemotion>,
}

impl CaptureModeSelector {
    pub fn new(requested: CaptureMode) -> Self {
        Self {
            requested,
            chain: requested.fallback_chain().to_vec(),
            index: 0,
            consecutive_failures: 0,
            failures_by_mode: HashMap::new(),
            total_failures: 0,
            failure_threshold: 3,
            cooldown: Duration::from_secs(30),
            demoted_at: None,
            unavailable: HashSet::new(),
            history: Vec::new(),
        }
    }

    /// Number of consecutive failures before demoting to the next mode
    /// (minimum 1, default 3).
    pub fn with_failure_threshold(mut self, threshold: u32) -> Self {
        self.failure_threshold = threshold.max(1);
        self
    }

    /// How long a soft-demoted selector waits before trying to promote back to
    /// the preferred mode (default 30s).
    pub fn with_cooldown(mut self, cooldown: Duration) -> Self {
        self.cooldown = cooldown;
        self
    }

    pub fn requested(&self) -> CaptureMode {
        self.requested
    }

    /// The concrete mode currently in use (never `Auto`).
    pub fn current_mode(&self) -> CaptureMode {
        self.chain[self.index]
    }

    /// Alias for [`Self::current_mode`].
    pub fn mode(&self) -> CaptureMode {
        self.current_mode()
    }

    /// Consecutive failures of the currently active mode.
    pub fn consecutive_failures(&self) -> u32 {
        self.consecutive_failures
    }

    /// Consecutive failures recorded for a specific mode (0 when none).
    pub fn consecutive_failures_for(&self, mode: CaptureMode) -> u32 {
        self.failures_by_mode.get(&mode).copied().unwrap_or(0)
    }

    pub fn total_failures(&self) -> u64 {
        self.total_failures
    }

    pub fn failure_threshold(&self) -> u32 {
        self.failure_threshold
    }

    pub fn demotion_history(&self) -> &[CaptureDemotion] {
        &self.history
    }

    pub fn is_demoted(&self) -> bool {
        self.index > 0
    }

    pub fn is_unavailable(&self, mode: CaptureMode) -> bool {
        self.unavailable.contains(&mode)
    }

    /// Reset the consecutive failure counter after a good frame.
    pub fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.failures_by_mode.insert(self.current_mode(), 0);
    }

    /// Record a failed capture and demote once the consecutive failure
    /// threshold is reached. Returns the active mode after the call.
    pub fn record_failure(&mut self, reason: &str) -> CaptureMode {
        self.total_failures = self.total_failures.saturating_add(1);
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        self.failures_by_mode
            .insert(self.current_mode(), self.consecutive_failures);
        if self.consecutive_failures >= self.failure_threshold {
            let failures = self.consecutive_failures;
            if self.demote_next(reason, failures, false) {
                self.demoted_at = Some(Instant::now());
            }
        }
        self.current_mode()
    }

    /// Mark a mode as permanently unavailable (e.g. a GPU/WinRT probe failed).
    /// If it is the active mode the selector immediately demotes.
    pub fn mark_unavailable(&mut self, mode: CaptureMode, reason: &str) -> CaptureMode {
        self.unavailable.insert(mode);
        if mode == self.current_mode() {
            let failures = self.consecutive_failures;
            if self.demote_next(reason, failures, true) {
                self.demoted_at = Some(Instant::now());
            }
        }
        self.current_mode()
    }

    /// Promote back to the preferred (first available) mode once the cooldown
    /// has elapsed. Returns `Some(new_mode)` when a promotion happened.
    pub fn maybe_recover(&mut self) -> Option<CaptureMode> {
        if self.index == 0 {
            return None;
        }
        let elapsed = self
            .demoted_at
            .map(|at| at.elapsed())
            .unwrap_or(Duration::MAX);
        if elapsed < self.cooldown {
            return None;
        }
        let candidate = (0..self.index).find(|&i| !self.unavailable.contains(&self.chain[i]))?;
        self.index = candidate;
        self.consecutive_failures = 0;
        self.failures_by_mode.insert(self.current_mode(), 0);
        self.demoted_at = None;
        Some(self.current_mode())
    }

    fn demote_next(&mut self, reason: &str, failures: u32, permanent: bool) -> bool {
        let next = ((self.index + 1)..self.chain.len())
            .find(|&i| !self.unavailable.contains(&self.chain[i]));
        let Some(next_index) = next else {
            return false;
        };
        let from = self.current_mode();
        self.failures_by_mode.insert(from, 0);
        self.index = next_index;
        self.consecutive_failures = 0;
        let to = self.current_mode();
        self.failures_by_mode.insert(to, 0);
        self.history.push(CaptureDemotion {
            from,
            to,
            reason: reason.to_owned(),
            consecutive_failures: failures,
            permanent,
        });
        true
    }
}

// ---------------------------------------------------------------------------
// Frame pacing
// ---------------------------------------------------------------------------

/// Deterministic frame interval pacer with backpressure: frames that overrun
/// the interval drop missed slots and resynchronize instead of bursting.
#[derive(Debug, Clone)]
pub struct FpsPacer {
    target_fps: f32,
    interval: Duration,
    next_deadline: Option<Instant>,
    dropped_frames: u64,
}

impl FpsPacer {
    pub const MIN_FPS: f32 = 1.0;
    pub const MAX_FPS: f32 = 240.0;
    pub const DEFAULT_FPS: f32 = 30.0;

    /// Build a pacer for `target_fps`. Non-finite values fall back to 30 FPS;
    /// finite values are clamped to `1.0..=240.0`.
    pub fn new(target_fps: f32) -> Self {
        let fps = if target_fps.is_finite() {
            target_fps.clamp(Self::MIN_FPS, Self::MAX_FPS)
        } else {
            Self::DEFAULT_FPS
        };
        Self {
            target_fps: fps,
            interval: Duration::from_secs_f64(1.0 / f64::from(fps)),
            next_deadline: None,
            dropped_frames: 0,
        }
    }

    pub fn target_fps(&self) -> f32 {
        self.target_fps
    }

    pub fn interval(&self) -> Duration {
        self.interval
    }

    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    /// Forget the current schedule (next call behaves like the first frame).
    pub fn reset(&mut self) {
        self.next_deadline = None;
    }

    /// Pure scheduling step: given the instant the previous frame finished,
    /// returns how long the caller should sleep before starting the next frame
    /// and advances the schedule.
    pub fn next_delay_at(&mut self, finished_at: Instant) -> Duration {
        match self.next_deadline {
            None => {
                self.next_deadline = Some(finished_at + self.interval);
                self.interval
            }
            Some(deadline) => {
                if finished_at < deadline {
                    let delay = deadline - finished_at;
                    self.next_deadline = Some(deadline + self.interval);
                    delay
                } else if finished_at == deadline {
                    self.next_deadline = Some(deadline + self.interval);
                    Duration::ZERO
                } else {
                    let late = finished_at - deadline;
                    let interval_nanos = self.interval.as_nanos().max(1);
                    let missed = (late.as_nanos() / interval_nanos) as u64 + 1;
                    self.dropped_frames = self.dropped_frames.saturating_add(missed);
                    self.next_deadline = Some(finished_at + self.interval);
                    Duration::ZERO
                }
            }
        }
    }

    /// Sleep until the next frame slot.
    pub fn wait(&mut self) {
        let delay = self.next_delay_at(Instant::now());
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
}

// ---------------------------------------------------------------------------
// Hotkeys
// ---------------------------------------------------------------------------

/// Global hotkey events emitted by a [`GlobalHotkeyGuard`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyEvent {
    Start,
    Pause,
    Stop,
    KillSwitch,
}

// ---------------------------------------------------------------------------
// Roblox join URI parsing
// ---------------------------------------------------------------------------

/// Parsed Roblox private-server / share / place target.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RobloxJoinTarget {
    PlaceId {
        place_id: u64,
        link_code: Option<String>,
    },
    ShareLink {
        code: String,
    },
    Instance {
        place_id: u64,
        job_id: String,
    },
}

fn invalid_join(msg: impl Into<String>) -> PlatformError {
    PlatformError::InvalidJoinUri(msg.into())
}

fn parse_place_id(raw: &str) -> Result<u64, PlatformError> {
    if raw.is_empty()
        || raw.len() > 20
        || !raw.bytes().all(|b| b.is_ascii_digit())
        || raw.starts_with('0')
    {
        return Err(invalid_join(format!("invalid place id '{raw}'")));
    }
    let place_id: u64 = raw
        .parse()
        .map_err(|_| invalid_join(format!("invalid place id '{raw}'")))?;
    if place_id == 0 {
        return Err(invalid_join("place id must be non-zero"));
    }
    Ok(place_id)
}

fn is_valid_code(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 128
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn parse_query(raw: &str) -> Result<Vec<(String, String)>, PlatformError> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let mut pairs = Vec::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair
            .split_once('=')
            .ok_or_else(|| invalid_join("query parameter is missing '='"))?;
        if key.is_empty() {
            return Err(invalid_join("empty query parameter name"));
        }
        pairs.push((key.to_owned(), value.to_owned()));
    }
    Ok(pairs)
}

fn query_single<'a>(
    pairs: &'a [(String, String)],
    name: &str,
) -> Result<Option<&'a str>, PlatformError> {
    let mut found = None;
    for (key, value) in pairs {
        if key == name {
            if found.is_some() {
                return Err(invalid_join(format!("duplicate query parameter '{name}'")));
            }
            found = Some(value.as_str());
        }
    }
    Ok(found)
}

fn reject_unknown_query(pairs: &[(String, String)], allowed: &[&str]) -> Result<(), PlatformError> {
    for (key, _) in pairs {
        if !allowed.contains(&key.as_str()) {
            return Err(invalid_join(format!("unexpected query parameter '{key}'")));
        }
    }
    Ok(())
}

fn parse_roblox_scheme(rest: &str) -> Result<RobloxJoinTarget, PlatformError> {
    let body = rest
        .strip_prefix("//")
        .ok_or_else(|| invalid_join("roblox link must start with roblox://"))?;
    if body.contains('#') {
        return Err(invalid_join("roblox link must not contain a fragment"));
    }
    let query = if let Some(after) = body.strip_prefix("experiences/start?") {
        after
    } else if body.starts_with("experiences/") || body.contains('/') {
        return Err(invalid_join("unsupported roblox:// path"));
    } else {
        body
    };
    let pairs = parse_query(query)?;
    reject_unknown_query(&pairs, &["placeId", "gameInstanceId"])?;
    let Some(place_raw) = query_single(&pairs, "placeId")? else {
        return Err(invalid_join("roblox link is missing placeId"));
    };
    let place_id = parse_place_id(place_raw)?;
    if let Some(job_id) = query_single(&pairs, "gameInstanceId")? {
        if !is_valid_code(job_id) {
            return Err(invalid_join("invalid gameInstanceId"));
        }
        Ok(RobloxJoinTarget::Instance {
            place_id,
            job_id: job_id.to_owned(),
        })
    } else {
        Ok(RobloxJoinTarget::PlaceId {
            place_id,
            link_code: None,
        })
    }
}

fn parse_https_link(rest: &str) -> Result<RobloxJoinTarget, PlatformError> {
    let without_slashes = rest
        .strip_prefix("//")
        .ok_or_else(|| invalid_join("https link is missing '//'"))?;
    if without_slashes.is_empty() {
        return Err(invalid_join("https link is missing a host"));
    }
    let authority_end = without_slashes
        .find(['/', '?', '#'])
        .unwrap_or(without_slashes.len());
    let authority = &without_slashes[..authority_end];
    if authority.is_empty() {
        return Err(invalid_join("https link is missing a host"));
    }
    if authority.contains('@') {
        return Err(invalid_join("userinfo is not allowed in Roblox links"));
    }
    if authority.contains(':') {
        return Err(invalid_join(
            "explicit ports are not allowed in Roblox links",
        ));
    }
    let host = authority.to_ascii_lowercase();
    let host_ok = matches!(
        host.as_str(),
        "roblox.com" | "www.roblox.com" | "web.roblox.com" | "m.roblox.com"
    );
    if !host_ok {
        return Err(invalid_join(format!("untrusted host '{authority}'")));
    }

    let after_authority = &without_slashes[authority_end..];
    let without_fragment = after_authority
        .split_once('#')
        .map(|(head, _)| head)
        .unwrap_or(after_authority);
    let (path, query_raw) = match without_fragment.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (without_fragment, None),
    };
    let pairs = match query_raw {
        Some(q) => parse_query(q)?,
        None => Vec::new(),
    };
    let segments: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    if segments.first().copied() != Some("") {
        return Err(invalid_join("https path must be absolute"));
    }
    let segments = &segments[1..];

    match segments {
        ["games", place_raw] | ["games", place_raw, _] => {
            let place_id = parse_place_id(place_raw)?;
            reject_unknown_query(&pairs, &["privateServerLinkCode"])?;
            let link_code = match query_single(&pairs, "privateServerLinkCode")? {
                Some(code) => {
                    if !is_valid_code(code) {
                        return Err(invalid_join("invalid privateServerLinkCode"));
                    }
                    Some(code.to_owned())
                }
                None => None,
            };
            Ok(RobloxJoinTarget::PlaceId {
                place_id,
                link_code,
            })
        }
        ["share"] => {
            reject_unknown_query(&pairs, &["code", "type"])?;
            let code = query_single(&pairs, "code")?
                .ok_or_else(|| invalid_join("share link is missing code"))?;
            if !is_valid_code(code) {
                return Err(invalid_join("invalid share link code"));
            }
            if let Some(kind) = query_single(&pairs, "type")? {
                if !kind.eq_ignore_ascii_case("server") {
                    return Err(invalid_join(format!(
                        "unsupported share link type '{kind}'"
                    )));
                }
            }
            Ok(RobloxJoinTarget::ShareLink {
                code: code.to_owned(),
            })
        }
        _ => Err(invalid_join(
            "not a Roblox private-server, share, place or instance link",
        )),
    }
}

/// Parse a Roblox join URI safely (pure Rust, no network or shell access).
///
/// Accepted forms:
/// - `https://www.roblox.com/games/<place_id>[/<slug>][?privateServerLinkCode=<code>]`
/// - `https://www.roblox.com/share?code=<code>[&type=Server]`
/// - `roblox://placeId=<place_id>[&gameInstanceId=<job_id>]`
/// - `roblox://experiences/start?placeId=<place_id>[&gameInstanceId=<job_id>]`
///
/// Non-HTTPS web links, unrelated domains, userinfo, explicit ports, control
/// characters, malformed numeric IDs and oversized codes are rejected.
pub fn parse_roblox_join_uri(uri: &str) -> Result<RobloxJoinTarget, PlatformError> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return Err(invalid_join("link is empty"));
    }
    if trimmed.len() > 2048 {
        return Err(invalid_join("link is too long"));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(invalid_join(
            "link contains whitespace or control characters",
        ));
    }
    if trimmed.contains('\\') {
        return Err(invalid_join("link contains a backslash"));
    }
    let colon = trimmed
        .find(':')
        .ok_or_else(|| invalid_join("link is missing a scheme"))?;
    let scheme = trimmed[..colon].to_ascii_lowercase();
    let rest = &trimmed[colon + 1..];
    match scheme.as_str() {
        "roblox" => parse_roblox_scheme(rest),
        "https" => parse_https_link(rest),
        "http" => Err(invalid_join("insecure http links are not accepted")),
        other => Err(invalid_join(format!("unsupported scheme '{other}'"))),
    }
}

// ---------------------------------------------------------------------------
// Explicit live-input safety token
// ---------------------------------------------------------------------------

/// Proof that the caller explicitly acknowledged live OS input injection.
///
/// This type intentionally does not implement `Default`, `Clone` or `Copy`,
/// and its field is private, so it can only be obtained through
/// [`LiveInputUnlock::acknowledge_live_input`]. Native input backends require
/// one at construction time in addition to a shared kill-switch flag.
#[derive(Debug)]
#[must_use = "a LiveInputUnlock token must be passed to a live input backend"]
pub struct LiveInputUnlock {
    _private: (),
}

impl LiveInputUnlock {
    /// Explicitly acknowledge that live OS input is enabled and that the
    /// caller has wired an observable kill switch.
    pub fn acknowledge_live_input() -> Self {
        Self { _private: () }
    }
}

/// Pure rebind selection shared by native and mock window locators.
///
/// Preference order: the exact previous HWND, then the largest window of the
/// same process (an exact tie is ambiguous), then a unique game window overall
/// (handles a Roblox restart that assigned a new PID/HWND).
pub fn select_rebind_candidate(
    previous: &GameWindowInfo,
    candidates: &[GameWindowInfo],
) -> Result<GameWindowInfo, PlatformError> {
    if candidates.is_empty() {
        return Err(PlatformError::WindowNotFound(
            "no game windows found".to_owned(),
        ));
    }
    if let Some(same) = candidates.iter().find(|w| w.hwnd == previous.hwnd) {
        return Ok(same.clone());
    }
    let same_pid: Vec<&GameWindowInfo> = candidates
        .iter()
        .filter(|w| w.pid == previous.pid)
        .collect();
    if same_pid.is_empty() {
        if candidates.len() == 1 {
            return Ok(candidates[0].clone());
        }
        return Err(PlatformError::WindowNotFound(format!(
            "previous window {} disappeared and no unique replacement was found ({} candidates)",
            previous.hwnd,
            candidates.len()
        )));
    }
    let max_area = same_pid.iter().map(|w| w.area()).max().unwrap_or(0);
    let largest: Vec<&GameWindowInfo> = same_pid
        .iter()
        .copied()
        .filter(|w| w.area() == max_area)
        .collect();
    if largest.len() > 1 {
        return Err(PlatformError::WindowNotFound(format!(
            "process {} has several equally large windows",
            previous.pid
        )));
    }
    Ok(largest[0].clone())
}

// ---------------------------------------------------------------------------
// Platform traits
// ---------------------------------------------------------------------------

/// Locates game windows and rebinds after the HWND changes.
pub trait WindowLocator {
    fn find_game_windows(&self) -> Result<Vec<GameWindowInfo>, PlatformError>;
    fn rebind_window(&self, previous: &GameWindowInfo) -> Result<GameWindowInfo, PlatformError>;
}

/// Access to global hotkey events and the shared kill-switch state.
pub trait GlobalHotkeyGuard {
    fn is_kill_switch_triggered(&self) -> bool;
    fn reset_kill_switch(&self);
    fn poll_events(&self) -> Vec<HotkeyEvent>;
}

/// Secret storage (OS credential vault on Windows, in-memory for tests).
pub trait CredentialStore {
    fn get_secret(&self, key: &str) -> Result<Option<String>, PlatformError>;
    fn set_secret(&self, key: &str, value: &str) -> Result<(), PlatformError>;
    fn delete_secret(&self, key: &str) -> Result<(), PlatformError>;
}

/// Roblox join link parsing and process launching.
pub trait ProcessLauncher {
    /// Parse a private-server/share/place link. Defaults to
    /// [`parse_roblox_join_uri`].
    fn parse_private_server_uri(&self, uri: &str) -> Result<RobloxJoinTarget, PlatformError> {
        parse_roblox_join_uri(uri)
    }

    /// Read (never write) the registered Roblox launcher command.
    fn read_launch_command(&self) -> Result<String, PlatformError>;

    /// Launch a validated Roblox URI. Must only be invoked explicitly.
    fn launch_uri(&self, uri: &str) -> Result<(), PlatformError>;
}

// ---------------------------------------------------------------------------
// Secret validation + in-memory credential store
// ---------------------------------------------------------------------------

/// Maximum UTF-8 byte length accepted for a secret value (Windows Credential
/// Manager's generic credential blob limit).
pub(crate) const MAX_SECRET_VALUE_BYTES: usize = 2560;
pub(crate) const MAX_SECRET_KEY_BYTES: usize = 256;

pub(crate) fn validate_credential_key(key: &str) -> Result<(), PlatformError> {
    if key.is_empty() {
        return Err(PlatformError::Credentials(
            "credential key must not be empty".to_owned(),
        ));
    }
    if key.len() > MAX_SECRET_KEY_BYTES {
        return Err(PlatformError::Credentials(format!(
            "credential key exceeds {MAX_SECRET_KEY_BYTES} bytes"
        )));
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/' | b':'))
    {
        return Err(PlatformError::Credentials(
            "credential key contains unsupported characters".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_credential_value(value: &str) -> Result<(), PlatformError> {
    if value.len() > MAX_SECRET_VALUE_BYTES {
        return Err(PlatformError::Credentials(format!(
            "secret value exceeds {MAX_SECRET_VALUE_BYTES} bytes"
        )));
    }
    if value.contains('\0') {
        return Err(PlatformError::Credentials(
            "secret value must not contain NUL characters".to_owned(),
        ));
    }
    Ok(())
}

/// Thread-safe in-memory credential store for CI, tests and non-persistent
/// fallback use. Clones share the same backing map.
#[derive(Debug, Clone, Default)]
pub struct InMemoryCredentialStore {
    entries: Arc<Mutex<HashMap<String, String>>>,
}

impl InMemoryCredentialStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.lock().map(|map| map.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self
            .entries
            .lock()
            .map(|map| map.keys().cloned().collect())
            .unwrap_or_default();
        keys.sort();
        keys
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, HashMap<String, String>>, PlatformError> {
        self.entries
            .lock()
            .map_err(|_| PlatformError::Credentials("credential store lock poisoned".to_owned()))
    }
}

impl CredentialStore for InMemoryCredentialStore {
    fn get_secret(&self, key: &str) -> Result<Option<String>, PlatformError> {
        validate_credential_key(key)?;
        Ok(self.lock()?.get(key).cloned())
    }

    fn set_secret(&self, key: &str, value: &str) -> Result<(), PlatformError> {
        validate_credential_key(key)?;
        validate_credential_value(value)?;
        self.lock()?.insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete_secret(&self, key: &str) -> Result<(), PlatformError> {
        validate_credential_key(key)?;
        self.lock()?.remove(key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- parse_roblox_join_uri ----

    #[test]
    fn parses_private_server_place_link() {
        let target = parse_roblox_join_uri(
            "https://www.roblox.com/games/1818/Bee-Swarm-Simulator?privateServerLinkCode=AbC123_-xyz",
        )
        .unwrap();
        assert_eq!(
            target,
            RobloxJoinTarget::PlaceId {
                place_id: 1818,
                link_code: Some("AbC123_-xyz".to_owned()),
            }
        );
    }

    #[test]
    fn parses_plain_place_link_and_slugless_link() {
        assert_eq!(
            parse_roblox_join_uri("https://www.roblox.com/games/1818").unwrap(),
            RobloxJoinTarget::PlaceId {
                place_id: 1818,
                link_code: None,
            }
        );
        assert_eq!(
            parse_roblox_join_uri("https://roblox.com/games/1818/").unwrap(),
            RobloxJoinTarget::PlaceId {
                place_id: 1818,
                link_code: None,
            }
        );
    }

    #[test]
    fn parses_share_link() {
        assert_eq!(
            parse_roblox_join_uri("https://www.roblox.com/share?code=deadBEEF123&type=Server")
                .unwrap(),
            RobloxJoinTarget::ShareLink {
                code: "deadBEEF123".to_owned(),
            }
        );
        assert_eq!(
            parse_roblox_join_uri("https://www.roblox.com/share?code=abc123").unwrap(),
            RobloxJoinTarget::ShareLink {
                code: "abc123".to_owned(),
            }
        );
    }

    #[test]
    fn parses_roblox_protocol_links() {
        assert_eq!(
            parse_roblox_join_uri("roblox://placeId=1818&gameInstanceId=a1b2-c3d4").unwrap(),
            RobloxJoinTarget::Instance {
                place_id: 1818,
                job_id: "a1b2-c3d4".to_owned(),
            }
        );
        assert_eq!(
            parse_roblox_join_uri("roblox://experiences/start?placeId=1818&gameInstanceId=abc123")
                .unwrap(),
            RobloxJoinTarget::Instance {
                place_id: 1818,
                job_id: "abc123".to_owned(),
            }
        );
        assert_eq!(
            parse_roblox_join_uri("roblox://placeId=1818").unwrap(),
            RobloxJoinTarget::PlaceId {
                place_id: 1818,
                link_code: None,
            }
        );
    }

    #[test]
    fn rejects_invalid_and_hostile_links() {
        let bad = [
            "",
            "not a link",
            "http://www.roblox.com/games/1818",
            "https://evil.com/games/1818",
            "https://www.roblox.com.evil.com/games/1818",
            "https://evilroblox.com/games/1818",
            "https://www.roblox.com@evil.com/games/1818",
            "https://user:pass@www.roblox.com/games/1818",
            "https://www.roblox.com:443/games/1818",
            "https://www.roblox.com/games/1818?privateServerLinkCode=abc&privateServerLinkCode=def",
            "https://www.roblox.com/games/1818?privateServerLinkCode=",
            "https://www.roblox.com/games/1818?privateServerLinkCode=a b",
            "https://www.roblox.com/games/1818?privateServerLinkCode=abc%00",
            "https://www.roblox.com/games/abc",
            "https://www.roblox.com/games/0",
            "https://www.roblox.com/share?code=abc&type=Experience",
            "https://www.roblox.com/share",
            "https://www.roblox.com/users/1/profile",
            "javascript:alert(1)",
            "file:///C:/Windows/System32/calc.exe",
            "https://www.roblox.com\\@evil.com/games/1818",
            "roblox://placeId=1818&gameInstanceId=bad id",
            "roblox://placeId=1818&unknown=1",
            "https://www.roblox.com/games/1818\nhttps://evil.com",
        ];
        for input in bad {
            assert!(
                parse_roblox_join_uri(input).is_err(),
                "expected rejection for {input:?}"
            );
        }
    }

    // ---- CaptureModeSelector ----

    #[test]
    fn selector_demotes_after_consecutive_failures_and_recovers() {
        let mut selector = CaptureModeSelector::new(CaptureMode::PrintWindow)
            .with_failure_threshold(3)
            .with_cooldown(Duration::ZERO);
        assert_eq!(selector.current_mode(), CaptureMode::PrintWindow);

        selector.record_failure("first");
        selector.record_failure("second");
        assert_eq!(selector.current_mode(), CaptureMode::PrintWindow);
        assert!(selector.demotion_history().is_empty());
        assert_eq!(selector.consecutive_failures(), 2);
        assert_eq!(
            selector.consecutive_failures_for(CaptureMode::PrintWindow),
            2
        );
        assert_eq!(selector.consecutive_failures_for(CaptureMode::BitBlt), 0);

        assert_eq!(selector.record_failure("third"), CaptureMode::BitBlt);
        assert!(selector.is_demoted());
        // Leaving a mode resets its streak and starts the next mode fresh.
        assert_eq!(
            selector.consecutive_failures_for(CaptureMode::PrintWindow),
            0
        );
        assert_eq!(selector.consecutive_failures_for(CaptureMode::BitBlt), 0);
        assert_eq!(selector.demotion_history().len(), 1);
        let event = &selector.demotion_history()[0];
        assert_eq!(event.from, CaptureMode::PrintWindow);
        assert_eq!(event.to, CaptureMode::BitBlt);
        assert_eq!(event.reason, "third");
        assert_eq!(event.consecutive_failures, 3);
        assert!(!event.permanent);
        assert_eq!(selector.total_failures(), 3);

        // Success clears the streak; recovery happens after cooldown.
        selector.record_success();
        assert_eq!(selector.consecutive_failures(), 0);
        assert_eq!(selector.maybe_recover(), Some(CaptureMode::PrintWindow));
        assert_eq!(selector.current_mode(), CaptureMode::PrintWindow);
        assert!(!selector.is_demoted());
    }

    #[test]
    fn selector_respects_cooldown_before_recovery() {
        let mut selector = CaptureModeSelector::new(CaptureMode::BitBlt);
        assert_eq!(selector.current_mode(), CaptureMode::BitBlt);
        selector.record_failure("a");
        selector.record_failure("b");
        // BitBlt is the last mode in every chain: no demotion, no history.
        assert_eq!(selector.current_mode(), CaptureMode::BitBlt);
        assert!(selector.demotion_history().is_empty());
        assert_eq!(selector.maybe_recover(), None);

        // Soft demotion with a long cooldown can't recover immediately.
        let mut selector = CaptureModeSelector::new(CaptureMode::Auto)
            .with_failure_threshold(1)
            .with_cooldown(Duration::from_secs(3600));
        selector.mark_unavailable(CaptureMode::WindowWgc, "no wgc");
        assert_eq!(selector.current_mode(), CaptureMode::DxgiDuplication);
        selector.record_failure("dxgi lost");
        assert_eq!(selector.current_mode(), CaptureMode::PrintWindow);
        assert_eq!(selector.maybe_recover(), None);
        assert_eq!(selector.current_mode(), CaptureMode::PrintWindow);
    }

    #[test]
    fn selector_skips_permanently_unavailable_modes() {
        let mut selector = CaptureModeSelector::new(CaptureMode::Auto)
            .with_failure_threshold(2)
            .with_cooldown(Duration::ZERO);
        assert_eq!(selector.current_mode(), CaptureMode::WindowWgc);

        assert_eq!(
            selector.mark_unavailable(CaptureMode::WindowWgc, "wgc unsupported"),
            CaptureMode::DxgiDuplication
        );
        assert!(selector.is_unavailable(CaptureMode::WindowWgc));
        assert_eq!(
            selector.mark_unavailable(CaptureMode::DxgiDuplication, "no dxgi"),
            CaptureMode::PrintWindow
        );
        let history = selector.demotion_history();
        assert_eq!(history.len(), 2);
        assert!(history[0].permanent);
        assert_eq!(history[0].from, CaptureMode::WindowWgc);
        assert_eq!(history[1].from, CaptureMode::DxgiDuplication);
        assert_eq!(history[1].to, CaptureMode::PrintWindow);

        selector.record_failure("pw failed");
        assert_eq!(
            selector.record_failure("pw failed again"),
            CaptureMode::BitBlt
        );
        assert_eq!(selector.maybe_recover(), Some(CaptureMode::PrintWindow));
        // WGC and DXGI stay unavailable, so recovery lands on PrintWindow.
        assert_eq!(selector.current_mode(), CaptureMode::PrintWindow);
    }

    // ---- RoiRect ----

    #[test]
    fn roi_validation_rejects_bad_geometry() {
        assert!(RoiRect::normalized(f32::NAN, 0.0, 0.5, 0.5).is_err());
        assert!(RoiRect::normalized(-0.1, 0.0, 0.5, 0.5).is_err());
        assert!(RoiRect::normalized(0.0, 0.0, 0.0, 0.5).is_err());
        assert!(RoiRect::normalized(0.0, 0.0, 0.5, -1.0).is_err());
        assert!(RoiRect::normalized(1.2, 0.0, 0.5, 0.5).is_err());
        assert!(RoiRect::normalized(0.0, 0.0, f32::INFINITY, 0.5).is_err());
        assert!(RoiRect::pixels(0, 0, 0, 10).is_err());
        assert!(RoiRect::pixels(0, 0, 10, 0).is_err());
    }

    #[test]
    fn roi_clamps_normalized_and_pixel_rects() {
        let full = RoiRect::full();
        assert_eq!(
            full.clamp_to(1920, 1080).unwrap(),
            PixelRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080
            }
        );

        let quad = RoiRect::normalized(0.25, 0.5, 0.5, 0.5).unwrap();
        assert_eq!(
            quad.clamp_to(1920, 1080).unwrap(),
            PixelRect {
                x: 480,
                y: 540,
                width: 960,
                height: 540
            }
        );

        // Overflowing normalized ROI is clamped to the frame.
        let over = RoiRect::normalized(0.75, 0.75, 0.5, 0.5).unwrap();
        assert_eq!(
            over.clamp_to(100, 100).unwrap(),
            PixelRect {
                x: 75,
                y: 75,
                width: 25,
                height: 25
            }
        );

        // Pixel ROI partially outside the frame is clipped.
        let px = RoiRect::pixels(1800, 1000, 400, 400).unwrap();
        assert_eq!(
            px.clamp_to(1920, 1080).unwrap(),
            PixelRect {
                x: 1800,
                y: 1000,
                width: 120,
                height: 80
            }
        );
    }

    #[test]
    fn roi_rejects_zero_frame_and_out_of_frame() {
        assert!(RoiRect::full().clamp_to(0, 1080).is_err());
        assert!(RoiRect::full().clamp_to(1920, 0).is_err());
        let outside = RoiRect::pixels(2000, 10, 10, 10).unwrap();
        assert!(outside.clamp_to(1920, 1080).is_err());
        let edge = RoiRect::pixels(1, 0, 1, 1).unwrap();
        assert!(edge.clamp_to(1, 1).is_err());
        // A normalized rect just past the right edge collapses to zero width.
        let past_edge = RoiRect::normalized(1.0, 0.0, 0.1, 0.5).unwrap();
        assert!(past_edge.clamp_to(1, 1).is_err());
    }

    #[test]
    fn crop_rgb_frame_returns_requested_pixels() {
        let mut frame = RgbFrame::filled(4, 3, [0, 0, 0]);
        frame.set_pixel(1, 1, [10, 20, 30]);
        frame.set_pixel(2, 1, [40, 50, 60]);
        let rect = PixelRect {
            x: 1,
            y: 1,
            width: 2,
            height: 1,
        };
        let cropped = crop_rgb_frame(&frame, rect).unwrap();
        assert_eq!(cropped.width(), 2);
        assert_eq!(cropped.height(), 1);
        assert_eq!(cropped.pixel(0, 0), [10, 20, 30]);
        assert_eq!(cropped.pixel(1, 0), [40, 50, 60]);
        let too_big = PixelRect {
            x: 3,
            y: 2,
            width: 2,
            height: 2,
        };
        assert!(crop_rgb_frame(&frame, too_big).is_err());
    }

    // ---- FpsPacer ----

    #[test]
    fn fps_pacer_intervals_and_clamping() {
        let pacer = FpsPacer::new(60.0);
        assert!((pacer.target_fps() - 60.0).abs() < f32::EPSILON);
        let secs = pacer.interval().as_secs_f64();
        assert!((secs - 1.0 / 60.0).abs() < 1e-6, "interval was {secs}");

        assert_eq!(FpsPacer::new(0.0).target_fps(), FpsPacer::MIN_FPS);
        assert_eq!(FpsPacer::new(-5.0).target_fps(), FpsPacer::MIN_FPS);
        assert_eq!(FpsPacer::new(10_000.0).target_fps(), FpsPacer::MAX_FPS);
        assert_eq!(FpsPacer::new(f32::NAN).target_fps(), FpsPacer::DEFAULT_FPS);
    }

    #[test]
    fn fps_pacer_schedules_and_drops_missed_slots() {
        let start = Instant::now();
        let mut pacer = FpsPacer::new(100.0); // 10ms interval
        let interval = Duration::from_millis(10);
        assert_eq!(pacer.interval(), interval);

        // First call starts the schedule and waits one interval.
        assert_eq!(pacer.next_delay_at(start), interval);
        // Next deadline is start + 10ms; finish after 4ms -> wait 6ms.
        assert_eq!(
            pacer.next_delay_at(start + Duration::from_millis(4)),
            Duration::from_millis(6)
        );
        // Next deadline is start + 20ms. Exactly on time -> zero delay.
        assert_eq!(
            pacer.next_delay_at(start + Duration::from_millis(20)),
            Duration::ZERO
        );
        // Next deadline is start + 30ms. Finishing at 45ms overruns by 15ms.
        assert_eq!(
            pacer.next_delay_at(start + Duration::from_millis(45)),
            Duration::ZERO
        );
        assert_eq!(pacer.dropped_frames(), 2);
        // Resynced deadline is 45 + 10 = 55ms; a frame ending at 50ms waits 5ms.
        assert_eq!(
            pacer.next_delay_at(start + Duration::from_millis(50)),
            Duration::from_millis(5)
        );

        pacer.reset();
        assert_eq!(pacer.next_delay_at(start), interval);
    }

    #[test]
    fn fps_pacer_wait_is_bounded() {
        let mut pacer = FpsPacer::new(240.0);
        let started = Instant::now();
        pacer.wait();
        let elapsed = started.elapsed();
        assert!(elapsed >= Duration::from_millis(2), "elapsed {elapsed:?}");
        assert_eq!(pacer.dropped_frames(), 0);
    }

    // ---- InMemoryCredentialStore ----

    #[test]
    fn in_memory_credential_store_crud() {
        let store = InMemoryCredentialStore::new();
        assert!(store.is_empty());
        assert_eq!(store.get_secret("discord.token").unwrap(), None);

        store.set_secret("discord.token", "secret-value").unwrap();
        store.set_secret("relay.psk", "abc").unwrap();
        assert_eq!(store.len(), 2);
        assert_eq!(
            store.get_secret("discord.token").unwrap(),
            Some("secret-value".to_owned())
        );
        assert_eq!(
            store.keys(),
            vec!["discord.token".to_owned(), "relay.psk".to_owned()]
        );

        store.set_secret("discord.token", "rotated").unwrap();
        assert_eq!(
            store.get_secret("discord.token").unwrap(),
            Some("rotated".to_owned())
        );

        store.delete_secret("discord.token").unwrap();
        assert_eq!(store.get_secret("discord.token").unwrap(), None);
        // Deleting a missing key is idempotent.
        store.delete_secret("discord.token").unwrap();

        // Clones share backing state.
        let clone = store.clone();
        clone.set_secret("clone.key", "v").unwrap();
        assert_eq!(store.get_secret("clone.key").unwrap(), Some("v".to_owned()));
    }

    #[test]
    fn in_memory_credential_store_validates_keys_and_values() {
        let store = InMemoryCredentialStore::new();
        assert!(matches!(
            store.get_secret(""),
            Err(PlatformError::Credentials(_))
        ));
        assert!(matches!(
            store.set_secret("bad key", "v"),
            Err(PlatformError::Credentials(_))
        ));
        assert!(matches!(
            store.set_secret("good", &"x".repeat(MAX_SECRET_VALUE_BYTES + 1)),
            Err(PlatformError::Credentials(_))
        ));
        assert!(matches!(
            store.set_secret("good", "a\0b"),
            Err(PlatformError::Credentials(_))
        ));
        assert!(store.is_empty());
    }

    // ---- LiveInputUnlock ----

    #[test]
    fn live_input_unlock_can_only_be_acknowledged_explicitly() {
        let unlock = LiveInputUnlock::acknowledge_live_input();
        let _ = format!("{unlock:?}");
    }
}
