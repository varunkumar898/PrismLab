//! Offline models.dev-style provider catalog and quota-aware model router.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Supported inference providers in the offline catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    OpenRouter,
    OpenAi,
    Anthropic,
    Google,
    Mistral,
    Groq,
    Together,
    DeepSeek,
    Xai,
    Ollama,
    LmStudio,
    Custom,
}

impl ProviderId {
    /// All providers included in the offline catalog.
    pub const ALL: [Self; 12] = [
        Self::OpenRouter,
        Self::OpenAi,
        Self::Anthropic,
        Self::Google,
        Self::Mistral,
        Self::Groq,
        Self::Together,
        Self::DeepSeek,
        Self::Xai,
        Self::Ollama,
        Self::LmStudio,
        Self::Custom,
    ];

    /// Human-readable provider label.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::OpenRouter => "OpenRouter",
            Self::OpenAi => "OpenAI",
            Self::Anthropic => "Anthropic",
            Self::Google => "Google",
            Self::Mistral => "Mistral",
            Self::Groq => "Groq",
            Self::Together => "Together",
            Self::DeepSeek => "DeepSeek",
            Self::Xai => "xAI",
            Self::Ollama => "Ollama",
            Self::LmStudio => "LM Studio",
            Self::Custom => "Custom",
        }
    }

    /// Default API base URL for this provider.
    pub const fn default_endpoint(self) -> &'static str {
        match self {
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::OpenAi => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com/v1",
            Self::Google => "https://generativelanguage.googleapis.com/v1beta",
            Self::Mistral => "https://api.mistral.ai/v1",
            Self::Groq => "https://api.groq.com/openai/v1",
            Self::Together => "https://api.together.xyz/v1",
            Self::DeepSeek => "https://api.deepseek.com/v1",
            Self::Xai => "https://api.x.ai/v1",
            Self::Ollama => "http://127.0.0.1:11434/v1",
            Self::LmStudio => "http://127.0.0.1:1234/v1",
            Self::Custom => "http://127.0.0.1:8080/v1",
        }
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

/// Friendly speed/quality tier label shown in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum QualityTier {
    #[serde(rename = "Fast")]
    Fast,
    #[serde(rename = "Balanced")]
    Balanced,
    #[serde(rename = "Best Quality")]
    BestQuality,
}

impl QualityTier {
    /// Display label for the tier.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fast => "Fast",
            Self::Balanced => "Balanced",
            Self::BestQuality => "Best Quality",
        }
    }
}

impl fmt::Display for QualityTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Relative cost tier for a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CostTier {
    Low,
    Medium,
    High,
}

impl CostTier {
    /// Display label for the cost tier.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

impl fmt::Display for CostTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A single model entry in the offline catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    pub provider: ProviderId,
    pub display_name: String,
    pub tier: QualityTier,
    pub cost_tier: CostTier,
    pub free_tier: bool,
    pub endpoint: String,
    pub context_window: u32,
    pub input_cost_per_million_usd: f64,
    pub output_cost_per_million_usd: f64,
}

impl ModelEntry {
    /// Returns true if this model's endpoint points at a local host.
    pub fn is_local(&self) -> bool {
        is_local_endpoint(&self.endpoint)
    }
}

/// Returns true when `endpoint` targets a loopback or local-network host.
///
/// Recognizes `localhost`, `127.0.0.1`, `127.x.x.x`, `::1`, `[::1]`, `0.0.0.0`,
/// and `.local` hostnames with or without a URL scheme, port, or path.
pub fn is_local_endpoint(endpoint: &str) -> bool {
    let trimmed = endpoint.trim();
    if trimmed.is_empty() {
        return false;
    }

    let without_scheme = trimmed.split_once("://").map_or(trimmed, |(_, rest)| rest);

    let authority = without_scheme.split('/').next().unwrap_or(without_scheme);

    // Strip optional userinfo (`user:pass@host`).
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, rest)| rest);

    let host = if let Some(rest) = host_port.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else if host_port.matches(':').count() == 1 {
        host_port.split(':').next().unwrap_or("")
    } else {
        host_port
    };

    let lower = host.to_ascii_lowercase();
    if lower == "localhost"
        || lower == "::1"
        || lower == "0.0.0.0"
        || lower.ends_with(".local")
        || lower.ends_with(".localhost")
    {
        return true;
    }

    is_loopback_ipv4(&lower)
}

fn is_loopback_ipv4(host: &str) -> bool {
    let mut parts = host.split('.');
    let Some(first) = parts.next() else {
        return false;
    };
    if first != "127" {
        return false;
    }
    let mut count = 1usize;
    for part in parts {
        if part.parse::<u8>().is_err() {
            return false;
        }
        count += 1;
    }
    count == 4
}

