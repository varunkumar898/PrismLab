//! Agent runtime types, branch-safety enforcement, secret-free run records, and mock video model.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::catalog::{ProviderId, QualityTier};

/// Operating mode for an editing agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentMode {
    Plan,
    Build,
    Review,
}

/// Lifecycle state of an agent run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Working,
    WaitingForUser,
    Done,
    Failed,
}

/// Hard execution budget assigned to an agent run.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AgentBudget {
    pub max_steps: u32,
    pub max_cost_usd: f64,
    pub max_secs: u64,
}

impl Default for AgentBudget {
    fn default() -> Self {
        Self {
            max_steps: 12,
            max_cost_usd: 1.0,
            max_secs: 180,
        }
    }
}

impl AgentBudget {
    /// Returns true if the supplied usage stays within all configured limits.
    pub fn is_within_budget(&self, steps: u32, cost_usd: f64, elapsed_secs: u64) -> bool {
        steps <= self.max_steps && cost_usd <= self.max_cost_usd && elapsed_secs <= self.max_secs
    }
}

/// Built-in NLE agent specializations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRole {
    Cutter,
    Captioner,
    Colorist,
}

impl AgentRole {
    /// Display name for the role.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cutter => "Cutter",
            Self::Captioner => "Captioner",
            Self::Colorist => "Colorist",
        }
    }
}

impl fmt::Display for AgentRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Specification describing a reusable editing agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentSpec {
    pub role: AgentRole,
    pub name: String,
    pub mode: AgentMode,
    pub preferred_tier: QualityTier,
    pub budget: AgentBudget,
    pub system_prompt: String,
    pub allowed_tools: Vec<String>,
}

impl AgentSpec {
    /// Default spec for a timeline cutting agent.
    pub fn cutter() -> Self {
        Self {
            role: AgentRole::Cutter,
            name: "Cutter".to_owned(),
            mode: AgentMode::Plan,
            preferred_tier: QualityTier::Balanced,
            budget: AgentBudget {
                max_steps: 16,
                max_cost_usd: 0.75,
                max_secs: 180,
            },
            system_prompt: "Trim silence, tighten pacing, and propose non-destructive cuts on a working branch.".to_owned(),
            allowed_tools: vec![
                "timeline.inspect".to_owned(),
                "timeline.split".to_owned(),
                "timeline.trim".to_owned(),
            ],
        }
    }

    /// Default spec for a captioning agent.
    pub fn captioner() -> Self {
        Self {
            role: AgentRole::Captioner,
            name: "Captioner".to_owned(),
            mode: AgentMode::Build,
            preferred_tier: QualityTier::Fast,
            budget: AgentBudget {
                max_steps: 10,
                max_cost_usd: 0.35,
                max_secs: 120,
            },
            system_prompt: "Generate accurate, readable captions synced to dialogue timestamps."
                .to_owned(),
            allowed_tools: vec![
                "audio.transcribe".to_owned(),
                "captions.insert".to_owned(),
                "captions.retime".to_owned(),
            ],
        }
    }

    /// Default spec for a color grading agent.
    pub fn colorist() -> Self {
        Self {
            role: AgentRole::Colorist,
            name: "Colorist".to_owned(),
            mode: AgentMode::Review,
            preferred_tier: QualityTier::BestQuality,
            budget: AgentBudget {
                max_steps: 12,
                max_cost_usd: 1.50,
                max_secs: 240,
            },
            system_prompt: "Balance exposure, match shots, and apply reversible grade adjustments on a working branch.".to_owned(),
            allowed_tools: vec![
                "color.scopes".to_owned(),
                "color.balance".to_owned(),
                "color.match_shot".to_owned(),
            ],
        }
    }
}

/// Redacts common API key patterns from free-form text before persisting records.
pub fn redact_secrets(input: &str) -> String {
    let mut out_tokens = Vec::new();
    for token in input.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        let is_secret = token.starts_with("sk-")
            || token.starts_with("pk-")
            || token.starts_with("AIza")
            || token.starts_with("gsk_")
            || token.starts_with("xai-")
            || lower.starts_with("api_key=")
            || lower.starts_with("apikey=")
            || lower.starts_with("bearer_");
        if is_secret {
            out_tokens.push("[REDACTED]");
        } else {
            out_tokens.push(token);
        }
    }
    out_tokens.join(" ")
}

/// Serializable audit record of an agent run. Intentionally contains no API key fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentRunRecord {
    pub run_id: String,
    pub agent_name: String,
    pub role: AgentRole,
    pub mode: AgentMode,
    pub state: AgentState,
    pub branch: String,
    pub provider: ProviderId,
    pub model_id: String,
    pub steps_taken: u32,
    pub cost_usd: f64,
    pub elapsed_secs: u64,
    pub summary: String,
    pub created_object_refs: Vec<String>,
}

