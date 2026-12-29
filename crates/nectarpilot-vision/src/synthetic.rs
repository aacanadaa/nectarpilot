use crate::frame::RgbFrame;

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
}
