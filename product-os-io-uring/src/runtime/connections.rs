//! Observe connection task results and bound shutdown draining.

use std::time::{Duration, Instant};

use product_os_log_trace::LogTrace;
use tokio::task::{JoinError, JoinSet};

pub(super) fn observe(result: Result<(), JoinError>, trace: &LogTrace, backend: &'static str) {
    if let Err(error) = result {
        if error.is_panic() {
            crate::events::emit_worker_failed(
                trace,
                backend,
                "connection_task",
                "connection_task_panicked",
            );
        }
    }
}

pub(super) async fn drain(
    tasks: &mut JoinSet<()>,
    timeout: Duration,
    trace: &LogTrace,
    backend: &'static str,
) {
    let start = Instant::now();
    let mut completed = 0u64;
    let mut failed = 0u64;
    let mut interrupted = 0u64;
    let drained = tokio::time::timeout(timeout, async {
        while let Some(result) = tasks.join_next().await {
            match result {
                Ok(()) => completed = completed.saturating_add(1),
                Err(error) => {
                    failed = failed.saturating_add(1);
                    observe(Err(error), trace, backend);
                }
            }
        }
    })
    .await
    .is_ok();
    if !drained {
        tasks.abort_all();
        while let Some(result) = tasks.join_next().await {
            match result {
                Ok(()) => completed = completed.saturating_add(1),
                Err(error) if error.is_cancelled() => interrupted = interrupted.saturating_add(1),
                Err(error) => {
                    failed = failed.saturating_add(1);
                    observe(Err(error), trace, backend);
                }
            }
        }
    }
    crate::events::emit_drain(
        trace,
        backend,
        completed,
        failed,
        interrupted,
        start.elapsed(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> std::result::Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .filter_map(|field| {
                    let value = match field.value {
                        FieldValue::Code(value) => value.to_owned(),
                        FieldValue::Count(value) => value.to_string(),
                        FieldValue::Explanation(value) => value.as_str().to_owned(),
                        _ => return None,
                    };
                    Some((field.key.to_owned(), value))
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().to_owned(), fields));
            Ok(())
        }
    }

    #[test]
    fn drain_reports_completed_panicked_and_interrupted_handlers() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let mut tasks = JoinSet::new();
                tasks.spawn(async {});
                tasks.spawn(async { panic!("private panic") });
                tasks.spawn(std::future::pending());
                drain(&mut tasks, Duration::from_millis(30), &trace, "portable").await;
                assert!(tasks.is_empty());
            });
        let events = capture.0.lock().unwrap();
        let fields = &events.last().unwrap().1;
        let value = |key: &str| {
            fields
                .iter()
                .find(|(name, _)| name == key)
                .unwrap()
                .1
                .as_str()
        };
        assert_eq!(value("outcome"), "interrupted");
        assert!(value("explanation").contains("1 completed, 1 failed and 1 interrupted"));
        assert!(events.iter().any(|(_, fields)| fields
            .iter()
            .any(|(_, value)| value == "connection_task_panicked")));
        assert!(!format!("{events:?}").contains("private panic"));
    }
}
