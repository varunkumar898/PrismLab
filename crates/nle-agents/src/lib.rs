//! Standalone agent catalog, routing, and safe runtime primitives for NLE editing agents.

pub mod catalog;
pub mod runtime;

pub use catalog::{
    CostTier, HardwareProfile, ModelCatalog, ModelEntry, ModelFit, ProviderId, QualityTier,
    RouteDecision, RouteError, RouteRequest, VIDEO_MODEL_CATALOG, VideoModelEntry,
    check_video_model_fit, is_local_endpoint, route_model,
};
pub use runtime::{
    AgentBudget, AgentMode, AgentRole, AgentRunRecord, AgentSpec, AgentState, BranchSafetyError,
    MockVideoModel, VideoEditRequest, VideoModel, VideoModelError, VideoObjectRef,
    enforce_branch_safety, redact_secrets,
};
