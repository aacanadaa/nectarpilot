use crate::curves::Curve;
use crate::model::{
    ActiveBuff, Detection, GatherState, HiveColor, MovementProfile, Point, TokenKind,
};
use crate::profiles::{ActionRule, ActionRuleTrigger, AiMovementProfile, RuleContext};
use crate::tokens::TokenClass;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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

// ---------------------------------------------------------------------------
// Wave 1 rich scorer
// ---------------------------------------------------------------------------

/// One tracked token observation fed to [`AiScorer`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenObservation {
    pub detection: Detection,
    /// Seconds elapsed since this token/class was first seen.
    pub age_secs: f32,
    /// Seconds elapsed since the token was last seen (0 = in this frame).
    pub last_seen_secs: f32,
    /// Number of nearby tokens of the same class within the cluster radius.
    pub cluster_count: u32,
    /// Distance from the player's hive hub in pixels.
    pub hub_distance_px: f32,
}

impl TokenObservation {
    /// Wrap a fresh detection with neutral observation metadata.
    pub fn new(detection: Detection) -> Self {
        Self {
            detection,
            age_secs: 0.0,
            last_seen_secs: 0.0,
            cluster_count: 1,
            hub_distance_px: 0.0,
        }
    }

    /// Builder-style override for the observation age.
    pub fn with_age_secs(mut self, age_secs: f32) -> Self {
        self.age_secs = age_secs;
        self
    }

    /// Builder-style override for seconds since last seen.
    pub fn with_last_seen_secs(mut self, last_seen_secs: f32) -> Self {
        self.last_seen_secs = last_seen_secs;
        self
    }

    /// Builder-style override for the cluster count.
    pub fn with_cluster_count(mut self, cluster_count: u32) -> Self {
        self.cluster_count = cluster_count;
        self
    }

    /// Builder-style override for the hub distance.
    pub fn with_hub_distance_px(mut self, hub_distance_px: f32) -> Self {
        self.hub_distance_px = hub_distance_px;
        self
    }
}

/// Explainable score components produced by [`AiScorer`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RichScoreBreakdown {
    pub class_id: String,
    /// Token weight plus any `PreferClass` action-rule bonuses.
    pub base_score: f32,
    /// Product of active buff multipliers scaled by buff curves.
    pub buff_multiplier: f32,
    /// Detection confidence clamped to `[0, 1]`.
    pub confidence_factor: f32,
    /// Penalty for travel time to the token.
    pub travel_penalty: f32,
    /// Penalty for distance from the hive hub (red-scaled when applicable).
    pub hub_reach_penalty: f32,
    /// Combined first-seen and last-seen decay factor.
    pub age_decay_factor: f32,
    /// Urgency bonus from the urgency curve (tokens close to expiry).
    pub urgency_curve_bonus: f32,
    /// Bonus for clustered tokens from the cluster curve.
    pub cluster_bonus: f32,
    /// Final priority score after penalties and bonuses.
    pub final_score: f32,
    /// Human-readable explanation of how the score was computed.
    pub reason: String,
}

/// Profile-driven, explainable token scorer.
#[derive(Debug, Clone)]
pub struct AiScorer {
    profile: AiMovementProfile,
}

fn normalize_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn lookup_curve<'a>(curves: &'a BTreeMap<String, Curve>, key: &str) -> Option<&'a Curve> {
    if let Some(curve) = curves.get(key) {
        return Some(curve);
    }
    let needle = normalize_key(key);
    if needle.is_empty() {
        return None;
    }
    curves
        .iter()
        .find(|(candidate, _)| normalize_key(candidate) == needle)
        .map(|(_, curve)| curve)
}

fn compute_buff_multiplier(curves: &BTreeMap<String, Curve>, buffs: &[ActiveBuff]) -> f32 {
    let product = buffs
        .iter()
        .filter(|buff| buff.remaining_seconds.is_finite() && buff.remaining_seconds > 0.0)
        .map(|buff| {
            let base = if buff.multiplier.is_finite() {
                buff.multiplier.clamp(0.1, 5.0)
            } else {
                1.0
            };
            let curve_factor = lookup_curve(curves, &buff.name)
                .map(|curve| {
                    let value = curve.eval(buff.remaining_seconds);
                    if value.is_finite() && value > 0.0 {
                        value.clamp(0.1, 5.0)
                    } else {
                        1.0
                    }
                })
                .unwrap_or(1.0);
            base * curve_factor
        })
        .product::<f32>();
    if product.is_finite() {
        product.clamp(0.1, 10.0)
    } else {
        1.0
    }
}

