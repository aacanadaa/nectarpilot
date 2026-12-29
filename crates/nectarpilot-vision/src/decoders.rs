//! Pure-Rust post-processors that turn raw inference tensors into structured
//! detections: YOLO/YOLOX/RT-DETR boxes, CenterNet keypoints, spatial heatmap
//! peaks and softmax tile classifications.

use crate::error::VisionError;
use crate::frame_pool::LetterboxTransform;
use crate::onnx::InferenceTensor;
use nectarpilot_core::{BoundingBox, Detection, Point, TokenCategory, TokenClass, TokenKind};

/// Resolved class metadata used to build [`Detection`] values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectionClass {
    pub class_id: String,
    pub label: String,
    pub kind: TokenKind,
}

impl DetectionClass {
    pub fn new(class_id: impl Into<String>, label: impl Into<String>, kind: TokenKind) -> Self {
        Self {
            class_id: class_id.into(),
            label: label.into(),
            kind,
        }
    }
}

impl From<TokenClass> for DetectionClass {
    fn from(class: TokenClass) -> Self {
        let meta = class.meta();
        Self {
            class_id: meta.id.to_owned(),
            label: meta.label.to_owned(),
            kind: token_class_to_kind(class),
        }
    }
}

/// Coarse [`TokenKind`] mapping for each of the 67 [`TokenClass`] values.
pub fn token_class_to_kind(class: TokenClass) -> TokenKind {
    use TokenClass as T;
    match class {
        T::Honey | T::HoneyMark => TokenKind::Honey,
        T::Pollen | T::PollenMark | T::PollenHaze => TokenKind::Pollen,
        T::Treat
        | T::RoyalJelly
        | T::Blueberry
        | T::Strawberry
        | T::Pineapple
        | T::SunflowerSeed
        | T::Ticket
        | T::Gumdrop => TokenKind::Nectar,
        T::FuzzBall | T::ViciousSpike | T::Impale => TokenKind::Hazard,
        other => match other.category() {
            TokenCategory::Hazard => TokenKind::Hazard,
            _ => TokenKind::Special,
        },
    }
}

/// Intersection-over-union of two axis-aligned boxes.
pub fn bbox_iou(a: &BoundingBox, b: &BoundingBox) -> f32 {
    let ax2 = a.x + a.width;
    let ay2 = a.y + a.height;
    let bx2 = b.x + b.width;
    let by2 = b.y + b.height;
    let ix1 = a.x.max(b.x);
    let iy1 = a.y.max(b.y);
    let ix2 = ax2.min(bx2);
    let iy2 = ay2.min(by2);
    let iw = (ix2 - ix1).max(0.0);
    let ih = (iy2 - iy1).max(0.0);
    let intersection = iw * ih;
    let union = a.area().max(0.0) + b.area().max(0.0) - intersection;
    if union <= 0.0 {
        0.0
    } else {
        intersection / union
    }
}

/// Per-class greedy non-maximum suppression, sorted by descending confidence
/// and capped at `max_detections`.
pub fn nms_per_class(
    mut detections: Vec<Detection>,
    iou_threshold: f32,
    max_detections: usize,
) -> Vec<Detection> {
    detections.sort_by(|a, b| {
        b.confidence
            .total_cmp(&a.confidence)
            .then_with(|| b.area_px.cmp(&a.area_px))
            .then_with(|| a.bbox.x.total_cmp(&b.bbox.x))
            .then_with(|| a.bbox.y.total_cmp(&b.bbox.y))
    });
    let mut kept: Vec<Detection> = Vec::new();
    for candidate in detections {
        let suppressed = kept.iter().any(|existing| {
            existing.class_id == candidate.class_id
                && bbox_iou(&existing.bbox, &candidate.bbox) > iou_threshold
        });
        if !suppressed {
            kept.push(candidate);
            if kept.len() >= max_detections {
                break;
            }
        }
    }
    kept
}

/// Decodes YOLO / YOLOX / RT-DETR style detection tensors.
///
/// Supported layouts (where `C = classes.len()`):
/// - `[N, 4+C]` and `[N, 5+C]` (row-major anchors; 5+C includes objectness)
/// - `[1, 4+C, N]` and `[1, 5+C, N]` (channel-first anchors)
/// - `[1, N, 4+C]` / `[1, N, 5+C]` and `[N, 4+C, 1]` / `[N, 5+C, 1]`
#[derive(Debug, Clone)]
pub struct YoloDecoder {
    classes: Vec<DetectionClass>,
    confidence_threshold: f32,
    iou_threshold: f32,
    max_detections: usize,
    coordinates_normalized: bool,
}

impl YoloDecoder {
    pub fn new(classes: Vec<TokenClass>, confidence_threshold: f32, iou_threshold: f32) -> Self {
        let classes = classes.into_iter().map(DetectionClass::from).collect();
        Self::from_detection_classes(classes, confidence_threshold, iou_threshold)
    }

    pub fn from_detection_classes(
        classes: Vec<DetectionClass>,
        confidence_threshold: f32,
        iou_threshold: f32,
    ) -> Self {
        Self {
            classes,
            confidence_threshold,
            iou_threshold,
            max_detections: 256,
            coordinates_normalized: false,
        }
    }

