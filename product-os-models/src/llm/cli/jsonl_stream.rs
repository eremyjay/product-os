#![allow(missing_docs)] // Internal/serde types; see crate docs or API.md.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::process::Child;
use tokio::sync::mpsc;

use super::{classify_cli_auth_failure, CliAuthFailureKind, CliProvider};

/// Async stdout line stream from a spawned CLI child.
pub struct CliStdoutStream {
    line_rx: mpsc::Receiver<std::io::Result<String>>,
    child: Option<Child>,
    pub provider: CliProvider,
    pub verbose_trace_stream: bool,
    started_at: Instant,
    timeout_secs: u64,
    first_response_timeout_secs: u64,
    received_first_line: bool,
    exhausted: bool,
    stderr: Arc<Mutex<String>>,
    exit_status: Option<std::process::ExitStatus>,
}

impl CliStdoutStream {
    /// Wrap a receiver produced by [`super::subprocess::spawn_cli_process`].
    pub fn new(
        line_rx: mpsc::Receiver<std::io::Result<String>>,
        child: Child,
        provider: CliProvider,
        verbose_trace_stream: bool,
        timeout_secs: u64,
        first_response_timeout_secs: u64,
        stderr: Arc<Mutex<String>>,
    ) -> Self {
        Self {
            line_rx,
            child: Some(child),
            provider,
            verbose_trace_stream,
            started_at: Instant::now(),
            timeout_secs,
            first_response_timeout_secs,
            received_first_line: false,
            exhausted: false,
            stderr,
            exit_status: None,
        }
    }

    /// Snapshot accumulated stderr from the CLI subprocess.
    pub fn stderr_snapshot(&self) -> String {
        self.stderr.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// When stderr indicates missing or invalid credentials.
    pub fn cli_auth_failure_kind(&self) -> Option<CliAuthFailureKind> {
        classify_cli_auth_failure(self.provider, &self.stderr_snapshot())
    }

    /// Best-effort operator-facing message when stdout produced no model text.
    pub fn cli_failure_message(&self) -> Option<String> {
        let stderr = self.stderr_snapshot();
        let trimmed = stderr.trim();
        if !trimmed.is_empty() {
            return Some(format!(
                "{} CLI: {trimmed}",
                self.provider.default_binary_name()
            ));
        }
        if let Some(status) = self.exit_status {
            if !status.success() {
                return Some(format!(
                    "{} CLI exited with status {status}",
                    self.provider.default_binary_name()
                ));
            }
        }
        None
    }

    fn remaining_timeout(&self) -> Option<Duration> {
        if self.timeout_secs == 0 {
            return None;
        }
        let limit = Duration::from_secs(self.timeout_secs);
        limit.checked_sub(self.started_at.elapsed())
    }

    fn remaining_first_response_timeout(&self) -> Option<Duration> {
        if self.received_first_line || self.first_response_timeout_secs == 0 {
            return None;
        }
        Duration::from_secs(self.first_response_timeout_secs).checked_sub(self.started_at.elapsed())
    }

    fn wait_timeout(&self) -> Option<(Duration, bool)> {
        match (
            self.remaining_timeout(),
            self.remaining_first_response_timeout(),
        ) {
            (Some(total), Some(first)) => Some(if first <= total {
                (first, true)
            } else {
                (total, false)
            }),
            (Some(total), None) => Some((total, false)),
            (None, Some(first)) => Some((first, true)),
            (None, None) => None,
        }
    }

    fn timeout_error(&self, first_response: bool) -> std::io::Error {
        let message = if first_response {
            format!(
                "{} CLI produced no response after {}s",
                self.provider.default_binary_name(),
                self.first_response_timeout_secs
            )
        } else {
            format!(
                "{} CLI subprocess timed out after {}s",
                self.provider.default_binary_name(),
                self.timeout_secs
            )
        };
        std::io::Error::new(std::io::ErrorKind::TimedOut, message)
    }

    /// Read the next non-empty JSONL line.
    pub async fn next_line(&mut self) -> Option<std::io::Result<String>> {
        if self.exhausted {
            return None;
        }
        if let Some((timeout, first_response)) =
            self.wait_timeout().filter(|(timeout, _)| timeout.is_zero())
        {
            self.kill_child().await;
            let _ = timeout;
            return Some(Err(self.timeout_error(first_response)));
        }
        loop {
            let remaining = self.wait_timeout();
            let line = match remaining {
                Some((remaining, first_response)) if remaining.is_zero() => {
                    self.kill_child().await;
                    return Some(Err(self.timeout_error(first_response)));
                }
                Some((remaining, first_response)) => {
                    match tokio::time::timeout(remaining, self.line_rx.recv()).await {
                        Ok(v) => v,
                        Err(_) => {
                            self.kill_child().await;
                            return Some(Err(self.timeout_error(first_response)));
                        }
                    }
                }
                None => self.line_rx.recv().await,
            };
            match line {
                Some(Ok(line)) => {
                    self.received_first_line = true;
                    return Some(Ok(line));
                }
                Some(Err(e)) => {
                    if e.kind() == std::io::ErrorKind::UnexpectedEof {
                        self.finish().await;
                        return None;
                    }
                    return Some(Err(e));
                }
                None => {
                    self.finish().await;
                    return None;
                }
            }
        }
    }

    /// Wait for the CLI child to exit and capture stderr (idempotent).
    pub async fn ensure_finished(&mut self) {
        self.finish().await;
    }

    async fn finish(&mut self) {
        if self.exhausted {
            return;
        }
        self.exhausted = true;
        if let Some(mut child) = self.child.take() {
            self.exit_status = child.wait().await.ok();
        }
    }

    /// Terminate the CLI subprocess (e.g. when a PreToolUse hook blocks).
    pub async fn kill_child(&mut self) {
        self.exhausted = true;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
    }
}

impl Drop for CliStdoutStream {
    fn drop(&mut self) {
        // A workflow timeout can drop the model-response future before it
        // reaches `finish`/`kill_child`. Tokio does not kill a child merely
        // because its handle is dropped, so request termination explicitly.
        // `Child` drop then leaves Tokio to reap the exited process.
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_stream_terminates_unfinished_cli_child() {
        let child = tokio::process::Command::new("sh")
            .args(["-c", "sleep 30"])
            .spawn()
            .expect("spawn sleeping CLI child");
        let pid = child.id().expect("CLI child pid");
        let (_sender, receiver) = mpsc::channel(1);
        let stream = CliStdoutStream::new(
            receiver,
            child,
            CliProvider::Codex,
            false,
            0,
            0,
            Arc::new(Mutex::new(String::new())),
        );
        drop(stream);

        for _ in 0..20 {
            let still_alive = std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            if !still_alive {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("dropped CLI stream left child {pid} alive");
    }
}