impl AiScorer {
    pub fn new(profile: AiMovementProfile) -> Self {
        Self { profile }
    }

    pub fn profile(&self) -> &AiMovementProfile {
        &self.profile
    }

    /// Minimum score needed before moving to a token, given its cluster count.
    pub fn effective_movement_threshold(&self, cluster_count: u32) -> f32 {
        let picker = &self.profile.tuning.weighted_picker;
        let base = picker.base_movement_threshold.max(0.0);
        let curve = picker.movement_threshold_curve.eval(cluster_count as f32);
        let value = (base + curve).max(0.0);
        if value.is_finite() {
            value
        } else {
            base
        }
    }

    /// Normalized flame-heat handling factor in `[0, 1]`.
    ///
    /// `0.0` at or below `flame_heat_low_cut`, `1.0` at or above
    /// `flame_heat_full_threshold`, and linear in between.
    pub fn flame_heat_scale(&self, heat: f32) -> f32 {
        let red = &self.profile.tuning.red_gather;
        if !heat.is_finite() {
            return 0.0;
        }
        let low = red.flame_heat_low_cut;
        let full = red.flame_heat_full_threshold;
        if heat <= low {
            0.0
        } else if heat >= full || full <= low {
            1.0
        } else {
            ((heat - low) / (full - low)).clamp(0.0, 1.0)
        }
    }

    /// Synthetic priority score for returning to the sprinkler.
    ///
    /// Returns `None` while the sprinkler cooldown gate is active (red gather
    /// may skip that gate via `red_gather.skip_sprinkler_cooldown`).
    pub fn synthetic_sprinkler_score(
        &self,
        elapsed_since_return_secs: f32,
        state: &GatherState,
    ) -> Option<f32> {
        let picker = &self.profile.tuning.weighted_picker;
        let red = &self.profile.tuning.red_gather;
        let is_red = self.profile.hive == HiveColor::Red;
        let elapsed = if elapsed_since_return_secs.is_finite() {
            elapsed_since_return_secs.max(0.0)
        } else {
            0.0
        };
        let cooldown = picker.sprinkler_cooldown_secs.max(0.0);
        if elapsed < cooldown && !(is_red && red.skip_sprinkler_cooldown) {
            return None;
        }
        let curve = if is_red {
            &red.synthetic_rts_curve
        } else {
            &picker.synthetic_rts_curve
        };
        let scale = if is_red {
            red.sprinkler_synthetic_score_scale.max(0.0)
        } else {
            1.0
        };
        let buffs = compute_buff_multiplier(&self.profile.buff_curves, &state.buffs);
        let value = curve.eval(elapsed).max(0.0) * buffs * scale;
        if value.is_finite() {
            Some(value)
        } else {
            None
        }
    }

