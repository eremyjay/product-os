//! Flow framework implementation.
//!
//! Includes request extractors, routing, and middleware.
//!
//! # Backend compatibility
//!
//! Native Flow supports streaming multipart and compression through their
//! opt-in features. WebSocket upgrades pass through router middleware.
//! Axum-specific adapters remain available through `flow_axum_compat`.

#[cfg(feature = "framework_flow")]
pub mod core;
#[cfg(feature = "framework_flow")]
pub mod extractors;
#[cfg(all(feature = "framework_flow", not(feature = "flow_axum_compat")))]
pub mod from_fn;
#[cfg(feature = "framework_flow")]
pub mod method_router;
#[cfg(feature = "framework_flow")]
pub mod middleware;
#[cfg(feature = "framework_flow")]
pub mod observability;
#[cfg(feature = "framework_flow")]
pub mod performance;
#[cfg(feature = "framework_flow")]
pub mod router;
#[cfg(all(
    feature = "framework_flow",
    feature = "sse",
    not(feature = "flow_axum_compat")
))]
pub mod sse;
#[cfg(all(
    feature = "framework_flow",
    feature = "ws",
    not(feature = "flow_axum_compat")
))]
pub mod ws;

#[cfg(feature = "framework_flow")]
pub use router::Router;
