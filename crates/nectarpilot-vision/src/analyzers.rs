//! Domain-specific UI analyzers: backpack fill, quest scroll geometry,
//! inventory grid occupancy, and Memory Match tile grids.

use crate::cv_fallback::HsvRange;
use crate::error::VisionError;
use crate::frame::RgbFrame;
use crate::frame_pool::{crop_frame, rgb_to_hsv};
use crate::synthetic::{
    grid_slot_bbox, MemoryMatchGeometry, BACKPACK_ROI, INVENTORY_ROI, INVENTORY_SLOT_GAP,
    QUEST_LIST_ROI, QUEST_SCROLLBAR_ROI,
};
use nectarpilot_core::BoundingBox;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

fn validate_roi(roi: BoundingBox) -> Result<(), VisionError> {
    if !roi.x.is_finite()
        || !roi.y.is_finite()
        || !roi.width.is_finite()
        || !roi.height.is_finite()
        || roi.width <= 0.0
        || roi.height <= 0.0
    {
        return Err(VisionError::InvalidRegion(format!("invalid ROI {roi:?}")));
    }
    Ok(())
}

/// Integer pixel bounds clipped to a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PixelRect {
    x0: u32,
    y0: u32,
    x1: u32, // exclusive
    y1: u32, // exclusive
}

impl PixelRect {
    fn clamp(frame: &RgbFrame, roi: BoundingBox) -> Result<Self, VisionError> {
        validate_roi(roi)?;
        let fw = frame.width() as i64;
        let fh = frame.height() as i64;
        let x0 = (roi.x.floor() as i64).clamp(0, fw);
        let y0 = (roi.y.floor() as i64).clamp(0, fh);
        let x1 = ((roi.x + roi.width).ceil() as i64).clamp(0, fw);
        let y1 = ((roi.y + roi.height).ceil() as i64).clamp(0, fh);
        if x1 <= x0 || y1 <= y0 {
            return Err(VisionError::InvalidRegion(format!(
                "ROI {roi:?} does not overlap frame {}x{}",
                frame.width(),
                frame.height()
            )));
        }
        Ok(Self {
            x0: x0 as u32,
            y0: y0 as u32,
            x1: x1 as u32,
            y1: y1 as u32,
        })
    }

    fn width(&self) -> u32 {
        self.x1 - self.x0
    }

    fn height(&self) -> u32 {
        self.y1 - self.y0
    }

    fn pixel_count(&self) -> u32 {
        self.width().saturating_mul(self.height())
    }
}

// ---------------------------------------------------------------------------
// Backpack fill analyzer
// ---------------------------------------------------------------------------

/// Direction in which a fill bar grows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FillDirection {
    BottomToTop,
    TopToBottom,
    LeftToRight,
    RightToLeft,
}

/// Configuration for [`BackpackAnalyzer`].
#[derive(Debug, Clone, PartialEq)]
pub struct BackpackAnalyzerConfig {
    pub roi: BoundingBox,
    /// Optional explicit HSV range for filled pixels. When `None`, pixels are
    /// classified as filled by saturation/value thresholds.
    pub fill_hsv: Option<HsvRange>,
    pub direction: FillDirection,
    pub min_saturation: f32,
    pub min_value: f32,
}

/// Result of one backpack fill estimate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackpackReading {
    /// Estimated fill in `0.0..=100.0`.
    pub fill_percent: f32,
    pub filled_pixels: u32,
    pub total_pixels: u32,
    pub roi: BoundingBox,
    pub direction: FillDirection,
}

/// Estimates backpack fill percentage from a configured ROI bar.
#[derive(Debug, Clone)]
pub struct BackpackAnalyzer {
    config: BackpackAnalyzerConfig,
}

impl BackpackAnalyzer {
    pub fn new(roi: BoundingBox) -> Self {
        Self {
            config: BackpackAnalyzerConfig {
                roi,
                fill_hsv: None,
                direction: FillDirection::BottomToTop,
                min_saturation: 0.35,
                min_value: 0.35,
            },
        }
    }

    /// Analyzer configured for the synthetic fixture's bar ROI.
    pub fn for_synthetic_fixture() -> Self {
        Self::new(BACKPACK_ROI)
    }

    pub fn with_fill_hsv(mut self, range: HsvRange) -> Self {
        self.config.fill_hsv = Some(range);
        self
    }

    pub fn with_direction(mut self, direction: FillDirection) -> Self {
        self.config.direction = direction;
        self
    }

    pub fn with_thresholds(mut self, min_saturation: f32, min_value: f32) -> Self {
        self.config.min_saturation = min_saturation;
        self.config.min_value = min_value;
        self
    }

    pub fn config(&self) -> &BackpackAnalyzerConfig {
        &self.config
    }

    fn is_filled(&self, rgb: [u8; 3]) -> bool {
        if let Some(range) = self.config.fill_hsv {
            range.matches_rgb(rgb)
        } else {
            let hsv = rgb_to_hsv(rgb);
            hsv[1] >= self.config.min_saturation && hsv[2] >= self.config.min_value
        }
    }

