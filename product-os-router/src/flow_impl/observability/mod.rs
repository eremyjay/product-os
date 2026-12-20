//! Observability features – tracing, metrics, and health checks
//!
//! Provides Tower middleware layers for distributed tracing and Prometheus
//! metrics, plus a health-check registry with built-in liveness/readiness.

/// Distributed tracing integration (OpenTelemetry-compatible)
#[path = "tracing.rs"]
pub mod flow_tracing;

/// Shared Prometheus metrics collection
#[cfg(feature = "prometheus")]
pub mod metrics;

/// Health check aggregation
pub mod health;

pub use flow_tracing::{TracingLayer, TracingService};
pub use health::{
    health_handler, HealthCheck, HealthCheckRegistry, HealthChecker, HealthReport, HealthStatus,
    LivenessCheck, ReadinessCheck,
};
#[cfg(feature = "prometheus")]
pub use metrics::{metrics_handler, MetricsLayer, MetricsService};
