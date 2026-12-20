//! Crawler diagnostics never copy dynamic errors, URLs, or request data.
use crate::events;
use product_os_log_trace::{Event, EventDescriptor, EventField, Explanation, FieldValue, LogTrace};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

fn throttle_diagnostic_allowed(operation: &'static str) -> bool {
    static LAST_EMITTED: OnceLock<Mutex<HashMap<&'static str, Instant>>> = OnceLock::new();
    let diagnostics = LAST_EMITTED.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut last_emitted) = diagnostics.lock() else {
        return false;
    };
    let now = Instant::now();
    if last_emitted
        .get(operation)
        .is_some_and(|previous| now.duration_since(*previous) < Duration::from_secs(60))
    {
        return false;
    }
    last_emitted.insert(operation, now);
    true
}

pub(crate) fn emit_throttle_operation_failed(trace: &LogTrace, operation: &'static str) {
    if throttle_diagnostic_allowed(operation) {
        emit_operation_failed(trace, operation);
    }
}

pub(crate) fn emit_throttle_operation_degraded(trace: &LogTrace, operation: &'static str) {
    if throttle_diagnostic_allowed(operation) {
        emit_operation_degraded(trace, operation);
    }
}

fn detail(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    operation: &'static str,
    stage: &'static str,
    reason: &'static str,
    text: &'static str,
    outcome: &'static str,
    count: Option<u64>,
    duration: Option<u64>,
) {
    let mut fields = vec![
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(text).expect("reviewed explanation"),
            ),
        ),
    ];
    if let Some(count) = count {
        fields.push(EventField::new("link_count", FieldValue::Count(count)));
    }
    if let Some(duration) = duration {
        fields.push(EventField::new(
            "duration_ms",
            FieldValue::DurationMs(duration),
        ));
    }
    let _ = trace.emit(&Event::new(descriptor, &fields));
}

pub(crate) fn emit(trace: &LogTrace, descriptor: &'static EventDescriptor) {
    let (operation, reason, outcome, text) = match descriptor.code.as_str() {
        "product_os.crawler.seed.received" => ("seed", "received", "received", "The seed was received for processing; validation, state updates, and queue insertion have not yet succeeded."),
        "product_os.crawler.seed.accepted" => ("seed", "queue_returned", "accepted", "The queue backend returned success for the seed enqueue call. A sink backend may discard the request; this does not confirm a new persisted item, a download, or completion of the crawl."),
        "product_os.crawler.seed.skipped" => ("seed", "revisit_delay", "skipped", "The revisit policy did not allow another enqueue yet; no new request was inserted by this call."),
        _ => ("actor_setup", "initialized", "ready", "The crawler actor setup completed; this does not confirm every worker is healthy or that the crawl has completed."),
    };
    detail(
        trace, descriptor, operation, operation, reason, text, outcome, None, None,
    );
}

pub(crate) fn emit_url_rejected(trace: &LogTrace, reason: &'static str) {
    let text = match reason {
        "invalid_url" => "The seed is not a valid URL; check URL syntax.",
        "unsupported_scheme" => "The URL scheme is unsupported; use an allowed HTTP or HTTPS URL.",
        "host_missing" => "The seed does not provide the domain required by this crawl path; check host and domain configuration.",
        "seeder_lock_timeout" => "The seeder lock was not acquired within its timeout; check worker contention and blocked operations.",
        _ => "The URL is outside the configured crawl scope; check domain and crawl-method restrictions.",
    };
    detail(
        trace,
        &events::URL_REJECTED,
        "seed",
        "validate",
        reason,
        text,
        "rejected",
        None,
        None,
    );
}

pub(crate) fn emit_seed_admission(trace: &LogTrace, descriptor: &'static EventDescriptor) {
    let (reason, outcome, explanation) = match descriptor.code.as_str() {
        "product_os.crawler.seed.deferred" => ("concurrency_limit", "deferred", "The active crawl limit was reached and the pending-domain state write returned success. This does not confirm durable storage or eventual dispatch."),
        "product_os.crawler.seed.duplicate" => ("domain_present", "skipped", "The domain is already active or pending. No additional request was submitted by this seed call."),
        _ => ("crawl_ignored", "ignored", "The selected crawl method ignores domain crawling. No request was submitted by this seed call."),
    };
    detail(
        trace,
        descriptor,
        "seed",
        "admission",
        reason,
        explanation,
        outcome,
        None,
        None,
    );
}

