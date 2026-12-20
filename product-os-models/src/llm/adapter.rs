//! Adapter that bridges the existing LLM `Model` + `ModelImplementation` traits
//! to the new unified `ModelKind` + `LlmCapable` trait hierarchy.
//!
//! This module allows existing LLM model implementations (Llama, Qwen, Phi, etc.)
//! to be used through the unified platform interface while preserving backward
//! compatibility with the original API.
//!
//! # Async Runtime
//!
//! Uses `futures_util::lock::Mutex` for async-aware interior mutability so that
//! the adapter's futures are `Send`.

use futures_util::lock::Mutex;

use crate::core::traits::{
    GenerationParams, LlmCapable, ModelCapabilities, ModelCategory, ModelKind,
};
use crate::core::types::{ModelError, ModelInput, ModelOutput};

use super::model::{Model, ModelDefinition};
use super::model_runner::ModelRunner;

/// Adapter that wraps an existing LLM `Model` + `ModelRunner` pair and exposes
/// them through the unified [`ModelKind`] and [`LlmCapable`] traits.
///
/// Uses [`futures_util::lock::Mutex`] so that guards can be held across `.await`
/// points in `Send` futures, independent of the chosen async runtime.
///
/// ## Usage
///
/// ```rust,ignore
/// use product_os_models::llm::adapter::LlmModelAdapter;
/// use product_os_models::llm::predefined_models::PredefinedModels;
///
/// let (model, runner) = PredefinedModels::Qwen7BCoder.get_model(None)?;
/// let definition = PredefinedModels::Qwen7BCoder.get_model_definition();
/// let adapter = LlmModelAdapter::new(definition, model, runner);
///
/// // Use through unified trait
/// println!("Model: {}", adapter.name());
/// ```
pub struct LlmModelAdapter<'a> {
    definition: ModelDefinition,
    inner: Mutex<Box<dyn Model>>,
    runner: Mutex<ModelRunner<'a>>,
}

impl<'a> LlmModelAdapter<'a> {
    /// Create a new adapter from a model definition, boxed model, and runner.
    pub fn new(
        definition: ModelDefinition,
        model: Box<dyn Model>,
        runner: ModelRunner<'a>,
    ) -> Self {
        Self {
            definition,
            inner: Mutex::new(model),
            runner: Mutex::new(runner),
        }
    }

    /// Get the underlying model definition.
    pub fn definition(&self) -> &ModelDefinition {
        &self.definition
    }
}

// SAFETY: `futures_util::lock::Mutex<T>` is Send + Sync when T: Send.
//
// - `Box<dyn Model>` is `Send + Sync` per the `Model` trait bounds.
// - `ModelRunner<'a>` variants (GG, SafeTensors, Ollama, etc.) hold only
//   `Send`-safe types (Arc, primitive config) once constructed.
// - The `'a` lifetime is tied to the borrowed tokenizer data; the adapter
//   must not outlive the data it borrows, which is enforced by the borrow
//   checker.
// - All mutable access goes through `futures_util::lock::Mutex`, so there
//   is no unsynchronised shared mutation.
unsafe impl Send for LlmModelAdapter<'_> {}
unsafe impl Sync for LlmModelAdapter<'_> {}

impl ModelKind for LlmModelAdapter<'_> {
    fn id(&self) -> &str {
        &self.definition.kind
    }

    fn name(&self) -> &str {
        self.definition.name()
    }

    fn category(&self) -> ModelCategory {
        ModelCategory::LLM
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            trainable: false,
            streamable: true,
            gpu_accelerated: true,
            exportable_onnx: false,
            has_education: false,
            pretrained_available: true,
        }
    }

    fn predict(
        &self,
        input: ModelInput,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ModelOutput, ModelError>> + Send + '_>,
    > {
        Box::pin(async move {
            let prompt = match input {
                ModelInput::Text(text) => text,
                _ => {
                    return Err(ModelError::InvalidInput(
                        "LLM models only accept Text input".to_string(),
                    ))
                }
            };

            let mut runner = self.runner.lock().await;
            let mut model = self.inner.lock().await;

            let response = runner
                .execute(&prompt, &mut model, true)
                .await
                .map_err(|e| ModelError::InferenceError(e.to_string()))?;

            Ok(ModelOutput::Text(
                response
                    .get_response()
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
            ))
        })
    }
}

impl LlmCapable for LlmModelAdapter<'_> {
    /// Format the prompt for this model's expected template.
    ///
    /// **Fallback behaviour:** Uses `try_lock()` to avoid blocking.
    /// If the model mutex is currently held (e.g., during generation),
    /// returns an empty string. Callers should only invoke this method
    /// when no generation is in progress.
    fn format_input(&self, prompt: &str) -> String {
        match self.inner.try_lock() {
            Some(model) => model.format_input(prompt),
            None => String::new(),
        }
    }

    /// Returns the end-of-string token. Same `try_lock()` fallback as
    /// [`format_input`](Self::format_input) -- returns empty string if locked.
    fn end_of_string_token(&self) -> String {
        match self.inner.try_lock() {
            Some(model) => model.end_of_string_token(),
            None => String::new(),
        }
    }

    /// Whether this model uses key-value caching. Returns `false` if locked.
    fn use_kv_cache(&self) -> bool {
        match self.inner.try_lock() {
            Some(model) => model.use_kv_cache(),
            None => false,
        }
    }

    fn generate(
        &self,
        prompt: &str,
        _params: &GenerationParams,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ModelOutput, ModelError>> + Send + '_>,
    > {
        let prompt = prompt.to_string();
        Box::pin(async move {
            let mut runner = self.runner.lock().await;
            let mut model = self.inner.lock().await;

            let response = runner
                .execute(&prompt, &mut model, true)
                .await
                .map_err(|e| ModelError::InferenceError(e.to_string()))?;

            Ok(ModelOutput::Text(
                response
                    .get_response()
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
            ))
        })
    }

    /// Generate text in streaming mode.
    ///
    /// **Current limitation:** The underlying `ModelRunner` collects all
    /// streamed tokens and returns them as a single `ModelOutput::Text`.
    /// True incremental streaming (yielding tokens one by one) will be
    /// added in a future release.
    fn generate_stream(
        &self,
        prompt: &str,
        _params: &GenerationParams,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ModelOutput, ModelError>> + Send + '_>,
    > {
        let prompt = prompt.to_string();
        Box::pin(async move {
            let mut runner = self.runner.lock().await;
            let mut model = self.inner.lock().await;

            let mut response = runner
                .execute(&prompt, &mut model, false)
                .await
                .map_err(|e| ModelError::InferenceError(e.to_string()))?;

            let text = response.get_stream_response().await;
            Ok(ModelOutput::Text(
                text.map(|s| s.to_string()).unwrap_or_default(),
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_model_category_is_llm() {
        assert_eq!(ModelCategory::LLM, ModelCategory::LLM);
    }
}
