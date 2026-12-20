//! Observations for awaited actor steps; no page content or action payloads.
use product_os_browser::ProductOSError;
use product_os_log_trace::{Event, EventDescriptor, EventField, Explanation, FieldValue, LogTrace};
use std::{future::Future, time::Instant};

/// Runs one existing step whose result the crawler deliberately ignores.
/// The boolean reports whether a custom actor returned an action that is discarded.
pub(crate) async fn observe_step(
    trace: &LogTrace,
    stage: &'static str,
    actor_index: Option<usize>,
    future: impl Future<Output = Result<bool, ProductOSError>>,
) {
    let mut observation = Step {
        trace,
        stage,
        actor_index,
        started: Instant::now(),
        active: true,
    };
    let result = future.await;
    // Disarm before emission: a hook panic is not an interrupted browser operation.
    observation.active = false;
    match result {
        Ok(action_returned) => observation.emit(
            &crate::events::ACTOR_STEP_RETURNED,
            if action_returned { "returned_action_ignored" } else { "call_returned" },
            "returned",
            if action_returned {
                "The custom actor returned an action, which the crawler discards under its existing behavior. This event does not mean that action was executed or that page effects were persisted."
            } else {
                "The awaited step returned successfully. Custom actor actions, if any, are handled separately; a returned call does not establish whole-page processing, link ingestion, durable effects or crawl completion."
            },
            None,
        ),
        Err(error) => observation.emit(
            &crate::events::ACTOR_STEP_DEGRADED,
            "step_error_ignored", "continued",
            "The awaited step returned an error that the crawler does not propagate. Processing continues; later stages may see stale content or partial effects. Check the stage and typed cause before retrying browser actions.",
            Some(&error),
        ),
    }
}

struct Step<'a> {
    trace: &'a LogTrace,
    stage: &'static str,
    actor_index: Option<usize>,
    started: Instant,
    active: bool,
}

impl Step<'_> {
    fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        outcome: &'static str,
        explanation: &'static str,
        cause: Option<&ProductOSError>,
    ) {
        let mut fields = vec![
            EventField::new("operation", FieldValue::Code("actor_step")),
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed actor explanation"),
                ),
            ),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        if let Some(index) = self.actor_index {
            fields.push(EventField::new(
                "actor_index",
                FieldValue::Count(index as u64),
            ));
        }
        if let Some(error) = cause {
            let (reason, explanation) = crate::logging::browser_error_detail(error);
            fields.push(EventField::new("cause_reason", FieldValue::Code(reason)));
            fields.push(EventField::new(
                "cause_explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed browser cause"),
                ),
            ));
        }
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}

impl Drop for Step<'_> {
    fn drop(&mut self) {
        if self.active {
            let unwinding = std::thread::panicking();
            self.emit(
                if unwinding { &crate::events::ACTOR_STEP_PANICKED } else { &crate::events::ACTOR_STEP_INTERRUPTED },
                if unwinding { "panic_unwind" } else { "outcome_unconfirmed" },
                "unconfirmed",
                "The step was dropped before a result was observed. Browser or storage effects may already have occurred; dropping this future does not prove rollback or stop detached tasks. Check task cancellation or panic diagnostics before replaying actions.",
                None,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn diagnostic_actor_steps_report_returns_ignored_actions_and_typed_errors() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        for stage in [
            "refresh_before_scroll",
            "scroll",
            "refresh_before_click",
            "click",
        ] {
            observe_step(&trace, stage, None, async { Ok(false) }).await;
        }
        observe_step(&trace, "custom_actor", Some(0), async { Ok(false) }).await;
        observe_step(&trace, "custom_actor", Some(1), async { Ok(true) }).await;
        let cases = [
            (ProductOSError::Io("PRIVATE_io".into()), "browser_io_failed"),
            (
                ProductOSError::Timeout("PRIVATE_timeout".into()),
                "browser_timeout",
            ),
            (
                ProductOSError::Parse("PRIVATE_parse".into()),
                "browser_parse_failed",
            ),
            (
                ProductOSError::NotFound("PRIVATE_resource".into()),
                "browser_resource_missing",
            ),
            (
                ProductOSError::GenericError("PRIVATE_error".into()),
                "browser_failed",
            ),
        ];
        for (error, _) in &cases {
            observe_step(&trace, "custom_actor", Some(2), async {
                Err(error.clone())
            })
            .await;
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 11);
        for (code, fields) in records.iter().take(6) {
            assert_eq!(code, "product_os.crawler.actor_step.returned");
            assert!(fields.iter().any(|(key, _)| key == "duration_ms"));
            assert!(!fields.iter().any(|(key, _)| key == "cause_reason"));
        }
        assert!(records[5]
            .1
            .contains(&("reason".into(), "returned_action_ignored".into())));
        assert!(records[5].1.contains(&("actor_index".into(), "1".into())));
        assert!(!records[0].1.iter().any(|(key, _)| key == "actor_index"));
        for ((code, fields), (_, reason)) in records.iter().skip(6).zip(cases.iter()) {
            assert_eq!(code, "product_os.crawler.actor_step.degraded");
            assert!(fields.contains(&("cause_reason".into(), (*reason).into())));
            assert!(fields.contains(&("outcome".into(), "continued".into())));
        }
        use product_os_log_trace::tracing::{product_os_crawler_default_policy, EventLevel};
        for (descriptor, level) in [
            (&crate::events::ACTOR_STEP_RETURNED, EventLevel::Debug),
            (&crate::events::ACTOR_STEP_DEGRADED, EventLevel::Warn),
            (&crate::events::ACTOR_STEP_INTERRUPTED, EventLevel::Info),
            (&crate::events::ACTOR_STEP_PANICKED, EventLevel::Error),
        ] {
            product_os_log_trace::tracing::validate_policy_coverage(
                descriptor,
                product_os_log_trace::tracing::product_os_server_default_policy(
                    descriptor.code.as_str(),
                ),
                &[],
            )
            .unwrap();
            assert_eq!(
                product_os_crawler_default_policy(descriptor.code.as_str())
                    .unwrap()
                    .level,
                level
            );
        }
    }

    #[tokio::test]
    async fn diagnostic_actor_step_drop_and_unwind_do_not_claim_rollback() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        drop(observe_step(&trace, "click", None, std::future::pending()));
        assert!(capture.0.lock().unwrap().is_empty());
        let mut pending = Box::pin(observe_step(&trace, "scroll", None, std::future::pending()));
        std::future::poll_fn(|cx| {
            assert!(pending.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        drop(pending);
        let task_trace = trace.clone();
        assert!(tokio::spawn(async move {
            observe_step(&task_trace, "custom_actor", Some(3), async {
                panic!("injected actor panic")
            })
            .await;
        })
        .await
        .unwrap_err()
        .is_panic());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].0, "product_os.crawler.actor_step.interrupted");
        assert_eq!(records[1].0, "product_os.crawler.actor_step.panicked");
        assert!(records[1]
            .1
            .contains(&("reason".into(), "panic_unwind".into())));
        for (_, fields) in records.iter() {
            assert!(fields.contains(&("outcome".into(), "unconfirmed".into())));
            assert!(!fields.iter().any(|(key, _)| key == "cause_reason"));
        }
    }
}
