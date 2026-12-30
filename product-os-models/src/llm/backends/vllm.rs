use crate::llm::chat_http::chat_messages_to_http_json_values;
use crate::llm::execute_chat_extras::{
    apply_transport_headers, merged_http_chat_response_format_value, ExecuteChatExtras,
};
use crate::llm::model::{ChatMessage, Model, ModelImplementation};
use crate::llm::model_io_log::log_json_http_request;
use crate::llm::model_response::ModelResponse;
use crate::llm::parameters::{Parameters, StructuredOutputMode};
use crate::llm::ModelError as Error;
use product_os_request::{
    BodyBytes, Method, ProductOSClient, ProductOSRequest, ProductOSRequestClient,
};
use serde_json::{Map, Value};

/// Resolve an OpenRouter key from the environment or the operator's private key file.
/// The key is never included in error messages.
pub fn openrouter_api_key() -> Result<String, Error> {
    let raw = match std::env::var("OPENROUTER_API_KEY") {
        Ok(value) if !value.trim().is_empty() => value,
        _ => {
            let home = std::env::var_os("HOME")
                .ok_or_else(|| Error::msg("OpenRouter credentials require HOME or OPENROUTER_API_KEY"))?;
            std::fs::read_to_string(std::path::Path::new(&home).join(".openrouter/key-product-os-agents"))
                .map_err(|_| Error::msg("OpenRouter key unavailable; set OPENROUTER_API_KEY or provide ~/.openrouter/key-product-os-agents"))?
        }
    };
    let key = raw.trim();
    if key.is_empty() || key.chars().any(char::is_whitespace) || key.chars().any(char::is_control) {
        return Err(Error::msg("Invalid OpenRouter key format"));
    }
    Ok(key.to_owned())
}

/// vLLM API backend for running models via vLLM’s HTTP chat API.
pub struct VLlm {
    params: Parameters,
    client: ProductOSRequestClient,
    log_trace: product_os_log_trace::LogTrace,
    openrouter: bool,
}

impl VLlm {
    /// Creates a new vLLM backend with the given parameters.
    pub fn new(params: Parameters) -> Self {
        let client = super::http_client::model_http_client(
            params
                .root_url
                .as_deref()
                .unwrap_or("http://localhost:8000"),
        );

        Self {
            params,
            client,
            log_trace: product_os_log_trace::LogTrace::noop(),
            openrouter: false,
        }
    }

    /// Create an OpenRouter chat client. Credentials are sent only to OpenRouter.
    pub fn new_openrouter(mut params: Parameters) -> Self {
        params.root_url = Some("https://openrouter.ai/api".to_string());
        let mut backend = Self::new(params);
        backend.client = super::http_client::openrouter_http_client();
        backend.openrouter = true;
        backend
    }

    fn authorize(&self, request: &mut ProductOSRequest<BodyBytes>) -> Result<(), Error> {
        if self.openrouter {
            let key = openrouter_api_key()?;
            request.add_header("Authorization", &format!("Bearer {key}"), true);
        }
        Ok(())
    }

    /// Supplies the host hook to HTTP setup, transport, and returned response diagnostics.
    /// Existing requests and responses retain the hook selected when they were created.
    pub fn set_log_trace(&mut self, log_trace: product_os_log_trace::LogTrace) {
        self.client.set_log_trace(log_trace.clone());
        self.log_trace = log_trace;
    }

    /// Builds a new completions request and body for the vLLM API.
    pub fn new_request(&self) -> (ProductOSRequest<BodyBytes>, Map<String, Value>) {
        let mut url = match &self.params.root_url {
            Some(root_url) => root_url.clone(),
            None => "http://localhost:8000".to_string(),
        };

        // Use custom endpoint if specified, otherwise default to /v1/completions
        let endpoint = match &self.params.api_endpoint {
            Some(endpoint) => endpoint.clone(),
            None => "/v1/completions".to_string(),
        };

        url.push_str(&endpoint);

        let mut request = self.client.new_request(Method::POST, url.as_str());
        request.add_header("content-type", "application/json", false);

        let mut body = serde_json::Map::new();

        // Determine model name: use api_model_name if explicitly set, otherwise use external_model_name, fallback to model_repo
        let model_name = match &self.params.api_model_name {
            Some(name) => name.clone(),
            None => {
                if !self.params.model_definition.external_model_name.is_empty() {
                    self.params.model_definition.external_model_name.clone()
                } else {
                    self.params.model_definition.model_repo.clone()
                }
            }
        };

        body.insert("model".to_string(), Value::String(model_name));
        body.insert(
            "stream".to_string(),
            Value::Bool(self.params.stream_response),
        );

        if let Some(format) = self.http_chat_response_format_value() {
            body.insert("response_format".to_string(), format);
        }

        self.params.append_http_chat_sampling_to_body(&mut body);

        (request, body)
    }

