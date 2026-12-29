use crate::model::{ActiveBuff, Detection, GatherState, MovementProfile, Point, TokenKind};

/// Explainable score components for one candidate detection.
#[derive(Debug, Clone, PartialEq)]
pub struct ScoreBreakdown {
    pub class_id: String,
    pub base_score: f32,
    pub buff_multiplier: f32,
    pub confidence_factor: f32,
    pub distance_penalty: f32,
    pub urgency_bonus: f32,
    pub final_score: f32,
}

/// Deterministic, explainable token priority scorer.
#[derive(Debug, Clone)]
pub struct PriorityScorer {
    profile: MovementProfile,
}

impl PriorityScorer {
    pub fn new(profile: MovementProfile) -> Self {
        Self { profile }
    }

    pub fn profile(&self) -> &MovementProfile {
        &self.profile
    }

    /// Product of active buff multipliers, clamped to a sane range.
    pub fn buff_multiplier(buffs: &[ActiveBuff]) -> f32 {
        let product = buffs
            .iter()
            .filter(|b| b.remaining_seconds > 0.0)
            .map(|b| {
                if b.multiplier.is_finite() {
                    b.multiplier.clamp(0.1, 5.0)
                } else {
                    1.0
                }
            })
            .product::<f32>();
        product.clamp(0.1, 10.0)
    }

    /// Score one detection, or return `None` when it is filtered out.
    pub fn score(
        &self,
        detection: &Detection,
        origin: Point,
        state: &GatherState,
    ) -> Option<ScoreBreakdown> {
        if !self.profile.target_classes.is_empty()
            && !self.profile.target_classes.contains(&detection.class_id)
        {
            return None;
        }

        let distance = origin.distance_to(&detection.centroid);
        if self.profile.max_target_distance_px > 0.0
            && distance > self.profile.max_target_distance_px
        {
            return None;
        }

        let base = *self
            .profile
            .base_weights
            .get(&detection.class_id)
            .unwrap_or(&1.0);
        let class_mult = *self
            .profile
            .class_multipliers
            .get(&detection.class_id)
            .unwrap_or(&1.0);
        let buff_multiplier = Self::buff_multiplier(&state.buffs);
        let confidence_factor = detection.confidence.clamp(0.0, 1.0);
        let distance_penalty =
            (distance / 100.0) * self.profile.distance_penalty_per_100px.max(0.0);
        let urgency_bonus = if detection.kind == TokenKind::Special
            || self
                .profile
                .high_value_classes
                .contains(&detection.class_id)
        {
            self.profile.special_urgency_bonus
        } else {
            0.0
        };

        let final_score = ((base * class_mult * buff_multiplier * confidence_factor)
            - distance_penalty
            + urgency_bonus)
            .max(0.0);

        Some(ScoreBreakdown {
            class_id: detection.class_id.clone(),
            base_score: base * class_mult,
            buff_multiplier,
            confidence_factor,
            distance_penalty,
            urgency_bonus,
            final_score,
        })
    }

    /// Pick the highest-scoring candidate, breaking ties by smaller distance.
    pub fn select_best(
        &self,
        detections: &[Detection],
        origin: Point,
        state: &GatherState,
    ) -> Option<(usize, ScoreBreakdown)> {
        let mut best: Option<(usize, ScoreBreakdown, f32)> = None;

        for (index, detection) in detections.iter().enumerate() {
            let Some(score) = self.score(detection, origin, state) else {
                continue;
            };
            if score.final_score < self.profile.min_score {
                continue;
            }
            let distance = origin.distance_to(&detection.centroid);
            let replace = match &best {
                None => true,
                Some((_, current, current_distance)) => {
                    score.final_score > current.final_score + 1e-6
                        || ((score.final_score - current.final_score).abs() <= 1e-6
                            && distance < *current_distance)
                }
            };
            if replace {
                best = Some((index, score, distance));
            }
        }

        best.map(|(index, score, _)| (index, score))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BoundingBox, HiveColor};

    fn detection(class_id: &str, kind: TokenKind, confidence: f32, x: f32, y: f32) -> Detection {
        Detection {
            class_id: class_id.to_owned(),
            label: class_id.to_owned(),
            kind,
            confidence,
            bbox: BoundingBox::new(x - 5.0, y - 5.0, 10.0, 10.0),
            centroid: Point::new(x, y),
            area_px: 100,
        }
    }

    #[test]
    fn buffs_increase_score() {
        let scorer = PriorityScorer::new(MovementProfile::balanced(HiveColor::Blue));
        let target = detection("pollen", TokenKind::Pollen, 0.9, 60.0, 80.0);
        let origin = Point::new(0.0, 0.0);
        let plain = scorer
            .score(&target, origin, &GatherState::default())
            .unwrap();
        let buffed = scorer
            .score(
                &target,
                origin,
                &GatherState {
                    buffs: vec![ActiveBuff {
                        name: "honey_made".to_owned(),
                        multiplier: 1.25,
                        remaining_seconds: 30.0,
                    }],
                    ..GatherState::default()
                },
            )
            .unwrap();
        assert!(buffed.final_score > plain.final_score);
        assert!(buffed.buff_multiplier > 1.0);
    }

    #[test]
    fn expired_buff_is_ignored() {
        let multiplier = PriorityScorer::buff_multiplier(&[ActiveBuff {
            name: "expired".to_owned(),
            multiplier: 4.0,
            remaining_seconds: 0.0,
        }]);
        assert_eq!(multiplier, 1.0);
    }

    #[test]
    fn distance_penalizes_and_filters() {
        let scorer = PriorityScorer::new(MovementProfile::balanced(HiveColor::Blue));
        let origin = Point::new(0.0, 0.0);
        let near = detection("pollen", TokenKind::Pollen, 0.9, 50.0, 0.0);
        let far = detection("pollen", TokenKind::Pollen, 0.9, 800.0, 0.0);
        let near_score = scorer
            .score(&near, origin, &GatherState::default())
            .unwrap();
        let far_score = scorer.score(&far, origin, &GatherState::default()).unwrap();
        assert!(near_score.final_score > far_score.final_score);
        let too_far = detection("pollen", TokenKind::Pollen, 0.9, 5000.0, 0.0);
        assert!(scorer
            .score(&too_far, origin, &GatherState::default())
            .is_none());
    }

    #[test]
    fn select_best_prefers_high_value_and_skips_unknown_class() {
        let scorer = PriorityScorer::new(MovementProfile::for_mode(HiveColor::Blue, "ultra"));
        let origin = Point::new(160.0, 100.0);
        let detections = vec![
            detection("pollen", TokenKind::Pollen, 0.95, 180.0, 100.0),
            detection("precise_mark", TokenKind::Special, 0.9, 200.0, 100.0),
            detection("hazard", TokenKind::Hazard, 0.99, 161.0, 100.0),
        ];
        let (index, score) = scorer
            .select_best(&detections, origin, &GatherState::default())
            .unwrap();
        assert_eq!(index, 1);
        assert_eq!(score.class_id, "precise_mark");
        assert!(score.urgency_bonus > 0.0);
    }

    #[test]
    fn select_best_breaks_ties_by_distance() {
        let scorer = PriorityScorer::new(MovementProfile::balanced(HiveColor::Blue));
        let origin = Point::new(0.0, 0.0);
        let detections = vec![
            detection("honey", TokenKind::Honey, 0.8, 150.0, 0.0),
            detection("honey", TokenKind::Honey, 0.8, 50.0, 0.0),
        ];
        let (index, _) = scorer
            .select_best(&detections, origin, &GatherState::default())
            .unwrap();
        assert_eq!(index, 1);
    }
}
