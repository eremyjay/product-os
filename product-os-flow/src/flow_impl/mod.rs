//! Flow framework implementation.
//!
//! Includes request extractors, routing, and middleware.
//!
//! # Backend compatibility
//!
//! Native Flow supports streaming multipart and compression through their
//! opt-in features. WebSocket upgrades pass through router middleware.

pub mod core;
pub mod extractors;
#[cfg(all(all(), not(any())))]
pub mod from_fn;
pub mod method_router;
pub mod middleware;
pub mod observability;
pub mod performance;
pub mod router;
#[cfg(all(all(), feature = "sse", not(any())))]
pub mod sse;
#[cfg(all(all(), feature = "ws", not(any())))]
pub mod ws;

pub use router::Router;
