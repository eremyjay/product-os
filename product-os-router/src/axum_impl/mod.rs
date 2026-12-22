//! Axum implementation module
//!
//! This module wraps the existing Axum-based routing implementation

pub mod router;
mod observability;

pub use router::AxumRouter;
