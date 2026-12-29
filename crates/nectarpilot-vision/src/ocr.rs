//! OCR trait, pure-Rust 5x7 glyph fallback, temporal ROI cache, and optional
//! Windows.Media.Ocr engine.

use crate::error::VisionError;
use crate::frame::RgbFrame;
use crate::frame_pool::{crop_frame, rgb_to_gray};
use nectarpilot_core::BoundingBox;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;

/// A recognized piece of text with its bounding box in frame coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextRegion {
    pub text: String,
    pub confidence: f32,
    pub bbox: BoundingBox,
}

/// Common interface for all OCR backends.
pub trait OcrEngine: Send + Sync {
    fn name(&self) -> &'static str;
    fn read_text(
        &self,
        frame: &RgbFrame,
        region: Option<BoundingBox>,
    ) -> Result<Vec<TextRegion>, VisionError>;
}

// ---------------------------------------------------------------------------
// Original clean-room 5x7 bitmap font (digits, uppercase A-Z, punctuation)
// ---------------------------------------------------------------------------

pub(crate) const GLYPH_WIDTH: usize = 5;
pub(crate) const GLYPH_HEIGHT: usize = 7;

/// Original 5x7 glyph prototypes authored for NectarPilot. Rows are top to
/// bottom, `#` marks an inked cell.
pub(crate) const GLYPH_FONT: &[(char, [&str; 7])] = &[
    (
        '0',
        [
            ".###.", "#...#", "#..##", "#.#.#", "##..#", "#...#", ".###.",
        ],
    ),
    (
        '1',
        [
            "..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ],
    ),
    (
        '2',
        [
            ".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####",
        ],
    ),
    (
        '3',
        [
            ".###.", "#...#", "....#", "..##.", "....#", "#...#", ".###.",
        ],
    ),
    (
        '4',
        [
            "...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#.",
        ],
    ),
    (
        '5',
        [
            "#####", "#....", "####.", "....#", "....#", "#...#", ".###.",
        ],
    ),
    (
        '6',
        [
            ".###.", "#....", "#....", "####.", "#...#", "#...#", ".###.",
        ],
    ),
    (
        '7',
        [
            "#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#...",
        ],
    ),
    (
        '8',
        [
            ".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###.",
        ],
    ),
    (
        '9',
        [
            ".###.", "#...#", "#...#", ".####", "....#", "....#", ".###.",
        ],
    ),
    (
        'A',
        [
            ".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ],
    ),
    (
        'B',
        [
            "####.", "#...#", "#...#", "####.", "#...#", "#...#", "####.",
        ],
    ),
    (
        'C',
        [
            ".###.", "#...#", "#....", "#....", "#....", "#...#", ".###.",
        ],
    ),
    (
        'D',
        [
            "###..", "#..#.", "#...#", "#...#", "#...#", "#..#.", "###..",
        ],
    ),
    (
        'E',
        [
            "#####", "#....", "#....", "####.", "#....", "#....", "#####",
        ],
    ),
    (
        'F',
        [
            "#####", "#....", "#....", "####.", "#....", "#....", "#....",
        ],
    ),
    (
        'G',
        [
            ".###.", "#...#", "#....", "#.###", "#...#", "#...#", ".###.",
        ],
    ),
    (
        'H',
        [
            "#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ],
    ),
    (
        'I',
        [
            ".###.", "..#..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ],
    ),
    (
        'J',
        [
            "..###", "...#.", "...#.", "...#.", "...#.", "#..#.", ".##..",
        ],
    ),
    (
        'K',
        [
            "#...#", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "#...#",
        ],
    ),
    (
        'L',
        [
            "#....", "#....", "#....", "#....", "#....", "#....", "#####",
        ],
    ),
    (
        'M',
        [
            "#...#", "##.##", "#.#.#", "#.#.#", "#...#", "#...#", "#...#",
        ],
    ),
    (
        'N',
        [
            "#...#", "##..#", "#.#.#", "#.#.#", "#..##", "#...#", "#...#",
        ],
    ),
    (
        'O',
        [
            ".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ],
    ),
    (
        'P',
        [
            "####.", "#...#", "#...#", "####.", "#....", "#....", "#....",
        ],
    ),
    (
        'Q',
        [
            ".###.", "#...#", "#...#", "#...#", "#.#.#", "#..#.", ".##.#",
        ],
    ),
    (
        'R',
        [
            "####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#",
        ],
    ),
    (
        'S',
        [
            ".####", "#....", "#....", ".###.", "....#", "....#", "####.",
        ],
    ),
    (
        'T',
        [
            "#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#..",
        ],
    ),
    (
        'U',
        [
            "#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ],
    ),
    (
        'V',
        [
            "#...#", "#...#", "#...#", "#...#", "#...#", ".#.#.", "..#..",
        ],
    ),
    (
        'W',
        [
            "#...#", "#...#", "#...#", "#.#.#", "#.#.#", "##.##", "#...#",
        ],
    ),
    (
        'X',
        [
            "#...#", "#...#", ".#.#.", "..#..", ".#.#.", "#...#", "#...#",
        ],
    ),
    (
        'Y',
        [
            "#...#", "#...#", ".#.#.", "..#..", "..#..", "..#..", "..#..",
        ],
    ),
    (
        'Z',
        [
            "#####", "....#", "...#.", "..#..", ".#...", "#....", "#####",
        ],
    ),
    (
        '/',
        [
            "....#", "....#", "...#.", "..#..", ".#...", "#....", "#....",
        ],
    ),
    (
        '%',
        [
            "##..#", "##.#.", "...#.", "..#..", ".#...", "#.##.", "#..##",
        ],
    ),
    (
        ':',
        [
            ".....", "..#..", "..#..", ".....", "..#..", "..#..", ".....",
        ],
    ),
    (
        ',',
        [
            ".....", ".....", ".....", ".....", "..##.", "..#..", ".#...",
        ],
    ),
    (
        '.',
        [
            ".....", ".....", ".....", ".....", ".....", "..##.", "..##.",
        ],
    ),
    (
        '-',
        [
            ".....", ".....", ".....", "#####", ".....", ".....", ".....",
        ],
    ),
    (
        '+',
        [
            ".....", "..#..", "..#..", "#####", "..#..", "..#..", ".....",
        ],
    ),
];

/// Parse the 5x7 bitmap for `ch` (case-insensitive ASCII), or `None` when the
/// character is not part of the font (space is handled by the renderer).
pub(crate) fn font_glyph(ch: char) -> Option<[[bool; GLYPH_WIDTH]; GLYPH_HEIGHT]> {
    let upper = ch.to_ascii_uppercase();
    let (_, rows) = GLYPH_FONT.iter().find(|(c, _)| *c == upper)?;
    let mut bitmap = [[false; GLYPH_WIDTH]; GLYPH_HEIGHT];
    for (y, row) in rows.iter().enumerate() {
        for (x, cell) in row.chars().take(GLYPH_WIDTH).enumerate() {
            bitmap[y][x] = cell == '#';
        }
    }
    Some(bitmap)
}

/// Characters covered by the built-in glyph font.
pub fn glyph_font_chars() -> Vec<char> {
    GLYPH_FONT.iter().map(|(c, _)| *c).collect()
}

/// Advance width of `text` in pixels when rendered at integer `scale`.
pub(crate) fn rendered_text_width(text: &str, scale: u32) -> u32 {
    let scale = scale.max(1);
    let mut width = 0u32;
    for ch in text.chars() {
        let upper = ch.to_ascii_uppercase();
        if upper == ' ' || font_glyph(upper).is_none() {
            width += 4 * scale;
        } else {
            width += (GLYPH_WIDTH as u32 + 1) * scale;
        }
    }
    if width >= scale {
        width -= scale;
    }
    width.max(GLYPH_WIDTH as u32 * scale)
}

/// Render `text` into a high-contrast RGB frame using the built-in 5x7 font.
/// Lowercase ASCII letters are mapped to uppercase. Unknown characters render
/// as a space-width advance.
pub(crate) fn render_text_frame(
    text: &str,
    scale: u32,
    padding: u32,
    foreground: [u8; 3],
    background: [u8; 3],
) -> RgbFrame {
    let scale = scale.max(1);
    let width = padding * 2 + rendered_text_width(text, scale);
    let height = padding * 2 + GLYPH_HEIGHT as u32 * scale;
    let mut frame = RgbFrame::filled(width, height, background);
    let mut cursor_x = padding;
    let glyph_height = GLYPH_HEIGHT as u32 * scale;
    for ch in text.chars() {
        let upper = ch.to_ascii_uppercase();
        if upper == ' ' {
            cursor_x += 4 * scale;
            continue;
        }
        let Some(bitmap) = font_glyph(upper) else {
            cursor_x += 4 * scale;
            continue;
        };
        for (gy, row) in bitmap.iter().enumerate() {
            for (gx, &on) in row.iter().enumerate() {
                if on {
                    frame.fill_rect(
                        cursor_x + gx as u32 * scale,
                        padding + gy as u32 * scale,
                        scale,
                        scale,
                        foreground,
                    );
                }
            }
        }
        let _ = glyph_height;
        cursor_x += (GLYPH_WIDTH as u32 + 1) * scale;
    }
    frame
}

// ---------------------------------------------------------------------------
// Pure-Rust glyph OCR engine
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct GlyphPrototype {
    ch: char,
    width: usize,
    height: usize,
    bits: Vec<bool>,
    aspect: f32,
}

impl GlyphPrototype {
    fn from_bitmap(ch: char, bitmap: &[[bool; GLYPH_WIDTH]; GLYPH_HEIGHT]) -> Option<Self> {
        let mut min_x = GLYPH_WIDTH;
        let mut max_x = 0usize;
        let mut min_y = GLYPH_HEIGHT;
        let mut max_y = 0usize;
        for (y, row) in bitmap.iter().enumerate() {
            for (x, &on) in row.iter().enumerate() {
                if on {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
        }
        if min_x > max_x || min_y > max_y {
            return None;
        }
        let width = max_x - min_x + 1;
        let height = max_y - min_y + 1;
        let mut bits = Vec::with_capacity(width * height);
        for row in &bitmap[min_y..=max_y] {
            for &cell in &row[min_x..=max_x] {
                bits.push(cell);
            }
        }
        Some(Self {
            ch,
            width,
            height,
            bits,
            aspect: width as f32 / height as f32,
        })
    }

    /// Shape similarity between this prototype and an extracted segment.
    fn score(&self, segment: &GlyphSegment) -> f32 {
        let mut intersection = 0usize;
        let mut union = 0usize;
        for sy in 0..segment.height {
            let py = (sy * self.height) / segment.height;
            for sx in 0..segment.width {
                let px = (sx * self.width) / segment.width;
                let proto_on = self.bits[py * self.width + px];
                let seg_on = segment.bits[sy * segment.width + sx];
                if proto_on && seg_on {
                    intersection += 1;
                }
                if proto_on || seg_on {
                    union += 1;
                }
            }
        }
        if union == 0 {
            return 0.0;
        }
        let iou = intersection as f32 / union as f32;
        let aspect_similarity = if segment.aspect > self.aspect {
            self.aspect / segment.aspect
        } else {
            segment.aspect / self.aspect
        };
        iou * aspect_similarity
    }
}

#[derive(Debug, Clone)]
struct GlyphSegment {
    width: usize,
    height: usize,
    bits: Vec<bool>,
    aspect: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PolarityMode {
    Auto,
    LightOnDark,
    DarkOnLight,
}

/// Pure-Rust zero-dependency OCR fallback using the built-in 5x7 font.
/// Binarizes the ROI via Otsu thresholding, segments text lines and glyph
/// column-runs, then matches each glyph against the nearest prototype.
#[derive(Debug, Clone)]
pub struct GlyphOcrEngine {
    prototypes: Vec<GlyphPrototype>,
    min_confidence: f32,
    polarity: PolarityMode,
}

impl Default for GlyphOcrEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl GlyphOcrEngine {
    pub fn new() -> Self {
        let mut prototypes = Vec::new();
        for (ch, rows) in GLYPH_FONT {
            let mut bitmap = [[false; GLYPH_WIDTH]; GLYPH_HEIGHT];
            for (y, row) in rows.iter().enumerate() {
                for (x, cell) in row.chars().take(GLYPH_WIDTH).enumerate() {
                    bitmap[y][x] = cell == '#';
                }
            }
            if let Some(proto) = GlyphPrototype::from_bitmap(*ch, &bitmap) {
                prototypes.push(proto);
            }
        }
        Self {
            prototypes,
            min_confidence: 0.55,
            polarity: PolarityMode::Auto,
        }
    }

    pub fn with_min_confidence(mut self, min_confidence: f32) -> Self {
        self.min_confidence = min_confidence.clamp(0.0, 1.0);
        self
    }

    /// Force foreground polarity instead of auto-detecting from the border.
    pub fn with_light_text_on_dark(mut self) -> Self {
        self.polarity = PolarityMode::LightOnDark;
        self
    }

    pub fn with_dark_text_on_light(mut self) -> Self {
        self.polarity = PolarityMode::DarkOnLight;
        self
    }

    fn match_segment(&self, segment: &GlyphSegment) -> Option<(char, f32)> {
        let mut best: Option<(char, f32)> = None;
        for proto in &self.prototypes {
            let score = proto.score(segment);
            if best.map(|(_, s)| score > s).unwrap_or(true) {
                best = Some((proto.ch, score));
            }
        }
        best.filter(|(_, score)| *score >= self.min_confidence)
    }
}

fn otsu_threshold(gray: &[u8]) -> Option<u8> {
    if gray.is_empty() {
        return None;
    }
    let mut histogram = [0u32; 256];
    for &value in gray {
        histogram[value as usize] += 1;
    }
    let total = gray.len() as f64;
    let sum_all: f64 = histogram
        .iter()
        .enumerate()
        .map(|(i, &count)| i as f64 * count as f64)
        .sum();
    // A uniform image has no separable foreground class.
    if histogram.iter().filter(|&&c| c > 0).count() <= 1 {
        return None;
    }
    let mut weight_back = 0.0f64;
    let mut sum_back = 0.0f64;
    let mut best_variance = -1.0f64;
    let mut best_threshold: Option<u8> = None;
    for threshold in 0..=254u16 {
        weight_back += histogram[threshold as usize] as f64;
        if weight_back <= 0.0 {
            continue;
        }
        let weight_fore = total - weight_back;
        if weight_fore <= 0.0 {
            break;
        }
        sum_back += threshold as f64 * histogram[threshold as usize] as f64;
        let mean_back = sum_back / weight_back;
        let mean_fore = (sum_all - sum_back) / weight_fore;
        let diff = mean_back - mean_fore;
        let variance = weight_back * weight_fore * diff * diff;
        if variance > best_variance {
            best_variance = variance;
            best_threshold = Some(threshold as u8);
        }
    }
    if best_variance <= 0.0 {
        None
    } else {
        best_threshold
    }
}

fn crop_with_origin(
    frame: &RgbFrame,
    region: Option<BoundingBox>,
) -> Result<(RgbFrame, u32, u32, BoundingBox), VisionError> {
    match region {
        None => Ok((
            frame.clone(),
            0,
            0,
            BoundingBox::new(0.0, 0.0, frame.width() as f32, frame.height() as f32),
        )),
        Some(bbox) => {
            if !bbox.x.is_finite()
                || !bbox.y.is_finite()
                || !bbox.width.is_finite()
                || !bbox.height.is_finite()
                || bbox.width <= 0.0
                || bbox.height <= 0.0
            {
                return Err(VisionError::InvalidRegion(format!(
                    "invalid OCR region {bbox:?}"
                )));
            }
            let cropped = crop_frame(frame, bbox)?;
            let origin_x = bbox.x.floor().clamp(0.0, frame.width() as f32) as u32;
            let origin_y = bbox.y.floor().clamp(0.0, frame.height() as f32) as u32;
            let clamped = BoundingBox::new(
                origin_x as f32,
                origin_y as f32,
                cropped.width() as f32,
                cropped.height() as f32,
            );
            Ok((cropped, origin_x, origin_y, clamped))
        }
    }
}

impl GlyphOcrEngine {
    #[allow(clippy::too_many_arguments)]
    fn recognize_binary(
        &self,
        binary: &[bool],
        width: usize,
        height: usize,
        origin_x: u32,
        origin_y: u32,
    ) -> Vec<TextRegion> {
        // Horizontal projection -> raw text line row runs.
        let row_has_ink: Vec<bool> = (0..height)
            .map(|y| (0..width).any(|x| binary[y * width + x]))
            .collect();
        let mut raw_runs: Vec<(usize, usize)> = Vec::new();
        let mut y = 0usize;
        while y < height {
            if !row_has_ink[y] {
                y += 1;
                continue;
            }
            let top = y;
            while y < height && row_has_ink[y] {
                y += 1;
            }
            raw_runs.push((top, y - 1));
        }
        // Merge runs separated by a small gap so punctuation with detached
        // dots (e.g. ':') stays part of the same line.
        let mut line_runs: Vec<(usize, usize)> = Vec::new();
        for (top, bottom) in raw_runs {
            if let Some(last) = line_runs.last_mut() {
                let gap = top.saturating_sub(last.1 + 1);
                let prev_h = last.1 - last.0 + 1;
                let next_h = bottom - top + 1;
                let threshold = ((prev_h + next_h) / 4).max(2);
                if gap <= threshold {
                    last.1 = bottom;
                    continue;
                }
            }
            line_runs.push((top, bottom));
        }

        let mut regions = Vec::new();
        for (line_top, line_bottom) in line_runs {
            let line_height = line_bottom - line_top + 1;
            // Vertical projection within the line -> glyph column runs.
            let col_has_ink: Vec<bool> = (0..width)
                .map(|x| (line_top..=line_bottom).any(|yy| binary[yy * width + x]))
                .collect();
            let mut runs: Vec<(usize, usize)> = Vec::new();
            let mut x = 0usize;
            while x < width {
                if !col_has_ink[x] {
                    x += 1;
                    continue;
                }
                let run_start = x;
                while x < width && col_has_ink[x] {
                    x += 1;
                }
                runs.push((run_start, x - 1));
            }
            if runs.is_empty() {
                continue;
            }

            let space_threshold = (line_height / 2).max(2);
            let mut line_text = String::new();
            let mut confidence_sum = 0.0f32;
            let mut matched = 0usize;
            let mut previous_end: Option<usize> = None;
            let mut line_min_x = width;
            let mut line_max_x = 0usize;
            let mut line_min_y = height;
            let mut line_max_y = 0usize;

            for (run_start, run_end) in runs {
                if let Some(prev_end) = previous_end {
                    let gap = run_start.saturating_sub(prev_end + 1);
                    if gap >= space_threshold {
                        line_text.push(' ');
                    }
                }
                previous_end = Some(run_end);
                // Tight vertical bounds of this glyph within the run.
                let mut glyph_top = None;
                let mut glyph_bottom = 0usize;
                for yy in line_top..=line_bottom {
                    let has = (run_start..=run_end).any(|xx| binary[yy * width + xx]);
                    if has {
                        if glyph_top.is_none() {
                            glyph_top = Some(yy);
                        }
                        glyph_bottom = yy;
                    }
                }
                let Some(glyph_top) = glyph_top else {
                    continue;
                };
                let seg_w = run_end - run_start + 1;
                let seg_h = glyph_bottom - glyph_top + 1;
                let mut bits = Vec::with_capacity(seg_w * seg_h);
                for yy in glyph_top..=glyph_bottom {
                    for xx in run_start..=run_end {
                        bits.push(binary[yy * width + xx]);
                    }
                }
                let segment = GlyphSegment {
                    width: seg_w,
                    height: seg_h,
                    bits,
                    aspect: seg_w as f32 / seg_h as f32,
                };
                if let Some((ch, score)) = self.match_segment(&segment) {
                    line_text.push(ch);
                    confidence_sum += score;
                    matched += 1;
                    line_min_x = line_min_x.min(run_start);
                    line_max_x = line_max_x.max(run_end);
                    line_min_y = line_min_y.min(glyph_top);
                    line_max_y = line_max_y.max(glyph_bottom);
                }
            }
            let trimmed = line_text.trim_end().to_owned();
            if matched == 0 || trimmed.is_empty() {
                continue;
            }
            let bbox = BoundingBox::new(
                (origin_x + line_min_x as u32) as f32,
                (origin_y + line_min_y as u32) as f32,
                (line_max_x - line_min_x + 1) as f32,
                (line_max_y - line_min_y + 1) as f32,
            );
            regions.push(TextRegion {
                text: trimmed,
                confidence: (confidence_sum / matched as f32).clamp(0.0, 1.0),
                bbox,
            });
        }
        regions
    }
}

impl OcrEngine for GlyphOcrEngine {
    fn name(&self) -> &'static str {
        "glyph-5x7"
    }

    fn read_text(
        &self,
        frame: &RgbFrame,
        region: Option<BoundingBox>,
    ) -> Result<Vec<TextRegion>, VisionError> {
        let (cropped, origin_x, origin_y, _clamped) = crop_with_origin(frame, region)?;
        let width = cropped.width() as usize;
        let height = cropped.height() as usize;
        let mut gray = Vec::with_capacity(width * height);
        for y in 0..cropped.height() {
            for x in 0..cropped.width() {
                gray.push(rgb_to_gray(cropped.pixel(x, y)));
            }
        }
        let Some(threshold) = otsu_threshold(&gray) else {
            return Ok(Vec::new());
        };
        let bright: Vec<bool> = gray.iter().map(|&value| value > threshold).collect();
        let inverted: Vec<bool> = bright.iter().map(|&b| !b).collect();
        let result = match self.polarity {
            PolarityMode::LightOnDark => {
                self.recognize_binary(&bright, width, height, origin_x, origin_y)
            }
            PolarityMode::DarkOnLight => {
                self.recognize_binary(&inverted, width, height, origin_x, origin_y)
            }
            PolarityMode::Auto => {
                // Try both binarization polarities and keep the one that
                // yields the strongest glyph matches.
                let bright_regions =
                    self.recognize_binary(&bright, width, height, origin_x, origin_y);
                let dark_regions =
                    self.recognize_binary(&inverted, width, height, origin_x, origin_y);
                let score = |regions: &[TextRegion]| -> f32 {
                    regions
                        .iter()
                        .map(|r| r.confidence * r.text.chars().count().max(1) as f32)
                        .sum()
                };
                if score(&dark_regions) > score(&bright_regions) {
                    dark_regions
                } else {
                    bright_regions
                }
            }
        };
        Ok(result)
    }
}
// ---------------------------------------------------------------------------
// Temporal ROI hash cache
// ---------------------------------------------------------------------------

/// Cache statistics for [`CachedOcrEngine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OcrCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub entries: usize,
    pub max_entries: usize,
}

#[derive(Debug, Clone)]
struct CacheEntry {
    regions: Vec<TextRegion>,
    last_used: u64,
}

struct CacheState {
    entries: HashMap<String, CacheEntry>,
    clock: u64,
    hits: u64,
    misses: u64,
}

/// Wraps any [`OcrEngine`] with a bounded temporal cache keyed by a SHA-256
/// hash of the cropped ROI pixels + geometry, avoiding redundant OCR calls
/// while the on-screen text is unchanged.
pub struct CachedOcrEngine<E: OcrEngine> {
    inner: E,
    max_entries: usize,
    state: Mutex<CacheState>,
}

impl<E: OcrEngine> std::fmt::Debug for CachedOcrEngine<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CachedOcrEngine")
            .field("engine", &self.inner.name())
            .field("max_entries", &self.max_entries)
            .finish()
    }
}

impl<E: OcrEngine> CachedOcrEngine<E> {
    pub fn new(inner: E) -> Self {
        Self::with_capacity(inner, 64)
    }

    pub fn with_capacity(inner: E, max_entries: usize) -> Self {
        Self {
            inner,
            max_entries: max_entries.max(1),
            state: Mutex::new(CacheState {
                entries: HashMap::new(),
                clock: 0,
                hits: 0,
                misses: 0,
            }),
        }
    }

    pub fn inner(&self) -> &E {
        &self.inner
    }

    pub fn stats(&self) -> OcrCacheStats {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        OcrCacheStats {
            hits: state.hits,
            misses: state.misses,
            entries: state.entries.len(),
            max_entries: self.max_entries,
        }
    }

    pub fn clear_cache(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.entries.clear();
    }

    fn cache_key(frame: &RgbFrame, region: Option<BoundingBox>) -> Option<String> {
        let (cropped, origin_x, origin_y) = match region {
            None => (frame.clone(), 0u32, 0u32),
            Some(bbox) => {
                let cropped = crop_frame(frame, bbox).ok()?;
                let origin_x = bbox.x.floor().clamp(0.0, frame.width() as f32) as u32;
                let origin_y = bbox.y.floor().clamp(0.0, frame.height() as f32) as u32;
                (cropped, origin_x, origin_y)
            }
        };
        let mut hasher = Sha256::new();
        hasher.update((cropped.width()).to_le_bytes());
        hasher.update((cropped.height()).to_le_bytes());
        hasher.update(origin_x.to_le_bytes());
        hasher.update(origin_y.to_le_bytes());
        hasher.update(cropped.as_rgb());
        Some(hex::encode(hasher.finalize()))
    }
}

impl<E: OcrEngine> OcrEngine for CachedOcrEngine<E> {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn read_text(
        &self,
        frame: &RgbFrame,
        region: Option<BoundingBox>,
    ) -> Result<Vec<TextRegion>, VisionError> {
        let Some(key) = Self::cache_key(frame, region) else {
            // Invalid regions are delegated so the inner engine reports the
            // canonical error without poisoning the cache.
            return self.inner.read_text(frame, region);
        };
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.clock = state.clock.saturating_add(1);
            let clock = state.clock;
            if let Some(entry) = state.entries.get_mut(&key) {
                entry.last_used = clock;
                let regions = entry.regions.clone();
                state.hits += 1;
                return Ok(regions);
            }
        }
        let result = self.inner.read_text(frame, region)?;
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.misses += 1;
            state.clock = state.clock.saturating_add(1);
            let clock = state.clock;
            if state.entries.len() >= self.max_entries && !state.entries.contains_key(&key) {
                if let Some(oldest_key) = state
                    .entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.last_used)
                    .map(|(k, _)| k.clone())
                {
                    state.entries.remove(&oldest_key);
                }
            }
            state.entries.insert(
                key,
                CacheEntry {
                    regions: result.clone(),
                    last_used: clock,
                },
            );
        }
        Ok(result)
    }
}

// ---------------------------------------------------------------------------
// Windows.Media.Ocr engine
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub struct WinOcrEngine {
    engine: windows::Media::Ocr::OcrEngine,
    max_image_dimension: u32,
}

#[cfg(windows)]
impl std::fmt::Debug for WinOcrEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WinOcrEngine")
            .field("max_image_dimension", &self.max_image_dimension)
            .finish()
    }
}

