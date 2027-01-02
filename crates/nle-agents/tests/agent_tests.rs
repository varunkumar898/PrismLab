use std::collections::BTreeMap;
use std::error::Error;

use nle_agents::{
    AgentMode, AgentRole, AgentRunRecord, AgentSpec, AgentState, BranchSafetyError, CostTier,
    MockVideoModel, ModelCatalog, ProviderId, QualityTier, RouteError, RouteRequest,
    VideoEditRequest, VideoModel, VideoObjectRef, enforce_branch_safety, is_local_endpoint,
    route_model,
};

#[test]
fn agent_cannot_touch_main_without_explicit_approval() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        enforce_branch_safety("Main", false),
        Err(BranchSafetyError::MainBranchProtected {
            branch: "Main".to_owned()
        })
    );
    assert_eq!(
        enforce_branch_safety(" main ", false),
        Err(BranchSafetyError::MainBranchProtected {
            branch: "main".to_owned()
        })
    );

    enforce_branch_safety("Main", true)?;
    enforce_branch_safety("feat/agent-cuts", false)?;

    let model = MockVideoModel::default();
    let original = VideoObjectRef::root("obj-001", "Main", "Master Cut");
    let request = VideoEditRequest {
        operation: "trim_silence".to_owned(),
        target_branch: "Main".to_owned(),
        new_id: "obj-002".to_owned(),
        label: "Trimmed Cut".to_owned(),
        params: BTreeMap::new(),
    };

    assert!(model.apply_edit(&original, &request, false).is_err());
    Ok(())
}

#[test]
fn quota_exhaustion_falls_back_to_next_model_cleanly() -> Result<(), Box<dyn Error>> {
    let catalog = ModelCatalog::offline_default();

    let first_choice = route_model(
        &catalog,
        &RouteRequest {
            preferred_provider: Some(ProviderId::OpenAi),
            preferred_tier: Some(QualityTier::Fast),
            max_cost_tier: CostTier::Low,
            allow_fallback: true,
            ..RouteRequest::default()
        },
    )?;
    assert!(!first_choice.fell_back);
    assert_eq!(first_choice.selected.provider, ProviderId::OpenAi);

    let fallback = route_model(
        &catalog,
        &RouteRequest {
            preferred_provider: Some(ProviderId::OpenAi),
            preferred_tier: Some(QualityTier::Fast),
            max_cost_tier: CostTier::Low,
            allow_fallback: true,
            exhausted_models: vec![first_choice.selected.id.clone()],
            ..RouteRequest::default()
        },
    )?;
    assert!(fallback.fell_back);
    assert_ne!(fallback.selected.id, first_choice.selected.id);
    assert_eq!(fallback.skipped_models, vec![first_choice.selected.id]);

    let all_exhausted: Vec<String> = catalog
        .models()
        .iter()
        .map(|entry| entry.id.clone())
        .collect();
    let err = route_model(
        &catalog,
        &RouteRequest {
            exhausted_models: all_exhausted,
            ..RouteRequest::default()
        },
    );
    assert!(matches!(err, Err(RouteError::AllModelsExhausted { .. })));

    Ok(())
}

#[test]
fn mock_video_model_returns_new_ref_and_leaves_original_untouched() -> Result<(), Box<dyn Error>> {
    let model = MockVideoModel::new("mock-inpaint-v1");
    let mut original = VideoObjectRef::root("clip-orig", "Main", "Original Interview");
    original.metadata.insert("fps".to_owned(), "24".to_owned());
    let snapshot = original.clone();

    let mut params = BTreeMap::new();
    params.insert("style".to_owned(), "clean_cut".to_owned());
    let request = VideoEditRequest {
        operation: "remove_filler_words".to_owned(),
        target_branch: "agent/cutter-pass-1".to_owned(),
        new_id: "clip-derived-1".to_owned(),
        label: "Interview (Tight Cut)".to_owned(),
        params,
    };

    let derived = model.apply_edit(&original, &request, false)?;

    // Original must be completely untouched.
    assert_eq!(original, snapshot);

    // Derived must be a distinct new reference linked back to original.
    assert_ne!(derived.id, original.id);
    assert_eq!(derived.source_id, original.source_id);
    assert_eq!(derived.derived_from.as_deref(), Some("clip-orig"));
    assert_eq!(derived.branch, "agent/cutter-pass-1");
    assert_eq!(derived.metadata.get("fps").map(String::as_str), Some("24"));
    assert_eq!(
        derived.metadata.get("model").map(String::as_str),
        Some("mock-inpaint-v1")
    );
    assert_eq!(
        derived.metadata.get("operation").map(String::as_str),
        Some("remove_filler_words")
    );
    Ok(())
}

#[test]
fn serialized_run_records_contain_zero_api_keys() -> Result<(), Box<dyn Error>> {
    let spec = AgentSpec::captioner();
    let record = AgentRunRecord::new(
        "run-42",
        &spec,
        AgentState::Done,
        "agent/captions",
        ProviderId::OpenAi,
        "openai/gpt-4.1-mini",
        3,
        0.04,
        11,
        "completed run using sk-proj-supersecret12345 and AIzaSySecretKey999 api_key=abc123",
        vec!["caption-track-1".to_owned()],
    );

    let json = serde_json::to_string(&record)?;
    assert!(!json.contains("api_key"));
    assert!(!json.contains("apiKey"));
    assert!(!json.contains("sk-proj-supersecret12345"));
    assert!(!json.contains("AIzaSySecretKey999"));
    assert!(!json.contains("api_key=abc123"));
    assert!(json.contains("[REDACTED]"));

    let roundtrip: AgentRunRecord = serde_json::from_str(&json)?;
    assert_eq!(roundtrip, record);
    Ok(())
}

#[test]
fn catalog_covers_all_providers_local_detection_and_default_specs() -> Result<(), Box<dyn Error>> {
    let catalog = ModelCatalog::offline_default();
    let providers = catalog.providers();
    for expected in ProviderId::ALL {
        assert!(
            providers.contains(&expected),
            "missing provider in offline catalog: {expected}"
        );
    }

    assert!(is_local_endpoint("http://localhost:11434/v1"));
    assert!(is_local_endpoint("http://127.0.0.1:1234/v1"));
    assert!(is_local_endpoint("http://[::1]:8080/v1"));
    assert!(is_local_endpoint("http://workstation.local:8000/v1"));
    assert!(!is_local_endpoint("https://api.openai.com/v1"));
    assert!(!is_local_endpoint("https://openrouter.ai/api/v1"));

    let cutter = AgentSpec::cutter();
    let captioner = AgentSpec::captioner();
    let colorist = AgentSpec::colorist();

    assert_eq!(cutter.role, AgentRole::Cutter);
    assert_eq!(cutter.mode, AgentMode::Plan);
    assert_eq!(captioner.role, AgentRole::Captioner);
    assert_eq!(captioner.mode, AgentMode::Build);
    assert_eq!(colorist.role, AgentRole::Colorist);
    assert_eq!(colorist.mode, AgentMode::Review);

    assert!(cutter.budget.is_within_budget(1, 0.01, 5));
    Ok(())
}
