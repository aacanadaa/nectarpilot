//! Field routing and navigation graph (Wave 2).
//!
//! [`FieldRouter`] holds a deterministic waypoint graph covering the hive,
//! the cannon, and all 17 Bee Swarm Simulator fields. Routes are computed with
//! Dijkstra over explicit segment weights and compile down to [`FlatStep`]
//! streams that [`crate::state_machine::execute_flat_steps`] can replay.

use std::collections::{BTreeMap, BTreeSet};

use nectarpilot_script::{FlatStep, PathObservation, PathTestCase, PathTestResult, PathTestSuite};
use serde::{Deserialize, Serialize};

use crate::context::EngineError;

/// The 17 Bee Swarm Simulator field node ids.
pub const FIELD_NODES: [&str; 17] = [
    "sunflower",
    "dandelion",
    "mushroom",
    "blue_flower",
    "clover",
    "strawberry",
    "spider",
    "bamboo",
    "pineapple",
    "stump",
    "cactus",
    "pumpkin",
    "pine_tree",
    "rose",
    "mountain_top",
    "pepper",
    "coconut",
];

/// All 19 route nodes: hive, cannon, and the 17 fields.
pub const ROUTE_NODES: [&str; 19] = [
    "hive",
    "cannon",
    "sunflower",
    "dandelion",
    "mushroom",
    "blue_flower",
    "clover",
    "strawberry",
    "spider",
    "bamboo",
    "pineapple",
    "stump",
    "cactus",
    "pumpkin",
    "pine_tree",
    "rose",
    "mountain_top",
    "pepper",
    "coconut",
];

/// Way this route segment is traversed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TravelMethod {
    /// Walk along the ground with camera yaw + directional input.
    Walk,
    /// Launch from the cannon toward a field.
    Cannon,
    /// Reserved for direct hive/field warps.
    Teleport,
}

/// One routed hop between two nodes with precompiled flat steps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteSegment {
    pub from: String,
    pub to: String,
    pub method: TravelMethod,
    pub steps: Vec<FlatStep>,
    pub est_seconds: f32,
}

/// Normalize an arbitrary node/field alias to its canonical id.
pub fn resolve_node(name: &str) -> Option<&'static str> {
    let key: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let canonical = match key.as_str() {
        "hive" | "hivehub" | "hub" => "hive",
        "cannon" | "thecannon" => "cannon",
        "sunflower" | "sunflowerfield" | "meadow" => "sunflower",
        "dandelion" | "dandelionfield" => "dandelion",
        "mushroom" | "mushroomfield" | "mushrooms" => "mushroom",
        "blueflower" | "blueflowerfield" | "blue" => "blue_flower",
        "clover" | "cloverfield" => "clover",
        "strawberry" | "strawberryfield" | "strawberries" => "strawberry",
        "spider" | "spiderfield" => "spider",
        "bamboo" | "bamboofield" => "bamboo",
        "pineapple" | "pineapplepatch" | "pineapplefield" => "pineapple",
        "stump" | "stumpfield" => "stump",
        "cactus" | "cactusfield" | "cacti" => "cactus",
        "pumpkin" | "pumpkinpatch" | "pumpkinfield" => "pumpkin",
        "pinetree" | "pinetreeforest" | "pine" => "pine_tree",
        "rose" | "rosefield" => "rose",
        "mountaintop" | "mountain" | "mountaintopfield" => "mountain_top",
        "pepper" | "pepperpatch" | "pepperfield" => "pepper",
        "coconut" | "coconutfield" | "coconuts" => "coconut",
        _ => return None,
    };
    ROUTE_NODES.iter().copied().find(|node| *node == canonical)
}

/// Shortest-path field router.
#[derive(Debug, Clone)]
pub struct FieldRouter {
    adjacency: BTreeMap<String, Vec<RouteSegment>>,
}

