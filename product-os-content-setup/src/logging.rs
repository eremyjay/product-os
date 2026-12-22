//! Reviewed import diagnostics; no file names, paths, content, or raw errors.
use crate::events;
use product_os_log_trace::{Event, EventDescriptor, EventField, Explanation, FieldValue, LogTrace};

fn emit_fields(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    operation: &'static str,
    reason: &'static str,
    outcome: &'static str,
    explanation: &str,
    step: Option<&'static str>,
    count: Option<usize>,
) {
    let mut fields = vec![
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed explanation"),
            ),
        ),
    ];
    if let Some(step) = step {
        fields.push(EventField::new("step", FieldValue::Code(step)));
    }
    if let Some(count) = count {
        fields.push(EventField::new(
            "asset_count",
            FieldValue::Count(count as u64),
        ));
    }
    let _ = trace.emit(&Event::new(descriptor, &fields));
}
pub(crate) fn emit(trace: &LogTrace, descriptor: &'static EventDescriptor) {
    let completed = descriptor.code == events::CONTENT_SETUP_COMPLETED.code;
    emit_fields(
        trace,
        descriptor,
        "import",
        if completed {
            "enabled_stages_finished"
        } else {
            "child_operation_failed"
        },
        if completed { "completed" } else { "stopped" },
        if completed {
            "The configured import returned successfully after its enabled stages. Disabled categories and retained existing rows are not newly imported items."
        } else {
            "A child import operation failed and this import stopped. Inspect its preceding causal event; earlier writes may remain applied because the import is not one transaction."
        },
        None,
        None,
    );
}
pub(crate) fn emit_stage(trace: &LogTrace, step: &'static str) {
    emit_fields(trace, &events::SETUP_STAGE, "stage", "stage_reached", "progress", "The import reached this stage marker; this alone does not confirm all items in the category were imported.", Some(step), None);
}

pub(crate) struct ImportStages<'a> {
    trace: &'a LogTrace,
    current: Option<(&'static str, std::time::Instant)>,
}

impl<'a> ImportStages<'a> {
    pub(crate) fn new(trace: &'a LogTrace) -> Self {
        Self { trace, current: None }
    }

    pub(crate) fn enter(&mut self, step: &'static str) {
        self.finish_current(true);
        emit_stage(self.trace, step);
        self.current = Some((step, std::time::Instant::now()));
    }

    pub(crate) fn finish_current(&mut self, completed: bool) {
        let Some((step, started)) = self.current.take() else { return; };
        if !self.trace.enabled(&events::SETUP_STAGE, product_os_log_trace::DetailLevel::Standard) { return; }
        let fields = [
            EventField::new("operation", FieldValue::Code("stage")),
            EventField::new("reason", FieldValue::Code(if completed { "stage_returned" } else { "stage_unconfirmed" })),
            EventField::new("outcome", FieldValue::Code(if completed { "completed" } else { "unconfirmed" })),
            EventField::new("explanation", FieldValue::Explanation(Explanation::from_reviewed(
                "The stage boundary returned or ended. Disabled work and retained rows are not newly imported items; prior writes may remain applied."
            ).expect("reviewed explanation"))),
            EventField::new("step", FieldValue::Code(step)),
            EventField::new("duration_ms", FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64)),
        ];
        let _ = self.trace.emit(&Event::new(&events::SETUP_STAGE, &fields));
    }
}