pub(crate) fn emit_operation_failed(trace: &LogTrace, operation: &'static str) {
    let (reason, text) = match operation {
        "store_connection" => ("connection_failed", "A crawler store connection failed; check backend availability and configuration."),
        "proxy_start" => ("proxy_start_failed", "The proxy could not start; check listener availability and proxy configuration."),
        "browser_lock_timeout" => ("lock_timeout", "The browser lock was not acquired within ten seconds; check concurrent operations or a stalled browser task."),
        "response_url" => ("response_url_missing", "The response URL is unavailable or invalid; link scope cannot be established."),
        "link_parse" => ("link_parse_failed", "A candidate link could not be parsed; check extraction output and relative URL resolution."),
        "response_attribute" => ("attribute_missing", "The response is missing an attribute required by link processing."),
        "link_search" => ("link_search_failed", "Link extraction failed; check the search expression and response document type."),
        "request_serialization" => ("serialization_failed", "The crawl request could not be serialized for queue storage; check request representation."),
        "mutable_service_required" => ("mutable_service_required", "This lifecycle operation requires the mutable service API; the immutable path did not perform it."),
        "unsupported_operation" => ("unsupported_operation", "The requested crawler lifecycle operation is not implemented."),
        "visit_history_decode" => ("visit_history_invalid", "Stored visit history is not a valid timestamp; enqueue was not attempted. Check stored history integrity."),
        "visit_timestamp_invalid" => ("visit_timestamp_invalid", "The stored timestamp is outside the supported range; enqueue was not attempted."),
        "visit_age_overflow" => ("age_arithmetic_overflow", "The stored visit time is outside the supported age calculation range; enqueue was not attempted. Check stored history integrity."),
        "seed_state_read" => ("state_unavailable", "Visit history could not be read. The seed was not enqueued because the revisit decision could not be established. Check the typed storage cause before retrying."),
        "link_state_read" => ("state_unavailable", "Visit history could not be read. The discovered link was not enqueued because the revisit decision could not be established. Check the typed storage cause before retrying."),
        "throttle_initialization" => ("state_write_failed", "Throttle initialization stopped after a state write failed. Earlier throttle writes may already exist. Active-domain registration and enqueue were not attempted by this call; inspect state before retrying."),
        "registered_enqueue_unconfirmed" => ("enqueue_unconfirmed", "The active-domain registration returned successfully, but enqueue did not return success. Queue insertion may be unconfirmed and the domain may remain registered. Inspect both stores before retrying or removing the registration."),
        "dispatch_state_read" => ("state_unavailable", "A visit or throttle state read failed after the request was removed from the queue. Dispatch was withheld and the pass stopped. Earlier throttle writes may remain. Inspect the requeue outcome and typed storage cause before retrying."),
        "throttle_timestamp_decode" => ("throttle_timestamp_invalid", "The stored throttle window time is invalid. The current request was not dispatched. Earlier queue removals or state writes may remain; inspect stored state before retrying."),
        "statistics_decode" => ("statistics_invalid", "Stored seeder statistics could not be decoded. The current request was not dispatched and the invalid value was preserved. Earlier queue removals or writes may remain."),
        "statistics_encode" => ("statistics_encode_failed", "Updated seeder statistics could not be serialized. The statistics write was not attempted and this request was not dispatched; earlier effects may remain."),
        "throttle_counter_overflow" => ("arithmetic_overflow", "A stored throttle counter reached its numeric limit. The current increment was not applied and this request was not dispatched; prior state writes or queue removal may remain. Inspect persisted throttle state."),
        "throttle_arithmetic_overflow" => ("arithmetic_overflow", "Throttle configuration and stored state exceeded the supported numeric range. The current adjustment was not applied; earlier counter writes may remain. Inspect limits and persisted state."),
        "throttle_wait_overflow" => ("wait_arithmetic_overflow", "The throttle wait duration exceeded the supported arithmetic range. The current request was not dispatched; the request was already removed from the queue and earlier state writes may remain."),
        "throttle_wait_invalid" => ("wait_duration_invalid", "The calculated throttle wait was negative or outside the supported duration range. The current request was not dispatched; the request was already removed from the queue and earlier state writes may remain."),
        "throttle_config_invalid" => ("multiplier_zero", "Throttle adjustment requires a nonzero multiplier. The current adjustment was not applied; check the crawler throttling configuration."),
        "state_serialization" => ("state_encode_failed", "Crawler state could not be serialized. The state write was not attempted; earlier operations may have completed."),
        "queue_decode" => ("queue_record_invalid", "The removed queue item could not be decoded as a crawl request; the item was removed but cannot be downloaded."),
        _ => ("operation_failed", "The crawler operation failed; inspect its stage and dependency diagnostics for more detail."),
    };
    detail(
        trace,
        if matches!(
            operation,
            "mutable_service_required" | "unsupported_operation"
        ) {
            &events::OPERATION_REJECTED
        } else {
            &events::OPERATION_FAILED
        },
        operation,
        operation,
        reason,
        text,
        if matches!(
            operation,
            "mutable_service_required" | "unsupported_operation"
        ) {
            "rejected"
        } else {
            "failed"
        },
        None,
        None,
    );
}

