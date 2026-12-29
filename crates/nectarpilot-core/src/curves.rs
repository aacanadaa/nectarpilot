//! Curve evaluation primitives used by AI movement profiles and scoring.
//!
//! Curves are declarative data (YAML/JSON friendly) and deterministic:
//! evaluation is pure, never panics, and always returns a finite `f32`.

use crate::error::CoreError;
use serde::{Deserialize, Serialize};

/// A single-variable response curve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Curve {
    /// `y = slope * x + intercept`, optionally clamped to an interval.
    Linear {
        slope: f32,
        intercept: f32,
        #[serde(default)]
        clamp_min: Option<f32>,
        #[serde(default)]
        clamp_max: Option<f32>,
    },
    /// `y = base * exp(rate * x) + offset`, optionally clamped to an interval.
    Exponential {
        base: f32,
        rate: f32,
        offset: f32,
        #[serde(default)]
        clamp_min: Option<f32>,
        #[serde(default)]
        clamp_max: Option<f32>,
    },
    /// Piecewise-linear interpolation over `(x, y)` knots, clamped at the ends.
    Piecewise { knots: Vec<(f32, f32)> },
}

impl Default for Curve {
    /// Identity curve: `y = x`, unclamped.
    fn default() -> Self {
        Self::Linear {
            slope: 1.0,
            intercept: 0.0,
            clamp_min: None,
            clamp_max: None,
        }
    }
}

/// Clamp a finite/infinite value into a finite result.
fn sanitize_finite(value: f32, clamp_min: Option<f32>, clamp_max: Option<f32>) -> f32 {
    // Guard against NaN first: a NaN cannot be recovered by clamping.
    if value.is_nan() {
        let lower = clamp_min.filter(|v| v.is_finite()).unwrap_or(0.0);
        let upper = clamp_max.filter(|v| v.is_finite()).unwrap_or(lower);
        return lower.min(upper);
    }
    let (mut lo, mut hi) = (f32::MIN, f32::MAX);
    if let Some(min) = clamp_min.filter(|v| v.is_finite()) {
        lo = lo.max(min);
    }
    if let Some(max) = clamp_max.filter(|v| v.is_finite()) {
        hi = hi.min(max);
    }
    // If bounds are inverted, evaluation keeps the lower bound only after
    // clamping the upper bound to it; validation reports inverted bounds.
    if lo > hi {
        hi = lo;
    }
    if value == f32::INFINITY {
        hi
    } else if value == f32::NEG_INFINITY {
        lo
    } else {
        value.clamp(lo, hi)
    }
}

impl Curve {
    /// Convenience constructor for an unclamped linear curve.
    pub const fn linear(slope: f32, intercept: f32) -> Self {
        Self::Linear {
            slope,
            intercept,
            clamp_min: None,
            clamp_max: None,
        }
    }

    /// Convenience constructor for a clamped linear curve.
    pub const fn linear_clamped(
        slope: f32,
        intercept: f32,
        clamp_min: f32,
        clamp_max: f32,
    ) -> Self {
        Self::Linear {
            slope,
            intercept,
            clamp_min: Some(clamp_min),
            clamp_max: Some(clamp_max),
        }
    }

    /// Convenience constructor for an unclamped exponential curve.
    pub const fn exponential(base: f32, rate: f32, offset: f32) -> Self {
        Self::Exponential {
            base,
            rate,
            offset,
            clamp_min: None,
            clamp_max: None,
        }
    }

    /// Convenience constructor for a clamped exponential curve.
    pub const fn exponential_clamped(
        base: f32,
        rate: f32,
        offset: f32,
        clamp_min: f32,
        clamp_max: f32,
    ) -> Self {
        Self::Exponential {
            base,
            rate,
            offset,
            clamp_min: Some(clamp_min),
            clamp_max: Some(clamp_max),
        }
    }

    /// Convenience constructor for a piecewise curve.
    pub fn piecewise(knots: Vec<(f32, f32)>) -> Self {
        Self::Piecewise { knots }
    }