    /// Builds a new chat completions request for `/v1/chat/completions`.
    pub fn new_chat_request(&self) -> (ProductOSRequest<BodyBytes>, Map<String, Value>) {
        let mut url = match &self.params.root_url {
            Some(root_url) => root_url.clone(),
            None => "http://localhost:8000".to_string(),
        };

        url.push_str("/v1/chat/completions");

        let mut request = self.client.new_request(Method::POST, url.as_str());
        request.add_header("content-type", "application/json", false);

        let mut body = serde_json::Map::new();

        let model_name = match &self.params.api_model_name {
            Some(name) => name.clone(),
            None => {
                if !self.params.model_definition.external_model_name.is_empty() {
                    self.params.model_definition.external_model_name.clone()
                } else {
                    self.params.model_definition.model_repo.clone()
                }
            }
        };

        body.insert("model".to_string(), Value::String(model_name));
        body.insert(
            "stream".to_string(),
            Value::Bool(self.params.stream_response),
        );

        if let Some(format) = self.http_chat_response_format_value() {
            body.insert("response_format".to_string(), format);
        }

        self.params.append_http_chat_sampling_to_body(&mut body);

        (request, body)
    }

    /// Returns the inference parameters.
    pub fn get_parameters(&self) -> &Parameters {
        &self.params
    }

    /// Chat with optional per-request `response_format` / structured output overrides.
    pub async fn execute_chat_with_extras(
        &mut self,
        messages: &[ChatMessage],
        tools: Option<&[Value]>,
        _model: &mut Box<dyn Model>,
        _silent: bool,
        extras: ExecuteChatExtras,
    ) -> Result<ModelResponse, Error> {
        let (mut request, mut body) = self.new_chat_request();
        self.authorize(&mut request)?;
        body.remove("response_format");
        if let Some(f) = merged_http_chat_response_format_value(&self.params, &extras) {
            body.insert("response_format".to_string(), f);
        }

        let mut msgs = chat_messages_to_http_json_values(messages);
        if self.openrouter {
            // Fenced tool results have no native call ID. OpenAI compatible APIs
            // require one for role=tool, so replay these as user messages.
            for (message, wire) in messages.iter().zip(msgs.iter_mut()) {
                if message.role == "tool" && message.tool_call_id.is_none() {
                    let name = message.tool_name.as_deref().unwrap_or("tool");
                    *wire = serde_json::json!({
                        "role": "user",
                        "content": format!("Tool result ({name}):\n{}", message.content)
                    });
                }
            }
        }
        body.insert("messages".to_string(), Value::Array(msgs));
        if let Some(tools) = tools {
            if !tools.is_empty() {
                body.insert("tools".to_string(), Value::Array(tools.to_vec()));
            }
        }

        apply_transport_headers(&mut request, &extras);

        let body_string =
            serde_json::to_string_pretty(&body).expect("request body serializes to valid JSON");
        log_json_http_request(
            self.params.verbose_trace_requests,
            "vllm /v1/chat/completions",
            &body_string,
        );
        let body_bytes = BodyBytes::from(body_string);

        request.set_body(body_bytes);

        let prompt_summary = messages
            .last()
            .map(|m| m.content.clone())
            .unwrap_or_default();

        let request_started = std::time::Instant::now();
        let provider = if self.openrouter { "openrouter" } else { "vllm" };
        let response = crate::llm::response_events::observe_request(&self.log_trace, provider, "chat", request_started, self.client.request_stream(request)).await;
        match response {
            Ok(response) => Ok(ModelResponse::from_stream(
                prompt_summary,
                response,
                self.params.verbose_trace_stream,
            )
            .with_log_trace(self.log_trace.clone())
            .with_request_origin(provider, "chat", request_started)),
            Err(e) => Err(Error::msg(e.to_string())),
        }
    }

