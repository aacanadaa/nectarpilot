//! Zero-dependency calibrated computer-vision fallback: HSV/RGB multi-class
//! blob detection with morphological noise cleanup, plus normalized
//! cross-correlation template matching.

use crate::decoders::{bbox_iou, nms_per_class};
use crate::frame::RgbFrame;
use crate::frame_pool::rgb_to_hsv;
use crate::Detector;
use nectarpilot_core::{BoundingBox, Detection, Point, TokenKind};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Inclusive HSV range. Hue is in `0..360`; saturation/value in `0..1`.
/// When `h_min > h_max` the hue range wraps around 0 degrees (red hues).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HsvRange {
    pub h_min: f32,
    pub h_max: f32,
    pub s_min: f32,
    pub s_max: f32,
    pub v_min: f32,
    pub v_max: f32,
}

impl HsvRange {
    pub const fn new(
        h_min: f32,
        h_max: f32,
        s_min: f32,
        s_max: f32,
        v_min: f32,
        v_max: f32,
    ) -> Self {
        Self {
            h_min,
            h_max,
            s_min,
            s_max,
            v_min,
            v_max,
        }
    }

    /// Whether `hsv` (`[h, s, v]`) falls inside this range.
    pub fn contains(&self, hsv: [f32; 3]) -> bool {
        let [h, s, v] = hsv;
        if s < self.s_min || s > self.s_max || v < self.v_min || v > self.v_max {
            return false;
        }
        let h = h.rem_euclid(360.0);
        let h_min = self.h_min.rem_euclid(360.0);
        let h_max = self.h_max.rem_euclid(360.0);
        if h_min <= h_max {
            h >= h_min && h <= h_max
        } else {
            // Wrap-around range such as 340..=20.
            h >= h_min || h <= h_max
        }
    }

    pub fn matches_rgb(&self, rgb: [u8; 3]) -> bool {
        self.contains(rgb_to_hsv(rgb))
    }
}

/// One calibrated blob class described by HSV ranges (preferred) and/or raw
/// RGB ranges.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HsvColorClass {
    pub class_id: String,
    pub label: String,
    pub kind: TokenKind,
    pub hsv_ranges: Vec<HsvRange>,
    pub rgb_ranges: Vec<crate::color::RgbRange>,
    pub min_area: u32,
    pub max_area: Option<u32>,
    pub confidence: f32,
}

impl HsvColorClass {
    pub fn new(
        class_id: impl Into<String>,
        label: impl Into<String>,
        kind: TokenKind,
        hsv_ranges: Vec<HsvRange>,
    ) -> Self {
        Self {
            class_id: class_id.into(),
            label: label.into(),
            kind,
            hsv_ranges,
            rgb_ranges: Vec::new(),
            min_area: 8,
            max_area: None,
            confidence: 0.85,
        }
    }

    pub fn with_rgb_ranges(mut self, rgb_ranges: Vec<crate::color::RgbRange>) -> Self {
        self.rgb_ranges = rgb_ranges;
        self
    }

    pub fn with_min_area(mut self, min_area: u32) -> Self {
        self.min_area = min_area;
        self
    }

    pub fn with_max_area(mut self, max_area: Option<u32>) -> Self {
        self.max_area = max_area;
        self
    }

    pub fn with_confidence(mut self, confidence: f32) -> Self {
        self.confidence = confidence;
        self
    }

    fn matches(&self, hsv: [f32; 3], rgb: [u8; 3]) -> bool {
        if self.hsv_ranges.iter().any(|range| range.contains(hsv)) {
            return true;
        }
        self.rgb_ranges.iter().any(|range| {
            rgb[0] >= range.min[0]
                && rgb[0] <= range.max[0]
                && rgb[1] >= range.min[1]
                && rgb[1] <= range.max[1]
                && rgb[2] >= range.min[2]
                && rgb[2] <= range.max[2]
        })
    }
}

/// Binary morphology applied to each class mask before connected components.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MorphologyConfig {
    pub erode_iterations: u8,
    pub dilate_iterations: u8,
}