    /// Analyze `frame` within the configured ROI. Expects the ROI to cover the
    /// fill bar and its track background.
    pub fn analyze(&self, frame: &RgbFrame) -> Result<BackpackReading, VisionError> {
        let rect = PixelRect::clamp(frame, self.config.roi)?;
        let total = rect.pixel_count();
        if total == 0 {
            return Err(VisionError::InvalidRegion(format!(
                "backpack ROI {:?} is empty",
                self.config.roi
            )));
        }
        let mut filled = 0u32;
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 {
                if self.is_filled(frame.pixel(x, y)) {
                    filled += 1;
                }
            }
        }
        let fill_percent = (filled as f32 / total as f32 * 100.0).clamp(0.0, 100.0);
        Ok(BackpackReading {
            fill_percent,
            filled_pixels: filled,
            total_pixels: total,
            roi: self.config.roi,
            direction: self.config.direction,
        })
    }
}

// ---------------------------------------------------------------------------
// Quest scroll analyzer
// ---------------------------------------------------------------------------

/// Configuration for [`QuestScrollAnalyzer`].
#[derive(Debug, Clone, PartialEq)]
pub struct QuestScrollConfig {
    pub scrollbar_roi: BoundingBox,
    pub list_roi: BoundingBox,
    pub thumb_hsv: Option<HsvRange>,
    pub title_hsv: Option<HsvRange>,
    pub min_saturation: f32,
    pub min_value: f32,
    pub min_title_height: u32,
    /// Fraction of a row's width that must match the title-bar colour to be
    /// considered part of a title bar.
    pub row_fill_threshold: f32,
    pub min_thumb_pixels: u32,
}

/// Detected scrollbar thumb geometry, with ratios relative to the scrollbar
/// ROI (`top_ratio = (thumb_y - roi.y) / roi.height`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScrollThumb {
    pub bbox: BoundingBox,
    pub top_ratio: f32,
    pub height_ratio: f32,
    pub center_ratio: f32,
}

/// One detected quest title-bar row inside the list ROI (`y_end` inclusive).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestRowBoundary {
    pub index: usize,
    pub y_start: u32,
    pub y_end: u32,
    pub height: u32,
    pub bbox: BoundingBox,
}

/// Complete scrollbar + quest title-bar geometry for one frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestScrollAnalysis {
    pub thumb: Option<ScrollThumb>,
    pub rows: Vec<QuestRowBoundary>,
    pub scrollbar_roi: BoundingBox,
    pub list_roi: BoundingBox,
}

/// Detects the scrollbar thumb and quest title-bar row boundaries inside a
/// quest log ROI.
#[derive(Debug, Clone)]
pub struct QuestScrollAnalyzer {
    config: QuestScrollConfig,
}

impl QuestScrollAnalyzer {
    pub fn new(scrollbar_roi: BoundingBox, list_roi: BoundingBox) -> Self {
        Self {
            config: QuestScrollConfig {
                scrollbar_roi,
                list_roi,
                thumb_hsv: None,
                title_hsv: None,
                min_saturation: 0.35,
                min_value: 0.45,
                min_title_height: 6,
                row_fill_threshold: 0.5,
                min_thumb_pixels: 16,
            },
        }
    }

    pub fn for_synthetic_fixture() -> Self {
        Self::new(QUEST_SCROLLBAR_ROI, QUEST_LIST_ROI)
    }

    pub fn with_thumb_hsv(mut self, range: HsvRange) -> Self {
        self.config.thumb_hsv = Some(range);
        self
    }

    pub fn with_title_hsv(mut self, range: HsvRange) -> Self {
        self.config.title_hsv = Some(range);
        self
    }

    pub fn with_min_color(mut self, min_saturation: f32, min_value: f32) -> Self {
        self.config.min_saturation = min_saturation;
        self.config.min_value = min_value;
        self
    }

    pub fn with_min_title_height(mut self, height: u32) -> Self {
        self.config.min_title_height = height.max(1);
        self
    }

    pub fn with_row_fill_threshold(mut self, threshold: f32) -> Self {
        self.config.row_fill_threshold = threshold.clamp(0.0, 1.0);
        self
    }

    pub fn config(&self) -> &QuestScrollConfig {
        &self.config
    }

    fn matches(&self, rgb: [u8; 3], range: Option<HsvRange>) -> bool {
        if let Some(range) = range {
            range.matches_rgb(rgb)
        } else {
            let hsv = rgb_to_hsv(rgb);
            hsv[1] >= self.config.min_saturation && hsv[2] >= self.config.min_value
        }
    }