    fn http_chat_response_format_value(&self) -> Option<Value> {
        if let Some(spec) = &self.params.structured_output {
            return match spec.mode {
                StructuredOutputMode::JsonObject => Some(serde_json::json!({
                    "type": "json_object"
                })),
                StructuredOutputMode::JsonSchema => {
                    let schema = spec.schema.clone()?;
                    Some(serde_json::json!({
                        "type": "json_schema",
                        "json_schema": {
                            "name": spec.schema_name.clone().unwrap_or_else(|| "structured_output".to_string()),
                            "strict": spec.strict,
                            "schema": schema
                        }
                    }))
                }
            };
        }

        self.params
            .response_format
            .as_ref()
            .map(|format| Value::String(format.to_owned()))
    }
}

impl ModelImplementation for VLlm {
    async fn execute(
        &mut self,
        prompt: &str,
        _model: &mut Box<dyn Model>,
        _silent: bool,
    ) -> Result<ModelResponse, Error> {
        let (mut request, mut body) = if self.openrouter {
            self.new_chat_request()
        } else {
            self.new_request()
        };
        self.authorize(&mut request)?;
        if self.openrouter {
            body.insert("messages".to_string(), serde_json::json!([{"role": "user", "content": prompt}]));
        } else {
            body.insert("prompt".to_string(), Value::String(prompt.to_string()));
        }

        let body_string =
            serde_json::to_string_pretty(&body).expect("request body serializes to valid JSON");
        log_json_http_request(
            self.params.verbose_trace_requests,
            "vllm /v1/completions",
            &body_string,
        );
        let body_bytes = BodyBytes::from(body_string);

        request.set_body(body_bytes);

        let request_started = std::time::Instant::now();
        let provider = if self.openrouter { "openrouter" } else { "vllm" };
        let response = crate::llm::response_events::observe_request(&self.log_trace, provider, "prompt", request_started, self.client.request_stream(request)).await;
        match response {
            Ok(response) => Ok(ModelResponse::from_stream(
                prompt.to_owned(),
                response,
                self.params.verbose_trace_stream,
            )
            .with_log_trace(self.log_trace.clone())
            .with_request_origin(provider, "prompt", request_started)),
            Err(e) => Err(Error::msg(e.to_string())),
        }
    }

    async fn execute_chat(
        &mut self,
        messages: &[ChatMessage],
        tools: Option<&[Value]>,
        model: &mut Box<dyn Model>,
        silent: bool,
    ) -> Result<ModelResponse, Error> {
        self.execute_chat_with_extras(messages, tools, model, silent, ExecuteChatExtras::default())
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::model::ModelDefinition;
    use serde_json::Value;

    fn create_test_model_definition() -> ModelDefinition {
        ModelDefinition {
            name: "test-model".to_string(),
            base_repo: Some("base/repo".to_string()),
            model_repo: "model/repo".to_string(),
            revision: Some("v1.0".to_string()),
            gg_filename: "model.gguf".to_string(),
            kind: "llama".to_string(),
            external_model_name: "gpt-4".to_string(),
        }
    }

    #[test]
    fn test_vllm_new() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let vllm = VLlm::new(params);

        assert_eq!(vllm.get_parameters().model_definition.name, "test-model");
    }

    #[test]
    fn test_new_request_default_url() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let vllm = VLlm::new(params);

        let (_request, body) = vllm.new_request();

