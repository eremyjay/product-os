//! DCGAN (Deep Convolutional GAN) model kinds.
//!
//! Provides:
//! - [`model::GeneratorModel`] and [`model::DiscriminatorModel`] -- Burn neural network modules
//! - [`kind::GanKind`] -- The unified trait implementation
//! - [`education::gan_education`] -- Educational content

pub mod education;
pub mod kind;
pub mod model;