    pub fn analyze(&self, frame: &RgbFrame) -> Result<QuestScrollAnalysis, VisionError> {
        let thumb_rect = PixelRect::clamp(frame, self.config.scrollbar_roi)?;
        let list_rect = PixelRect::clamp(frame, self.config.list_roi)?;

        // Scrollbar thumb: bounding box of matching pixels in the scrollbar ROI.
        let mut min_x = u32::MAX;
        let mut min_y = u32::MAX;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        let mut count = 0u32;
        for y in thumb_rect.y0..thumb_rect.y1 {
            for x in thumb_rect.x0..thumb_rect.x1 {
                if self.matches(frame.pixel(x, y), self.config.thumb_hsv) {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                    count += 1;
                }
            }
        }
        let roi_height = self.config.scrollbar_roi.height.max(1.0);
        let thumb = if count >= self.config.min_thumb_pixels && min_x <= max_x && min_y <= max_y {
            let bbox = BoundingBox::new(
                min_x as f32,
                min_y as f32,
                (max_x - min_x + 1) as f32,
                (max_y - min_y + 1) as f32,
            );
            let top_ratio = ((bbox.y - self.config.scrollbar_roi.y) / roi_height).clamp(0.0, 1.0);
            let height_ratio = (bbox.height / roi_height).clamp(0.0, 1.0);
            Some(ScrollThumb {
                bbox,
                top_ratio,
                height_ratio,
                center_ratio: (top_ratio + height_ratio * 0.5).clamp(0.0, 1.0),
            })
        } else {
            None
        };

        // Quest title bars: rows whose fraction of matching pixels reaches the
        // configured threshold form contiguous bands.
        let list_width = list_rect.width().max(1);
        let mut active_rows: Vec<bool> = Vec::with_capacity(list_rect.height() as usize);
        for y in list_rect.y0..list_rect.y1 {
            let mut matching = 0u32;
            for x in list_rect.x0..list_rect.x1 {
                if self.matches(frame.pixel(x, y), self.config.title_hsv) {
                    matching += 1;
                }
            }
            active_rows.push(matching as f32 / list_width as f32 >= self.config.row_fill_threshold);
        }
        let mut rows = Vec::new();
        let mut offset = 0usize;
        while offset < active_rows.len() {
            if !active_rows[offset] {
                offset += 1;
                continue;
            }
            let start = offset;
            while offset < active_rows.len() && active_rows[offset] {
                offset += 1;
            }
            let end = offset - 1;
            let height = (end - start + 1) as u32;
            if height < self.config.min_title_height {
                continue;
            }
            let y_start = list_rect.y0 + start as u32;
            let y_end = list_rect.y0 + end as u32;
            // Tight horizontal extent of matching pixels across the band.
            let mut band_min_x = u32::MAX;
            let mut band_max_x = 0u32;
            for y in y_start..=y_end {
                for x in list_rect.x0..list_rect.x1 {
                    if self.matches(frame.pixel(x, y), self.config.title_hsv) {
                        band_min_x = band_min_x.min(x);
                        band_max_x = band_max_x.max(x);
                    }
                }
            }
            let bbox_x = if band_min_x <= band_max_x {
                band_min_x
            } else {
                list_rect.x0
            };
            let bbox_w = if band_min_x <= band_max_x {
                band_max_x - band_min_x + 1
            } else {
                list_width
            };
            let index = rows.len();
            rows.push(QuestRowBoundary {
                index,
                y_start,
                y_end,
                height,
                bbox: BoundingBox::new(bbox_x as f32, y_start as f32, bbox_w as f32, height as f32),
            });
        }

        Ok(QuestScrollAnalysis {
            thumb,
            rows,
            scrollbar_roi: self.config.scrollbar_roi,
            list_roi: self.config.list_roi,
        })
    }
}

// ---------------------------------------------------------------------------
// Inventory grid analyzer
// ---------------------------------------------------------------------------

/// Configuration for [`InventoryGridAnalyzer`].
#[derive(Debug, Clone, PartialEq)]
pub struct InventoryGridConfig {
    pub roi: BoundingBox,
    pub rows: u32,
    pub cols: u32,
    pub gap_px: u32,
    /// RGB Euclidean distance above which a pixel is considered distinct from
    /// the slot's modal background colour.
    pub color_tolerance: f32,
    /// Fraction of distinct pixels required to mark a slot occupied.
    pub min_occupied_fraction: f32,
    /// Inset (px) used to skip slot borders when measuring occupancy.
    pub inset_px: u32,
}

/// One inventory slot with its grid coordinates and occupancy verdict.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InventorySlot {
    pub index: usize,
    pub row: u32,
    pub col: u32,
    pub bbox: BoundingBox,
    pub occupied: bool,
    /// Fraction of pixels differing from the slot's modal background colour.
    pub occupancy: f32,
    pub confidence: f32,
}

/// Complete inventory grid reading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InventoryGridAnalysis {
    pub rows: u32,
    pub cols: u32,
    pub slots: Vec<InventorySlot>,
    pub occupied_count: usize,
    pub empty_count: usize,
    pub roi: BoundingBox,
}

/// Detects slot cells and empty vs occupied slots inside an inventory ROI.
#[derive(Debug, Clone)]
pub struct InventoryGridAnalyzer {
    config: InventoryGridConfig,
}

