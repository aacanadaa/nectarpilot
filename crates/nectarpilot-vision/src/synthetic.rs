use crate::frame::RgbFrame;
use crate::ocr::render_text_frame;
use nectarpilot_core::BoundingBox;

pub const DEMO_WIDTH: u32 = 320;
pub const DEMO_HEIGHT: u32 = 200;

/// Deterministic synthetic frame for tests, CLI simulation, and UI demos.
/// No game assets or captured screenshots are used.
pub fn demo_scene(tick: u32) -> RgbFrame {
    let mut frame = RgbFrame::filled(DEMO_WIDTH, DEMO_HEIGHT, [12, 28, 20]);
    frame.fill_rect(0, 160, DEMO_WIDTH, 40, [24, 56, 36]);

    let t = tick % 80;
    let red = [235, 48, 48];
    let blue = [48, 128, 240];
    let gold = [245, 184, 32];
    let green = [48, 204, 112];

    frame.fill_circle(70 + t as i32, 60 + (tick % 20) as i32, 8, red);
    frame.fill_circle(240 - t as i32, 72 + (tick % 30) as i32, 9, blue);
    frame.fill_circle(160, 120 + (tick * 2 % 40) as i32, 7, gold);
    frame.fill_circle(
        90 + (tick * 2 % 60) as i32,
        150 - (tick % 25) as i32,
        10,
        green,
    );
    frame
}

#[derive(Debug, Clone, Default)]
pub struct SyntheticScene {
    tick: u32,
}

impl SyntheticScene {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tick(&self) -> u32 {
        self.tick
    }

    pub fn frame_at(&self, tick: u32) -> RgbFrame {
        demo_scene(tick)
    }

    pub fn next_frame(&mut self) -> RgbFrame {
        let frame = demo_scene(self.tick);
        self.tick = self.tick.wrapping_add(1);
        frame
    }
}

// ---------------------------------------------------------------------------
// Backpack fill fixture
// ---------------------------------------------------------------------------

pub const BACKPACK_FRAME_WIDTH: u32 = 320;
pub const BACKPACK_FRAME_HEIGHT: u32 = 320;
/// Bounding box of the vertical backpack fill bar inside
/// [`synthetic_backpack_frame`].
pub const BACKPACK_ROI: BoundingBox = BoundingBox::new(220.0, 60.0, 24.0, 200.0);
pub const BACKPACK_FILL_COLOR: [u8; 3] = [64, 210, 120];
pub const BACKPACK_TRACK_COLOR: [u8; 3] = [70, 74, 84];

/// Generate a synthetic inventory/backpack panel with a vertical fill bar
/// filled to `fill_percent` (`0.0..=100.0`) from the bottom up.
pub fn synthetic_backpack_frame(fill_percent: f32) -> RgbFrame {
    let mut frame = RgbFrame::filled(BACKPACK_FRAME_WIDTH, BACKPACK_FRAME_HEIGHT, [24, 28, 38]);
    // Header decoration outside the configured ROI (must be ignored).
    frame.fill_rect(20, 20, 120, 14, [245, 184, 32]);
    frame.fill_rect(20, 48, 150, 4, [80, 88, 108]);
    let roi = BACKPACK_ROI;
    let x = roi.x as u32;
    let y = roi.y as u32;
    let w = roi.width as u32;
    let h = roi.height as u32;
    frame.fill_rect(x, y, w, h, BACKPACK_TRACK_COLOR);
    let percent = if fill_percent.is_finite() {
        fill_percent.clamp(0.0, 100.0)
    } else {
        0.0
    };
    let filled_h = ((h as f32 * percent / 100.0).round() as u32).min(h);
    if filled_h > 0 {
        frame.fill_rect(x, y + h - filled_h, w, filled_h, BACKPACK_FILL_COLOR);
    }
    frame
}

// ---------------------------------------------------------------------------
// Quest scroll fixture
// ---------------------------------------------------------------------------

