//! IoU + centroid-distance multi-object tracker and temporal smoother.
//!
//! Assigns stable `track_id` values across frames, debounces confidence and
//! bounding boxes with exponential smoothing, and expires stale tracks after
//! `max_missed_frames` consecutive misses.

use crate::decoders::bbox_iou;
use nectarpilot_core::{BoundingBox, Detection, Point};

/// Configuration for [`IoUTracker`].
#[derive(Debug, Clone, PartialEq)]
pub struct TrackerConfig {
    /// Minimum IoU to associate a detection with an existing track.
    pub iou_threshold: f32,
    /// Maximum centroid distance (px) for a distance-only association.
    /// Set to `0.0` to disable distance matching.
    pub centroid_distance_px: f32,
    /// Tracks are removed once `missed_frames > max_missed_frames`.
    pub max_missed_frames: u32,
    /// Number of hits before a track becomes `confirmed`.
    pub min_hits: u32,
    /// Exponential smoothing factor for confidence (1.0 = no smoothing).
    pub confidence_alpha: f32,
    /// Exponential smoothing factor for bounding boxes (1.0 = no smoothing).
    pub bbox_alpha: f32,
}

impl Default for TrackerConfig {
    fn default() -> Self {
        Self {
            iou_threshold: 0.3,
            centroid_distance_px: 80.0,
            max_missed_frames: 5,
            min_hits: 1,
            confidence_alpha: 0.5,
            bbox_alpha: 0.5,
        }
    }
}

/// One tracked object.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub track_id: u64,
    /// Smoothed detection for the latest matched frame.
    pub detection: Detection,
    pub hits: u32,
    pub missed_frames: u32,
    pub age_frames: u32,
    pub first_frame: u64,
    pub last_frame: u64,
    pub confirmed: bool,
    /// Last centroid displacement per frame.
    pub velocity: Point,
}

impl Track {
    pub fn is_alive(&self) -> bool {
        true
    }
}

/// Multi-object tracker using per-class IoU association with centroid-distance
/// fallback, stable IDs, confidence/bbox smoothing and stale-track expiry.
#[derive(Debug, Clone)]
pub struct IoUTracker {
    config: TrackerConfig,
    tracks: Vec<Track>,
    next_track_id: u64,
    frame_index: u64,
    total_created: u64,
    total_expired: u64,
}

impl Default for IoUTracker {
    fn default() -> Self {
        Self::new(TrackerConfig::default())
    }
}

impl IoUTracker {
    pub fn new(config: TrackerConfig) -> Self {
        Self {
            config,
            tracks: Vec::new(),
            next_track_id: 1,
            frame_index: 0,
            total_created: 0,
            total_expired: 0,
        }
    }

    pub fn config(&self) -> &TrackerConfig {
        &self.config
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    pub fn track_count(&self) -> usize {
        self.tracks.len()
    }

    pub fn confirmed_tracks(&self) -> Vec<Track> {
        self.tracks
            .iter()
            .filter(|t| t.confirmed)
            .cloned()
            .collect()
    }

    pub fn get(&self, track_id: u64) -> Option<&Track> {
        self.tracks.iter().find(|t| t.track_id == track_id)
    }

    pub fn total_created(&self) -> u64 {
        self.total_created
    }

    pub fn total_expired(&self) -> u64 {
        self.total_expired
    }

    pub fn current_frame(&self) -> u64 {
        self.frame_index
    }

    /// Active detections with smoothed boxes/confidences (all live tracks).
    pub fn active_detections(&self) -> Vec<Detection> {
        self.tracks
            .iter()
            .map(|track| track.detection.clone())
            .collect()
    }

    pub fn reset(&mut self) {
        self.tracks.clear();
        self.frame_index = 0;
    }

    /// Feed the detections from one frame and return the live tracks after
    /// matching, smoothing, and expiry (ordered by `track_id`).
    pub fn update(&mut self, detections: &[Detection]) -> Vec<Track> {
        let frame_index = self.frame_index;
        self.frame_index = self.frame_index.saturating_add(1);

        // Candidate associations: (score, track_index, detection_index).
        struct Candidate {
            score: f32,
            track_index: usize,
            detection_index: usize,
        }
        let mut candidates: Vec<Candidate> = Vec::new();
        for (track_index, track) in self.tracks.iter().enumerate() {
            for (detection_index, detection) in detections.iter().enumerate() {
                if track.detection.class_id != detection.class_id {
                    continue;
                }
                let iou = bbox_iou(&track.detection.bbox, &detection.bbox);
                let distance = track.detection.centroid.distance_to(&detection.centroid);
                let iou_ok = iou >= self.config.iou_threshold;
                let distance_ok = self.config.centroid_distance_px > 0.0
                    && distance <= self.config.centroid_distance_px;
                if !iou_ok && !distance_ok {
                    continue;
                }
                let distance_score = if self.config.centroid_distance_px > 0.0 {
                    (1.0 - distance / self.config.centroid_distance_px).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                candidates.push(Candidate {
                    score: iou * 2.0 + distance_score,
                    track_index,
                    detection_index,
                });
            }
        }
        candidates.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.track_index.cmp(&b.track_index))
                .then_with(|| a.detection_index.cmp(&b.detection_index))
        });