impl AgentRunRecord {
    /// Creates a new run record with free-form summary text scrubbed of secret-like tokens.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        run_id: impl Into<String>,
        spec: &AgentSpec,
        state: AgentState,
        branch: impl Into<String>,
        provider: ProviderId,
        model_id: impl Into<String>,
        steps_taken: u32,
        cost_usd: f64,
        elapsed_secs: u64,
        summary: &str,
        created_object_refs: Vec<String>,
    ) -> Self {
        Self {
            run_id: run_id.into(),
            agent_name: spec.name.clone(),
            role: spec.role,
            mode: spec.mode,
            state,
            branch: branch.into(),
            provider,
            model_id: model_id.into(),
            steps_taken,
            cost_usd,
            elapsed_secs,
            summary: redact_secrets(summary),
            created_object_refs,
        }
    }
}

/// Error returned when an agent attempts to mutate the protected `"Main"` branch without approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BranchSafetyError {
    MainBranchProtected { branch: String },
}

impl fmt::Display for BranchSafetyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MainBranchProtected { branch } => write!(
                f,
                "cannot write to protected branch '{branch}' without explicit user approval"
            ),
        }
    }
}

impl std::error::Error for BranchSafetyError {}

/// Rejects writes to the `"Main"` branch (case-insensitive) unless `user_approved_main` is true.
pub fn enforce_branch_safety(
    branch: &str,
    user_approved_main: bool,
) -> Result<(), BranchSafetyError> {
    let normalized = branch.trim();
    if normalized.eq_ignore_ascii_case("main") && !user_approved_main {
        return Err(BranchSafetyError::MainBranchProtected {
            branch: normalized.to_owned(),
        });
    }
    Ok(())
}

/// Immutable reference to a media/timeline object produced or inspected by a video model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoObjectRef {
    pub id: String,
    pub source_id: String,
    pub branch: String,
    pub label: String,
    pub derived_from: Option<String>,
    pub metadata: BTreeMap<String, String>,
}

impl VideoObjectRef {
    /// Constructs a root video object reference.
    pub fn root(
        id: impl Into<String>,
        branch: impl Into<String>,
        label: impl Into<String>,
    ) -> Self {
        let id = id.into();
        Self {
            source_id: id.clone(),
            id,
            branch: branch.into(),
            label: label.into(),
            derived_from: None,
            metadata: BTreeMap::new(),
        }
    }
}

/// Request sent to a [`VideoModel`] to produce a derived object reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoEditRequest {
    pub operation: String,
    pub target_branch: String,
    pub new_id: String,
    pub label: String,
    pub params: BTreeMap<String, String>,
}

/// Errors returned by [`VideoModel`] operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoModelError {
    BranchSafety(BranchSafetyError),
    InvalidRequest(String),
}

impl fmt::Display for VideoModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BranchSafety(err) => fmt::Display::fmt(err, f),
            Self::InvalidRequest(msg) => write!(f, "invalid video model request: {msg}"),
        }
    }
}

impl std::error::Error for VideoModelError {}

impl From<BranchSafetyError> for VideoModelError {
    fn from(value: BranchSafetyError) -> Self {
        Self::BranchSafety(value)
    }
}

/// Abstraction for generative or automated video editing models.
///
/// Implementations must leave the original [`VideoObjectRef`] untouched and return
/// a newly derived reference.
pub trait VideoModel: fmt::Debug {
    /// Friendly name of the model implementation.
    fn name(&self) -> &str;

    /// Applies `request` to `original`, returning a new derived [`VideoObjectRef`].
    fn apply_edit(
        &self,
        original: &VideoObjectRef,
        request: &VideoEditRequest,
        user_approved_main: bool,
    ) -> Result<VideoObjectRef, VideoModelError>;
}

/// Deterministic mock [`VideoModel`] for offline development and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockVideoModel {
    name: String,
}

impl MockVideoModel {
    /// Creates a new mock model with the given name.
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

impl Default for MockVideoModel {
    fn default() -> Self {
        Self::new("mock-video-v1")
    }
}

impl VideoModel for MockVideoModel {
    fn name(&self) -> &str {
        &self.name
    }

    fn apply_edit(
        &self,
        original: &VideoObjectRef,
        request: &VideoEditRequest,
        user_approved_main: bool,
    ) -> Result<VideoObjectRef, VideoModelError> {
        enforce_branch_safety(&request.target_branch, user_approved_main)?;

        if request.new_id.trim().is_empty() {
            return Err(VideoModelError::InvalidRequest(
                "new_id must not be empty".to_owned(),
            ));
        }
        if request.new_id == original.id {
            return Err(VideoModelError::InvalidRequest(
                "new_id must differ from original object id".to_owned(),
            ));
        }

        let mut metadata = original.metadata.clone();
        metadata.insert("model".to_owned(), self.name.clone());
        metadata.insert("operation".to_owned(), request.operation.clone());
        for (key, value) in &request.params {
            metadata.insert(key.clone(), value.clone());
        }

        Ok(VideoObjectRef {
            id: request.new_id.clone(),
            source_id: original.source_id.clone(),
            branch: request.target_branch.clone(),
            label: request.label.clone(),
            derived_from: Some(original.id.clone()),
            metadata,
        })
    }
}