pub(crate) fn emit_operation_degraded(trace: &LogTrace, operation: &'static str) {
    let (stage, reason, text) = match operation {
        "throttle_clock_skew" => (
            "throttle_window",
            "future_window_time",
            "The stored throttle window is later than the current clock. Its age was treated as zero so the wait remains bounded by the configured rate interval; check clock synchronization and stored state.",
        ),
        "admission_state_lock_recovered" => (
            "admission_state",
            "lock_poison_recovered",
            "The admission state lock was poisoned after a panic. The lock was recovered and this admission operation continued; inspect prior partial writes.",
        ),
        _ => (
            "crawler_operation",
            "continued_with_degraded_state",
            "The crawler continued after detecting an unusual state condition; inspect the operation stage and reviewed reason.",
        ),
    };
    detail(
        trace,
        &events::OPERATION_DEGRADED,
        operation,
        stage,
        reason,
        text,
        "continued",
        None,
        None,
    );
}

pub(crate) fn emit_store_error(
    trace: &LogTrace,
    operation: &'static str,
    error: &product_os_store::ProductOSStoreError,
    continued: bool,
) {
    let (reason, text) = error.diagnostic_detail();
    let mut fields = vec![
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("stage", FieldValue::Code(operation)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "outcome",
            FieldValue::Code(if continued { "continued" } else { "failed" }),
        ),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(text).expect("reviewed storage explanation"),
            ),
        ),
    ];
    if let Some(location) = error.diagnostic_location() {
        fields.push(EventField::new(
            "cause_location",
            FieldValue::CodeLocation(location),
        ));
    }
    let descriptor = if continued {
        &events::OPERATION_DEGRADED
    } else {
        &events::OPERATION_FAILED
    };
    let _ = trace.emit(&Event::new(descriptor, &fields));
}

pub(crate) fn browser_error_detail(
    error: &product_os_browser::ProductOSError,
) -> (&'static str, &'static str) {
    use product_os_browser::ProductOSError;
    match error {
        ProductOSError::Io(_) => ("browser_io_failed", "Browser file or network I/O failed; inspect the browser transport and resource availability."),
        ProductOSError::Timeout(_) => ("browser_timeout", "The browser operation timed out; check page responsiveness and transport health."),
        ProductOSError::Parse(_) => ("browser_parse_failed", "The browser could not parse or validate the operation input or response."),
        ProductOSError::NotFound(_) => ("browser_resource_missing", "A required browser resource was not found; check window and session lifecycle."),
        _ => ("browser_failed", "The browser reported an operation failure; no raw browser error or page content is exported."),
    }
}

pub(crate) fn emit_browser_error(
    trace: &LogTrace,
    operation: &'static str,
    error: &product_os_browser::ProductOSError,
) {
    let (reason, text) = browser_error_detail(error);
    detail(
        trace,
        &events::OPERATION_FAILED,
        operation,
        operation,
        reason,
        text,
        "failed",
        None,
        None,
    );
}

pub(crate) fn emit_download_completed(trace: &LogTrace, elapsed: std::time::Duration) {
    detail(trace, &events::DOWNLOAD_COMPLETED, "download", "browser_download", "completed", "The browser download call completed; this does not confirm successful link ingestion, artifact persistence, or completion of the whole crawl.", "completed", None, Some(elapsed.as_millis().min(u64::MAX as u128) as u64));
}
pub(crate) fn emit_links_discovered(trace: &LogTrace, count: usize) {
    detail(trace, &events::LINK_SET_DISCOVERED, "link_extract", "extract", "candidates_found", "Link extraction returned candidate links; the count is before URL validation, deduplication, and enqueue outcomes.", "completed", Some(count as u64), None);
}