    /// Decoder configured with all 67 token classes in [`TokenClass::all`]
    /// order.
    pub fn all_token_classes(confidence_threshold: f32, iou_threshold: f32) -> Self {
        Self::new(
            TokenClass::all().to_vec(),
            confidence_threshold,
            iou_threshold,
        )
    }

    pub fn with_max_detections(mut self, max_detections: usize) -> Self {
        self.max_detections = max_detections.max(1);
        self
    }

    /// Set to `true` when the model emits xywh in `0..1` relative to the
    /// letterboxed input size instead of pixel coordinates.
    pub fn with_normalized_coordinates(mut self, normalized: bool) -> Self {
        self.coordinates_normalized = normalized;
        self
    }

    pub fn classes(&self) -> &[DetectionClass] {
        &self.classes
    }

    pub fn confidence_threshold(&self) -> f32 {
        self.confidence_threshold
    }

    pub fn iou_threshold(&self) -> f32 {
        self.iou_threshold
    }

    pub fn max_detections(&self) -> usize {
        self.max_detections
    }

    pub fn decode(
        &self,
        tensor: &InferenceTensor,
        transform: Option<&LetterboxTransform>,
    ) -> Result<Vec<Detection>, VisionError> {
        let num_classes = self.classes.len();
        if num_classes == 0 {
            return Err(VisionError::InvalidTensor(
                "YoloDecoder requires at least one class".to_owned(),
            ));
        }
        let (anchors, channels, layout_row_major) = self.resolve_layout(tensor, num_classes)?;
        let has_objectness = channels == num_classes + 5;
        let attr_count = if has_objectness { 5 } else { 4 };

        let mut raw: Vec<Detection> = Vec::new();
        for anchor in 0..anchors {
            let get = |channel: usize| -> f32 {
                let index = if layout_row_major {
                    anchor * channels + channel
                } else {
                    channel * anchors + anchor
                };
                tensor.data[index]
            };
            let cx = get(0);
            let cy = get(1);
            let w = get(2);
            let h = get(3);
            let objectness = if has_objectness { get(4) } else { 1.0 };
            if !cx.is_finite() || !cy.is_finite() || !w.is_finite() || !h.is_finite() {
                continue;
            }
            if w <= 0.0 || h <= 0.0 {
                continue;
            }
            let mut best_score = 0.0f32;
            let mut best_class = None;
            for class_index in 0..num_classes {
                let raw_score = get(attr_count + class_index);
                if !raw_score.is_finite() {
                    continue;
                }
                let score = raw_score * objectness;
                if score > best_score {
                    best_score = score;
                    best_class = Some(class_index);
                }
            }
            let Some(class_index) = best_class else {
                continue;
            };
            if best_score < self.confidence_threshold {
                continue;
            }

            let (mut cx, mut cy, mut w, mut h) = (cx, cy, w, h);
            if self.coordinates_normalized {
                let Some(t) = transform else {
                    return Err(VisionError::InvalidTensor(
                        "normalized YOLO boxes require a LetterboxTransform".to_owned(),
                    ));
                };
                cx *= t.dst_width as f32;
                w *= t.dst_width as f32;
                cy *= t.dst_height as f32;
                h *= t.dst_height as f32;
            }
            let input_bbox = BoundingBox::new(cx - w * 0.5, cy - h * 0.5, w, h);
            let bbox = match transform {
                Some(t) => t.unscale_bbox(input_bbox),
                None => input_bbox,
            };
            let class = &self.classes[class_index];
            let area_px = (bbox.width.max(0.0) * bbox.height.max(0.0)).round() as u32;
            raw.push(Detection {
                class_id: class.class_id.clone(),
                label: class.label.clone(),
                kind: class.kind,
                confidence: best_score.clamp(0.0, 1.0),
                bbox,
                centroid: bbox.center(),
                area_px,
            });
        }
        Ok(nms_per_class(raw, self.iou_threshold, self.max_detections))
    }

    /// Returns `(anchors, channels, row_major)`.
    fn resolve_layout(
        &self,
        tensor: &InferenceTensor,
        num_classes: usize,
    ) -> Result<(usize, usize, bool), VisionError> {
        let allowed = [4 + num_classes, 5 + num_classes];
        let shape = tensor.shape.as_slice();
        match shape {
            [anchors, channels] => {
                if allowed.contains(channels) {
                    Ok((*anchors, *channels, true))
                } else {
                    Err(self.layout_error(shape, num_classes))
                }
            }
            [first, second, third] => {
                if *first == 1 && allowed.contains(second) {
                    Ok((*third, *second, false))
                } else if *first == 1 && allowed.contains(third) {
                    Ok((*second, *third, true))
                } else if *third == 1 && allowed.contains(second) {
                    Ok((*first, *second, true))
                } else {
                    Err(self.layout_error(shape, num_classes))
                }
            }
            _ => Err(self.layout_error(shape, num_classes)),
        }
    }

    fn layout_error(&self, shape: &[usize], num_classes: usize) -> VisionError {
        VisionError::InvalidTensor(format!(
            "unsupported YOLO tensor shape {shape:?} for {num_classes} classes; expected [N, 4+C], [N, 5+C], [1, 4+C, N] or [1, 5+C, N]"
        ))
    }
}

/// How CenterNet `size` channels are converted to pixel extents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CenterNetSizeScale {
    /// Raw values are already in model-input pixels.
    Linear,
    /// Raw values are log-space; `exp(value)` gives model-input pixels.
    Log,
}