        let mut track_matched = vec![false; self.tracks.len()];
        let mut detection_matched = vec![false; detections.len()];
        let mut assignments: Vec<(usize, usize)> = Vec::new();
        for candidate in candidates {
            if track_matched[candidate.track_index] || detection_matched[candidate.detection_index]
            {
                continue;
            }
            track_matched[candidate.track_index] = true;
            detection_matched[candidate.detection_index] = true;
            assignments.push((candidate.track_index, candidate.detection_index));
        }

        let alpha_conf = self.config.confidence_alpha.clamp(0.0, 1.0);
        let alpha_bbox = self.config.bbox_alpha.clamp(0.0, 1.0);
        for (track_index, detection_index) in assignments {
            let track = &mut self.tracks[track_index];
            let detection = &detections[detection_index];
            let old_bbox = track.detection.bbox;
            let old_centroid = track.detection.centroid;
            let smoothed_bbox = BoundingBox::new(
                old_bbox.x + (detection.bbox.x - old_bbox.x) * alpha_bbox,
                old_bbox.y + (detection.bbox.y - old_bbox.y) * alpha_bbox,
                old_bbox.width + (detection.bbox.width - old_bbox.width) * alpha_bbox,
                old_bbox.height + (detection.bbox.height - old_bbox.height) * alpha_bbox,
            );
            let smoothed_conf = track.detection.confidence
                + (detection.confidence - track.detection.confidence) * alpha_conf;
            let smoothed_centroid = Point::new(
                old_centroid.x + (detection.centroid.x - old_centroid.x) * alpha_bbox,
                old_centroid.y + (detection.centroid.y - old_centroid.y) * alpha_bbox,
            );
            let mut updated = detection.clone();
            updated.bbox = smoothed_bbox;
            updated.centroid = smoothed_centroid;
            updated.confidence = smoothed_conf.clamp(0.0, 1.0);
            track.velocity = Point::new(
                detection.centroid.x - old_centroid.x,
                detection.centroid.y - old_centroid.y,
            );
            track.detection = updated;
            track.hits = track.hits.saturating_add(1);
            track.missed_frames = 0;
            track.age_frames = track.age_frames.saturating_add(1);
            track.last_frame = frame_index;
            if track.hits >= self.config.min_hits.max(1) {
                track.confirmed = true;
            }
        }

        // Unmatched tracks age; remove those exceeding max_missed_frames.
        let max_missed = self.config.max_missed_frames;
        let mut index = 0usize;
        while index < self.tracks.len() {
            if !track_matched[index] {
                let track = &mut self.tracks[index];
                track.missed_frames = track.missed_frames.saturating_add(1);
                track.age_frames = track.age_frames.saturating_add(1);
                track.velocity = Point::new(0.0, 0.0);
                if track.missed_frames > max_missed {
                    self.tracks.remove(index);
                    self.total_expired = self.total_expired.saturating_add(1);
                    continue;
                }
            }
            index += 1;
        }

        // Unmatched detections spawn new tracks.
        for (detection_index, detection) in detections.iter().enumerate() {
            if detection_matched[detection_index] {
                continue;
            }
            let track_id = self.next_track_id;
            self.next_track_id = self.next_track_id.saturating_add(1);
            self.total_created = self.total_created.saturating_add(1);
            self.tracks.push(Track {
                track_id,
                detection: detection.clone(),
                hits: 1,
                missed_frames: 0,
                age_frames: 0,
                first_frame: frame_index,
                last_frame: frame_index,
                confirmed: self.config.min_hits.max(1) <= 1,
                velocity: Point::new(0.0, 0.0),
            });
        }

