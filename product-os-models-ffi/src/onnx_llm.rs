//! ONNX Runtime decoder LLM (ORT GenAI-style graphs: `past_key_values` / `present`, `logits`).
//!
//! Tested with [onnx-community/TinyLlama-1.1B-Chat-v1.0-ONNX](https://huggingface.co/onnx-community/TinyLlama-1.1B-Chat-v1.0-ONNX)
//! (`model_fp16.onnx` + `model_fp16.onnx_data`). Legacy `model.onnx` in the model dir is still accepted.

use crate::callbacks::LlmStreamCallback;
use crate::config::{LlmParams, OnnxLlmConfig};
use crate::error::ModelsFfiError;
use half::f16;
use ort::memory::Allocator;
use ort::session::{Input, Session};
use ort::tensor::TensorElementType;
use ort::value::{DynValue, Tensor, ValueType};
use ort::AsPointer;
use rand::Rng;
use std::collections::HashMap;
use std::ffi::CStr;
use std::ptr::NonNull;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tokenizers::Tokenizer;

/// Opaque ONNX decoder session (TinyLlama-style export with KV cache).
#[cfg_attr(feature = "ffi", derive(uniffi::Object))]
pub struct OnnxLlmSession {
    session: Mutex<Session>,
    tokenizer: Tokenizer,
    layers: Vec<u32>,
    default_max_tokens: u32,
    default_temperature: f32,
    eos_token_id: u32,
}

fn ort_err(e: ort::Error) -> ModelsFfiError {
    ModelsFfiError::Inference {
        message: e.to_string(),
    }
}

fn load_err(msg: impl Into<String>) -> ModelsFfiError {
    ModelsFfiError::Load {
        message: msg.into(),
    }
}

/// Discover transformer layers from `past_key_values.{i}.key` input names.
fn discover_layers(session: &Session) -> Result<Vec<u32>, ModelsFfiError> {
    let mut layers = Vec::new();
    for inp in &session.inputs {
        let Some(rest) = inp.name.strip_prefix("past_key_values.") else {
            continue;
        };
        let Some((idx, tail)) = rest.split_once('.') else {
            continue;
        };
        if tail == "key" {
            if let Ok(i) = idx.parse::<u32>() {
                layers.push(i);
            }
        }
    }
    layers.sort_unstable();
    layers.dedup();
    if layers.is_empty() {
        return Err(load_err(
            "No past_key_values.N.key inputs found; expected ORT GenAI-style decoder ONNX",
        ));
    }
    Ok(layers)
}

fn input_by_name<'a>(session: &'a Session, name: &str) -> Result<&'a Input, ModelsFfiError> {
    session
        .inputs
        .iter()
        .find(|i| i.name == name)
        .ok_or_else(|| load_err(format!("Missing ONNX input: {}", name)))
}

fn ids_element_type(session: &Session) -> Result<TensorElementType, ModelsFfiError> {
    let inp = input_by_name(session, "input_ids")?;
    let ValueType::Tensor { ty, .. } = &inp.input_type else {
        return Err(load_err("input_ids is not a tensor"));
    };
    match ty {
        TensorElementType::Int64 | TensorElementType::Int32 => Ok(*ty),
        _ => Err(load_err(format!(
            "Unsupported input_ids element type: {:?}",
            ty
        ))),
    }
}

/// Shape for KV tensors with dynamic sequence axis (axis 2 in [batch, heads, seq, dim]).
fn kv_tensor_shape(inp: &Input, past_seq: usize) -> Result<Vec<usize>, ModelsFfiError> {
    let ValueType::Tensor { dimensions, .. } = &inp.input_type else {
        return Err(load_err(format!("{} is not a tensor", inp.name)));
    };
    if dimensions.len() != 4 {
        return Err(load_err(format!(
            "Expected 4D KV tensor {}, got {} dims",
            inp.name,
            dimensions.len()
        )));
    }
    let mut shape = Vec::with_capacity(4);
    for (i, &d) in dimensions.iter().enumerate() {
        if d > 0 {
            shape.push(d as usize);
        } else if i == 2 {
            shape.push(past_seq);
        } else if i == 0 {
            shape.push(1);
        } else {
            return Err(load_err(format!(
                "Cannot infer dynamic axis {} for tensor {}",
                i, inp.name
            )));
        }
    }
    Ok(shape)
}

