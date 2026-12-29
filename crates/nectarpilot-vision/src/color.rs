use crate::frame::RgbFrame;
use nectarpilot_core::{BoundingBox, Detection, Point, TokenKind};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbRange {
    pub min: [u8; 3],
    pub max: [u8; 3],
}

impl RgbRange {
    pub const fn new(min: [u8; 3], max: [u8; 3]) -> Self {
        Self { min, max }
    }

    fn contains(&self, color: [u8; 3]) -> bool {
        color[0] >= self.min[0]
            && color[0] <= self.max[0]
            && color[1] >= self.min[1]
            && color[1] <= self.max[1]
            && color[2] >= self.min[2]
            && color[2] <= self.max[2]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlobClass {
    pub class_id: String,
    pub label: String,
    pub kind: TokenKind,
    pub ranges: Vec<RgbRange>,
    pub min_area: u32,
    pub max_area: Option<u32>,
    pub confidence: f32,
}

/// Dependency-free color-blob baseline detector used in the M0 scaffold and
/// as a deterministic fallback when no ONNX model is installed.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorBlobDetector {
    classes: Vec<BlobClass>,
    max_detections: usize,
}

impl ColorBlobDetector {
    pub fn new(classes: Vec<BlobClass>) -> Self {
        Self {
            classes,
            max_detections: 256,
        }
    }

    pub fn with_max_detections(mut self, max_detections: usize) -> Self {
        self.max_detections = max_detections.max(1);
        self
    }

    pub fn classes(&self) -> &[BlobClass] {
        &self.classes
    }

    /// Baseline color ranges used by the demo scene and CLI simulation.
    /// Production profiles are expected to replace or augment these with
    /// trained detectors and calibrated color ranges per capture pipeline.
    pub fn demo_classes() -> Vec<BlobClass> {
        vec![
            BlobClass {
                class_id: "pollen".to_owned(),
                label: "Blue pollen token".to_owned(),
                kind: TokenKind::Pollen,
                ranges: vec![RgbRange::new([0, 80, 160], [120, 200, 255])],
                min_area: 20,
                max_area: None,
                confidence: 0.86,
            },
            BlobClass {
                class_id: "nectar".to_owned(),
                label: "Green nectar token".to_owned(),
                kind: TokenKind::Nectar,
                ranges: vec![RgbRange::new([0, 140, 40], [130, 255, 160])],
                min_area: 20,
                max_area: None,
                confidence: 0.84,
            },
            BlobClass {
                class_id: "honey".to_owned(),
                label: "Gold honey token".to_owned(),
                kind: TokenKind::Honey,
                ranges: vec![RgbRange::new([180, 130, 0], [255, 230, 120])],
                min_area: 20,
                max_area: None,
                confidence: 0.88,
            },
            BlobClass {
                class_id: "precision".to_owned(),
                label: "Red precision target".to_owned(),
                kind: TokenKind::Special,
                ranges: vec![RgbRange::new([150, 0, 0], [255, 100, 100])],
                min_area: 20,
                max_area: None,
                confidence: 0.92,
            },
        ]
    }

    pub fn detect_all(&self, frame: &RgbFrame) -> Vec<Detection> {
        let width = frame.width() as usize;
        let height = frame.height() as usize;
        let pixel_count = width * height;
        let mut detections = Vec::new();

        for class in &self.classes {
            let mut mask = vec![false; pixel_count];
            for y in 0..height {
                for x in 0..width {
                    let color = frame.pixel(x as u32, y as u32);
                    if class.ranges.iter().any(|range| range.contains(color)) {
                        mask[y * width + x] = true;
                    }
                }
            }

            let mut visited = vec![false; pixel_count];
            let mut queue = VecDeque::new();

            for start in 0..pixel_count {
                if !mask[start] || visited[start] {
                    continue;
                }
                visited[start] = true;
                queue.clear();
                queue.push_back(start);

                let mut area: u32 = 0;
                let mut min_x = width;
                let mut min_y = height;
                let mut max_x = 0usize;
                let mut max_y = 0usize;
                let mut sum_x: u64 = 0;
                let mut sum_y: u64 = 0;

                while let Some(index) = queue.pop_front() {
                    let x = index % width;
                    let y = index / width;
                    area += 1;
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                    sum_x += x as u64;
                    sum_y += y as u64;

                    let neighbors = [
                        (x.wrapping_sub(1), y, x > 0),
                        (x + 1, y, x + 1 < width),
                        (x, y.wrapping_sub(1), y > 0),
                        (x, y + 1, y + 1 < height),
                    ];
                    for (nx, ny, valid) in neighbors {
                        if !valid {
                            continue;
                        }
                        let next = ny * width + nx;
                        if mask[next] && !visited[next] {
                            visited[next] = true;
                            queue.push_back(next);
                        }
                    }
                }

                if area < class.min_area {
                    continue;
                }
                if let Some(max_area) = class.max_area {
                    if area > max_area {
                        continue;
                    }
                }

                let bbox = BoundingBox::new(
                    min_x as f32,
                    min_y as f32,
                    (max_x - min_x + 1) as f32,
                    (max_y - min_y + 1) as f32,
                );
                let centroid = Point::new(sum_x as f32 / area as f32, sum_y as f32 / area as f32);
                detections.push(Detection {
                    class_id: class.class_id.clone(),
                    label: class.label.clone(),
                    kind: class.kind,
                    confidence: class.confidence.clamp(0.0, 1.0),
                    bbox,
                    centroid,
                    area_px: area,
                });
            }
        }

        detections.sort_by(|a, b| {
            b.confidence
                .partial_cmp(&a.confidence)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.area_px.cmp(&a.area_px))
                .then_with(|| a.bbox.x.total_cmp(&b.bbox.x))
                .then_with(|| a.bbox.y.total_cmp(&b.bbox.y))
        });
        detections.truncate(self.max_detections);
        detections
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_colored_blobs_with_centroid_and_bbox() {
        let mut frame = RgbFrame::filled(64, 64, [10, 20, 10]);
        frame.fill_rect(8, 8, 12, 10, [235, 48, 48]);
        frame.fill_rect(40, 40, 10, 10, [48, 128, 240]);
        let detector = ColorBlobDetector::new(ColorBlobDetector::demo_classes());
        let detections = detector.detect_all(&frame);
        assert_eq!(detections.len(), 2);

        let red = detections
            .iter()
            .find(|d| d.class_id == "precision")
            .unwrap();
        assert_eq!(red.kind, TokenKind::Special);
        assert_eq!(red.area_px, 120);
        assert!((red.centroid.x - 13.5).abs() < 1e-3);
        assert!((red.centroid.y - 12.5).abs() < 1e-3);
        assert!((red.bbox.width - 12.0).abs() < 1e-6);

        let blue = detections.iter().find(|d| d.class_id == "pollen").unwrap();
        assert_eq!(blue.kind, TokenKind::Pollen);
        assert_eq!(blue.area_px, 100);
        assert!((blue.centroid.x - 44.5).abs() < 1e-3);
    }

    #[test]
    fn respects_min_area_and_max_detections() {
        let mut frame = RgbFrame::filled(32, 32, [10, 20, 10]);
        frame.fill_rect(2, 2, 2, 2, [235, 48, 48]);
        frame.fill_rect(10, 10, 8, 8, [235, 48, 48]);
        let detector =
            ColorBlobDetector::new(ColorBlobDetector::demo_classes()).with_max_detections(1);
        let detections = detector.detect_all(&frame);
        assert_eq!(detections.len(), 1);
        assert_eq!(detections[0].area_px, 64);
    }
}
