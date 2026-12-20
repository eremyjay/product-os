//! ONNX Runtime execution provider selection (CPU / CoreML / CUDA).

#[cfg(feature = "ort-cuda")]
use tracing::warn;
#[cfg(all(target_os = "macos", feature = "ort-coreml"))]
use tracing::{debug, info};

/// How to configure ONNX Runtime execution providers for embedding/rerank sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OrtExecutionProviderMode {
    /// Platform defaults: CoreML when explicitly compiled in, CUDA when enabled and available, then CPU.
    #[default]
    Auto,
    /// CPU only (lowest overhead when GPU EPs are unavailable or misconfigured).
    Cpu,
    /// Prefer Apple CoreML (macOS / iOS builds with `ort/coreml`).
    CoreMl,
    /// Prefer NVIDIA CUDA (`ort/cuda` feature must be enabled at build time).
    Cuda,
}

impl OrtExecutionProviderMode {
    /// Parse config / env values (`auto`, `cpu`, `coreml`, `cuda`).
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "" => Some(Self::Auto),
            "cpu" => Some(Self::Cpu),
            "coreml" | "core_ml" => Some(Self::CoreMl),
            "cuda" | "gpu" => Some(Self::Cuda),
            _ => None,
        }
    }
}

/// Build execution provider list for [`super::OrtInferenceSession`].
pub fn execution_providers_for_mode(
    mode: OrtExecutionProviderMode,
) -> Vec<ort::execution_providers::ExecutionProviderDispatch> {
    use ort::execution_providers::{CPUExecutionProvider, ExecutionProviderDispatch};

    let mut eps: Vec<ExecutionProviderDispatch> = Vec::new();

    let push_ep = |eps: &mut Vec<ExecutionProviderDispatch>, ep: ExecutionProviderDispatch| {
        eps.push(ep.fail_silently());
    };

    match mode {
        OrtExecutionProviderMode::Cpu => {
            push_ep(&mut eps, CPUExecutionProvider::default().build());
            return eps;
        }
        OrtExecutionProviderMode::CoreMl => {
            push_coreml(&mut eps, push_ep);
            push_ep(&mut eps, CPUExecutionProvider::default().build());
            return eps;
        }
        OrtExecutionProviderMode::Cuda => {
            push_cuda(&mut eps, push_ep);
            push_ep(&mut eps, CPUExecutionProvider::default().build());
            return eps;
        }
        OrtExecutionProviderMode::Auto => {
            #[cfg(all(target_os = "macos", feature = "ort-coreml"))]
            push_coreml(&mut eps, push_ep);
            #[cfg(all(feature = "ort-cuda", not(target_os = "macos")))]
            push_cuda(&mut eps, push_ep);
            #[cfg(all(feature = "ort-cuda", target_os = "macos"))]
            {
                let _ = push_cuda;
            }
            push_ep(&mut eps, CPUExecutionProvider::default().build());
            eps
        }
    }
}

#[cfg(all(target_os = "macos", feature = "ort-coreml"))]
fn push_coreml(
    eps: &mut Vec<ort::execution_providers::ExecutionProviderDispatch>,
    push: impl Fn(
        &mut Vec<ort::execution_providers::ExecutionProviderDispatch>,
        ort::execution_providers::ExecutionProviderDispatch,
    ),
) {
    use ort::execution_providers::{CoreMLExecutionProvider, ExecutionProvider};
    let coreml = CoreMLExecutionProvider::default();
    if coreml.is_available().unwrap_or(false) {
        info!("ONNX Runtime: using CoreML execution provider");
        push(eps, coreml.build());
    } else {
        debug!("ONNX Runtime: CoreML execution provider not available");
    }
}

#[cfg(not(all(target_os = "macos", feature = "ort-coreml")))]
fn push_coreml(
    _eps: &mut Vec<ort::execution_providers::ExecutionProviderDispatch>,
    _push: impl Fn(
        &mut Vec<ort::execution_providers::ExecutionProviderDispatch>,
        ort::execution_providers::ExecutionProviderDispatch,
    ),
) {
}

#[cfg(feature = "ort-cuda")]
fn push_cuda(
    eps: &mut Vec<ort::execution_providers::ExecutionProviderDispatch>,
    push: impl Fn(
        &mut Vec<ort::execution_providers::ExecutionProviderDispatch>,
        ort::execution_providers::ExecutionProviderDispatch,
    ),
) {
    use ort::execution_providers::{CUDAExecutionProvider, ExecutionProvider};
    let cuda = CUDAExecutionProvider::default();
    if cuda.is_available().unwrap_or(false) {
        info!("ONNX Runtime: using CUDA execution provider");
        push(eps, cuda.build());
    } else {
        warn!("ONNX Runtime: CUDA requested but not available; falling back to CPU");
    }
}

#[cfg(not(feature = "ort-cuda"))]
fn push_cuda(
    _eps: &mut Vec<ort::execution_providers::ExecutionProviderDispatch>,
    _push: impl Fn(
        &mut Vec<ort::execution_providers::ExecutionProviderDispatch>,
        ort::execution_providers::ExecutionProviderDispatch,
    ),
) {
}
