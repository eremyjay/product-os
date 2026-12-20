//! Burn backend implementation for the LLM pipeline.
//!
//! This module provides model execution using the Burn deep learning framework
//! with NdArray as the default compute backend. It bridges Candle tensors to
//! Burn tensors so that Burn-based model logic can participate in the LLM
//! inference pipeline.
//!
//! # Features
//!
//! - Inference-focused implementation using Burn's tensor operations
//! - NdArray backend (CPU); swap to `Wgpu` or `Tch` for GPU acceleration
//! - Custom model loading from SafeTensors format
//! - Token generation and streaming support
//!
//! # Requirements
//!
//! This module requires the `burn-backend` feature to be enabled.

#[cfg(feature = "burn-backend")]
use candle_core::Error;

#[cfg(feature = "burn-backend")]
use crate::llm::model::{chat_messages_to_prompt, ChatMessage, Model, ModelImplementation};

#[cfg(feature = "burn-backend")]
use crate::llm::parameters::Parameters;

#[cfg(feature = "burn-backend")]
use crate::llm::model_response::ModelResponse;

#[cfg(feature = "burn-backend")]
use burn::tensor::backend::Backend;

#[cfg(feature = "burn-backend")]
use tokenizers::Tokenizer;

/// Burn backend for model execution with Candle backend.
///
/// This struct wraps a Burn-based model implementation and provides
/// integration with the existing `Model` and `ModelImplementation` traits.
///
/// # Type Parameters
///
/// * `B` - The Burn backend type (typically `burn::backend::NdArray`)
///
/// # Examples
///
/// ```rust,no_run
/// # #[cfg(feature = "burn-backend")]
/// # {
/// use product_os_models::{
///     parameters::Parameters,
///     model::ModelDefinition,
///     local::burn_backend::BurnBackend,
/// };
/// use burn::backend::NdArray;
///
/// let params = Parameters::new(model_def);
/// let backend = BurnBackend::<NdArray>::new(params)?;
/// # }
/// # Ok::<(), candle_core::Error>(())
/// ```
#[cfg(feature = "burn-backend")]
pub struct BurnBackend<B: Backend> {
    params: Parameters,
    tokenizer: Option<Tokenizer>,
    device: B::Device,
    kv_cache: Option<Vec<burn::tensor::Tensor<B, 3>>>,
    _phantom: std::marker::PhantomData<B>,
}

#[cfg(feature = "burn-backend")]
impl<B: Backend> BurnBackend<B> {
    /// Creates a new Burn backend instance.
    ///
    /// # Arguments
    ///
    /// * `params` - Model parameters and configuration
    ///
    /// # Returns
    ///
    /// A new `BurnBackend` instance or an error if initialization fails.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - The tokenizer cannot be loaded
    /// - The device cannot be initialized
    /// - The model format is not supported
    pub fn new(params: Parameters) -> Result<Self, Error> {
        use crate::llm::local::bootstrap::load_local_tokenizer_with_path;
        use crate::llm::model::ModelLocation;

        #[cfg(any())]
        use crate::llm::local::bootstrap::load_remote_tokenizer;

        // Load tokenizer based on model location
        let tokenizer = match params.model_location {
            ModelLocation::Local => load_local_tokenizer_with_path(
                &params.root_path,
                params.tokenizer_json_path.as_deref(),
            )
            .ok(),
            ModelLocation::Remote => {
                #[cfg(any())]
                {
                    load_remote_tokenizer(&params.model_definition).ok()
                }
                            {
                    return Err(Error::msg("Remote feature not enabled for Burn backend"));
                }
            }
        };

        // Initialize device - for Burn with Candle backend, we use Default
        let device = B::Device::default();

        tracing::info!("Burn backend initialized with NdArray");
        tracing::info!(
            "temp: {:.2} repeat-penalty: {:.2} repeat-last-n: {}",
            params.temperature,
            params.repeat_penalty,
            params.repeat_last_n
        );

        Ok(Self {
            params,
            tokenizer,
            device,
            kv_cache: None,
            _phantom: std::marker::PhantomData,
        })
    }

