//! Core routing infrastructure

pub mod body;
pub mod handler;
pub mod radix_tree;
pub mod service;

#[cfg(not(feature = "flow_axum_compat"))]
pub mod extract;
#[cfg(not(feature = "flow_axum_compat"))]
pub mod response;

#[cfg(not(feature = "flow_axum_compat"))]
pub use extract::{FromRequest, FromRequestParts};
#[cfg(not(feature = "flow_axum_compat"))]
pub use response::IntoResponse;

#[cfg(feature = "flow_axum_compat")]
pub use axum::extract::{FromRequest, FromRequestParts};
#[cfg(feature = "flow_axum_compat")]
pub use axum::response::IntoResponse;

pub use handler::Handler;
pub use radix_tree::RadixTree;
pub use service::HandlerService;
