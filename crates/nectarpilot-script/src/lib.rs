//! Declarative pattern plans, the sandboxed Lua 5.4 pattern engine, pattern
//! library hot-reload, and Test Bench gather recordings.
//!
//! Both YAML plans and sandboxed Lua patterns compile to the same validated
//! [`FlatStep`] stream. Lua execution is bounded by static admission checks
//! plus runtime instruction, step, sleep, wall-clock, recursion, and memory
//! budgets.

pub mod error;
pub mod library;
pub mod lua_sandbox;
pub mod plan;
pub mod recording;

pub use error::ScriptError;
pub use library::{
    builtin_lua_patterns, builtin_lua_sources, validate_pattern_id, PatternEntry, PatternKind,
    PatternLibrary, PatternWatcher,
};
pub use lua_sandbox::{
    extract_settings_comment, static_check, LuaBudget, LuaPatternContext, LuaPatternMetadata,
    LuaSandbox,
};
pub use plan::{FlatStep, PatternLimits, PatternPlan, PatternStep};
pub use recording::{
    now_unix_ms, GatherRecording, GatherTickRecord, PathObservation, PathTestCase, PathTestResult,
    PathTestSuite, RecordedDetection,
};
