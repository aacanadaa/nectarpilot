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

pub use config::AppConfig;
pub use error::CoreError;
pub use model::{
    ActiveBuff, BoundingBox, Detection, GatherState, HiveColor, MovementProfile, Point, TokenKind,
};
pub use scheduler::{PlanterAction, PlanterActionKind, PlanterPlanner};
pub use scoring::{PriorityScorer, ScoreBreakdown};
pub use watchdog::StallDetector;
