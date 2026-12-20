//! Core types, traits, and abstractions for the unified ML platform.
//!
//! This module provides the foundation on which every other feature-flagged
//! module is built:
//!
//! - **types** -- Abstract wrapper types (`ModelTensor`, `ModelInput`,
//!   `ModelOutput`, `ModelError`) that avoid exposing `candle-core` in the
//!   public API surface.
//! - **traits** -- The unified trait hierarchy: [`ModelKind`] (base),
//!   [`Trainable`], [`LlmCapable`] (behind `llm-core`), [`Educatable`], and
//!   [`PretrainedLoadable`].
//! - **storage** -- Storage trait abstractions (`ArtifactStore`,
//!   `ExperimentStore`, `JobStore`) with optional `product-os-store` backends.
//! - **hardware** -- Hardware detection (CPU, memory, GPU).

pub mod hardware;
pub mod storage;
pub mod traits;
pub mod types;

// Re-export key types for ergonomic access from crate root
pub use hardware::{detect_hardware, HardwareInfo};
pub use storage::{
    ArtifactStore, ExperimentStore, Job, JobStatus, JobStore, MetricEntry, RunSummary,
};
#[cfg(feature = "llm-core")]
pub use traits::LlmCapable;
pub use traits::{
    ArtifactFormat, DataRequirements, Educatable, EducationContent, EducationStep, EvalConfig,
    EvalResult, Formula, GenerationParams, HyperparameterDef, HyperparameterSchema, MetricLogger,
    ModelCapabilities, ModelCategory, ModelKind, ParamConstraints, ParamType, PretrainedLoadable,
    Reference, TrainConfig, TrainResult, Trainable,
};
pub use types::{DetectedObject, ModelError, ModelInput, ModelOutput, ModelTensor};