        // URL should be default localhost:8000 + /v1/completions
        // We can't easily inspect the request URL, but we can verify the body
        assert!(body.contains_key("model"));
        assert!(body.contains_key("stream"));
    }

    #[test]
    fn test_new_request_custom_url() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.root_url = Some("http://custom-server:9000".to_string());

        let vllm = VLlm::new(params);
        let (_, body) = vllm.new_request();

        assert!(body.contains_key("model"));
    }

    #[test]
    fn test_new_request_custom_endpoint() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.api_endpoint = Some("/v1/chat/completions".to_string());

        let vllm = VLlm::new(params);
        let (_, body) = vllm.new_request();

        assert!(body.contains_key("model"));
    }

    #[test]
    fn test_model_name_uses_external_model_name() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let vllm = VLlm::new(params);

        let (_, body) = vllm.new_request();

        assert_eq!(
            body.get("model").unwrap(),
            &Value::String("gpt-4".to_string())
        );
    }

    #[test]
    fn test_model_name_fallback_to_api_model_name() {
        let mut definition = create_test_model_definition();
        definition.external_model_name = String::new(); // Empty external_model_name

        let mut params = Parameters::new(definition);
        params.api_model_name = Some("custom-api-model".to_string());

        let vllm = VLlm::new(params);
        let (_, body) = vllm.new_request();

        assert_eq!(
            body.get("model").unwrap(),
            &Value::String("custom-api-model".to_string())
        );
    }

    #[test]
    fn test_model_name_api_model_name_takes_precedence() {
        let definition = create_test_model_definition(); // Has external_model_name = "gpt-4"

        let mut params = Parameters::new(definition);
        params.api_model_name = Some("override-model".to_string());

        let vllm = VLlm::new(params);
        let (_, body) = vllm.new_request();

        // api_model_name should take precedence over external_model_name
        assert_eq!(
            body.get("model").unwrap(),
            &Value::String("override-model".to_string())
        );
    }

    #[test]
    fn test_model_name_fallback_to_model_repo() {
        let mut definition = create_test_model_definition();
        definition.external_model_name = String::new();

        let params = Parameters::new(definition);
        let vllm = VLlm::new(params);

        let (_, body) = vllm.new_request();

        assert_eq!(
            body.get("model").unwrap(),
            &Value::String("model/repo".to_string())
        );
    }

    #[test]
    fn test_stream_response_in_body() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.stream_response = false;

        let vllm = VLlm::new(params);
        let (_, body) = vllm.new_request();

        assert_eq!(body.get("stream").unwrap(), &Value::Bool(false));
    }

    #[test]
    fn test_response_format_included() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.response_format = Some("json".to_string());

        let vllm = VLlm::new(params);
        let (_, body) = vllm.new_request();

        assert_eq!(
            body.get("response_format").unwrap(),
            &Value::String("json".to_string())
        );
    }

    #[test]
    fn test_response_format_not_included_when_none() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let vllm = VLlm::new(params);

        let (_, body) = vllm.new_request();

        assert!(!body.contains_key("response_format"));
    }

    #[test]
    fn test_chat_structured_schema_response_format_included() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.structured_output = Some(crate::llm::parameters::StructuredOutputSpec {
            mode: crate::llm::parameters::StructuredOutputMode::JsonSchema,
            schema_name: Some("critique".to_string()),
            schema: Some(
                serde_json::json!({"type":"object","properties":{"decision":{"type":"string"}}}),
            ),
            strict: true,
        });

        let vllm = VLlm::new(params);
        let (_, body) = vllm.new_chat_request();

        assert_eq!(
            body.get("response_format").unwrap(),
            &serde_json::json!({
                "type":"json_schema",
                "json_schema":{
                    "name":"critique",
                    "strict":true,
                    "schema":{"type":"object","properties":{"decision":{"type":"string"}}}
                }
            })
        );
    }

    #[test]
    fn test_custom_options_not_included_by_default() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let vllm = VLlm::new(params);

        let (_, body) = vllm.new_request();

        assert!(!body.contains_key("temperature"));
        assert!(!body.contains_key("max_tokens"));
        assert!(!body.contains_key("top_p"));
    }

    #[test]
    fn test_custom_options_included_when_enabled() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.use_custom_options = true;
        params.temperature = 0.7;
        params.sample_len = 2048;
        params.top_p = Some(0.95);

        let vllm = VLlm::new(params);
        let (_, body) = vllm.new_request();

        assert!(body.contains_key("temperature"));
        assert_eq!(body.get("temperature").unwrap().as_f64().unwrap(), 0.7);

        assert!(body.contains_key("max_tokens"));
        assert_eq!(body.get("max_tokens").unwrap().as_u64().unwrap(), 2048);

        assert!(body.contains_key("top_p"));
        assert_eq!(body.get("top_p").unwrap().as_f64().unwrap(), 0.95);
    }

    #[test]
    fn test_custom_options_without_top_p() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.use_custom_options = true;
        params.top_p = None;

        let vllm = VLlm::new(params);
        let (_, body) = vllm.new_request();

        assert!(body.contains_key("temperature"));
        assert!(body.contains_key("max_tokens"));
        assert!(!body.contains_key("top_p"));
    }

    #[test]
    fn test_get_parameters() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let vllm = VLlm::new(params);

        let retrieved_params = vllm.get_parameters();
        assert_eq!(retrieved_params.model_definition.name, "test-model");
    }
}
