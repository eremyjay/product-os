//! JSON-RPC stdio client for child processes.

use std::io::BufReader;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use product_os_log_trace::LogTrace;
use serde_json::{json, Value};
use std::time::Instant;

use crate::error::{JsonRpcError, Result};
use crate::framing::{read_message, write_line, write_message, StdioFraming};

static NEXT_RPC_ID: AtomicU64 = AtomicU64::new(10);

type NotificationFn = dyn FnMut(&str, &Value) + Send;

struct Pipe {
    stdin: std::process::ChildStdin,
    reader: BufReader<std::process::ChildStdout>,
}

/// Connected JSON-RPC child process session.
pub struct JsonRpcClient {
    child: JsonRpcTerminationHandle,
    io: Mutex<Pipe>,
    framing: StdioFraming,
    on_notification: Arc<Mutex<Option<Box<NotificationFn>>>>,
}

/// Cloneable control handle for the child process behind a JSON-RPC stdio session.
#[derive(Clone)]
pub struct JsonRpcTerminationHandle {
    child: Arc<Mutex<Child>>,
    log_trace: LogTrace,
    framing: StdioFraming,
}

impl JsonRpcTerminationHandle {
    /// Terminate and reap the owned JSON-RPC child process.
    pub fn terminate(&self) {
        let started = Instant::now();
        let mut stage = "child_lock";
        let result = (|| -> Result<()> {
            let mut child = self
                .child
                .lock()
                .map_err(|_| JsonRpcError::Client("child lock poisoned".into()))?;
            stage = "child_status";
            if child.try_wait()?.is_some() {
                return Ok(());
            }
            stage = "child_kill";
            if let Err(error) = child.kill() {
                // A concurrent natural exit is successful cleanup once reaped.
                if child.try_wait()?.is_none() {
                    return Err(error.into());
                }
            }
            stage = "child_wait";
            child.wait()?;
            Ok(())
        })();
        emit_client_result(
            &self.log_trace,
            "terminate",
            stage,
            self.framing,
            started,
            &result,
        );
    }
}

impl JsonRpcClient {
    /// Spawn a child and connect over newline-delimited stdio JSON-RPC.
    pub fn spawn(command: &str, args: &[&str]) -> Result<Self> {
        Self::spawn_with_options(command, args, None, &[], StdioFraming::NewlineDelimited)
    }

    /// Spawn an LSP language server (Content-Length framing).
    pub fn spawn_lsp(command: &str, args: &[&str], cwd: Option<&std::path::Path>) -> Result<Self> {
        Self::spawn_with_options(command, args, cwd, &[], StdioFraming::ContentLength)
    }

    /// Spawn a child with optional working directory and extra environment variables.
    pub fn spawn_with_options(
        command: &str,
        args: &[&str],
        cwd: Option<&std::path::Path>,
        env: &[(&str, &str)],
        framing: StdioFraming,
    ) -> Result<Self> {
        Self::spawn_with_options_and_log_trace(command, args, cwd, env, framing, LogTrace::noop())
    }

