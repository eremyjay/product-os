#![cfg(feature = "llm-core")]

//! Model Definitions Tests
//!
//! Tests for PredefinedModels and custom ModelDefinition usage.

#[cfg(feature = "local-inference")]
use product_os_models::predefined_models::PredefinedModels;

use product_os_models::{
    model::ModelDefinition, parameters::Parameters,
};

#[cfg(feature = "local-inference")]
#[test]
fn test_all_predefined_models_have_complete_definitions() {
    let models = vec![
        PredefinedModels::Qwen7BCoder,
        PredefinedModels::QwenDeepSeek,
        PredefinedModels::Phi_3,
        PredefinedModels::Llama_3_1,
        PredefinedModels::Llama_Deepseek,
        PredefinedModels::Deepseek_r1,
    ];

    for model in models {
        let def = model.get_model_definition();

        // All models must have a name
        assert!(!def.name.is_empty(), "Model {:?} has empty name", model);

        // All models must have a kind
        assert!(!def.kind.is_empty(), "Model {:?} has empty kind", model);

        // All models must have an external_model_name
        assert!(
            !def.external_model_name.is_empty(),
            "Model {:?} has empty external_model_name",
            model
        );
    }
}

#[cfg(feature = "local-inference")]
#[test]
fn test_predefined_model_definitions_are_unique() {
    let models = vec![
        PredefinedModels::Qwen7BCoder,
        PredefinedModels::QwenDeepSeek,
        PredefinedModels::Phi_3,
        PredefinedModels::Llama_3_1,
        PredefinedModels::Llama_Deepseek,
        PredefinedModels::Deepseek_r1,
    ];

    let mut names = std::collections::HashSet::new();
    for model in models {
        let def = model.get_model_definition();
        assert!(
            names.insert(def.name.clone()),
            "Duplicate model name: {}",
            def.name
        );
    }
}

#[cfg(feature = "local-inference")]
#[test]
fn test_qwen_7b_coder_definition() {
    let def = PredefinedModels::Qwen7BCoder.get_model_definition();

    assert_eq!(def.name, "qwen-7b-coder");
    assert_eq!(def.kind, "qwen");
    assert!(def.base_repo.is_some());
    assert!(!def.model_repo.is_empty());
    assert!(!def.gg_filename.is_empty());
}

#[cfg(feature = "local-inference")]
#[test]
fn test_phi3_definition() {
    let def = PredefinedModels::Phi_3.get_model_definition();

    assert_eq!(def.name, "phi-3");
    assert_eq!(def.kind, "phi3");
    assert!(def.base_repo.is_some());
    assert_eq!(
        def.tokenizer_hf_repo_name(),
        "microsoft/Phi-3-mini-4k-instruct"
    );
}

#[cfg(feature = "local-inference")]
#[test]
fn test_llama_3_1_definition() {
    let def = PredefinedModels::Llama_3_1.get_model_definition();

    assert_eq!(def.name, "llama-3.1");
    assert_eq!(def.external_model_name, "llama3.1:8b");
}

#[cfg(feature = "local-inference")]
#[test]
fn test_deepseek_r1_definition() {
    let def = PredefinedModels::Deepseek_r1.get_model_definition();

    assert_eq!(def.name, "deepseek-r1");
    assert_eq!(def.kind, "r1");
    assert_eq!(def.external_model_name, "deepseek-r1");
}

#[test]
fn test_model_definition_methods_consistency() {
    let def = ModelDefinition {
        name: "test".to_string(),
        base_repo: Some("base/repo".to_string()),
        model_repo: "model/repo".to_string(),
        revision: Some("v1.0".to_string()),
        gg_filename: "model.gguf".to_string(),
        kind: "test".to_string(),
        external_model_name: "external".to_string(),
    };

    // Test that methods return consistent values
    assert_eq!(def.name(), "test");
    assert_eq!(def.tokenizer_hf_repo_name(), "base/repo");
    assert_eq!(def.model_hf_repo_name(), "model/repo");
    assert_eq!(def.model_hf_revision(), "v1.0");
    assert_eq!(def.model_gg_name(), "model.gguf");
}

#[test]
fn test_model_definition_without_base_repo() {
    let def = ModelDefinition {
        name: "test".to_string(),
        base_repo: None,
        model_repo: "model/repo".to_string(),
        revision: None,
        gg_filename: "model.gguf".to_string(),
        kind: "test".to_string(),
        external_model_name: "external".to_string(),
    };

    // tokenizer_hf_repo_name should fall back to model_repo
    assert_eq!(def.tokenizer_hf_repo_name(), "model/repo");

    // model_hf_revision should default to "main"
    assert_eq!(def.model_hf_revision(), "main");
}

#[cfg(feature = "local-inference")]
#[test]
fn test_parameters_with_model_definition() {
    let def = PredefinedModels::Qwen7BCoder.get_model_definition();
    let params = Parameters::new(def.clone());

    assert_eq!(params.model_definition.name, def.name);
    assert_eq!(params.model_definition.model_repo, def.model_repo);
}

#[cfg(feature = "local-inference")]
#[test]
fn test_parameters_can_override_model_definition() {
    let def1 = PredefinedModels::Qwen7BCoder.get_model_definition();
    let mut params = Parameters::new(def1);

    let def2 = PredefinedModels::Phi_3.get_model_definition();
    params.model_definition = def2.clone();

    assert_eq!(params.model_definition.name, def2.name);
}

#[test]
fn test_custom_model_definition_creation() {
    let custom_def = ModelDefinition {
        name: "custom-model".to_string(),
        base_repo: Some("custom/base".to_string()),
        model_repo: "custom/repo".to_string(),
        revision: Some("custom-v1".to_string()),
        gg_filename: "custom.gguf".to_string(),
        kind: "custom-kind".to_string(),
        external_model_name: "custom-external".to_string(),
    };

    let params = Parameters::new(custom_def.clone());

    assert_eq!(params.model_definition.name, "custom-model");
    assert_eq!(params.model_definition.kind, "custom-kind");
}

#[test]
fn test_model_definition_clone() {
    let def1 = ModelDefinition {
        name: "test".to_string(),
        base_repo: Some("base".to_string()),
        model_repo: "repo".to_string(),
        revision: Some("v1".to_string()),
        gg_filename: "model.gguf".to_string(),
        kind: "kind".to_string(),
        external_model_name: "external".to_string(),
    };

    let def2 = def1.clone();

    assert_eq!(def1.name, def2.name);
    assert_eq!(def1.base_repo, def2.base_repo);
    assert_eq!(def1.model_repo, def2.model_repo);
}

#[test]
fn test_model_definition_equality() {
    let def1 = ModelDefinition::default();
    let def2 = ModelDefinition::default();

    assert_eq!(def1, def2);
}