impl InventoryGridAnalyzer {
    pub fn new(roi: BoundingBox, rows: u32, cols: u32) -> Self {
        Self {
            config: InventoryGridConfig {
                roi,
                rows: rows.max(1),
                cols: cols.max(1),
                gap_px: 4,
                color_tolerance: 30.0,
                min_occupied_fraction: 0.12,
                inset_px: 3,
            },
        }
    }

    pub fn for_synthetic_fixture() -> Self {
        Self::new(INVENTORY_ROI, 4, 4).with_gap_px(INVENTORY_SLOT_GAP)
    }

    pub fn with_gap_px(mut self, gap_px: u32) -> Self {
        self.config.gap_px = gap_px;
        self
    }

    pub fn with_thresholds(mut self, color_tolerance: f32, min_occupied_fraction: f32) -> Self {
        self.config.color_tolerance = color_tolerance.max(0.0);
        self.config.min_occupied_fraction = min_occupied_fraction.clamp(0.0, 1.0);
        self
    }

    pub fn with_inset(mut self, inset_px: u32) -> Self {
        self.config.inset_px = inset_px;
        self
    }

    pub fn config(&self) -> &InventoryGridConfig {
        &self.config
    }

    /// Compute slot bbox for `(col, row)` using this analyzer's grid config.
    pub fn slot_bbox(&self, col: u32, row: u32) -> BoundingBox {
        grid_slot_bbox(
            self.config.roi,
            self.config.rows,
            self.config.cols,
            self.config.gap_px,
            col,
            row,
        )
    }

    fn measure_slot(&self, frame: &RgbFrame, bbox: BoundingBox) -> (f32, f32) {
        let inset = self.config.inset_px as f32;
        let inner = BoundingBox::new(
            bbox.x + inset,
            bbox.y + inset,
            (bbox.width - inset * 2.0).max(1.0),
            (bbox.height - inset * 2.0).max(1.0),
        );
        let fw = frame.width() as i64;
        let fh = frame.height() as i64;
        let x0 = (inner.x.floor() as i64).clamp(0, fw) as u32;
        let y0 = (inner.y.floor() as i64).clamp(0, fh) as u32;
        let x1 = ((inner.x + inner.width).ceil() as i64).clamp(0, fw) as u32;
        let y1 = ((inner.y + inner.height).ceil() as i64).clamp(0, fh) as u32;
        if x1 <= x0 || y1 <= y0 {
            return (0.0, 0.0);
        }
        // Quantized colour histogram to find the modal (background) colour.
        let mut buckets: HashMap<[u8; 3], (u32, [u64; 3])> = HashMap::new();
        let mut total = 0u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let rgb = frame.pixel(x, y);
                let key = [rgb[0] >> 4, rgb[1] >> 4, rgb[2] >> 4];
                let entry = buckets.entry(key).or_insert((0, [0, 0, 0]));
                entry.0 += 1;
                entry.1[0] += rgb[0] as u64;
                entry.1[1] += rgb[1] as u64;
                entry.1[2] += rgb[2] as u64;
                total += 1;
            }
        }
        let Some((_, (count, sums))) = buckets.iter().max_by_key(|(_, (count, _))| *count) else {
            return (0.0, 0.0);
        };
        let bg = [
            sums[0] as f32 / *count as f32,
            sums[1] as f32 / *count as f32,
            sums[2] as f32 / *count as f32,
        ];
        let tolerance_sq = self.config.color_tolerance * self.config.color_tolerance;
        let mut distinct = 0u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let rgb = frame.pixel(x, y);
                let dr = rgb[0] as f32 - bg[0];
                let dg = rgb[1] as f32 - bg[1];
                let db = rgb[2] as f32 - bg[2];
                if dr * dr + dg * dg + db * db > tolerance_sq {
                    distinct += 1;
                }
            }
        }
        let occupancy = if total == 0 {
            0.0
        } else {
            distinct as f32 / total as f32
        };
        (occupancy, total as f32)
    }

    pub fn analyze(&self, frame: &RgbFrame) -> Result<InventoryGridAnalysis, VisionError> {
        // Validate that the ROI overlaps the frame before measuring slots.
        PixelRect::clamp(frame, self.config.roi)?;
        let rows = self.config.rows.max(1);
        let cols = self.config.cols.max(1);
        let mut slots = Vec::with_capacity((rows * cols) as usize);
        let mut occupied_count = 0usize;
        for row in 0..rows {
            for col in 0..cols {
                let bbox = self.slot_bbox(col, row);
                let (occupancy, _pixel_count) = self.measure_slot(frame, bbox);
                let occupied = occupancy >= self.config.min_occupied_fraction;
                let threshold = self.config.min_occupied_fraction.max(1e-6);
                let confidence = if occupied {
                    (occupancy / (threshold * 2.0)).clamp(0.5, 1.0)
                } else {
                    (1.0 - occupancy / threshold).clamp(0.5, 1.0)
                };
                if occupied {
                    occupied_count += 1;
                }
                slots.push(InventorySlot {
                    index: slots.len(),
                    row,
                    col,
                    bbox,
                    occupied,
                    occupancy,
                    confidence,
                });
            }
        }
        let total = slots.len();
        Ok(InventoryGridAnalysis {
            rows,
            cols,
            slots,
            occupied_count,
            empty_count: total - occupied_count,
            roi: self.config.roi,
        })
    }
}