/// ORT allows 0-sized axes (empty KV past on prefill); `ort::Tensor::from_array` rejects dim < 1.
fn tensor_fill_zeros(elem: TensorElementType, shape: &[usize]) -> Result<DynValue, ModelsFfiError> {
    let n: usize = shape.iter().product();
    if n == 0 {
        return empty_tensor_ort(elem, shape);
    }
    match elem {
        TensorElementType::Float16 => {
            let z = f16::from_f32(0.0);
            let v: Vec<f16> = vec![z; n];
            let t = Tensor::from_array((shape.to_vec(), v)).map_err(ort_err)?;
            Ok(t.into_dyn())
        }
        TensorElementType::Float32 => {
            let v: Vec<f32> = vec![0.0; n];
            let t = Tensor::from_array((shape.to_vec(), v)).map_err(ort_err)?;
            Ok(t.into_dyn())
        }
        _ => Err(load_err(format!(
            "Unsupported KV element type for zeros: {:?}",
            elem
        ))),
    }
}

fn release_ort_status(status: *mut ort::sys::OrtStatus) -> String {
    unsafe {
        let api = ort::api();
        let raw = api.GetErrorMessage.expect("GetErrorMessage")(status);
        let msg = CStr::from_ptr(raw).to_string_lossy().into_owned();
        api.ReleaseStatus.expect("ReleaseStatus")(status);
        msg
    }
}

/// Allocate an empty tensor (some dimension may be 0) via the ORT C API.
fn empty_tensor_ort(elem: TensorElementType, shape: &[usize]) -> Result<DynValue, ModelsFfiError> {
    let onnx_ty: ort::sys::ONNXTensorElementDataType = elem.into();
    let shape_i64: Vec<i64> = shape.iter().map(|&d| d as i64).collect();
    let mut value_ptr: *mut ort::sys::OrtValue = std::ptr::null_mut();
    let create = ort::api()
        .CreateTensorAsOrtValue
        .expect("CreateTensorAsOrtValue");
    let status = unsafe {
        create(
            Allocator::default().ptr().cast_mut(),
            shape_i64.as_ptr(),
            shape_i64.len(),
            onnx_ty,
            &mut value_ptr,
        )
    };
    if !status.is_null() {
        let msg = release_ort_status(status);
        return Err(ModelsFfiError::Inference {
            message: format!("CreateTensorAsOrtValue (empty KV): {msg}"),
        });
    }
    let Some(nn) = NonNull::new(value_ptr) else {
        return Err(ModelsFfiError::Inference {
            message: "CreateTensorAsOrtValue returned null value".into(),
        });
    };
    let v: DynValue = unsafe {
        match elem {
            TensorElementType::Float16 => Tensor::<f16>::from_ptr(nn, None).into_dyn(),
            TensorElementType::Float32 => Tensor::<f32>::from_ptr(nn, None).into_dyn(),
            _ => {
                return Err(load_err(format!(
                    "empty_tensor_ort: unsupported element type {:?}",
                    elem
                )));
            }
        }
    };
    Ok(v)
}

fn kv_zero_input(inp: &Input, past_seq: usize) -> Result<DynValue, ModelsFfiError> {
    let ValueType::Tensor { ty, .. } = &inp.input_type else {
        return Err(load_err(format!("{} is not a tensor", inp.name)));
    };
    let shape = kv_tensor_shape(inp, past_seq)?;
    tensor_fill_zeros(*ty, &shape)
}

fn make_ids_tensor(
    ty: TensorElementType,
    shape: Vec<usize>,
    data: &[u32],
) -> Result<DynValue, ModelsFfiError> {
    match ty {
        TensorElementType::Int64 => {
            let v: Vec<i64> = data.iter().map(|&x| i64::from(x)).collect();
            Ok(Tensor::from_array((shape, v)).map_err(ort_err)?.into_dyn())
        }
        TensorElementType::Int32 => {
            let v: Vec<i32> = data.iter().map(|&x| x as i32).collect();
            Ok(Tensor::from_array((shape, v)).map_err(ort_err)?.into_dyn())
        }
        _ => Err(load_err("internal: bad ids type")),
    }
}

