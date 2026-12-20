//! Best-effort Chrome profile preparation and process signaling.
//! Reports counts and typed failures without exposing profile paths or process IDs.

use product_os_log_trace::{Event, EventField, Explanation, FieldValue, LogTrace};
use std::path::Path;
use std::time::Instant;

struct CleanupReport {
    stage: &'static str,
    started: Instant,
    directory: &'static str,
    lock: &'static str,
    discovery: &'static str,
    signals: u64,
    signal_failures: u64,
    files_written: u64,
    files_skipped: u64,
    files_failed: u64,
    failure: Option<(&'static str, Option<std::io::ErrorKind>)>,
}

impl CleanupReport {
    fn new(stage: &'static str) -> Self {
        Self {
            stage,
            started: Instant::now(),
            directory: "not_attempted",
            lock: "not_attempted",
            discovery: "not_attempted",
            signals: 0,
            signal_failures: 0,
            files_written: 0,
            files_skipped: 0,
            files_failed: 0,
            failure: None,
        }
    }

    fn fail(&mut self, reason: &'static str, kind: Option<std::io::ErrorKind>) {
        self.failure.get_or_insert((reason, kind));
    }

    fn emit(&self, trace: &LogTrace) {
        let (reason, cause) = self.failure.unwrap_or(("cleanup_returned", None));
        let explanation = if self.failure.is_some() {
            "Best-effort profile cleanup encountered a failure. Earlier file changes or signals may remain. Inspect the stage and cause; successful signals do not establish process exit."
        } else {
            "Best-effort profile cleanup returned. Counts describe observed signals and file writes. Signals do not establish process exit, and detached processes may remain."
        };
        let mut fields = vec![
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation)
                        .expect("reviewed profile cleanup explanation"),
                ),
            ),
            EventField::new("directory_status", FieldValue::Code(self.directory)),
            EventField::new("lock_status", FieldValue::Code(self.lock)),
            EventField::new("discovery_status", FieldValue::Code(self.discovery)),
            EventField::new("signal_count", FieldValue::Count(self.signals)),
            EventField::new(
                "signal_failure_count",
                FieldValue::Count(self.signal_failures),
            ),
            EventField::new("files_written_count", FieldValue::Count(self.files_written)),
            EventField::new("files_skipped_count", FieldValue::Count(self.files_skipped)),
            EventField::new("files_failed_count", FieldValue::Count(self.files_failed)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        if let Some(kind) = cause {
            let cause = match kind {
                std::io::ErrorKind::PermissionDenied => "permission_denied",
                std::io::ErrorKind::NotFound => "not_found",
                std::io::ErrorKind::InvalidInput => "invalid_input",
                std::io::ErrorKind::Interrupted => "interrupted",
                std::io::ErrorKind::TimedOut => "timed_out",
                _ => "io_error",
            };
            fields.push(EventField::new("cause_reason", FieldValue::Code(cause)));
        }
        let descriptor = if self.failure.is_some() {
            &crate::events::ENGINE_PROFILE_CLEANUP_INCOMPLETE
        } else {
            &crate::events::ENGINE_PROFILE_CLEANUP_RETURNED
        };
        let _ = trace.emit(&Event::new(descriptor, &fields));
    }
}

/// Signal Chrome/Chromium processes still bound to the profile, best effort.
pub fn terminate_processes_for_profile(profile_path: &str, trace: &LogTrace) {
    if profile_path.is_empty() {
        return;
    }
    let mut report = CleanupReport::new("stop");
    signal_profile_processes(profile_path, &mut report);
    report.emit(trace);
}