    /// Spawn with an explicit operational hook; command, arguments, environment, and paths are excluded from events.
    pub fn spawn_with_options_and_log_trace(
        command: &str,
        args: &[&str],
        cwd: Option<&std::path::Path>,
        env: &[(&str, &str)],
        framing: StdioFraming,
        log_trace: LogTrace,
    ) -> Result<Self> {
        let started = Instant::now();
        let mut cmd = Command::new(command);
        cmd.args(args);
        if let Some(cwd) = cwd {
            cmd.current_dir(cwd);
        }
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::null());
        let spawned = cmd.spawn().map_err(JsonRpcError::from);
        emit_client_result(
            &log_trace,
            "spawn",
            "child_spawn",
            framing,
            started,
            &spawned,
        );
        let mut child = spawned?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| JsonRpcError::Client("stdin missing".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| JsonRpcError::Client("stdout missing".into()))?;
        Ok(Self {
            child: JsonRpcTerminationHandle {
                child: Arc::new(Mutex::new(child)),
                log_trace,
                framing,
            },
            io: Mutex::new(Pipe {
                stdin,
                reader: BufReader::new(stdout),
            }),
            framing,
            on_notification: Arc::new(Mutex::new(None)),
        })
    }

    /// Return a handle that can terminate the owned child without waiting for request I/O locks.
    pub fn termination_handle(&self) -> JsonRpcTerminationHandle {
        self.child.clone()
    }

    /// Register a handler for server notifications (e.g. LSP `publishDiagnostics`).
    pub fn set_notification_handler<F>(&self, handler: F)
    where
        F: FnMut(&str, &Value) + Send + 'static,
    {
        let started = Instant::now();
        let result = match self.on_notification.lock() {
            Ok(mut guard) => {
                *guard = Some(Box::new(handler));
                Ok(())
            }
            Err(_) => Err(JsonRpcError::Client(
                "notification handler lock poisoned".into(),
            )),
        };
        if result.is_err() {
            emit_client_result(
                &self.child.log_trace,
                "notification_handler",
                "notification_handler_lock",
                self.framing,
                started,
                &result,
            );
        }
    }

    /// Send a request and wait for the matching response id.
    pub fn call(&self, method: &str, params: Value) -> Result<Value> {
        let started = Instant::now();
        let mut stage = "prepare";
        let result = (|| {
            let id = NEXT_RPC_ID.fetch_add(1, Ordering::SeqCst);
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params,
            });
            stage = "io_lock";
            let mut io = self
                .io
                .lock()
                .map_err(|_| JsonRpcError::Client("mutex poisoned".into()))?;
            stage = "request_write";
            if self.framing == StdioFraming::ContentLength {
                write_message(&mut io.stdin, &req, self.framing)?;
            } else {
                write_line(&mut io.stdin, &req)?;
            }
            stage = "response_read";
            self.read_until_id(&mut io.reader, id)
        })();
        emit_client_result(
            &self.child.log_trace,
            crate::events::method_category(method),
            stage,
            self.framing,
            started,
            &result,
        );
        result
    }

    /// Send a notification (no response expected).
    pub fn notify(&self, method: &str, params: Value) -> Result<()> {
        let started = Instant::now();
        let mut stage = "prepare";
        let result = (|| {
            let req = json!({
                "jsonrpc": "2.0",
                "method": method,
                "params": params,
            });
            stage = "io_lock";
            let mut io = self
                .io
                .lock()
                .map_err(|_| JsonRpcError::Client("mutex poisoned".into()))?;
            stage = "notification_write";
            if self.framing == StdioFraming::ContentLength {
                write_message(&mut io.stdin, &req, self.framing)
            } else {
                write_line(&mut io.stdin, &req)
            }
        })();
        emit_client_result(
            &self.child.log_trace,
            crate::events::method_category(method),
            stage,
            self.framing,
            started,
            &result,
        );
        result
    }

    fn read_until_id<R: std::io::BufRead>(&self, reader: &mut R, want: u64) -> Result<Value> {
        loop {
            let Some((msg, _)) = read_message(reader)? else {
                return Err(JsonRpcError::UnexpectedEof);
            };
            let v: Value = serde_json::from_str(&msg)?;
            if v.get("id").is_none() {
                if let Some(method) = v.get("method").and_then(|m| m.as_str()) {
                    if let Ok(mut guard) = self.on_notification.lock() {
                        if let Some(handler) = guard.as_mut() {
                            let params = v.get("params").cloned().unwrap_or(Value::Null);
                            handler(method, &params);
                        }
                    }
                }
                continue;
            }
            if v.get("id").and_then(|id| id.as_u64()) == Some(want) {
                if let Some(err) = v.get("error") {
                    let code = err.get("code").and_then(|c| c.as_i64());
                    let msg = err
                        .get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("json-rpc error");
                    return Err(JsonRpcError::RemoteResponse {
                        code,
                        message: msg.to_string(),
                    });
                }
                return v
                    .get("result")
                    .cloned()
                    .ok_or_else(|| JsonRpcError::Client("missing result".into()));
            }
        }
    }
}

fn emit_client_result<T>(
    trace: &LogTrace,
    operation: &'static str,
    stage: &'static str,
    framing: StdioFraming,
    started: Instant,
    result: &Result<T>,
) {
    let (descriptor, outcome, reason, explanation) = match result {
        Ok(_) => (
            &crate::events::CLIENT_COMPLETED,
            "completed",
            "none",
            match stage {
                "child_spawn" => {
                    "The child process was spawned; protocol readiness is not yet established."
                }
                "notification_write" => {
                    "The notification was flushed to the peer; no acknowledgement is expected."
                }
                "child_wait" | "child_status" => {
                    "The child process exited and its status was collected."
                }
                _ => "The peer returned the matching request result.",
            },
        ),
        Err(error) => {
            let (mut reason, mut explanation) = error.diagnostic_detail();
            if matches!(
                stage,
                "io_lock" | "child_lock" | "notification_handler_lock"
            ) {
                reason = "lock_poisoned";
                explanation = "A prior panic poisoned shared client state; rebuild the client after inspecting the failing worker.";
            } else if stage == "child_spawn" {
                reason = match error {
                    JsonRpcError::Io(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        "executable_or_directory_missing"
                    }
                    JsonRpcError::Io(error)
                        if error.kind() == std::io::ErrorKind::PermissionDenied =>
                    {
                        "spawn_permission_denied"
                    }
                    _ => "spawn_failed",
                };
                explanation = "The child could not be started; check executable availability, working directory, permissions, and process limits.";
            }
            let rejected =
                matches!(error, JsonRpcError::RemoteResponse { code, .. } if *code != Some(-32603));
            (
                if rejected {
                    &crate::events::REQUEST_REJECTED
                } else {
                    &crate::events::OPERATION_FAILED
                },
                if rejected { "rejected" } else { "failed" },
                reason,
                explanation,
            )
        }
    };
    crate::events::emit_operation_detail(
        trace,
        descriptor,
        operation,
        outcome,
        reason,
        explanation,
        stage,
        started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        match framing {
            StdioFraming::NewlineDelimited => "newline",
            StdioFraming::ContentLength => "content_length",
        },
    );
}

