//! Core deep learning infrastructure: backend configuration, training loop,
//! data bridge, checkpointing, and learning rate schedulers.
//!
//! This module is generic over the Burn [`Backend`](burn::tensor::backend::Backend)
//! trait so that models can run on CPU (NdArray), GPU (Wgpu), or CUDA
//! (LibTorch) backends without code changes.

pub mod backend;
pub mod batcher;
pub mod checkpoint;
pub mod metrics;
pub mod schedulers;
pub mod training;
