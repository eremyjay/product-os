#[cfg(feature = "llm-api")]
use crate::llm::backends::ollama::Ollama;
#[cfg(feature = "gguf_llm")]
use crate::llm::local::gg::GG;
use crate::llm::local::safetensors::SafeTensors;
use crate::llm::model::{Model, ModelFormat};
use crate::llm::model_runner::ModelRunner;
use crate::llm::parameters::Parameters;
use candle_core::{Error, Tensor};
use candle_transformers::models::llama::Llama as LlamaModel;
use candle_transformers::models::llama::{Cache, Config, LlamaConfig, LlamaEosToks};
#[cfg(feature = "gguf_llm")]
use candle_transformers::models::quantized_llama::ModelWeights as LlamaQ;
use std::io::Write;

enum Prompt {
    Interactive,
    Chat,
    One(String),
}

/// Llama-family model implementation (GGUF, GGML, SafeTensors, Ollama).
pub struct Llama {
    params: Parameters,
    #[cfg(feature = "gguf_llm")]
    model_weights_quantized: Option<LlamaQ>,
    model_safe_tensors: Option<LlamaModel>,
    config_safe_tensors: Option<Config>,
    cache_safe_tensors: Option<Cache>,
}

impl Llama {
    /// Creates a Llama model and runner from the given parameters.
    pub fn new<'a>(params: Parameters) -> Result<(Self, ModelRunner<'a>), Error> {
        match params.model_format {
            #[cfg(feature = "gguf_llm")]
            ModelFormat::GGUF | ModelFormat::GGML => {
                #[cfg(feature = "cuda")]
                {
                    candle_core::quantized::cuda::set_force_dmmv(params.force_dmmv);
                    candle_core::cuda::set_gemm_reduced_precision_f16(true);
                    candle_core::cuda::set_gemm_reduced_precision_bf16(true);
                }

                match GG::new(params.to_owned()).map_err(|e| Error::msg(e.to_string())) {
                    Ok(gg) => {
                        match params.model_format {
                            ModelFormat::GGUF => {
                                let (gg, content) = gg.use_gguf_model().map_err(|e| Error::msg(e.to_string()))?;
                                match gg.get_model_file().map_err(|e| Error::msg(e.to_string())) {
                                    Ok(mut file) => {
                                        let model_weights = LlamaQ::from_gguf(content, &mut file, gg.get_device())?;

                                        tracing::info!("Ready for prompts...");

                                        Ok((Self {
                                            params,
                                            model_weights_quantized: Some(model_weights),
                                            model_safe_tensors: None,
                                            config_safe_tensors: None,
                                            cache_safe_tensors: None,
                                        }, ModelRunner::GG(gg)))
                                    }
                                    Err(e) => Err(Error::msg(e.to_string()))
                                }
                            }
                            ModelFormat::GGML => {
                                let gqa = params.gqa.unwrap_or(1);
                                /*
                                let default_gqa = match args.which {
                                    Which::L7b | Which::L13b | Which::L7bChat | Which::L13bChat | Which::L7bCode | Which::L13bCode
                                    | Which::L34bCode | Which::Leo7b | Which::Leo13b | Which::L8b | Which::SmolLM2_1BInstruct | Which::SmolLM2_360MInstruct
                                    | Which::DeepseekR1Llama8b | Which::Phi3 => 1,
                                    Which::Mixtral | Which::MixtralInstruct | Which::Mistral7b | Which::Mistral7bInstruct
                                    | Which::Mistral7bInstructV02 | Which::Zephyr7bAlpha | Which::Zephyr7bBeta | Which::L70b
                                    | Which::L70bChat | Which::OpenChat35 | Which::Starling7bAlpha => 8,
                                };
                                 */

                                let (gg, content) = gg.use_ggml_model().map_err(|e| Error::msg(e.to_string()))?;
                                let model_weights = LlamaQ::from_ggml(content, gqa)?;

                                tracing::info!("Ready for prompts...");

                                Ok((Self {
                                    params,
                                    model_weights_quantized: Some(model_weights),
                                    model_safe_tensors: None,
                                    config_safe_tensors: None,
                                    cache_safe_tensors: None,
                                }, ModelRunner::GG(gg)))
                            }
                            _ => Err(Error::msg("Invalid model format for GGXX")),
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
                        let config: LlamaConfig = serde_json::from_slice(&std::fs::read(st.get_config_path())?).map_err(Error::msg)?;
                        let config = config.into_config(params.use_flash_attn);

                        let cache = Cache::new(!params.no_kv_cache, st.get_dtype().to_owned(), &config, st.get_device())?;
                        let (st, vb) = st.use_safe_tensors_model().map_err(|e| Error::msg(e.to_string()))?;

                        let model = candle_transformers::models::llama::Llama::load(vb, &config)?;

                        Ok((Self {
                            params,
                            #[cfg(feature = "gguf_llm")]
                            model_weights_quantized: None,
                            model_safe_tensors: Some(model),
                            config_safe_tensors: Some(config),
                            cache_safe_tensors: Some(cache)
                        }, ModelRunner::SafeTensors(st)))
                    }
                    Err(e) => Err(Error::msg(e.to_string()))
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
                                cache_safe_tensors: None,
                            }, ModelRunner::Burn(backend)))
                        }
                        Err(e) => Err(e)
                    }
                }
                #[cfg(not(feature = "burn-backend"))]
                {
                    Err(Error::msg("Burn backend not enabled. Enable the 'burn-backend' feature flag to use this format."))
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
                    cache_safe_tensors: None,
                }, ModelRunner::Ollama(ol)))
            }
            #[cfg(not(feature = "llm-api"))]
            ModelFormat::Ollama => {
                Err(Error::msg("Ollama backend requires the `llm-api` feature"))
            }
            ModelFormat::VLlm | ModelFormat::SGLang | ModelFormat::Max => {
                Err(Error::msg("Llama model does not support remote HTTP chat API execution. Use ModelRunner directly with vLLM/SGLang/MAX."))
            }
            #[cfg(feature = "llm-cli")]
            ModelFormat::CodexCli | ModelFormat::ClaudeCli | ModelFormat::CursorCli => {
                Err(Error::msg("Llama model does not support CLI backends. Use ModelRunner directly."))
            }
        }
    }
}

