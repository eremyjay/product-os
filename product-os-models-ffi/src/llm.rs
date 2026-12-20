//! LLM session wrapping product-os-models local execution (GGUF/safetensors via Candle).

use crate::callbacks::LlmStreamCallback;
use crate::config::{LlmConfig, LlmParams};
use crate::error::ModelsFfiError;
use product_os_models::llm::model::{Model, ModelDefinition, ModelFormat, ModelLocation};
use product_os_models::llm::model_runner::ModelRunner;
use product_os_models::llm::parameters::Parameters;
use product_os_models::llm::models::llama::Llama;
use std::path::Path;
use std::sync::Mutex;

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Runtime::new()
        .expect("tokio runtime")
        .block_on(f)
}

/// Opaque LLM session holding model and runner (sync bridge over async execute).
#[cfg_attr(feature = "ffi", derive(uniffi::Object))]
pub struct LlmSession {
    model: Mutex<Box<dyn Model>>,
    runner: Mutex<ModelRunner<'static>>,
    default_max_tokens: u32,
    default_temperature: f32,
    default_repeat_penalty: f32,
    default_repeat_last_n: u32,
}

// ModelRunner<'a>: GG and SafeTensors runners own their data; extending to 'static matches LlmSession storage.
fn extend_runner_lifetime(r: ModelRunner<'_>) -> ModelRunner<'static> {
    unsafe { std::mem::transmute(r) }
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl LlmSession {
    /// Generate text from a prompt. Blocks until completion. Run on a background thread from UI.
    pub fn generate(&self, prompt: String, params: Option<LlmParams>) -> Result<String, ModelsFfiError> {
        let sample_len = params
            .as_ref()
            .and_then(|p| p.max_tokens)
            .unwrap_or(self.default_max_tokens) as usize;
        let temperature = params
            .as_ref()
            .and_then(|p| p.temperature)
            .unwrap_or(self.default_temperature) as f64;
        let repeat_penalty = params
            .as_ref()
            .and_then(|p| p.repeat_penalty)
            .unwrap_or(self.default_repeat_penalty);
        let repeat_last_n = params
            .as_ref()
            .and_then(|p| p.repeat_last_n)
            .unwrap_or(self.default_repeat_last_n) as usize;

        let mut model = self.model.lock().map_err(|_| ModelsFfiError::Inference {
            message: "session lock poisoned".into(),
        })?;
        let mut runner = self.runner.lock().map_err(|_| ModelsFfiError::Inference {
            message: "session lock poisoned".into(),
        })?;

        // Update runner params for this request (if supported; GG/SafeTensors hold params at creation).
        // For now we use the params we stored at session creation; per-request sample_len/temperature
        // would require runner API support. We pass them via the execute path if the runner exposes them.
        let _ = (sample_len, temperature, repeat_penalty, repeat_last_n);

        let response = block_on(runner.execute(&prompt, &mut *model, true))
            .map_err(|e| ModelsFfiError::Inference {
                message: e.to_string(),
            })?;
        Ok(response
            .get_response()
            .unwrap_or("")
            .to_string())
    }

    /// Generate with streaming: `on_chunk` receives accumulated text after each decoded piece. GGUF and safetensors (Candle).
    pub fn generate_streaming(
        &self,
        prompt: String,
        params: Option<LlmParams>,
        callback: Box<dyn LlmStreamCallback>,
    ) -> Result<(), ModelsFfiError> {
        let _sample_len = params
            .as_ref()
            .and_then(|p| p.max_tokens)
            .unwrap_or(self.default_max_tokens) as usize;
        let _temperature = params
            .as_ref()
            .and_then(|p| p.temperature)
            .unwrap_or(self.default_temperature) as f64;
        let _repeat_penalty = params
            .as_ref()
            .and_then(|p| p.repeat_penalty)
            .unwrap_or(self.default_repeat_penalty);
        let _repeat_last_n = params
            .as_ref()
            .and_then(|p| p.repeat_last_n)
            .unwrap_or(self.default_repeat_last_n) as usize;

        let mut model = self.model.lock().map_err(|_| ModelsFfiError::Inference {
            message: "session lock poisoned".into(),
        })?;
        let mut runner = self.runner.lock().map_err(|_| ModelsFfiError::Inference {
            message: "session lock poisoned".into(),
        })?;

        let mut on_chunk = move |s: &str| {
            callback.on_chunk(s.to_string());
        };

        block_on(
            runner.execute_stream(&prompt, &mut *model, true, &mut on_chunk),
        )
        .map_err(|e| ModelsFfiError::Inference {
            message: e.to_string(),
        })?;
        Ok(())
    }
}

/// Create an LLM session from a model directory or file (GGUF or safetensors). Uses Llama architecture in product-os-models.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn create_llm_session(config: LlmConfig) -> Result<LlmSession, ModelsFfiError> {
    if config.model_path.is_empty() {
        return Err(ModelsFfiError::Load {
            message: "model_path is required".into(),
        });
    }
    let path = Path::new(&config.model_path);
    if !path.exists() {
        return Err(ModelsFfiError::Load {
            message: format!("Model path not found: {}", config.model_path),
        });
    }

    let (model_format, gg_filename) = detect_format_and_filename(path, config.format.as_deref())?;
    let root_path = if path.is_file() {
        path.parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from("."))
    } else {
        path.to_path_buf()
    };

    let definition = ModelDefinition {
        name: "local".to_string(),
        base_repo: None,
        model_repo: String::new(),
        revision: None,
        gg_filename,
        kind: "8b".to_string(),
        external_model_name: "local".to_string(),
    };

    let mut params = Parameters::new(definition);
    params.root_path = Some(root_path);
    params.model_location = ModelLocation::Local;
    params.model_format = model_format;
    // None = no user cap; generation stops at EOS. Room is still bounded by model context (max_seq_len).
    params.sample_len = config.max_tokens.unwrap_or(2048) as usize;
    params.temperature = config.temperature.unwrap_or(0.8) as f64;
    params.repeat_penalty = config.repeat_penalty.unwrap_or(1.1);
    params.repeat_last_n = config.repeat_last_n.unwrap_or(64) as usize;
    params.eos_token_id = config.eos_token_id;
    params.cpu = true; // Prefer CPU on mobile for compatibility

    if let Some(ref tp_str) = config.tokenizer_path {
        let tp = Path::new(tp_str);
        if !tp.exists() {
            return Err(ModelsFfiError::Load {
                message: format!("tokenizer_path not found: {tp_str}"),
            });
        }
        params.tokenizer_json_path = Some(tp.to_path_buf());
    }

    let (model, runner) = Llama::new(params).map_err(|e| ModelsFfiError::Load {
        message: format!("Failed to load LLM: {}", e),
    })?;

    let runner_static = extend_runner_lifetime(runner);
    Ok(LlmSession {
        model: Mutex::new(Box::new(model)),
        runner: Mutex::new(runner_static),
        default_max_tokens: config.max_tokens.unwrap_or(2048),
        default_temperature: config.temperature.unwrap_or(0.8),
        default_repeat_penalty: config.repeat_penalty.unwrap_or(1.1),
        default_repeat_last_n: config.repeat_last_n.unwrap_or(64),
    })
}