fn build_prefill_inputs(
    session: &Session,
    layers: &[u32],
    prompt_ids: &[u32],
    id_ty: TensorElementType,
) -> Result<Vec<(String, DynValue)>, ModelsFfiError> {
    let seq = prompt_ids.len();
    if seq == 0 {
        return Err(load_err("Empty prompt tokenization"));
    }
    let mut inputs: Vec<(String, DynValue)> = Vec::new();

    inputs.push((
        "input_ids".into(),
        make_ids_tensor(id_ty, vec![1, seq], prompt_ids)?,
    ));
    let ones: Vec<u32> = vec![1; seq];
    inputs.push((
        "attention_mask".into(),
        make_ids_tensor(id_ty, vec![1, seq], &ones)?,
    ));
    let positions: Vec<u32> = (0..seq as u32).collect();
    inputs.push((
        "position_ids".into(),
        make_ids_tensor(id_ty, vec![1, seq], &positions)?,
    ));

    for &layer in layers {
        let kname = format!("past_key_values.{}.key", layer);
        let vname = format!("past_key_values.{}.value", layer);
        let ki = input_by_name(session, &kname)?;
        let vi = input_by_name(session, &vname)?;
        inputs.push((kname, kv_zero_input(ki, 0)?));
        inputs.push((vname, kv_zero_input(vi, 0)?));
    }

    Ok(inputs)
}

fn build_decode_inputs(
    session: &Session,
    layers: &[u32],
    last_token: u32,
    prompt_len: usize,
    gen_count: usize,
    id_ty: TensorElementType,
    past_from_present: &HashMap<String, DynValue>,
) -> Result<Vec<(String, DynValue)>, ModelsFfiError> {
    // After `gen_count` generated tokens (including the one we are about to feed as `last_token`),
    // attention length = prompt_len + gen_count.
    let attn_len = prompt_len + gen_count;
    let pos = (prompt_len + gen_count - 1) as u32;

    let mut inputs: Vec<(String, DynValue)> = Vec::new();
    inputs.push(
        (
            "input_ids".into(),
            make_ids_tensor(id_ty, vec![1, 1], &[last_token])?,
        ),
    );
    let ones: Vec<u32> = vec![1; attn_len];
    inputs.push(
        (
            "attention_mask".into(),
            make_ids_tensor(id_ty, vec![1, attn_len], &ones)?,
        ),
    );
    inputs.push(
        (
            "position_ids".into(),
            make_ids_tensor(id_ty, vec![1, 1], &[pos])?,
        ),
    );

    for &layer in layers {
        let pk = format!("past_key_values.{}.key", layer);
        let pv = format!("past_key_values.{}.value", layer);
        let _ = input_by_name(session, &pk)?;
        let _ = input_by_name(session, &pv)?;
        let pres_k = format!("present.{}.key", layer);
        let pres_v = format!("present.{}.value", layer);
        let k_val = past_from_present
            .get(&pres_k)
            .ok_or_else(|| load_err(format!("Missing output {}", pres_k)))?;
        let v_val = past_from_present
            .get(&pres_v)
            .ok_or_else(|| load_err(format!("Missing output {}", pres_v)))?;
        // Clone OrtValues for input (Arc-backed).
        inputs.push((pk, clone_tensor_deep(k_val)?));
        inputs.push((pv, clone_tensor_deep(v_val)?));
    }

    Ok(inputs)
}

/// Deep-copy a tensor OrtValue into a new input tensor (KV `present` -> next step `past`).
fn clone_tensor_deep(v: &DynValue) -> Result<DynValue, ModelsFfiError> {
    if let Ok((shape, data)) = v.try_extract_raw_tensor::<f16>() {
        let sh: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
        return Ok(Tensor::from_array((sh, data.to_vec()))
            .map_err(ort_err)?
            .into_dyn());
    }
    if let Ok((shape, data)) = v.try_extract_raw_tensor::<f32>() {
        let sh: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
        return Ok(Tensor::from_array((sh, data.to_vec()))
            .map_err(ort_err)?
            .into_dyn());
    }
    Err(ModelsFfiError::Inference {
        message: "Could not deep-clone KV tensor (expected f16 or f32)".into(),
    })
}