pub const QUEST_FRAME_WIDTH: u32 = 360;
pub const QUEST_FRAME_HEIGHT: u32 = 420;
/// Scrollbar track region inside [`synthetic_quest_scroll_frame`].
pub const QUEST_SCROLLBAR_ROI: BoundingBox = BoundingBox::new(326.0, 40.0, 16.0, 340.0);
/// Quest log list region inside [`synthetic_quest_scroll_frame`].
pub const QUEST_LIST_ROI: BoundingBox = BoundingBox::new(24.0, 40.0, 282.0, 340.0);
pub const QUEST_TRACK_COLOR: [u8; 3] = [48, 52, 64];
pub const QUEST_THUMB_COLOR: [u8; 3] = [236, 180, 48];
pub const QUEST_TITLE_BAR_COLOR: [u8; 3] = [70, 130, 220];
pub const QUEST_THUMB_HEIGHT_RATIO: f32 = 0.30;
pub const QUEST_TITLE_BAR_HEIGHT: u32 = 16;

/// Generate a synthetic quest log panel with a scrollbar thumb positioned at
/// `thumb_y_ratio` (`0.0` = top, `1.0` = bottom of travel) and `rows` quest
/// title bars inside the list ROI.
pub fn synthetic_quest_scroll_frame(thumb_y_ratio: f32, rows: u32) -> RgbFrame {
    let mut frame = RgbFrame::filled(QUEST_FRAME_WIDTH, QUEST_FRAME_HEIGHT, [20, 24, 34]);
    let list = QUEST_LIST_ROI;
    let (lx, ly, lw, lh) = (
        list.x as u32,
        list.y as u32,
        list.width as u32,
        list.height as u32,
    );
    frame.fill_rect(lx, ly, lw, lh, [28, 32, 44]);
    // Header outside the ROIs.
    frame.fill_rect(24, 10, 140, 18, [110, 120, 150]);

    // Title bars evenly distributed through the list, leaving a little margin.
    if rows > 0 {
        let pitch = (lh.saturating_sub(20) / rows.max(1)).max(QUEST_TITLE_BAR_HEIGHT + 6);
        for row in 0..rows {
            let bar_y = ly + 10 + row * pitch;
            if bar_y + QUEST_TITLE_BAR_HEIGHT > ly + lh {
                break;
            }
            frame.fill_rect(
                lx + 8,
                bar_y,
                lw.saturating_sub(16),
                QUEST_TITLE_BAR_HEIGHT,
                QUEST_TITLE_BAR_COLOR,
            );
            // Darker quest detail lines under each title bar.
            frame.fill_rect(
                lx + 14,
                bar_y + QUEST_TITLE_BAR_HEIGHT + 3,
                lw / 2,
                2,
                [58, 64, 82],
            );
            frame.fill_rect(
                lx + 14,
                bar_y + QUEST_TITLE_BAR_HEIGHT + 7,
                lw / 3,
                2,
                [58, 64, 82],
            );
        }
    }

    // Scrollbar track and thumb.
    let track = QUEST_SCROLLBAR_ROI;
    let (tx, ty, tw, th) = (
        track.x as u32,
        track.y as u32,
        track.width as u32,
        track.height as u32,
    );
    frame.fill_rect(tx, ty, tw, th, QUEST_TRACK_COLOR);
    let thumb_h = ((th as f32 * QUEST_THUMB_HEIGHT_RATIO).round() as u32)
        .max(1)
        .min(th);
    let travel = th.saturating_sub(thumb_h);
    let ratio = if thumb_y_ratio.is_finite() {
        thumb_y_ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let thumb_top = ty + ((travel as f32 * ratio).round() as u32);
    frame.fill_rect(
        tx + 2,
        thumb_top,
        tw.saturating_sub(4),
        thumb_h,
        QUEST_THUMB_COLOR,
    );
    frame
}

// ---------------------------------------------------------------------------
// Memory Match grid fixture
// ---------------------------------------------------------------------------

pub const MEMORY_MATCH_TILE_SIZE: u32 = 48;
pub const MEMORY_MATCH_GAP: u32 = 6;
pub const MEMORY_MATCH_MARGIN: u32 = 12;
pub const MEMORY_MATCH_CLOSED_COLOR: [u8; 3] = [40, 58, 96];
pub const MEMORY_MATCH_CLOSED_BORDER: [u8; 3] = [84, 110, 160];
pub const MEMORY_MATCH_REVEALED_COLOR: [u8; 3] = [232, 196, 64];
pub const MEMORY_MATCH_REVEALED_ICON: [u8; 3] = [120, 80, 24];

/// Geometry of a generated Memory Match tile grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryMatchGeometry {
    pub cols: u32,
    pub rows: u32,
    pub origin_x: u32,
    pub origin_y: u32,
    pub tile_size: u32,
    pub gap: u32,
}