    /// Score one observation with full explainability.
    ///
    /// Returns `None` when the class is gated off, has no positive weight (and
    /// no `PreferClass` bonus), or falls below the profile's confidence floor.
    pub fn score_observation(
        &self,
        observation: &TokenObservation,
        origin: Point,
        state: &GatherState,
    ) -> Option<RichScoreBreakdown> {
        let profile = &self.profile;
        let detection = &observation.detection;
        let class_id = detection.class_id.as_str();

        if profile.collection_gates.get(class_id).copied() == Some(false) {
            return None;
        }

        let raw_weight = profile
            .base_token_weights
            .get(class_id)
            .copied()
            .unwrap_or(0.0);
        if !raw_weight.is_finite() || raw_weight < 0.0 {
            return None;
        }
        let prefer_bonus: f32 = profile
            .action_rules
            .iter()
            .filter_map(|rule| match rule {
                ActionRule::PreferClass {
                    class_id: preferred,
                    bonus,
                } if preferred == class_id && bonus.is_finite() && *bonus > 0.0 => Some(*bonus),
                _ => None,
            })
            .sum();
        let base_score = raw_weight + prefer_bonus;
        if !base_score.is_finite() || base_score <= 0.0 {
            return None;
        }

        let confidence_factor = detection.confidence.clamp(0.0, 1.0);
        if !confidence_factor.is_finite() {
            return None;
        }
        let picker = &profile.tuning.weighted_picker;
        let red = &profile.tuning.red_gather;
        let is_red = profile.hive == HiveColor::Red;
        let match_confidence = picker.match_confidence.clamp(0.0, 1.0);
        if confidence_factor < match_confidence {
            return None;
        }

        let buff_multiplier = compute_buff_multiplier(&profile.buff_curves, &state.buffs);

        let distance_px = origin.distance_to(&detection.centroid);
        let distance_px = if distance_px.is_finite() {
            distance_px.max(0.0)
        } else {
            f32::MAX
        };
        let move_speed = picker.move_speed.max(1.0);
        let travel_seconds = distance_px / move_speed;
        let safety_margin = picker.safety_margin.max(0.0);
        let travel_penalty = picker
            .travel_penalty
            .eval(travel_seconds * (1.0 + safety_margin))
            .max(0.0);

        let hub_distance = if observation.hub_distance_px.is_finite() {
            observation.hub_distance_px.max(0.0)
        } else {
            0.0
        };
        let mut hub_penalty = picker
            .hub_reach_penalty
            .eval(hub_distance / 100.0)
            .max(0.0);
        if is_red {
            hub_penalty *= red.hub_reach_penalty.max(0.0);
        }
        let hub_taper_floor = picker.hub_taper_floor.clamp(0.0, 1.0);
        // Hub penalty may never remove more than `1 - hub_taper_floor` of the
        // base score, so a token near the hive hub remains reachable.
        let hub_penalty_cap = base_score * (1.0 - hub_taper_floor).max(0.0);
        let hub_reach_penalty = if hub_penalty.is_finite() {
            hub_penalty.min(hub_penalty_cap)
        } else {
            hub_penalty_cap
        };

        let age = if observation.age_secs.is_finite() {
            observation.age_secs.max(0.0)
        } else {
            0.0
        };
        let last_seen = if observation.last_seen_secs.is_finite() {
            observation.last_seen_secs.max(0.0)
        } else {
            0.0
        };
        let first_seen_factor = picker.first_seen_decay.eval(age).max(0.0);
        let last_seen_factor = picker.last_seen_decay.eval(last_seen).max(0.0);
        let age_decay_factor = (first_seen_factor * last_seen_factor).clamp(0.0, 1.0);

        let lifespan = TokenClass::from_id(class_id)
            .map(|class| class.default_lifespan_secs())
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(10.0);
        let age_fraction = (age / lifespan).clamp(0.0, 1.0);
        let urgency_floor = picker.urgency_bonus_weight_min.max(0.0);
        let urgency_curve_bonus = picker.urgency_curve.eval(age_fraction).max(0.0)
            * base_score.max(urgency_floor);
        let cluster_bonus = picker
            .cluster_curve
            .eval(observation.cluster_count as f32)
            .max(0.0)
            * base_score;

        let weighted = base_score * buff_multiplier * confidence_factor * age_decay_factor;
        let raw_final = weighted - travel_penalty - hub_reach_penalty
            + urgency_curve_bonus
            + cluster_bonus;
        let final_score = if raw_final.is_finite() {
            raw_final.max(0.0)
        } else {
            0.0
        };

        let reason = format!(
            "{class_id}: base {base_score:.3} (weight {raw_weight:.2}, prefer +{prefer_bonus:.2}) \
             x buff {buff_multiplier:.2} x conf {confidence_factor:.2} x age {age_decay_factor:.2} \
             - travel {travel_penalty:.3} - hub {hub_reach_penalty:.3} \
             + urgency {urgency_curve_bonus:.3} + cluster {cluster_bonus:.3} = {final_score:.3}{}",
            if is_red { " [red]" } else { "" }
        );

        Some(RichScoreBreakdown {
            class_id: detection.class_id.clone(),
            base_score,
            buff_multiplier,
            confidence_factor,
            travel_penalty,
            hub_reach_penalty,
            age_decay_factor,
            urgency_curve_bonus,
            cluster_bonus,
            final_score,
            reason,
        })
    }

