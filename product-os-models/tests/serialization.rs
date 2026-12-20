#![cfg(feature = "llm-core")]

//! Serialization Round-Trip Tests
//!
//! Ensures all public types can be serialized and deserialized correctly.

#[cfg(feature = "local-inference")]
use product_os_models::predefined_models::PredefinedModels;

use product_os_models::{
    model::{ModelDefinition, ModelFormat, ModelLocation},
    parameters::Parameters,
};

#[test]
fn test_model_definition_json_roundtrip() {
    let original = ModelDefinition {
        name: "test-model".to_string(),
        base_repo: Some("base/repo".to_string()),
        model_repo: "model/repo".to_string(),
        revision: Some("v1.0".to_string()),
        gg_filename: "model.gguf".to_string(),
        kind: "llama".to_string(),
        external_model_name: "llama3".to_string(),
    };

    let json = serde_json::to_string(&original).unwrap();
    let deserialized: ModelDefinition = serde_json::from_str(&json).unwrap();

    assert_eq!(original.name, deserialized.name);
    assert_eq!(original.base_repo, deserialized.base_repo);
    assert_eq!(original.model_repo, deserialized.model_repo);
    assert_eq!(original.revision, deserialized.revision);
    assert_eq!(original.gg_filename, deserialized.gg_filename);
    assert_eq!(original.kind, deserialized.kind);
    assert_eq!(
        original.external_model_name,
        deserialized.external_model_name
    );
}

#[test]
fn test_model_definition_with_none_values() {
    let original = ModelDefinition {
        name: "minimal".to_string(),
        base_repo: None,
        model_repo: "repo".to_string(),
        revision: None,
        gg_filename: "file.gguf".to_string(),
        kind: "generic".to_string(),
        external_model_name: "model".to_string(),
    };

    let json = serde_json::to_string(&original).unwrap();
    let deserialized: ModelDefinition = serde_json::from_str(&json).unwrap();

    assert_eq!(original, deserialized);
}

#[test]
fn test_parameters_json_roundtrip() {
    let original = Parameters {
        temperature: 0.7,
        top_p: Some(0.95),
        sample_len: 2048,
        stream_response: false,
        ..Default::default()
    };

    let json = serde_json::to_string(&original).unwrap();
    let deserialized: Parameters = serde_json::from_str(&json).unwrap();

    assert_eq!(original.temperature, deserialized.temperature);
    assert_eq!(original.top_p, deserialized.top_p);
    assert_eq!(original.sample_len, deserialized.sample_len);
    assert_eq!(original.stream_response, deserialized.stream_response);
}

#[test]
fn test_model_location_all_variants() {
    let variants = vec![ModelLocation::Local, ModelLocation::Remote];

    for variant in variants {
        let json = serde_json::to_string(&variant).unwrap();
        let deserialized: ModelLocation = serde_json::from_str(&json).unwrap();
        assert_eq!(variant, deserialized);
    }
}

#[test]
fn test_model_format_all_variants() {
    let variants = vec![
        ModelFormat::GGUF,
        ModelFormat::GGML,
        ModelFormat::SafeTensors,
        ModelFormat::Burn,
        ModelFormat::Ollama,
        ModelFormat::VLlm,
        ModelFormat::SGLang,
        ModelFormat::Max,
    ];

    for variant in variants {
        let json = serde_json::to_string(&variant).unwrap();
        let deserialized: ModelFormat = serde_json::from_str(&json).unwrap();
        assert_eq!(variant, deserialized);
    }
}

#[cfg(feature = "local-inference")]
#[test]
fn test_predefined_models_all_variants() {
    let variants = vec![
        PredefinedModels::Qwen7BCoder,
        PredefinedModels::QwenDeepSeek,
        PredefinedModels::Phi_3,
        PredefinedModels::Llama_3_1,
        PredefinedModels::Llama_Deepseek,
        PredefinedModels::Deepseek_r1,
    ];

    for variant in variants {
        let json = serde_json::to_string(&variant).unwrap();
        let deserialized: PredefinedModels = serde_json::from_str(&json).unwrap();
        assert_eq!(variant, deserialized);
    }
}

#[test]
fn test_parameters_with_custom_values() {
    let def = ModelDefinition {
        name: "custom".to_string(),
        base_repo: Some("base".to_string()),
        model_repo: "repo".to_string(),
        revision: Some("main".to_string()),
        gg_filename: "model.gguf".to_string(),
        kind: "test".to_string(),
        external_model_name: "external".to_string(),
    };

    let mut original = Parameters::new(def);
    original.root_url = Some("http://localhost:8000".to_string());
    original.api_endpoint = Some("/v1/completions".to_string());
    original.api_model_name = Some("custom-model".to_string());

    let json = serde_json::to_string(&original).unwrap();
    let deserialized: Parameters = serde_json::from_str(&json).unwrap();

    assert_eq!(original.root_url, deserialized.root_url);
    assert_eq!(original.api_endpoint, deserialized.api_endpoint);
    assert_eq!(original.api_model_name, deserialized.api_model_name);
}

#[test]
fn test_parameters_default_values_preserved() {
    let params = Parameters::default();

    let json = serde_json::to_string(&params).unwrap();
    let deserialized: Parameters = serde_json::from_str(&json).unwrap();

    // Test that default values are preserved through serialization
    assert_eq!(params.temperature, deserialized.temperature);
    assert_eq!(params.seed, deserialized.seed);
    assert_eq!(params.sample_len, deserialized.sample_len);
    assert_eq!(params.repeat_penalty, deserialized.repeat_penalty);
    assert_eq!(params.repeat_last_n, deserialized.repeat_last_n);
}

#[test]
fn test_model_definition_default_serialization() {
    let def = ModelDefinition::default();

    let json = serde_json::to_string(&def).unwrap();
    let deserialized: ModelDefinition = serde_json::from_str(&json).unwrap();

    assert_eq!(def, deserialized);
}

// ---------------------------------------------------------------------------
// Deserialization error handling tests
// ---------------------------------------------------------------------------

#[test]
fn test_model_definition_deserialization_invalid_json() {
    let result: Result<ModelDefinition, _> = serde_json::from_str("not valid json");
    assert!(result.is_err());
}
#[test]
fn test_model_definition_deserialization_wrong_type() {
    let result: Result<ModelDefinition, _> = serde_json::from_str("42");
    assert!(result.is_err());
}
#[test]
fn test_parameters_deserialization_invalid_json() {
    let result: Result<Parameters, _> = serde_json::from_str("{invalid}");
    assert!(result.is_err());
}