impl Drop for JsonRpcClient {
    fn drop(&mut self) {
        // A dropped `Child` is not reaped by the standard library. MCP/LSP
        // clients own their stdio server, so ensure connection failures and
        // bundle teardown do not leave a live server or zombie process behind.
        self.child.terminate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl product_os_log_trace::EventHook for Capture {
        fn emit(
            &self,
            event: &product_os_log_trace::Event<'_>,
        ) -> std::result::Result<(), product_os_log_trace::EmitError> {
            event.validate().unwrap();
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                event
                    .fields
                    .iter()
                    .map(|field| {
                        (
                            field.key.into(),
                            match field.value {
                                product_os_log_trace::FieldValue::Code(value) => value.into(),
                                product_os_log_trace::FieldValue::Explanation(value) => {
                                    value.as_str().into()
                                }
                                _ => String::new(),
                            },
                        )
                    })
                    .collect(),
            ));
            Ok(())
        }
    }

    #[test]
    fn missing_executable_reports_safe_spawn_guidance() {
        let capture = Box::leak(Box::new(Capture::default()));
        assert!(JsonRpcClient::spawn_with_options_and_log_trace(
            "/PRIVATE_MISSING_EXECUTABLE",
            &["PRIVATE_ARG"],
            None,
            &[],
            StdioFraming::ContentLength,
            LogTrace::from_static(capture)
        )
        .is_err());
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0]
            .1
            .contains(&("reason".into(), "executable_or_directory_missing".into())));
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }

    #[cfg(unix)]
    #[test]
    fn client_reports_results_peer_rejection_notifications_and_reaping() {
        let capture = Box::leak(Box::new(Capture::default()));
        // Local fixture only; no sockets or external services.
        let script = r#"import sys,json
for line in sys.stdin:
 r=json.loads(line)
 if 'id' not in r: continue
 if r['method']=='PRIVATE_REJECT': o={'jsonrpc':'2.0','id':r['id'],'error':{'code':-32602,'message':'PRIVATE_ERROR'}}
 else: o={'jsonrpc':'2.0','id':r['id'],'result':'PRIVATE_RESULT'}
 print(json.dumps({'jsonrpc':'2.0','method':'PRIVATE_NOTIFICATION','params':{}}),flush=True)
 print(json.dumps(o),flush=True)
"#;
        let client = JsonRpcClient::spawn_with_options_and_log_trace(
            "/usr/bin/env",
            &["python3", "-u", "-c", script],
            None,
            &[],
            StdioFraming::NewlineDelimited,
            LogTrace::from_static(capture),
        )
        .unwrap();
        let notifications = Arc::new(AtomicU64::new(0));
        let observed = Arc::clone(&notifications);
        client.set_notification_handler(move |_, _| {
            observed.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(
            client
                .call("ping", json!({"secret":"PRIVATE_PARAM"}))
                .unwrap(),
            json!("PRIVATE_RESULT")
        );
        assert!(matches!(
            client.call("PRIVATE_REJECT", json!({})),
            Err(JsonRpcError::RemoteResponse {
                code: Some(-32602),
                ..
            })
        ));
        client
            .notify("notifications/initialized", json!({}))
            .unwrap();
        assert_eq!(notifications.load(Ordering::Relaxed), 2);
        let mut oversized = std::io::Cursor::new(b"Content-Length: 999999999\r\n\r\n");
        assert_eq!(
            client
                .read_until_id(&mut oversized, 1)
                .unwrap_err()
                .diagnostic_detail()
                .0,
            "message_limit_exceeded"
        );
        client.termination_handle().terminate();
        let rows = capture.0.lock().unwrap();
        assert!(rows
            .iter()
            .any(|(_, fields)| fields.contains(&("stage".into(), "child_spawn".into()))));
        assert!(rows.iter().any(
            |(code, fields)| code == "product_os.jsonrpc.request.rejected"
                && fields.contains(&("reason".into(), "invalid_params".into()))
        ));
        assert!(rows
            .iter()
            .any(|(_, fields)| fields.contains(&("stage".into(), "notification_write".into()))));
        assert!(rows
            .iter()
            .any(|(_, fields)| fields.contains(&("stage".into(), "child_wait".into()))));
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }

    #[cfg(unix)]
    #[test]
    fn termination_handle_stops_child_without_io_lock() {
        let client =
            Arc::new(JsonRpcClient::spawn("sh", &["-c", "sleep 30"]).expect("spawn child"));
        let handle = client.termination_handle();
        let blocked_call = {
            let client = Arc::clone(&client);
            std::thread::spawn(move || client.call("tools/call", json!({})))
        };
        std::thread::sleep(std::time::Duration::from_millis(25));
        handle.terminate();
        assert!(blocked_call.join().expect("call worker").is_err());
        let status = handle
            .child
            .lock()
            .expect("child lock")
            .try_wait()
            .expect("child status");
        assert!(status.is_some(), "terminated child must be reaped");
    }
}