#[cfg(windows)]
impl WinOcrEngine {
    /// Create a Windows.Media.Ocr engine from the user profile languages.
    /// Returns [`VisionError::OcrUnavailable`] when no OCR language pack is
    /// installed or WinRT cannot be initialized.
    pub fn new() -> Result<Self, VisionError> {
        use windows::Media::Ocr::OcrEngine as WinOcr;
        use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

        // Initializing the WinRT apartment can return RPC_E_CHANGED_MODE when
        // the host already initialized an STA; that is fine for our usage.
        let init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        if let Err(err) = init {
            let code = err.code().0 as u32;
            const RPC_E_CHANGED_MODE: u32 = 0x8001_0106;
            if code != RPC_E_CHANGED_MODE {
                return Err(VisionError::OcrUnavailable(format!(
                    "RoInitialize failed: {err}"
                )));
            }
        }
        let engine = WinOcr::TryCreateFromUserProfileLanguages().map_err(|err| {
            VisionError::OcrUnavailable(format!(
                "Windows.Media.Ocr is unavailable (install an OCR language pack): {err}"
            ))
        })?;
        let max_image_dimension = WinOcr::MaxImageDimension().unwrap_or(4096).max(1);
        Ok(Self {
            engine,
            max_image_dimension,
        })
    }