/// A decoder that turns a model's output tensors into detections. Implemented
/// by [`YoloDecoder`] and usable with any custom post-processor.
pub trait DetectionDecoder: Send + Sync {
    fn decode_outputs(
        &self,
        outputs: &[InferenceTensor],
        transform: &LetterboxTransform,
    ) -> Result<Vec<Detection>, VisionError>;
}

impl DetectionDecoder for YoloDecoder {
    fn decode_outputs(
        &self,
        outputs: &[InferenceTensor],
        transform: &LetterboxTransform,
    ) -> Result<Vec<Detection>, VisionError> {
        let first = outputs.first().ok_or_else(|| {
            VisionError::InvalidTensor("inference session returned no output tensors".to_owned())
        })?;
        self.decode(first, Some(transform))
    }
}

/// Result of CenterNet decoding with optional per-field conditioning metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct CenterNetDecoded {
    pub detections: Vec<Detection>,
    /// The `field_onehot` conditioning vector supplied to the model, echoed
    /// here so downstream Vic Hop logic can attribute detections to a field.
    pub field_onehot: Option<Vec<f32>>,
}

/// Decodes CenterNet heatmap + offset + size tensors into point detections
/// (e.g. Vicious Bee spikes/targets).
#[derive(Debug, Clone)]
pub struct CenterNetDecoder {
    classes: Vec<DetectionClass>,
    score_threshold: f32,
    max_detections: usize,
    stride: u32,
    size_scale: CenterNetSizeScale,
    min_size: f32,
}

impl CenterNetDecoder {
    pub fn new(classes: Vec<TokenClass>, score_threshold: f32) -> Self {
        let classes = classes.into_iter().map(DetectionClass::from).collect();
        Self::from_detection_classes(classes, score_threshold)
    }

    pub fn from_detection_classes(classes: Vec<DetectionClass>, score_threshold: f32) -> Self {
        Self {
            classes,
            score_threshold,
            max_detections: 64,
            stride: 4,
            size_scale: CenterNetSizeScale::Log,
            min_size: 1.0,
        }
    }

    pub fn with_max_detections(mut self, max_detections: usize) -> Self {
        self.max_detections = max_detections.max(1);
        self
    }

    pub fn with_stride(mut self, stride: u32) -> Self {
        self.stride = stride.max(1);
        self
    }

    pub fn with_size_scale(mut self, size_scale: CenterNetSizeScale) -> Self {
        self.size_scale = size_scale;
        self
    }

    pub fn with_min_size(mut self, min_size: f32) -> Self {
        self.min_size = min_size.max(0.0);
        self
    }

    /// Decode without field conditioning metadata.
    pub fn decode(
        &self,
        heatmap: &InferenceTensor,
        offset: &InferenceTensor,
        size: &InferenceTensor,
        transform: Option<&LetterboxTransform>,
    ) -> Result<Vec<Detection>, VisionError> {
        self.decode_with_field(heatmap, offset, size, transform, None)
            .map(|decoded| decoded.detections)
    }

    /// Decode and attach optional `field_onehot` conditioning metadata.
    pub fn decode_with_field(
        &self,
        heatmap: &InferenceTensor,
        offset: &InferenceTensor,
        size: &InferenceTensor,
        transform: Option<&LetterboxTransform>,
        field_onehot: Option<&[f32]>,
    ) -> Result<CenterNetDecoded, VisionError> {
        let (channels, h, w) = heatmap_chw_layout(heatmap)?;
        if channels == 0 || channels > self.classes.len() {
            return Err(VisionError::InvalidTensor(format!(
                "CenterNet heatmap has {channels} channels but decoder has {} classes",
                self.classes.len()
            )));
        }
        let offset_shape = offset_chw_layout(offset, 2, h, w, "offset")?;
        let size_shape = offset_chw_layout(size, 2, h, w, "size")?;
        let _ = (offset_shape, size_shape);

        let mut peaks: Vec<(f32, usize, usize, usize)> = Vec::new();
        for c in 0..channels {
            for y in 0..h {
                for x in 0..w {
                    let score = heatmap.data[(c * h + y) * w + x];
                    if !score.is_finite() || score < self.score_threshold {
                        continue;
                    }
                    if !is_local_peak(&heatmap.data, h, w, c, y, x, 1) {
                        continue;
                    }
                    peaks.push((score, c, y, x));
                }
            }
        }
        peaks.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.3.cmp(&b.3))
        });
        peaks.truncate(self.max_detections);

        let mut detections = Vec::with_capacity(peaks.len());
        for (score, c, y, x) in peaks {
            let offset_x = offset.data[y * w + x];
            let offset_y = offset.data[h * w + y * w + x];
            let raw_w = size.data[y * w + x];
            let raw_h = size.data[h * w + y * w + x];
            if !offset_x.is_finite() || !offset_y.is_finite() {
                continue;
            }
            let w_px = match self.size_scale {
                CenterNetSizeScale::Linear => raw_w,
                CenterNetSizeScale::Log => raw_w.exp(),
            }
            .max(self.min_size);
            let h_px = match self.size_scale {
                CenterNetSizeScale::Linear => raw_h,
                CenterNetSizeScale::Log => raw_h.exp(),
            }
            .max(self.min_size);
            if !w_px.is_finite() || !h_px.is_finite() {
                continue;
            }
            let stride = self.stride as f32;
            let cx = (x as f32 + offset_x) * stride;
            let cy = (y as f32 + offset_y) * stride;
            let input_bbox = BoundingBox::new(cx - w_px * 0.5, cy - h_px * 0.5, w_px, h_px);
            let bbox = match transform {
                Some(t) => t.unscale_bbox(input_bbox),
                None => input_bbox,
            };
            let class = &self.classes[c];
            let area_px = (bbox.width.max(0.0) * bbox.height.max(0.0)).round() as u32;
            detections.push(Detection {
                class_id: class.class_id.clone(),
                label: class.label.clone(),
                kind: class.kind,
                confidence: score.clamp(0.0, 1.0),
                bbox,
                centroid: bbox.center(),
                area_px,
            });
        }
        Ok(CenterNetDecoded {
            detections,
            field_onehot: field_onehot.map(|v| v.to_vec()),
        })
    }
}

