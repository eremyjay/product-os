use product_os_router::flow_impl::observability::health::{
    HealthCheck, HealthCheckRegistry, HealthChecker, HealthStatus, LivenessCheck, ReadinessCheck,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[tokio::test]
async fn test_liveness_always_healthy() {
    let check = LivenessCheck;
    let result = check.check().await;
    assert_eq!(result.status, HealthStatus::Healthy);
    assert_eq!(result.name, "liveness");
}

#[tokio::test]
async fn test_readiness_configurable() {
    let (check, flag) = ReadinessCheck::new();

    let result = check.check().await;
    assert_eq!(result.status, HealthStatus::Healthy);

    flag.store(false, Ordering::Relaxed);
    let result = check.check().await;
    assert_eq!(result.status, HealthStatus::Unhealthy);
}

#[tokio::test]
async fn test_health_registry_aggregation_healthy() {
    let mut registry = HealthCheckRegistry::new();
    registry.register(Box::new(LivenessCheck));
    registry.register(Box::new(ReadinessCheck::default()));

    let report = registry.aggregate_health().await;
    assert_eq!(report.overall_status, HealthStatus::Healthy);
    assert_eq!(report.checks.len(), 2);
}

#[tokio::test]
async fn test_health_registry_aggregation_unhealthy() {
    let mut registry = HealthCheckRegistry::new();
    registry.register(Box::new(LivenessCheck));

    let (readiness, flag) = ReadinessCheck::new();
    flag.store(false, Ordering::Relaxed);
    registry.register(Box::new(readiness));

    let report = registry.aggregate_health().await;
    assert_eq!(report.overall_status, HealthStatus::Unhealthy);
}

struct DegradedCheck;

impl HealthChecker for DegradedCheck {
    fn name(&self) -> &str {
        "degraded"
    }

    fn check(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = HealthCheck> + Send + '_>> {
        Box::pin(async {
            HealthCheck {
                name: "degraded".to_string(),
                status: HealthStatus::Degraded,
                details: Some("High latency".to_string()),
            }
        })
    }
}

#[tokio::test]
async fn test_health_registry_degraded_status() {
    let mut registry = HealthCheckRegistry::new();
    registry.register(Box::new(LivenessCheck));
    registry.register(Box::new(DegradedCheck));

    let report = registry.aggregate_health().await;
    assert_eq!(report.overall_status, HealthStatus::Degraded);
}