// ---------------------------------------------------------------------------
// Memory Match grid analyzer
// ---------------------------------------------------------------------------

/// Visual state of one Memory Match tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryTileState {
    Closed,
    Revealed,
    Unknown,
}

/// Configuration for [`MemoryMatchGridAnalyzer`].
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryMatchConfig {
    pub geometry: MemoryMatchGeometry,
    pub closed_hsv: Option<HsvRange>,
    pub revealed_hsv: Option<HsvRange>,
    /// Default heuristic: tiles whose mean HSV value is at least this are
    /// revealed when no explicit HSV ranges are configured.
    pub revealed_value_threshold: f32,
    pub min_saturation: f32,
    pub inset_px: u32,
}

/// One tile cell with its cropped RGB frame for downstream classification.
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryMatchTile {
    pub row: u32,
    pub col: u32,
    pub index: usize,
    pub bbox: BoundingBox,
    pub state: MemoryTileState,
    pub confidence: f32,
    pub mean_value: f32,
    pub mean_saturation: f32,
    /// RGB crop of this tile (same dimensions as the tile cell).
    pub crop: RgbFrame,
}

/// Complete Memory Match board analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryMatchGridAnalysis {
    pub rows: u32,
    pub cols: u32,
    pub tiles: Vec<MemoryMatchTile>,
    pub closed_count: usize,
    pub revealed_count: usize,
    pub unknown_count: usize,
    pub geometry: MemoryMatchGeometry,
}

/// Detects tile grid geometry, classifies closed vs revealed tiles, and crops
/// each tile for classification models.
#[derive(Debug, Clone)]
pub struct MemoryMatchGridAnalyzer {
    config: MemoryMatchConfig,
}

impl MemoryMatchGridAnalyzer {
    pub fn new(geometry: MemoryMatchGeometry) -> Self {
        Self {
            config: MemoryMatchConfig {
                geometry,
                closed_hsv: None,
                revealed_hsv: None,
                revealed_value_threshold: 0.55,
                min_saturation: 0.25,
                inset_px: 6,
            },
        }
    }

    /// Analyzer matching the geometry produced by
    /// [`crate::synthetic::synthetic_memory_match_frame`].
    pub fn for_synthetic_grid(cols: u32, rows: u32) -> Self {
        Self::new(MemoryMatchGeometry::from_grid(cols, rows))
    }

    pub fn with_closed_hsv(mut self, range: HsvRange) -> Self {
        self.config.closed_hsv = Some(range);
        self
    }

    pub fn with_revealed_hsv(mut self, range: HsvRange) -> Self {
        self.config.revealed_hsv = Some(range);
        self
    }

    pub fn with_revealed_value_threshold(mut self, threshold: f32) -> Self {
        self.config.revealed_value_threshold = threshold.clamp(0.0, 1.0);
        self
    }

    pub fn with_inset(mut self, inset_px: u32) -> Self {
        self.config.inset_px = inset_px;
        self
    }

    pub fn config(&self) -> &MemoryMatchConfig {
        &self.config
    }

    pub fn geometry(&self) -> MemoryMatchGeometry {
        self.config.geometry
    }

    /// Crop a single tile from `frame` by grid coordinate.
    pub fn crop_tile(&self, frame: &RgbFrame, col: u32, row: u32) -> Result<RgbFrame, VisionError> {
        if col >= self.config.geometry.cols || row >= self.config.geometry.rows {
            return Err(VisionError::InvalidRegion(format!(
                "tile ({col},{row}) outside {}x{} grid",
                self.config.geometry.cols, self.config.geometry.rows
            )));
        }
        crop_frame(frame, self.config.geometry.tile_bbox(col, row))
    }