        self.tracks.sort_by_key(|track| track.track_id);
        self.tracks.clone()
    }
}

/// Standalone exponential smoother for scalar values (confidence, scores) and
/// bounding boxes.
#[derive(Debug, Clone)]
pub struct TemporalSmoother {
    alpha: f32,
    value: Option<f32>,
    bbox: Option<BoundingBox>,
}

impl TemporalSmoother {
    pub fn new(alpha: f32) -> Self {
        Self {
            alpha: alpha.clamp(0.0, 1.0),
            value: None,
            bbox: None,
        }
    }

    pub fn alpha(&self) -> f32 {
        self.alpha
    }

    pub fn reset(&mut self) {
        self.value = None;
        self.bbox = None;
    }

    pub fn last_value(&self) -> Option<f32> {
        self.value
    }

    pub fn last_bbox(&self) -> Option<BoundingBox> {
        self.bbox
    }

    /// Smooth a scalar; first sample is returned unchanged.
    pub fn smooth(&mut self, value: f32) -> f32 {
        let smoothed = match self.value {
            Some(previous) => previous + (value - previous) * self.alpha,
            None => value,
        };
        self.value = Some(smoothed);
        smoothed
    }

    /// Smooth a bounding box; first sample is returned unchanged.
    pub fn smooth_bbox(&mut self, bbox: BoundingBox) -> BoundingBox {
        let smoothed = match self.bbox {
            Some(previous) => BoundingBox::new(
                previous.x + (bbox.x - previous.x) * self.alpha,
                previous.y + (bbox.y - previous.y) * self.alpha,
                previous.width + (bbox.width - previous.width) * self.alpha,
                previous.height + (bbox.height - previous.height) * self.alpha,
            ),
            None => bbox,
        };
        self.bbox = Some(smoothed);
        smoothed
    }