/// Offline catalog of model metadata modeled after models.dev.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelCatalog {
    models: Vec<ModelEntry>,
}

impl ModelCatalog {
    /// Creates a catalog from an explicit list of entries.
    pub fn new(models: Vec<ModelEntry>) -> Self {
        Self { models }
    }

    /// Returns the built-in offline catalog spanning all 12 supported providers.
    pub fn offline_default() -> Self {
        let mut models = Vec::new();
        let mut push = |id: &str,
                        provider: ProviderId,
                        display_name: &str,
                        tier: QualityTier,
                        cost_tier: CostTier,
                        free_tier: bool,
                        context_window: u32,
                        input_cost: f64,
                        output_cost: f64| {
            models.push(ModelEntry {
                id: id.to_owned(),
                provider,
                display_name: display_name.to_owned(),
                tier,
                cost_tier,
                free_tier,
                endpoint: provider.default_endpoint().to_owned(),
                context_window,
                input_cost_per_million_usd: input_cost,
                output_cost_per_million_usd: output_cost,
            });
        };

        // OpenRouter
        push(
            "openrouter/auto",
            ProviderId::OpenRouter,
            "OpenRouter Auto",
            QualityTier::Balanced,
            CostTier::Medium,
            false,
            128_000,
            1.5,
            5.0,
        );
        push(
            "openrouter/free-router",
            ProviderId::OpenRouter,
            "OpenRouter Free Router",
            QualityTier::Fast,
            CostTier::Low,
            true,
            64_000,
            0.0,
            0.0,
        );

        // OpenAI
        push(
            "openai/gpt-4.1-mini",
            ProviderId::OpenAi,
            "GPT-4.1 Mini",
            QualityTier::Fast,
            CostTier::Low,
            false,
            1_047_576,
            0.4,
            1.6,
        );
        push(
            "openai/gpt-4.1",
            ProviderId::OpenAi,
            "GPT-4.1",
            QualityTier::BestQuality,
            CostTier::High,
            false,
            1_047_576,
            2.0,
            8.0,
        );

        // Anthropic
        push(
            "anthropic/claude-sonnet-4",
            ProviderId::Anthropic,
            "Claude Sonnet 4",
            QualityTier::Balanced,
            CostTier::Medium,
            false,
            200_000,
            3.0,
            15.0,
        );
        push(
            "anthropic/claude-opus-4",
            ProviderId::Anthropic,
            "Claude Opus 4",
            QualityTier::BestQuality,
            CostTier::High,
            false,
            200_000,
            15.0,
            75.0,
        );

        // Google
        push(
            "google/gemini-2.5-flash",
            ProviderId::Google,
            "Gemini 2.5 Flash",
            QualityTier::Fast,
            CostTier::Low,
            true,
            1_048_576,
            0.0,
            0.0,
        );
        push(
            "google/gemini-2.5-pro",
            ProviderId::Google,
            "Gemini 2.5 Pro",
            QualityTier::BestQuality,
            CostTier::Medium,
            false,
            1_048_576,
            1.25,
            10.0,
        );

        // Mistral
        push(
            "mistral/mistral-small-latest",
            ProviderId::Mistral,
            "Mistral Small",
            QualityTier::Fast,
            CostTier::Low,
            true,
            128_000,
            0.0,
            0.0,
        );
        push(
            "mistral/mistral-large-latest",
            ProviderId::Mistral,
            "Mistral Large",
            QualityTier::Balanced,
            CostTier::Medium,
            false,
            128_000,
            2.0,
            6.0,
        );

        // Groq
        push(
            "groq/llama-3.3-70b-versatile",
            ProviderId::Groq,
            "Llama 3.3 70B (Groq)",
            QualityTier::Fast,
            CostTier::Low,
            true,
            131_072,
            0.0,
            0.0,
        );

        // Together
        push(
            "together/llama-3.3-70b-instruct-turbo",
            ProviderId::Together,
            "Llama 3.3 70B Turbo",
            QualityTier::Balanced,
            CostTier::Low,
            false,
            131_072,
            0.88,
            0.88,
        );

        // DeepSeek
        push(
            "deepseek/deepseek-chat",
            ProviderId::DeepSeek,
            "DeepSeek Chat",
            QualityTier::Balanced,
            CostTier::Low,
            false,
            128_000,
            0.27,
            1.1,
        );

        // xAI
        push(
            "xai/grok-3-mini",
            ProviderId::Xai,
            "Grok 3 Mini",
            QualityTier::Fast,
            CostTier::Low,
            false,
            131_072,
            0.3,
            0.5,
        );

        // Ollama (local)
        push(
            "ollama/qwen2.5-coder:7b",
            ProviderId::Ollama,
            "Qwen 2.5 Coder 7B (Local)",
            QualityTier::Fast,
            CostTier::Low,
            true,
            32_768,
            0.0,
            0.0,
        );

        // LM Studio (local)
        push(
            "lmstudio/local-model",
            ProviderId::LmStudio,
            "LM Studio Active Model",
            QualityTier::Balanced,
            CostTier::Low,
            true,
            32_768,
            0.0,
            0.0,
        );

        // Custom (local default, user-configurable)
        push(
            "custom/default",
            ProviderId::Custom,
            "Custom OpenAI-Compatible Endpoint",
            QualityTier::Balanced,
            CostTier::Low,
            true,
            32_768,
            0.0,
            0.0,
        );

        Self { models }
    }

