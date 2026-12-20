use super::bootstrap::{get_path_local_config, load_local_safetensors};
#[cfg(any())]
use super::bootstrap::{get_path_remote_config, load_remote_safetensors, load_remote_tokenizer};
use super::token_output_stream::TokenOutputStream;
use crate::core::types::ModelError;
use crate::llm::model::{
    chat_messages_to_prompt, ChatMessage, Model, ModelImplementation, ModelLocation,
};
use crate::llm::model_response::ModelResponse;
use crate::llm::parameters::Parameters;
use candle_core::{DType, Device, Error, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::generation::{LogitsProcessor, Sampling};
use std::io::Write;
use std::path::PathBuf;

/// Local or remote SafeTensors model runner for inference.
pub struct SafeTensors<'a> {
    params: Parameters,
    device: Device,
    dtype: DType,
    token_output_stream: TokenOutputStream,
    config_path: PathBuf,
    model_safe_tensors: Option<VarBuilder<'a>>,
}

impl<'a> SafeTensors<'a> {
    /// Creates a new SafeTensors runner from the given parameters.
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

        let _start = std::time::Instant::now();

        let device = super::device::device(params.cpu)?;

        tracing::info!("tokenizer loaded");

        let dtype = match params.dtype.as_deref() {
            Some("f16") => DType::F16,
            Some("bf16") => DType::BF16,
            Some("f32") => DType::F32,
            Some(dtype) => {
                return Err(ModelError::InvalidInput(format!(
                    "Unsupported dtype {:?}",
                    dtype
                )))
            }
            None => DType::F16,
        };

        let config_path = match params.model_location {
            ModelLocation::Local => get_path_local_config(&params.root_path)?,
            ModelLocation::Remote => {
                            return Err(ModelError::NotSupported(
                    "Remote feature not enabled".into(),
                ));
                #[cfg(any())]
                get_path_remote_config(&params.model_definition)?
            }
        };

        let tokenizer = match params.model_location {
            ModelLocation::Local => super::bootstrap::load_local_tokenizer_with_path(
                &params.root_path,
                params.tokenizer_json_path.as_deref(),
            )?,
            ModelLocation::Remote => {
                            return Err(ModelError::NotSupported(
                    "Remote feature not enabled".into(),
                ));
                #[cfg(any())]
                load_remote_tokenizer(&params.model_definition)?
            }
        };
        let token_output_stream = TokenOutputStream::new(tokenizer.to_owned());

        let mut safe_tensors = Self {
            params,
            device,
            dtype,
            token_output_stream,
            config_path,
            model_safe_tensors: None,
        };

        let model = match safe_tensors.params.model_location {
            ModelLocation::Local => load_local_safetensors(
                &safe_tensors.params.root_path,
                &safe_tensors.params.model_definition,
                safe_tensors.dtype.to_owned(),
                &safe_tensors.device,
            )?,
            ModelLocation::Remote => {
                            return Err(ModelError::NotSupported(
                    "Remote feature not enabled".into(),
                ));
                #[cfg(any())]
                load_remote_safetensors(
                    &safe_tensors.params.model_definition,
                    safe_tensors.dtype.to_owned(),
                    &safe_tensors.device.to_owned(),
                )?
            }
        };
        safe_tensors.model_safe_tensors = Some(model);

        Ok(safe_tensors)
    }

    /// Returns the path to the model config file.
    pub fn get_config_path(&self) -> &PathBuf {
        &self.config_path
    }

    /// Returns the data type used for model weights.
    pub fn get_dtype(&self) -> &DType {
        &self.dtype
    }

    /// Returns the compute device.
    pub fn get_device(&self) -> &Device {
        &self.device
    }

    /// Extracts the VarBuilder for architecture-specific model loading.
    pub fn use_safe_tensors_model(self) -> Result<(Self, VarBuilder<'a>), ModelError> {
        let model_var_builder = self
            .model_safe_tensors
            .ok_or_else(|| ModelError::InferenceError("SafeTensors model not loaded".into()))?;

        let st = SafeTensors {
            params: self.params,
            device: self.device,
            dtype: self.dtype,
            token_output_stream: self.token_output_stream,
            config_path: self.config_path,
            model_safe_tensors: None,
        };

        Ok((st, model_var_builder))
    }

    /// Returns the inference parameters.
    pub fn get_parameters(&self) -> &Parameters {
        &self.params
    }

    /// SafeTensors generation with streaming: `on_chunk` receives accumulated generated text.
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
        #[inline]
        fn emit_stream(stream: &mut Option<&mut (dyn FnMut(&str) + Send)>, result: &str) {
            if let Some(cb) = stream.as_mut() {
                (*cb)(result);
            }
        }

        let mut result = String::new();

        let eos_token_ids = model.end_of_string_token_ids();

        let eos_token_ids = if eos_token_ids.is_empty() {
            match self
                .token_output_stream
                .token_to_id(model.end_of_string_token().as_str())
            {
                Some(token_id) => vec![token_id],
                None => return Err(Error::msg("Empty eos token found")),
            }
        } else {
            eos_token_ids
        };

        let mut tokens = self
            .token_output_stream
            .encode(prompt, true)
            .map_err(Error::msg)?
            .get_ids()
            .to_vec();

        if !silent {
            tracing::debug!("starting the inference loop");
            print!("{prompt}");
        }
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

        let mut start_gen = std::time::Instant::now();
        let mut index_pos = 0;
        let mut token_generated = 0;
        for index in 0..self.params.sample_len {
            let (context_size, context_index) = if model.use_kv_cache() && index > 0 {
                (1, index_pos)
            } else {
                (tokens.len(), 0)
            };
            if index == 1 {
                start_gen = std::time::Instant::now()
            }
            let ctxt = &tokens[tokens.len().saturating_sub(context_size)..];
            let input = Tensor::new(ctxt, &self.device)?.unsqueeze(0)?;
            let logits = model.forward(&input, context_index, None)?;
            let logits = logits.squeeze(0)?;
            let logits = if self.params.repeat_penalty == 1. {
                logits
            } else {
                let start_at = tokens.len().saturating_sub(self.params.repeat_last_n);
                candle_transformers::utils::apply_repeat_penalty(
                    &logits,
                    self.params.repeat_penalty,
                    &tokens[start_at..],
                )?
            };
            index_pos += ctxt.len();

            let next_token = logits_processor.sample(&logits)?;
            token_generated += 1;
            tokens.push(next_token);

            match eos_token_ids.len() {
                1 => {
                    if next_token == eos_token_ids[0] {
                        break;
                    }
                }
                2.. => {
                    if eos_token_ids.contains(&next_token) {
                        break;
                    }
                }
                _ => {}
            }

            if let Some(t) = self.token_output_stream.next_token(next_token)? {
                result.push_str(t.as_str());
                if !silent {
                    print!("{t}");
                }
                std::io::stdout().flush()?;
                emit_stream(&mut stream, result.as_str());
            }
        }
        if let Some(rest) = self.token_output_stream.decode_rest().map_err(Error::msg)? {
            result.push_str(rest.as_str());
            if !silent {
                print!("{rest}");
            }
            emit_stream(&mut stream, result.as_str());
        }
        let dt = start_gen.elapsed();

        if !silent {
            tracing::debug!(
                "{} tokens generated ({} token/s)",
                token_generated,
                (token_generated - 1) as f64 / dt.as_secs_f64(),
            );
        }

        Ok(ModelResponse::from_string(prompt.to_owned(), result))
    }
}

impl ModelImplementation for SafeTensors<'_> {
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