impl Default for MorphologyConfig {
    fn default() -> Self {
        Self {
            erode_iterations: 1,
            dilate_iterations: 1,
        }
    }
}

impl MorphologyConfig {
    pub fn none() -> Self {
        Self {
            erode_iterations: 0,
            dilate_iterations: 0,
        }
    }

    pub fn opening() -> Self {
        Self::default()
    }
}

fn morph_erode(mask: &mut [bool], width: usize, height: usize) {
    let source = mask.to_vec();
    for y in 0..height {
        for x in 0..width {
            let index = y * width + x;
            if !source[index] {
                mask[index] = false;
                continue;
            }
            let mut keep = true;
            'neighbors: for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;
                    if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32 {
                        keep = false;
                        break 'neighbors;
                    }
                    if !source[ny as usize * width + nx as usize] {
                        keep = false;
                        break 'neighbors;
                    }
                }
            }
            mask[index] = keep;
        }
    }
}

fn morph_dilate(mask: &mut [bool], width: usize, height: usize) {
    let source = mask.to_vec();
    for y in 0..height {
        for x in 0..width {
            let index = y * width + x;
            let mut on = source[index];
            if !on {
                'neighbors: for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = x as i32 + dx;
                        let ny = y as i32 + dy;
                        if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32 {
                            continue;
                        }
                        if source[ny as usize * width + nx as usize] {
                            on = true;
                            break 'neighbors;
                        }
                    }
                }
            }
            mask[index] = on;
        }
    }
}

fn apply_morphology(mask: &mut [bool], width: usize, height: usize, config: MorphologyConfig) {
    for _ in 0..config.erode_iterations {
        morph_erode(mask, width, height);
    }
    for _ in 0..config.dilate_iterations {
        morph_dilate(mask, width, height);
    }
}

/// A single template image for [`TemplateMatcher`].
#[derive(Debug, Clone)]
pub struct Template {
    pub class_id: String,
    pub label: String,
    pub kind: TokenKind,
    pub width: u32,
    pub height: u32,
    gray: Vec<f32>,
    mean: f32,
    norm: f32,
}

/// Raw template match candidate before conversion to [`Detection`].
#[derive(Debug, Clone, PartialEq)]
pub struct TemplateMatch {
    pub class_id: String,
    pub label: String,
    pub kind: TokenKind,
    pub score: f32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

fn frame_gray(frame: &RgbFrame) -> Vec<f32> {
    let mut gray = Vec::with_capacity((frame.width() * frame.height()) as usize);
    for y in 0..frame.height() {
        for x in 0..frame.width() {
            gray.push(crate::frame_pool::rgb_to_gray(frame.pixel(x, y)) as f32 / 255.0);
        }
    }
    gray
}

/// Normalized cross-correlation template matcher (pure Rust, no dependencies).
#[derive(Debug, Clone)]
pub struct TemplateMatcher {
    templates: Vec<Template>,
    threshold: f32,
    stride: usize,
    max_matches: usize,
}

impl TemplateMatcher {
    pub fn new(threshold: f32) -> Self {
        Self {
            templates: Vec::new(),
            threshold: threshold.clamp(-1.0, 1.0),
            stride: 1,
            max_matches: 128,
        }
    }

    pub fn with_stride(mut self, stride: usize) -> Self {
        self.stride = stride.max(1);
        self
    }

    pub fn with_max_matches(mut self, max_matches: usize) -> Self {
        self.max_matches = max_matches.max(1);
        self
    }

    pub fn threshold(&self) -> f32 {
        self.threshold
    }

    pub fn template_count(&self) -> usize {
        self.templates.len()
    }

    pub fn templates(&self) -> &[Template] {
        &self.templates
    }

