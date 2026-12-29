//! Test Bench gather recordings (JSONL) and path-test suite definitions.
//!
//! [`GatherRecording`] stores one [`GatherTickRecord`] per tick and can be
//! round-tripped through JSONL and replayed deterministically by index.
//! [`PathTestSuite`] loads YAML or JSON field-to-field route test definitions
//! and evaluates them against observed navigation outcomes.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::ScriptError;

/// Current UTC unix timestamp in milliseconds.
///
/// Used to stamp live-replayed ticks; deterministic replays keep the stored
/// `timestamp_ms` untouched.
pub fn now_unix_ms() -> u64 {
    u64::try_from(chrono::Utc::now().timestamp_millis()).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Gather recordings
// ---------------------------------------------------------------------------

/// One detection captured alongside a gather tick for Test Bench replay.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordedDetection {
    /// Human-readable label (for example `"pollen"` or `"precise_mark"`).
    pub label: String,
    /// Detector class id (for example `"token_pollen"`).
    pub class_id: String,
    /// Detector confidence in `[0.0, 1.0]`.
    pub confidence: f32,
    /// Bounding box origin and size in frame pixels.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Priority score computed for this detection, when recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f32>,
}

/// One deterministic tick of a gather recording.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GatherTickRecord {
    pub tick: u64,
    pub timestamp_ms: u64,
    pub field: String,
    pub hive: String,
    pub backpack_percent: f32,
    pub detections: Vec<RecordedDetection>,
    pub chosen_index: Option<usize>,
    pub chosen_score: Option<f32>,
    pub reason: String,
    pub action: String,
}

/// A sequence of gather ticks stored as JSON Lines (one tick per line).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GatherRecording {
    #[serde(default)]
    pub ticks: Vec<GatherTickRecord>,
}

impl GatherRecording {
    /// Create an empty recording.
    pub fn new() -> Self {
        Self::default()
    }

    /// Wrap an existing list of ticks.
    pub fn from_ticks(ticks: Vec<GatherTickRecord>) -> Self {
        Self { ticks }
    }

    /// Number of ticks in the recording.
    pub fn len(&self) -> usize {
        self.ticks.len()
    }

    /// True when the recording has no ticks.
    pub fn is_empty(&self) -> bool {
        self.ticks.is_empty()
    }

    /// Borrow all ticks in recorded order.
    pub fn ticks(&self) -> &[GatherTickRecord] {
        &self.ticks
    }

    /// Append a tick to the end of the recording.
    pub fn append_tick(&mut self, tick: GatherTickRecord) {
        self.ticks.push(tick);
    }

    /// Deterministic indexed replay: borrow the tick at `index`.
    ///
    /// Returns `None` when `index` is out of bounds; repeated calls always
    /// return the same tick without mutating the recording.
    pub fn step(&self, index: usize) -> Option<&GatherTickRecord> {
        self.ticks.get(index)
    }

    /// Parse JSONL text (blank lines are ignored).
    pub fn load_jsonl(text: &str) -> Result<Self, ScriptError> {
        let mut recording = Self::new();
        for (line_index, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let tick: GatherTickRecord = serde_json::from_str(trimmed).map_err(|error| {
                ScriptError::Invalid(format!(
                    "invalid gather recording on line {}: {error}",
                    line_index + 1
                ))
            })?;
            recording.ticks.push(tick);
        }
        Ok(recording)
    }

    /// Read and parse a JSONL recording file.
    pub fn load_jsonl_file(path: &Path) -> Result<Self, ScriptError> {
        let text = std::fs::read_to_string(path)?;
        Self::load_jsonl(&text)
    }

    /// Serialize the recording to JSONL (one compact JSON object per line,
    /// with a trailing newline when non-empty).
    pub fn to_jsonl(&self) -> String {
        let mut output = String::new();
        for tick in &self.ticks {
            if let Ok(line) = serde_json::to_string(tick) {
                output.push_str(&line);
                output.push('\n');
            }
        }
        output
    }