    /// Constant curve returning `value` for every input.
    pub const fn constant(value: f32) -> Self {
        Self::Linear {
            slope: 0.0,
            intercept: value,
            clamp_min: None,
            clamp_max: None,
        }
    }

    /// Evaluate the curve. Always returns a finite value.
    ///
    /// Non-finite inputs are handled gracefully: `NaN` evaluates as zero input
    /// handling, positive/negative infinity clamps to the curve's end behavior.
    pub fn eval(&self, x: f32) -> f32 {
        match self {
            Self::Linear {
                slope,
                intercept,
                clamp_min,
                clamp_max,
            } => {
                let safe_slope = if slope.is_finite() { *slope } else { 0.0 };
                let safe_intercept = if intercept.is_finite() { *intercept } else { 0.0 };
                let x = if x.is_nan() { 0.0 } else { x };
                let raw = safe_slope * x + safe_intercept;
                sanitize_finite(raw, *clamp_min, *clamp_max)
            }
            Self::Exponential {
                base,
                rate,
                offset,
                clamp_min,
                clamp_max,
            } => {
                let safe_base = if base.is_finite() { *base } else { 0.0 };
                let safe_rate = if rate.is_finite() { *rate } else { 0.0 };
                let safe_offset = if offset.is_finite() { *offset } else { 0.0 };
                let x = if x.is_nan() {
                    0.0
                } else if x == f32::INFINITY {
                    if safe_rate >= 0.0 { f32::MAX } else { f32::MIN }
                } else if x == f32::NEG_INFINITY {
                    if safe_rate >= 0.0 { f32::MIN } else { f32::MAX }
                } else {
                    x
                };
                let exponent = (safe_rate * x).clamp(-80.0, 80.0);
                // `exp` on [−80, 80] is always finite; scaling can still overflow
                // and is handled by `sanitize_finite`.
                let raw = safe_base * exponent.exp() + safe_offset;
                sanitize_finite(raw, *clamp_min, *clamp_max)
            }
            Self::Piecewise { knots } => {
                if knots.is_empty() {
                    return 0.0;
                }
                let mut sorted: Vec<(f32, f32)> = knots
                    .iter()
                    .copied()
                    .filter(|(kx, ky)| kx.is_finite() && ky.is_finite())
                    .collect();
                if sorted.is_empty() {
                    return 0.0;
                }
                sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
                let x = if x.is_nan() {
                    0.0
                } else if x == f32::INFINITY {
                    sorted[sorted.len() - 1].0
                } else if x == f32::NEG_INFINITY {
                    sorted[0].0
                } else {
                    x
                };
                let first = sorted[0];
                if x <= first.0 {
                    return clamp_unit(first.1);
                }
                let last = sorted[sorted.len() - 1];
                if x >= last.0 {
                    return clamp_unit(last.1);
                }
                for pair in sorted.windows(2) {
                    let (x0, y0) = pair[0];
                    let (x1, y1) = pair[1];
                    if x >= x0 && x <= x1 {
                        let span = x1 - x0;
                        if span.abs() <= f32::EPSILON {
                            return clamp_unit(y1);
                        }
                        let t = (x - x0) / span;
                        let value = y0 + (y1 - y0) * t;
                        if value.is_finite() {
                            return value;
                        }
                        return clamp_unit(y1);
                    }
                }
                clamp_unit(last.1)
            }
        }
    }