impl MemoryMatchGeometry {
    pub fn from_grid(cols: u32, rows: u32) -> Self {
        Self {
            cols: cols.max(1),
            rows: rows.max(1),
            origin_x: MEMORY_MATCH_MARGIN,
            origin_y: MEMORY_MATCH_MARGIN,
            tile_size: MEMORY_MATCH_TILE_SIZE,
            gap: MEMORY_MATCH_GAP,
        }
    }

    pub fn frame_width(&self) -> u32 {
        MEMORY_MATCH_MARGIN * 2
            + self.cols * self.tile_size
            + self.cols.saturating_sub(1) * self.gap
    }

    pub fn frame_height(&self) -> u32 {
        MEMORY_MATCH_MARGIN * 2
            + self.rows * self.tile_size
            + self.rows.saturating_sub(1) * self.gap
    }

    pub fn tile_bbox(&self, col: u32, row: u32) -> BoundingBox {
        let x = self.origin_x + col * (self.tile_size + self.gap);
        let y = self.origin_y + row * (self.tile_size + self.gap);
        BoundingBox::new(
            x as f32,
            y as f32,
            self.tile_size as f32,
            self.tile_size as f32,
        )
    }

    pub fn grid_roi(&self) -> BoundingBox {
        BoundingBox::new(
            self.origin_x as f32,
            self.origin_y as f32,
            (self.frame_width() - MEMORY_MATCH_MARGIN * 2) as f32,
            (self.frame_height() - MEMORY_MATCH_MARGIN * 2) as f32,
        )
    }
}

/// Geometry helper matching [`synthetic_memory_match_frame`].
pub fn memory_match_geometry(cols: u32, rows: u32) -> MemoryMatchGeometry {
    MemoryMatchGeometry::from_grid(cols, rows)
}

/// Generate a synthetic Memory Match board. Tiles listed in `revealed` as
/// `(col, row)` are drawn face-up; all other tiles are closed card backs.
pub fn synthetic_memory_match_frame(cols: u32, rows: u32, revealed: &[(u32, u32)]) -> RgbFrame {
    let geometry = MemoryMatchGeometry::from_grid(cols, rows);
    let mut frame = RgbFrame::filled(
        geometry.frame_width(),
        geometry.frame_height(),
        [18, 20, 28],
    );
    for row in 0..geometry.rows {
        for col in 0..geometry.cols {
            let bbox = geometry.tile_bbox(col, row);
            let x = bbox.x as u32;
            let y = bbox.y as u32;
            let size = geometry.tile_size;
            if revealed.contains(&(col, row)) {
                frame.fill_rect(x, y, size, size, MEMORY_MATCH_REVEALED_COLOR);
                frame.fill_rect(x + 2, y + 2, size - 4, size - 4, [244, 214, 100]);
                // Simple icon silhouette.
                frame.fill_rect(x + 14, y + 14, 20, 20, MEMORY_MATCH_REVEALED_ICON);
                frame.fill_rect(x + 18, y + 18, 12, 12, [180, 128, 40]);
            } else {
                frame.fill_rect(x, y, size, size, MEMORY_MATCH_CLOSED_BORDER);
                frame.fill_rect(x + 2, y + 2, size - 4, size - 4, MEMORY_MATCH_CLOSED_COLOR);
                // Diagonal wave pattern on the card back.
                for i in 6..(size - 6) {
                    frame.set_pixel(x + i, y + 10 + (i % 5), [64, 88, 136]);
                }
            }
        }
    }
    frame
}