impl Model for Llama {
    fn forward(
        &mut self,
        input: &Tensor,
        context_index: usize,
        _: Option<&Tensor>,
    ) -> Result<Tensor, Error> {
        match self.params.model_format {
            #[cfg(feature = "gguf_llm")]
            ModelFormat::GGUF | ModelFormat::GGML => match &mut self.model_weights_quantized {
                Some(model) => model.forward(input, context_index),
                None => Err(Error::msg("Llama model weights not provided")),
            },
            #[cfg(not(feature = "gguf_llm"))]
            ModelFormat::GGUF | ModelFormat::GGML => Err(Error::msg(
                "GGUF/GGML support is disabled. Rebuild with the `gguf_llm` feature to enable it.",
            )),
            ModelFormat::SafeTensors => match &mut self.model_safe_tensors {
                Some(ref mut model) => match &mut self.cache_safe_tensors {
                    Some(ref mut cache) => model.forward(input, context_index, cache),
                    None => Err(Error::msg("Llama model weights not provided")),
                },
                None => Err(Error::msg("Llama model weights not provided")),
            },
            _ => Err(Error::msg("Unsupported model format")),
        }
    }

    fn format_input(&self, prompt: &str) -> String {
        let prompt = match self.params.prompt_type.as_deref() {
            Some("chat") => Prompt::Chat,
            Some("interactive") => Prompt::Interactive,
            Some(s) => Prompt::One(s.to_string()),
            None => Prompt::One(prompt.to_string()),
        };

        let prompt_str = match &prompt {
            Prompt::One(prompt) => prompt.clone(),
            Prompt::Interactive | Prompt::Chat => {
                let _is_interactive = matches!(prompt, Prompt::Interactive);
                print!("> ");
                let _ = std::io::stdout().flush().map_err(Error::msg);
                let mut prompt = String::new();
                let _ = std::io::stdin().read_line(&mut prompt).map_err(Error::msg);
                if prompt.ends_with('\n') {
                    prompt.pop();
                    if prompt.ends_with('\r') {
                        prompt.pop();
                    }
                }

                let prompt = match self.params.model_definition.kind.to_lowercase().as_str() {
                    "r1" => format!("<｜User｜>{prompt}<｜Assistant｜>"),
                    _ => prompt,
                };

                prompt
            }
        };

        prompt_str
    }

    fn end_of_string_token(&self) -> String {
        let eos_token = match self.params.model_definition.kind.to_lowercase().as_str() {
            "smol" => "<|endoftext|>",
            "8b" => "<|end_of_text|>",
            "r1" => "<｜end▁of▁sentence｜>",
            _ => "</s>",
        };

        eos_token.to_string()
    }

    fn end_of_string_token_ids(&self) -> Vec<u32> {
        match &self.config_safe_tensors {
            Some(config) => match &config.eos_token_id {
                None => vec![],
                Some(eos) => match eos {
                    LlamaEosToks::Single(v) => vec![v.to_owned()],
                    LlamaEosToks::Multiple(v) => v.to_owned(),
                },
            },
            None => vec![],
        }
    }

    fn use_kv_cache(&self) -> bool {
        match &self.cache_safe_tensors {
            Some(cache) => cache.use_kv_cache,
            None => false,
        }
    }
}
