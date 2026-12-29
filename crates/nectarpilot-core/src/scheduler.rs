use crate::config::{PlanterConfig, PlanterTrackConfig};
use crate::error::CoreError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanterActionKind {
    Plant,
    Harvest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanterAction {
    pub at_minute: u32,
    pub track_id: String,
    pub field: String,
    pub planter: String,
    pub action: PlanterActionKind,
}

/// Deterministic greedy planner for the M0 scaffold.
///
/// It treats each of `max_planters` slots as a single track at a time and
/// round-robins configured tracks across free slots. Later milestones replace
/// this with a richer optimizer (nectar targets, loot windows, travel time).
pub struct PlanterPlanner;

impl PlanterPlanner {
    pub fn build(config: &PlanterConfig) -> Result<Vec<PlanterAction>, CoreError> {
        config_validate_for_planner(config)?;
        if !config.enabled || config.tracks.is_empty() {
            return Ok(Vec::new());
        }

        let horizon = config.horizon_minutes;
        let mut slot_free = vec![0u32; config.max_planters as usize];
        let mut next_track = 0usize;
        let mut actions = Vec::new();

        while let Some((slot, free_at)) = next_slot(&slot_free, horizon) {
            let track = &config.tracks[next_track % config.tracks.len()];
            next_track += 1;
            let harvest_at = free_at.saturating_add(track.cycle_minutes);
            if harvest_at > horizon {
                slot_free[slot] = horizon;
                continue;
            }

            actions.push(PlanterAction {
                at_minute: free_at,
                track_id: track.id.clone(),
                field: track.field.clone(),
                planter: track.planter.clone(),
                action: PlanterActionKind::Plant,
            });
            actions.push(PlanterAction {
                at_minute: harvest_at,
                track_id: track.id.clone(),
                field: track.field.clone(),
                planter: track.planter.clone(),
                action: PlanterActionKind::Harvest,
            });
            slot_free[slot] = harvest_at;

            if actions.len() > 20_000 {
                return Err(CoreError::Validation(
                    "planter schedule exceeds 20000 actions; reduce horizon or cycles".to_owned(),
                ));
            }
        }

        actions.sort_by_key(|a| {
            (
                a.at_minute,
                a.track_id.clone(),
                match a.action {
                    PlanterActionKind::Harvest => 0u8,
                    PlanterActionKind::Plant => 1u8,
                },
            )
        });
        Ok(actions)
    }

    /// Sample tracks used by the CLI demo when the user has not configured any.
    pub fn sample_tracks() -> Vec<PlanterTrackConfig> {
        vec![
            PlanterTrackConfig {
                id: "clay_1".to_owned(),
                field: "meadow".to_owned(),
                planter: "clay".to_owned(),
                cycle_minutes: 60,
                loot_interval_minutes: 45,
            },
            PlanterTrackConfig {
                id: "candy_1".to_owned(),
                field: "clover".to_owned(),
                planter: "candy".to_owned(),
                cycle_minutes: 90,
                loot_interval_minutes: 45,
            },
            PlanterTrackConfig {
                id: "hydro_1".to_owned(),
                field: "pine".to_owned(),
                planter: "hydro".to_owned(),
                cycle_minutes: 120,
                loot_interval_minutes: 45,
            },
        ]
    }
}

fn next_slot(slot_free: &[u32], horizon: u32) -> Option<(usize, u32)> {
    slot_free
        .iter()
        .enumerate()
        .filter(|(_, free)| **free < horizon)
        .min_by_key(|(index, free)| (**free, *index))
        .map(|(index, free)| (index, *free))
}

fn config_validate_for_planner(config: &PlanterConfig) -> Result<(), CoreError> {
    if !(1..=12).contains(&config.max_planters) {
        return Err(CoreError::Validation(
            "max_planters must be between 1 and 12".to_owned(),
        ));
    }
    if config.horizon_minutes == 0 || config.horizon_minutes > 1440 {
        return Err(CoreError::Validation(
            "horizon_minutes must be between 1 and 1440".to_owned(),
        ));
    }
    for track in &config.tracks {
        if track.cycle_minutes == 0 {
            return Err(CoreError::Validation(format!(
                "track {:?} cycle_minutes must be > 0",
                track.id
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> PlanterConfig {
        PlanterConfig {
            enabled: true,
            max_planters: 2,
            horizon_minutes: 240,
            tracks: PlanterPlanner::sample_tracks(),
        }
    }

    #[test]
    fn schedules_plants_and_harvests_within_horizon() {
        let actions = PlanterPlanner::build(&config()).unwrap();
        assert!(!actions.is_empty());
        assert!(actions.iter().all(|a| a.at_minute <= 240));
        assert!(actions.iter().any(|a| a.action == PlanterActionKind::Plant));
        assert!(actions
            .iter()
            .any(|a| a.action == PlanterActionKind::Harvest));
        // Sorted by time.
        assert!(actions.windows(2).all(|w| w[0].at_minute <= w[1].at_minute));
    }

    #[test]
    fn respects_max_concurrent_planters() {
        let actions = PlanterPlanner::build(&config()).unwrap();
        // At most two cycles can be active between any plant and harvest.
        let mut active = 0i32;
        let mut events: Vec<(u32, i32)> = actions
            .iter()
            .map(|a| {
                (
                    a.at_minute,
                    match a.action {
                        PlanterActionKind::Plant => 1,
                        PlanterActionKind::Harvest => -1,
                    },
                )
            })
            .collect();
        events.sort_by_key(|(t, delta)| (*t, *delta));
        for (_, delta) in events {
            active += delta;
            assert!(active <= 2, "more than max_planters active: {active}");
        }
    }

    #[test]
    fn disabled_planter_yields_no_actions() {
        let mut cfg = config();
        cfg.enabled = false;
        assert!(PlanterPlanner::build(&cfg).unwrap().is_empty());
    }

    #[test]
    fn zero_cycle_is_rejected() {
        let mut cfg = config();
        cfg.tracks[0].cycle_minutes = 0;
        assert!(PlanterPlanner::build(&cfg).is_err());
    }
}
