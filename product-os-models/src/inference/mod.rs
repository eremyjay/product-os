//! Inference runtime: load trained models and run predictions.
//!
//! This module provides a unified [`InferenceEngine`] trait and concrete
//! implementations for each supported model backend:
//!
//! | Engine | Feature | Artifact Format | Description |
//! |--------|---------|-----------------|-------------|
//! | `ClassicalInferenceEngine` | `classical` | JSON | Classical ML models (linear, SVM, tree, ...) |
//! | `BurnInferenceEngine` | `dl-core` | JSON | Burn deep learning models (MLP, CNN, ...) |
//! | `OnnxInferenceEngine` | `onnx` | `.onnx` | ONNX Runtime models |
//! | `CoreML` backend | platform-specific | `.mlmodel` / `.mlpackage` / `.mlmodelc` | Native Apple CoreML runtime (currently surfaced by mobile integrations) |
//! | `TFLite` backend | platform-specific | `.tflite` | Native Android TensorFlow Lite runtime (currently surfaced by mobile integrations) |
//! | `PreprocessedInferenceEngine` | `preprocessing` | -- | Wraps any engine with pipeline replay |
//!
//! # Architecture
//!
//! ```text
//!  ┌──────────────────────────────────────┐
//!  │       PreprocessedInferenceEngine     │  (optional wrapper)
//!  │  ┌──────────────────────────────────┐ │
//!  │  │   ClassicalInferenceEngine        │ │
//!  │  │   BurnInferenceEngine            │ │
//!  │  │   OnnxInferenceEngine            │ │
//!  │  └──────────────────────────────────┘ │
//!  └──────────────────────────────────────┘
//! ```
//!
//! # Quick Start
//!
//! ```rust,ignore
//! use product_os_models::inference::*;
//!
//! let mut engine = ClassicalInferenceEngine::new();
//! engine.load("./data/artifacts/classical-linear-regression/model.json")?;
//!
//! let output = engine.predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))?;
//! println!("{:?}", output);
//!
//! engine.unload()?;
//! ```

pub mod engine;

#[cfg(feature = "classical")]
pub mod classical_engine;

#[cfg(feature = "dl-core")]
pub mod burn_engine;

#[cfg(feature = "onnx")]
pub mod onnx_engine;

pub mod export;

pub mod pretrained;

#[cfg(feature = "preprocessing")]
pub mod pipeline_replay;

// ---------------------------------------------------------------------------
// Public re-exports
// ---------------------------------------------------------------------------

pub use engine::{InferenceEngine, InferenceMetadata};

#[cfg(feature = "classical")]
pub use classical_engine::ClassicalInferenceEngine;

#[cfg(feature = "dl-core")]
pub use burn_engine::BurnInferenceEngine;

#[cfg(feature = "onnx")]
pub use onnx_engine::OnnxInferenceEngine;

pub use export::export_to_onnx;

pub use pretrained::{load_pretrained, PretrainedModelInfo, PretrainedRegistry, PretrainedSource};

#[cfg(feature = "preprocessing")]
pub use pipeline_replay::PreprocessedInferenceEngine;
