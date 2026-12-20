//! DDPM diffusion model kinds.
//!
//! Provides:
//! - [`model::DiffusionModel`] -- The Burn U-Net noise predictor
//! - [`kind::DiffusionKind`] -- The unified trait implementation
//! - [`education::diffusion_education`] -- Educational content

pub mod education;
pub mod kind;
pub mod model;