    /// Write the recording to `path` as JSONL.
    pub fn save_jsonl(&self, path: &Path) -> Result<(), ScriptError> {
        std::fs::write(path, self.to_jsonl())?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Path test suites
// ---------------------------------------------------------------------------

/// Definition of one field-to-field navigation route test.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PathTestCase {
    /// Unique case name within a suite.
    pub name: String,
    /// Optional starting field.
    pub from_field: String,
    /// Destination field that navigation must reach.
    pub to_field: String,
    /// Optional starting yaw (0..=7).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_yaw: Option<u8>,
    /// Expected final yaw, when the route pins a yaw.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_yaw: Option<u8>,
    /// Expected primary walk direction (for example `"Forward"` or `"Forward+Right"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_direction: Option<String>,
    /// Minimum studs the route is expected to walk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_studs: Option<f32>,
    /// Maximum studs the route is allowed to walk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_studs: Option<f32>,
    /// Pattern id/name expected to be used for this route.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_pattern: Option<String>,
    /// Maximum allowed route duration in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_duration_ms: Option<u64>,
    /// Free-form tags for grouping/filtering.
    pub tags: Vec<String>,
}

/// Navigation outcome observed for a path test case.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PathObservation {
    /// Field the simulated/replayed navigation actually reached.
    pub reached_field: Option<String>,
    /// Final camera yaw after navigating.
    pub final_yaw: Option<u8>,
    /// Primary direction walked (for example `"Forward+Right"`).
    pub direction: Option<String>,
    /// Total studs walked during the route.
    pub studs_walked: f32,
    /// Total elapsed time in milliseconds.
    pub duration_ms: u64,
    /// Pattern used for the route.
    pub pattern: Option<String>,
}

/// Result of evaluating one [`PathTestCase`] against an observation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathTestResult {
    pub case_name: String,
    pub passed: bool,
    /// Human-readable mismatch descriptions; empty when `passed` is true.
    pub failures: Vec<String>,
    pub duration_ms: u64,
}

impl PathTestResult {
    /// One-line summary suitable for CLI output.
    pub fn summary(&self) -> String {
        if self.passed {
            format!("PASS {} ({} ms)", self.case_name, self.duration_ms)
        } else {
            format!("FAIL {}: {}", self.case_name, self.failures.join("; "))
        }
    }
}

impl PathTestCase {
    /// Evaluate this case's expectations against an observed outcome.
    pub fn evaluate(&self, observation: &PathObservation) -> PathTestResult {
        let mut failures = Vec::new();

        if !self.to_field.is_empty()
            && observation.reached_field.as_deref() != Some(self.to_field.as_str())
        {
            failures.push(format!(
                "expected reached field `{}`, got `{}`",
                self.to_field,
                observation.reached_field.as_deref().unwrap_or("<none>")
            ));
        }

        if let Some(expected_yaw) = self.expected_yaw {
            match observation.final_yaw {
                Some(actual) if actual == expected_yaw => {}
                Some(actual) => {
                    failures.push(format!("expected final yaw {expected_yaw}, got {actual}"))
                }
                None => failures.push(format!("expected final yaw {expected_yaw}, got <none>")),
            }
        }

        if let Some(expected_direction) = &self.expected_direction {
            match &observation.direction {
                Some(actual) if actual.eq_ignore_ascii_case(expected_direction) => {}
                Some(actual) => failures.push(format!(
                    "expected direction `{expected_direction}`, got `{actual}`"
                )),
                None => failures.push(format!(
                    "expected direction `{expected_direction}`, got `<none>`"
                )),
            }
        }

        if let Some(min_studs) = self.min_studs {
            if observation.studs_walked + 1e-3 < min_studs {
                failures.push(format!(
                    "walked {:.2} studs, below minimum {:.2}",
                    observation.studs_walked, min_studs
                ));
            }
        }
        if let Some(max_studs) = self.max_studs {
            if observation.studs_walked > max_studs + 1e-3 {
                failures.push(format!(
                    "walked {:.2} studs, above maximum {:.2}",
                    observation.studs_walked, max_studs
                ));
            }
        }

        if let Some(expected_pattern) = &self.expected_pattern {
            match &observation.pattern {
                Some(actual) if actual == expected_pattern => {}
                Some(actual) => failures.push(format!(
                    "expected pattern `{expected_pattern}`, got `{actual}`"
                )),
                None => failures.push(format!(
                    "expected pattern `{expected_pattern}`, got `<none>`"
                )),
            }
        }

        if let Some(max_duration_ms) = self.max_duration_ms {
            if observation.duration_ms > max_duration_ms {
                failures.push(format!(
                    "duration {} ms exceeds maximum {} ms",
                    observation.duration_ms, max_duration_ms
                ));
            }
        }

        PathTestResult {
            case_name: self.name.clone(),
            passed: failures.is_empty(),
            failures,
            duration_ms: observation.duration_ms,
        }
    }
}