    /// Add a template image (typically a cropped icon from a synthetic or
    /// clean-room asset). Constant-color templates have no gradient and never
    /// match (NCC undefined).
    pub fn add_template(
        &mut self,
        class_id: impl Into<String>,
        label: impl Into<String>,
        kind: TokenKind,
        template: &RgbFrame,
    ) {
        let gray = frame_gray(template);
        let n = gray.len() as f32;
        let mean = gray.iter().sum::<f32>() / n;
        let variance = gray.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>();
        self.templates.push(Template {
            class_id: class_id.into(),
            label: label.into(),
            kind,
            width: template.width(),
            height: template.height(),
            gray,
            mean,
            // Treat tiny floating-point residue on flat templates as zero
            // variance so they never produce spurious correlations.
            norm: if variance <= 1e-8 {
                0.0
            } else {
                variance.sqrt()
            },
        });
    }

    pub fn with_template(
        mut self,
        class_id: impl Into<String>,
        label: impl Into<String>,
        kind: TokenKind,
        template: &RgbFrame,
    ) -> Self {
        self.add_template(class_id, label, kind, template);
        self
    }

    fn score_at(template: &Template, gray: &[f32], frame_width: usize, x: usize, y: usize) -> f32 {
        if template.norm <= 1e-4 {
            return 0.0;
        }
        let tw = template.width as usize;
        let th = template.height as usize;
        let n = (tw * th) as f32;
        let mut sum_s = 0.0f32;
        let mut sum_s2 = 0.0f32;
        let mut sum_st = 0.0f32;
        // NCC = (Σst - Σs·Σt/n) / (sqrt(Σs² - (Σs)²/n) · sqrt(Σt² - (Σt)²/n))
        let sum_t = template.mean * n;
        for ty in 0..th {
            let frame_row = (y + ty) * frame_width + x;
            let template_row = ty * tw;
            for tx in 0..tw {
                let s = gray[frame_row + tx];
                let t = template.gray[template_row + tx];
                sum_s += s;
                sum_s2 += s * s;
                sum_st += s * t;
            }
        }
        let numerator = sum_st - sum_s * sum_t / n;
        let var_s = sum_s2 - sum_s * sum_s / n;
        if var_s <= 1e-9 {
            return 0.0;
        }
        let denominator = var_s.sqrt() * template.norm;
        if denominator <= 1e-9 {
            0.0
        } else {
            (numerator / denominator).clamp(-1.0, 1.0)
        }
    }

    /// Best match position/score for each template, without thresholding.
    pub fn best_matches(&self, frame: &RgbFrame) -> Vec<TemplateMatch> {
        let frame_width = frame.width() as usize;
        let frame_height = frame.height() as usize;
        let gray = frame_gray(frame);
        let mut out = Vec::new();
        for template in &self.templates {
            let tw = template.width as usize;
            let th = template.height as usize;
            if tw == 0 || th == 0 || tw > frame_width || th > frame_height {
                continue;
            }
            let mut best: Option<(f32, usize, usize)> = None;
            let mut y = 0usize;
            while y + th <= frame_height {
                let mut x = 0usize;
                while x + tw <= frame_width {
                    let score = Self::score_at(template, &gray, frame_width, x, y);
                    if best.map(|(s, _, _)| score > s).unwrap_or(true) {
                        best = Some((score, x, y));
                    }
                    x += self.stride;
                }
                y += self.stride;
            }
            if let Some((score, x, y)) = best {
                out.push(TemplateMatch {
                    class_id: template.class_id.clone(),
                    label: template.label.clone(),
                    kind: template.kind,
                    score,
                    x: x as u32,
                    y: y as u32,
                    width: template.width,
                    height: template.height,
                });
            }
        }
        out
    }

