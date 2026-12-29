//! Core domain, configuration, scoring, scheduling, and safety primitives for
//! NectarPilot. This crate is intentionally free of OS, network, and game
//! automation side effects so it can be tested deterministically.

pub mod config;
pub mod error;
pub mod model;
pub mod scheduler;
pub mod scoring;
pub mod watchdog;

pub use config::AppConfig;
pub use error::CoreError;
pub use model::{
    ActiveBuff, BoundingBox, Detection, GatherState, HiveColor, MovementProfile, Point, TokenKind,
};
pub use scheduler::{PlanterAction, PlanterActionKind, PlanterPlanner};
pub use scoring::{PriorityScorer, ScoreBreakdown};
pub use watchdog::StallDetector;