impl Drop for ImportStages<'_> {
    fn drop(&mut self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.finish_current(false)));
    }
}
pub(crate) struct AssetProgress<'a> {
    trace: &'a LogTrace,
    started: std::time::Instant,
    pub(crate) operation: &'static str,
    pub(crate) observed_files: u64,
    pub(crate) processed: u64,
    pub(crate) skipped_paths: u64,
    finished: bool,
}
impl<'a> AssetProgress<'a> {
    pub(crate) fn new(trace: &'a LogTrace) -> Self {
        Self {
            trace,
            started: std::time::Instant::now(),
            operation: "asset_walk",
            observed_files: 0,
            processed: 0,
            skipped_paths: 0,
            finished: false,
        }
    }
    pub(crate) fn finish(&mut self, failed: bool) {
        self.finished = true;
        self.emit(
            if failed {
                &events::ASSET_BATCH_FAILED
            } else {
                &events::ASSETS_DISCOVERED
            },
            if failed {
                "child_operation_failed"
            } else {
                "category_processed"
            },
            if failed { "stopped" } else { "completed" },
        );
    }
    fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        outcome: &'static str,
    ) {
        let explanation = "Counts report UTF-8 regular files encountered, files whose processing returned success, and non-UTF-8 paths skipped. Processed files are not newly inserted rows. Earlier writes may remain applied; an unconfirmed in-flight write may also have taken effect. Hidden and depth-filtered entries are outside these counts.";
        let fields = [
            EventField::new("operation", FieldValue::Code(self.operation)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed explanation"),
                ),
            ),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
            EventField::new("asset_count", FieldValue::Count(self.processed)),
            EventField::new("observed_files", FieldValue::Count(self.observed_files)),
            EventField::new("skipped_paths", FieldValue::Count(self.skipped_paths)),
        ];
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}
impl Drop for AssetProgress<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.emit(
                &events::ASSET_BATCH_INTERRUPTED,
                "scope_ended",
                "unconfirmed",
            );
        }
    }
}
pub(crate) fn store_failed(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    operation: &'static str,
    error: &product_os_store::ProductOSStoreError,
) {
    let (reason, cause) = error.diagnostic_detail();
    emit_fields(
        trace,
        descriptor,
        operation,
        reason,
        "failed",
        &format!("The import storage operation failed; prior writes may remain applied. {cause}"),
        None,
        None,
    );
}
pub(crate) fn io_failed(trace: &LogTrace, operation: &'static str, error: Option<&std::io::Error>) {
    use std::io::ErrorKind;
    let (reason, hint) = match error.map(std::io::Error::kind) {
        Some(ErrorKind::NotFound) => ("path_missing", "Check that the configured import root and required files exist."),
        Some(ErrorKind::PermissionDenied) => ("permission_denied", "Check read and directory traversal permissions."),
        Some(ErrorKind::InvalidData) => ("invalid_data", "Check file encoding and content format; text imports require valid UTF-8."),
        Some(ErrorKind::Interrupted) => ("io_interrupted", "The filesystem operation was interrupted; no automatic retry is established here."),
        Some(ErrorKind::UnexpectedEof) => ("unexpected_eof", "The input ended before the filesystem operation completed."),
        Some(_) => ("io_failed", "Check filesystem health and whether the input changed during import."),
        None => ("directory_walk_failed", "Directory traversal failed without an underlying I/O cause; check symbolic-link loops and traversal constraints."),
    };
    emit_fields(
        trace,
        &events::OPERATION_FAILED,
        operation,
        reason,
        "failed",
        &format!(
            "The local import filesystem operation failed; prior writes may remain applied. {hint}"
        ),
        None,
        None,
    );
}