    pub fn is_available() -> bool {
        Self::new().is_ok()
    }
}

#[cfg(windows)]
impl OcrEngine for WinOcrEngine {
    fn name(&self) -> &'static str {
        "windows-media-ocr"
    }

    fn read_text(
        &self,
        frame: &RgbFrame,
        region: Option<BoundingBox>,
    ) -> Result<Vec<TextRegion>, VisionError> {
        use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
        use windows::Storage::Streams::DataWriter;

        let (cropped, origin_x, origin_y, _clamped) = crop_with_origin(frame, region)?;
        // Downscale only when the ROI exceeds the OCR engine's pixel limit.
        let longest = cropped.width().max(cropped.height());
        let downscale = if longest > self.max_image_dimension {
            self.max_image_dimension as f32 / longest as f32
        } else {
            1.0
        };
        let bitmap_frame;
        let (source, width, height) = if downscale < 1.0 {
            let dst_w = ((cropped.width() as f32 * downscale).round() as u32).max(1);
            let dst_h = ((cropped.height() as f32 * downscale).round() as u32).max(1);
            bitmap_frame = crate::frame_pool::resize_nearest(&cropped, dst_w, dst_h)?;
            (&bitmap_frame, dst_w, dst_h)
        } else {
            (&cropped, cropped.width(), cropped.height())
        };

        let mut bgra = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            for x in 0..width {
                let pixel = source.pixel(x, y);
                bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
            }
        }
        let writer = DataWriter::new().map_err(|err| {
            VisionError::OcrUnavailable(format!("WinRT DataWriter::new failed: {err}"))
        })?;
        writer.WriteBytes(&bgra).map_err(|err| {
            VisionError::OcrUnavailable(format!("WinRT DataWriter::WriteBytes failed: {err}"))
        })?;
        let buffer = writer.DetachBuffer().map_err(|err| {
            VisionError::OcrUnavailable(format!("WinRT DataWriter::DetachBuffer failed: {err}"))
        })?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            width as i32,
            height as i32,
        )
        .map_err(|err| {
            VisionError::OcrUnavailable(format!(
                "SoftwareBitmap::CreateCopyFromBuffer failed: {err}"
            ))
        })?;
        let result = self
            .engine
            .RecognizeAsync(&bitmap)
            .map_err(|err| VisionError::Inference(format!("WinOCR RecognizeAsync failed: {err}")))?
            .get()
            .map_err(|err| VisionError::Inference(format!("WinOCR recognition failed: {err}")))?;
        let lines = result
            .Lines()
            .map_err(|err| VisionError::Inference(format!("WinOCR lines failed: {err}")))?;

        let mut regions = Vec::new();
        for line in lines {
            let words = match line.Words() {
                Ok(words) => words,
                Err(_) => continue,
            };
            let mut text = String::new();
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            let mut any = false;
            for word in words {
                let Some(word_text) = word.Text().ok().map(|s| s.to_string()) else {
                    continue;
                };
                let Ok(rect) = word.BoundingRect() else {
                    continue;
                };
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&word_text);
                min_x = min_x.min(rect.X);
                min_y = min_y.min(rect.Y);
                max_x = max_x.max(rect.X + rect.Width);
                max_y = max_y.max(rect.Y + rect.Height);
                any = true;
            }
            if !any || text.trim().is_empty() {
                continue;
            }
            let inv_scale = if downscale > 0.0 {
                1.0 / downscale
            } else {
                1.0
            };
            let bbox = BoundingBox::new(
                origin_x as f32 + min_x * inv_scale,
                origin_y as f32 + min_y * inv_scale,
                (max_x - min_x).max(0.0) * inv_scale,
                (max_y - min_y).max(0.0) * inv_scale,
            );
            regions.push(TextRegion {
                text,
                // Windows.Media.Ocr does not expose per-line confidence.
                confidence: 0.5,
                bbox,
            });
        }
        Ok(regions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic::synthetic_text_frame;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn font_covers_required_chars_and_is_unique() {
        let required: Vec<char> = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ/%:,.-+"
            .chars()
            .collect();
        for ch in &required {
            assert!(font_glyph(*ch).is_some(), "missing glyph {ch}");
        }
        let chars = glyph_font_chars();
        assert_eq!(chars.len(), 43);
        for (ch, rows) in GLYPH_FONT {
            assert!(
                rows.iter().all(|r| r.chars().count() == 5),
                "bad rows for {ch}"
            );
            let bitmap = font_glyph(*ch).unwrap();
            assert!(bitmap.iter().flatten().any(|&b| b), "empty glyph {ch}");
        }
        // Lowercase aliases resolve to the uppercase prototypes.
        assert_eq!(font_glyph('a'), font_glyph('A'));
        assert!(font_glyph('~').is_none());

        // Tight prototype bitmaps must be distinct.
        let mut seen = std::collections::HashSet::new();
        for (ch, rows) in GLYPH_FONT {
            let mut bitmap = [[false; 5]; 7];
            for (y, row) in rows.iter().enumerate() {
                for (x, c) in row.chars().enumerate() {
                    bitmap[y][x] = c == '#';
                }
            }
            let proto = GlyphPrototype::from_bitmap(*ch, &bitmap).unwrap();
            assert!(
                seen.insert((proto.width, proto.height, proto.bits)),
                "duplicate prototype {ch}"
            );
        }
    }

    #[test]
    fn glyph_engine_reads_required_synthetic_strings() {
        let engine = GlyphOcrEngine::new();
        assert_eq!(engine.name(), "glyph-5x7");
        for text in ["12345", "42%", "QUEST"] {
            let frame = synthetic_text_frame(text);
            let regions = engine.read_text(&frame, None).unwrap();
            assert_eq!(regions.len(), 1, "{text}: {regions:?}");
            assert_eq!(regions[0].text, text, "{regions:?}");
            assert!(regions[0].confidence > 0.9, "{}", regions[0].confidence);
            assert!(regions[0].bbox.width > 0.0 && regions[0].bbox.height > 0.0);
        }
    }

    #[test]
    fn glyph_engine_reads_every_single_character() {
        let engine = GlyphOcrEngine::new();
        for ch in glyph_font_chars() {
            let frame = synthetic_text_frame(&ch.to_string());
            let regions = engine.read_text(&frame, None).unwrap();
            assert_eq!(regions.len(), 1, "char {ch}: {regions:?}");
            assert_eq!(regions[0].text, ch.to_string(), "char {ch}: {regions:?}");
        }
    }

    #[test]
    fn glyph_engine_handles_lowercase_renderer_spaces_and_long_lines() {
        let engine = GlyphOcrEngine::new();
        let frame = synthetic_text_frame("quest 42");
        let regions = engine.read_text(&frame, None).unwrap();
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].text, "QUEST 42");

        let frame = synthetic_text_frame("ABCDEFGHIJKLMNOPQRSTUVWXYZ");
        let regions = engine.read_text(&frame, None).unwrap();
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].text, "ABCDEFGHIJKLMNOPQRSTUVWXYZ");

        let frame = synthetic_text_frame("0123456789");
        let regions = engine.read_text(&frame, None).unwrap();
        assert_eq!(regions[0].text, "0123456789");
    }

    #[test]
    fn glyph_engine_region_crop_and_bbox_offset() {
        let engine = GlyphOcrEngine::new();
        let frame = synthetic_text_frame("QUEST");
        let full = engine.read_text(&frame, None).unwrap();
        assert_eq!(full.len(), 1);
        // Reading the exact line region yields the same text and offset bbox.
        let cropped = engine.read_text(&frame, Some(full[0].bbox)).unwrap();
        assert_eq!(cropped.len(), 1);
        assert_eq!(cropped[0].text, "QUEST");
        assert_eq!(cropped[0].bbox, full[0].bbox);

        // Construct a larger frame and copy the text into the lower-right area
        // so region coordinates must be offset correctly.
        let mut canvas = RgbFrame::filled(260, 120, [12, 16, 24]);
        let offset_x = 60u32;
        let offset_y = 40u32;
        for y in 0..frame.height() {
            for x in 0..frame.width() {
                canvas.set_pixel(offset_x + x, offset_y + y, frame.pixel(x, y));
            }
        }
        let region = BoundingBox::new(
            offset_x as f32,
            offset_y as f32,
            frame.width() as f32,
            frame.height() as f32,
        );
        let regions = engine.read_text(&canvas, Some(region)).unwrap();
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].text, "QUEST");
        assert!((regions[0].bbox.x - (full[0].bbox.x + offset_x as f32)).abs() < 1e-4);
        assert!((regions[0].bbox.y - (full[0].bbox.y + offset_y as f32)).abs() < 1e-4);

        // Invalid or out-of-frame regions produce InvalidRegion.
        assert!(matches!(
            engine.read_text(&frame, Some(BoundingBox::new(500.0, 500.0, 10.0, 10.0))),
            Err(VisionError::InvalidRegion(_))
        ));
        assert!(matches!(
            engine.read_text(&frame, Some(BoundingBox::new(0.0, 0.0, 0.0, 10.0))),
            Err(VisionError::InvalidRegion(_))
        ));
    }

    #[test]
    fn glyph_engine_handles_dark_text_on_light_and_empty_frames() {
        let engine = GlyphOcrEngine::new();
        // Dark text on light background (auto polarity).
        let light_bg = render_text_frame("42%", 3, 12, [20, 24, 32], [240, 240, 240]);
        let regions = engine.read_text(&light_bg, None).unwrap();
        assert_eq!(regions[0].text, "42%");

        // Uniform frame has no text.
        let empty = RgbFrame::filled(64, 32, [30, 30, 30]);
        assert!(engine.read_text(&empty, None).unwrap().is_empty());
    }

    struct CountingEngine {
        calls: Arc<AtomicUsize>,
    }

    impl OcrEngine for CountingEngine {
        fn name(&self) -> &'static str {
            "counting"
        }

        fn read_text(
            &self,
            frame: &RgbFrame,
            region: Option<BoundingBox>,
        ) -> Result<Vec<TextRegion>, VisionError> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            let bbox = region.unwrap_or(BoundingBox::new(
                0.0,
                0.0,
                frame.width() as f32,
                frame.height() as f32,
            ));
            Ok(vec![TextRegion {
                text: format!("call{call}"),
                confidence: 0.9,
                bbox,
            }])
        }
    }

    #[test]
    fn cached_ocr_engine_hits_misses_evicts_and_keys_region() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cached = CachedOcrEngine::with_capacity(
            CountingEngine {
                calls: Arc::clone(&calls),
            },
            2,
        );
        assert_eq!(cached.name(), "counting");
        let frame_a = RgbFrame::filled(32, 16, [10, 20, 30]);
        let frame_b = RgbFrame::filled(32, 16, [40, 50, 60]);
        let frame_c = RgbFrame::filled(32, 16, [70, 80, 90]);

        let first = cached.read_text(&frame_a, None).unwrap();
        assert_eq!(first[0].text, "call1");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(cached.stats().misses, 1);
        assert_eq!(cached.stats().hits, 0);

        // Identical frame -> cache hit, engine not called again.
        let second = cached.read_text(&frame_a, None).unwrap();
        assert_eq!(second, first);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let stats = cached.stats();
        assert_eq!(stats.hits, 1);
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.entries, 1);
        assert_eq!(stats.max_entries, 2);

        // Different pixels -> miss.
        let third = cached.read_text(&frame_b, None).unwrap();
        assert_eq!(third[0].text, "call2");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(cached.stats().entries, 2);

        // Same pixels with a different region -> distinct key -> miss.
        let region = BoundingBox::new(4.0, 4.0, 16.0, 8.0);
        let fourth = cached.read_text(&frame_a, Some(region)).unwrap();
        assert_eq!(fourth[0].bbox, region);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        // Capacity 2: an entry was evicted, so frame_a full-frame is a miss again.
        assert_eq!(cached.stats().entries, 2);

        let fifth = cached.read_text(&frame_c, None).unwrap();
        assert_eq!(fifth[0].text, "call4");
        assert_eq!(cached.stats().entries, 2);
        let _ = cached.read_text(&frame_b, None).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 5);

        cached.clear_cache();
        assert_eq!(cached.stats().entries, 0);
        let _ = cached.read_text(&frame_c, None).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 6);

        // Real engine behind the cache still works end-to-end.
        let glyph_cached = CachedOcrEngine::new(GlyphOcrEngine::new());
        let frame = synthetic_text_frame("42%");
        let r1 = glyph_cached.read_text(&frame, None).unwrap();
        let r2 = glyph_cached.read_text(&frame, None).unwrap();
        assert_eq!(r1, r2);
        assert_eq!(glyph_cached.stats().hits, 1);
        assert_eq!(glyph_cached.stats().misses, 1);
    }

    #[cfg(windows)]
    #[test]
    fn win_ocr_engine_initializes_or_reports_clean_unavailable_error() {
        match WinOcrEngine::new() {
            Ok(engine) => {
                assert_eq!(engine.name(), "windows-media-ocr");
                // Recognition either works or fails with a VisionError, never panics.
                let frame = synthetic_text_frame("42%");
                let _ = engine.read_text(&frame, None);
            }
            Err(VisionError::OcrUnavailable(message)) => {
                assert!(!message.is_empty());
            }
            Err(other) => panic!("unexpected WinOcrEngine init error: {other:?}"),
        }
    }
}
