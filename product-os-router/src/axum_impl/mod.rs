//! Axum implementation module
//!
//! This module wraps the existing Axum-based routing implementation

mod observability;
pub mod router;

pub use router::AxumRouter;