    /// Returns all entries in the catalog.
    pub fn models(&self) -> &[ModelEntry] {
        &self.models
    }

    /// Returns all distinct providers represented in this catalog.
    pub fn providers(&self) -> Vec<ProviderId> {
        let mut out = Vec::new();
        for model in &self.models {
            if !out.contains(&model.provider) {
                out.push(model.provider);
            }
        }
        out
    }

    /// Looks up a model entry by exact ID.
    pub fn find_model(&self, id: &str) -> Option<&ModelEntry> {
        self.models.iter().find(|entry| entry.id == id)
    }

    /// Returns all models belonging to `provider`.
    pub fn models_for_provider(&self, provider: ProviderId) -> Vec<&ModelEntry> {
        self.models
            .iter()
            .filter(|entry| entry.provider == provider)
            .collect()
    }
}

impl Default for ModelCatalog {
    fn default() -> Self {
        Self::offline_default()
    }
}

/// Constraints and preferences for routing a request to a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteRequest {
    pub preferred_model_id: Option<String>,
    pub preferred_provider: Option<ProviderId>,
    pub preferred_tier: Option<QualityTier>,
    pub max_cost_tier: CostTier,
    pub require_free: bool,
    pub require_local: bool,
    pub allow_fallback: bool,
    pub exhausted_models: Vec<String>,
}

impl Default for RouteRequest {
    fn default() -> Self {
        Self {
            preferred_model_id: None,
            preferred_provider: None,
            preferred_tier: None,
            max_cost_tier: CostTier::High,
            require_free: false,
            require_local: false,
            allow_fallback: true,
            exhausted_models: Vec::new(),
        }
    }
}

/// Outcome of routing a request through the offline catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteDecision {
    pub selected: ModelEntry,
    pub fell_back: bool,
    pub skipped_models: Vec<String>,
    pub reason: String,
}

/// Errors produced when no model can satisfy a routing request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RouteError {
    NoMatchingModel,
    AllModelsExhausted { skipped_models: Vec<String> },
}

impl fmt::Display for RouteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoMatchingModel => f.write_str("no model in catalog matches routing constraints"),
            Self::AllModelsExhausted { skipped_models } => write!(
                f,
                "all matching models are exhausted (skipped: {})",
                skipped_models.join(", ")
            ),
        }
    }
}

impl std::error::Error for RouteError {}

fn matches_constraints(entry: &ModelEntry, req: &RouteRequest) -> bool {
    if entry.cost_tier > req.max_cost_tier {
        return false;
    }
    if req.require_free && !entry.free_tier {
        return false;
    }
    if req.require_local && !entry.is_local() {
        return false;
    }
    true
}

fn is_exhausted(entry: &ModelEntry, req: &RouteRequest) -> bool {
    req.exhausted_models.iter().any(|id| id == &entry.id)
}

fn candidate_rank(entry: &ModelEntry, req: &RouteRequest) -> (u8, u8, u8, u8) {
    let exact_model_miss = match req.preferred_model_id.as_deref() {
        Some(id) if id == entry.id => 0,
        _ => 1,
    };
    let provider_miss = match req.preferred_provider {
        Some(p) if p == entry.provider => 0,
        None => 0,
        _ => 1,
    };
    let tier_miss = match req.preferred_tier {
        Some(t) if t == entry.tier => 0,
        None => 0,
        _ => 1,
    };
    let free_miss = u8::from(!entry.free_tier);
    (exact_model_miss, provider_miss, tier_miss, free_miss)
}

