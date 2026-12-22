use crate::config::NetworkProtocol;
use crate::protocols::{Protocol, Status};
use crate::{events, logging};
use product_os_log_trace::LogTrace;
use product_os_utilities::{ProductOSError, ProductOSUtilities};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

const CONNECTION_TIMEOUT_SECS: u64 = 30;
const INIT_SEQUENCE_MARKER: &str = "Initialization Sequence Completed";

pub struct OpenVPN {
    status: Status,

    configuration_path: String,
    credentials_path: String,

    socket_address: SocketAddr,
    network_protocol: NetworkProtocol,

    process: Option<Child>,
    log_trace: LogTrace,
}

/// Resolve a path string to an absolute path.
/// If the path starts with '/', it is used as-is.
/// Otherwise it is resolved relative to the current working directory.
pub(crate) fn resolve_path(path: &str) -> PathBuf {
    let p = PathBuf::from(path);
    if p.is_absolute() {
        p
    } else {
        let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        base.join(p)
    }
}

impl OpenVPN {
    pub(crate) fn set_log_trace(&mut self, trace: LogTrace) {
        self.log_trace = trace;
    }

    pub fn new_with_log_trace(
        config: String,
        creds: String,
        host: Option<String>,
        port: u16,
        network_protocol: NetworkProtocol,
        log_trace: LogTrace,
    ) -> Self {
        let config_path = resolve_path(&config).to_string_lossy().to_string();
        let creds_path = resolve_path(&creds).to_string_lossy().to_string();

        let socket_address = match host {
            None => ProductOSUtilities::get_socket_address("0.0.0.0", port, true),
            Some(h) => ProductOSUtilities::get_socket_address(h.as_str(), port, true),
        };

        Self {
            status: Status::DISCONNECTED,

            configuration_path: config_path,
            credentials_path: creds_path,

            socket_address,
            network_protocol,

            process: None,
            log_trace,
        }
    }

    /// Returns the existing state when an owned child is alive or its state cannot be read.
    /// Clears a confirmed exited child so a later connection can select configuration again.
    pub(crate) fn reuse_owned_process(&mut self) -> Option<Status> {
        let process = self.process.as_mut()?;
        match process.try_wait() {
            Ok(None) => {
                logging::detail(&self.log_trace,&events::PROCESS_STATE,"process_check","owned_child_running","retained","The owned VPN child is still running. Repeated connect retains its existing state and does not launch a second client; process liveness is not a fresh tunnel-health check.",None,&[]);
                Some(self.status.clone())
            }
            Ok(Some(exit)) => {
                let mut fields = Vec::new();
                if let Some(code) = exit.code().and_then(|code| u64::try_from(code).ok()) {
                    fields.push(product_os_log_trace::EventField::new(
                        "exit_code",
                        product_os_log_trace::FieldValue::Count(code),
                    ));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::process::ExitStatusExt;
                    if let Some(signal) =
                        exit.signal().and_then(|signal| u64::try_from(signal).ok())
                    {
                        fields.push(product_os_log_trace::EventField::new(
                            "exit_signal",
                            product_os_log_trace::FieldValue::Count(signal),
                        ));
                    }
                }
                logging::detail(&self.log_trace,&events::PROCESS_STATE,"process_check",if exit.success() {"child_exited_successfully"} else {"child_exited_unsuccessfully"},"exited","The owned VPN child has exited and was reaped. Its local status is cleared before a new attempt; exit does not independently establish route or DNS cleanup.",None,&fields);
                self.process = None;
                self.status = Status::DISCONNECTED;
                None
            }
            Err(error) => {
                logging::io_failure(
                    &self.log_trace,
                    &events::CONNECTION_FAILED,
                    "process_check",
                    &error,
                    None,
                );
                self.status = Status::ERROR(ProductOSError::GenericError(error.to_string()));
                Some(self.status.clone())
            }
        }
    }

    /// Build the openvpn command arguments.
    fn build_command_args(&self) -> Vec<String> {
        let proto_value = match self.network_protocol {
            NetworkProtocol::UDP => "udp".to_string(),
            NetworkProtocol::TCP => "tcp".to_string(),
            NetworkProtocol::ANY => {
                // ANY should have been resolved at construction time.
                // If it somehow reaches here, default to TCP.
                logging::emit(&self.log_trace, &events::PROTOCOL_FALLBACK);
                "tcp".to_string()
            }
        };

        vec![
            "--config".to_string(),
            self.configuration_path.clone(),
            "--auth-user-pass".to_string(),
            self.credentials_path.clone(),
            "--auth-nocache".to_string(),
            "--proto".to_string(),
            proto_value,
            "--user".to_string(),
            "nobody".to_string(),
            "--group".to_string(),
            "nogroup".to_string(),
            "--local".to_string(),
            self.socket_address.ip().to_string(),
            "--lport".to_string(),
            self.socket_address.port().to_string(),
        ]
    }