impl Default for FieldRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl FieldRouter {
    /// Build the canonical waypoint graph.
    pub fn new() -> Self {
        let mut router = Self {
            adjacency: BTreeMap::new(),
        };
        // Ground walk edges connecting hive -> near fields -> far fields.
        router.add_walk_edge("hive", "cannon", 8.0, 32.0, 4);
        router.add_walk_edge("hive", "sunflower", 4.0, 16.0, 1);
        router.add_walk_edge("hive", "dandelion", 5.0, 20.0, 2);
        router.add_walk_edge("sunflower", "dandelion", 6.0, 24.0, 3);
        router.add_walk_edge("dandelion", "mushroom", 7.0, 28.0, 2);
        router.add_walk_edge("mushroom", "blue_flower", 6.0, 24.0, 5);
        router.add_walk_edge("blue_flower", "clover", 8.0, 32.0, 6);
        router.add_walk_edge("clover", "strawberry", 9.0, 36.0, 7);
        router.add_walk_edge("strawberry", "spider", 10.0, 40.0, 0);
        router.add_walk_edge("spider", "bamboo", 8.0, 32.0, 1);
        router.add_walk_edge("bamboo", "pineapple", 9.0, 36.0, 2);
        router.add_walk_edge("pineapple", "stump", 10.0, 40.0, 3);
        router.add_walk_edge("stump", "cactus", 9.0, 36.0, 4);
        router.add_walk_edge("cactus", "pumpkin", 8.0, 32.0, 5);
        router.add_walk_edge("pumpkin", "pine_tree", 8.0, 32.0, 6);
        router.add_walk_edge("pine_tree", "rose", 7.0, 28.0, 7);
        router.add_walk_edge("rose", "mountain_top", 9.0, 36.0, 0);
        router.add_walk_edge("mountain_top", "pepper", 10.0, 40.0, 1);
        router.add_walk_edge("pepper", "coconut", 11.0, 44.0, 2);

        // The cannon launches directly to every field.
        for (index, field) in FIELD_NODES.iter().enumerate() {
            let yaw = (index % 8) as u8;
            let est_seconds = 7.0 + (index % 3) as f32 * 0.5;
            let steps = vec![
                FlatStep::SetYaw { yaw },
                FlatStep::KeyPress {
                    key: "e".to_owned(),
                    hold_ms: 60,
                },
                FlatStep::Sleep { ms: 500 },
                FlatStep::Walk {
                    direction: "Forward".to_owned(),
                    studs: 16.0,
                },
            ];
            router.push_edge(RouteSegment {
                from: "cannon".to_owned(),
                to: (*field).to_owned(),
                method: TravelMethod::Cannon,
                steps,
                est_seconds,
            });
        }
        router
    }

    fn push_edge(&mut self, segment: RouteSegment) {
        self.adjacency
            .entry(segment.from.clone())
            .or_default()
            .push(segment);
    }

    fn add_walk_edge(
        &mut self,
        a: &str,
        b: &str,
        est_seconds: f32,
        studs: f32,
        yaw: u8,
    ) {
        let forward = RouteSegment {
            from: a.to_owned(),
            to: b.to_owned(),
            method: TravelMethod::Walk,
            steps: vec![
                FlatStep::SetYaw { yaw },
                FlatStep::Walk {
                    direction: "Forward".to_owned(),
                    studs,
                },
            ],
            est_seconds,
        };
        let backward = RouteSegment {
            from: b.to_owned(),
            to: a.to_owned(),
            method: TravelMethod::Walk,
            steps: vec![
                FlatStep::SetYaw {
                    yaw: (yaw + 4) % 8,
                },
                FlatStep::Walk {
                    direction: "Forward".to_owned(),
                    studs,
                },
            ],
            est_seconds,
        };
        self.push_edge(forward);
        self.push_edge(backward);
    }

