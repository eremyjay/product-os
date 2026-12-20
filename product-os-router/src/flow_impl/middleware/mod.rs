//! Middleware implementations for the Flow framework
//!
//! Provides Tower `Layer` + `Service` implementations for common middleware
//! patterns: circuit breaking, rate limiting, response compression, and
//! request validation.

pub mod circuit_breaker;
#[cfg(feature = "compression")]
pub mod compression;
pub mod rate_limit;
pub mod validation;

pub use circuit_breaker::{
    CircuitBreakerConfig, CircuitBreakerLayer, State as CircuitBreakerState,
};
#[cfg(feature = "compression")]
pub use compression::{CompressionConfig, CompressionLayer};
pub use rate_limit::{RateLimitConfig, RateLimitLayer};
pub use validation::{ValidationConfig, ValidationLayer};