    /// Find all template occurrences at or above `threshold`, suppressing
    /// overlapping candidate windows per template.
    pub fn match_frame(&self, frame: &RgbFrame) -> Vec<Detection> {
        let frame_width = frame.width() as usize;
        let frame_height = frame.height() as usize;
        let gray = frame_gray(frame);
        let mut detections: Vec<Detection> = Vec::new();
        for template in &self.templates {
            let tw = template.width as usize;
            let th = template.height as usize;
            if tw == 0 || th == 0 || tw > frame_width || th > frame_height {
                continue;
            }
            let mut candidates: Vec<(f32, usize, usize)> = Vec::new();
            let mut y = 0usize;
            while y + th <= frame_height {
                let mut x = 0usize;
                while x + tw <= frame_width {
                    let score = Self::score_at(template, &gray, frame_width, x, y);
                    if score >= self.threshold {
                        candidates.push((score, x, y));
                    }
                    x += self.stride;
                }
                y += self.stride;
            }
            candidates.sort_by(|a, b| {
                b.0.total_cmp(&a.0)
                    .then_with(|| a.1.cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            let mut kept_boxes: Vec<BoundingBox> = Vec::new();
            for (score, x, y) in candidates {
                let bbox = BoundingBox::new(x as f32, y as f32, tw as f32, th as f32);
                let overlaps = kept_boxes
                    .iter()
                    .any(|existing| bbox_iou(existing, &bbox) > 0.3);
                if overlaps {
                    continue;
                }
                kept_boxes.push(bbox);
                detections.push(Detection {
                    class_id: template.class_id.clone(),
                    label: template.label.clone(),
                    kind: template.kind,
                    confidence: score.clamp(0.0, 1.0),
                    bbox,
                    centroid: bbox.center(),
                    area_px: (tw * th) as u32,
                });
                if detections.len() >= self.max_matches {
                    break;
                }
            }
            if detections.len() >= self.max_matches {
                break;
            }
        }
        detections.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        detections.truncate(self.max_matches);
        detections
    }
}

/// Multi-class calibrated color-blob detector with optional template matching.
/// This is the zero-dependency fallback when no ONNX model is installed.
#[derive(Debug, Clone)]
pub struct CalibratedCvDetector {
    classes: Vec<HsvColorClass>,
    morphology: MorphologyConfig,
    max_detections: usize,
    min_confidence: f32,
    template_matcher: Option<TemplateMatcher>,
}

impl CalibratedCvDetector {
    pub fn new(classes: Vec<HsvColorClass>) -> Self {
        Self {
            classes,
            morphology: MorphologyConfig::default(),
            max_detections: 256,
            min_confidence: 0.0,
            template_matcher: None,
        }
    }

    pub fn with_morphology(mut self, morphology: MorphologyConfig) -> Self {
        self.morphology = morphology;
        self
    }

    pub fn with_max_detections(mut self, max_detections: usize) -> Self {
        self.max_detections = max_detections.max(1);
        self
    }

    pub fn with_min_confidence(mut self, min_confidence: f32) -> Self {
        self.min_confidence = min_confidence.clamp(0.0, 1.0);
        self
    }

    pub fn with_template_matcher(mut self, matcher: TemplateMatcher) -> Self {
        self.template_matcher = Some(matcher);
        self
    }

    pub fn classes(&self) -> &[HsvColorClass] {
        &self.classes
    }

    pub fn morphology(&self) -> MorphologyConfig {
        self.morphology
    }

    /// Run HSV/RGB blob detection only.
    pub fn detect_color_blobs(&self, frame: &RgbFrame) -> Vec<Detection> {
        let width = frame.width() as usize;
        let height = frame.height() as usize;
        let pixel_count = width * height;
        let mut hsv_map = Vec::with_capacity(pixel_count);
        for y in 0..height {
            for x in 0..width {
                hsv_map.push(rgb_to_hsv(frame.pixel(x as u32, y as u32)));
            }
        }
        let mut detections = Vec::new();
        for class in &self.classes {
            let mut mask = vec![false; pixel_count];
            for y in 0..height {
                for x in 0..width {
                    let index = y * width + x;
                    let rgb = frame.pixel(x as u32, y as u32);
                    mask[index] = class.matches(hsv_map[index], rgb);
                }
            }
            apply_morphology(&mut mask, width, height, self.morphology);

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
                let mut sum_x = 0u64;
                let mut sum_y = 0u64;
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
                let confidence = class.confidence.clamp(0.0, 1.0);
                if confidence < self.min_confidence {
                    continue;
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
                    confidence,
                    bbox,
                    centroid,
                    area_px: area,
                });
            }
        }
        detections.sort_by(|a, b| {
            b.confidence
                .total_cmp(&a.confidence)
                .then_with(|| b.area_px.cmp(&a.area_px))
                .then_with(|| a.bbox.x.total_cmp(&b.bbox.x))
                .then_with(|| a.bbox.y.total_cmp(&b.bbox.y))
        });
        detections.truncate(self.max_detections);
        detections
    }

    /// Run template matching only.
    pub fn detect_templates(&self, frame: &RgbFrame) -> Vec<Detection> {
        match &self.template_matcher {
            Some(matcher) => matcher
                .match_frame(frame)
                .into_iter()
                .filter(|d| d.confidence >= self.min_confidence)
                .take(self.max_detections)
                .collect(),
            None => Vec::new(),
        }
    }
}

impl Detector for CalibratedCvDetector {
    fn detect(&self, frame: &RgbFrame) -> Vec<Detection> {
        let mut combined = self.detect_color_blobs(frame);
        combined.extend(self.detect_templates(frame));
        nms_per_class(combined, 0.45, self.max_detections)
    }
}

/// Convenience helper: create a typical saturated-token HSV class.
pub fn saturated_class(
    class_id: &str,
    label: &str,
    kind: TokenKind,
    h_min: f32,
    h_max: f32,
) -> HsvColorClass {
    HsvColorClass::new(
        class_id,
        label,
        kind,
        vec![HsvRange::new(h_min, h_max, 0.45, 1.0, 0.35, 1.0)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic::{synthetic_multi_token_scene, MULTI_TOKEN_COLORS};

    #[test]
    fn hsv_range_matches_wraparound_and_bounds() {
        let red = HsvRange::new(340.0, 20.0, 0.5, 1.0, 0.4, 1.0);
        assert!(red.contains([350.0, 0.8, 0.8]));
        assert!(red.contains([0.0, 0.8, 0.8]));
        assert!(red.contains([10.0, 0.8, 0.8]));
        assert!(!red.contains([120.0, 0.8, 0.8]));
        assert!(!red.contains([0.0, 0.2, 0.8]));
        assert!(!red.contains([0.0, 0.8, 0.1]));
        assert!(red.matches_rgb([235, 48, 48]));
        assert!(!red.matches_rgb([48, 128, 240]));

        let green = HsvRange::new(100.0, 140.0, 0.4, 1.0, 0.3, 1.0);
        assert!(green.contains([120.0, 0.9, 0.9]));
        assert!(!green.contains([300.0, 0.9, 0.9]));
    }

    #[test]
    fn calibrated_detector_finds_multiclass_blobs_and_removes_noise() {
        let mut frame = RgbFrame::filled(120, 100, [12, 16, 20]);
        // Red rectangle 12x10 (area 120) and blue rectangle 10x8 (area 80).
        frame.fill_rect(20, 20, 12, 10, [235, 48, 48]);
        frame.fill_rect(80, 60, 10, 8, [48, 128, 240]);
        // Isolated 1px noise of both colors should be removed by morphology.
        for (x, y) in [(60u32, 10u32), (61, 12), (5, 90), (100, 20), (110, 95)] {
            frame.set_pixel(x, y, [235, 48, 48]);
        }
        for (x, y) in [(70u32, 15u32), (71, 17), (10, 10)] {
            frame.set_pixel(x, y, [48, 128, 240]);
        }
        let classes = vec![
            HsvColorClass::new(
                "honey",
                "Gold honey token",
                TokenKind::Honey,
                vec![HsvRange::new(340.0, 25.0, 0.45, 1.0, 0.35, 1.0)],
            )
            .with_min_area(20)
            .with_confidence(0.88),
            HsvColorClass::new(
                "pollen",
                "Blue pollen token",
                TokenKind::Pollen,
                vec![HsvRange::new(200.0, 230.0, 0.45, 1.0, 0.35, 1.0)],
            )
            .with_min_area(20)
            .with_confidence(0.86),
        ];
        let detector = CalibratedCvDetector::new(classes);
        let detections = detector.detect(&frame);
        assert_eq!(detections.len(), 2, "{detections:?}");
        let red = detections.iter().find(|d| d.class_id == "honey").unwrap();
        assert_eq!(red.kind, TokenKind::Honey);
        assert_eq!(
            red.area_px, 120,
            "morphology must restore blob shape exactly"
        );
        assert!((red.confidence - 0.88).abs() < 1e-6);
        assert!((red.bbox.x - 20.0).abs() < 1e-6);
        assert!((red.bbox.y - 20.0).abs() < 1e-6);
        assert!((red.bbox.width - 12.0).abs() < 1e-6);
        assert!((red.bbox.height - 10.0).abs() < 1e-6);
        let blue = detections.iter().find(|d| d.class_id == "pollen").unwrap();
        assert_eq!(blue.area_px, 80);
        assert_eq!(blue.kind, TokenKind::Pollen);

        // Without morphology the isolated noise pixels would appear as extra
        // blobs when min_area is low enough; with default opening they vanish.
        let raw_detector = CalibratedCvDetector::new(vec![HsvColorClass::new(
            "honey",
            "Gold honey token",
            TokenKind::Honey,
            vec![HsvRange::new(340.0, 25.0, 0.45, 1.0, 0.35, 1.0)],
        )
        .with_min_area(1)])
        .with_morphology(MorphologyConfig::none());
        assert!(raw_detector.detect(&frame).len() > 2);
    }

    #[test]
    fn calibrated_detector_respects_rgb_ranges_caps_and_confidence() {
        let mut frame = RgbFrame::filled(80, 60, [0, 0, 0]);
        frame.fill_rect(5, 5, 8, 8, [255, 0, 0]);
        frame.fill_rect(30, 5, 8, 8, [255, 0, 0]);
        frame.fill_rect(55, 5, 8, 8, [255, 0, 0]);
        let rgb_class = HsvColorClass::new("pure_red", "Pure red", TokenKind::Special, Vec::new())
            .with_rgb_ranges(vec![crate::RgbRange::new([240, 0, 0], [255, 10, 10])])
            .with_min_area(16);
        let detector = CalibratedCvDetector::new(vec![rgb_class])
            .with_max_detections(2)
            .with_min_confidence(0.5);
        assert_eq!(detector.detect(&frame).len(), 2);

        // Raising the confidence floor filters the class out entirely.
        let picky = CalibratedCvDetector::new(vec![HsvColorClass::new(
            "pure_red",
            "Pure red",
            TokenKind::Special,
            Vec::new(),
        )
        .with_rgb_ranges(vec![crate::RgbRange::new([240, 0, 0], [255, 10, 10])])
        .with_confidence(0.2)])
        .with_min_confidence(0.5);
        assert!(picky.detect(&frame).is_empty());
    }

    fn patterned_template() -> RgbFrame {
        let mut template = RgbFrame::filled(10, 8, [25, 25, 25]);
        template.fill_rect(1, 1, 3, 2, [240, 240, 240]);
        template.fill_rect(5, 2, 4, 1, [180, 180, 180]);
        template.fill_rect(2, 4, 5, 3, [90, 90, 90]);
        template.set_pixel(7, 6, [255, 255, 255]);
        template.set_pixel(0, 6, [200, 200, 200]);
        template
    }

    #[test]
    fn template_matcher_finds_embedded_pattern_with_ncc() {
        let template = patterned_template();
        let mut frame = RgbFrame::filled(80, 60, [15, 15, 15]);
        let (tx, ty) = (32u32, 18u32);
        for y in 0..template.height() {
            for x in 0..template.width() {
                frame.set_pixel(tx + x, ty + y, template.pixel(x, y));
            }
        }
        let matcher = TemplateMatcher::new(0.9).with_template(
            "gift",
            "Gift icon",
            TokenKind::Special,
            &template,
        );
        assert_eq!(matcher.template_count(), 1);
        let detections = matcher.match_frame(&frame);
        assert_eq!(detections.len(), 1, "{detections:?}");
        let det = &detections[0];
        assert_eq!(det.class_id, "gift");
        assert_eq!(det.kind, TokenKind::Special);
        assert!((det.bbox.x - tx as f32).abs() < 1e-6, "{det:?}");
        assert!((det.bbox.y - ty as f32).abs() < 1e-6, "{det:?}");
        assert!((det.bbox.width - 10.0).abs() < 1e-6);
        assert!((det.bbox.height - 8.0).abs() < 1e-6);
        assert!(det.confidence > 0.999, "{}", det.confidence);

        // No matching content -> no detections.
        let blank = RgbFrame::filled(80, 60, [15, 15, 15]);
        assert!(matcher.match_frame(&blank).is_empty());

        // best_matches returns raw score/location even below threshold.
        let best = matcher.best_matches(&frame);
        assert_eq!(best.len(), 1);
        assert_eq!((best[0].x, best[0].y), (tx, ty));
        assert!(best[0].score > 0.999);

        // A constant template cannot be matched (zero variance -> score 0).
        let flat = RgbFrame::filled(6, 6, [100, 100, 100]);
        let flat_matcher =
            TemplateMatcher::new(0.1).with_template("flat", "Flat", TokenKind::Unknown, &flat);
        assert!(flat_matcher.match_frame(&frame).is_empty());
        assert!(flat_matcher
            .best_matches(&frame)
            .iter()
            .all(|m| m.score == 0.0));

        // Template larger than the frame is skipped safely.
        let big = RgbFrame::filled(200, 200, [1, 1, 1]);
        let big_matcher =
            TemplateMatcher::new(0.5).with_template("big", "Big", TokenKind::Unknown, &big);
        assert!(big_matcher.match_frame(&frame).is_empty());
    }

    #[test]
    fn calibrated_detector_combines_color_and_template_matches() {
        let mut frame = RgbFrame::filled(100, 80, [10, 12, 16]);
        frame.fill_rect(10, 10, 10, 10, [235, 48, 48]);
        let template = patterned_template();
        for y in 0..template.height() {
            for x in 0..template.width() {
                frame.set_pixel(60 + x, 40 + y, template.pixel(x, y));
            }
        }
        let class = HsvColorClass::new(
            "red",
            "Red",
            TokenKind::Special,
            vec![HsvRange::new(340.0, 25.0, 0.45, 1.0, 0.35, 1.0)],
        );
        let matcher =
            TemplateMatcher::new(0.9).with_template("icon", "Icon", TokenKind::Special, &template);
        let detector = CalibratedCvDetector::new(vec![class]).with_template_matcher(matcher);
        let detections = detector.detect(&frame);
        assert_eq!(detections.len(), 2, "{detections:?}");
        assert!(detections.iter().any(|d| d.class_id == "red"));
        assert!(detections.iter().any(|d| d.class_id == "icon"));
        assert_eq!(detector.detect_templates(&frame).len(), 1);
        // Max detections caps combined output.
        let capped = detector.clone().with_max_detections(1);
        assert_eq!(capped.detect(&frame).len(), 1);
    }

    #[test]
    fn calibrated_detector_tracks_all_six_multi_token_colors() {
        let classes: Vec<HsvColorClass> = MULTI_TOKEN_COLORS
            .iter()
            .enumerate()
            .map(|(index, color)| {
                let hsv = rgb_to_hsv(*color);
                HsvColorClass::new(
                    format!("token_{index}"),
                    format!("Token {index}"),
                    TokenKind::Special,
                    vec![HsvRange::new(
                        (hsv[0] - 12.0).rem_euclid(360.0),
                        (hsv[0] + 12.0).rem_euclid(360.0),
                        0.45,
                        1.0,
                        0.3,
                        1.0,
                    )],
                )
                .with_min_area(30)
            })
            .collect();
        let detector = CalibratedCvDetector::new(classes);
        for tick in [0, 1, 5, 17, 63] {
            let detections = detector.detect(&synthetic_multi_token_scene(tick));
            assert_eq!(detections.len(), 6, "tick {tick}: {detections:?}");
        }
    }
}