    /// Check a line of output for the initialization sequence marker.
    /// Returns true if the VPN connection has been established.
    fn check_output_line(line: &str) -> bool {
        line.contains(INIT_SEQUENCE_MARKER)
    }
}

impl Protocol for OpenVPN {
    async fn connect(&mut self) -> Status {
        if let Some(status) = self.reuse_owned_process() {
            return status;
        }
        let args = self.build_command_args();
        logging::emit(&self.log_trace, &events::CONNECTION_STARTED);
        let started = std::time::Instant::now();
        let child = Command::new("openvpn")
            .args(&args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let mut process = match child {
            Ok(child) => child,
            Err(error) => {
                logging::io_failure(
                    &self.log_trace,
                    &events::CONNECTION_FAILED,
                    "spawn",
                    &error,
                    Some(started.elapsed()),
                );
                self.status = Status::ERROR(ProductOSError::GenericError(error.to_string()));
                return self.status.clone();
            }
        };
        // Drain stderr without retaining arbitrary provider output or blocking the child on a full pipe.
        let stderr_task = process.stderr.take().map(|mut stderr| {
            let trace = self.log_trace.clone();
            tokio::spawn(async move {
                if let Err(error) = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await {
                    logging::io_failure(
                        &trace,
                        &events::CONNECTION_FAILED,
                        "stderr_read",
                        &error,
                        None,
                    );
                }
            })
        });
        let initialized = match process.stdout.take() {
            Some(stdout) => {
                await_initialization(
                    BufReader::new(stdout),
                    &self.log_trace,
                    Duration::from_secs(CONNECTION_TIMEOUT_SECS),
                )
                .await
            }
            None => {
                logging::detail(&self.log_trace,&events::CONNECTION_FAILED,"stdout_capture","stdout_unavailable","failed","The spawned VPN client has no captured stdout stream, so initialization cannot be observed.",Some(started.elapsed()),&[]);
                false
            }
        };
        if initialized {
            self.process = Some(process);
            self.status = Status::CONNECTED;
        } else {
            stop_process(&mut process, &self.log_trace, "startup_cleanup").await;
            if let Some(task) = stderr_task {
                task.abort();
            }
            self.status = Status::FAILED;
        }
        self.status.clone()
    }

    async fn disconnect(&mut self) -> Status {
        match self.process.as_mut() {
            None => {
                logging::detail(&self.log_trace,&events::DISCONNECTED,"disconnect","no_owned_process","not_running","No child process is owned by this VPN instance. This does not verify external VPN processes, network routes, or DNS state.",None,&[]);
                self.status = Status::DISCONNECTED;
            }
            Some(process) => {
                if stop_process(process, &self.log_trace, "disconnect").await {
                    self.process = None;
                    self.status = Status::DISCONNECTED;
                } else {
                    self.status = Status::ERROR(ProductOSError::GenericError(
                        "VPN process termination could not be confirmed".into(),
                    ));
                }
            }
        }
        self.status.clone()
    }

    fn get_status(&self) -> Status {
        self.status.clone()
    }

    fn get_configuration_path(&self) -> &str {
        self.configuration_path.as_str()
    }

    fn get_credentials_path(&self) -> &str {
        self.credentials_path.as_str()
    }

    fn get_host(&self) -> String {
        self.socket_address.ip().to_string()
    }

    fn get_port(&self) -> u16 {
        self.socket_address.port()
    }

    fn set_configuration_path(&mut self, config_path: &str) {
        self.configuration_path = config_path.to_string();
    }

    fn set_credentials_path(&mut self, creds_path: &str) {
        self.credentials_path = creds_path.to_string();
    }

    fn set_host(&mut self, host: &str) {
        self.socket_address = ProductOSUtilities::get_socket_address(host, self.get_port(), true);
    }

    fn set_port(&mut self, port: u16) {
        self.socket_address =
            ProductOSUtilities::get_socket_address(self.get_host().as_str(), port, true);
    }
}

async fn stop_process(process: &mut Child, trace: &LogTrace, stage: &'static str) -> bool {
    let started = std::time::Instant::now();
    match process.kill().await {
        Ok(()) => {
            logging::detail(trace,&events::DISCONNECTED,stage,"child_stopped","stopped","The owned VPN child was terminated and reaped. This does not independently verify route, DNS, or remote tunnel cleanup.",Some(started.elapsed()),&[]);
            true
        }
        Err(error) => {
            logging::io_failure(
                trace,
                &events::DISCONNECT_FAILED,
                stage,
                &error,
                Some(started.elapsed()),
            );
            false
        }
    }
}

async fn await_initialization<R: tokio::io::AsyncBufRead + Unpin>(
    reader: R,
    trace: &LogTrace,
    timeout: Duration,
) -> bool {
    let mut guard = InitializationGuard {
        trace,
        started: tokio::time::Instant::now(),
        finished: false,
    };
    let result = await_initialization_inner(reader, trace, timeout).await;
    guard.finished = true;
    result
}
struct InitializationGuard<'a> {
    trace: &'a LogTrace,
    started: tokio::time::Instant,
    finished: bool,
}
impl Drop for InitializationGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            logging::detail(self.trace,&events::CONNECTION_INTERRUPTED,"initialization","scope_ended","unconfirmed","Initialization observation ended without a result, for example after cancellation or unwinding. Child drop requests termination, but this event does not confirm reaping, remote shutdown, or network cleanup.",Some(self.started.elapsed()),&[]);
        }
    }
}