/// One local-maximum peak decoded from a spatial heatmap.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapPeak {
    /// X coordinate in source-frame (or model-input, when no transform was
    /// given) pixels.
    pub x: f32,
    pub y: f32,
    pub score: f32,
    pub channel: usize,
    pub bbox: BoundingBox,
    pub area_px: u32,
}

impl HeatmapPeak {
    pub fn center(&self) -> Point {
        Point::new(self.x, self.y)
    }
}

/// Extracts local-maxima peaks above a threshold from spatial heatmaps
/// (sprinkler / bloom centers, field heatmaps, ...).
#[derive(Debug, Clone)]
pub struct HeatmapPeakDecoder {
    threshold: f32,
    max_peaks: usize,
    neighborhood_radius: usize,
    stride: u32,
    peak_radius_px: f32,
}

impl HeatmapPeakDecoder {
    pub fn new(threshold: f32) -> Self {
        Self {
            threshold,
            max_peaks: 64,
            neighborhood_radius: 1,
            stride: 1,
            peak_radius_px: 4.0,
        }
    }

    pub fn with_max_peaks(mut self, max_peaks: usize) -> Self {
        self.max_peaks = max_peaks.max(1);
        self
    }

    pub fn with_neighborhood_radius(mut self, radius: usize) -> Self {
        self.neighborhood_radius = radius.max(1);
        self
    }

    pub fn with_stride(mut self, stride: u32) -> Self {
        self.stride = stride.max(1);
        self
    }

    pub fn with_peak_radius(mut self, peak_radius_px: f32) -> Self {
        self.peak_radius_px = peak_radius_px.max(0.0);
        self
    }

    pub fn threshold(&self) -> f32 {
        self.threshold
    }

    pub fn decode(
        &self,
        heatmap: &InferenceTensor,
        transform: Option<&LetterboxTransform>,
    ) -> Result<Vec<HeatmapPeak>, VisionError> {
        let (channels, h, w) = heatmap_chw_layout(heatmap)?;
        let mut peaks: Vec<(f32, usize, usize, usize)> = Vec::new();
        for c in 0..channels {
            for y in 0..h {
                for x in 0..w {
                    let score = heatmap.data[(c * h + y) * w + x];
                    if !score.is_finite() || score < self.threshold {
                        continue;
                    }
                    if !is_local_peak(&heatmap.data, h, w, c, y, x, self.neighborhood_radius) {
                        continue;
                    }
                    peaks.push((score, c, y, x));
                }
            }
        }
        peaks.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.3.cmp(&b.3))
        });
        peaks.truncate(self.max_peaks);

        let stride = self.stride as f32;
        let mut out = Vec::with_capacity(peaks.len());
        for (score, channel, y, x) in peaks {
            let input_x = (x as f32 + 0.5) * stride;
            let input_y = (y as f32 + 0.5) * stride;
            let radius = self.peak_radius_px;
            let input_bbox = BoundingBox::new(
                input_x - radius,
                input_y - radius,
                radius * 2.0,
                radius * 2.0,
            );
            let (px, py, bbox) = match transform {
                Some(t) => {
                    let p = t.unscale_point(Point::new(input_x, input_y));
                    (p.x, p.y, t.unscale_bbox(input_bbox))
                }
                None => (input_x, input_y, input_bbox),
            };
            let area_px = (bbox.width.max(0.0) * bbox.height.max(0.0)).round() as u32;
            out.push(HeatmapPeak {
                x: px,
                y: py,
                score: score.clamp(0.0, 1.0),
                channel,
                bbox,
                area_px,
            });
        }
        Ok(out)
    }
}

/// One classified tile prediction from [`TileClassifierDecoder`].
#[derive(Debug, Clone, PartialEq)]
pub struct TilePrediction {
    pub class_index: usize,
    pub label: String,
    pub score: f32,
}

/// Softmax top-K classifier decoder for Memory Match / egg / item tiles.
#[derive(Debug, Clone)]
pub struct TileClassifierDecoder {
    labels: Vec<String>,
    top_k: usize,
    temperature: f32,
    min_confidence: f32,
}

impl TileClassifierDecoder {
    pub fn new(labels: Vec<String>, top_k: usize) -> Self {
        Self {
            labels,
            top_k: top_k.max(1),
            temperature: 1.0,
            min_confidence: 0.0,
        }
    }

    pub fn with_temperature(mut self, temperature: f32) -> Self {
        self.temperature = temperature;
        self
    }

    pub fn with_min_confidence(mut self, min_confidence: f32) -> Self {
        self.min_confidence = min_confidence;
        self
    }