// ---------------------------------------------------------------------------
// Inventory grid fixture (used by InventoryGridAnalyzer tests / demos)
// ---------------------------------------------------------------------------

pub const INVENTORY_FRAME_WIDTH: u32 = 320;
pub const INVENTORY_FRAME_HEIGHT: u32 = 320;
pub const INVENTORY_ROI: BoundingBox = BoundingBox::new(32.0, 32.0, 240.0, 240.0);
pub const INVENTORY_SLOT_GAP: u32 = 4;
pub const INVENTORY_SLOT_BACKGROUND: [u8; 3] = [46, 50, 62];
pub const INVENTORY_SLOT_BORDER: [u8; 3] = [86, 92, 112];
pub const INVENTORY_ITEM_COLORS: [[u8; 3]; 5] = [
    [235, 190, 60],
    [220, 70, 70],
    [70, 140, 230],
    [80, 210, 120],
    [180, 90, 220],
];

/// Compute the slot rectangle for `(col, row)` inside `roi` with `gap_px`.
pub fn grid_slot_bbox(
    roi: BoundingBox,
    rows: u32,
    cols: u32,
    gap_px: u32,
    col: u32,
    row: u32,
) -> BoundingBox {
    let rows = rows.max(1);
    let cols = cols.max(1);
    let roi_x = roi.x.round() as i32;
    let roi_y = roi.y.round() as i32;
    let roi_w = roi.width.round().max(0.0) as u32;
    let roi_h = roi.height.round().max(0.0) as u32;
    let total_gap_w = gap_px.saturating_mul(cols.saturating_sub(1));
    let total_gap_h = gap_px.saturating_mul(rows.saturating_sub(1));
    let slot_w = roi_w.saturating_sub(total_gap_w) / cols;
    let slot_h = roi_h.saturating_sub(total_gap_h) / rows;
    let x = roi_x + col as i32 * (slot_w as i32 + gap_px as i32);
    let y = roi_y + row as i32 * (slot_h as i32 + gap_px as i32);
    BoundingBox::new(x as f32, y as f32, slot_w as f32, slot_h as f32)
}

/// Generate a synthetic inventory grid. Slots listed in `occupied` as
/// `(col, row)` contain a colored item icon; the rest are empty.
pub fn synthetic_inventory_frame(rows: u32, cols: u32, occupied: &[(u32, u32)]) -> RgbFrame {
    let mut frame = RgbFrame::filled(INVENTORY_FRAME_WIDTH, INVENTORY_FRAME_HEIGHT, [22, 26, 36]);
    let rows = rows.max(1);
    let cols = cols.max(1);
    for row in 0..rows {
        for col in 0..cols {
            let bbox = grid_slot_bbox(INVENTORY_ROI, rows, cols, INVENTORY_SLOT_GAP, col, row);
            let x = bbox.x as u32;
            let y = bbox.y as u32;
            let w = bbox.width as u32;
            let h = bbox.height as u32;
            if w < 4 || h < 4 {
                continue;
            }
            frame.fill_rect(x, y, w, h, INVENTORY_SLOT_BORDER);
            frame.fill_rect(x + 2, y + 2, w - 4, h - 4, INVENTORY_SLOT_BACKGROUND);
            if occupied.contains(&(col, row)) {
                let index = (row * cols + col) as usize;
                let color = INVENTORY_ITEM_COLORS[index % INVENTORY_ITEM_COLORS.len()];
                let icon_w = (w * 3 / 5).max(4);
                let icon_h = (h * 3 / 5).max(4);
                let ix = x + (w - icon_w) / 2;
                let iy = y + (h - icon_h) / 2;
                frame.fill_rect(ix, iy, icon_w, icon_h, color);
                // Add a contrasting inner highlight so the icon isn't a flat block.
                let inner_w = icon_w / 2;
                let inner_h = icon_h / 2;
                frame.fill_rect(
                    ix + (icon_w - inner_w) / 2,
                    iy + (icon_h - inner_h) / 2,
                    inner_w,
                    inner_h,
                    [245, 245, 245],
                );
            }
        }
    }
    frame
}