/// A named collection of route test cases loadable from YAML or JSON.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PathTestSuite {
    pub name: String,
    pub description: String,
    pub cases: Vec<PathTestCase>,
}

impl PathTestSuite {
    /// Parse and validate a YAML path test suite.
    pub fn from_yaml_str(text: &str) -> Result<Self, ScriptError> {
        let suite: Self = serde_yaml::from_str(text)?;
        suite.validate()?;
        Ok(suite)
    }

    /// Parse and validate a JSON path test suite.
    pub fn from_json_str(text: &str) -> Result<Self, ScriptError> {
        let suite: Self = serde_json::from_str(text).map_err(|error| {
            ScriptError::Invalid(format!("invalid path test suite JSON: {error}"))
        })?;
        suite.validate()?;
        Ok(suite)
    }

    /// Load a suite from a `.json` file or a `.yaml`/`.yml` file (other
    /// extensions are tried as YAML first, then JSON).
    pub fn load(path: &Path) -> Result<Self, ScriptError> {
        let text = std::fs::read_to_string(path)?;
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        match extension.as_deref() {
            Some("json") => Self::from_json_str(&text),
            Some("yaml") | Some("yml") => Self::from_yaml_str(&text),
            _ => Self::from_yaml_str(&text).or_else(|_| Self::from_json_str(&text)),
        }
    }

    /// Serialize the suite to YAML.
    pub fn to_yaml_string(&self) -> Result<String, ScriptError> {
        Ok(serde_yaml::to_string(self)?)
    }

    /// Serialize the suite to pretty JSON.
    pub fn to_json_string(&self) -> Result<String, ScriptError> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Validate structural invariants of the suite.
    pub fn validate(&self) -> Result<(), ScriptError> {
        if self.name.trim().is_empty() {
            return Err(ScriptError::Invalid(
                "path test suite name must not be empty".to_owned(),
            ));
        }
        if self.cases.is_empty() {
            return Err(ScriptError::Invalid(
                "path test suite must contain at least one case".to_owned(),
            ));
        }
        for (index, case) in self.cases.iter().enumerate() {
            if case.name.trim().is_empty() {
                return Err(ScriptError::Invalid(format!(
                    "path test case {index} must have a name"
                )));
            }
            if self.cases[..index]
                .iter()
                .any(|other| other.name == case.name)
            {
                return Err(ScriptError::Invalid(format!(
                    "duplicate path test case name `{}`",
                    case.name
                )));
            }
            if case.to_field.trim().is_empty() {
                return Err(ScriptError::Invalid(format!(
                    "path test case `{}` must set to_field",
                    case.name
                )));
            }
            for yaw in [case.start_yaw, case.expected_yaw].into_iter().flatten() {
                if yaw > 7 {
                    return Err(ScriptError::Invalid(format!(
                        "path test case `{}` has invalid yaw {yaw} (expected 0..=7)",
                        case.name
                    )));
                }
            }
            if let (Some(min), Some(max)) = (case.min_studs, case.max_studs) {
                if !min.is_finite() || !max.is_finite() || min < 0.0 || max < 0.0 {
                    return Err(ScriptError::Invalid(format!(
                        "path test case `{}` has non-finite or negative stud bounds",
                        case.name
                    )));
                }
                if min > max {
                    return Err(ScriptError::Invalid(format!(
                        "path test case `{}` has min_studs {min} greater than max_studs {max}",
                        case.name
                    )));
                }
            } else {
                for bound in [case.min_studs, case.max_studs].into_iter().flatten() {
                    if !bound.is_finite() || bound < 0.0 {
                        return Err(ScriptError::Invalid(format!(
                            "path test case `{}` has invalid stud bound {bound}",
                            case.name
                        )));
                    }
                }
            }
            if case.max_duration_ms == Some(0) {
                return Err(ScriptError::Invalid(format!(
                    "path test case `{}` max_duration_ms must be greater than zero",
                    case.name
                )));
            }
        }
        Ok(())
    }