fn signal_profile_processes(profile_path: &str, report: &mut CleanupReport) {
    #[cfg(unix)]
    {
        let output = match std::process::Command::new("pgrep")
            .arg("-f")
            .arg(profile_path)
            .output()
        {
            Ok(output) if output.status.success() => output,
            Ok(output) if output.status.code() == Some(1) => {
                report.discovery = "no_matches";
                return;
            }
            Ok(_) => {
                report.discovery = "command_failed";
                report.fail("discovery_failed", None);
                return;
            }
            Err(error) => {
                report.discovery = "unavailable";
                report.fail("discovery_failed", Some(error.kind()));
                return;
            }
        };
        report.discovery = "returned";
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let pid = match line.trim().parse::<u32>() {
                Ok(pid) if pid > 0 => pid,
                _ => {
                    report.fail("discovery_output_invalid", None);
                    continue;
                }
            };
            report.signals += 1;
            match std::process::Command::new("kill")
                .arg("-TERM")
                .arg(pid.to_string())
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
            {
                Ok(status) if status.success() => {}
                Ok(_) => {
                    report.signal_failures += 1;
                    report.fail("signal_failed", None);
                }
                Err(error) => {
                    report.signal_failures += 1;
                    report.fail("signal_failed", Some(error.kind()));
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = profile_path;
        report.discovery = "unsupported";
        report.fail("discovery_unsupported", None);
    }
}

/// Ensure the profile is usable without blocking launch on best-effort failures.
pub fn prepare_profile_for_launch(profile_path: &str, trace: &LogTrace) {
    if profile_path.is_empty() {
        return;
    }
    let mut report = CleanupReport::new("launch_prepare");
    match std::fs::create_dir_all(profile_path) {
        Ok(()) => report.directory = "ready",
        Err(error) => {
            report.directory = "failed";
            report.fail("directory_create_failed", Some(error.kind()));
        }
    }
    let lock = Path::new(profile_path).join("SingletonLock");
    if lock.exists() {
        signal_profile_processes(profile_path, &mut report);
        match std::fs::remove_file(lock) {
            Ok(()) => report.lock = "removed",
            Err(error) => {
                report.lock = "remove_failed";
                report.fail("lock_remove_failed", Some(error.kind()));
            }
        }
    } else {
        report.lock = "not_observed";
    }
    for (path, is_profile_prefs) in [
        (
            Path::new(profile_path).join("Default").join("Preferences"),
            true,
        ),
        (Path::new(profile_path).join("Local State"), false),
    ] {
        match rewrite_exit_state_json(&path, is_profile_prefs) {
            Ok(true) => report.files_written += 1,
            Ok(false) => report.files_skipped += 1,
            Err((reason, kind)) => {
                report.files_failed += 1;
                report.fail(reason, kind);
            }
        }
    }
    report.emit(trace);
}

/// Rewrite Chrome's persisted exit state to suppress stale restore prompts.
/// Missing or malformed files remain best effort.
fn rewrite_exit_state_json(
    path: &Path,
    is_profile_prefs: bool,
) -> Result<bool, (&'static str, Option<std::io::ErrorKind>)> {
    let contents = match std::fs::read_to_string(path) {
        Ok(contents) if !contents.trim().is_empty() => contents,
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(("profile_read_failed", Some(error.kind()))),
    };
    let mut root: serde_json::Value =
        serde_json::from_str(&contents).map_err(|_| ("profile_json_invalid", None))?;
    let Some(obj) = root.as_object_mut() else {
        return Err(("profile_shape_invalid", None));
    };

    let profile = obj
        .entry("profile")
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    if let Some(profile_obj) = profile.as_object_mut() {
        profile_obj.insert(
            "exit_type".to_string(),
            serde_json::Value::String("Normal".to_string()),
        );
        profile_obj.insert("exited_cleanly".to_string(), serde_json::Value::Bool(true));
    }
    if !is_profile_prefs {
        if let Some(user_experience_metrics) = obj
            .entry("user_experience_metrics")
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
            .as_object_mut()
        {
            let stability = user_experience_metrics
                .entry("stability")
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
            if let Some(stability_obj) = stability.as_object_mut() {
                stability_obj.insert("exited_cleanly".to_string(), serde_json::Value::Bool(true));
            }
        }
    }
    let serialized = serde_json::to_string(&root).map_err(|_| ("profile_encode_failed", None))?;
    std::fs::write(path, serialized)
        .map_err(|error| ("profile_write_failed", Some(error.kind())))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::prepare_profile_for_launch;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    let value = match field.value {
                        FieldValue::Code(value) => value.to_owned(),
                        FieldValue::Count(value) | FieldValue::DurationMs(value) => {
                            value.to_string()
                        }
                        FieldValue::Explanation(value) => value.as_str().to_owned(),
                        _ => panic!("unexpected profile field"),
                    };
                    assert!(!value.contains("PRIVATE"));
                    (field.key.to_owned(), value)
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
    fn preparation_reports_partial_file_updates_without_paths() {
        let path = std::env::temp_dir().join(format!("PRIVATE-profile-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(path.join("Default")).unwrap();
        std::fs::write(path.join("Default/Preferences"), "PRIVATE invalid JSON").unwrap();
        std::fs::write(
            path.join("Local State"),
            r#"{"profile":{"exit_type":"Crashed"}}"#,
        )
        .unwrap();
        let capture = Arc::new(Capture::default());
        prepare_profile_for_launch(path.to_str().unwrap(), &LogTrace::from_arc(capture.clone()));
        let state: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path.join("Local State")).unwrap()).unwrap();
        assert_eq!(state["profile"]["exit_type"], "Normal");
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(records[0].0.ends_with("profile_cleanup_incomplete"));
        for (key, value) in [
            ("reason", "profile_json_invalid"),
            ("files_written_count", "1"),
            ("files_failed_count", "1"),
            ("signal_count", "0"),
            ("lock_status", "not_observed"),
        ] {
            assert!(records[0].1.contains(&(key.into(), value.into())), "{key}");
        }
        drop(records);
        std::fs::remove_dir_all(path).unwrap();
    }
}