// ---------------------------------------------------------------------------
// Text fixture (rendered with the built-in 5x7 glyph font)
// ---------------------------------------------------------------------------

/// Render `text` with the built-in 5x7 font at scale 3 into a high-contrast
/// synthetic frame suitable for `GlyphOcrEngine` tests.
pub fn synthetic_text_frame(text: &str) -> RgbFrame {
    synthetic_text_frame_scaled(text, 3)
}

/// Same as [`synthetic_text_frame`] with an explicit integer pixel scale.
pub fn synthetic_text_frame_scaled(text: &str, scale: u32) -> RgbFrame {
    render_text_frame(text, scale, 12, [238, 240, 246], [12, 16, 24])
}

// ---------------------------------------------------------------------------
// Multi-token scene fixture
// ---------------------------------------------------------------------------

pub const MULTI_TOKEN_WIDTH: u32 = 480;
pub const MULTI_TOKEN_HEIGHT: u32 = 270;
/// Distinct saturated token colors used by [`synthetic_multi_token_scene`].
pub const MULTI_TOKEN_COLORS: [[u8; 3]; 6] = [
    [245, 184, 32], // honey gold
    [48, 128, 240], // pollen blue
    [48, 204, 112], // nectar green
    [235, 48, 48],  // special red
    [170, 80, 235], // rare purple
    [255, 120, 20], // hazard orange
];

fn ping_pong(value: i32, max: i32) -> i32 {
    if max <= 0 {
        return 0;
    }
    let period = max * 2;
    let v = value.rem_euclid(period);
    if v <= max {
        v
    } else {
        period - v
    }
}

