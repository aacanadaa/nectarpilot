//! Declarative pattern plans with strict validation limits.
//!
//! M0 intentionally avoids executing arbitrary scripts. A sandboxed Lua 5.4
//! front-end can be added later as another producer of the same validated
//! [`plan::PatternStep`] stream.

pub mod error;
pub mod plan;

pub use error::ScriptError;
pub use plan::{FlatStep, PatternLimits, PatternPlan, PatternStep};
