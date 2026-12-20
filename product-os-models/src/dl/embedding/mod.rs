//! Embedding model kinds for text and image modalities.
//!
//! Provides:
//! - [`model::EmbeddingModel`] -- The Burn encoder module
//! - [`kind::EmbeddingKind`] -- The unified trait implementation
//! - [`education::embedding_education`] -- Educational content

pub mod education;
pub mod kind;
pub mod model;
