//! Master automation engine and domain state machines for NectarPilot.

pub mod boosts;
pub mod collect;
pub mod context;
pub mod field_router;
pub mod gather;
pub mod hops;
pub mod inventory;
pub mod memory_match;
pub mod planters;
pub mod quests;
pub mod rbc;
pub mod reporting;
pub mod state_machine;
pub mod tad_sync;

pub use context::{
    default_profile_for_config, EngineContext, EngineError, EngineEvent, EngineLogBuffer,
    EngineLogEntry,
};
pub use field_router::{resolve_node, FieldRouter, RouteSegment, TravelMethod, FIELD_NODES, ROUTE_NODES};
pub use gather::{GatherController, GatherDecision, GatherMode};
pub use planters::{
    PlanterExecuted, PlanterExecutionAction, PlanterExecutor, PlanterExecutorState, PlanterHarvest,
    PlanterMissScreenshot,
};
pub use state_machine::{
    execute_flat_steps, execute_flat_steps_at, is_valid_transition, AutomationEngine,
    EngineSnapshot, EngineState, EngineStateMachine, RunSummary, StateTransition, TickOutcome,
};