    /// Smooth confidence and bbox of a detection, returning an updated copy.
    pub fn smooth_detection(&mut self, detection: &Detection) -> Detection {
        let mut out = detection.clone();
        out.confidence = self.smooth(detection.confidence).clamp(0.0, 1.0);
        out.bbox = self.smooth_bbox(detection.bbox);
        out.centroid = out.bbox.center();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cv_fallback::{saturated_class, CalibratedCvDetector};
    use crate::frame_pool::rgb_to_hsv;
    use crate::synthetic::{synthetic_multi_token_scene, MULTI_TOKEN_COLORS};
    use crate::Detector;
    use nectarpilot_core::TokenKind;

    fn detection(class_id: &str, x: f32, y: f32, w: f32, h: f32, confidence: f32) -> Detection {
        let bbox = BoundingBox::new(x, y, w, h);
        Detection {
            class_id: class_id.to_owned(),
            label: class_id.to_owned(),
            kind: TokenKind::Special,
            confidence,
            bbox,
            centroid: bbox.center(),
            area_px: (w * h) as u32,
        }
    }

    #[test]
    fn tracker_assigns_stable_ids_and_separates_classes() {
        let config = TrackerConfig {
            iou_threshold: 0.2,
            centroid_distance_px: 40.0,
            max_missed_frames: 2,
            min_hits: 1,
            confidence_alpha: 0.5,
            bbox_alpha: 1.0,
        };
        let mut tracker = IoUTracker::new(config);
        let frame0 = tracker.update(&[
            detection("honey", 10.0, 10.0, 20.0, 20.0, 0.9),
            detection("pollen", 100.0, 10.0, 20.0, 20.0, 0.8),
        ]);
        assert_eq!(frame0.len(), 2);
        let honey_id = frame0
            .iter()
            .find(|t| t.detection.class_id == "honey")
            .unwrap()
            .track_id;
        let pollen_id = frame0
            .iter()
            .find(|t| t.detection.class_id == "pollen")
            .unwrap()
            .track_id;
        assert_ne!(honey_id, pollen_id);

        // Small movement keeps IDs via IoU.
        let frame1 = tracker.update(&[
            detection("honey", 12.0, 10.0, 20.0, 20.0, 0.9),
            detection("pollen", 100.0, 12.0, 20.0, 20.0, 0.8),
        ]);
        assert_eq!(frame1.len(), 2);
        assert_eq!(
            frame1
                .iter()
                .find(|t| t.detection.class_id == "honey")
                .unwrap()
                .track_id,
            honey_id
        );
        assert_eq!(
            frame1
                .iter()
                .find(|t| t.detection.class_id == "pollen")
                .unwrap()
                .track_id,
            pollen_id
        );

        // Larger jump still matches via centroid distance (within 40px).
        let frame2 = tracker.update(&[detection("honey", 40.0, 30.0, 20.0, 20.0, 0.9)]);
        let honey_track = frame2
            .iter()
            .find(|t| t.detection.class_id == "honey")
            .unwrap();
        assert_eq!(honey_track.track_id, honey_id);
        assert_eq!(honey_track.hits, 3);
        assert_eq!(honey_track.missed_frames, 0);
        // Pollen missed once, still alive.
        assert!(frame2
            .iter()
            .any(|t| t.track_id == pollen_id && t.missed_frames == 1));

        // A different class at the exact same location never reuses the ID.
        let frame3 = tracker.update(&[
            detection("nectar", 40.0, 30.0, 20.0, 20.0, 0.9),
            detection("honey", 40.0, 30.0, 20.0, 20.0, 0.9),
        ]);
        let nectar = frame3
            .iter()
            .find(|t| t.detection.class_id == "nectar")
            .unwrap();
        let honey = frame3
            .iter()
            .find(|t| t.detection.class_id == "honey")
            .unwrap();
        assert_ne!(nectar.track_id, honey_id);
        assert_eq!(honey.track_id, honey_id);
        assert!(tracker.get(honey_id).is_some());
        assert_eq!(tracker.total_created(), 3);
    }

    #[test]
    fn tracker_smooths_confidence_debounces_and_expires() {
        let config = TrackerConfig {
            iou_threshold: 0.3,
            centroid_distance_px: 0.0,
            max_missed_frames: 2,
            min_hits: 2,
            confidence_alpha: 0.5,
            bbox_alpha: 1.0,
        };
        let mut tracker = IoUTracker::new(config);

        // First hit: tentative (min_hits = 2), confidence 0.9.
        let first = tracker.update(&[detection("honey", 10.0, 10.0, 20.0, 20.0, 0.9)]);
        assert_eq!(first.len(), 1);
        assert!(!first[0].confirmed);
        assert!((first[0].detection.confidence - 0.9).abs() < 1e-6);
        let id = first[0].track_id;

        // Second hit with a big confidence drop: EMA 0.5 -> 0.7, confirmed.
        let second = tracker.update(&[detection("honey", 10.0, 10.0, 20.0, 20.0, 0.5)]);
        assert_eq!(second.len(), 1);
        assert!(second[0].confirmed);
        assert_eq!(second[0].track_id, id);
        assert!(
            (second[0].detection.confidence - 0.7).abs() < 1e-6,
            "{:?}",
            second[0].detection.confidence
        );
        assert_eq!(tracker.confirmed_tracks().len(), 1);

        // Third hit: EMA 0.5 * 0.5 + 0.5 * 0.7 = 0.6.
        let third = tracker.update(&[detection("honey", 10.0, 10.0, 20.0, 20.0, 0.5)]);
        assert!((third[0].detection.confidence - 0.6).abs() < 1e-6);

        // Miss 1 and 2: survives (missed_frames == max_missed_frames).
        let miss1 = tracker.update(&[]);
        assert_eq!(miss1.len(), 1);
        assert_eq!(miss1[0].missed_frames, 1);
        let miss2 = tracker.update(&[]);
        assert_eq!(miss2.len(), 1);
        assert_eq!(miss2[0].missed_frames, 2);

        // Miss 3 exceeds max_missed_frames=2 -> expired.
        let miss3 = tracker.update(&[]);
        assert!(miss3.is_empty());
        assert_eq!(tracker.track_count(), 0);
        assert_eq!(tracker.total_expired(), 1);

        // Reappearing object gets a fresh track ID and starts tentative again.
        let again = tracker.update(&[detection("honey", 10.0, 10.0, 20.0, 20.0, 0.9)]);
        assert_eq!(again.len(), 1);
        assert_ne!(again[0].track_id, id);
        assert!(!again[0].confirmed);
        assert_eq!(again[0].hits, 1);
    }

    #[test]
    fn max_missed_zero_expires_on_first_miss() {
        let config = TrackerConfig {
            max_missed_frames: 0,
            ..TrackerConfig::default()
        };
        let mut tracker = IoUTracker::new(config);
        tracker.update(&[detection("honey", 10.0, 10.0, 10.0, 10.0, 0.9)]);
        assert_eq!(tracker.track_count(), 1);
        assert!(tracker.update(&[]).is_empty());
        assert_eq!(tracker.track_count(), 0);
    }

    #[test]
    fn tracker_handles_multiple_tokens_across_synthetic_frames() {
        let classes: Vec<_> = MULTI_TOKEN_COLORS
            .iter()
            .enumerate()
            .map(|(index, color)| {
                let hsv = rgb_to_hsv(*color);
                saturated_class(
                    &format!("token_{index}"),
                    &format!("Token {index}"),
                    TokenKind::Special,
                    (hsv[0] - 12.0).rem_euclid(360.0),
                    (hsv[0] + 12.0).rem_euclid(360.0),
                )
                .with_min_area(30)
            })
            .collect();
        let detector = CalibratedCvDetector::new(classes);
        let mut tracker = IoUTracker::new(TrackerConfig {
            iou_threshold: 0.2,
            centroid_distance_px: 50.0,
            max_missed_frames: 2,
            min_hits: 2,
            confidence_alpha: 0.6,
            bbox_alpha: 0.5,
        });
        let mut initial_ids: Option<Vec<u64>> = None;
        for tick in 0..8u32 {
            let frame = synthetic_multi_token_scene(tick);
            let detections = detector.detect(&frame);
            assert_eq!(detections.len(), 6, "tick {tick}");
            let tracks = tracker.update(&detections);
            assert_eq!(tracks.len(), 6, "tick {tick}");
            let mut ids: Vec<u64> = tracks.iter().map(|t| t.track_id).collect();
            ids.sort_unstable();
            match &initial_ids {
                None => initial_ids = Some(ids),
                Some(expected) => assert_eq!(&ids, expected, "tick {tick}"),
            }
            if tick >= 1 {
                assert_eq!(tracker.confirmed_tracks().len(), 6);
            }
        }
        assert_eq!(tracker.total_created(), 6);
        assert_eq!(tracker.total_expired(), 0);
        assert_eq!(tracker.current_frame(), 8);
        assert_eq!(tracker.active_detections().len(), 6);
    }

    #[test]
    fn temporal_smoother_ema_scalar_bbox_and_detection() {
        let mut smoother = TemporalSmoother::new(0.25);
        assert_eq!(smoother.smooth(1.0), 1.0);
        assert!((smoother.smooth(5.0) - 2.0).abs() < 1e-6);
        assert!((smoother.smooth(5.0) - 2.75).abs() < 1e-6);
        assert_eq!(smoother.last_value(), Some(2.75));
        smoother.reset();
        assert_eq!(smoother.last_value(), None);

        let mut bbox_smoother = TemporalSmoother::new(0.5);
        let first = bbox_smoother.smooth_bbox(BoundingBox::new(0.0, 0.0, 10.0, 10.0));
        assert_eq!(first, BoundingBox::new(0.0, 0.0, 10.0, 10.0));
        let second = bbox_smoother.smooth_bbox(BoundingBox::new(10.0, 20.0, 20.0, 30.0));
        assert_eq!(second, BoundingBox::new(5.0, 10.0, 15.0, 20.0));
        assert_eq!(
            bbox_smoother.last_bbox(),
            Some(BoundingBox::new(5.0, 10.0, 15.0, 20.0))
        );

        let mut det_smoother = TemporalSmoother::new(1.0);
        let det = detection("honey", 4.0, 6.0, 10.0, 8.0, 0.8);
        let smoothed = det_smoother.smooth_detection(&det);
        assert_eq!(smoothed.confidence, 0.8);
        assert_eq!(smoothed.bbox, det.bbox);
        assert_eq!(smoothed.centroid, det.centroid);
    }
}