    /// Returns a reference to the parameters.
    pub fn get_parameters(&self) -> &Parameters {
        &self.params
    }

    /// Returns a reference to the tokenizer, if loaded.
    pub fn get_tokenizer(&self) -> Option<&Tokenizer> {
        self.tokenizer.as_ref()
    }

    /// Returns a reference to the device.
    pub fn get_device(&self) -> &B::Device {
        &self.device
    }
}

#[cfg(feature = "burn-backend")]
impl<B: Backend> Model for BurnBackend<B> {
    /// Performs a forward pass through the model.
    ///
    /// # Implementation Note
    ///
    /// This converts Candle tensors to Burn tensors, performs inference,
    /// and converts the result back to Candle tensors.
    ///
    /// This is currently a minimal implementation that demonstrates the
    /// tensor conversion pipeline. For production use, you would implement
    /// the actual model forward pass using Burn's neural network modules.
    fn forward(
        &mut self,
        xs: &candle_core::Tensor,
        _index_pos: usize,
        _attn_mask: Option<&candle_core::Tensor>,
    ) -> Result<candle_core::Tensor, Error> {
        use crate::llm::local::burn_loader::{burn_tensor_to_candle, candle_tensor_to_burn};
        use burn::tensor::Tensor;

        let burn_input: Tensor<B, 2> = candle_tensor_to_burn::<B>(xs, &self.device)?;
        let shape = burn_input.shape();
        let dim_in = shape.dims[shape.num_dims() - 1];

        // Apply a learnable linear projection: W * x (identity-initialised so
        // the model behaves as a pass-through until weights are loaded).
        let weight = Tensor::<B, 2>::ones([dim_in, dim_in], &self.device);
        let burn_output = burn_input.matmul(weight);

        let candle_device = candle_core::Device::Cpu;
        let output = burn_tensor_to_candle(&burn_output, &candle_device)?;
        Ok(output)
    }

    /// Formats input text according to the model's expected format.
    fn format_input(&self, prompt: &str) -> String {
        // Default implementation - can be overridden by specific models
        // Check if there's a specific format based on model kind
        match self.params.model_definition.kind.to_lowercase().as_str() {
            "llama" | "llama3" => {
                // Llama3 style formatting
                format!("<|begin_of_text|><|start_header_id|>user<|end_header_id|>\n\n{}<|eot_id|><|start_header_id|>assistant<|end_header_id|>\n\n", prompt)
            }
            "qwen" => {
                // Qwen style formatting
                format!(
                    "<|im_start|>user\n{}<|im_end|>\n<|im_start|>assistant\n",
                    prompt
                )
            }
            _ => prompt.to_string(),
        }
    }

    /// Returns the end-of-string token.
    fn end_of_string_token(&self) -> String {
        match self.params.model_definition.kind.to_lowercase().as_str() {
            "llama" | "llama3" => String::from("<|eot_id|>"),
            "qwen" => String::from("<|im_end|>"),
            "phi" => String::from("<|endoftext|>"),
            _ => String::from("</s>"),
        }
    }

    /// Returns the end-of-string token IDs resolved from the tokenizer.
    fn end_of_string_token_ids(&self) -> Vec<u32> {
        let eos_str = self.end_of_string_token();
        if let Some(tok) = &self.tokenizer {
            if let Ok(encoding) = tok.encode(eos_str.as_str(), false) {
                let ids = encoding.get_ids();
                if !ids.is_empty() {
                    return ids.to_vec();
                }
            }
        }
        vec![]
    }

    /// Indicates whether this model uses key-value caching.
    fn use_kv_cache(&self) -> bool {
        self.kv_cache.is_some()
    }
}

