#![cfg(feature = "llm-core")]

//! API Surface Compatibility Tests
//!
//! These tests ensure that the public API remains stable and compatible.
//! They protect against accidental breaking changes to the external interface.

#[cfg(feature = "local-inference")]
use product_os_models::predefined_models::PredefinedModels;

use product_os_models::{
    model::{ModelDefinition, ModelFormat, ModelLocation},
    model_response::ModelResponse,
    parameters::Parameters,
};

/// Test that ModelDefinition can be created and its methods work
#[test]
fn test_model_definition_api() {
    let def = ModelDefinition {
        name: "test-model".to_string(),
        base_repo: Some("base/repo".to_string()),
        model_repo: "model/repo".to_string(),
        revision: Some("v1.0".to_string()),
        gg_filename: "model.gguf".to_string(),
        kind: "test".to_string(),
        external_model_name: "test-external".to_string(),
    };

    // Test public methods
    assert_eq!(def.name(), "test-model");
    assert_eq!(def.tokenizer_hf_repo_name(), "base/repo");
    assert_eq!(def.model_hf_repo_name(), "model/repo");
    assert_eq!(def.model_hf_revision(), "v1.0");
    assert_eq!(def.model_gg_name(), "model.gguf");
}

/// Test that ModelDefinition default values work
#[test]
fn test_model_definition_default() {
    let def = ModelDefinition::default();
    assert_eq!(def.name(), "");
    assert_eq!(def.model_hf_revision(), "main"); // Should default to "main"
}

/// Test ModelLocation enum variants
#[test]
fn test_model_location_variants() {
    let local = ModelLocation::Local;
    let remote = ModelLocation::Remote;

    assert_ne!(local, remote);
    assert_eq!(local, ModelLocation::Local);
}

/// Test ModelFormat enum variants
#[test]
fn test_model_format_variants() {
    let formats = [
        ModelFormat::GGUF,
        ModelFormat::GGML,
        ModelFormat::SafeTensors,
        ModelFormat::Burn,
        ModelFormat::Ollama,
        ModelFormat::VLlm,
        ModelFormat::SGLang,
        ModelFormat::Max,
    ];

    // Ensure all variants are unique
    for (i, format1) in formats.iter().enumerate() {
        for (j, format2) in formats.iter().enumerate() {
            if i == j {
                assert_eq!(format1, format2);
            } else {
                assert_ne!(format1, format2);
            }
        }
    }
}

/// Test Parameters can be created with new()
#[test]
fn test_parameters_new() {
    let def = ModelDefinition::default();
    let params = Parameters::new(def);

    // Verify default values are set
    assert_eq!(params.temperature, 0.8);
    assert_eq!(params.seed, 299792458);
    assert_eq!(params.sample_len, 124768);
}

/// Test Parameters default values
#[test]
fn test_parameters_default() {
    let params = Parameters::default();

    assert_eq!(params.model_location, ModelLocation::Local);
    assert_eq!(params.model_format, ModelFormat::GGUF);
    assert!(params.stream_response);
    assert!(!params.cpu);
}

/// Test Parameters can be customized
#[test]
fn test_parameters_customization() {
    let def = ModelDefinition::default();
    let mut params = Parameters::new(def);

    params.temperature = 0.5;
    params.top_p = Some(0.9);
    params.stream_response = false;

    assert_eq!(params.temperature, 0.5);
    assert_eq!(params.top_p, Some(0.9));
    assert!(!params.stream_response);
}

/// Test ModelResponse::from_string
#[test]
fn test_model_response_from_string() {
    let prompt = "Test prompt".to_string();
    let response = "Test response".to_string();

    let pr = ModelResponse::from_string(prompt.clone(), response.clone());

    assert_eq!(pr.get_response(), Some("Test response"));
}

/// Test ModelResponse with empty strings
#[test]
fn test_model_response_empty() {
    let pr = ModelResponse::from_string(String::new(), String::new());
    assert_eq!(pr.get_response(), Some(""));
}

/// Test PredefinedModels enum variants exist
#[cfg(feature = "local-inference")]
#[test]
fn test_predefined_models_variants() {
    let models = vec![
        PredefinedModels::Qwen7BCoder,
        PredefinedModels::QwenDeepSeek,
        PredefinedModels::Phi_3,
        PredefinedModels::Llama_3_1,
        PredefinedModels::Llama_Deepseek,
        PredefinedModels::Deepseek_r1,
    ];

    // Each model should return a valid definition
    for model in models {
        let def = model.get_model_definition();
        assert!(!def.name.is_empty());
    }
}

/// Test that PredefinedModels::get_model_definition returns consistent data
#[cfg(feature = "local-inference")]
#[test]
fn test_predefined_models_consistency() {
    let model = PredefinedModels::Qwen7BCoder;
    let def1 = model.get_model_definition();
    let def2 = model.get_model_definition();

    assert_eq!(def1.name, def2.name);
    assert_eq!(def1.model_repo, def2.model_repo);
}

/// Test trait bounds and Send + Sync for Model trait
#[cfg(feature = "llm")]
#[test]
fn test_model_trait_bounds() {
    use product_os_models::llm::model::Model;
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Box<dyn Model>>();
}

/// Test that ModelDefinition is serializable
#[test]
fn test_model_definition_serialization() {
    let def = ModelDefinition {
        name: "test".to_string(),
        base_repo: None,
        model_repo: "repo".to_string(),
        revision: None,
        gg_filename: "file.gguf".to_string(),
        kind: "kind".to_string(),
        external_model_name: "external".to_string(),
    };

    let json = serde_json::to_string(&def).expect("Should serialize");
    let deserialized: ModelDefinition = serde_json::from_str(&json).expect("Should deserialize");

    assert_eq!(def.name, deserialized.name);
    assert_eq!(def.model_repo, deserialized.model_repo);
}

/// Test that Parameters is serializable
#[test]
fn test_parameters_serialization() {
    let params = Parameters::default();

    let json = serde_json::to_string(&params).expect("Should serialize");
    let deserialized: Parameters = serde_json::from_str(&json).expect("Should deserialize");

    assert_eq!(params.temperature, deserialized.temperature);
    assert_eq!(params.seed, deserialized.seed);
}

/// Test that ModelLocation is serializable
#[test]
fn test_model_location_serialization() {
    let local = ModelLocation::Local;
    let json = serde_json::to_string(&local).expect("Should serialize");
    let deserialized: ModelLocation = serde_json::from_str(&json).expect("Should deserialize");
    assert_eq!(local, deserialized);
}

/// Test that ModelFormat is serializable
#[test]
fn test_model_format_serialization() {
    let format = ModelFormat::GGUF;
    let json = serde_json::to_string(&format).expect("Should serialize");
    let deserialized: ModelFormat = serde_json::from_str(&json).expect("Should deserialize");
    assert_eq!(format, deserialized);
}

/// Test that PredefinedModels is serializable
#[cfg(feature = "local-inference")]
#[test]
fn test_predefined_models_serialization() {
    let model = PredefinedModels::Phi_3;
    let json = serde_json::to_string(&model).expect("Should serialize");
    let deserialized: PredefinedModels = serde_json::from_str(&json).expect("Should deserialize");
    assert_eq!(model, deserialized);
}
