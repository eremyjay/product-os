#![cfg(all(feature = "framework_flow", feature = "health_concurrent"))]

use product_os_router::flow_impl::observability::health::{
    HealthCheck, HealthCheckRegistry, HealthChecker, HealthStatus,
};
use std::{
    future::Future,
    num::NonZeroUsize,
    pin::Pin,
    sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        Arc,
    },
    time::Duration,
};

struct Active(Arc<AtomicUsize>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

struct Check {
    name: String,
    delay: Duration,
    active: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
}
impl HealthChecker for Check {
    fn name(&self) -> &str {
        &self.name
    }
    fn check(&self) -> Pin<Box<dyn Future<Output = HealthCheck> + Send + '_>> {
        Box::pin(async move {
            let count = self.active.fetch_add(1, SeqCst) + 1;
            self.peak.fetch_max(count, SeqCst);
            let _active = Active(self.active.clone());
            tokio::time::sleep(self.delay).await;
            HealthCheck {
                name: self.name.clone(),
                status: HealthStatus::Healthy,
                details: None,
            }
        })
    }
}

#[tokio::test]
async fn concurrent_checks_are_bounded_ordered_and_timed_out() {
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let mut registry = HealthCheckRegistry::new();
    for (i, delay) in [1, 100, 1, 1].into_iter().enumerate() {
        registry.register(Box::new(Check {
            name: format!("check-{i}"),
            delay: Duration::from_millis(delay),
            active: active.clone(),
            peak: peak.clone(),
        }));
    }
    let report = registry
        .aggregate_health_with_limits(NonZeroUsize::new(2).unwrap(), Duration::from_millis(25))
        .await;
    assert_eq!(report.overall_status, HealthStatus::Unhealthy);
    assert_eq!(report.checks[1].status, HealthStatus::Unhealthy);
    assert!(report
        .checks
        .iter()
        .enumerate()
        .all(|(i, c)| c.name == format!("check-{i}")));
    assert!(peak.load(SeqCst) <= 2);
    assert_eq!(active.load(SeqCst), 0);
}
