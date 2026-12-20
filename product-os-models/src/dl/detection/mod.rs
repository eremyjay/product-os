//! YOLO-style object detection model kinds.
//!
//! Provides:
//! - [`model::YoloModel`] -- The Burn neural network module
//! - [`kind::YoloKind`] -- The unified trait implementation
//! - [`education::yolo_education`] -- Educational content

pub mod education;
pub mod kind;
pub mod model;