    pub fn labels(&self) -> &[String] {
        &self.labels
    }

    pub fn decode(&self, logits: &InferenceTensor) -> Result<Vec<TilePrediction>, VisionError> {
        let probs = softmax(&logits.data, self.temperature)?;
        let mut indexed: Vec<(usize, f32)> = probs.into_iter().enumerate().collect();
        indexed.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut predictions = Vec::new();
        for (class_index, score) in indexed {
            if predictions.len() >= self.top_k {
                break;
            }
            if score < self.min_confidence {
                continue;
            }
            let label = self
                .labels
                .get(class_index)
                .cloned()
                .unwrap_or_else(|| format!("class_{class_index}"));
            predictions.push(TilePrediction {
                class_index,
                label,
                score,
            });
        }
        Ok(predictions)
    }

    /// Convenience top-1 prediction (returns `None` only for empty tensors,
    /// which are rejected earlier as errors).
    pub fn decode_top1(
        &self,
        logits: &InferenceTensor,
    ) -> Result<Option<TilePrediction>, VisionError> {
        Ok(self.decode(logits)?.into_iter().next())
    }
}

/// Numerically stable softmax with optional temperature scaling.
pub fn softmax(logits: &[f32], temperature: f32) -> Result<Vec<f32>, VisionError> {
    if logits.is_empty() {
        return Err(VisionError::InvalidTensor(
            "softmax received an empty tensor".to_owned(),
        ));
    }
    if !temperature.is_finite() || temperature <= 0.0 {
        return Err(VisionError::InvalidTensor(format!(
            "softmax temperature must be positive and finite, got {temperature}"
        )));
    }
    if logits.iter().any(|v| !v.is_finite()) {
        return Err(VisionError::InvalidTensor(
            "softmax received a non-finite logit".to_owned(),
        ));
    }
    let scaled: Vec<f32> = logits.iter().map(|v| *v / temperature).collect();
    let max = scaled.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let exps: Vec<f32> = scaled.iter().map(|v| (v - max).exp()).collect();
    let sum: f32 = exps.iter().sum();
    if sum <= 0.0 || !sum.is_finite() {
        return Err(VisionError::InvalidTensor(
            "softmax normalization overflowed".to_owned(),
        ));
    }
    Ok(exps.into_iter().map(|v| v / sum).collect())
}

/// Parse `[H, W]`, `[C, H, W]` or `[1, C, H, W]` into `(channels, h, w)`.
fn heatmap_chw_layout(tensor: &InferenceTensor) -> Result<(usize, usize, usize), VisionError> {
    match tensor.shape.as_slice() {
        [h, w] => Ok((1, *h, *w)),
        [c, h, w] => Ok((*c, *h, *w)),
        [1, c, h, w] => Ok((*c, *h, *w)),
        other => Err(VisionError::InvalidTensor(format!(
            "expected heatmap shape [H,W], [C,H,W] or [1,C,H,W], got {other:?}"
        ))),
    }
}

fn offset_chw_layout(
    tensor: &InferenceTensor,
    expected_channels: usize,
    h: usize,
    w: usize,
    label: &str,
) -> Result<(usize, usize, usize), VisionError> {
    let parsed = match tensor.shape.as_slice() {
        [c, th, tw] => (*c, *th, *tw),
        [1, c, th, tw] => (*c, *th, *tw),
        other => {
            return Err(VisionError::InvalidTensor(format!(
                "expected {label} shape [C,H,W] or [1,C,H,W], got {other:?}"
            )))
        }
    };
    if parsed.0 != expected_channels || parsed.1 != h || parsed.2 != w {
        return Err(VisionError::InvalidTensor(format!(
            "{label} tensor shape {}x{}x{} does not match expected {expected_channels}x{h}x{w}",
            parsed.0, parsed.1, parsed.2
        )));
    }
    Ok(parsed)
}

