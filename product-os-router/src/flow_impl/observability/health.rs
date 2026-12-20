//! Health check aggregation system
//!
//! Provides a registry of async health checkers and aggregates their
//! results into a single health report. Includes built-in liveness and
//! readiness checks.

use std::prelude::v1::*;
use std::sync::Arc;

use super::super::core::body::{Body, Response};
use crate::StatusCode;

/// Possible health statuses for a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HealthStatus {
    Healthy,
    Degraded,
    Unhealthy,
}

impl std::fmt::Display for HealthStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Healthy => write!(f, "healthy"),
            Self::Degraded => write!(f, "degraded"),
            Self::Unhealthy => write!(f, "unhealthy"),
        }
    }
}

/// Result of a single health check.
#[derive(Debug, Clone)]
pub struct HealthCheck {
    pub name: String,
    pub status: HealthStatus,
    pub details: Option<String>,
}

/// Aggregated health report.
#[derive(Debug, Clone)]
pub struct HealthReport {
    pub checks: Vec<HealthCheck>,
    pub overall_status: HealthStatus,
}

impl HealthReport {
    pub fn new(checks: Vec<HealthCheck>) -> Self {
        let overall_status = if checks
            .iter()
            .any(|c| matches!(c.status, HealthStatus::Unhealthy))
        {
            HealthStatus::Unhealthy
        } else if checks
            .iter()
            .any(|c| matches!(c.status, HealthStatus::Degraded))
        {
            HealthStatus::Degraded
        } else {
            HealthStatus::Healthy
        };

        Self {
            checks,
            overall_status,
        }
    }
}

/// Trait for async health check implementations.
pub trait HealthChecker: Send + Sync {
    fn name(&self) -> &str;
    fn check(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = HealthCheck> + Send + '_>>;
}

/// Built-in liveness check (always healthy).
pub struct LivenessCheck;

impl HealthChecker for LivenessCheck {
    fn name(&self) -> &str {
        "liveness"
    }

    fn check(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = HealthCheck> + Send + '_>> {
        Box::pin(async {
            HealthCheck {
                name: "liveness".to_string(),
                status: HealthStatus::Healthy,
                details: None,
            }
        })
    }
}

/// Configurable readiness check.
pub struct ReadinessCheck {
    ready: Arc<std::sync::atomic::AtomicBool>,
}

impl ReadinessCheck {
    pub fn new() -> (Self, Arc<std::sync::atomic::AtomicBool>) {
        let ready = Arc::new(std::sync::atomic::AtomicBool::new(true));
        (
            Self {
                ready: ready.clone(),
            },
            ready,
        )
    }
}

impl Default for ReadinessCheck {
    fn default() -> Self {
        Self::new().0
    }
}

impl HealthChecker for ReadinessCheck {
    fn name(&self) -> &str {
        "readiness"
    }

    fn check(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = HealthCheck> + Send + '_>> {
        let is_ready = self.ready.load(std::sync::atomic::Ordering::Relaxed);
        Box::pin(async move {
            HealthCheck {
                name: "readiness".to_string(),
                status: if is_ready {
                    HealthStatus::Healthy
                } else {
                    HealthStatus::Unhealthy
                },
                details: if is_ready {
                    None
                } else {
                    Some("Not ready".to_string())
                },
            }
        })
    }
}

/// Registry that holds multiple health checkers and aggregates them.
pub struct HealthCheckRegistry {
    checkers: Vec<Box<dyn HealthChecker>>,
}

impl HealthCheckRegistry {
    pub fn new() -> Self {
        Self {
            checkers: Vec::new(),
        }
    }

    pub fn register(&mut self, checker: Box<dyn HealthChecker>) {
        self.checkers.push(checker);
    }

    pub async fn aggregate_health(&self) -> HealthReport {
        let mut checks = Vec::with_capacity(self.checkers.len());
        for checker in &self.checkers {
            checks.push(checker.check().await);
        }
        HealthReport::new(checks)
    }
}

impl Default for HealthCheckRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Handler that renders the health endpoint as JSON.
///
/// When called without a shared registry (e.g. from a bare handler), creates
/// a temporary registry with liveness + readiness checks. For custom checks,
/// use `health_handler_with_registry` instead.
pub async fn health_handler() -> Response {
    let mut registry = HealthCheckRegistry::new();
    registry.register(Box::new(LivenessCheck));
    registry.register(Box::new(ReadinessCheck::default()));
    render_health_report(&registry).await
}

/// Handler that uses a shared `HealthCheckRegistry` so callers can register
/// custom checks at startup.
pub async fn health_handler_with_registry(registry: Arc<HealthCheckRegistry>) -> Response {
    render_health_report(&registry).await
}

async fn render_health_report(registry: &HealthCheckRegistry) -> Response {
    let report = registry.aggregate_health().await;

    let status_code = match report.overall_status {
        HealthStatus::Healthy => StatusCode::OK,
        HealthStatus::Degraded => StatusCode::OK,
        HealthStatus::Unhealthy => StatusCode::SERVICE_UNAVAILABLE,
    };

    let body = format!(
        r#"{{"status":"{}","checks":[{}]}}"#,
        report.overall_status,
        report
            .checks
            .iter()
            .map(|c| {
                format!(
                    r#"{{"name":"{}","status":"{}"{}}}"#,
                    c.name,
                    c.status,
                    c.details
                        .as_ref()
                        .map(|d| {
                            let escaped = d.replace('\\', "\\\\").replace('"', "\\\"");
                            format!(r#","details":"{}""#, escaped)
                        })
                        .unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join(",")
    );

    product_os_http::Response::builder()
        .status(status_code)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap()
}