    /// All route node ids (hive, cannon, 17 fields).
    pub fn nodes(&self) -> &'static [&'static str] {
        &ROUTE_NODES
    }

    /// All field node ids (17 fields).
    pub fn fields(&self) -> &'static [&'static str] {
        &FIELD_NODES
    }

    pub fn has_node(&self, name: &str) -> bool {
        resolve_node(name).is_some()
    }

    /// Outgoing segments from a node (useful for inspection/debugging).
    pub fn edges_from(&self, name: &str) -> Option<&[RouteSegment]> {
        let canonical = resolve_node(name)?;
        self.adjacency.get(canonical).map(Vec::as_slice)
    }

    /// Shortest route from `from` to `to`.
    ///
    /// Returns an empty segment list when both nodes resolve to the same
    /// place, and [`EngineError::Route`] for unknown nodes.
    pub fn route(&self, from: &str, to: &str) -> Result<Vec<RouteSegment>, EngineError> {
        let from_node = resolve_node(from)
            .ok_or_else(|| EngineError::Route(format!("unknown route origin `{from}`")))?
            .to_owned();
        let to_node = resolve_node(to)
            .ok_or_else(|| EngineError::Route(format!("unknown route destination `{to}`")))?
            .to_owned();
        if from_node == to_node {
            return Ok(Vec::new());
        }

        let mut dist: BTreeMap<String, u64> = BTreeMap::new();
        let mut prev: BTreeMap<String, (String, RouteSegment)> = BTreeMap::new();
        let mut visited: BTreeSet<String> = BTreeSet::new();
        dist.insert(from_node.clone(), 0);

        loop {
            let current = dist
                .iter()
                .filter(|(node, _)| !visited.contains(*node))
                .min_by(|(a_node, a_dist), (b_node, b_dist)| {
                    a_dist.cmp(b_dist).then_with(|| a_node.cmp(b_node))
                })
                .map(|(node, _)| node.clone());
            let Some(current) = current else {
                break;
            };
            if current == to_node {
                break;
            }
            visited.insert(current.clone());
            let current_dist = dist.get(&current).copied().unwrap_or(u64::MAX);
            if let Some(edges) = self.adjacency.get(&current) {
                for edge in edges {
                    if visited.contains(&edge.to) {
                        continue;
                    }
                    let weight = (edge.est_seconds.max(0.0) * 1000.0).round() as u64;
                    let candidate = current_dist.saturating_add(weight);
                    let better = dist
                        .get(&edge.to)
                        .map_or(true, |existing| candidate < *existing);
                    if better {
                        dist.insert(edge.to.clone(), candidate);
                        prev.insert(edge.to.clone(), (current.clone(), edge.clone()));
                    }
                }
            }
        }

        if !prev.contains_key(&to_node) {
            return Err(EngineError::Route(format!(
                "no route from `{from_node}` to `{to_node}`"
            )));
        }

        let mut segments = Vec::new();
        let mut cursor = to_node;
        while cursor != from_node {
            let Some((previous, edge)) = prev.get(&cursor) else {
                return Err(EngineError::Route(format!(
                    "route reconstruction failed at `{cursor}`"
                )));
            };
            segments.push(edge.clone());
            cursor = previous.clone();
        }
        segments.reverse();
        Ok(segments)
    }

    /// Flatten a route into a single [`FlatStep`] stream.
    pub fn route_to_steps(&self, from: &str, to: &str) -> Result<Vec<FlatStep>, EngineError> {
        let segments = self.route(from, to)?;
        let mut steps = Vec::new();
        for segment in segments {
            steps.extend(segment.steps);
        }
        Ok(steps)
    }

    /// Simulate one path test case against this router.
    pub fn simulate_case(&self, case: &PathTestCase) -> PathObservation {
        self.simulate_case_from(case, "hive")
    }

    /// Simulate one path test case using `default_origin` when the case does
    /// not specify `from_field`.
    pub fn simulate_case_from(&self, case: &PathTestCase, default_origin: &str) -> PathObservation {
        let from = if case.from_field.trim().is_empty() {
            default_origin
        } else {
            case.from_field.as_str()
        };
        let Ok(segments) = self.route(from, &case.to_field) else {
            return PathObservation::default();
        };
        let mut final_yaw = case.start_yaw;
        let mut direction: Option<String> = None;
        let mut studs_walked = 0.0f32;
        let mut duration_ms = 0u64;
        let mut any_cannon = false;
        for segment in &segments {
            if segment.method == TravelMethod::Cannon {
                any_cannon = true;
            }
            duration_ms = duration_ms.saturating_add(
                (segment.est_seconds.max(0.0) * 1000.0).round() as u64,
            );
            for step in &segment.steps {
                match step {
                    FlatStep::SetYaw { yaw } => final_yaw = Some(*yaw),
                    FlatStep::Walk {
                        direction: walk_direction,
                        studs,
                    }
                    | FlatStep::WalkAsync {
                        direction: walk_direction,
                        studs,
                    }
                    | FlatStep::WalkAlign {
                        direction: walk_direction,
                        studs,
                    } => {
                        if direction.is_none() {
                            direction = Some(walk_direction.clone());
                        }
                        studs_walked += *studs;
                    }
                    _ => {}
                }
            }
        }
        let reached_field = resolve_node(&case.to_field)
            .map(str::to_owned)
            .or_else(|| Some(case.to_field.clone()));
        PathObservation {
            reached_field,
            final_yaw,
            direction,
            studs_walked,
            duration_ms,
            pattern: Some(if any_cannon { "cannon" } else { "walk" }.to_owned()),
        }
    }

    /// Execute a [`PathTestSuite`] through the router simulator.
    pub fn run_path_test_suite(&self, suite: &PathTestSuite) -> Vec<PathTestResult> {
        suite.run(|case| self.simulate_case(case))
    }

    /// Execute a [`PathTestSuite`], using `default_origin` when a case has no
    /// `from_field`.
    pub fn run_path_test_suite_from(
        &self,
        suite: &PathTestSuite,
        default_origin: &str,
    ) -> Vec<PathTestResult> {
        suite.run(|case| self.simulate_case_from(case, default_origin))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_covers_hive_cannon_and_all_seventeen_fields() {
        let router = FieldRouter::new();
        assert_eq!(router.fields().len(), 17);
        assert_eq!(router.nodes().len(), 19);
        assert_eq!(router.fields(), &FIELD_NODES);
        assert!(router.has_node("hive"));
        assert!(router.has_node("cannon"));
        for field in FIELD_NODES {
            assert!(router.has_node(field), "missing field node {field}");
        }
        // Every node except the destination-only... every node has outgoing edges.
        for node in ROUTE_NODES {
            let edges = router.edges_from(node).unwrap_or(&[]);
            assert!(!edges.is_empty(), "node {node} has no outgoing edges");
        }
    }

    #[test]
    fn routes_from_hive_to_every_field_and_back() {
        let router = FieldRouter::new();
        for field in FIELD_NODES {
            let route = router
                .route("hive", field)
                .unwrap_or_else(|error| panic!("route hive->{field} failed: {error}"));
            assert!(!route.is_empty(), "empty route hive->{field}");
            assert_eq!(route.first().unwrap().from, "hive");
            assert_eq!(route.last().unwrap().to, field);
            for pair in route.windows(2) {
                assert_eq!(pair[0].to, pair[1].from);
            }
            assert!(route
                .iter()
                .all(|segment| !segment.steps.is_empty() && segment.est_seconds > 0.0));
            let steps = router.route_to_steps("hive", field).unwrap();
            assert!(!steps.is_empty());

            let back = router
                .route(field, "hive")
                .unwrap_or_else(|error| panic!("route {field}->hive failed: {error}"));
            assert!(!back.is_empty());
            assert_eq!(back.first().unwrap().from, field);
            assert_eq!(back.last().unwrap().to, "hive");
        }
    }

    #[test]
    fn coconut_uses_cannon_while_sunflower_walks() {
        let router = FieldRouter::new();
        let to_coconut = router.route("hive", "coconut").unwrap();
        assert!(to_coconut
            .iter()
            .any(|segment| segment.method == TravelMethod::Cannon));
        assert_eq!(to_coconut.first().unwrap().to, "cannon");
        assert_eq!(to_coconut.last().unwrap().to, "coconut");

        let to_sunflower = router.route("hive", "sunflower").unwrap();
        assert!(to_sunflower
            .iter()
            .all(|segment| segment.method == TravelMethod::Walk));
        assert_eq!(to_sunflower.len(), 1);
    }

    #[test]
    fn aliases_same_node_and_unknown_nodes() {
        let router = FieldRouter::new();
        let aliased = router.route("Blue Flower", "pinetree").unwrap();
        assert_eq!(aliased.first().unwrap().from, "blue_flower");
        assert_eq!(aliased.last().unwrap().to, "pine_tree");

        assert!(router.route("hive", "hive").unwrap().is_empty());
        assert!(router.route("Hive", "hive").unwrap().is_empty());
        assert!(router.route_to_steps("hive", "hive").unwrap().is_empty());

        assert!(matches!(
            router.route("hive", "atlantis"),
            Err(EngineError::Route(_))
        ));
        assert!(matches!(
            router.route("nowhere", "hive"),
            Err(EngineError::Route(_))
        ));
        assert!(matches!(
            router.route_to_steps("hive", "unknown"),
            Err(EngineError::Route(_))
        ));
    }

    #[test]
    fn path_test_suite_executes_against_router() {
        let router = FieldRouter::new();
        let suite = PathTestSuite {
            name: "router-smoke".to_owned(),
            description: "exercise router path tests".to_owned(),
            cases: vec![
                PathTestCase {
                    name: "hive_to_coconut_via_cannon".to_owned(),
                    from_field: "hive".to_owned(),
                    to_field: "coconut".to_owned(),
                    expected_direction: Some("Forward".to_owned()),
                    expected_pattern: Some("cannon".to_owned()),
                    min_studs: Some(1.0),
                    max_duration_ms: Some(120_000),
                    ..PathTestCase::default()
                },
                PathTestCase {
                    name: "hive_to_sunflower_walk".to_owned(),
                    from_field: "hive".to_owned(),
                    to_field: "sunflower".to_owned(),
                    expected_direction: Some("Forward".to_owned()),
                    expected_pattern: Some("walk".to_owned()),
                    expected_yaw: Some(1),
                    ..PathTestCase::default()
                },
                PathTestCase {
                    name: "deliberate_mismatch".to_owned(),
                    from_field: "hive".to_owned(),
                    to_field: "sunflower".to_owned(),
                    expected_pattern: Some("cannon".to_owned()),
                    ..PathTestCase::default()
                },
                PathTestCase {
                    name: "unknown_destination".to_owned(),
                    from_field: "hive".to_owned(),
                    to_field: "atlantis".to_owned(),
                    ..PathTestCase::default()
                },
            ],
        };
        // Validate the suite shape itself.
        suite.validate().unwrap();
        let results = router.run_path_test_suite(&suite);
        assert_eq!(results.len(), 4);
        assert!(results[0].passed, "{}", results[0].summary());
        assert!(results[1].passed, "{}", results[1].summary());
        assert!(!results[2].passed);
        assert!(results[2]
            .failures
            .iter()
            .any(|failure| failure.contains("cannon")));
        assert!(!results[3].passed);

        // Default origin override works when from_field is empty.
        let mut open_case = PathTestCase {
            name: "from_default".to_owned(),
            from_field: String::new(),
            to_field: "sunflower".to_owned(),
            ..PathTestCase::default()
        };
        open_case.expected_pattern = Some("walk".to_owned());
        let obs = router.simulate_case_from(&open_case, "hive");
        assert_eq!(obs.reached_field.as_deref(), Some("sunflower"));
        assert!(open_case.evaluate(&obs).passed);
    }
}
