//! Middleware implementations for the Flow framework
//!
//! Service wrappers for circuit breaking, rate limiting, response compression,
//! and request validation.

pub mod circuit_breaker;
#[cfg(any(feature = "compression", feature = "tower-compression"))]
pub mod compression;
pub mod rate_limit;
pub mod validation;

pub use circuit_breaker::{
    CircuitBreakerConfig, CircuitBreakerLayer, State as CircuitBreakerState,
};
#[cfg(feature = "compression")]
pub use compression::{CompressionConfig, CompressionWrapper};
#[cfg(feature = "tower-compression")]
pub use compression::{TowerCompressionConfig, TowerCompressionLayer};
pub use rate_limit::{RateLimitConfig, RateLimitLayer};
pub use validation::{ValidationConfig, ValidationLayer};