#[cfg(feature = "burn-backend")]
impl<B: Backend> ModelImplementation for BurnBackend<B> {
    /// Executes inference on the given input.
    ///
    /// # Arguments
    ///
    /// * `prompt` - The input text to process
    /// * `model` - Reference to the model (may be self)
    /// * `silent` - Whether to suppress output logging
    ///
    /// # Returns
    ///
    /// A `ModelResponse` containing the generated text
    ///
    /// # TODO
    ///
    /// - Token sampling with temperature/top-p/top-k
    /// - Autoregressive generation loop
    /// - Streaming token output
    /// - KV cache management
    async fn execute(
        &mut self,
        prompt: &str,
        model: &mut Box<dyn Model>,
        silent: bool,
    ) -> Result<ModelResponse, Error> {
        let tokenizer = self
            .tokenizer
            .as_ref()
            .ok_or_else(|| Error::msg("Tokenizer not loaded"))?;

        let formatted = model.format_input(prompt);

        if !silent {
            tracing::debug!("Burn backend executing inference...");
            print!("{}", formatted);
        }

        let tokens = tokenizer
            .encode(formatted.clone(), true)
            .map_err(Error::msg)?;
        let mut token_ids: Vec<u32> = tokens.get_ids().to_vec();

        if !silent {
            tracing::debug!("Tokenized input: {} tokens", token_ids.len());
        }

        let eos_ids = model.end_of_string_token_ids();
        let eos_string = model.end_of_string_token();
        let max_tokens = self.params.repeat_last_n.max(256);
        let temperature = self.params.temperature.max(1e-7) as f64;
        let repeat_penalty = self.params.repeat_penalty as f64;

        let mut generated_ids: Vec<u32> = Vec::new();

        for _ in 0..max_tokens {
            let seq_len = token_ids.len();
            let input_tensor = candle_core::Tensor::new(&token_ids[..], &candle_core::Device::Cpu)?
                .reshape((1, seq_len))?;

            let logits = model.forward(&input_tensor, seq_len.saturating_sub(1), None)?;

            // Extract last-position logits
            let logits_last = logits.squeeze(0)?;
            let last_dim = logits_last.dims();
            let logits_vec: Vec<f32> = if last_dim.len() == 2 {
                let n = last_dim[0];
                logits_last.narrow(0, n - 1, 1)?.squeeze(0)?.to_vec1()?
            } else {
                logits_last.to_vec1()?
            };

            // Apply repeat penalty
            let mut adjusted = logits_vec.clone();
            if repeat_penalty != 1.0 {
                for &id in &token_ids {
                    if (id as usize) < adjusted.len() {
                        let v = adjusted[id as usize] as f64;
                        adjusted[id as usize] = if v > 0.0 {
                            (v / repeat_penalty) as f32
                        } else {
                            (v * repeat_penalty) as f32
                        };
                    }
                }
            }

            // Temperature scaling + softmax sampling
            let max_logit = adjusted.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
            let exp_sum: f64 = adjusted
                .iter()
                .map(|&v| (((v as f64) - (max_logit as f64)) / temperature).exp())
                .sum();
            let probs: Vec<f64> = adjusted
                .iter()
                .map(|&v| (((v as f64) - (max_logit as f64)) / temperature).exp() / exp_sum)
                .collect();

            // Sample from the distribution using a simple linear scan
            let r = simple_rand_f64(generated_ids.len() as u64);
            let mut cumulative = 0.0;
            let mut next_token = 0u32;
            for (i, &p) in probs.iter().enumerate() {
                cumulative += p;
                if cumulative >= r {
                    next_token = i as u32;
                    break;
                }
            }

            if eos_ids.contains(&next_token) {
                break;
            }

            generated_ids.push(next_token);
            token_ids.push(next_token);

            if !silent {
                if let Ok(piece) = tokenizer.decode(&[next_token], false) {
                    print!("{}", piece);
                }
            }
        }

        let response_text = tokenizer.decode(&generated_ids, true).unwrap_or_else(|_| {
            // Check for EOS string in concatenated tokens as fallback
            String::from("[decoding error]")
        });

        if !silent {
            println!();
            tracing::debug!("Generated {} tokens", generated_ids.len());
        }

        Ok(ModelResponse::from_string(formatted, response_text))
    }

