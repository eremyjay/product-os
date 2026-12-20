//! Observes returned process errors without formatting command or OS payloads.
use crate::{SandboxError, events};
use product_os_log_trace::{Event, EventField, Explanation, FieldValue, LogTrace};
use std::sync::Arc;
use std::time::Instant;

pub(crate) fn observe_with_output<T>(
    log: &LogTrace,
    operation: &'static str,
    run: impl FnOnce(
        &mut &'static str,
        &Arc<crate::executor::process::OutputCounts>,
    ) -> Result<T, SandboxError>,
) -> Result<T, SandboxError> {
    let started = Instant::now();
    let mut stage = "process_setup";
    let counts = Arc::new(crate::executor::process::OutputCounts::default());
    let result = run(&mut stage, &counts);
    if result.is_ok()
        && let Some(deadline) = counts.pty_timeout()
    {
        let explanation = match counts.cleanup_detail() {
            Some(cleanup) => format!(
                "The PTY deadline was reached. The helper returns a timeout result. {cleanup}"
            ),
            None => "The PTY deadline was reached. Cleanup is unconfirmed.".to_string(),
        };
        let (stdout, _) = counts.snapshot();
        let fields = [
            EventField::new("operation", FieldValue::Code(operation)),
            EventField::new("reason", FieldValue::Code("pty_timeout")),
            EventField::new(
                "explanation",
                FieldValue::Explanation(Explanation::from_reviewed(&explanation).unwrap()),
            ),
            EventField::new("stage", FieldValue::Code(stage)),
            EventField::new("outcome", FieldValue::Code("failed")),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
            ),
            EventField::new(
                "deadline_ms",
                FieldValue::DurationMs(deadline.as_millis().min(u64::MAX as u128) as u64),
            ),
            EventField::new("stdout_bytes", FieldValue::Count(stdout)),
        ];
        let _ = log.emit(&Event::new(&events::EXECUTION_PTY_TIMEOUT, &fields));
    }
    if let Err(error) = &result {
        let (reason, explanation) = match (stage, error) {
            ("sandbox_post_spawn", _) => (
                "sandbox_post_spawn_failed",
                "The OS sandbox's post-spawn setup failed after the child started. Check platform sandbox setup and permissions. The primary error is preserved.",
            ),
            ("stdin_write", _) => (
                "stdin_write_failed",
                "Writing the child's input failed after spawn. Check whether the child closed its input or exited early. Input contents are excluded.",
            ),
            (_, error) => match error {
                SandboxError::SpawnFailed(_) => (
                    "spawn_or_collect_failed",
                    "The process helper reported a launch or collection error. Its SpawnFailed variant is also used for output/wait errors after launch. Inspect the observed stage, typed I/O cause, executable, working directory and permissions; earlier child effects may exist.",
                ),
                SandboxError::Timeout(_) => (
                    "wall_timeout",
                    "The process helper reported its wall-clock deadline. It attempted termination; this boundary does not independently verify that all descendants were reaped or effects rolled back.",
                ),
                SandboxError::IdleTimeout(_) => (
                    "idle_timeout",
                    "The process helper reported its no-output deadline. Check whether the command legitimately waits without output. Termination of every descendant and rollback are not established.",
                ),
                SandboxError::Cancelled => (
                    "cancelled",
                    "The process helper observed host cancellation. It attempted termination; this event does not independently verify descendant cleanup or rollback of earlier effects.",
                ),
                SandboxError::Io(_) if matches!(stage, "idle_wait_output" | "wait_output") => (
                    "output_read_failed",
                    "An output reader failed. The byte counts cover output observed before reporting. Inspect the typed I/O cause; earlier child effects may exist.",
                ),
                SandboxError::Io(_) => (
                    "process_io_failed",
                    "Process I/O failed. Inspect the typed cause; this boundary does not retain whether stdin, output collection or waiting failed. Earlier child effects may exist.",
                ),
                SandboxError::Execution(_) => (
                    "execution_failed",
                    "The execution backend returned an opaque error. Check platform support and process backend diagnostics; raw error text and command data are excluded.",
                ),
                SandboxError::SandboxSetup(_) => (
                    "sandbox_setup_failed",
                    "OS sandbox setup failed. Check platform capabilities and configured restrictions; raw setup text is excluded.",
                ),
                SandboxError::NonZeroExit(_) => (
                    "nonzero_exit",
                    "The process helper returned a nonzero-exit error. Inspect the caller's exit status and controlled output without exposing command arguments.",
                ),
                SandboxError::ConfigNotFound(_)
                | SandboxError::ConfigParse(_)
                | SandboxError::ConfigValidation(_) => (
                    "configuration_failed",
                    "Execution configuration could not be loaded or validated. Inspect configuration diagnostics; paths and values are excluded.",
                ),
                SandboxError::Policy(_)
                | SandboxError::CommandDenied { .. }
                | SandboxError::AclDenied { .. }
                | SandboxError::SignalDenied { .. } => (
                    "policy_failed",
                    "Execution encountered a policy error or denial. Inspect the decision diagnostics; private command, target and policy strings are excluded.",
                ),
                SandboxError::SessionDir(_) => (
                    "session_directory_failed",
                    "The session directory was unavailable. Check session configuration and lifecycle; paths are excluded.",
                ),
            },
        };
        let explanation = match counts.cleanup_detail() {
            Some(cleanup) => format!("{explanation} {cleanup}"),
            None => explanation.to_string(),
        };
        let mut fields = vec![
            EventField::new("operation", FieldValue::Code(operation)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(Explanation::from_reviewed(&explanation).unwrap()),
            ),
            EventField::new("stage", FieldValue::Code(stage)),
            EventField::new(
                "outcome",
                FieldValue::Code(if matches!(error, SandboxError::Cancelled) {
                    "cancelled"
                } else {
                    "failed"
                }),
            ),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
            ),
        ];
        if let SandboxError::Timeout(deadline) | SandboxError::IdleTimeout(deadline) = error {
            fields.push(EventField::new(
                "deadline_ms",
                FieldValue::DurationMs(deadline.as_millis().min(u64::MAX as u128) as u64),
            ));
        }
        if matches!(stage, "idle_wait_output" | "wait_output" | "pty_run") {
            let (stdout, stderr) = counts.snapshot();
            fields.push(EventField::new("stdout_bytes", FieldValue::Count(stdout)));
            fields.push(EventField::new("stderr_bytes", FieldValue::Count(stderr)));
        }
        if let SandboxError::SpawnFailed(cause) | SandboxError::Io(cause) = error {
            use std::io::ErrorKind;
            let reason = match cause.kind() {
                ErrorKind::NotFound => "not_found",
                ErrorKind::PermissionDenied => "permission_denied",
                ErrorKind::InvalidInput => "invalid_input",
                ErrorKind::BrokenPipe => "broken_pipe",
                ErrorKind::TimedOut => "timed_out",
                ErrorKind::Interrupted => "interrupted",
                ErrorKind::OutOfMemory => "out_of_memory",
                ErrorKind::WouldBlock => "would_block",
                _ => "io_other",
            };
            fields.push(EventField::new("cause_reason", FieldValue::Code(reason)));
        }
        let descriptor = if matches!(error, SandboxError::Cancelled) {
            &events::EXECUTION_CANCELLED
        } else {
            &events::EXECUTION_FAILED
        };
        let _ = log.emit(&Event::new(descriptor, &fields));
    }
    result
}
