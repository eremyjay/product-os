use super::token_output_stream::TokenOutputStream;
use crate::core::types::ModelError;
use crate::llm::model::{
    chat_messages_to_prompt, ChatMessage, Model, ModelFormat, ModelImplementation, ModelLocation,
};
use crate::llm::model_response::ModelResponse;
use crate::llm::parameters::Parameters;
use candle_core::quantized::ggml_file::Content as GGMLContent;
use candle_core::quantized::gguf_file::Content as GGUFContent;
use candle_core::{Device, Error, Tensor};
use candle_transformers::generation::{LogitsProcessor, Sampling};
use std::fs::File;
use std::io::Write;
use tokenizers::Tokenizer;

/// Resolve the EOS token id for generation stop detection. Tries, in order: custom param,
/// tokenizer lookup by string, model's EOS ids, and a fallback for Llama-style "</s>" (id 2).
fn resolve_eos_token_id(
    custom_id: Option<u32>,
    eos_str: &str,
    tokenizer: &Tokenizer,
    model: &dyn Model,
) -> Result<u32, ModelError> {
    if let Some(id) = custom_id {
        return Ok(id);
    }
    if let Some(id) = tokenizer.token_to_id(eos_str) {
        return Ok(id);
    }
    if let Some(&id) = tokenizer.get_vocab(true).get(eos_str) {
        return Ok(id);
    }
    if let Some(&id) = model.end_of_string_token_ids().first() {
        return Ok(id);
    }
    // Llama/TinyLlama often use token id 2 for EOS; tokenizer.json may not contain "</s>" in vocab.
    if eos_str == "</s>" {
        tracing::debug!("EOS token '</s>' not in tokenizer vocabulary; using fallback id 2");
        return Ok(2);
    }
    Err(ModelError::InvalidInput(format!(
        "EOS token '{}' not found in tokenizer vocabulary and no custom eos_token_id or fallback",
        eos_str
    )))
}

/// GGUF/GGML model runner for local or remote quantized inference.
pub struct GG {
    params: Parameters,
    model_content_gguf: Option<GGUFContent>,
    model_content_ggml: Option<GGMLContent>,
    token_stream: TokenOutputStream,
    device: Device,
}

impl GG {
    /// Creates a new GG runner from the given parameters.
    pub fn new(params: Parameters) -> Result<Self, ModelError> {
        tracing::info!(
            "avx: {}, neon: {}, simd128: {}, f16c: {}",
            candle_core::utils::with_avx(),
            candle_core::utils::with_neon(),
            candle_core::utils::with_simd128(),
            candle_core::utils::with_f16c()
        );

        tracing::info!(
            "temp: {:.2} repeat-penalty: {:.2} repeat-last-n: {}",
            params.temperature,
            params.repeat_penalty,
            params.repeat_last_n
        );

        let start = std::time::Instant::now();

        let device = super::device::device(params.cpu)?;

        let token_stream = match params.model_location {
            ModelLocation::Local => {
                let tokenizer = super::bootstrap::load_local_tokenizer_with_path(
                    &params.root_path,
                    params.tokenizer_json_path.as_deref(),
                )?;
                TokenOutputStream::new(tokenizer)
            }
            ModelLocation::Remote => {
                            return Err(ModelError::NotSupported(
                    "Remote feature not enabled".into(),
                ));
                #[cfg(any())]
                let tokenizer =
                    crate::llm::local::bootstrap::load_remote_tokenizer(&params.model_definition)?;
                #[cfg(any())]
                TokenOutputStream::new(tokenizer)
            }
        };
        tracing::info!("tokenizer loaded");

        match params.model_format {
            ModelFormat::GGUF => {
                let model = match params.model_location {
                    ModelLocation::Local => super::bootstrap::load_local_gguf(
                        &params.root_path,
                        &params.model_definition,
                    )?,
                    ModelLocation::Remote => {
                                            return Err(ModelError::NotSupported(
                            "Remote feature not enabled".into(),
                        ));
                        #[cfg(any())]
                        crate::llm::local::bootstrap::load_remote_gguf(&params.model_definition)?
                    }
                };

                let mut total_size_in_bytes = 0;
                for (_, tensor) in model.tensor_infos.iter() {
                    let elem_count = tensor.shape.elem_count();
                    total_size_in_bytes +=
                        elem_count * tensor.ggml_dtype.type_size() / tensor.ggml_dtype.block_size();
                }

                tracing::info!(
                    "loaded {:?} tensors ({}) in {:.2}s",
                    model.tensor_infos.len(),
                    &super::bootstrap::format_size(total_size_in_bytes),
                    start.elapsed().as_secs_f32(),
                );

                tracing::info!("model built");

                Ok(Self {
                    params,
                    model_content_gguf: Some(model),
                    model_content_ggml: None,
                    token_stream,
                    device,
                })
            }
            ModelFormat::GGML => {
                let model = match params.model_location {
                    ModelLocation::Local => super::bootstrap::load_local_ggml(
                        &params.root_path,
                        &params.model_definition,
                        &device,
                    )?,
                    ModelLocation::Remote => {
                                            return Err(ModelError::NotSupported(
                            "Remote feature not enabled".into(),
                        ));
                        #[cfg(any())]
                        crate::llm::local::bootstrap::load_remote_ggml(
                            &params.model_definition,
                            &device,
                        )?
                    }
                };

                let mut total_size_in_bytes = 0;
                for (_, tensor) in model.tensors.iter() {
                    let elem_count = tensor.shape().elem_count();
                    total_size_in_bytes +=
                        elem_count * tensor.dtype().type_size() / tensor.dtype().block_size();
                }

                tracing::info!(
                    "loaded {:?} tensors ({}) in {:.2}s",
                    model.tensors.len(),
                    &super::bootstrap::format_size(total_size_in_bytes),
                    start.elapsed().as_secs_f32(),
                );

                tracing::info!("model built");

                Ok(Self {
                    params,
                    model_content_gguf: None,
                    model_content_ggml: Some(model),
                    token_stream,
                    device,
                })
            }
            _ => Err(ModelError::NotSupported("Unsupported model format".into())),
        }
    }