    /// Run every case against a caller-supplied deterministic simulator.
    pub fn run<F>(&self, mut simulate: F) -> Vec<PathTestResult>
    where
        F: FnMut(&PathTestCase) -> PathObservation,
    {
        self.cases
            .iter()
            .map(|case| {
                let observation = simulate(case);
                case.evaluate(&observation)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: std::path::PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "nectarpilot-recording-{label}-{}-{unique}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn sample_tick(tick: u64, field: &str, chosen: Option<usize>) -> GatherTickRecord {
        GatherTickRecord {
            tick,
            timestamp_ms: 1_700_000_000_000 + tick * 250,
            field: field.to_owned(),
            hive: "blue".to_owned(),
            backpack_percent: 42.5,
            detections: vec![
                RecordedDetection {
                    label: "pollen".to_owned(),
                    class_id: "token_pollen".to_owned(),
                    confidence: 0.91,
                    x: 100.0,
                    y: 200.0,
                    width: 24.0,
                    height: 18.0,
                    score: Some(1.25),
                },
                RecordedDetection {
                    label: "precise_mark".to_owned(),
                    class_id: "token_precise_mark".to_owned(),
                    confidence: 0.87,
                    x: 320.5,
                    y: 180.0,
                    width: 20.0,
                    height: 20.0,
                    score: None,
                },
            ],
            chosen_index: chosen,
            chosen_score: chosen.map(|_| 2.4),
            reason: "highest score within range".to_owned(),
            action: "walk_to_token_1".to_owned(),
        }
    }

    #[test]
    fn recording_jsonl_round_trip_and_replay() {
        let mut recording = GatherRecording::new();
        assert!(recording.is_empty());
        recording.append_tick(sample_tick(0, "dandelion", Some(0)));
        recording.append_tick(sample_tick(1, "sunflower", Some(1)));
        assert_eq!(recording.len(), 2);
        assert_eq!(recording.ticks().len(), 2);

        let jsonl = recording.to_jsonl();
        assert_eq!(jsonl.lines().count(), 2);

        // String round-trip.
        let from_text = GatherRecording::load_jsonl(&jsonl).unwrap();
        assert_eq!(from_text, recording);

        // File round-trip.
        let dir = TempDir::new("roundtrip");
        let path = dir.path.join("gather.jsonl");
        recording.save_jsonl(&path).unwrap();
        let from_file = GatherRecording::load_jsonl_file(&path).unwrap();
        assert_eq!(from_file, recording);

        // Deterministic indexed replay.
        let first_step = from_file.step(0).unwrap().clone();
        assert_eq!(first_step.tick, 0);
        assert_eq!(first_step.field, "dandelion");
        assert_eq!(first_step.detections.len(), 2);
        assert_eq!(first_step.chosen_index, Some(0));
        assert_eq!(from_file.step(1).unwrap().field, "sunflower");
        assert!(from_file.step(2).is_none());
        assert_eq!(from_file.step(0).unwrap(), &first_step);
        assert_eq!(from_file.step(0).unwrap(), from_file.step(0).unwrap());

        // Appending after reload keeps deterministic order.
        let mut extended = from_file.clone();
        extended.append_tick(sample_tick(2, "blue_flower", None));
        assert_eq!(extended.len(), 3);
        assert_eq!(extended.step(2).unwrap().chosen_index, None);
    }

    #[test]
    fn load_jsonl_skips_blank_lines_and_reports_bad_lines() {
        let first = serde_json::to_string(&sample_tick(0, "dandelion", Some(0))).unwrap();
        let second = serde_json::to_string(&sample_tick(1, "clover", None)).unwrap();
        let text = format!("\n{first}\n\n{second}\n");
        let recording = GatherRecording::load_jsonl(&text).unwrap();
        assert_eq!(recording.len(), 2);
        assert_eq!(recording.step(1).unwrap().field, "clover");

        let error = GatherRecording::load_jsonl("{ not json }\n").unwrap_err();
        let message = error.to_string();
        assert!(message.contains("line 1"), "{message}");

        let bad_second = format!("{first}\nnot-json\n");
        let error = GatherRecording::load_jsonl(&bad_second).unwrap_err();
        assert!(error.to_string().contains("line 2"), "{error}");

        assert!(GatherRecording::load_jsonl("").unwrap().is_empty());
        assert_eq!(GatherRecording::new().to_jsonl(), "");
    }

    #[test]
    fn recording_jsonl_tolerates_missing_optional_fields() {
        let line = r#"{"tick":4,"timestamp_ms":1000,"field":"rose","hive":"red","backpack_percent":10.0,"action":"idle"}"#;
        let recording = GatherRecording::load_jsonl(line).unwrap();
        let tick = recording.step(0).unwrap();
        assert_eq!(tick.tick, 4);
        assert_eq!(tick.field, "rose");
        assert!(tick.detections.is_empty());
        assert_eq!(tick.chosen_index, None);
        assert_eq!(tick.chosen_score, None);
        assert_eq!(tick.reason, "");
    }

    #[test]
    fn now_unix_ms_is_a_plausible_epoch_timestamp() {
        let now = now_unix_ms();
        assert!(now > 1_600_000_000_000, "timestamp too small: {now}");
    }

    fn sample_suite_yaml() -> &'static str {
        r#"
name: field-routes
description: Field-to-field navigation smoke tests
cases:
  - name: dandelion-to-sunflower
    from_field: dandelion
    to_field: sunflower
    start_yaw: 1
    expected_yaw: 3
    expected_direction: Forward+Right
    min_studs: 40
    max_studs: 120
    expected_pattern: pine_tree
    max_duration_ms: 5000
    tags: [smoke, route]
  - name: clover-loop
    from_field: clover
    to_field: clover
    expected_yaw: 0
    tags: [loop]
"#
    }

    fn sample_suite_json() -> String {
        serde_json::json!({
            "name": "field-routes",
            "description": "Field-to-field navigation smoke tests",
            "cases": [
                {
                    "name": "dandelion-to-sunflower",
                    "from_field": "dandelion",
                    "to_field": "sunflower",
                    "start_yaw": 1,
                    "expected_yaw": 3,
                    "expected_direction": "Forward+Right",
                    "min_studs": 40,
                    "max_studs": 120,
                    "expected_pattern": "pine_tree",
                    "max_duration_ms": 5000,
                    "tags": ["smoke", "route"]
                },
                {
                    "name": "clover-loop",
                    "from_field": "clover",
                    "to_field": "clover",
                    "expected_yaw": 0,
                    "tags": ["loop"]
                }
            ]
        })
        .to_string()
    }

    #[test]
    fn path_test_suite_parses_yaml_and_json_equivalently() {
        let from_yaml = PathTestSuite::from_yaml_str(sample_suite_yaml()).unwrap();
        let from_json = PathTestSuite::from_json_str(&sample_suite_json()).unwrap();
        assert_eq!(from_yaml, from_json);
        assert_eq!(from_yaml.name, "field-routes");
        assert_eq!(from_yaml.cases.len(), 2);
        let first = &from_yaml.cases[0];
        assert_eq!(first.to_field, "sunflower");
        assert_eq!(first.min_studs, Some(40.0));
        assert_eq!(first.max_studs, Some(120.0));
        assert_eq!(first.tags, vec!["smoke", "route"]);

        // String serializers round-trip.
        let yaml_out = from_yaml.to_yaml_string().unwrap();
        assert_eq!(PathTestSuite::from_yaml_str(&yaml_out).unwrap(), from_yaml);
        let json_out = from_yaml.to_json_string().unwrap();
        assert_eq!(PathTestSuite::from_json_str(&json_out).unwrap(), from_yaml);
    }

    #[test]
    fn path_test_suite_loads_from_yaml_and_json_files() {
        let dir = TempDir::new("suite");
        let yaml_path = dir.path.join("pathtest.yaml");
        let json_path = dir.path.join("pathtest.json");
        std::fs::write(&yaml_path, sample_suite_yaml()).unwrap();
        std::fs::write(&json_path, sample_suite_json()).unwrap();
        let yaml_suite = PathTestSuite::load(&yaml_path).unwrap();
        let json_suite = PathTestSuite::load(&json_path).unwrap();
        assert_eq!(yaml_suite, json_suite);
    }

    #[test]
    fn path_test_evaluation_passes_and_reports_failures() {
        let suite = PathTestSuite::from_yaml_str(sample_suite_yaml()).unwrap();

        let passing = PathObservation {
            reached_field: Some("sunflower".to_owned()),
            final_yaw: Some(3),
            direction: Some("Forward+Right".to_owned()),
            studs_walked: 80.0,
            duration_ms: 4200,
            pattern: Some("pine_tree".to_owned()),
        };

        let failing = PathObservation {
            reached_field: Some("dandelion".to_owned()),
            final_yaw: Some(2),
            direction: Some("Left".to_owned()),
            studs_walked: 500.0,
            duration_ms: 9000,
            pattern: Some("bamboo".to_owned()),
        };

        let results = suite.run(|case| {
            if case.name == "dandelion-to-sunflower" {
                passing.clone()
            } else {
                PathObservation {
                    reached_field: Some("clover".to_owned()),
                    final_yaw: Some(0),
                    ..PathObservation::default()
                }
            }
        });
        assert_eq!(results.len(), 2);
        assert!(results[0].passed, "{:?}", results[0]);
        assert!(results[0].failures.is_empty());
        assert_eq!(results[0].duration_ms, 4200);
        assert!(results[0].summary().starts_with("PASS "));
        assert!(results[1].passed, "{:?}", results[1]);

        // Evaluate the first case against a failing observation directly.
        let result = suite.cases[0].evaluate(&failing);
        assert!(!result.passed);
        assert_eq!(result.case_name, "dandelion-to-sunflower");
        assert_eq!(result.failures.len(), 6, "{:?}", result.failures);
        assert!(result.failures.iter().any(|f| f.contains("reached field")));
        assert!(result.failures.iter().any(|f| f.contains("final yaw")));
        assert!(result.failures.iter().any(|f| f.contains("direction")));
        assert!(result.failures.iter().any(|f| f.contains("above maximum")));
        assert!(result.failures.iter().any(|f| f.contains("pattern")));
        assert!(result.failures.iter().any(|f| f.contains("duration")));
        assert!(result.summary().starts_with("FAIL dandelion-to-sunflower"));
    }

    #[test]
    fn path_test_evaluation_checks_lower_studs_bound_and_missing_values() {
        let case = PathTestCase {
            name: "min-studs".to_owned(),
            to_field: "rose".to_owned(),
            min_studs: Some(25.0),
            expected_direction: Some("Forward".to_owned()),
            expected_pattern: Some("rose".to_owned()),
            ..PathTestCase::default()
        };
        let observation = PathObservation {
            reached_field: Some("rose".to_owned()),
            studs_walked: 10.0,
            duration_ms: 10,
            ..PathObservation::default()
        };
        let result = case.evaluate(&observation);
        assert!(!result.passed);
        assert!(result.failures.iter().any(|f| f.contains("below minimum")));
        assert!(result.failures.iter().any(|f| f.contains("got `<none>`")));
    }

    #[test]
    fn path_test_suite_validation_rejects_bad_definitions() {
        let cases = [
            // missing suite name
            "cases:\n  - name: a\n    to_field: x\n",
            // duplicate case names
            "name: dup\ncases:\n  - name: a\n    to_field: x\n  - name: a\n    to_field: y\n",
            // empty case name
            "name: bad\ncases:\n  - name: ''\n    to_field: x\n",
            // missing to_field
            "name: bad\ncases:\n  - name: a\n    to_field: ''\n",
            // invalid yaw
            "name: bad\ncases:\n  - name: a\n    to_field: x\n    expected_yaw: 9\n",
            // min > max
            "name: bad\ncases:\n  - name: a\n    to_field: x\n    min_studs: 20\n    max_studs: 10\n",
            // zero duration
            "name: bad\ncases:\n  - name: a\n    to_field: x\n    max_duration_ms: 0\n",
            // no cases
            "name: empty\ncases: []\n",
        ];
        for yaml in cases {
            let error = PathTestSuite::from_yaml_str(yaml).unwrap_err();
            assert!(
                matches!(error, ScriptError::Invalid(_)),
                "expected validation error for {yaml:?}, got {error:?}"
            );
        }
        let error = PathTestSuite::from_json_str("{not json}").unwrap_err();
        assert!(error.to_string().contains("JSON"), "{error}");
    }
}