    /// Validate structural invariants: finite parameters, sane clamp bounds,
    /// and sorted non-empty knots for piecewise curves.
    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::Linear {
                slope,
                intercept,
                clamp_min,
                clamp_max,
            } => {
                validate_finite("linear.slope", *slope)?;
                validate_finite("linear.intercept", *intercept)?;
                validate_clamps(*clamp_min, *clamp_max)
            }
            Self::Exponential {
                base,
                rate,
                offset,
                clamp_min,
                clamp_max,
            } => {
                validate_finite("exponential.base", *base)?;
                validate_finite("exponential.rate", *rate)?;
                validate_finite("exponential.offset", *offset)?;
                validate_clamps(*clamp_min, *clamp_max)
            }
            Self::Piecewise { knots } => {
                if knots.is_empty() {
                    return Err(CoreError::Validation(
                        "piecewise curve must contain at least one knot".to_owned(),
                    ));
                }
                let mut previous_x: Option<f32> = None;
                for (index, (x, y)) in knots.iter().enumerate() {
                    validate_finite(&format!("piecewise.knots[{index}].x"), *x)?;
                    validate_finite(&format!("piecewise.knots[{index}].y"), *y)?;
                    if let Some(prev) = previous_x {
                        if *x < prev {
                            return Err(CoreError::Validation(format!(
                                "piecewise.knots[{index}].x ({x}) must be sorted ascending (previous {prev})"
                            )));
                        }
                    }
                    previous_x = Some(*x);
                }
                Ok(())
            }
        }
    }

    /// Validate and evaluate, returning an error for malformed curves.
    pub fn checked_eval(&self, x: f32) -> Result<f32, CoreError> {
        self.validate()?;
        Ok(self.eval(x))
    }
}

fn clamp_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-f32::MAX, f32::MAX)
    } else if value.is_sign_positive() {
        f32::MAX
    } else {
        -f32::MAX
    }
}

fn validate_finite(field: &str, value: f32) -> Result<(), CoreError> {
    if !value.is_finite() {
        return Err(CoreError::Validation(format!(
            "{field} must be finite, got {value}"
        )));
    }
    Ok(())
}