fn logits_last_token(logits: &DynValue, seq_len: usize) -> Result<Vec<f32>, ModelsFfiError> {
    let (shape, data) = logits
        .try_extract_raw_tensor::<f32>()
        .map_err(|e| ModelsFfiError::Inference {
            message: format!("logits not f32: {}", e),
        })?;
    if shape.len() != 3 {
        return Err(ModelsFfiError::Inference {
            message: format!("Expected logits rank 3, got {:?}", shape),
        });
    }
    let vocab = shape[2] as usize;
    let s = shape[1] as usize;
    if s == 0 {
        return Err(ModelsFfiError::Inference {
            message: "logits empty sequence dim".into(),
        });
    }
    let idx = if seq_len > 0 {
        seq_len - 1
    } else {
        s - 1
    };
    if idx >= s {
        return Err(ModelsFfiError::Inference {
            message: format!("logits seq index {} out of {}", idx, s),
        });
    }
    let start = idx * vocab;
    let end = start + vocab;
    Ok(data[start..end].to_vec())
}

fn sample_token(logits: &[f32], temperature: f32, rng: &mut impl Rng) -> u32 {
    if temperature < 1e-5 {
        let (i, _) = logits
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
            .unwrap_or((0, &0.0));
        return i as u32;
    }
    let scaled: Vec<f32> = logits.iter().map(|z| z / temperature).collect();
    let max = scaled.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let exp: Vec<f32> = scaled.iter().map(|&z| (z - max).exp()).collect();
    let sum: f32 = exp.iter().sum();
    if sum <= 0.0 || !sum.is_finite() {
        return 0;
    }
    let mut r = rng.gen::<f32>() * sum;
    for (i, &e) in exp.iter().enumerate() {
        r -= e;
        if r <= 0.0 {
            return i as u32;
        }
    }
    (exp.len().saturating_sub(1)) as u32
}

fn run_named(session: &Session, inputs: Vec<(String, DynValue)>) -> Result<HashMap<String, DynValue>, ModelsFfiError> {
    let outputs = session.run(inputs).map_err(ort_err)?;
    Ok(outputs
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect())
}

