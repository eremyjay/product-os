//! Autoencoder and Variational Autoencoder (VAE) model kinds.
//!
//! Provides:
//! - [`model::AutoencoderModel`] -- The Burn neural network module
//! - [`kind::AutoencoderKind`] -- The unified trait implementation
//! - [`education::autoencoder_education`] -- Educational content

pub mod education;
pub mod kind;
pub mod model;

// Test that detection module exists (will be removed)
#[path = "../detection/mod.rs"]
pub mod _detection_test;
