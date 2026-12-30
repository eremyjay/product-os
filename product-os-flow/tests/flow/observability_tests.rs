use product_os_flow::flow_impl::observability::health::{
    HealthCheck, HealthCheckRegistry, HealthChecker, HealthStatus, LivenessCheck, ReadinessCheck,
};
use std::sync::atomic::Ordering;
#[test]
fn test_liveness_always_healthy() {
    futures::executor::block_on(async {
        let check = LivenessCheck;
        let result = check.check().await;
        assert_eq!(result.status, HealthStatus::Healthy);
        assert_eq!(result.name, "liveness");
    });
}

#[test]
fn test_readiness_configurable() {
    futures::executor::block_on(async {
        let (check, flag) = ReadinessCheck::new();

        let result = check.check().await;
        assert_eq!(result.status, HealthStatus::Healthy);

        flag.store(false, Ordering::Relaxed);
        let result = check.check().await;
        assert_eq!(result.status, HealthStatus::Unhealthy);
    });
}

#[test]
fn test_health_registry_aggregation_healthy() {
    futures::executor::block_on(async {
        let mut registry = HealthCheckRegistry::new();
        registry.register(Box::new(LivenessCheck));
        registry.register(Box::new(ReadinessCheck::default()));

        let report = registry.aggregate_health().await;
        assert_eq!(report.overall_status, HealthStatus::Healthy);
        assert_eq!(report.checks.len(), 2);
    });
}

#[test]
fn test_health_registry_aggregation_unhealthy() {
    futures::executor::block_on(async {
        let mut registry = HealthCheckRegistry::new();
        registry.register(Box::new(LivenessCheck));

        let (readiness, flag) = ReadinessCheck::new();
        flag.store(false, Ordering::Relaxed);
        registry.register(Box::new(readiness));

        let report = registry.aggregate_health().await;
        assert_eq!(report.overall_status, HealthStatus::Unhealthy);
    });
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

#[test]
fn test_health_registry_degraded_status() {
    futures::executor::block_on(async {
        let mut registry = HealthCheckRegistry::new();
        registry.register(Box::new(LivenessCheck));
        registry.register(Box::new(DegradedCheck));

        let report = registry.aggregate_health().await;
        assert_eq!(report.overall_status, HealthStatus::Degraded);
    });
}