    /// Pick the highest-scoring observation that clears the movement threshold.
    ///
    /// In red-hive profiles, a class needs at least
    /// `red_gather.min_matches_for_pick` scoreable observations in the batch
    /// before it can be selected. Ties break by smaller distance to `origin`,
    /// then by earlier index.
    pub fn select_best_observation(
        &self,
        observations: &[TokenObservation],
        origin: Point,
        state: &GatherState,
    ) -> Option<(usize, RichScoreBreakdown)> {
        let profile = &self.profile;
        let is_red = profile.hive == HiveColor::Red;
        let min_matches = profile.tuning.red_gather.min_matches_for_pick.max(1) as usize;
        let mut best: Option<(usize, RichScoreBreakdown, f32)> = None;

        for (index, observation) in observations.iter().enumerate() {
            let Some(score) = self.score_observation(observation, origin, state) else {
                continue;
            };
            let threshold = self.effective_movement_threshold(observation.cluster_count);
            if score.final_score < threshold {
                continue;
            }
            if is_red {
                let class_id = observation.detection.class_id.as_str();
                let matches = observations
                    .iter()
                    .filter(|other| other.detection.class_id == class_id)
                    .filter(|other| self.score_observation(other, origin, state).is_some())
                    .count();
                if matches < min_matches {
                    continue;
                }
            }
            let distance = origin.distance_to(&observation.detection.centroid);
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

    /// Evaluate the profile's action rules against the given runtime context.
    ///
    /// If the context trigger is not satisfied, no rules are emitted. Beyond
    /// that, `ReturnToSprinkler` needs sprinkler availability (or flame / ready
    /// triggers), `ExecutePattern` needs the pattern to be both declared by the
    /// profile and available in the context, and `PreferClass` respects the
    /// optional candidate class and recent-class filters.
    pub fn evaluate_action_rules(&self, ctx: &RuleContext) -> Vec<ActionRule> {
        if !ctx.trigger.is_satisfied(ctx) {
            return Vec::new();
        }
        let profile = &self.profile;
        let flame_low_cut = profile.tuning.red_gather.flame_heat_low_cut;
        profile
            .action_rules
            .iter()
            .filter(|rule| match rule {
                ActionRule::ReturnToSprinkler => {
                    if ctx.sprinkler_available {
                        true
                    } else {
                        let flame_ready = ctx
                            .flame_heat
                            .is_some_and(|heat| heat.is_finite() && heat >= flame_low_cut);
                        let trigger_ready = matches!(
                            ctx.trigger,
                            ActionRuleTrigger::SprinklerReady
                                | ActionRuleTrigger::FlameHigh { .. }
                        );
                        flame_ready || trigger_ready
                    }
                }
                ActionRule::ExecutePattern { pattern } => {
                    let profile_declares = profile.patterns.is_empty()
                        || profile.patterns.iter().any(|p| p == pattern);
                    profile_declares && ctx.pattern_available(pattern)
                }
                ActionRule::PreferClass { class_id, .. } => {
                    let class_ok = ctx
                        .class_id
                        .as_deref()
                        .map_or(true, |candidate| normalize_key(candidate) == normalize_key(class_id));
                    let recent_ok = ctx.recent_classes.is_empty()
                        || ctx.has_recent_class(class_id);
                    class_ok && recent_ok
                }
            })
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BoundingBox, HiveColor};
    use crate::profiles::{
        all_hives_profile, blue_eco_profile, blue_profile, mixed_profile, red_profile,
    };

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

    // ---- Wave 1 AiScorer tests ----

    fn obs(class_id: &str, confidence: f32, x: f32, y: f32) -> TokenObservation {
        TokenObservation::new(detection(class_id, TokenKind::Special, confidence, x, y))
    }

    #[test]
    fn ai_scorer_rejects_gated_missing_and_low_confidence() {
        let profile = blue_profile();
        let scorer = AiScorer::new(profile);
        let origin = Point::new(0.0, 0.0);
        let state = GatherState::default();

        // Gated-off hazard class.
        assert!(scorer
            .score_observation(&obs("fuzz_ball", 0.99, 10.0, 0.0), origin, &state)
            .is_none());
        // Positive weights work.
        let good = scorer
            .score_observation(&obs("pop_star", 0.95, 40.0, 0.0), origin, &state)
            .unwrap();
        assert!(good.final_score > 0.0);
        assert!(good.reason.contains("pop_star"));
        assert!(good.reason.contains("base"));
        // Class without any weight in a custom profile is excluded.
        let mut sparse = blue_profile();
        sparse.base_token_weights.clear();
        sparse.base_token_weights.insert("honey".to_owned(), 2.0);
        sparse.action_rules.clear();
        let sparse_scorer = AiScorer::new(sparse);
        assert!(sparse_scorer
            .score_observation(&obs("pollen", 0.95, 10.0, 0.0), origin, &state)
            .is_none());
        assert!(sparse_scorer
            .score_observation(&obs("honey", 0.95, 10.0, 0.0), origin, &state)
            .is_some());
        // Confidence below match_confidence is rejected.
        assert!(scorer
            .score_observation(&obs("pop_star", 0.2, 40.0, 0.0), origin, &state)
            .is_none());
    }

    #[test]
    fn ai_scorer_applies_curves_for_travel_hub_cluster_and_age() {
        let scorer = AiScorer::new(blue_profile());
        let origin = Point::new(0.0, 0.0);
        let state = GatherState::default();

        let near = scorer
            .score_observation(&obs("pop_star", 0.9, 50.0, 0.0), origin, &state)
            .unwrap();
        let far = scorer
            .score_observation(&obs("pop_star", 0.9, 600.0, 0.0), origin, &state)
            .unwrap();
        assert!(far.travel_penalty > near.travel_penalty);
        assert!(far.final_score < near.final_score);

        let hub_far = scorer
            .score_observation(
                &obs("pop_star", 0.9, 50.0, 0.0).with_hub_distance_px(500.0),
                origin,
                &state,
            )
            .unwrap();
        assert!(hub_far.hub_reach_penalty > near.hub_reach_penalty);
        assert!(hub_far.final_score < near.final_score);

        let fresh = scorer
            .score_observation(&obs("pop_star", 0.9, 50.0, 0.0), origin, &state)
            .unwrap();
        let old = scorer
            .score_observation(
                &obs("pop_star", 0.9, 50.0, 0.0).with_age_secs(12.0),
                origin,
                &state,
            )
            .unwrap();
        let stale = scorer
            .score_observation(
                &obs("pop_star", 0.9, 50.0, 0.0).with_last_seen_secs(8.0),
                origin,
                &state,
            )
            .unwrap();
        assert!(old.age_decay_factor < fresh.age_decay_factor);
        assert!(stale.age_decay_factor < fresh.age_decay_factor);
        assert!(old.urgency_curve_bonus > fresh.urgency_curve_bonus);
        assert!(old.reason.contains("age"));

        let clustered = scorer
            .score_observation(
                &obs("pop_star", 0.9, 50.0, 0.0).with_cluster_count(6),
                origin,
                &state,
            )
            .unwrap();
        assert!(clustered.cluster_bonus > fresh.cluster_bonus);
        assert!(clustered.final_score > fresh.final_score);
        assert!(clustered.reason.contains("cluster"));
    }

    #[test]
    fn ai_scorer_uses_buff_curves_and_prefer_class_bonus() {
        let scorer = AiScorer::new(blue_profile());
        let origin = Point::new(0.0, 0.0);
        let mut state = GatherState::default();
        let plain = scorer
            .score_observation(&obs("golden_bubble", 0.9, 30.0, 0.0), origin, &state)
            .unwrap();
        state.buffs.push(ActiveBuff {
            name: "Pop Star".to_owned(), // tolerant alias of pop_star curve key
            multiplier: 1.5,
            remaining_seconds: 10.0,
        });
        let buffed = scorer
            .score_observation(&obs("golden_bubble", 0.9, 30.0, 0.0), origin, &state)
            .unwrap();
        assert!(buffed.buff_multiplier > plain.buff_multiplier);
        assert!(buffed.final_score > plain.final_score);
        // Expired buffs are ignored.
        state.buffs[0].remaining_seconds = 0.0;
        let expired = scorer
            .score_observation(&obs("golden_bubble", 0.9, 30.0, 0.0), origin, &state)
            .unwrap();
        assert_eq!(expired.buff_multiplier, plain.buff_multiplier);

        // PreferClass rule bonus is folded into base score.
        let with_rule = scorer
            .score_observation(&obs("pop_star", 0.9, 30.0, 0.0), origin, &GatherState::default())
            .unwrap();
        let mut no_rules = blue_profile();
        no_rules.action_rules.retain(|rule| !matches!(rule, ActionRule::PreferClass { .. }));
        let without_rule = AiScorer::new(no_rules)
            .score_observation(&obs("pop_star", 0.9, 30.0, 0.0), origin, &GatherState::default())
            .unwrap();
        assert!(with_rule.base_score > without_rule.base_score);
        assert!((with_rule.base_score - without_rule.base_score - 1.5).abs() < 1e-4);
    }

    #[test]
    fn ai_scorer_select_best_respects_threshold_and_tie_break() {
        let scorer = AiScorer::new(blue_profile());
        let origin = Point::new(0.0, 0.0);
        let state = GatherState::default();
        let observations = vec![
            obs("honey", 0.95, 300.0, 0.0),
            obs("honey", 0.95, 60.0, 0.0),
            obs("pop_star", 0.95, 120.0, 0.0),
        ];
        let (index, score) = scorer
            .select_best_observation(&observations, origin, &state)
            .unwrap();
        assert_eq!(index, 2, "pop_star should outrank nearby honey");
        assert_eq!(score.class_id, "pop_star");

        let mut picky = blue_profile();
        picky.tuning.weighted_picker.base_movement_threshold = 1_000.0;
        let picky_scorer = AiScorer::new(picky);
        assert!(picky_scorer
            .select_best_observation(&observations, origin, &state)
            .is_none());
        assert!(scorer.effective_movement_threshold(0) > 0.0);
    }

    #[test]
    fn red_gather_overrides_affect_scoring_and_cooldown() {
        // Build a red profile with blue's exact weights/tuning to isolate red overrides.
        let blue = blue_profile();
        let mut red = blue.clone();
        red.hive = HiveColor::Red;
        red.tuning.weighted_picker.sprinkler_cooldown_secs = 2.0;
        red.tuning.red_gather.min_matches_for_pick = 2;
        red.tuning.red_gather.hub_reach_penalty = 2.0;
        red.tuning.red_gather.sprinkler_synthetic_score_scale = 0.35;
        red.tuning.red_gather.skip_sprinkler_cooldown = true;
        red.tuning.red_gather.flame_heat_low_cut = 0.2;
        red.tuning.red_gather.flame_heat_full_threshold = 0.8;

        let blue_scorer = AiScorer::new(blue.clone());
        let red_scorer = AiScorer::new(red.clone());
        let origin = Point::new(0.0, 0.0);
        let state = GatherState::default();
        let far_from_hub = obs("pop_star", 0.9, 50.0, 0.0).with_hub_distance_px(600.0);

        let blue_breakdown = blue_scorer
            .score_observation(&far_from_hub, origin, &state)
            .unwrap();
        let red_breakdown = red_scorer
            .score_observation(&far_from_hub, origin, &state)
            .unwrap();
        assert!(red_breakdown.reason.contains("[red]"));
        // Red hub penalty is scaled up (capped by hub taper floor).
        assert!(red_breakdown.hub_reach_penalty >= blue_breakdown.hub_reach_penalty);

        // min_matches_for_pick: single observation cannot be selected in red hive.
        let single = vec![obs("pop_star", 0.9, 60.0, 0.0)];
        assert!(red_scorer
            .select_best_observation(&single, origin, &state)
            .is_none());
        let pair = vec![
            obs("pop_star", 0.9, 60.0, 0.0),
            obs("pop_star", 0.9, 80.0, 0.0),
        ];
        assert!(red_scorer
            .select_best_observation(&pair, origin, &state)
            .is_some());
        // Blue profiles (min_matches not applied) accept a single observation.
        assert!(blue_scorer
            .select_best_observation(&single, origin, &state)
            .is_some());

        // Synthetic sprinkler score: cooldown gate differs between blue and red.
        assert!(blue_scorer.synthetic_sprinkler_score(0.5, &state).is_none());
        let blue_rts = blue_scorer.synthetic_sprinkler_score(3.0, &state).unwrap();
        let red_rts = red_scorer.synthetic_sprinkler_score(0.5, &state).unwrap();
        assert!(blue_rts > 0.0);
        assert!(red_rts > 0.0);
        // Red scale 0.35 applied to red curve.
        let expected_red = red.tuning.red_gather.synthetic_rts_curve.eval(0.5) * 0.35;
        assert!((red_rts - expected_red).abs() < 1e-4);

        let mut no_skip = red.clone();
        no_skip.tuning.red_gather.skip_sprinkler_cooldown = false;
        let no_skip_scorer = AiScorer::new(no_skip);
        assert!(no_skip_scorer
            .synthetic_sprinkler_score(0.5, &state)
            .is_none());
        assert!(no_skip_scorer
            .synthetic_sprinkler_score(2.5, &state)
            .is_some());

        // Flame heat scale is piecewise linear between low cut and full threshold.
        assert_eq!(red_scorer.flame_heat_scale(0.1), 0.0);
        assert_eq!(red_scorer.flame_heat_scale(0.9), 1.0);
        assert!((red_scorer.flame_heat_scale(0.5) - 0.5).abs() < 1e-5);
        assert_eq!(red_scorer.flame_heat_scale(f32::NAN), 0.0);

        // Built-in red profile is valid and red-specific.
        let builtin_red = AiScorer::new(red_profile());
        assert_eq!(builtin_red.profile().hive, HiveColor::Red);
        assert_eq!(builtin_red.profile().tuning.red_gather.min_matches_for_pick, 2);
    }

    #[test]
    fn evaluate_action_rules_filters_by_context() {
        let scorer = AiScorer::new(blue_profile());
        let default_ctx = RuleContext::default();
        let all = scorer.evaluate_action_rules(&default_ctx);
        assert_eq!(all.len(), scorer.profile().action_rules.len());
        assert!(all.contains(&ActionRule::ReturnToSprinkler));
        assert!(all.contains(&ActionRule::ExecutePattern {
            pattern: "sprinkler_shift".to_owned()
        }));

        // Unavailable pattern removes its ExecutePattern rule.
        let ctx = RuleContext {
            available_patterns: vec!["field_sweep".to_owned()],
            ..RuleContext::default()
        };
        let filtered = scorer.evaluate_action_rules(&ctx);
        assert!(!filtered.iter().any(|rule| matches!(
            rule,
            ActionRule::ExecutePattern { pattern } if pattern == "sprinkler_shift"
        )));
        assert!(filtered.contains(&ActionRule::ReturnToSprinkler));

        // Sprinkler unavailable removes ReturnToSprinkler unless flame is hot.
        let mut ctx = RuleContext {
            sprinkler_available: false,
            ..RuleContext::default()
        };
        assert!(!scorer
            .evaluate_action_rules(&ctx)
            .contains(&ActionRule::ReturnToSprinkler));
        ctx.flame_heat = Some(0.5);
        assert!(scorer
            .evaluate_action_rules(&ctx)
            .contains(&ActionRule::ReturnToSprinkler));

        // Candidate class filter keeps matching PreferClass rules only.
        let ctx = RuleContext {
            class_id: Some("pop_star".to_owned()),
            ..RuleContext::default()
        };
        let preferred = scorer.evaluate_action_rules(&ctx);
        assert!(preferred.contains(&ActionRule::PreferClass {
            class_id: "pop_star".to_owned(),
            bonus: 1.5,
        }));
        assert!(!preferred.iter().any(|rule| matches!(
            rule,
            ActionRule::PreferClass { class_id, .. } if class_id != "pop_star"
        )));

        // Unsatisfied triggers short-circuit to no rules.
        let mut ctx = RuleContext {
            trigger: ActionRuleTrigger::BuffGained {
                buff: "pop_star".to_owned(),
            },
            ..RuleContext::default()
        };
        assert!(scorer.evaluate_action_rules(&ctx).is_empty());
        ctx.active_buffs.push("pop_star".to_owned());
        assert!(!scorer.evaluate_action_rules(&ctx).is_empty());
        let periodic = RuleContext {
            trigger: ActionRuleTrigger::Periodic { elapsed_secs: 5.0 },
            elapsed_secs: 10.0,
            ..RuleContext::default()
        };
        assert_eq!(
            scorer.evaluate_action_rules(&periodic).len(),
            scorer.profile().action_rules.len()
        );
    }

    #[test]
    fn all_builtin_profiles_score_a_realistic_observation() {
        let origin = Point::new(100.0, 100.0);
        let state = GatherState::default();
        for profile in [
            blue_profile(),
            blue_eco_profile(),
            red_profile(),
            mixed_profile(),
            all_hives_profile(),
        ] {
            let scorer = AiScorer::new(profile.clone());
            let observation = obs("pollen", 0.9, 160.0, 120.0)
                .with_age_secs(1.0)
                .with_cluster_count(2)
                .with_hub_distance_px(40.0);
            let breakdown = scorer
                .score_observation(&observation, origin, &state)
                .unwrap_or_else(|| panic!("{} should score pollen", profile.name));
            assert!(breakdown.final_score.is_finite());
            assert!(breakdown.final_score > 0.0);
            // Converting to the basic profile yields a comparable scorer input.
            let basic = profile.to_basic_movement_profile();
            assert!(!basic.target_classes.is_empty());
        }
    }
}
