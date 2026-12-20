//! Convolutional Neural Networks (CNN) for image classification.
//!
//! Provides:
//! - [`image_batcher`] -- Image data loading, batching, and tensor conversion
//! - [`augmentation`] -- Image augmentation transforms
//! - [`models`] -- CNN architectures (Simple CNN, VGG-style, ResNet-style)
//! - [`kind`] -- Unified trait implementation ([`CnnKind`](kind::CnnKind))
//! - [`education`] -- Educational content about convolutions and CNN architectures

pub mod augmentation;
pub mod education;
pub mod image_batcher;
pub mod kind;
pub mod models;
