use crate::llm::chat_http::chat_messages_to_ollama_json_values;
use crate::llm::execute_chat_extras::{
    apply_transport_headers, merged_ollama_format_value, ExecuteChatExtras,
};
use crate::llm::model::{ChatMessage, Model, ModelImplementation};
use crate::llm::model_io_log::{
    log_ollama_http_request, transport_stderr_requests_enabled, transport_stderr_stream_enabled,
};
use crate::llm::model_response::ModelResponse;
use crate::llm::parameters::{Parameters, StructuredOutputMode};
use crate::llm::ModelError as Error;
use product_os_request::{
    BodyBytes, Method, ProductOSClient, ProductOSRequest, ProductOSRequestClient,
    ProductOSRequester, RedirectPolicy,
};
use serde_json::{Map, Number, Value};

// Permit plaintext only for explicitly local Ollama endpoints. Disable redirects
// for these clients so a local response cannot redirect a request off-host.
fn is_loopback_http_root(root: &str) -> bool {
    let Some(rest) = root.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if let Some((host, port)) = authority.rsplit_once(':') {
        if host.eq_ignore_ascii_case("localhost") && port.parse::<u16>().is_ok_and(|p| p > 0) {
            return true;
        }
    }
    if let Ok(address) = authority.parse::<std::net::SocketAddr>() {
        return address.ip().is_loopback() && address.port() > 0;
    }
    let host = authority
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(authority);
    host.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

/// Ollama API backend for running models via the Ollama server (localhost:11434).
pub struct Ollama {
    params: Parameters,
    client: ProductOSRequestClient,
    log_trace: product_os_log_trace::LogTrace,
}

impl Ollama {
    /// Creates a new Ollama backend with the given parameters.
    pub fn new(params: Parameters) -> Self {
        let mut client = ProductOSRequestClient::new();
        let root = params
            .root_url
            .as_deref()
            .unwrap_or("http://localhost:11434");
        if is_loopback_http_root(root) {
            let mut requester = ProductOSRequester::new();
            requester.force_secure(false);
            requester.disable_timeout();
            requester.set_redirect_policy(RedirectPolicy::None);
            requester.build::<BodyBytes, BodyBytes>(&mut client);
        }

        Self {
            params,
            client,
            log_trace: product_os_log_trace::LogTrace::noop(),
        }
    }

    /// Supplies the host hook to HTTP setup, transport, and returned response diagnostics.
    /// Existing requests and responses retain the hook selected when they were created.
    pub fn set_log_trace(&mut self, log_trace: product_os_log_trace::LogTrace) {
        self.client.set_log_trace(log_trace.clone());
        self.log_trace = log_trace;
    }

    /// Builds a new generate request and body for the Ollama API.
    pub fn new_request(&self) -> (ProductOSRequest<BodyBytes>, Map<String, Value>) {
        let mut url = match &self.params.root_url {
            Some(root_url) => root_url.clone(),
            None => "http://localhost:11434".to_string(),
        };

        url.push_str("/api/generate");

        let mut request = self.client.new_request(Method::POST, url.as_str());
        request.add_header("content-type", "application/json", false);

        let mut body = serde_json::Map::new();
        body.insert(
            "model".to_string(),
            Value::String(self.params.model_definition.external_model_name.to_string()),
        );
        body.insert(
            "stream".to_string(),
            Value::Bool(self.params.stream_response),
        );
        body.insert(
            "raw".to_string(),
            Value::Bool(self.params.raw_no_formatting),
        );

        if let Some(format) = self.ollama_format_value() {
            body.insert("format".to_string(), format);
        }

        // https://github.com/ollama/ollama/blob/main/docs/modelfile.md
        if self.params.use_custom_options {
            let mut options = serde_json::Map::new();
            self.params.append_ollama_sampling_options(&mut options);
            let options_object = Value::Object(options);

            body.insert("options".to_string(), options_object);
        }

        self.apply_custom_parameters(&mut body);

        (request, body)
    }

    /// Builds a new chat request and body for the Ollama `/api/chat` endpoint.
    pub fn new_chat_request(&self) -> (ProductOSRequest<BodyBytes>, Map<String, Value>) {
        let mut url = match &self.params.root_url {
            Some(root_url) => root_url.clone(),
            None => "http://localhost:11434".to_string(),
        };

        url.push_str("/api/chat");

        let mut request = self.client.new_request(Method::POST, url.as_str());
        request.add_header("content-type", "application/json", false);

        let mut body = serde_json::Map::new();
        body.insert(
            "model".to_string(),
            Value::String(self.params.model_definition.external_model_name.to_string()),
        );
        body.insert(
            "stream".to_string(),
            Value::Bool(self.params.stream_response),
        );

        if let Some(format) = self.ollama_format_value() {
            body.insert("format".to_string(), format);
        }

        if self.params.use_custom_options {
            let mut options = serde_json::Map::new();
            self.params.append_ollama_sampling_options(&mut options);
            body.insert("options".to_string(), Value::Object(options));
        }

        self.apply_custom_parameters(&mut body);

        (request, body)
    }

    /// Apply default Ollama-specific parameters, then let `custom_parameters` override.
    ///
    /// Does not set `think` by default so that models that don't support it (e.g. Gemma 3 4b)
    /// still work. Enable thinking via custom_parameters: `think=true` for Qwen3, DeepSeek-R1, etc.
    fn apply_custom_parameters(&self, body: &mut Map<String, Value>) {
        for (key, value) in &self.params.custom_parameters {
            let parsed: Value = match value.as_str() {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                _ => {
                    if let Ok(n) = value.parse::<i64>() {
                        Value::Number(n.into())
                    } else if let Ok(f) = value.parse::<f64>() {
                        Number::from_f64(f)
                            .map(Value::Number)
                            .unwrap_or_else(|| Value::String(value.clone()))
                    } else {
                        Value::String(value.clone())
                    }
                }
            };
            body.insert(key.clone(), parsed);
        }
    }

    fn ollama_format_value(&self) -> Option<Value> {
        if let Some(spec) = &self.params.structured_output {
            return match spec.mode {
                StructuredOutputMode::JsonObject => Some(Value::String("json".to_string())),
                StructuredOutputMode::JsonSchema => spec.schema.clone(),
            };
        }

        self.params
            .response_format
            .as_ref()
            .map(|format| Value::String(format.to_owned()))
    }

    fn thinking_enabled(&self) -> bool {
        self.params
            .custom_parameters
            .get("think")
            .map(|value| value.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    }

    /// Returns the inference parameters.
    pub fn get_parameters(&self) -> &Parameters {
        &self.params
    }

    /// Chat completion with optional per-request body overrides (e.g. `think` for Qwen3).
    pub async fn execute_chat_with_extras(
        &mut self,
        messages: &[ChatMessage],
        tools: Option<&[Value]>,
        _model: &mut Box<dyn Model>,
        _silent: bool,
        extras: ExecuteChatExtras,
    ) -> Result<ModelResponse, Error> {
        let (mut request, mut body) = self.new_chat_request();
        body.remove("format");
        if let Some(f) = merged_ollama_format_value(&self.params, &extras) {
            body.insert("format".to_string(), f);
        }

        let msgs = chat_messages_to_ollama_json_values(messages);
        body.insert("messages".to_string(), Value::Array(msgs));
        if let Some(tools) = tools {
            if !tools.is_empty() {
                body.insert("tools".to_string(), Value::Array(tools.to_vec()));
            }
        }

        if let Some(think) = extras.ollama_think {
            body.insert("think".to_string(), Value::Bool(think));
        }

        if let Some(np) = extras.num_predict {
            let opts = body
                .entry("options".to_string())
                .or_insert_with(|| Value::Object(serde_json::Map::new()));
            if let Some(map) = opts.as_object_mut() {
                map.insert("num_predict".to_string(), Value::Number(np.into()));
            }
        }

        if let Some(num_ctx) = extras.ollama_num_ctx.filter(|tokens| *tokens > 0) {
            let opts = body
                .entry("options".to_string())
                .or_insert_with(|| Value::Object(serde_json::Map::new()));
            if let Some(map) = opts.as_object_mut() {
                map.insert("num_ctx".to_string(), Value::Number(num_ctx.into()));
            }
        }

        apply_transport_headers(&mut request, &extras);

        let body_string =
            serde_json::to_string_pretty(&body).expect("request body serializes to valid JSON");
        log_ollama_http_request(
            self.params.verbose_trace_requests,
            "chat",
            "/api/chat",
            &body_string,
        );
        let body_bytes = BodyBytes::from(body_string);

        request.set_body(body_bytes);

        let prompt_summary = messages
            .last()
            .map(|m| m.content.clone())
            .unwrap_or_default();
        if transport_stderr_requests_enabled(self.params.verbose_trace_requests) {
            eprintln!(
                "[ollama http request sent] kind=chat model={}",
                self.params.model_definition.external_model_name
            );
        }

        match self.client.request_stream(request).await {
            Ok(response) => {
                if transport_stderr_stream_enabled(self.params.verbose_trace_stream) {
                    eprintln!(
                        "[ollama http response opened] kind=chat model={}",
                        self.params.model_definition.external_model_name
                    );
                }
                Ok(ModelResponse::from_stream(
                    prompt_summary,
                    response,
                    self.params.verbose_trace_stream,
                )
                .with_log_trace(self.log_trace.clone()))
            }
            Err(e) => Err(Error::msg(e.to_string())),
        }
    }
}

impl ModelImplementation for Ollama {
    async fn execute(
        &mut self,
        prompt: &str,
        _model: &mut Box<dyn Model>,
        _silent: bool,
    ) -> Result<ModelResponse, Error> {
        // Ollama's /api/generate endpoint can emit the entire intended answer inside
        // the `thinking` stream and never surface visible `response` tokens when
        // `think=true` is enabled. Preserve prompt-mode semantics at the agent layer,
        // but route through /api/chat transport here so visible content is emitted.
        if self.thinking_enabled() {
            let messages = vec![ChatMessage::user(prompt.to_string())];
            return self.execute_chat(&messages, None, _model, _silent).await;
        }

        let (mut request, mut body) = self.new_request();

        body.insert("prompt".to_string(), Value::String(prompt.to_string()));

        let body_string =
            serde_json::to_string_pretty(&body).expect("request body serializes to valid JSON");
        log_ollama_http_request(
            self.params.verbose_trace_requests,
            "prompt",
            "/api/generate",
            &body_string,
        );
        let body_bytes = BodyBytes::from(body_string);

        request.set_body(body_bytes);
        if transport_stderr_requests_enabled(self.params.verbose_trace_requests) {
            eprintln!(
                "[ollama http request sent] kind=prompt model={}",
                self.params.model_definition.external_model_name
            );
        }

        match self.client.request_stream(request).await {
            Ok(response) => {
                if transport_stderr_stream_enabled(self.params.verbose_trace_stream) {
                    eprintln!(
                        "[ollama http response opened] kind=prompt model={}",
                        self.params.model_definition.external_model_name
                    );
                }
                Ok(ModelResponse::from_stream(
                    prompt.to_owned(),
                    response,
                    self.params.verbose_trace_stream,
                )
                .with_log_trace(self.log_trace.clone()))
            }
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
    #[test]
    fn loopback_http_roots_only() {
        for root in [
            "http://localhost:11434",
            "http://127.0.0.1:11434",
            "http://[::1]:11434",
            "http://127.0.0.2",
        ] {
            assert!(super::is_loopback_http_root(root), "{root}");
        }
        for root in [
            "https://localhost:11434",
            "http://localhost.example:11434",
            "http://localhost:11434@example.com",
            "http://192.168.1.1:11434",
            "http://127.0.0.1:invalid",
        ] {
            assert!(!super::is_loopback_http_root(root), "{root}");
        }
    }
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
            external_model_name: "llama3:8b".to_string(),
        }
    }

    #[test]
    fn test_ollama_new() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let ollama = Ollama::new(params);

        assert_eq!(ollama.get_parameters().model_definition.name, "test-model");
    }

    #[test]
    fn test_new_request_default_url() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let ollama = Ollama::new(params);

        let (_, body) = ollama.new_request();

        // Verify body structure
        assert!(body.contains_key("model"));
        assert!(body.contains_key("stream"));
        assert!(body.contains_key("raw"));
    }

    #[test]
    fn test_new_request_custom_url() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.root_url = Some("http://custom-server:12345".to_string());

        let ollama = Ollama::new(params);
        let (_, body) = ollama.new_request();

        assert!(body.contains_key("model"));
    }

    #[test]
    fn test_model_uses_external_model_name() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let ollama = Ollama::new(params);

        let (_, body) = ollama.new_request();

        assert_eq!(
            body.get("model").unwrap(),
            &Value::String("llama3:8b".to_string())
        );
    }

    #[test]
    fn test_stream_response_true() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.stream_response = true;

        let ollama = Ollama::new(params);
        let (_, body) = ollama.new_request();

        assert_eq!(body.get("stream").unwrap(), &Value::Bool(true));
    }

    #[test]
    fn test_stream_response_false() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.stream_response = false;

        let ollama = Ollama::new(params);
        let (_, body) = ollama.new_request();

        assert_eq!(body.get("stream").unwrap(), &Value::Bool(false));
    }

    #[test]
    fn test_raw_no_formatting_true() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.raw_no_formatting = true;

        let ollama = Ollama::new(params);
        let (_, body) = ollama.new_request();

        assert_eq!(body.get("raw").unwrap(), &Value::Bool(true));
    }

    #[test]
    fn test_raw_no_formatting_false() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.raw_no_formatting = false;

        let ollama = Ollama::new(params);
        let (_, body) = ollama.new_request();

        assert_eq!(body.get("raw").unwrap(), &Value::Bool(false));
    }

    #[test]
    fn test_response_format_included() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.response_format = Some("json".to_string());

        let ollama = Ollama::new(params);
        let (_, body) = ollama.new_request();

        assert_eq!(
            body.get("format").unwrap(),
            &Value::String("json".to_string())
        );
    }

    #[test]
    fn test_response_format_not_included_when_none() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let ollama = Ollama::new(params);

        let (_, body) = ollama.new_request();

        assert!(!body.contains_key("format"));
    }

    #[test]
    fn test_structured_schema_format_included_for_chat() {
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

        let ollama = Ollama::new(params);
        let (_, body) = ollama.new_chat_request();

        assert_eq!(
            body.get("format").unwrap(),
            &serde_json::json!({"type":"object","properties":{"decision":{"type":"string"}}})
        );
    }

    #[test]
    fn test_options_not_included_by_default() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let ollama = Ollama::new(params);

        let (_, body) = ollama.new_request();

        assert!(!body.contains_key("options"));
    }

    #[test]
    fn test_options_included_when_use_custom_options() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.use_custom_options = true;
        params.temperature = 0.9;

        let ollama = Ollama::new(params);
        let (_, body) = ollama.new_request();

        assert!(body.contains_key("options"));

        let options = body.get("options").unwrap().as_object().unwrap();
        assert!(options.contains_key("temperature"));
        assert_eq!(options.get("temperature").unwrap().as_f64().unwrap(), 0.9);
    }

    #[test]
    fn test_get_parameters() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let ollama = Ollama::new(params);

        let retrieved_params = ollama.get_parameters();
        assert_eq!(retrieved_params.model_definition.name, "test-model");
        assert_eq!(
            retrieved_params.model_definition.external_model_name,
            "llama3:8b"
        );
    }

    #[test]
    fn test_new_chat_request_structure() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let ollama = Ollama::new(params);

        let (_, body) = ollama.new_chat_request();
        assert!(body.contains_key("model"));
        assert!(body.contains_key("stream"));
        assert!(!body.contains_key("raw"));
        assert!(!body.contains_key("prompt"));
    }

    #[test]
    fn test_new_chat_request_custom_options() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params.use_custom_options = true;
        params.temperature = 0.5;

        let ollama = Ollama::new(params);
        let (_, body) = ollama.new_chat_request();
        assert!(body.contains_key("options"));
    }

    #[test]
    fn test_think_not_set_by_default() {
        let definition = create_test_model_definition();
        let params = Parameters::new(definition);
        let ollama = Ollama::new(params);

        let (_, body) = ollama.new_request();
        assert!(!body.contains_key("think"));

        let definition2 = create_test_model_definition();
        let params2 = Parameters::new(definition2);
        let ollama2 = Ollama::new(params2);

        let (_, body2) = ollama2.new_chat_request();
        assert!(!body2.contains_key("think"));
    }

    #[test]
    fn test_custom_parameters_set_think_false() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params
            .custom_parameters
            .insert("think".to_string(), "false".to_string());

        let ollama = Ollama::new(params);
        let (_, body) = ollama.new_request();
        assert_eq!(body.get("think"), Some(&Value::Bool(false)));
    }

    #[test]
    fn test_custom_parameters_set_think_true() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params
            .custom_parameters
            .insert("think".to_string(), "true".to_string());

        let ollama = Ollama::new(params);
        let (_, body) = ollama.new_chat_request();
        assert_eq!(body.get("think"), Some(&Value::Bool(true)));
    }

    #[test]
    fn test_custom_parameters_add_extra_fields() {
        let definition = create_test_model_definition();
        let mut params = Parameters::new(definition);
        params
            .custom_parameters
            .insert("keep_alive".to_string(), "300".to_string());
        params
            .custom_parameters
            .insert("suffix".to_string(), "end".to_string());

        let ollama = Ollama::new(params);
        let (_, body) = ollama.new_request();
        assert_eq!(body.get("keep_alive"), Some(&Value::Number(300.into())));
        assert_eq!(body.get("suffix"), Some(&Value::String("end".to_string())));
    }
}
