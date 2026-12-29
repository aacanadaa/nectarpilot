use crate::error::ScriptError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatternPlan {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub steps: Vec<PatternStep>,
    #[serde(default)]
    pub limits: PatternLimits,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PatternStep {
    MoveTo { x: f32, y: f32 },
    WalkTo { vertex: String },
    Key { key: String, hold_ms: u64 },
    Sleep { ms: u64 },
    SetYaw { yaw: u8 },
    Jump,
    Repeat { times: u32, steps: Vec<PatternStep> },
    Status { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PatternLimits {
    pub max_steps: u32,
    pub max_repeat: u32,
    pub max_sleep_ms: u64,
    pub max_depth: u32,
}

impl Default for PatternLimits {
    fn default() -> Self {
        Self {
            max_steps: 256,
            max_repeat: 64,
            max_sleep_ms: 10_000,
            max_depth: 4,
        }
    }
}

/// Expanded step produced after validation. Declarative YAML patterns and the
/// sandboxed Lua 5.4 front-end both compile to this single validated step
/// stream, which is what dry-run previews and the engine consume.
///
/// The wire representation is an internally tagged JSON object such as
/// `{"op":"walk","direction":"Forward","studs":32.0}` so recordings and IPC
/// payloads can round-trip flat steps without a custom codec.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum FlatStep {
    MoveTo {
        x: f32,
        y: f32,
    },
    WalkTo {
        vertex: String,
    },
    Key {
        key: String,
        hold_ms: u64,
    },
    Sleep {
        ms: u64,
    },
    SetYaw {
        yaw: u8,
    },
    Jump,
    Status {
        message: String,
    },
    /// Directional walk. `direction` is one of `Forward`, `Backward`, `Left`,
    /// `Right`, or a combined form such as `Forward+Right`.
    Walk {
        direction: String,
        studs: f32,
    },
    /// Non-blocking / overlapped walk request.
    WalkAsync {
        direction: String,
        studs: f32,
    },
    /// Alignment movement emitted by the Lua `WalkAlign` binding.
    WalkAlign {
        direction: String,
        studs: f32,
    },
    SleepStuds {
        studs: f32,
    },
    SleepAlign {
        ms: u64,
    },
    SetPitch {
        pitch: f32,
    },
    SetShiftLock {
        enabled: bool,
    },
    Parachute,
    KeyDown {
        key: String,
    },
    KeyUp {
        key: String,
    },
    KeyPress {
        key: String,
        hold_ms: u64,
    },
}

impl PatternPlan {
    pub fn from_yaml_str(text: &str) -> Result<Self, ScriptError> {
        let plan: Self = serde_yaml::from_str(text)?;
        plan.validate()?;
        Ok(plan)
    }

    pub fn load(path: &std::path::Path) -> Result<Self, ScriptError> {
        let text = std::fs::read_to_string(path)?;
        Self::from_yaml_str(&text)
    }

    pub fn validate(&self) -> Result<(), ScriptError> {
        let _ = self.expand()?;
        Ok(())
    }

    /// Validate limits and expand repeats into a flat, bounded step list.
    pub fn expand(&self) -> Result<Vec<FlatStep>, ScriptError> {
        if self.name.trim().is_empty() {
            return Err(ScriptError::Invalid("name must not be empty".to_owned()));
        }
        if self.steps.is_empty() {
            return Err(ScriptError::Invalid(
                "steps must contain at least one step".to_owned(),
            ));
        }
        if self.limits.max_steps == 0
            || self.limits.max_repeat == 0
            || self.limits.max_sleep_ms == 0
            || self.limits.max_depth == 0
        {
            return Err(ScriptError::Invalid(
                "limits must all be greater than zero".to_owned(),
            ));
        }
        let mut output = Vec::new();
        expand_steps(&self.steps, 0, &self.limits, &mut output)?;
        Ok(output)
    }
}

fn expand_steps(
    steps: &[PatternStep],
    depth: u32,
    limits: &PatternLimits,
    output: &mut Vec<FlatStep>,
) -> Result<(), ScriptError> {
    if depth > limits.max_depth {
        return Err(ScriptError::Invalid(format!(
            "pattern nesting depth exceeds max_depth {}",
            limits.max_depth
        )));
    }

    for step in steps {
        if output.len() as u32 >= limits.max_steps {
            return Err(ScriptError::Invalid(format!(
                "expanded pattern exceeds max_steps {}",
                limits.max_steps
            )));
        }
        match step {
            PatternStep::MoveTo { x, y } => {
                if !x.is_finite() || !y.is_finite() {
                    return Err(ScriptError::Invalid(
                        "move_to coordinates must be finite".to_owned(),
                    ));
                }
                if !(0.0..=1.0).contains(x) || !(0.0..=1.0).contains(y) {
                    return Err(ScriptError::Invalid(
                        "move_to coordinates must be normalized to [0.0, 1.0]".to_owned(),
                    ));
                }
                output.push(FlatStep::MoveTo { x: *x, y: *y });
            }
            PatternStep::WalkTo { vertex } => {
                if vertex.trim().is_empty() || vertex.len() > 64 {
                    return Err(ScriptError::Invalid(
                        "walk_to vertex must be 1..=64 characters".to_owned(),
                    ));
                }
                output.push(FlatStep::WalkTo {
                    vertex: vertex.clone(),
                });
            }
            PatternStep::Key { key, hold_ms } => {
                if key.trim().is_empty() || key.len() > 32 {
                    return Err(ScriptError::Invalid(
                        "key name must be 1..=32 characters".to_owned(),
                    ));
                }
                if *hold_ms > limits.max_sleep_ms {
                    return Err(ScriptError::Invalid(format!(
                        "key hold_ms {hold_ms} exceeds max_sleep_ms {}",
                        limits.max_sleep_ms
                    )));
                }
                output.push(FlatStep::Key {
                    key: key.clone(),
                    hold_ms: *hold_ms,
                });
            }
            PatternStep::Sleep { ms } => {
                if *ms > limits.max_sleep_ms {
                    return Err(ScriptError::Invalid(format!(
                        "sleep {ms} ms exceeds max_sleep_ms {}",
                        limits.max_sleep_ms
                    )));
                }
                output.push(FlatStep::Sleep { ms: *ms });
            }
            PatternStep::SetYaw { yaw } => {
                if *yaw > 7 {
                    return Err(ScriptError::Invalid(
                        "set_yaw must be between 0 and 7".to_owned(),
                    ));
                }
                output.push(FlatStep::SetYaw { yaw: *yaw });
            }
            PatternStep::Jump => output.push(FlatStep::Jump),
            PatternStep::Status { message } => {
                if message.len() > 200 {
                    return Err(ScriptError::Invalid(
                        "status message must be at most 200 characters".to_owned(),
                    ));
                }
                output.push(FlatStep::Status {
                    message: message.clone(),
                });
            }
            PatternStep::Repeat { times, steps } => {
                if *times == 0 {
                    return Err(ScriptError::Invalid(
                        "repeat times must be greater than zero".to_owned(),
                    ));
                }
                if *times > limits.max_repeat {
                    return Err(ScriptError::Invalid(format!(
                        "repeat times {times} exceeds max_repeat {}",
                        limits.max_repeat
                    )));
                }
                let next_depth = depth + 1;
                if next_depth > limits.max_depth {
                    return Err(ScriptError::Invalid(format!(
                        "pattern nesting depth exceeds max_depth {}",
                        limits.max_depth
                    )));
                }
                for _ in 0..*times {
                    expand_steps(steps, next_depth, limits, output)?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../../../config/patterns/forage_loop.yaml");

    #[test]
    fn sample_pattern_expands() {
        let plan = PatternPlan::from_yaml_str(SAMPLE).unwrap();
        let flat = plan.expand().unwrap();
        assert_eq!(flat.len(), 12);
        assert!(matches!(flat[0], FlatStep::Status { .. }));
        assert!(matches!(flat[1], FlatStep::SetYaw { yaw: 2 }));
        assert_eq!(
            flat.iter()
                .filter(|step| matches!(step, FlatStep::Jump))
                .count(),
            1
        );
    }

    #[test]
    fn rejects_sleep_over_limit() {
        let mut plan = PatternPlan::from_yaml_str(SAMPLE).unwrap();
        plan.steps.push(PatternStep::Sleep { ms: 10_001 });
        assert!(plan.expand().is_err());
    }

    #[test]
    fn rejects_excessive_repeat_and_depth() {
        let yaml = r#"
name: nested
steps:
  - op: repeat
    times: 5
    steps:
      - op: repeat
        times: 5
        steps:
          - op: repeat
            times: 5
            steps:
              - op: jump
limits:
  max_steps: 100
  max_repeat: 8
  max_sleep_ms: 1000
  max_depth: 2
"#;
        let plan: PatternPlan = serde_yaml::from_str(yaml).unwrap();
        assert!(plan.expand().is_err());
    }

    #[test]
    fn rejects_invalid_yaw_and_coordinates() {
        let yaw = r#"
name: bad-yaw
steps:
  - op: set_yaw
    yaw: 9
"#;
        assert!(PatternPlan::from_yaml_str(yaw).is_err());

        let move_out = r#"
name: bad-move
steps:
  - op: move_to
    x: 1.5
    y: 0.2
"#;
        assert!(PatternPlan::from_yaml_str(move_out).is_err());
    }
}