#[derive(Default)]
pub(crate) struct LinkSummary {
    pub candidates: u64,
    pub invalid: u64,
    pub out_of_scope: u64,
    pub revisit_skipped: u64,
    pub queue_returned: u64,
    pub failed: u64,
}

pub(crate) fn emit_link_summary(
    trace: &LogTrace,
    summary: &LinkSummary,
    elapsed: std::time::Duration,
) {
    let fields = [
        EventField::new("link_count", FieldValue::Count(summary.candidates)),
        EventField::new("invalid_count", FieldValue::Count(summary.invalid)),
        EventField::new("out_of_scope_count", FieldValue::Count(summary.out_of_scope)),
        EventField::new("revisit_skipped_count", FieldValue::Count(summary.revisit_skipped)),
        EventField::new("queue_returned_count", FieldValue::Count(summary.queue_returned)),
        EventField::new("failed_count", FieldValue::Count(summary.failed)),
        EventField::new("duration_ms", FieldValue::DurationMs(elapsed.as_millis().min(u64::MAX as u128) as u64)),
        EventField::new("reason", FieldValue::Code(if summary.failed > 0 { "candidate_failures" } else { "candidates_processed" })),
        EventField::new("outcome", FieldValue::Code(if summary.failed > 0 { "partial" } else { "processed" })),
        EventField::new("explanation", FieldValue::Explanation(Explanation::from_reviewed(
            "One extracted link set was processed. Counts distinguish parse, scope, revisit and queue-call outcomes. A successful queue call may be a sink acknowledgment and does not confirm persistence or completion of the crawl."
        ).expect("reviewed link summary explanation"))),
    ];
    let _ = trace.emit(&Event::new(&events::LINK_SET_PROCESSED, &fields));
}

