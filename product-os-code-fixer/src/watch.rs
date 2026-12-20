//! Watch mode: debounced re-run on file changes. Requires feature "watch".

use crate::logging::{OPERATION_FAILED, Observation, WATCH_LIFECYCLE, observe};
use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

const DEBOUNCE_MS: u64 = 500;

fn notify_reason(error: &notify::Error) -> &'static str {
    match &error.kind {
        notify::ErrorKind::Io(error) => crate::logging::io_reason(error),
        notify::ErrorKind::PathNotFound => "path_not_found",
        notify::ErrorKind::WatchNotFound => "watch_not_found",
        notify::ErrorKind::InvalidConfig(_) => "invalid_configuration",
        notify::ErrorKind::MaxFilesWatch => "watch_limit_reached",
        notify::ErrorKind::Generic(_) => "notify_other",
    }
}

#[track_caller]
fn watch_failure(stage: &'static str, error: &notify::Error) {
    observe(
        &OPERATION_FAILED,
        Observation {
            reason: "watch_failed",
            explanation: "The file watcher reported an error. Check filesystem access and watch limits. Event-stream errors are reported while watching continues.",
            stage,
            outcome: "failed",
            cause: Some(notify_reason(error)),
            checker: None,
            findings: None,
            duration_ms: None,
        },
    );
}

#[track_caller]
fn watch_lifecycle(reason: &'static str, outcome: &'static str) {
    observe(
        &WATCH_LIFECYCLE,
        Observation {
            reason,
            explanation: "The file watcher changed state. Registration establishes local watch setup only.",
            stage: "watch",
            outcome,
            cause: None,
            checker: None,
            findings: None,
            duration_ms: None,
        },
    );
}

/// Run the given closure when files under `path` change, with debouncing.
/// Blocks until the closure returns false or the watcher is dropped.
pub fn watch_loop<F>(
    path: &Path,
    mut on_change: F,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>>
where
    F: FnMut() -> bool,
{
    let (tx, rx) = mpsc::channel();
    let mut watcher = RecommendedWatcher::new(
        move |res: Result<notify::Event, notify::Error>| match res {
            Ok(ev) if !matches!(ev.kind, EventKind::Access(_)) => {
                let _ = tx.send(());
            }
            Ok(_) => {}
            Err(error) => watch_failure("watch_events", &error),
        },
        Config::default().with_poll_interval(Duration::from_millis(DEBOUNCE_MS)),
    )
    .inspect_err(|error| watch_failure("watcher_create", error))?;
    watcher
        .watch(path, RecursiveMode::Recursive)
        .inspect_err(|error| watch_failure("watch_register", error))?;
    watch_lifecycle("watch_registered", "started");

    while rx.recv().is_ok() {
        std::thread::sleep(Duration::from_millis(DEBOUNCE_MS));
        while rx.try_recv().is_ok() {}
        if !on_change() {
            break;
        }
    }
    watcher
        .unwatch(path)
        .inspect_err(|error| watch_failure("watch_unregister", error))?;
    watch_lifecycle("watch_stopped", "completed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Write};
    use std::sync::{Arc, Mutex};

    struct Writer(Arc<Mutex<Vec<u8>>>);
    impl Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn notify_causes_exclude_paths_and_error_text() {
        assert_eq!(
            notify_reason(&notify::Error::generic("PRIVATE")),
            "notify_other"
        );
        assert_eq!(
            notify_reason(&notify::Error::path_not_found()),
            "path_not_found"
        );
        assert_eq!(
            notify_reason(&notify::Error::new(notify::ErrorKind::MaxFilesWatch)),
            "watch_limit_reached"
        );
        assert_eq!(
            notify_reason(&notify::Error::io(
                std::io::ErrorKind::PermissionDenied.into()
            )),
            "permission_denied"
        );
    }

    #[test]
    #[ignore = "requires native filesystem notification access"]
    fn native_watch_reports_registration_change_and_stop() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let file = root.join("private-file");
        std::fs::write(&file, "initial").unwrap();
        let output = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::clone(&output);
        let (done, result) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let subscriber = tracing_subscriber::fmt()
                .with_ansi(false)
                .with_max_level(tracing::Level::INFO)
                .with_writer(move || Writer(Arc::clone(&writer)))
                .finish();
            let result =
                tracing::subscriber::with_default(subscriber, || watch_loop(&root, || false));
            let _ = done.send(result.map_err(|error| error.to_string()));
        });
        let mut completed = None;
        for index in 0..60 {
            if let Ok(result) = result.recv_timeout(Duration::from_millis(100)) {
                completed = Some(result);
                break;
            }
            std::fs::write(&file, index.to_string()).unwrap();
        }
        assert!(
            completed.is_some(),
            "native watcher did not observe file changes: {}",
            String::from_utf8_lossy(&output.lock().unwrap())
        );
        completed.unwrap().unwrap();
        thread.join().unwrap();
        let logs = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        assert!(logs.contains("watch_registered"), "{logs}");
        assert!(logs.contains("watch_stopped"), "{logs}");
        assert!(!logs.contains(dir.path().to_str().unwrap()));
    }
}
