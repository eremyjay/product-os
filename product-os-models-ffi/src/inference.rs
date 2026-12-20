//! Inference sessions: ONNX Runtime (`inference_onnx`) and/or classical (`inference_classical`) and/or Burn JSON (`inference_burn`).

use crate::config::InferenceConfig;
use crate::error::ModelsFfiError;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[cfg(any(feature = "inference_classical", feature = "inference_burn"))]
use product_os_models::core::types::{ModelInput, ModelOutput};
#[cfg(any(feature = "inference_classical", feature = "inference_burn"))]
use product_os_models::inference::InferenceEngine;
#[cfg(feature = "inference_classical")]
use product_os_models::inference::ClassicalInferenceEngine;
#[cfg(feature = "inference_burn")]
use product_os_models::inference::BurnInferenceEngine;

#[cfg(feature = "inference_onnx")]
use ort::session::Session;
#[cfg(feature = "inference_onnx")]
use ort::value::Tensor;

/// JSON schema for ONNX predict input: named tensors with shape and float data.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InferenceInputJson {
    /// Optional: single tabular row (used as first input when model has one input).
    #[serde(default)]
    pub tabular: Option<Vec<f32>>,
    /// Named tensors: name -> { shape, data }.
    #[serde(default)]
    pub tensors: Option<HashMap<String, TensorSpec>>,
}

/// Shape and data for one tensor (ONNX path).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TensorSpec {
    /// Shape (e.g. [1, 3]).
    pub shape: Vec<usize>,
    /// Row-major float data (length must equal product of shape).
    pub data: Vec<f32>,
}

/// JSON schema for ONNX predict output: named tensors with data.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InferenceOutputJson {
    /// Output name -> float data (row-major).
    pub outputs: HashMap<String, Vec<f32>>,
}

/// Unified inference session (backend selected at creation via [`InferenceConfig::backend`]).
#[cfg_attr(feature = "ffi", derive(uniffi::Object))]
pub struct InferenceSession {
    inner: InferenceSessionInner,
}

enum InferenceSessionInner {
    #[cfg(feature = "inference_onnx")]
    Ort(Session),
    #[cfg(any(feature = "inference_classical", feature = "inference_burn"))]
    JsonEngine(Box<dyn InferenceEngine>),
}

fn normalize_backend(config: &InferenceConfig) -> String {
    let raw = config
        .backend
        .as_deref()
        .or(config.format.as_deref())
        .unwrap_or("onnx_runtime")
        .trim()
        .to_lowercase();
    match raw.as_str() {
        "onnx" => "onnx_runtime".to_string(),
        "core_ml" => "coreml".to_string(),
        "tensorflow_lite" => "tflite".to_string(),
        "classical" => "classical_json".to_string(),
        "burn" | "dl" => "burn_json".to_string(),
        _ => raw,
    }
}

#[cfg(feature = "inference_onnx")]
fn predict_ort(session: &Session, input_json: &str) -> Result<String, ModelsFfiError> {
    let input: InferenceInputJson = serde_json::from_str(input_json).map_err(|e| {
        ModelsFfiError::Inference {
            message: format!("Invalid input JSON: {}", e),
        }
    })?;

    let input_values: Vec<(String, ort::value::DynValue)> = if let Some(tabular) = input.tabular {
        if session.inputs.is_empty() {
            return Err(ModelsFfiError::Inference {
                message: "Model has no inputs".into(),
            });
        }
        let name = session.inputs[0].name.clone();
        let shape = vec![1, tabular.len()];
        let value = Tensor::<f32>::from_array((shape.clone(), tabular)).map_err(|e| {
            ModelsFfiError::Inference {
                message: format!("Failed to create input tensor: {}", e),
            }
        })?;
        vec![(name, value.into_dyn())]
    } else if let Some(tensors) = input.tensors {
        let mut vec = Vec::with_capacity(tensors.len());
        for (name, spec) in tensors {
            let value = Tensor::<f32>::from_array((spec.shape.clone(), spec.data)).map_err(|e| {
                ModelsFfiError::Inference {
                    message: format!("Failed to create tensor '{}': {}", name, e),
                }
            })?;
            vec.push((name, value.into_dyn()));
        }
        vec
    } else {
        return Err(ModelsFfiError::Inference {
            message: "input_json must contain 'tabular' or 'tensors' (ONNX backend)".into(),
        });
    };

    let outputs = session.run(input_values).map_err(|e| ModelsFfiError::Inference {
        message: format!("ONNX run failed: {}", e),
    })?;

    let mut out_map = HashMap::new();
    for (i, output) in session.outputs.iter().enumerate() {
        let value = &outputs[i];
        let (_, extracted) = value.try_extract_raw_tensor::<f32>().map_err(|e| {
            ModelsFfiError::Inference {
                message: format!(
                    "Output '{}' is not f32 or not CPU-accessible: {}",
                    output.name, e
                ),
            }
        })?;
        let floats: Vec<f32> = extracted.to_vec();
        out_map.insert(output.name.clone(), floats);
    }
    let out_json = InferenceOutputJson { outputs: out_map };
    serde_json::to_string(&out_json).map_err(|e| ModelsFfiError::Inference {
        message: format!("Failed to serialize output: {}", e),
    })
}

