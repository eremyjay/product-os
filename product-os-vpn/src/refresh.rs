//! Configuration refresh diagnostics, preserving partial progress without raw paths.
use crate::{events, logging};
use product_os_log_trace::{EventField, FieldValue, LogTrace};
use product_os_request::ProductOSClient;
use product_os_utilities::ProductOSError;
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::Instant,
};

struct Progress<'a> {
    trace: &'a LogTrace,
    started: Instant,
    stage: &'static str,
    discovered: u64,
    updated: u64,
    unchanged: u64,
    finished: bool,
}
impl<'a> Progress<'a> {
    fn new(trace: &'a LogTrace) -> Self {
        Self {
            trace,
            started: Instant::now(),
            stage: "configuration",
            discovered: 0,
            updated: 0,
            unchanged: 0,
            finished: false,
        }
    }
    fn stage(&mut self, stage: &'static str) {
        self.stage = stage;
        logging::emit_stage(self.trace, stage);
    }
    fn failure(&self, reason: &'static str, text: &'static str) {
        logging::detail(
            self.trace,
            &events::CONFIGURATION_FAILED,
            self.stage,
            reason,
            "failed",
            text,
            Some(self.started.elapsed()),
            &[],
        );
    }
    fn io(&self, error: &std::io::Error) -> ProductOSError {
        logging::io_failure(
            self.trace,
            &events::CONFIGURATION_FAILED,
            self.stage,
            error,
            Some(self.started.elapsed()),
        );
        ProductOSError::GenericError(error.to_string())
    }
    fn zip(&self, error: zip::result::ZipError) -> ProductOSError {
        use zip::result::ZipError;
        let (reason,text)=match &error {
            ZipError::Io(error)=>return self.io(error),
            ZipError::InvalidArchive(_)=>("archive_invalid","The archive structure is invalid or corrupt. Check the downloaded format and completeness; prior extraction writes may remain."),
            ZipError::UnsupportedArchive(_)=>("archive_unsupported","The archive uses an unsupported format or protection feature. Check provider archive compatibility; no arbitrary archive message is logged."),
            ZipError::FileNotFound=>("archive_entry_missing","A required archive entry was not found during processing; verify archive completeness."),
            ZipError::InvalidPassword=>("archive_password_invalid","Archive decryption rejected the supplied password. Check the expected archive format and access configuration."),
            _=>("archive_error_unclassified","Archive processing failed with an unrecognized category; check archive-library compatibility and protected local diagnostics."),
        };
        self.failure(reason, text);
        ProductOSError::GenericError(error.to_string())
    }
    fn summary(
        &self,
        descriptor: &'static product_os_log_trace::EventDescriptor,
        reason: &'static str,
        outcome: &'static str,
        text: &'static str,
    ) {
        logging::detail(
            self.trace,
            descriptor,
            self.stage,
            reason,
            outcome,
            text,
            Some(self.started.elapsed()),
            &[
                EventField::new("discovered", FieldValue::Count(self.discovered)),
                EventField::new("updated", FieldValue::Count(self.updated)),
                EventField::new("unchanged", FieldValue::Count(self.unchanged)),
            ],
        );
    }
    fn finish(&mut self, success: bool) {
        self.finished = true;
        if success {
            self.summary(&events::REFRESH_COMPLETED,"refresh_finished","completed","Requested refresh stages completed. Updated counts successful file writes; unchanged counts files needing no normalization. These counts do not establish durable storage, valid credentials, or a working VPN.");
        } else {
            self.summary(&events::REFRESH_FAILED,"refresh_failed","partial","Refresh stopped after a failure. Earlier archive extraction and successful file writes may remain, and a failing write may have truncated or partially changed its target. Counts show only confirmed normalization progress. No rollback or complete archive extraction is claimed.");
        }
    }
}
impl Drop for Progress<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.summary(&events::REFRESH_INTERRUPTED,"scope_ended","unconfirmed","The refresh scope ended before observing a result. Earlier writes may persist and in-flight work is unconfirmed; this is not a rollback or remote cancellation guarantee.");
        }
    }
}
pub(crate) async fn run(
    base: &Path,
    source: Option<&str>,
    download: bool,
    extract: bool,
    trace: &LogTrace,
) -> Result<(), ProductOSError> {
    let mut progress = Progress::new(trace);
    let result = run_inner(base, source, download, extract, &mut progress).await;
    progress.finish(result.is_ok());
    result
}
async fn run_inner(
    base: &Path,
    source: Option<&str>,
    download: bool,
    extract: bool,
    p: &mut Progress<'_>,
) -> Result<(), ProductOSError> {
    let archive_path = base.join("../nordvpn_openvpn.zip");
    if download {
        p.stage("request_archive");
        let source=source.ok_or_else(|| {
            p.failure("archive_source_missing","Download was requested without an archive URL. Configure the provider source before refreshing; no request was sent.");
            ProductOSError::GenericError("VPN archive source is missing".into())
        })?;
        let mut client = product_os_request::ProductOSRequestClient::new();
        client.set_log_trace(p.trace.clone());
        let request = client.new_request(product_os_request::Method::GET, source);
        let response=client.request(request).await.map_err(|error| {
            p.failure("archive_request_failed","The archive request failed before a response was available. Inspect request-level timeout, TLS, and transport diagnostics; the endpoint is excluded.");
            ProductOSError::GenericError(error.to_string())
        })?;
        if !response
            .try_status()
            .is_some_and(|status| status.is_success())
        {
            p.failure("archive_http_rejected","The archive response did not have a successful HTTP status. Inspect request-level status diagnostics; no response body was written as an archive.");
            return Err(ProductOSError::GenericError(
                "VPN archive response status was not successful".into(),
            ));
        }
        p.stage("download_archive");
        let bytes=client.bytes(response).await.map_err(|error| {
            p.failure("archive_body_failed","The archive body could not be read completely. Inspect request-level body diagnostics; no archive file was written by this stage.");
            ProductOSError::GenericError(error.to_string())
        })?;
        p.stage("archive_create");
        let mut file = File::create(&archive_path).map_err(|error| p.io(&error))?;
        p.stage("archive_write");
        file.write_all(&bytes).map_err(|error| p.io(&error))?;
    }
    if extract {
        p.stage("archive_open");
        let file = File::open(&archive_path).map_err(|error| p.io(&error))?;
        p.stage("archive_decode");
        let mut archive = zip::ZipArchive::new(file).map_err(|error| p.zip(error))?;
        p.stage("archive_extract");
        archive.extract(base).map_err(|error| p.zip(error))?;
    }
    normalize(base, p)
}
fn normalize(base: &Path, p: &mut Progress<'_>) -> Result<(), ProductOSError> {
    p.stage("enumerate");
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in walkdir::WalkDir::new(base)
        .min_depth(1)
        .max_depth(5)
        .follow_links(true)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0 || !entry.file_name().to_string_lossy().starts_with('.')
        })
    {
        let entry=entry.map_err(|error| {
            if let Some(io)=error.io_error() { p.io(io) } else {
                p.failure("traversal_failed","Directory traversal failed, possibly due to a symbolic-link loop. Check directory structure; paths are excluded.");
                ProductOSError::GenericError("VPN configuration traversal failed".into())
            }
        })?;
        let metadata=entry.metadata().map_err(|error| {
            if let Some(io)=error.io_error() { p.io(io) } else {
                p.failure("metadata_failed","File metadata could not be inspected; check concurrent directory changes and filesystem access.");
                ProductOSError::GenericError("VPN configuration metadata failed".into())
            }
        })?;
        if metadata.is_file() {
            files.push(entry.into_path());
            p.discovered += 1;
        }
    }
    logging::emit_file_count(p.trace, files.len());
    files.sort();
    for path in files {
        p.stage("config_read");
        let content = fs::read_to_string(&path).map_err(|error| p.io(&error))?;
        let normalized = content.replace("nobind\n", "");
        if normalized == content {
            p.unchanged += 1;
            continue;
        }
        p.stage("config_create");
        let mut file = File::create(&path).map_err(|error| p.io(&error))?;
        p.stage("config_write");
        file.write_all(normalized.as_bytes())
            .map_err(|error| p.io(&error))?;
        p.updated += 1;
    }
    Ok(())
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "vpn-refresh-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            fs::create_dir(root.join("configs")).unwrap();
            Self(root)
        }
        fn base(&self) -> PathBuf {
            self.0.join("configs")
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn trace() -> (&'static logging::tests::Capture, LogTrace) {
        let capture = Box::leak(Box::new(logging::tests::Capture::default()));
        (capture, LogTrace::from_static(capture))
    }
    fn has(fields: &[(String, String)], key: &str, value: &str) -> bool {
        fields.iter().any(|(k, v)| k == key && v == value)
    }
    #[tokio::test]
    async fn diagnostic_refresh_partial_writes_and_unchanged_files_are_counted() {
        let fixture = Fixture::new();
        fs::write(
            fixture.base().join("a_PRIVATE"),
            b"nobind\nremote PRIVATE_PROVIDER\n",
        )
        .unwrap();
        fs::write(
            fixture.base().join("b_PRIVATE"),
            b"remote PRIVATE_UNCHANGED\n",
        )
        .unwrap();
        fs::write(fixture.base().join("c_PRIVATE"), b"\xff").unwrap();
        let (capture, trace) = trace();
        assert!(run(&fixture.base(), None, false, false, &trace)
            .await
            .is_err());
        assert_eq!(
            fs::read(fixture.base().join("a_PRIVATE")).unwrap(),
            b"remote PRIVATE_PROVIDER\n"
        );
        let records = capture.0.lock().unwrap();
        let summary = records.last().unwrap();
        assert_eq!(summary.0, events::REFRESH_FAILED.code.as_str());
        for (key, value) in [
            ("discovered", "3"),
            ("updated", "1"),
            ("unchanged", "1"),
            ("outcome", "partial"),
        ] {
            assert!(has(&summary.1, key, value));
        }
        assert!(records
            .iter()
            .any(|(_, fields)| has(fields, "stage", "config_read")
                && has(fields, "reason", "invalid_data")));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[tokio::test]
    async fn diagnostic_refresh_extracts_and_normalizes_a_local_archive() {
        let fixture = Fixture::new();
        let file = File::create(fixture.0.join("nordvpn_openvpn.zip")).unwrap();
        let mut archive = zip::ZipWriter::new(file);
        archive
            .start_file("server.ovpn", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive
            .write_all(b"nobind\nremote PRIVATE_SERVER\n")
            .unwrap();
        archive.finish().unwrap();
        let (capture, trace) = trace();
        run(&fixture.base(), None, false, true, &trace)
            .await
            .unwrap();
        assert_eq!(
            fs::read(fixture.base().join("server.ovpn")).unwrap(),
            b"remote PRIVATE_SERVER\n"
        );
        // A second pass needs no write and must not count the file as updated.
        run(&fixture.base(), None, false, false, &trace)
            .await
            .unwrap();
        let records = capture.0.lock().unwrap();
        let summaries: Vec<_> = records
            .iter()
            .filter(|(code, _)| code == events::REFRESH_COMPLETED.code.as_str())
            .collect();
        assert_eq!(summaries.len(), 2);
        assert!(has(&summaries[0].1, "updated", "1"));
        assert!(has(&summaries[1].1, "updated", "0"));
        assert!(has(&summaries[1].1, "unchanged", "1"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[tokio::test]
    async fn diagnostic_missing_source_archive_and_corrupt_archive_are_distinct() {
        let fixture = Fixture::new();
        for (download, extract, reason) in [
            (true, false, "archive_source_missing"),
            (false, true, "not_found"),
        ] {
            let (capture, trace) = trace();
            assert!(run(&fixture.base(), None, download, extract, &trace)
                .await
                .is_err());
            let records = capture.0.lock().unwrap();
            assert!(records
                .iter()
                .any(|(_, fields)| has(fields, "reason", reason)));
            assert_eq!(
                records.last().unwrap().0,
                events::REFRESH_FAILED.code.as_str()
            );
        }
        fs::write(
            fixture.0.join("nordvpn_openvpn.zip"),
            b"PRIVATE_BAD_ARCHIVE",
        )
        .unwrap();
        let (capture, trace) = trace();
        assert!(run(&fixture.base(), None, false, true, &trace)
            .await
            .is_err());
        let records = capture.0.lock().unwrap();
        assert!(records
            .iter()
            .any(|(_, fields)| has(fields, "stage", "archive_decode")
                && has(fields, "reason", "archive_invalid")));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[tokio::test]
    async fn diagnostic_empty_and_missing_directory_are_not_confused() {
        let fixture = Fixture::new();
        let (capture, trace) = trace();
        run(&fixture.base(), None, false, false, &trace)
            .await
            .unwrap();
        assert!(
            run(&fixture.base().join("missing"), None, false, false, &trace)
                .await
                .is_err()
        );
        let records = capture.0.lock().unwrap();
        assert!(records.iter().any(|(code, fields)| code
            == events::REFRESH_COMPLETED.code.as_str()
            && has(fields, "discovered", "0")));
        assert!(records
            .iter()
            .any(|(_, fields)| has(fields, "stage", "enumerate")
                && has(fields, "reason", "not_found")));
    }
    #[tokio::test]
    async fn diagnostic_dropped_refresh_reports_only_observed_progress() {
        let (capture, trace) = trace();
        let mut future = Box::pin(async {
            let mut progress = Progress::new(&trace);
            progress.stage = "download_archive";
            progress.discovered = 2;
            progress.updated = 1;
            std::future::pending::<()>().await;
            progress.finish(true);
        });
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(std::future::Future::poll(future.as_mut(), &mut context).is_pending());
        drop(future);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, events::REFRESH_INTERRUPTED.code.as_str());
        assert!(has(&records[0].1, "updated", "1"));
        assert!(has(&records[0].1, "outcome", "unconfirmed"));
    }
}