    /// Extracts the GGUF model content for architecture-specific loading.
    pub fn use_gguf_model(self) -> Result<(Self, GGUFContent), ModelError> {
        let model_content = self
            .model_content_gguf
            .ok_or_else(|| ModelError::InferenceError("GGUF model not loaded".into()))?;

        let gg = GG {
            params: self.params,
            model_content_gguf: None,
            model_content_ggml: None,
            token_stream: self.token_stream,
            device: self.device,
        };

        Ok((gg, model_content))
    }

    /// Extracts the GGML model content for architecture-specific loading.
    pub fn use_ggml_model(self) -> Result<(Self, GGMLContent), ModelError> {
        let model_content = self
            .model_content_ggml
            .ok_or_else(|| ModelError::InferenceError("GGML model not loaded".into()))?;

        let gg = GG {
            params: self.params,
            model_content_gguf: None,
            model_content_ggml: None,
            token_stream: self.token_stream,
            device: self.device,
        };

        Ok((gg, model_content))
    }

    /// Returns a handle to the GGUF/GGML model file.
    pub fn get_model_file(&self) -> Result<File, ModelError> {
        match self.params.model_location {
            ModelLocation::Local => super::bootstrap::get_local_gg(
                &self.params.root_path,
                &self.params.model_definition,
            )
            .map_err(|e| ModelError::InferenceError(e.to_string())),
            ModelLocation::Remote => {
                            return Err(ModelError::NotSupported(
                    "Remote feature not enabled".into(),
                ));
                #[cfg(any())]
                crate::llm::local::bootstrap::get_remote_gg(&self.params.model_definition)
                    .map_err(|e| ModelError::InferenceError(e.to_string()))
            }
        }
    }

    /// Returns the compute device (CPU, Metal, CUDA).
    pub fn get_device(&self) -> &Device {
        &self.device
    }

    /// Returns the inference parameters.
    pub fn get_parameters(&self) -> &Parameters {
        &self.params
    }
}

#[inline]
fn emit_stream(stream: &mut Option<&mut (dyn FnMut(&str) + Send)>, result: &str) {
    if let Some(cb) = stream.as_mut() {
        (*cb)(result);
    }
}

impl GG {
    /// GGUF generation with streaming: `on_chunk` receives accumulated generated text after each update.
    pub async fn execute_stream(
        &mut self,
        prompt: &str,
        model: &mut Box<dyn Model>,
        silent: bool,
        on_chunk: &mut (dyn FnMut(&str) + Send),
    ) -> Result<ModelResponse, Error> {
        self.run_generate(prompt, model, silent, Some(on_chunk))
            .await
    }