#[cfg(feature = "inference_classical")]
fn load_classical_engine(path: &str) -> Result<Box<dyn InferenceEngine>, ModelsFfiError> {
    let mut e = ClassicalInferenceEngine::new();
    e.load(path).map_err(|e| ModelsFfiError::Load {
        message: format!("Classical JSON load failed: {}", e),
    })?;
    Ok(Box::new(e))
}

#[cfg(feature = "inference_burn")]
fn load_burn_engine(path: &str) -> Result<Box<dyn InferenceEngine>, ModelsFfiError> {
    let mut e = BurnInferenceEngine::new();
    e.load(path).map_err(|e| ModelsFfiError::Load {
        message: format!("Burn JSON load failed: {}", e),
    })?;
    Ok(Box::new(e))
}

#[cfg(any(feature = "inference_classical", feature = "inference_burn"))]
fn predict_json(engine: &dyn InferenceEngine, input_json: &str) -> Result<String, ModelsFfiError> {
    let input: ModelInput = serde_json::from_str(input_json).map_err(|e| {
        ModelsFfiError::Inference {
            message: format!(
                "Invalid ModelInput JSON: {}. Expect serde form of ModelInput (e.g. {{\"Tabular\":[1.0,2.0]}}).",
                e
            ),
        }
    })?;
    let out: ModelOutput = engine.predict(input).map_err(|e| ModelsFfiError::Inference {
        message: e.to_string(),
    })?;
    serde_json::to_string(&out).map_err(|e| ModelsFfiError::Inference {
        message: format!("Failed to serialize ModelOutput: {}", e),
    })
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl InferenceSession {
    /// Run prediction. For **ONNX** (`onnx_runtime`): JSON with `tabular` or `tensors`. For **classical_json** / **burn_json**: JSON deserializable to `ModelInput` (serde externally tagged enum, e.g. `{"Tabular":[1.0,2.0]}`).
    pub fn predict(&self, input_json: String) -> Result<String, ModelsFfiError> {
        match &self.inner {
            #[cfg(feature = "inference_onnx")]
            InferenceSessionInner::Ort(session) => predict_ort(session, &input_json),
            #[cfg(any(feature = "inference_classical", feature = "inference_burn"))]
            InferenceSessionInner::JsonEngine(engine) => predict_json(engine.as_ref(), &input_json),
        }
    }
}

fn unsupported_inference_backend(backend: &str) -> ModelsFfiError {
    match backend {
        "onnx_runtime" => ModelsFfiError::Unsupported {
            message: "ONNX Runtime backend requires building product-os-models-ffi with feature inference_onnx"
                .into(),
        },
        "coreml" => ModelsFfiError::Unsupported {
            message: "CoreML inference is provided by the Apple-native mobile integration layer."
                .into(),
        },
        "tflite" => ModelsFfiError::Unsupported {
            message: "TensorFlow Lite inference is provided by the Android-native mobile integration layer."
                .into(),
        },
        "classical_json" => ModelsFfiError::Unsupported {
            message: "Classical JSON backend requires building with feature inference_classical".into(),
        },
        "burn_json" => ModelsFfiError::Unsupported {
            message: "Burn JSON backend requires building with feature inference_burn".into(),
        },
        _ => ModelsFfiError::Unsupported {
            message: format!(
                "Unknown inference backend '{}'. Use onnx_runtime, coreml, tflite, classical_json, or burn_json.",
                backend
            ),
        },
    }
}

/// Create an inference session. Set [`InferenceConfig::backend`] to `onnx_runtime` (default), `classical_json`, or `burn_json`.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn create_inference_session(config: InferenceConfig) -> Result<InferenceSession, ModelsFfiError> {
    #[cfg(not(any(
        feature = "inference_onnx",
        feature = "inference_classical",
        feature = "inference_burn"
    )))]
    {
        let _ = config;
        return Err(ModelsFfiError::Unsupported {
            message: "No inference backend enabled (inference_onnx, inference_classical, inference_burn)"
                .into(),
        });
    }

    if config.model_path.is_empty() {
        return Err(ModelsFfiError::Load {
            message: "model_path is required".into(),
        });
    }
    let path = std::path::Path::new(&config.model_path);
    if !path.exists() {
        return Err(ModelsFfiError::Load {
            message: format!("Model path not found: {}", config.model_path),
        });
    }

    let backend = normalize_backend(&config);

    #[cfg(feature = "inference_onnx")]
    if backend == "onnx_runtime" {
        let session = Session::builder()
            .map_err(|e| ModelsFfiError::Load {
                message: format!("Session builder failed: {}", e),
            })?
            .commit_from_file(path)
            .map_err(|e| ModelsFfiError::Load {
                message: format!("Failed to load ONNX model: {}", e),
            })?;
        return Ok(InferenceSession {
            inner: InferenceSessionInner::Ort(session),
        });
    }

    #[cfg(feature = "inference_classical")]
    if backend == "classical_json" {
        let engine = load_classical_engine(&config.model_path)?;
        return Ok(InferenceSession {
            inner: InferenceSessionInner::JsonEngine(engine),
        });
    }

    #[cfg(feature = "inference_burn")]
    if backend == "burn_json" {
        let engine = load_burn_engine(&config.model_path)?;
        return Ok(InferenceSession {
            inner: InferenceSessionInner::JsonEngine(engine),
        });
    }

    Err(unsupported_inference_backend(&backend))
}