pub(crate) fn decode_queue_result(
    trace: &LogTrace,
    result: Result<String, product_os_store::ProductOSStoreError>,
) -> Option<product_os_browser::Request> {
    match result {
        Ok(serialized) => match serde_json::from_str(&serialized) {
            Ok(request) => Some(request),
            Err(error) => {
                let (reason, explanation) = match error.classify() {
                    serde_json::error::Category::Syntax => ("queue_json_syntax", "The removed queue record contains invalid JSON syntax. It cannot be downloaded; check the queue producer and stored record integrity."),
                    serde_json::error::Category::Eof => ("queue_json_incomplete", "The removed queue record ended before JSON decoding completed. The item has been removed and cannot be downloaded by this call; check the queue producer."),
                    serde_json::error::Category::Data => ("queue_request_invalid", "The removed JSON does not match the crawl request representation. The item has been removed and cannot be downloaded by this call; check producer compatibility."),
                    serde_json::error::Category::Io => ("queue_decode_io", "JSON decoding reported an I/O error for the removed queue record. The item has been removed and cannot be downloaded by this call."),
                };
                detail(
                    trace,
                    &events::OPERATION_FAILED,
                    "queue_decode",
                    "request_decode",
                    reason,
                    explanation,
                    "failed",
                    None,
                    None,
                );
                None
            }
        },
        Err(product_os_store::ProductOSStoreError::BackendError {
            kind: product_os_store::StoreFailureKind::QueueEmpty,
            ..
        }) => None,
        Err(error) => {
            emit_store_error(trace, "queue_remove", &error, true);
            None
        }
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use product_os_log_trace::{EmitError, EventHook};
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|f| {
                    (
                        f.key.into(),
                        match f.value {
                            FieldValue::Code(v) => v.into(),
                            FieldValue::Explanation(v) => v.as_str().into(),
                            FieldValue::Count(v) | FieldValue::DurationMs(v) => v.to_string(),
                            FieldValue::CodeLocation(v) => {
                                format!("{}:{}", v.component(), v.path())
                            }
                            _ => panic!("unexpected field"),
                        },
                    )
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), fields));
            Ok(())
        }
    }
    #[test]
    fn link_summary_keeps_candidate_outcomes_separate_from_persistence() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let summary = LinkSummary {
            candidates: 8,
            invalid: 1,
            out_of_scope: 2,
            revisit_skipped: 1,
            queue_returned: 3,
            failed: 1,
        };
        emit_link_summary(&trace, &summary, std::time::Duration::from_millis(7));
        let records = capture.0.lock().unwrap();
        assert_eq!(records[0].0, "product_os.crawler.links.processed");
        for (key, value) in [
            ("link_count", "8"),
            ("invalid_count", "1"),
            ("out_of_scope_count", "2"),
            ("revisit_skipped_count", "1"),
            ("queue_returned_count", "3"),
            ("failed_count", "1"),
            ("outcome", "partial"),
            ("duration_ms", "7"),
        ] {
            assert!(records[0].1.contains(&(key.into(), value.into())));
        }
        assert!(records[0]
            .1
            .iter()
            .any(|(key, value)| key == "explanation" && value.contains("sink")));
    }
    #[test]
    fn diagnostic_queue_decode_empty_and_storage_failures() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        assert!(decode_queue_result(&trace, Ok("PRIVATE_INVALID_REQUEST".into())).is_none());
        assert!(decode_queue_result(
            &trace,
            Err(product_os_store::ProductOSStoreError::BackendError {
                kind: product_os_store::StoreFailureKind::QueueEmpty,
                stage: "queue_remove",
                message: "PRIVATE_EMPTY".into(),
                location: None,
            })
        )
        .is_none());
        assert!(decode_queue_result(
            &trace,
            Err(product_os_store::ProductOSStoreError::ConnectionError(
                "PRIVATE_CONNECTION".into()
            ))
        )
        .is_none());
        let request = product_os_browser::Request::new();
        assert!(
            decode_queue_result(&trace, Ok(serde_json::to_string(&request).unwrap())).is_some()
        );
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert!(records[0]
            .1
            .contains(&("reason".into(), "queue_json_syntax".into())));
        assert!(records[1]
            .1
            .contains(&("outcome".into(), "continued".into())));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[test]
    fn diagnostic_lifecycle_causes_and_manifest_policy() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        emit(&trace, &events::SEED_RECEIVED);
        emit(&trace, &events::SEED_ACCEPTED);
        emit(&trace, &events::SEED_SKIPPED);
        emit(&trace, &events::CRAWL_STARTED);
        emit_url_rejected(&trace, "invalid_url");
        emit_browser_error(
            &trace,
            "download",
            &product_os_browser::ProductOSError::Timeout("PRIVATE_URL".into()),
        );
        emit_links_discovered(&trace, 12);
        emit_download_completed(&trace, std::time::Duration::from_millis(25));
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 8);
        assert!(records[0]
            .1
            .contains(&("outcome".into(), "received".into())));
        assert!(records[1]
            .1
            .contains(&("outcome".into(), "accepted".into())));
        assert!(records[5]
            .1
            .contains(&("reason".into(), "browser_timeout".into())));
        assert!(records[7].1.contains(&("duration_ms".into(), "25".into())));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
        for descriptor in events::ALL {
            assert_eq!(
                product_os_log_trace::tracing::validate_policy_coverage(
                    descriptor,
                    product_os_log_trace::tracing::product_os_server_default_policy(
                        descriptor.code.as_str()
                    ),
                    &[]
                ),
                Ok(())
            );
        }
    }
}

/// A malformed visit timestamp preserves the follower's existing permissive fallback.
pub(crate) fn emit_visit_history_fallback(trace: &LogTrace, error: Option<&serde_json::Error>) {
    let reason = match error.map(serde_json::Error::classify) {
        Some(serde_json::error::Category::Eof) => "json_eof",
        Some(serde_json::error::Category::Syntax) => "json_syntax",
        Some(serde_json::error::Category::Data) => "json_data",
        Some(serde_json::error::Category::Io) => "json_io",
        None => "visit_timestamp_invalid",
    };
    detail(trace, &events::OPERATION_DEGRADED, "link_enqueue", "visit_history_decode", reason,
        "Stored visit history could not be interpreted as a supported timestamp. The follower's existing fallback permits an enqueue attempt without enforcing the revisit delay; check stored history integrity. This is not evidence of a first visit or successful queue persistence.",
        "enqueue_permitted", None, None);
}

pub(crate) fn emit_visit_history_age_fallback(trace: &LogTrace) {
    detail(
        trace,
        &events::OPERATION_DEGRADED,
        "link_enqueue",
        "visit_age",
        "age_arithmetic_overflow",
        "Stored visit history exceeded the supported age calculation range. The follower preserves its permissive fallback and permits an enqueue attempt without enforcing the revisit delay; inspect stored history integrity. This is not evidence of queue persistence.",
        "enqueue_permitted",
        None,
        None,
    );
}
