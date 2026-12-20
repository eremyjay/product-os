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
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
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
#[derive(Debug, Clone, serde::Serialize)]
pub struct HealthCheck {
    pub name: String,
    pub status: HealthStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

/// Aggregated health report.
#[derive(Debug, Clone, serde::Serialize)]
pub struct HealthReport {
    #[serde(rename = "status")]
    pub overall_status: HealthStatus,
    pub checks: Vec<HealthCheck>,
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

    /// Run checks concurrently with a bound and an individual timeout.
    ///
    /// Timed-out checks are reported as unhealthy. Results retain registration
    /// order. This method requires a Tokio runtime with its timer enabled.
    #[cfg(feature = "health_concurrent")]
    pub async fn aggregate_health_with_limits(
        &self,
        concurrency: core::num::NonZeroUsize,
        timeout: core::time::Duration,
    ) -> HealthReport {
        use futures_util::stream::{self, StreamExt};

        let checks = stream::iter(self.checkers.iter().enumerate())
            .map(|(index, checker)| async move {
                let check = match tokio::time::timeout(timeout, checker.check()).await {
                    Ok(check) => check,
                    Err(_) => HealthCheck {
                        name: checker.name().to_owned(),
                        status: HealthStatus::Unhealthy,
                        details: Some("Health check timed out".to_owned()),
                    },
                };
                (index, check)
            })
            .buffer_unordered(concurrency.get());
        futures_util::pin_mut!(checks);
        let mut results = Vec::with_capacity(self.checkers.len());
        while let Some(result) = checks.next().await {
            results.push(result);
        }
        results.sort_unstable_by_key(|(index, _)| *index);
        HealthReport::new(results.into_iter().map(|(_, check)| check).collect())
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

    let body = serde_json::to_string(&report).expect("health report contains serializable values");

    product_os_http::Response::builder()
        .status(status_code)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap()
}