impl OnnxLlmSession {
    /// Autoregressive loop with optional per-token callback (not exported over UniFFI).
    fn generate_tokens(
        &self,
        prompt: &str,
        max_tokens: u32,
        temperature: f32,
        mut on_text: Option<&mut dyn FnMut(&str)>,
    ) -> Result<String, ModelsFfiError> {
        let session = self
            .session
            .lock()
            .map_err(|_| ModelsFfiError::Inference {
                message: "session lock poisoned".into(),
            })?;
        let encoding = self
            .tokenizer
            .encode(prompt, false)
            .map_err(|e| ModelsFfiError::Inference {
                message: format!("tokenize: {}", e),
            })?;
        let prompt_ids: Vec<u32> = encoding.get_ids().to_vec();
        let prompt_len = prompt_ids.len();
        let id_ty = ids_element_type(&session)?;
        let mut rng = rand::thread_rng();

        let prefill_in =
            build_prefill_inputs(&session, &self.layers, &prompt_ids, id_ty)?;
        let mut state = run_named(&session, prefill_in)?;
        let logits_tensor = state
            .remove("logits")
            .ok_or_else(|| load_err("Missing logits output"))?;
        let logits = logits_last_token(&logits_tensor, prompt_len)?;
        let mut next_id = sample_token(&logits, temperature, &mut rng);

        let mut generated: Vec<u32> = Vec::new();
        if next_id == self.eos_token_id {
            return Ok(String::new());
        }
        generated.push(next_id);
        if let Some(cb) = on_text.as_deref_mut() {
            let piece = self
                .tokenizer
                .decode(&generated, true)
                .unwrap_or_default();
            cb(&piece);
        }

        while (generated.len() as u32) < max_tokens {
            let gen_count = generated.len();
            let decode_in = build_decode_inputs(
                &session,
                &self.layers,
                next_id,
                prompt_len,
                gen_count,
                id_ty,
                &state,
            )?;
            state = run_named(&session, decode_in)?;
            let logits_tensor = state
                .remove("logits")
                .ok_or_else(|| load_err("Missing logits output"))?;
            let logits = logits_last_token(&logits_tensor, 1)?;
            next_id = sample_token(&logits, temperature, &mut rng);
            if next_id == self.eos_token_id {
                break;
            }
            generated.push(next_id);
            if let Some(cb) = on_text.as_deref_mut() {
                let piece = self
                    .tokenizer
                    .decode(&generated, true)
                    .unwrap_or_default();
                cb(&piece);
            }
        }

        self.tokenizer
            .decode(&generated, true)
            .map_err(|e| ModelsFfiError::Inference {
                message: format!("decode: {}", e),
            })
    }
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl OnnxLlmSession {
    /// Generate text from a prompt (blocking).
    pub fn generate(
        &self,
        prompt: String,
        params: Option<LlmParams>,
    ) -> Result<String, ModelsFfiError> {
        let max_tokens = params
            .as_ref()
            .and_then(|p| p.max_tokens)
            .unwrap_or(self.default_max_tokens);
        let temperature = params
            .as_ref()
            .and_then(|p| p.temperature)
            .unwrap_or(self.default_temperature);
        self.generate_tokens(&prompt, max_tokens, temperature, None)
    }

    /// Generate with streaming callback (accumulated text per new token).
    pub fn generate_streaming(
        &self,
        prompt: String,
        params: Option<LlmParams>,
        callback: Box<dyn LlmStreamCallback>,
    ) -> Result<(), ModelsFfiError> {
        let max_tokens = params
            .as_ref()
            .and_then(|p| p.max_tokens)
            .unwrap_or(self.default_max_tokens);
        let temperature = params
            .as_ref()
            .and_then(|p| p.temperature)
            .unwrap_or(self.default_temperature);
        let mut cb = move |s: &str| {
            callback.on_chunk(s.to_string());
        };
        let _ = self.generate_tokens(&prompt, max_tokens, temperature, Some(&mut cb))?;
        Ok(())
    }
}

/// Create an ONNX decoder session from a model directory (`model_fp16.onnx` + optional `.onnx_data`,
/// or `model_int8.onnx` / `model_q4.onnx`, or `model.onnx`) plus `tokenizer.json`.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn create_onnx_llm_session(config: OnnxLlmConfig) -> Result<OnnxLlmSession, ModelsFfiError> {
    if config.model_path.is_empty() {
        return Err(load_err("model_path is required"));
    }
    let root = Path::new(&config.model_path);
    if !root.is_dir() {
        return Err(load_err(format!(
            "model_path must be a directory: {}",
            config.model_path
        )));
    }
    // Prefer explicit filenames used by onnx-community bundles (fp16 uses external `.onnx_data`;
    // int8/q4 are typically single-file). First match wins if multiple are present.
    let onnx_path: PathBuf = [
        "model_fp16.onnx",
        "model_int8.onnx",
        "model_q4.onnx",
        "model_q4f16.onnx",
        "model.onnx",
    ]
    .iter()
    .map(|n| root.join(n))
    .find(|p| p.is_file())
    .ok_or_else(|| {
        load_err(format!(
            "Missing ONNX model under {} (expected model_fp16.onnx, model_int8.onnx, model_q4.onnx, or model.onnx)",
            config.model_path
        ))
    })?;
    let tok_path = config
        .tokenizer_path
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("tokenizer.json"));
    if !tok_path.is_file() {
        return Err(load_err(format!(
            "Missing tokenizer.json at {}",
            tok_path.display()
        )));
    }

    let tokenizer = Tokenizer::from_file(&tok_path).map_err(|e| load_err(format!("Tokenizer: {}", e)))?;

    let session = Session::builder()
        .map_err(ort_err)?
        .commit_from_file(&onnx_path)
        .map_err(|e| load_err(format!("ONNX load: {}", e)))?;

    if !session.outputs.iter().any(|o| o.name == "logits") {
        return Err(load_err("Missing logits in model outputs"));
    }

    let layers = discover_layers(&session)?;

    let eos = config
        .eos_token_id
        .or_else(|| tokenizer.token_to_id("</s>"))
        .unwrap_or(2);

    Ok(OnnxLlmSession {
        session: Mutex::new(session),
        tokenizer,
        layers,
        // None = run until EOS (practical mobile bound: loop uses u32 token count).
        default_max_tokens: config.max_tokens.unwrap_or(u32::MAX),
        default_temperature: config.temperature.unwrap_or(0.8),
        eos_token_id: eos,
    })
}
