//! Compare sequential and bounded health checks for slow dependencies.
use product_os_router::flow_impl::observability::health::{
    HealthCheck, HealthCheckRegistry, HealthChecker, HealthStatus,
};
use std::{
    future::Future,
    num::NonZeroUsize,
    pin::Pin,
    time::{Duration, Instant},
};

struct SlowCheck(String, Duration);
impl HealthChecker for SlowCheck {
    fn name(&self) -> &str {
        &self.0
    }
    fn check(&self) -> Pin<Box<dyn Future<Output = HealthCheck> + Send + '_>> {
        Box::pin(async move {
            tokio::time::sleep(self.1).await;
            HealthCheck {
                name: self.0.clone(),
                status: HealthStatus::Healthy,
                details: None,
            }
        })
    }
}
fn main() {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut registry = HealthCheckRegistry::new();
            for i in 0..8 {
                registry.register(Box::new(SlowCheck(
                    format!("check-{i}"),
                    Duration::from_millis(5),
                )));
            }
            println!("mode,elapsed_us");
            for limit in [0, 1, 4, 8] {
                let start = Instant::now();
                let report = if limit == 0 {
                    registry.aggregate_health().await
                } else {
                    registry
                        .aggregate_health_with_limits(
                            NonZeroUsize::new(limit).unwrap(),
                            Duration::from_secs(1),
                        )
                        .await
                };
                assert_eq!(report.checks.len(), 8);
                assert_eq!(report.overall_status, HealthStatus::Healthy);
                println!("{limit},{}", start.elapsed().as_micros());
            }
            let report = registry
                .aggregate_health_with_limits(
                    NonZeroUsize::new(8).unwrap(),
                    Duration::from_millis(1),
                )
                .await;
            assert!(report
                .checks
                .iter()
                .all(|c| c.status == HealthStatus::Unhealthy));
            assert!(report
                .checks
                .iter()
                .enumerate()
                .all(|(i, c)| c.name == format!("check-{i}")));
        });
}
