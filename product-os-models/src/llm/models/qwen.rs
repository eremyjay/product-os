use candle_core::{Error, Tensor};
#[cfg(feature = "gguf_llm")]
use candle_transformers::models::quantized_qwen2::ModelWeights as Qwen2Q;
use candle_transformers::models::qwen2::{Config, Model as Qwen2};

#[cfg(feature = "llm-api")]
use crate::llm::backends::ollama::Ollama;
#[cfg(feature = "gguf_llm")]
use crate::llm::local::gg::GG;
use crate::llm::local::safetensors::SafeTensors;
use crate::llm::model::{Model, ModelFormat};
use crate::llm::model_runner::ModelRunner;
use crate::llm::parameters::Parameters;

/// Qwen-family model implementation (GGUF, SafeTensors, Ollama).
pub struct Qwen {
    params: Parameters,
    #[cfg(feature = "gguf_llm")]
    model_weights_quantized: Option<Qwen2Q>,
    model_safe_tensors: Option<Qwen2>,
    #[allow(dead_code)]
    config_safe_tensors: Option<Config>,
}

impl Qwen {
    /// Creates a Qwen model and runner from the given parameters.
    pub fn new<'a>(params: Parameters) -> Result<(Self, ModelRunner<'a>), Error> {
        match params.model_format {
            #[cfg(feature = "gguf_llm")]
            ModelFormat::GGUF | ModelFormat::GGML => {
                match GG::new(params.to_owned()).map_err(|e| Error::msg(e.to_string())) {
                    Ok(gg) => {
                        let (gg, content) = gg.use_gguf_model().map_err(|e| Error::msg(e.to_string()))?;
                        match gg.get_model_file().map_err(|e| Error::msg(e.to_string())) {
                            Ok(mut file) => {
                                match params.model_format {
                                    ModelFormat::GGUF => {
                                        let model_weights = Qwen2Q::from_gguf(content, &mut file, gg.get_device())?;

                                        tracing::info!("Ready for prompts...");

                                        Ok((Self {
                                            params,
                                            model_weights_quantized: Some(model_weights),
                                            model_safe_tensors: None,
                                            config_safe_tensors: None,
                                        }, ModelRunner::GG(gg)))
                                    }
                                    _ => Err(Error::msg("Invalid model format for Qwen GG")),
                                }
                            }
                            Err(e) => Err(Error::msg(e.to_string()))
                        }
                    }
                    Err(e) => Err(e)
                }

            }
            #[cfg(not(feature = "gguf_llm"))]
            ModelFormat::GGUF | ModelFormat::GGML => Err(Error::msg(
                "GGUF/GGML support is disabled. Rebuild with the `gguf_llm` feature to enable it.",
            )),
            ModelFormat::SafeTensors => {
                match SafeTensors::new(params.to_owned()).map_err(|e| Error::msg(e.to_string())) {
                    Ok(st) => {
                        let config: Config = serde_json::from_slice(&std::fs::read(st.get_config_path())?).map_err(Error::msg)?;

                        let (st, vb) = st.use_safe_tensors_model().map_err(|e| Error::msg(e.to_string()))?;

                        let model = Qwen2::new(&config, vb)?;

                        Ok((Self {
                            params,
                            #[cfg(feature = "gguf_llm")]
                            model_weights_quantized: None,
                            model_safe_tensors: Some(model),
                            config_safe_tensors: Some(config),
                        }, ModelRunner::SafeTensors(st)))
                    }
                    Err(e) => Err(e)
                }
            }
            ModelFormat::Burn => {
                #[cfg(feature = "burn-backend")]
                {
                    use crate::llm::local::burn_backend::BurnBackend;
                    use burn::backend::NdArray;

                    match BurnBackend::<NdArray>::new(params.to_owned()) {
                        Ok(backend) => {
                            Ok((Self {
                                params,
                                #[cfg(feature = "gguf_llm")]
                                model_weights_quantized: None,
                                model_safe_tensors: None,
                                config_safe_tensors: None,
                            }, ModelRunner::Burn(backend)))
                        }
                        Err(e) => Err(Error::msg(format!("Burn backend init failed for Qwen: {e}")))
                    }
                }
                #[cfg(not(feature = "burn-backend"))]
                {
                    Err(Error::msg("Burn backend requires the `burn-backend` feature"))
                }
            }
            #[cfg(feature = "llm-api")]
            ModelFormat::Ollama => {
                let ol = Ollama::new(params.to_owned());
                Ok((Self {
                    params,
                    #[cfg(feature = "gguf_llm")]
                    model_weights_quantized: None,
                    model_safe_tensors: None,
                    config_safe_tensors: None,
                }, ModelRunner::Ollama(ol)))
            }
            #[cfg(not(feature = "llm-api"))]
            ModelFormat::Ollama => {
                Err(Error::msg("Ollama backend requires the `llm-api` feature"))
            }
            ModelFormat::VLlm | ModelFormat::SGLang | ModelFormat::Max => {
                Err(Error::msg("Qwen model does not support remote HTTP chat API execution. Use ModelRunner directly with vLLM/SGLang/MAX."))
            }
            #[cfg(feature = "llm-cli")]
            ModelFormat::CodexCli | ModelFormat::ClaudeCli | ModelFormat::CursorCli => {
                Err(Error::msg("Qwen model does not support CLI backends. Use ModelRunner directly."))
            }
        }
    }
}

impl Model for Qwen {
    fn forward(
        &mut self,
        xs: &Tensor,
        index_pos: usize,
        attn_mask: Option<&Tensor>,
    ) -> Result<Tensor, Error> {
        match self.params.model_format {
            #[cfg(feature = "gguf_llm")]
            ModelFormat::GGUF | ModelFormat::GGML => match &mut self.model_weights_quantized {
                None => Err(Error::msg("Model weights not provided")),
                Some(ref mut model_weights) => model_weights.forward(xs, index_pos),
            },
            #[cfg(not(feature = "gguf_llm"))]
            ModelFormat::GGUF | ModelFormat::GGML => Err(Error::msg(
                "GGUF/GGML support is disabled. Rebuild with the `gguf_llm` feature to enable it.",
            )),
            ModelFormat::SafeTensors => match &mut self.model_safe_tensors {
                Some(ref mut model) => model.forward(xs, index_pos, attn_mask),
                None => Err(Error::msg("Model weights not provided")),
            },
            _ => Err(Error::msg("Unsupported model format")),
        }
    }

    fn format_input(&self, prompt: &str) -> String {
        let prompt_str = match self.params.model_definition.kind.to_lowercase().as_str() {
            "deepseek" => format!("<｜User｜>{prompt}<｜Assistant｜>"),
            _ => format!("<|im_start|>user\n{prompt}<|im_end|>\n<|im_start|>assistant\n"),
        };

        prompt_str
    }

    fn end_of_string_token(&self) -> String {
        match self.params.model_definition.kind.to_lowercase().as_str() {
            "deepseek" => String::from("<｜end▁of▁sentence｜>"),
            _ => String::from("<|im_end|>"),
        }
    }

    fn end_of_string_token_ids(&self) -> Vec<u32> {
        // Qwen2's candle Config does not carry eos_token_id;
        // the tokenizer handles EOS detection via end_of_string_token().
        vec![]
    }
}
