#![cfg(feature = "llm-api")]
//! Backend Initialization Tests
//!
//! Tests that ensure backends can be created and initialized correctly.

use product_os_models::{
    backends::{max::Max, ollama::Ollama, sglang::SGLang, vllm::VLlm},
    model::ModelDefinition,
    parameters::Parameters,
};

fn create_test_model_definition() -> ModelDefinition {
    ModelDefinition {
        name: "test-model".to_string(),
        base_repo: Some("base/repo".to_string()),
        model_repo: "model/repo".to_string(),
        revision: Some("v1.0".to_string()),
        gg_filename: "model.gguf".to_string(),
        kind: "llama".to_string(),
        external_model_name: "llama3:8b".to_string(),
    }
}

#[test]
fn test_ollama_backend_creation() {
    let definition = create_test_model_definition();
    let params = Parameters::new(definition);

    let ollama = Ollama::new(params);

    assert_eq!(ollama.get_parameters().model_definition.name, "test-model");
    assert_eq!(
        ollama.get_parameters().model_definition.external_model_name,
        "llama3:8b"
    );
}

#[test]
fn test_ollama_with_custom_url() {
    let definition = create_test_model_definition();
    let mut params = Parameters::new(definition);
    params.root_url = Some("http://custom:11434".to_string());

    let ollama = Ollama::new(params);

    assert_eq!(
        ollama.get_parameters().root_url,
        Some("http://custom:11434".to_string())
    );
}

#[test]
fn test_ollama_request_structure() {
    let definition = create_test_model_definition();
    let params = Parameters::new(definition);
    let ollama = Ollama::new(params);

    let (_, body) = ollama.new_request();

    // Verify request body has required fields
    assert!(body.contains_key("model"));
    assert!(body.contains_key("stream"));
    assert!(body.contains_key("raw"));
}

#[test]
fn test_vllm_backend_creation() {
    let definition = create_test_model_definition();
    let params = Parameters::new(definition);

    let vllm = VLlm::new(params);

    assert_eq!(vllm.get_parameters().model_definition.name, "test-model");
}

#[test]
fn test_vllm_with_custom_endpoint() {
    let definition = create_test_model_definition();
    let mut params = Parameters::new(definition);
    params.api_endpoint = Some("/v1/chat/completions".to_string());

    let vllm = VLlm::new(params);

    assert_eq!(
        vllm.get_parameters().api_endpoint,
        Some("/v1/chat/completions".to_string())
    );
}

#[test]
fn test_vllm_request_structure() {
    let definition = create_test_model_definition();
    let params = Parameters::new(definition);
    let vllm = VLlm::new(params);

    let (_, body) = vllm.new_request();

    // Verify request body has required fields
    assert!(body.contains_key("model"));
    assert!(body.contains_key("stream"));
}

#[test]
fn test_vllm_model_name_priority() {
    let definition = create_test_model_definition();
    let mut params = Parameters::new(definition);
    params.api_model_name = Some("override-model".to_string());

    let vllm = VLlm::new(params);
    let (_, body) = vllm.new_request();

    // api_model_name should take precedence
    assert_eq!(
        body.get("model").unwrap().as_str().unwrap(),
        "override-model"
    );
}

#[test]
fn test_sglang_backend_creation() {
    let definition = create_test_model_definition();
    let params = Parameters::new(definition);

    let sglang = SGLang::new(params);

    assert_eq!(sglang.get_parameters().model_definition.name, "test-model");
}

#[test]
fn test_sglang_with_custom_url() {
    let definition = create_test_model_definition();
    let mut params = Parameters::new(definition);
    params.root_url = Some("http://localhost:30000".to_string());

    let sglang = SGLang::new(params);

    assert_eq!(
        sglang.get_parameters().root_url,
        Some("http://localhost:30000".to_string())
    );
}

#[test]
fn test_sglang_request_structure() {
    let definition = create_test_model_definition();
    let params = Parameters::new(definition);
    let sglang = SGLang::new(params);

    let (_, body) = sglang.new_request();

    // Verify request body has required fields
    assert!(body.contains_key("model"));
    assert!(body.contains_key("stream"));
}

#[test]
fn test_max_backend_creation() {
    let definition = create_test_model_definition();
    let params = Parameters::new(definition);

    let max = Max::new(params);

    assert_eq!(max.get_parameters().model_definition.name, "test-model");
}

#[test]
fn test_max_with_custom_url() {
    let definition = create_test_model_definition();
    let mut params = Parameters::new(definition);
    params.root_url = Some("http://localhost:8080".to_string());

    let max = Max::new(params);

    assert_eq!(
        max.get_parameters().root_url,
        Some("http://localhost:8080".to_string())
    );
}

#[test]
fn test_max_request_structure() {
    let definition = create_test_model_definition();
    let params = Parameters::new(definition);
    let max = Max::new(params);

    let (_, body) = max.new_request();

    // Verify request body has required fields
    assert!(body.contains_key("model"));
    assert!(body.contains_key("stream"));
}

#[test]
fn test_all_backends_preserve_parameters() {
    let definition = create_test_model_definition();
    let mut params = Parameters::new(definition);
    params.temperature = 0.9;
    params.stream_response = false;

    // Test Ollama
    let ollama = Ollama::new(params.clone());
    assert_eq!(ollama.get_parameters().temperature, 0.9);
    assert!(!ollama.get_parameters().stream_response);

    // Test VLlm
    let vllm = VLlm::new(params.clone());
    assert_eq!(vllm.get_parameters().temperature, 0.9);

    // Test SGLang
    let sglang = SGLang::new(params.clone());
    assert_eq!(sglang.get_parameters().temperature, 0.9);

    // Test Max
    let max = Max::new(params.clone());
    assert_eq!(max.get_parameters().temperature, 0.9);
}