fn validate_clamps(clamp_min: Option<f32>, clamp_max: Option<f32>) -> Result<(), CoreError> {
    if let Some(min) = clamp_min {
        validate_finite("clamp_min", min)?;
    }
    if let Some(max) = clamp_max {
        validate_finite("clamp_max", max)?;
    }
    if let (Some(min), Some(max)) = (clamp_min, clamp_max) {
        if min > max {
            return Err(CoreError::Validation(format!(
                "clamp_min ({min}) must be <= clamp_max ({max})"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_evaluates_and_clamps() {
        let linear = Curve::linear(2.0, 1.0);
        assert!((linear.eval(3.0) - 7.0).abs() < 1e-6);
        assert!(linear.validate().is_ok());

        let clamped = Curve::linear_clamped(2.0, 0.0, 0.0, 5.0);
        assert_eq!(clamped.eval(-10.0), 0.0);
        assert_eq!(clamped.eval(10.0), 5.0);
        assert!((clamped.eval(2.0) - 4.0).abs() < 1e-6);
    }

    #[test]
    fn exponential_evaluates_and_clamps() {
        let growth = Curve::exponential(1.0, 0.5, 0.0);
        assert!((growth.eval(0.0) - 1.0).abs() < 1e-6);
        assert!((growth.eval(2.0) - 1.0f32.exp()).abs() < 1e-4);

        let decay = Curve::exponential_clamped(1.0, -0.25, 0.1, 0.2, 1.1);
        assert!((decay.eval(0.0) - 1.1).abs() < 1e-6); // 1.0 + 0.1 clamped to 1.1
        assert!((decay.eval(10.0) - 0.2).abs() < 1e-6); // clamped floor
        // Extreme inputs stay finite.
        assert!(decay.eval(1.0e30).is_finite());
        assert!(decay.eval(-1.0e30).is_finite());
    }

    #[test]
    fn piecewise_interpolates_and_clamps_at_ends() {
        let curve = Curve::piecewise(vec![(0.0, 0.0), (1.0, 2.0), (3.0, 2.0)]);
        assert_eq!(curve.eval(-5.0), 0.0);
        assert!((curve.eval(0.5) - 1.0).abs() < 1e-6);
        assert!((curve.eval(1.5) - 2.0).abs() < 1e-6);
        assert_eq!(curve.eval(99.0), 2.0);
        assert!(curve.validate().is_ok());

        let single = Curve::piecewise(vec![(2.0, 7.5)]);
        assert_eq!(single.eval(0.0), 7.5);
        assert_eq!(single.eval(100.0), 7.5);

        // Unsorted input still evaluates deterministically.
        let unsorted = Curve::piecewise(vec![(3.0, 2.0), (0.0, 0.0), (1.0, 2.0)]);
        assert!((unsorted.eval(0.5) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn empty_knots_eval_gracefully_and_fail_validation() {
        let empty = Curve::piecewise(vec![]);
        assert_eq!(empty.eval(1.0), 0.0);
        assert_eq!(empty.eval(f32::NAN), 0.0);
        assert_eq!(empty.eval(f32::INFINITY), 0.0);
        assert!(empty.validate().is_err());
    }

    #[test]
    fn eval_always_finite_for_nan_and_infinity() {
        let curves = [
            Curve::linear(3.0, -2.0),
            Curve::linear_clamped(1.0, 0.0, 0.0, 1.0),
            Curve::exponential(2.0, 5.0, 1.0),
            Curve::exponential_clamped(2.0, -5.0, 1.0, -1.0, 3.0),
            Curve::piecewise(vec![(0.0, 1.0), (10.0, 5.0)]),
        ];
        for curve in curves {
            for input in [
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::MAX,
                f32::MIN,
                0.0,
                -1.0,
                1.0e20,
                -1.0e20,
            ] {
                let value = curve.eval(input);
                assert!(value.is_finite(), "curve {curve:?} input {input} -> {value}");
            }
        }
    }

    #[test]
    fn validation_rejects_bad_curves() {
        assert!(Curve::linear(f32::NAN, 0.0).validate().is_err());
        assert!(Curve::linear(f32::INFINITY, 0.0).validate().is_err());
        assert!(Curve::linear_clamped(1.0, 0.0, 5.0, 1.0).validate().is_err());
        assert!(Curve::exponential(f32::NAN, 1.0, 0.0).validate().is_err());
        assert!(Curve::exponential(1.0, f32::INFINITY, 0.0).validate().is_err());
        assert!(Curve::exponential_clamped(1.0, 0.1, 0.0, 2.0, 1.0)
            .validate()
            .is_err());
        assert!(Curve::piecewise(vec![(0.0, 0.0), (f32::NAN, 1.0)])
            .validate()
            .is_err());
        assert!(Curve::piecewise(vec![(1.0, 0.0), (0.5, 1.0)])
            .validate()
            .is_err());
        assert!(Curve::linear(1.0, 0.0).validate().is_ok());
    }

    #[test]
    fn serde_tagged_round_trip() {
        let curves = vec![
            Curve::linear(0.5, 1.0),
            Curve::exponential_clamped(1.0, -0.2, 0.0, 0.1, 1.0),
            Curve::piecewise(vec![(0.0, 0.0), (1.0, 1.0)]),
        ];
        for curve in curves {
            let json = serde_json::to_string(&curve).unwrap();
            let back: Curve = serde_json::from_str(&json).unwrap();
            assert_eq!(back, curve);
            let yaml = serde_yaml::to_string(&curve).unwrap();
            let back_yaml: Curve = serde_yaml::from_str(&yaml).unwrap();
            assert_eq!(back_yaml, curve);
        }
        let tagged: serde_json::Value = serde_json::to_value(Curve::linear(1.0, 0.0)).unwrap();
        assert_eq!(tagged["kind"], "linear");
        let exp: serde_json::Value = serde_json::to_value(Curve::exponential(1.0, 0.1, 0.0)).unwrap();
        assert_eq!(exp["kind"], "exponential");
        let pw: serde_json::Value = serde_json::to_value(Curve::piecewise(vec![(0.0, 1.0)])).unwrap();
        assert_eq!(pw["kind"], "piecewise");
    }
}