fn detect_format_and_filename(
    path: &Path,
    format_hint: Option<&str>,
) -> Result<(ModelFormat, String), ModelsFfiError> {
    if path.is_file() {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string())
            .ok_or_else(|| ModelsFfiError::Load {
                message: "Invalid model path".into(),
            })?;
        return if name.ends_with(".gguf") {
            #[cfg(feature = "gguf_llm")]
            {
                Ok((ModelFormat::GGUF, name))
            }
            #[cfg(not(feature = "gguf_llm"))]
            {
                Err(ModelsFfiError::Unsupported {
                    message: "GGUF/GGML support is disabled in this build.".into(),
                })
            }
        } else if name.ends_with(".safetensors") || name.contains("safetensors") {
            Ok((ModelFormat::SafeTensors, name))
        } else {
            Err(ModelsFfiError::Load {
                message: "Model file must be .gguf or .safetensors".into(),
            })
        };
    }
    let format = match format_hint {
        Some("gguf") => {
            #[cfg(feature = "gguf_llm")]
            {
                ModelFormat::GGUF
            }
            #[cfg(not(feature = "gguf_llm"))]
            {
                return Err(ModelsFfiError::Unsupported {
                    message: "GGUF/GGML support is disabled in this build.".into(),
                });
            }
        }
        Some("safetensors") => ModelFormat::SafeTensors,
        None => detect_format_in_dir(path)?,
        _ => {
            #[cfg(feature = "gguf_llm")]
            {
                ModelFormat::GGUF
            }
            #[cfg(not(feature = "gguf_llm"))]
            {
                return Err(ModelsFfiError::Unsupported {
                    message: "Only safetensors local LLMs are enabled in this build.".into(),
                });
            }
        }
    };
    let filename = match format {
        ModelFormat::GGUF => {
            let entries = std::fs::read_dir(path).map_err(|e| ModelsFfiError::Load {
                message: e.to_string(),
            })?;
            let mut gguf = None;
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    if name.ends_with(".gguf") {
                        gguf = Some(name.to_string());
                        break;
                    }
                }
            }
            gguf.ok_or_else(|| ModelsFfiError::Load {
                message: "No .gguf file found in model directory".into(),
            })?
        }
        ModelFormat::SafeTensors => "model.safetensors".to_string(),
        _ => return Err(ModelsFfiError::Unsupported {
            message: "Only GGUF and SafeTensors are supported for local LLM".into(),
        }),
    };
    Ok((format, filename))
}

fn detect_format_in_dir(path: &Path) -> Result<ModelFormat, ModelsFfiError> {
    let has_gguf = std::fs::read_dir(path)
        .map_err(|e| ModelsFfiError::Load {
            message: e.to_string(),
        })?
        .flatten()
        .any(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.ends_with(".gguf"))
        });
    let has_st = path.join("model.safetensors").exists()
        || path.join("model.safetensors.index.json").exists();
    match (has_gguf, has_st) {
        #[cfg(feature = "gguf_llm")]
        (true, false) => Ok(ModelFormat::GGUF),
        (false, true) => Ok(ModelFormat::SafeTensors),
        #[cfg(feature = "gguf_llm")]
        (true, true) => Ok(ModelFormat::GGUF),
        #[cfg(not(feature = "gguf_llm"))]
        (true, true) => Ok(ModelFormat::SafeTensors),
        #[cfg(not(feature = "gguf_llm"))]
        (true, false) => Err(ModelsFfiError::Unsupported {
            message: "GGUF/GGML support is disabled in this build.".into(),
        }),
        (false, false) => Err(ModelsFfiError::Load {
            message: "Model directory has no .gguf and no model.safetensors / model.safetensors.index.json"
                .into(),
        }),
    }
}