    fn inner_stats(&self, crop: &RgbFrame) -> (f32, f32, f32, f32) {
        let inset = self
            .config
            .inset_px
            .min(crop.width().min(crop.height()) / 2);
        let x0 = inset;
        let y0 = inset;
        let x1 = crop
            .width()
            .saturating_sub(inset)
            .max(x0 + 1)
            .min(crop.width());
        let y1 = crop
            .height()
            .saturating_sub(inset)
            .max(y0 + 1)
            .min(crop.height());
        let mut value_sum = 0.0f32;
        let mut sat_sum = 0.0f32;
        let mut count = 0u32;
        let mut closed_matches = 0u32;
        let mut revealed_matches = 0u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let rgb = crop.pixel(x, y);
                let hsv = rgb_to_hsv(rgb);
                value_sum += hsv[2];
                sat_sum += hsv[1];
                count += 1;
                if let Some(range) = self.config.closed_hsv {
                    if range.matches_rgb(rgb) {
                        closed_matches += 1;
                    }
                }
                if let Some(range) = self.config.revealed_hsv {
                    if range.matches_rgb(rgb) {
                        revealed_matches += 1;
                    }
                }
            }
        }
        if count == 0 {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let value = value_sum / count as f32;
        let saturation = sat_sum / count as f32;
        let closed_fraction = closed_matches as f32 / count as f32;
        let revealed_fraction = revealed_matches as f32 / count as f32;
        (value, saturation, closed_fraction, revealed_fraction)
    }

    pub fn analyze(&self, frame: &RgbFrame) -> Result<MemoryMatchGridAnalysis, VisionError> {
        let geometry = self.config.geometry;
        if geometry.cols == 0 || geometry.rows == 0 || geometry.tile_size == 0 {
            return Err(VisionError::InvalidRegion(
                "memory match geometry has zero dimension".to_owned(),
            ));
        }
        let mut tiles = Vec::with_capacity((geometry.rows * geometry.cols) as usize);
        let mut closed_count = 0usize;
        let mut revealed_count = 0usize;
        let mut unknown_count = 0usize;
        for row in 0..geometry.rows {
            for col in 0..geometry.cols {
                let bbox = geometry.tile_bbox(col, row);
                let crop = crop_frame(frame, bbox)?;
                let (mean_value, mean_saturation, closed_frac, revealed_frac) =
                    self.inner_stats(&crop);
                let (state, confidence) = match (self.config.closed_hsv, self.config.revealed_hsv) {
                    (Some(_), Some(_)) => {
                        if revealed_frac >= 0.5 && revealed_frac > closed_frac {
                            (MemoryTileState::Revealed, revealed_frac)
                        } else if closed_frac >= 0.5 && closed_frac > revealed_frac {
                            (MemoryTileState::Closed, closed_frac)
                        } else {
                            (
                                MemoryTileState::Unknown,
                                (revealed_frac - closed_frac).abs().clamp(0.5, 1.0),
                            )
                        }
                    }
                    (None, Some(_)) => {
                        if revealed_frac >= 0.5 {
                            (MemoryTileState::Revealed, revealed_frac)
                        } else {
                            (MemoryTileState::Closed, 1.0 - revealed_frac)
                        }
                    }
                    (Some(_), None) => {
                        if closed_frac >= 0.5 {
                            (MemoryTileState::Closed, closed_frac)
                        } else {
                            (MemoryTileState::Revealed, 1.0 - closed_frac)
                        }
                    }
                    (None, None) => {
                        let threshold = self.config.revealed_value_threshold;
                        let delta = (mean_value - threshold).abs();
                        let confidence = (0.5 + delta / 0.4).clamp(0.5, 1.0);
                        if mean_value >= threshold {
                            (MemoryTileState::Revealed, confidence)
                        } else {
                            (MemoryTileState::Closed, confidence)
                        }
                    }
                };
                match state {
                    MemoryTileState::Closed => closed_count += 1,
                    MemoryTileState::Revealed => revealed_count += 1,
                    MemoryTileState::Unknown => unknown_count += 1,
                }
                tiles.push(MemoryMatchTile {
                    row,
                    col,
                    index: tiles.len(),
                    bbox,
                    state,
                    confidence: confidence.clamp(0.0, 1.0),
                    mean_value,
                    mean_saturation,
                    crop,
                });
            }
        }
        Ok(MemoryMatchGridAnalysis {
            rows: geometry.rows,
            cols: geometry.cols,
            tiles,
            closed_count,
            revealed_count,
            unknown_count,
            geometry,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic::{
        synthetic_backpack_frame, synthetic_inventory_frame, synthetic_memory_match_frame,
        synthetic_quest_scroll_frame, BACKPACK_ROI, MEMORY_MATCH_REVEALED_COLOR,
        QUEST_TITLE_BAR_HEIGHT,
    };

    #[test]
    fn backpack_analyzer_estimates_fill_percent_and_respects_roi() {
        let analyzer = BackpackAnalyzer::for_synthetic_fixture();
        assert_eq!(analyzer.config().roi, BACKPACK_ROI);
        for (percent, tolerance) in [
            (0.0, 0.01),
            (25.0, 1.0),
            (50.0, 1.0),
            (75.0, 1.0),
            (100.0, 0.01),
        ] {
            let frame = synthetic_backpack_frame(percent);
            let reading = analyzer.analyze(&frame).unwrap();
            assert!(
                (reading.fill_percent - percent).abs() <= tolerance,
                "expected {percent}, got {}",
                reading.fill_percent
            );
            assert_eq!(reading.total_pixels, 24 * 200);
            assert!((0.0..=100.0).contains(&reading.fill_percent));
        }
        // Out-of-range inputs clamp.
        assert_eq!(
            analyzer
                .analyze(&synthetic_backpack_frame(150.0))
                .unwrap()
                .fill_percent,
            100.0
        );
        assert_eq!(
            analyzer
                .analyze(&synthetic_backpack_frame(-5.0))
                .unwrap()
                .fill_percent,
            0.0
        );

        // Explicit HSV range for the green fill.
        let hsv_fill = HsvRange::new(120.0, 160.0, 0.5, 1.0, 0.5, 1.0);
        let ranged = analyzer.clone().with_fill_hsv(hsv_fill);
        let reading = ranged.analyze(&synthetic_backpack_frame(50.0)).unwrap();
        assert!((reading.fill_percent - 50.0).abs() < 1.0);

        // Invalid ROI errors cleanly.
        let bad = BackpackAnalyzer::new(BoundingBox::new(500.0, 500.0, 10.0, 10.0));
        let frame = synthetic_backpack_frame(50.0);
        assert!(matches!(
            bad.analyze(&frame),
            Err(VisionError::InvalidRegion(_))
        ));
        let zero = BackpackAnalyzer::new(BoundingBox::new(0.0, 0.0, 0.0, 10.0));
        assert!(matches!(
            zero.analyze(&frame),
            Err(VisionError::InvalidRegion(_))
        ));
    }

    #[test]
    fn quest_scroll_analyzer_detects_thumb_and_row_boundaries() {
        let analyzer = QuestScrollAnalyzer::for_synthetic_fixture();

        for ratio in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
            for rows in [0u32, 1, 3, 5] {
                let frame = synthetic_quest_scroll_frame(ratio, rows);
                let analysis = analyzer.analyze(&frame).unwrap();
                let thumb = analysis.thumb.expect("thumb should be detected");
                let expected_height_ratio = 102.0 / 340.0;
                assert!(
                    (thumb.height_ratio - expected_height_ratio).abs() < 0.01,
                    "ratio {ratio} rows {rows}: {:?}",
                    thumb
                );
                let expected_top_ratio = ratio * (1.0 - expected_height_ratio);
                assert!(
                    (thumb.top_ratio - expected_top_ratio).abs() < 0.01,
                    "ratio {ratio}: {:?}",
                    thumb
                );
                let expected_center = expected_top_ratio + expected_height_ratio * 0.5;
                assert!((thumb.center_ratio - expected_center).abs() < 0.01);

                assert_eq!(
                    analysis.rows.len() as u32,
                    rows,
                    "ratio {ratio} rows {rows}"
                );
                for (index, row) in analysis.rows.iter().enumerate() {
                    assert_eq!(row.index, index);
                    assert_eq!(row.height, QUEST_TITLE_BAR_HEIGHT);
                    assert_eq!(row.y_end - row.y_start + 1, row.height);
                    assert!((row.bbox.height - row.height as f32).abs() < 1e-6);
                    if index > 0 {
                        assert!(row.y_start > analysis.rows[index - 1].y_end);
                    }
                }
            }
        }

        // A frame with no thumb-colored pixels and no title bars yields none.
        let blank = RgbFrame::filled(360, 420, [20, 24, 34]);
        let analysis = analyzer.analyze(&blank).unwrap();
        assert!(analysis.thumb.is_none());
        assert!(analysis.rows.is_empty());

        // Explicit HSV ranges (gold thumb, blue title bars).
        let ranged = analyzer
            .with_thumb_hsv(HsvRange::new(35.0, 55.0, 0.5, 1.0, 0.6, 1.0))
            .with_title_hsv(HsvRange::new(200.0, 230.0, 0.5, 1.0, 0.5, 1.0));
        let frame = synthetic_quest_scroll_frame(0.5, 4);
        let analysis = ranged.analyze(&frame).unwrap();
        assert!(analysis.thumb.is_some());
        assert_eq!(analysis.rows.len(), 4);
    }

    #[test]
    fn inventory_grid_analyzer_classifies_occupied_and_empty_slots() {
        let analyzer = InventoryGridAnalyzer::for_synthetic_fixture();
        assert_eq!(analyzer.config().rows, 4);
        assert_eq!(analyzer.config().cols, 4);
        let occupied = [(0u32, 0u32), (1, 1), (2, 3), (3, 2), (1, 0)];
        let frame = synthetic_inventory_frame(4, 4, &occupied);
        let analysis = analyzer.analyze(&frame).unwrap();
        assert_eq!(analysis.rows, 4);
        assert_eq!(analysis.cols, 4);
        assert_eq!(analysis.slots.len(), 16);
        assert_eq!(analysis.occupied_count, occupied.len());
        assert_eq!(analysis.empty_count, 16 - occupied.len());

        for slot in &analysis.slots {
            let expected = occupied.contains(&(slot.col, slot.row));
            assert_eq!(slot.occupied, expected, "slot {slot:?}");
            assert_eq!(slot.index as u32, slot.row * 4 + slot.col);
            let expected_bbox = analyzer.slot_bbox(slot.col, slot.row);
            assert_eq!(slot.bbox, expected_bbox);
            if expected {
                assert!(slot.occupancy > 0.2, "slot {slot:?}");
                assert!(slot.confidence >= 0.5);
            } else {
                assert!(slot.occupancy < 0.05, "slot {slot:?}");
            }
        }

        // Empty grid has zero occupied slots.
        let empty_frame = synthetic_inventory_frame(4, 4, &[]);
        let empty = analyzer.analyze(&empty_frame).unwrap();
        assert_eq!(empty.occupied_count, 0);
        assert_eq!(empty.empty_count, 16);

        // Custom geometry/gap builds matching slot bboxes.
        let custom = InventoryGridAnalyzer::new(BoundingBox::new(10.0, 10.0, 100.0, 60.0), 2, 3)
            .with_gap_px(5);
        let bbox = custom.slot_bbox(2, 1);
        // slot_w = (100 - 10)/3 = 30, slot_h = (60 - 5)/2 = 27
        assert!((bbox.x - (10.0 + 2.0 * 35.0)).abs() < 1e-6);
        assert!((bbox.y - (10.0 + 27.0 + 5.0)).abs() < 1e-6);
        assert!((bbox.width - 30.0).abs() < 1e-6);
        assert!((bbox.height - 27.0).abs() < 1e-6);

        // Invalid ROI rejected.
        let bad = InventoryGridAnalyzer::new(BoundingBox::new(-500.0, -500.0, 10.0, 10.0), 2, 2);
        assert!(matches!(
            bad.analyze(&frame),
            Err(VisionError::InvalidRegion(_))
        ));
    }

    #[test]
    fn memory_match_analyzer_detects_geometry_states_and_crops() {
        let revealed = [(0u32, 0u32), (2, 1), (3, 2)];
        let frame = synthetic_memory_match_frame(4, 3, &revealed);
        let analyzer = MemoryMatchGridAnalyzer::for_synthetic_grid(4, 3);
        let analysis = analyzer.analyze(&frame).unwrap();
        assert_eq!(analysis.rows, 3);
        assert_eq!(analysis.cols, 4);
        assert_eq!(analysis.tiles.len(), 12);
        assert_eq!(analysis.revealed_count, revealed.len());
        assert_eq!(analysis.closed_count, 12 - revealed.len());
        assert_eq!(analysis.unknown_count, 0);

        let geometry = analyzer.geometry();
        for tile in &analysis.tiles {
            let expect_revealed = revealed.contains(&(tile.col, tile.row));
            assert_eq!(
                tile.state,
                if expect_revealed {
                    MemoryTileState::Revealed
                } else {
                    MemoryTileState::Closed
                },
                "tile {:?}",
                tile
            );
            assert!(tile.confidence >= 0.5 && tile.confidence <= 1.0);
            let bbox = geometry.tile_bbox(tile.col, tile.row);
            assert_eq!(tile.bbox, bbox);
            assert_eq!(tile.crop.width(), geometry.tile_size);
            assert_eq!(tile.crop.height(), geometry.tile_size);
            assert_eq!(
                tile.crop.pixel(0, 0),
                frame.pixel(bbox.x as u32, bbox.y as u32)
            );
            let expected_index = (tile.row * 4 + tile.col) as usize;
            assert_eq!(tile.index, expected_index);
            // Revealed tiles are brighter on average than closed card backs.
            if expect_revealed {
                assert!(tile.mean_value > 0.55, "tile {tile:?}");
            } else {
                assert!(tile.mean_value < 0.55, "tile {tile:?}");
            }
        }

        // crop_tile matches tile crop and rejects out-of-range coordinates.
        let crop = analyzer.crop_tile(&frame, 2, 1).unwrap();
        let tile = analysis
            .tiles
            .iter()
            .find(|t| t.col == 2 && t.row == 1)
            .unwrap();
        assert_eq!(crop, tile.crop);
        assert_eq!(crop.pixel(1, 1), MEMORY_MATCH_REVEALED_COLOR);
        assert!(analyzer.crop_tile(&frame, 4, 0).is_err());
        assert!(analyzer.crop_tile(&frame, 0, 3).is_err());

        // All-closed board.
        let closed_frame = synthetic_memory_match_frame(2, 2, &[]);
        let closed = MemoryMatchGridAnalyzer::for_synthetic_grid(2, 2)
            .analyze(&closed_frame)
            .unwrap();
        assert_eq!(closed.closed_count, 4);
        assert_eq!(closed.revealed_count, 0);

        // Explicit HSV ranges classify using per-tile color fractions.
        // Broad blue range around the card back, gold range for revealed tiles.
        let closed_hsv = HsvRange::new(200.0, 240.0, 0.4, 1.0, 0.2, 0.6);
        let revealed_hsv = HsvRange::new(35.0, 60.0, 0.4, 1.0, 0.5, 1.0);
        let ranged = analyzer
            .with_closed_hsv(closed_hsv)
            .with_revealed_hsv(revealed_hsv);
        let ranged_analysis = ranged.analyze(&frame).unwrap();
        assert_eq!(ranged_analysis.revealed_count, revealed.len());
        assert_eq!(ranged_analysis.closed_count, 12 - revealed.len());
        assert_eq!(ranged_analysis.unknown_count, 0);
    }
}
