use twitty_ai::engine::catalog::{
    parse_agy_models, parse_anthropic_models, parse_gemini_models, parse_ollama_tags,
    parse_openai_models, parse_opencode_models, DiscoveredModel, DiscoverySource,
    ModelCatalogCache, ModelCatalogResult,
};

#[test]
fn parses_live_agy_models_output() {
    let raw = "\
Fetching available models...
gemini-4-neon-high\tGemini 4 Neon (High)
claude-opus-5-5-high\tClaude Opus 5.5 (High)
gemini-pro-orchestrator-neon\tOrchestrator (Neon)
gemini-4-neon-high\tDuplicate Should Be Ignored
";
    let models = parse_agy_models(raw);
    assert_eq!(models.len(), 3);
    assert_eq!(models[0].id, "gemini-4-neon-high");
    assert_eq!(models[0].label, "Gemini 4 Neon (High)");
    assert_eq!(models[0].group.as_deref(), Some("Gemini"));
    assert_eq!(models[1].id, "claude-opus-5-5-high");
    assert_eq!(models[1].group.as_deref(), Some("Claude"));
    assert_eq!(models[2].group.as_deref(), Some("Orchestrator"));
}

#[test]
fn parses_opencode_models_output_with_ansi() {
    let raw = "\
\x1b[36mopencode/deepseek-v4.1-flash-free\x1b[0m
opencode/big-pickle
anthropic/claude-sonnet-5-5
";
    let models = parse_opencode_models(raw);
    assert_eq!(models.len(), 3);
    assert_eq!(models[0].id, "opencode/deepseek-v4.1-flash-free");
    assert_eq!(models[0].label, "deepseek-v4.1-flash-free");
    assert_eq!(models[0].group.as_deref(), Some("opencode"));
    assert_eq!(models[2].group.as_deref(), Some("anthropic"));
}

#[test]
fn parses_ollama_tags_json() {
    let body = r#"{
        "models": [
            {"name": "qwen3:14b", "details": {"parameter_size": "14.8B"}},
            {"name": "llama3.3:latest"}
        ]
    }"#;
    let models = parse_ollama_tags(body);
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "qwen3:14b");
    assert_eq!(models[0].label, "qwen3:14b (14.8B)");
    assert_eq!(models[1].label, "llama3.3:latest");
}

#[test]
fn parses_openai_models_and_filters_non_chat() {
    let body = r#"{
        "data": [
            {"id": "text-embedding-3-large", "created": 100, "owned_by": "openai"},
            {"id": "whisper-1", "created": 100, "owned_by": "openai"},
            {"id": "gpt-5-mini", "created": 300, "owned_by": "openai"},
            {"id": "gpt-4.1", "created": 200, "owned_by": "openai"}
        ]
    }"#;
    let models = parse_openai_models(body);
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "gpt-5-mini");
    assert_eq!(models[1].id, "gpt-4.1");
}

#[test]
fn parses_anthropic_and_gemini_models() {
    let anthropic = r#"{
        "data": [
            {"id": "claude-sonnet-5-5", "display_name": "Claude Sonnet 5.5"}
        ]
    }"#;
    let a = parse_anthropic_models(anthropic);
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].label, "Claude Sonnet 5.5");

    let gemini = r#"{
        "models": [
            {
                "name": "models/gemini-2.5-pro",
                "displayName": "Gemini 2.5 Pro",
                "supportedGenerationMethods": ["generateContent", "countTokens"]
            },
            {
                "name": "models/text-embedding-004",
                "displayName": "Embedding",
                "supportedGenerationMethods": ["embedContent"]
            }
        ]
    }"#;
    let g = parse_gemini_models(gemini);
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].id, "gemini-2.5-pro");
    assert_eq!(g[0].label, "Gemini 2.5 Pro");
}

#[test]
fn disk_cache_roundtrip_and_ttl() {
    let dir = std::env::temp_dir().join(format!("twitty-cat-test-{}", std::process::id()));
    let path = dir.join("models_cache.json");
    let mut cache = ModelCatalogCache::default();
    cache.upsert(ModelCatalogResult {
        provider_key: "cli:agy".into(),
        models: vec![DiscoveredModel {
            id: "gemini-4-neon-high".into(),
            label: "Gemini 4 Neon (High)".into(),
            group: Some("Gemini".into()),
        }],
        source: DiscoverySource::LiveCli("agy".into()),
        error: None,
        fetched_at: 1000,
    });
    cache.save_to(&path).expect("save cache");
    let loaded = ModelCatalogCache::load_from(&path);
    let entry = loaded.get("cli:agy").expect("entry");
    assert!(entry.is_fresh(1200));
    assert!(!entry.is_fresh(3000));
    let _ = std::fs::remove_dir_all(dir);
}
