//! Runtime-neutral browser model manifests and validation.
//!
//! This module describes deployable model artifacts for JavaScript runtimes. It does
//! not execute browser models; use a runtime adapter such as WebLLM, Transformers.js,
//! or ONNX Runtime Web for inference.

mod manifest;
mod validation;

pub use manifest::*;
pub use validation::{
    browser_runtime_enabled, select_variant, validate_manifest,
    validate_manifest_for_enabled_runtimes, ManifestValidationError, ValidationIssue,
};