async fn await_initialization_inner<R: tokio::io::AsyncBufRead + Unpin>(
    reader: R,
    trace: &LogTrace,
    timeout: Duration,
) -> bool {
    let started = tokio::time::Instant::now();
    let deadline = started + timeout;
    let mut next_report = started + Duration::from_secs(5);
    let mut lines = reader.lines();
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            logging::detail(trace,&events::CONNECTION_FAILED,"initialization","initialization_timeout","failed","The elapsed startup deadline expired without observing the initialization marker. Check client startup, authentication, and network reachability; no provider-specific cause is inferred.",Some(started.elapsed()),&[]);
            return false;
        }
        let wake = deadline.min(next_report);
        match tokio::time::timeout_at(wake, lines.next_line()).await {
            Ok(Ok(Some(line))) => {
                if OpenVPN::check_output_line(&line) {
                    logging::detail(trace,&events::CONNECTION_ESTABLISHED,"initialization","initialization_marker","established","The VPN client emitted its initialization marker. This is not an independent routing, DNS, or remote reachability check.",Some(started.elapsed()),&[]);
                    return true;
                }
            }
            Ok(Ok(None)) => {
                logging::detail(trace,&events::CONNECTION_FAILED,"stdout_read","output_closed","failed","The stdout stream closed before the initialization marker. The client may have exited or closed output; the exit code is not inferred from EOF.",Some(started.elapsed()),&[]);
                return false;
            }
            Ok(Err(error)) => {
                logging::io_failure(
                    trace,
                    &events::CONNECTION_FAILED,
                    "stdout_read",
                    &error,
                    Some(started.elapsed()),
                );
                return false;
            }
            Err(_) => {}
        }
        tokio::task::yield_now().await;
        if tokio::time::Instant::now() >= next_report && tokio::time::Instant::now() < deadline {
            logging::emit_wait(trace, started.elapsed());
            next_report = tokio::time::Instant::now() + Duration::from_secs(5);
        }
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use tokio::io::AsyncWriteExt;
    fn trace() -> (&'static logging::tests::Capture, LogTrace) {
        let capture = Box::leak(Box::new(logging::tests::Capture::default()));
        (capture, LogTrace::from_static(capture))
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn diagnostic_repeated_connect_reuses_owned_child_and_clears_exited_state() {
        let (capture, trace) = trace();
        let child = Command::new("/bin/sh")
            .args(["-c", "exec sleep 60"])
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let id = child.id();
        let mut vpn = OpenVPN {
            status: Status::CONNECTED,
            configuration_path: String::new(),
            credentials_path: String::new(),
            socket_address: "127.0.0.1:0".parse().unwrap(),
            network_protocol: NetworkProtocol::TCP,
            process: Some(child),
            log_trace: trace,
        };
        assert_eq!(vpn.connect().await, Status::CONNECTED);
        assert_eq!(vpn.process.as_ref().unwrap().id(), id);
        assert_eq!(vpn.disconnect().await, Status::DISCONNECTED);
        let mut exited = Command::new("/bin/sh")
            .args(["-c", "exit 7"])
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        exited.wait().await.unwrap();
        vpn.process = Some(exited);
        vpn.status = Status::CONNECTED;
        assert_eq!(vpn.reuse_owned_process(), None);
        assert!(vpn.process.is_none());
        assert_eq!(vpn.status, Status::DISCONNECTED);
        let records = capture.0.lock().unwrap();
        assert!(records.iter().any(|(_, fields)| fields
            .iter()
            .any(|(key, value)| key == "exit_code" && value == "7")));
        for reason in ["owned_child_running", "child_exited_unsuccessfully"] {
            assert!(records.iter().any(|(_, fields)| fields
                .iter()
                .any(|(key, value)| key == "reason" && value == reason)));
        }
        assert!(!records
            .iter()
            .any(|(code, _)| code == events::CONNECTION_STARTED.code.as_str()));
    }

    #[tokio::test]
    async fn diagnostic_interrupted_wait_has_no_false_completion() {
        let (capture, trace) = trace();
        let (_writer, reader) = tokio::io::duplex(64);
        let mut future = Box::pin(await_initialization(
            BufReader::new(reader),
            &trace,
            Duration::from_secs(30),
        ));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(std::future::Future::poll(future.as_mut(), &mut context).is_pending());
        drop(future);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, events::CONNECTION_INTERRUPTED.code.as_str());
        assert!(records[0]
            .1
            .iter()
            .any(|(key, value)| key == "outcome" && value == "unconfirmed"));
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn diagnostic_owned_child_is_stopped_and_reaped() {
        let (capture, trace) = trace();
        let mut child = Command::new("/bin/sh")
            .args(["-c", "exec sleep 60"])
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        assert!(stop_process(&mut child, &trace, "startup_cleanup").await);
        assert!(child.try_wait().unwrap().is_some());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, events::DISCONNECTED.code.as_str());
        assert!(records[0]
            .1
            .iter()
            .any(|(key, value)| key == "stage" && value == "startup_cleanup"));
    }
    #[tokio::test]
    async fn diagnostic_disconnect_without_child_does_not_claim_network_cleanup() {
        let (capture, trace) = trace();
        let mut vpn = OpenVPN {
            status: Status::DISCONNECTED,
            configuration_path: String::new(),
            credentials_path: String::new(),
            socket_address: "127.0.0.1:0".parse().unwrap(),
            network_protocol: NetworkProtocol::TCP,
            process: None,
            log_trace: trace,
        };
        vpn.disconnect().await;
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(records[0]
            .1
            .iter()
            .any(|(key, value)| key == "reason" && value == "no_owned_process"));
    }
    #[tokio::test(start_paused = true)]
    async fn diagnostic_verbose_output_is_not_counted_as_elapsed_seconds() {
        let (capture, trace) = trace();
        let mut output = "PRIVATE_PROVIDER_LINE\n".repeat(100);
        output.push_str("Initialization Sequence Completed\n");
        assert!(await_initialization(output.as_bytes(), &trace, Duration::from_secs(30)).await);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, events::CONNECTION_ESTABLISHED.code.as_str());
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[tokio::test(start_paused = true)]
    async fn diagnostic_silent_client_uses_measured_deadline_and_wait_intervals() {
        let (capture, trace) = trace();
        let (_writer, reader) = tokio::io::duplex(64);
        assert!(
            !await_initialization(BufReader::new(reader), &trace, Duration::from_secs(12)).await
        );
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 3);
        for (index, seconds) in [(0, "5"), (1, "10")] {
            assert_eq!(records[index].0, events::CONNECTION_WAITING.code.as_str());
            assert!(records[index]
                .1
                .iter()
                .any(|(key, value)| key == "wait_seconds" && value == seconds));
        }
        assert!(records[2]
            .1
            .iter()
            .any(|(key, value)| key == "reason" && value == "initialization_timeout"));
        assert!(records[2]
            .1
            .iter()
            .any(|(key, value)| key == "duration_ms" && value == "12000"));
    }
    #[tokio::test]
    async fn diagnostic_eof_and_invalid_output_have_distinct_causes() {
        for (output, reason) in [
            (&b""[..], "output_closed"),
            (&b"\xff\n"[..], "invalid_data"),
        ] {
            let (capture, trace) = trace();
            assert!(!await_initialization(output, &trace, Duration::from_secs(1)).await);
            let records = capture.0.lock().unwrap();
            assert_eq!(records.len(), 1);
            assert!(records[0]
                .1
                .iter()
                .any(|(key, value)| key == "reason" && value == reason));
        }
    }
    #[tokio::test(start_paused = true)]
    async fn diagnostic_fragmented_marker_is_not_lost_on_wait_ticks() {
        let (capture, trace) = trace();
        let (mut writer, reader) = tokio::io::duplex(64);
        let writer = tokio::spawn(async move {
            writer.write_all(b"Initialization Sequence ").await.unwrap();
            tokio::time::sleep(Duration::from_secs(6)).await;
            writer.write_all(b"Completed\n").await.unwrap();
        });
        assert!(
            await_initialization(BufReader::new(reader), &trace, Duration::from_secs(12)).await
        );
        writer.await.unwrap();
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].0, events::CONNECTION_WAITING.code.as_str());
        assert_eq!(records[1].0, events::CONNECTION_ESTABLISHED.code.as_str());
    }
}