/// Selects the best matching model from `catalog`, falling back automatically when
/// preferred models are listed in `request.exhausted_models`.
pub fn route_model(
    catalog: &ModelCatalog,
    request: &RouteRequest,
) -> Result<RouteDecision, RouteError> {
    let mut eligible: Vec<&ModelEntry> = catalog
        .models()
        .iter()
        .filter(|entry| matches_constraints(entry, request))
        .collect();

    if eligible.is_empty() {
        return Err(RouteError::NoMatchingModel);
    }

    eligible.sort_by_key(|entry| (candidate_rank(entry, request), entry.cost_tier));

    let mut skipped_models = Vec::new();

    for (idx, candidate) in eligible.iter().enumerate() {
        if is_exhausted(candidate, request) {
            skipped_models.push(candidate.id.clone());
            if !request.allow_fallback {
                return Err(RouteError::AllModelsExhausted { skipped_models });
            }
            continue;
        }

        let fell_back = !skipped_models.is_empty()
            || request
                .preferred_model_id
                .as_deref()
                .is_some_and(|pref| pref != candidate.id && idx > 0);

        let reason = if fell_back {
            format!(
                "fell back to {} after quota exhaustion on {}",
                candidate.id,
                skipped_models.join(", ")
            )
        } else {
            format!("selected {}", candidate.id)
        };

        return Ok(RouteDecision {
            selected: (*candidate).clone(),
            fell_back,
            skipped_models,
            reason,
        });
    }

    Err(RouteError::AllModelsExhausted { skipped_models })
}

/// Detected host hardware capabilities used to check local video model fit (LM Studio-style).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub os: String,
    pub arch: String,
    pub cpu_cores: usize,
    pub ram_gb: u32,
    pub vram_gb: u32,
}

impl HardwareProfile {
    /// Builds a profile for the current machine using standard OS/CPU info and user-supplied RAM/VRAM.
    #[must_use]
    pub fn detect(ram_gb: u32, vram_gb: u32) -> Self {
        let cpu_cores = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(1);
        Self {
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            cpu_cores,
            ram_gb,
            vram_gb,
        }
    }
}

/// Fit assessment indicating whether a local/Hugging Face video generation model can run here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelFit {
    CanRun,
    TightFit,
    NeedsStudioHardware,
}

impl ModelFit {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CanRun => "Can Run",
            Self::TightFit => "Tight Fit",
            Self::NeedsStudioHardware => "Studio / Server PC",
        }
    }
}

/// Video-generation-only model descriptor supporting local LM Studio servers and Hugging Face direct links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoModelEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub params_label: &'static str,
    pub min_ram_gb: u32,
    pub min_vram_gb: u32,
    pub hf_url: &'static str,
    pub local_compatible: bool,
    pub supports_multimodal: bool,
}

/// Built-in offline catalog of video generation models only (open-weights Hugging Face + local runners).
pub const VIDEO_MODEL_CATALOG: &[VideoModelEntry] = &[
    VideoModelEntry {
        id: "hf/lightricks/ltx-video",
        name: "LTX-Video 2B",
        params_label: "2B",
        min_ram_gb: 16,
        min_vram_gb: 8,
        hf_url: "https://huggingface.co/Lightricks/LTX-Video",
        local_compatible: true,
        supports_multimodal: true,
    },
    VideoModelEntry {
        id: "hf/wan-ai/wan2.1-t2v-1.3b",
        name: "Wan 2.1 (1.3B)",
        params_label: "1.3B",
        min_ram_gb: 12,
        min_vram_gb: 6,
        hf_url: "https://huggingface.co/Wan-AI/Wan2.1-T2V-1.3B",
        local_compatible: true,
        supports_multimodal: false,
    },
    VideoModelEntry {
        id: "hf/wan-ai/wan2.1-t2v-14b",
        name: "Wan 2.1 (14B)",
        params_label: "14B",
        min_ram_gb: 48,
        min_vram_gb: 24,
        hf_url: "https://huggingface.co/Wan-AI/Wan2.1-T2V-14B",
        local_compatible: true,
        supports_multimodal: true,
    },
    VideoModelEntry {
        id: "hf/tencent/hunyuan-video",
        name: "HunyuanVideo",
        params_label: "13B",
        min_ram_gb: 64,
        min_vram_gb: 24,
        hf_url: "https://huggingface.co/tencent/HunyuanVideo",
        local_compatible: true,
        supports_multimodal: true,
    },
    VideoModelEntry {
        id: "hf/mochi-1-preview",
        name: "Mochi 1 Preview",
        params_label: "10B",
        min_ram_gb: 64,
        min_vram_gb: 40,
        hf_url: "https://huggingface.co/genmo/mochi-1-preview",
        local_compatible: false,
        supports_multimodal: false,
    },
];

/// Evaluates whether a video generation model fits on `hw` (LM Studio-style capability check).
#[must_use]
pub const fn check_video_model_fit(model: &VideoModelEntry, hw: &HardwareProfile) -> ModelFit {
    if hw.vram_gb >= model.min_vram_gb && hw.ram_gb >= model.min_ram_gb {
        ModelFit::CanRun
    } else if hw.ram_gb >= model.min_ram_gb && hw.vram_gb.saturating_add(4) >= model.min_vram_gb {
        ModelFit::TightFit
    } else {
        ModelFit::NeedsStudioHardware
    }
}
