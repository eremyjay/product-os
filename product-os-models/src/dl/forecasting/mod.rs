//! Temporal Fusion Transformer for time-series forecasting.
//!
//! Provides:
//! - [`model::TftModel`] -- The Burn neural network module
//! - [`kind::TftKind`] -- The unified trait implementation
//! - [`education::tft_education`] -- Educational content

pub mod education;
pub mod kind;
pub mod model;