/// Deterministic multi-token field scene with six distinct colored tokens
/// drifting on smooth ping-pong paths. Useful for tracker and calibrated CV
/// tests across frames.
pub fn synthetic_multi_token_scene(tick: u32) -> RgbFrame {
    let mut frame = RgbFrame::filled(MULTI_TOKEN_WIDTH, MULTI_TOKEN_HEIGHT, [12, 24, 18]);
    frame.fill_rect(0, 210, MULTI_TOKEN_WIDTH, 60, [22, 44, 30]);
    let t = tick as i32;
    let tokens: [(i32, i32, i32); 6] = [
        (70 + ping_pong(t, 140), 60 + ping_pong(t / 2, 30), 10),
        (260 + ping_pong(t + 40, 120), 90 + ping_pong(t / 3, 25), 9),
        (
            130 + ping_pong(t * 2 + 10, 100),
            160 + ping_pong(t / 2 + 4, 20),
            9,
        ),
        (
            360 + ping_pong(t + 70, 70),
            150 + ping_pong(t / 2 + 9, 28),
            8,
        ),
        (
            210 + ping_pong(t * 2 + 30, 80),
            40 + ping_pong(t / 4, 20),
            10,
        ),
        (
            400 + ping_pong(t + 15, 50),
            70 + ping_pong(t / 3 + 12, 35),
            9,
        ),
    ];
    for (index, (cx, cy, radius)) in tokens.iter().enumerate() {
        frame.fill_circle(*cx, *cy, *radius, MULTI_TOKEN_COLORS[index]);
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::ColorBlobDetector;
    use crate::Detector;

    #[test]
    fn demo_scene_contains_four_token_classes() {
        let detector = ColorBlobDetector::new(ColorBlobDetector::demo_classes());
        for tick in [0, 1, 7, 25, 79, 200] {
            let detections = detector.detect(&demo_scene(tick));
            assert!(detections.len() >= 4, "tick {tick}: {detections:?}");
            for class_id in ["pollen", "nectar", "honey", "precision"] {
                assert!(
                    detections.iter().any(|d| d.class_id == class_id),
                    "tick {tick} missing {class_id}"
                );
            }
        }
    }

    #[test]
    fn m0_demo_scene_and_synthetic_scene_are_unchanged() {
        assert_eq!(DEMO_WIDTH, 320);
        assert_eq!(DEMO_HEIGHT, 200);
        let frame = demo_scene(0);
        assert_eq!(frame.width(), 320);
        assert_eq!(frame.height(), 200);
        assert_eq!(frame.pixel(0, 0), [12, 28, 20]);
        assert_eq!(frame.pixel(0, 180), [24, 56, 36]);
        assert_eq!(frame.pixel(70, 60), [235, 48, 48]);
        let mut scene = SyntheticScene::new();
        assert_eq!(scene.tick(), 0);
        assert_eq!(scene.next_frame(), demo_scene(0));
        assert_eq!(scene.tick(), 1);
        assert_eq!(scene.frame_at(7), demo_scene(7));
    }

    #[test]
    fn synthetic_fixtures_have_documented_geometry() {
        let backpack = synthetic_backpack_frame(50.0);
        assert_eq!(backpack.width(), BACKPACK_FRAME_WIDTH);
        assert_eq!(backpack.height(), BACKPACK_FRAME_HEIGHT);
        assert_eq!(backpack.pixel(232, 160), BACKPACK_FILL_COLOR);
        assert_eq!(backpack.pixel(232, 80), BACKPACK_TRACK_COLOR);

        let quest = synthetic_quest_scroll_frame(0.5, 3);
        assert_eq!(quest.width(), QUEST_FRAME_WIDTH);
        assert_eq!(quest.height(), QUEST_FRAME_HEIGHT);

        let geometry = memory_match_geometry(4, 3);
        let board = synthetic_memory_match_frame(4, 3, &[(0, 0), (2, 1)]);
        assert_eq!(board.width(), geometry.frame_width());
        assert_eq!(board.height(), geometry.frame_height());
        // Tile (1,1) is closed; its 2px border is drawn in the border colour.
        let tile = geometry.tile_bbox(1, 1);
        assert_eq!(
            board.pixel(tile.x as u32 + 1, tile.y as u32 + 1),
            MEMORY_MATCH_CLOSED_BORDER
        );

        let inventory = synthetic_inventory_frame(4, 4, &[(1, 2)]);
        assert_eq!(inventory.width(), INVENTORY_FRAME_WIDTH);
        assert_eq!(inventory.height(), INVENTORY_FRAME_HEIGHT);

        let text = synthetic_text_frame("42%");
        assert!(text.width() > 40 && text.height() > 30);

        let multi = synthetic_multi_token_scene(0);
        assert_eq!(multi.width(), MULTI_TOKEN_WIDTH);
        assert_eq!(multi.height(), MULTI_TOKEN_HEIGHT);
    }

    #[test]
    fn multi_token_scene_contains_six_distinct_colored_tokens() {
        let detector = ColorBlobDetector::new(
            MULTI_TOKEN_COLORS
                .iter()
                .enumerate()
                .map(|(i, color)| crate::BlobClass {
                    class_id: format!("token_{i}"),
                    label: format!("Token {i}"),
                    kind: nectarpilot_core::TokenKind::Special,
                    ranges: vec![crate::RgbRange::new(
                        [
                            color[0].saturating_sub(8),
                            color[1].saturating_sub(8),
                            color[2].saturating_sub(8),
                        ],
                        [
                            color[0].saturating_add(8),
                            color[1].saturating_add(8),
                            color[2].saturating_add(8),
                        ],
                    )],
                    min_area: 20,
                    max_area: None,
                    confidence: 0.9,
                })
                .collect(),
        );
        for tick in [0, 1, 5, 17, 63, 200] {
            let detections = detector.detect(&synthetic_multi_token_scene(tick));
            assert_eq!(detections.len(), 6, "tick {tick}: {detections:?}");
        }
    }
}