    async fn run_generate(
        &mut self,
        prompt: &str,
        model: &mut Box<dyn Model>,
        silent: bool,
        mut stream: Option<&mut (dyn FnMut(&str) + Send)>,
    ) -> Result<ModelResponse, Error> {
        let mut result = String::new();

        let prompt = model.format_input(prompt);
        if !silent {
            print!("{}", prompt);
        }

        let tokens = self
            .token_stream
            .tokenizer()
            .encode(prompt.to_owned(), true)
            .map_err(Error::msg)?;

        let pre_prompt_tokens = vec![];
        let prompt_tokens = [&pre_prompt_tokens, tokens.get_ids()].concat();

        let to_sample = self.params.sample_len.saturating_sub(1);
        let prompt_tokens = if prompt_tokens.len() + to_sample > self.params.max_seq_len - 10 {
            let to_remove = prompt_tokens.len() + to_sample + 10 - self.params.max_seq_len;
            prompt_tokens[prompt_tokens.len().saturating_sub(to_remove)..].to_vec()
        } else {
            prompt_tokens
        };

        let mut all_tokens = vec![];
        let mut logits_processor = {
            let temperature = self.params.temperature;
            let sampling = if temperature <= 0. {
                Sampling::ArgMax
            } else {
                match (self.params.top_k, self.params.top_p) {
                    (None, None) => Sampling::All { temperature },
                    (Some(k), None) => Sampling::TopK { k, temperature },
                    (None, Some(p)) => Sampling::TopP { p, temperature },
                    (Some(k), Some(p)) => Sampling::TopKThenTopP { k, p, temperature },
                }
            };
            LogitsProcessor::from_sampling(self.params.seed, sampling)
        };

        // Prefill: with `split_prompt == false` (default), the entire prompt is processed in **one**
        // `model.forward` call. On mobile CPU that can take tens of seconds for long prompts; the
        // streaming callback (`emit_stream`) only runs **after** this completes. UI layers should show
        // indeterminate / elapsed-time feedback during this phase. Finer progress would require
        // optional callbacks here or `split_prompt == true` (many forwards; different perf tradeoff).
        let start_prompt_processing = std::time::Instant::now();
        let mut next_token = if !self.params.split_prompt {
            let input = Tensor::new(prompt_tokens.as_slice(), &self.device)?.unsqueeze(0)?;
            let logits = model.forward(&input, 0, None)?;
            let logits = logits.squeeze(0)?;
            logits_processor.sample(&logits)?
        } else {
            let mut next_token = 0;
            for (pos, token) in prompt_tokens.iter().enumerate() {
                let input = Tensor::new(&[*token], &self.device)?.unsqueeze(0)?;
                let logits = model.forward(&input, pos, None)?;
                let logits = logits.squeeze(0)?;
                next_token = logits_processor.sample(&logits)?
            }
            next_token
        };
        let prompt_dt = start_prompt_processing.elapsed();
        all_tokens.push(next_token);
        if let Some(t) = self.token_stream.next_token(next_token)? {
            result.push_str(t.as_str());
            if !silent {
                print!("{t}");
            }
            std::io::stdout().flush()?;
            emit_stream(&mut stream, result.as_str());
        }

        let eos_token_str = model.end_of_string_token();
        let eos_token = resolve_eos_token_id(
            self.params.eos_token_id,
            eos_token_str.as_str(),
            self.token_stream.tokenizer(),
            model.as_ref(),
        )
        .map_err(|e| Error::msg(e.to_string()))?;
        let start_post_prompt = std::time::Instant::now();
        let mut sampled = 0;
        for index in 0..to_sample {
            let input = Tensor::new(&[next_token], &self.device)?.unsqueeze(0)?;
            let logits = model.forward(&input, tokens.len() + index, None)?;
            let logits = logits.squeeze(0)?;
            let logits = if self.params.repeat_penalty == 1. {
                logits
            } else {
                let start_at = all_tokens.len().saturating_sub(self.params.repeat_last_n);
                candle_transformers::utils::apply_repeat_penalty(
                    &logits,
                    self.params.repeat_penalty,
                    &all_tokens[start_at..],
                )?
            };
            next_token = logits_processor.sample(&logits)?;
            all_tokens.push(next_token);
            if let Some(t) = self.token_stream.next_token(next_token)? {
                result.push_str(t.as_str());
                if !silent {
                    print!("{t}");
                }
                std::io::stdout().flush()?;
                emit_stream(&mut stream, result.as_str());
            }
            sampled += 1;
            if next_token == eos_token {
                break;
            };
        }
        if let Some(rest) = self.token_stream.decode_rest().map_err(Error::msg)? {
            result.push_str(rest.as_str());
            if !silent {
                print!("{rest}");
            }
            emit_stream(&mut stream, result.as_str());
        }
        std::io::stdout().flush()?;

        let dt = start_post_prompt.elapsed();

        if !silent {
            tracing::debug!(
                "{:4} prompt tokens processed: {:.2} token/s",
                tokens.len(),
                tokens.len() as f64 / prompt_dt.as_secs_f64(),
            );

            tracing::debug!(
                "{sampled:4} tokens generated: {:.2} token/s",
                sampled as f64 / dt.as_secs_f64(),
            );
        }

        Ok(ModelResponse::from_string(prompt, result))
    }
}

impl ModelImplementation for GG {
    async fn execute(
        &mut self,
        prompt: &str,
        model: &mut Box<dyn Model>,
        silent: bool,
    ) -> Result<ModelResponse, Error> {
        self.run_generate(prompt, model, silent, None).await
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
