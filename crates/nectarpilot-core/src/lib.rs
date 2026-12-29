//! Core domain, configuration, reactive path store, AI profiles, planter
//! scheduling, and safety primitives for NectarPilot.

pub mod accounts;
pub mod config;
pub mod curves;
pub mod error;
pub mod model;
pub mod persistence;
pub mod planters;
pub mod presets;
pub mod profiles;
pub mod scheduler;
pub mod scoring;
pub mod state;
pub mod statistics;
pub mod store;
pub mod tokens;
pub mod watchdog;

pub use accounts::{AccountDatabase, AccountRecord, PresetBinding, ServerRecord};
pub use config::{AppConfig, PresetConfig};
pub use curves::Curve;
pub use error::CoreError;
pub use model::{
    ActiveBuff, BoundingBox, Detection, GatherState, HiveColor, MovementProfile, Point, TokenKind,
};
pub use persistence::{
    atomic_write, config_dir, load_json_or_quarantine, load_yaml_or_quarantine, save_json,
    save_yaml, FileStore,
};
pub use planters::{
    all_field_meta, field_meta, reconcile_inventory, FieldPlanterMeta, InventoryReconciliation,
    LootHorizonPrediction, LootScheduleCombo, LootSchedulePoint, NectarTarget, NectarType,
    PlanterCycle, PlanterKind, PlanterPlant, PlanterRuntimeState, PlanterSchedule,
    PlanterScheduleAction, PlanterScheduleItem, PlanterSolver, PlanterStudioConfig, PlanterTrack,
};
pub use presets::{
    export_sanitized_preset, import_preset_yaml, redact_secrets, redact_string_secrets,
    PresetLibrary,
};
pub use profiles::{
    all_hives_profile, blue_eco_profile, blue_profile, builtin_profile, builtin_profiles,
    load_profile_file, mixed_profile, profile_canonical_json, profile_content_hash, red_profile,
    save_profile_json, save_profile_yaml, validate_profile, ActionRule, ActionRuleTrigger,
    AiMovementProfile, ProfileTuning, RedGatherOverrides, RuleContext, WeightedPickerTuning,
};
pub use scheduler::{planter_config_to_studio, PlanterAction, PlanterActionKind, PlanterPlanner};
pub use scoring::{AiScorer, PriorityScorer, RichScoreBreakdown, ScoreBreakdown, TokenObservation};
pub use state::{default_state_roots, MacroRuntimeState, RuntimeState, StateConfig};
pub use statistics::{
    AnalyticsState, BugKillStat, HopStat, HourlyBucket, PlanterStatEntry, SessionStats,
    StatisticsState,
};
pub use store::{
    compile_path, parse_path, path_matches, PathChange, PathOp, PathOpKind, PathSegment, PathStore,
    PathStoreHandle, SubscriptionId, ROOT_NAMES,
};
pub use tokens::{default_token_registry, TokenCategory, TokenClass, TokenClassMeta};
pub use watchdog::{
    ActionRateBudget, CaptureAction, CaptureWatchdog, ConsecutiveErrorGuard,
    LaunchDeadlockWatchdog, StallDetector, DEFAULT_LAUNCH_DEADLOCK_THRESHOLD,
};