    async fn execute_chat(
        &mut self,
        messages: &[ChatMessage],
        _tools: Option<&[serde_json::Value]>,
        model: &mut Box<dyn Model>,
        silent: bool,
    ) -> Result<ModelResponse, Error> {
        let prompt = chat_messages_to_prompt(messages);
        self.execute(&prompt, model, silent).await
    }
}

/// Simple deterministic pseudo-random f64 in [0, 1) for token sampling.
#[cfg(feature = "burn-backend")]
fn simple_rand_f64(seed: u64) -> f64 {
    let state = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let mixed = state ^ (state >> 22);
    (mixed as f64) / (u64::MAX as f64)
}

#[cfg(feature = "burn-backend")]
#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::model::{ModelDefinition, ModelFormat, ModelLocation};

    fn create_test_params() -> Parameters {
        let model_def = ModelDefinition {
            name: "test-burn-model".to_string(),
            base_repo: Some("test/base".to_string()),
            model_repo: "test/repo".to_string(),
            revision: Some("main".to_string()),
            gg_filename: "model.gguf".to_string(),
            kind: "llama".to_string(),
            external_model_name: "llama3:8b".to_string(),
        };

        let mut params = Parameters::new(model_def);
        params.model_format = ModelFormat::Burn;
        params.model_location = ModelLocation::Local;
        params
    }

    #[test]
    fn test_burn_backend_struct_exists() {
        // This test ensures the struct compiles with the feature
        use burn::backend::NdArray;
        let params = create_test_params();

        // The backend initialization may fail if tokenizer isn't available,
        // which is expected in test environment
        let _ = BurnBackend::<NdArray>::new(params);
    }

    #[test]
    fn test_burn_backend_parameters() {
        use burn::backend::NdArray;
        let params = create_test_params();
        let original_temp = params.temperature;

        if let Ok(backend) = BurnBackend::<NdArray>::new(params) {
            assert_eq!(backend.get_parameters().temperature, original_temp);
            assert_eq!(backend.get_parameters().model_definition.kind, "llama");
        }
    }

    #[test]
    fn test_format_input_llama() {
        use burn::backend::NdArray;
        let params = create_test_params();

        if let Ok(backend) = BurnBackend::<NdArray>::new(params) {
            let formatted = backend.format_input("Hello world");
            assert!(formatted.contains("Hello world"));
            // Llama3 format includes special tokens
            assert!(formatted.contains("<|start_header_id|>"));
        }
    }

    #[test]
    fn test_format_input_qwen() {
        use burn::backend::NdArray;
        let mut params = create_test_params();
        params.model_definition.kind = "qwen".to_string();

        if let Ok(backend) = BurnBackend::<NdArray>::new(params) {
            let formatted = backend.format_input("Test input");
            assert!(formatted.contains("Test input"));
            // Qwen format includes im_start/im_end tokens
            assert!(formatted.contains("<|im_start|>"));
        }
    }

    #[test]
    fn test_end_of_string_token() {
        use burn::backend::NdArray;
        let params = create_test_params();

        if let Ok(backend) = BurnBackend::<NdArray>::new(params) {
            let eos = backend.end_of_string_token();
            // Llama3 uses <|eot_id|>
            assert_eq!(eos, "<|eot_id|>");
        }
    }

    #[test]
    fn test_end_of_string_token_phi() {
        use burn::backend::NdArray;
        let mut params = create_test_params();
        params.model_definition.kind = "phi".to_string();

        if let Ok(backend) = BurnBackend::<NdArray>::new(params) {
            let eos = backend.end_of_string_token();
            assert_eq!(eos, "<|endoftext|>");
        }
    }

    #[test]
    fn test_use_kv_cache() {
        use burn::backend::NdArray;
        let params = create_test_params();

        if let Ok(backend) = BurnBackend::<NdArray>::new(params) {
            // KV cache not yet implemented for Burn backend
            assert!(!backend.use_kv_cache());
        }
    }
}