pub(crate) fn ignored(
    trace: &LogTrace,
    operation: &'static str,
    reason: &'static str,
    explanation: &'static str,
    count: usize,
    degraded: bool,
) {
    let fields = [
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "outcome",
            FieldValue::Code(if degraded {
                "continued_with_omissions"
            } else {
                "skipped"
            }),
        ),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed explanation"),
            ),
        ),
        EventField::new("ignored_count", FieldValue::Count(count as u64)),
    ];
    let _ = trace.emit(&Event::new(
        if degraded {
            &events::OPERATION_DEGRADED
        } else {
            &events::OPERATION_SKIPPED
        },
        &fields,
    ));
}
pub(crate) fn json_ignored(trace: &LogTrace, operation: &'static str, error: &serde_json::Error) {
    let reason = match error.classify() {
        serde_json::error::Category::Syntax => "json_syntax",
        serde_json::error::Category::Eof => "json_truncated",
        serde_json::error::Category::Data => "json_shape",
        serde_json::error::Category::Io => "json_read_failed",
    };
    ignored(trace, operation, reason, "The JSON item was ignored and import continued; check syntax and content shape. Existing defaults or earlier configuration remain in effect, and completion will not mean every input was applied.", 1, true);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    pub(crate) struct Capture(pub(crate) Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl product_os_log_trace::EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|f| {
                    (
                        f.key.to_owned(),
                        match f.value {
                            FieldValue::Code(v) => v.to_owned(),
                            FieldValue::Explanation(v) => v.as_str().to_owned(),
                            FieldValue::Count(v) | FieldValue::DurationMs(v) => v.to_string(),
                            _ => panic!("unexpected field"),
                        },
                    )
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
    fn stage_durations_distinguish_returned_and_unconfirmed_work() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        {
            let mut stages = ImportStages::new(&trace);
            stages.enter("site");
            stages.enter("templates");
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 4);
        for (index, step, outcome) in [(1, "site", "completed"), (3, "templates", "unconfirmed")] {
            let fields = &records[index].1;
            assert!(fields.iter().any(|(k, v)| k == "step" && v == step));
            assert!(fields.iter().any(|(k, v)| k == "outcome" && v == outcome));
            assert!(fields.iter().any(|(k, _)| k == "duration_ms"));
        }
    }
    pub(crate) fn fixture() -> (
        Arc<product_os_store::ProductOSRelationalStore>,
        LogTrace,
        Arc<Capture>,
    ) {
        let config = product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sink,
            host: "PRIVATE_HOST".into(),
            port: 5432,
            secure: false,
            db_name: "PRIVATE_DB".into(),
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
            connection_url: None,
        };
        let capture = Arc::new(Capture::default());
        (
            Arc::new(product_os_store::ProductOSRelationalStore::try_new(&config).unwrap()),
            LogTrace::from_arc(capture.clone()),
            capture,
        )
    }
    #[test]
    fn diagnostic_import_contract_typed_causes_and_privacy() {
        let (_, trace, capture) = fixture();
        for kind in [
            std::io::ErrorKind::NotFound,
            std::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::InvalidData,
        ] {
            io_failed(
                &trace,
                "template_read",
                Some(&std::io::Error::new(kind, "PRIVATE_FILE")),
            );
        }
        store_failed(
            &trace,
            &events::REFERENCE_CHECK_FAILED,
            "reference_lookup",
            &product_os_store::ProductOSStoreError::ConnectionError("PRIVATE_DATABASE".into()),
        );
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 4);
        for (index, reason) in ["path_missing", "permission_denied", "invalid_data"]
            .iter()
            .enumerate()
        {
            assert!(records[index]
                .1
                .iter()
                .any(|(k, v)| k == "reason" && v == reason));
        }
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
    #[tokio::test]
    async fn diagnostic_import_real_asset_walk_and_processed_count() {
        let (store, trace, capture) = fixture();
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("PRIVATE_MISSING");
        let mut random = product_os_security::RandomGenerator::new(None);
        assert!(crate::assets::add_files_to_database_with_log_trace(
            store.clone(),
            &mut random,
            product_os_content::ProductOSContentAssetType::Source,
            "/PRIVATE_ASSETS/".into(),
            missing.to_str().unwrap().to_owned(),
            false,
            true,
            &trace
        )
        .await
        .is_err());
        std::fs::write(
            directory.path().join("PRIVATE_FILE.txt"),
            b"PRIVATE_PAYLOAD",
        )
        .unwrap();
        crate::assets::add_files_to_database_with_log_trace(
            store,
            &mut random,
            product_os_content::ProductOSContentAssetType::Source,
            "/PRIVATE_ASSETS/".into(),
            directory.path().to_str().unwrap().to_owned(),
            false,
            true,
            &trace,
        )
        .await
        .unwrap();
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 3);
        assert_eq!(records[0].0, events::OPERATION_FAILED.code.as_str());
        assert!(records[0]
            .1
            .iter()
            .any(|(k, v)| k == "reason" && v == "path_missing"));
        assert_eq!(records[2].0, events::ASSETS_DISCOVERED.code.as_str());
        assert!(records[2]
            .1
            .iter()
            .any(|(k, v)| k == "asset_count" && v == "1"));
        assert_eq!(records[1].0, events::ASSET_BATCH_FAILED.code.as_str());
        assert!(records[1]
            .1
            .iter()
            .any(|(k, v)| k == "asset_count" && v == "0"));
        assert!(records[1]
            .1
            .iter()
            .any(|(k, v)| k == "observed_files" && v == "0"));
        assert!(records[2]
            .1
            .iter()
            .any(|(k, v)| k == "observed_files" && v == "1"));
        assert!(records[2].1.iter().any(|(k, _)| k == "duration_ms"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[tokio::test]
    async fn diagnostic_import_completion_once_for_disabled_categories() {
        let (store, trace, capture) = fixture();
        crate::setup_site_content_async_with_log_trace(
            crate::config::Content::default(),
            store,
            trace,
        )
        .await
        .unwrap();
        let records = capture.0.lock().unwrap();
        assert_eq!(
            records
                .iter()
                .filter(|(code, _)| code == events::CONTENT_SETUP_COMPLETED.code.as_str())
                .count(),
            1
        );
        assert!(!records
            .iter()
            .any(|(code, _)| code == events::ASSETS_DISCOVERED.code.as_str()));
    }
    #[tokio::test]
    async fn diagnostic_asset_partial_progress_and_interruption_do_not_claim_rollback() {
        use std::{future::Future, task::Poll};
        let (_, trace, capture) = fixture();
        {
            let mut progress = AssetProgress::new(&trace);
            progress.operation = "asset_process";
            progress.observed_files = 3;
            progress.processed = 2;
            progress.skipped_paths = 1;
            progress.finish(true);
        }
        let mut future = Box::pin(async {
            let mut progress = AssetProgress::new(&trace);
            progress.operation = "asset_process";
            progress.observed_files = 2;
            progress.processed = 1;
            std::future::pending::<()>().await;
            progress.finish(false);
        });
        std::future::poll_fn(|cx| {
            assert!(future.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(future);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].0, events::ASSET_BATCH_FAILED.code.as_str());
        assert_eq!(records[1].0, events::ASSET_BATCH_INTERRUPTED.code.as_str());
        for (record, observed, processed, outcome) in [
            (&records[0], "3", "2", "stopped"),
            (&records[1], "2", "1", "unconfirmed"),
        ] {
            assert!(record
                .1
                .iter()
                .any(|(k, v)| k == "observed_files" && v == observed));
            assert!(record
                .1
                .iter()
                .any(|(k, v)| k == "asset_count" && v == processed));
            assert!(record.1.iter().any(|(k, v)| k == "outcome" && v == outcome));
        }
        assert!(records[0]
            .1
            .iter()
            .any(|(k, v)| k == "skipped_paths" && v == "1"));
    }
}