#[allow(clippy::too_many_arguments)]
fn is_local_peak(
    data: &[f32],
    h: usize,
    w: usize,
    c: usize,
    y: usize,
    x: usize,
    radius: usize,
) -> bool {
    let value = data[(c * h + y) * w + x];
    let y0 = y.saturating_sub(radius);
    let y1 = (y + radius).min(h - 1);
    let x0 = x.saturating_sub(radius);
    let x1 = (x + radius).min(w - 1);
    for ny in y0..=y1 {
        for nx in x0..=x1 {
            if ny == y && nx == x {
                continue;
            }
            let neighbor = data[(c * h + ny) * w + nx];
            if neighbor > value {
                return false;
            }
            // Deterministic plateau handling: only the first cell in scan
            // order (lowest y, then x) wins a tie.
            if neighbor == value && (ny, nx) < (y, x) {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use nectarpilot_core::TokenClass;

    fn yolo_row_major(anchors: &[[f32; 7]], with_objectness: bool) -> InferenceTensor {
        // 2 classes: classes 0 and 1.
        let channels = if with_objectness { 7 } else { 6 };
        let mut data = Vec::new();
        for a in anchors {
            if with_objectness {
                data.extend_from_slice(&a[..7]);
            } else {
                data.extend_from_slice(&[a[0], a[1], a[2], a[3], a[5], a[6]]);
            }
        }
        InferenceTensor::new("output0", vec![anchors.len(), channels], data).unwrap()
    }

    #[test]
    fn token_class_kind_mapping_covers_all_67() {
        for class in TokenClass::all() {
            let dc = DetectionClass::from(*class);
            assert_eq!(dc.class_id, class.id());
            assert_eq!(dc.label, class.label());
            assert_ne!(dc.kind, TokenKind::Unknown);
        }
        assert_eq!(token_class_to_kind(TokenClass::Honey), TokenKind::Honey);
        assert_eq!(token_class_to_kind(TokenClass::Pollen), TokenKind::Pollen);
        assert_eq!(
            token_class_to_kind(TokenClass::ViciousSpike),
            TokenKind::Hazard
        );
        let decoder = YoloDecoder::all_token_classes(0.5, 0.45);
        assert_eq!(decoder.classes().len(), 67);
    }

    #[test]
    fn yolo_decodes_row_major_with_objectness_and_nms() {
        // Two overlapping high-confidence class-0 boxes and one class-1 box.
        let anchors = [
            [100.0, 100.0, 40.0, 40.0, 0.9, 0.95, 0.05],
            [102.0, 101.0, 40.0, 40.0, 0.9, 0.85, 0.05], // suppressed by same-class NMS
            [200.0, 80.0, 20.0, 20.0, 0.8, 0.05, 0.9],   // different class, kept
            [300.0, 300.0, 10.0, 10.0, 0.3, 0.2, 0.1],   // below threshold
        ];
        let tensor = yolo_row_major(&anchors, true);
        let decoder = YoloDecoder::new(vec![TokenClass::Honey, TokenClass::Pollen], 0.25, 0.45);
        let dets = decoder.decode(&tensor, None).unwrap();
        assert_eq!(dets.len(), 2);
        assert_eq!(dets[0].class_id, "honey");
        assert!((dets[0].confidence - 0.855).abs() < 1e-4);
        assert!((dets[0].bbox.x - 80.0).abs() < 1e-4);
        assert!((dets[0].bbox.y - 80.0).abs() < 1e-4);
        assert_eq!(dets[0].kind, TokenKind::Honey);
        assert_eq!(dets[1].class_id, "pollen");
        assert!((dets[1].confidence - 0.72).abs() < 1e-4);
        assert_eq!(dets[1].kind, TokenKind::Pollen);
    }

    #[test]
    fn yolo_decodes_channel_first_and_letterbox_unscales() {
        let frame = crate::RgbFrame::filled(200, 100, [0, 0, 0]);
        let (_letterboxed, transform) =
            crate::frame_pool::resize_letterbox(&frame, 128, 128, [0, 0, 0]).unwrap();
        // Box in letterboxed input space: center (64, 64), 20x20.
        // Channel-first layout [1, 4+2, N=2].
        let mut data = vec![0.0f32; 6 * 2];
        // anchor 0: cx=64 cy=64 w=20 h=20 scores (0.1, 0.8)
        data[0] = 64.0;
        data[2] = 64.0;
        data[4] = 20.0;
        data[6] = 20.0;
        data[8] = 0.1;
        data[10] = 0.8;
        // anchor 1 far corner low score
        data[1] = 5.0;
        data[3] = 5.0;
        data[5] = 4.0;
        data[7] = 4.0;
        data[9] = 0.0;
        data[11] = 0.0;
        let tensor = InferenceTensor::new("output0", vec![1, 6, 2], data).unwrap();
        let decoder = YoloDecoder::new(vec![TokenClass::Honey, TokenClass::Pollen], 0.3, 0.5);
        let dets = decoder.decode(&tensor, Some(&transform)).unwrap();
        assert_eq!(dets.len(), 1);
        let det = &dets[0];
        // Letterbox scale 0.64, no horizontal pad, vertical pad 32.
        // cx=64 -> (64-0)/0.64=100; cy=64 -> (64-32)/0.64=50
        assert!((det.centroid.x - 100.0).abs() < 0.01, "{:?}", det.centroid);
        assert!((det.centroid.y - 50.0).abs() < 0.01, "{:?}", det.centroid);
        assert!((det.bbox.width - 31.25).abs() < 0.01);
        assert!((det.bbox.height - 31.25).abs() < 0.01);
    }

    #[test]
    fn yolo_decodes_normalized_and_cxx_style_batch_layout() {
        // [1, N, 5+C] layout with normalized coordinates.
        let attrs = 7usize;
        let mut data = vec![0.0f32; attrs * 2];
        // anchor 0 normalized: cx=0.5 cy=0.5 w=0.25 h=0.25 obj=1 cls0=0.9 cls1=0
        data[0] = 0.5;
        data[1] = 0.5;
        data[2] = 0.25;
        data[3] = 0.25;
        data[4] = 1.0;
        data[5] = 0.9;
        data[6] = 0.0;
        let tensor = InferenceTensor::new("out", vec![1, 2, attrs], data).unwrap();
        let frame = crate::RgbFrame::filled(100, 50, [0, 0, 0]);
        let (_lb, transform) = crate::frame_pool::resize_letterbox(&frame, 64, 64, [0; 3]).unwrap();
        let decoder = YoloDecoder::new(vec![TokenClass::Honey, TokenClass::Pollen], 0.5, 0.45)
            .with_normalized_coordinates(true);
        let dets = decoder.decode(&tensor, Some(&transform)).unwrap();
        assert_eq!(dets.len(), 1);
        // dst 64, normalized center 32,32; scale = 64/100 = 0.64 <= 1 -> input space center 32,32.
        // vertical pad: resized height 32, pad_y 16. unscale: x=32/0.64=50, y=(32-16)/0.64=25.
        assert!((dets[0].centroid.x - 50.0).abs() < 0.01);
        assert!((dets[0].centroid.y - 25.0).abs() < 0.01);

        // Normalized coordinates without a transform are an explicit error.
        assert!(decoder.decode(&tensor, None).is_err());

        // [N, K, 1] layout also accepted.
        let mut data2 = vec![0.0f32; attrs];
        data2[0] = 30.0;
        data2[1] = 30.0;
        data2[2] = 10.0;
        data2[3] = 10.0;
        data2[4] = 1.0;
        data2[5] = 0.8;
        let tensor2 = InferenceTensor::new("out", vec![1, attrs, 1], data2).unwrap();
        let pixel_decoder =
            YoloDecoder::new(vec![TokenClass::Honey, TokenClass::Pollen], 0.5, 0.45);
        let dets2 = pixel_decoder.decode(&tensor2, None).unwrap();
        assert_eq!(dets2.len(), 1);
    }

    #[test]
    fn yolo_rejects_bad_shape() {
        let tensor = InferenceTensor::new("out", vec![1, 2, 3], vec![0.0; 6]).unwrap();
        let decoder = YoloDecoder::all_token_classes(0.25, 0.45);
        assert!(matches!(
            decoder.decode(&tensor, None),
            Err(VisionError::InvalidTensor(_))
        ));
    }

    #[test]
    fn centernet_decodes_offset_size_and_field_onehot() {
        // 2 classes, 8x8 heatmap; peak for class 0 at (2,3), class 1 at (5,1).
        let h = 8usize;
        let w = 8usize;
        let mut heat = vec![0.0f32; 2 * h * w];
        heat[3 * w + 2] = 0.9;
        heat[h * w + w + 5] = 0.75;
        let mut offset = vec![0.0f32; 2 * h * w];
        // class 0 peak: x offset 0.25, y offset 0.5
        offset[3 * w + 2] = 0.25;
        offset[h * w + 3 * w + 2] = 0.5;
        // class 1 peak: offsets zero
        let mut size = vec![0.0f32; 2 * h * w];
        // Linear sizes: class 0 10x20, class 1 4x6
        size[3 * w + 2] = 10.0;
        size[h * w + 3 * w + 2] = 20.0;
        size[w + 5] = 4.0;
        size[h * w + w + 5] = 6.0;

        let heat_t = InferenceTensor::new("hm", vec![1, 2, h, w], heat).unwrap();
        let offset_t = InferenceTensor::new("off", vec![1, 2, h, w], offset).unwrap();
        let size_t = InferenceTensor::new("wh", vec![1, 2, h, w], size).unwrap();
        let decoder = CenterNetDecoder::new(vec![TokenClass::ViciousSpike, TokenClass::Honey], 0.4)
            .with_stride(2)
            .with_size_scale(CenterNetSizeScale::Linear)
            .with_max_detections(8);
        let field = [0.0, 1.0, 0.0, 0.0];
        let decoded = decoder
            .decode_with_field(&heat_t, &offset_t, &size_t, None, Some(&field))
            .unwrap();
        assert_eq!(decoded.field_onehot.as_deref(), Some(field.as_slice()));
        assert_eq!(decoded.detections.len(), 2);
        let first = &decoded.detections[0];
        assert_eq!(first.class_id, "vicious_spike");
        assert!((first.confidence - 0.9).abs() < 1e-6);
        // cx = (2 + 0.25) * 2 = 4.5, cy = (3 + 0.5) * 2 = 7
        assert!((first.centroid.x - 4.5).abs() < 1e-4);
        assert!((first.centroid.y - 7.0).abs() < 1e-4);
        assert!((first.bbox.width - 10.0).abs() < 1e-4);
        assert!((first.bbox.height - 20.0).abs() < 1e-4);
        let second = &decoded.detections[1];
        assert_eq!(second.class_id, "honey");
        assert!((second.centroid.x - 10.0).abs() < 1e-4); // (5+0)*2
        assert!((second.centroid.y - 2.0).abs() < 1e-4); // (1+0)*2

        // decode() without field returns just detections.
        let dets = decoder.decode(&heat_t, &offset_t, &size_t, None).unwrap();
        assert_eq!(dets.len(), 2);

        // Log size scale applies exp().
        let mut size_log = vec![0.0f32; 2 * h * w];
        size_log[3 * w + 2] = 10.0f32.ln();
        size_log[h * w + 3 * w + 2] = 20.0f32.ln();
        let size_log_t = InferenceTensor::new("wh", vec![1, 2, h, w], size_log).unwrap();
        let log_decoder = decoder.clone().with_size_scale(CenterNetSizeScale::Log);
        let dets = log_decoder
            .decode(&heat_t, &offset_t, &size_log_t, None)
            .unwrap();
        assert!((dets[0].bbox.width - 10.0).abs() < 1e-3);
        assert!((dets[0].bbox.height - 20.0).abs() < 1e-3);
    }

    #[test]
    fn centernet_rejects_mismatched_tensors() {
        let heat = InferenceTensor::new("hm", vec![1, 1, 4, 4], vec![0.0; 16]).unwrap();
        let off = InferenceTensor::new("off", vec![1, 2, 4, 4], vec![0.0; 32]).unwrap();
        let bad_size = InferenceTensor::new("wh", vec![1, 2, 3, 3], vec![0.0; 18]).unwrap();
        let decoder = CenterNetDecoder::new(vec![TokenClass::ViciousSpike], 0.5);
        assert!(decoder.decode(&heat, &off, &bad_size, None).is_err());
    }

    #[test]
    fn heatmap_peak_decoder_finds_local_maxima_with_nms_and_stride() {
        let h = 6usize;
        let w = 6usize;
        let mut data = vec![0.0f32; h * w];
        data[w + 1] = 0.9;
        data[w + 2] = 0.8; // neighbor of stronger peak: suppressed
        data[4 * w + 4] = 0.7;
        data[5 * w + 5] = 0.3; // below threshold
        let heat = InferenceTensor::new("heat", vec![1, 1, h, w], data).unwrap();
        let decoder = HeatmapPeakDecoder::new(0.5)
            .with_stride(2)
            .with_peak_radius(3.0);
        let peaks = decoder.decode(&heat, None).unwrap();
        assert_eq!(peaks.len(), 2);
        assert!((peaks[0].score - 0.9).abs() < 1e-6);
        // Cell center (1.5, 1.5) * stride 2 = (3, 3).
        assert!((peaks[0].x - 3.0).abs() < 1e-4);
        assert!((peaks[0].y - 3.0).abs() < 1e-4);
        assert!((peaks[0].bbox.width - 6.0).abs() < 1e-4);
        assert!((peaks[1].score - 0.7).abs() < 1e-6);
        assert!((peaks[1].x - 9.0).abs() < 1e-4);

        // With a 2-channel heatmap both channels are searched independently.
        let mut two = vec![0.0f32; 2 * h * w];
        two[w + 1] = 0.9;
        two[h * w + 4 * w + 4] = 0.7;
        let heat2 = InferenceTensor::new("heat", vec![1, 2, h, w], two).unwrap();
        let peaks2 = decoder.clone().with_stride(1).decode(&heat2, None).unwrap();
        assert_eq!(peaks2.len(), 2);
        assert_eq!(peaks2[0].channel, 0);
        assert_eq!(peaks2[1].channel, 1);

        // Letterbox transform maps peaks back to source pixels.
        let frame = crate::RgbFrame::filled(100, 50, [0, 0, 0]);
        let (_lb, transform) = crate::frame_pool::resize_letterbox(&frame, 64, 64, [0; 3]).unwrap();
        let single = InferenceTensor::new("heat", vec![h, w], {
            let mut d = vec![0.0f32; h * w];
            d[w + 1] = 0.9;
            d
        })
        .unwrap();
        let peaks_lb = decoder
            .clone()
            .with_stride(1)
            .decode(&single, Some(&transform))
            .unwrap();
        assert_eq!(peaks_lb.len(), 1);
        // input point (1.5,1.5); pad_y=16, scale=0.64 => x=2.34375, y clamped to 0
        assert!((peaks_lb[0].x - 2.34375).abs() < 0.01);
        assert_eq!(peaks_lb[0].y, 0.0);
    }

    #[test]
    fn tile_classifier_softmax_topk_and_min_confidence() {
        let logits =
            InferenceTensor::new("logits", vec![1, 4, 1, 1], vec![1.0, 3.0, 0.5, -1.0]).unwrap();
        let decoder = TileClassifierDecoder::new(
            vec![
                "update".into(),
                "commando".into(),
                "festive".into(),
                "unknown".into(),
            ],
            3,
        );
        let preds = decoder.decode(&logits).unwrap();
        assert_eq!(preds.len(), 3);
        assert_eq!(preds[0].label, "commando");
        assert_eq!(preds[0].class_index, 1);
        assert!(preds[0].score > preds[1].score && preds[1].score > preds[2].score);
        let total: f32 = preds.iter().map(|p| p.score).sum();
        assert!(total <= 1.0 && total > 0.95);
        assert!(
            (preds.iter().map(|p| p.score).sum::<f32>()
                + softmax(&[1.0, 3.0, 0.5, -1.0], 1.0).unwrap()[3]
                - 1.0)
                .abs()
                < 1e-4
        );

        let top1 = decoder.decode_top1(&logits).unwrap().unwrap();
        assert_eq!(top1.label, "commando");

        let strict = decoder.clone().with_min_confidence(0.7);
        let preds = strict.decode(&logits).unwrap();
        assert_eq!(preds.len(), 1);
        assert_eq!(preds[0].label, "commando");

        // Missing labels fall back to class index names.
        let short = TileClassifierDecoder::new(vec!["only".into()], 2);
        let preds = short.decode(&logits).unwrap();
        assert_eq!(preds[0].label, "class_1");
        assert_eq!(preds[1].label, "only");

        // Temperature sharpens / flattens the distribution.
        let sharp = TileClassifierDecoder::new(vec![], 2)
            .with_temperature(0.5)
            .decode(&logits)
            .unwrap();
        assert!(sharp[0].score > preds[0].score);

        // Empty / non-finite logits rejected.
        assert!(softmax(&[], 1.0).is_err());
        assert!(softmax(&[1.0, f32::NAN], 1.0).is_err());
        assert!(softmax(&[1.0, 2.0], 0.0).is_err());
    }
}
