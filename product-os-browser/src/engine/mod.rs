use crate::config::{Browser, NetworkProxy};
use crate::engine::chromium::Chromium;
use crate::engine::gecko::Gecko;
use product_os_utilities::ProductOSError;
use std::future::Future;

#[cfg(feature = "webview")]
use crate::engine::webview::WebView;
#[cfg(feature = "webview")]
use wry::ProxyConfig;

mod chromium;
mod gecko;
mod gecko_nss;
pub(crate) mod paths;
pub mod preferences;
mod profile_cleanup;
mod shadow_window;
#[cfg(feature = "webview")]
mod webview;

use std::process::{Command, Stdio};

/// Whether to discard engine process stdout/stderr (`BROWSER_ENGINE_OUTPUT=1` forces capture).
pub fn should_suppress_engine_output(config: &Browser) -> bool {
    if matches!(
        std::env::var("BROWSER_ENGINE_OUTPUT").as_deref(),
        Ok("1") | Ok("true") | Ok("TRUE")
    ) {
        return false;
    }
    config.suppress_engine_output
}

/// Apply stdout/stderr redirection for spawned browser engines.
pub fn configure_engine_stdio(cmd: &mut tokio::process::Command, suppress: bool) {
    if suppress {
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
    }
}

/// Chromium flags that reduce native logging when engine output is suppressed.
pub fn chromium_quiet_args() -> &'static [&'static str] {
    &["--disable-logging", "--log-level=3", "--disable-breakpad"]
}

pub enum BrowserEngineKind {
    Gecko(Gecko),
    Chromium(Chromium),
    #[cfg(feature = "webview")]
    Webview(WebView),
}

pub struct EngineProcess {
    process: Option<tokio::process::Child>,
    #[cfg(feature = "webview")]
    webview: Option<(String, Option<ProxyConfig>)>,
}

/// Observes only a polled owned-child termination. Dropping the wait leaves
/// process exit unconfirmed even when the kill request was accepted.
struct TerminationObservation<'a> {
    trace: &'a product_os_log_trace::LogTrace,
    kind: &'a str,
    started: std::time::Instant,
    stage: &'static str,
    finished: bool,
}

impl Drop for TerminationObservation<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::events::engine_termination_at(
                    self.trace, self.kind, "termination_interrupted", self.stage, None, self.started,
                );
            }));
        }
    }
}

impl EngineProcess {
    pub fn new() -> Self {
        Self {
            process: None,
            #[cfg(feature = "webview")]
            webview: None,
        }
    }

    pub fn new_from_process(process: tokio::process::Child) -> Self {
        Self {
            process: Some(process),
            #[cfg(feature = "webview")]
            webview: None,
        }
    }

    /// OS process id when spawned as a child process.
    pub fn pid(&self) -> Option<u32> {
        self.process.as_ref().and_then(|p| p.id())
    }

    /// True when the spawned engine child process is still running.
    ///
    /// Uses `Child::try_wait` when available, otherwise falls back to `kill -0` on the pid.
    pub fn is_process_alive(&mut self) -> bool {
        if let Some(proc) = self.process.as_mut() {
            match proc.try_wait() {
                Ok(Some(_)) => false,
                Ok(None) => true,
                Err(_) => self.pid().map(pid_is_alive).unwrap_or(false),
            }
        } else {
            #[cfg(feature = "webview")]
            {
                self.webview.is_some()
            }
            #[cfg(not(feature = "webview"))]
            {
                false
            }
        }
    }

    /// Non-mutating liveness probe via pid only (safe behind shared locks).
    pub fn is_process_alive_by_pid(&self) -> bool {
        self.pid().map(pid_is_alive).unwrap_or_else(|| {
            #[cfg(feature = "webview")]
            {
                self.webview.is_some()
            }
            #[cfg(not(feature = "webview"))]
            {
                false
            }
        })
    }

    #[cfg(feature = "webview")]
    pub fn new_from_webview(agent: String, proxy_config: Option<ProxyConfig>) -> Self {
        Self {
            process: None,
            webview: Some((agent, proxy_config)),
        }
    }

    /// Spawn a background task that logs when the engine child process exits.
    pub fn spawn_process_exit_poll(pid: u32, _engine: &'static str, _profile_path: Option<String>) {
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                if !pid_is_alive(pid) {
                    break;
                }
            }
        });
    }

    pub fn get_process(self) -> Option<tokio::process::Child> {
        self.process
    }

    pub async fn terminate(self) -> Result<(), ProductOSError> {
        self.terminate_with_log_trace(&product_os_log_trace::LogTrace::noop(), "other")
            .await
    }

    pub async fn terminate_with_log_trace(
        mut self,
        trace: &product_os_log_trace::LogTrace,
        kind: &str,
    ) -> Result<(), ProductOSError> {
        let started = std::time::Instant::now();
        if let Some(mut proc) = self.process.take() {
            // A child may have exited or already been reaped before stop.
            // Observe that state before requesting a kill.
            if matches!(proc.try_wait(), Ok(Some(_))) {
                crate::events::engine_termination_at(
                    trace, kind, "child_exit_observed", "preflight", None, started,
                );
                return Ok(());
            }
            let mut observation = TerminationObservation {
                trace, kind, started, stage: "kill", finished: false,
            };
            if let Err(error) = proc.start_kill() {
                observation.finished = true;
                // The child can exit between the preflight and kill request.
                if matches!(proc.try_wait(), Ok(Some(_))) {
                    crate::events::engine_termination_at(
                        trace, kind, "child_exit_observed", "kill_recheck", None, started,
                    );
                    return Ok(());
                }
                crate::events::engine_termination_at(
                    trace, kind, "kill_failed", "kill", Some(error.kind()), started,
                );
                return Err(ProductOSError::GenericError(error.to_string()));
            }
            observation.stage = "wait";
            let result = proc.wait().await;
            observation.finished = true;
            match result {
                Ok(_) => crate::events::engine_termination(trace, kind, "child_exit_observed", None, started),
                Err(error) => {
                    crate::events::engine_termination_at(
                        trace, kind, "wait_failed", "wait", Some(error.kind()), started,
                    );
                    return Err(ProductOSError::GenericError(error.to_string()));
                }
            }
        } else {
            crate::events::engine_termination(trace, kind, "no_owned_child", None, started);
        }
        Ok(())
    }

    #[cfg(feature = "webview")]
    pub fn run_webview(self, config: Option<Browser>) -> Result<(), ProductOSError> {
        match self.webview {
            None => Err(ProductOSError::GenericError(format!("No event loop found"))),
            Some((agent, proxy_config)) => {
                WebView::run_browser(agent, proxy_config, config);
                Ok(())
            }
        }
    }
}

/// True iff the process with `pid` is still alive (`kill -0` on Unix).
pub fn pid_is_alive(pid: u32) -> bool {
    if cfg!(windows) {
        return false;
    }
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub trait Engine: Send + Sync {
    fn generate(agent: String, config: &Browser, proxy_config: &Option<NetworkProxy>) -> Self;
    fn start(&self) -> impl Future<Output = Result<EngineProcess, ProductOSError>>;
    fn start_with_log_trace(
        &self,
        _trace: &product_os_log_trace::LogTrace,
    ) -> impl Future<Output = Result<EngineProcess, ProductOSError>> {
        self.start()
    }
    fn stop(&self, process: EngineProcess) -> impl Future<Output = Result<(), ProductOSError>>;
    fn stop_with_log_trace(
        &self,
        process: EngineProcess,
        _trace: &product_os_log_trace::LogTrace,
    ) -> impl Future<Output = Result<(), ProductOSError>> {
        self.stop(process)
    }
}

pub struct BrowserEngine {
    engine: BrowserEngineKind,
}

impl BrowserEngine {
    pub fn new(
        agent: String,
        config: &Browser,
        proxy_config: &Option<NetworkProxy>,
    ) -> Result<Self, ProductOSError> {
        let engine = match config.kind.as_str() {
            "firefox" | "gecko" => {
                BrowserEngineKind::Gecko(Gecko::generate(agent, config, proxy_config))
            }
            "chrome" | "chromium" => {
                BrowserEngineKind::Chromium(Chromium::generate(agent, config, proxy_config))
            }
            #[cfg(feature = "webview")]
            "webview" => BrowserEngineKind::Webview(WebView::generate(agent, config, proxy_config)),
            kind => {
                return Err(ProductOSError::GenericError(format!(
                    "Browser kind not valid: {}",
                    kind
                )))
            }
        };

        Ok(Self { engine })
    }

    pub async fn start(&self) -> Result<EngineProcess, ProductOSError> {
        match &self.engine {
            BrowserEngineKind::Gecko(engine) => engine.start().await,
            BrowserEngineKind::Chromium(engine) => engine.start().await,
            #[cfg(feature = "webview")]
            BrowserEngineKind::Webview(engine) => engine.start().await,
        }
    }

    /// Starts an engine with typed process failure diagnostics at the source.
    pub async fn start_with_log_trace(
        &self,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<EngineProcess, ProductOSError> {
        match &self.engine {
            BrowserEngineKind::Gecko(engine) => engine.start_with_log_trace(trace).await,
            BrowserEngineKind::Chromium(engine) => engine.start_with_log_trace(trace).await,
            #[cfg(feature = "webview")]
            BrowserEngineKind::Webview(engine) => engine.start_with_log_trace(trace).await,
        }
    }

    pub async fn stop_with_log_trace(
        &self,
        process: EngineProcess,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<(), ProductOSError> {
        match &self.engine {
            BrowserEngineKind::Gecko(engine) => engine.stop_with_log_trace(process, trace).await,
            BrowserEngineKind::Chromium(engine) => engine.stop_with_log_trace(process, trace).await,
            #[cfg(feature = "webview")]
            BrowserEngineKind::Webview(engine) => engine.stop_with_log_trace(process, trace).await,
        }
    }

    pub async fn stop(&self, process: EngineProcess) -> Result<(), ProductOSError> {
        match &self.engine {
            BrowserEngineKind::Gecko(engine) => engine.stop(process).await,
            BrowserEngineKind::Chromium(engine) => engine.stop(process).await,
            #[cfg(feature = "webview")]
            BrowserEngineKind::Webview(engine) => engine.stop(process).await,
        }
    }
}

/// Preserve the typed OS cause before engine adapters convert it to their public error.
fn spawn_engine(
    command: &mut tokio::process::Command,
    trace: &product_os_log_trace::LogTrace,
    kind: &str,
) -> std::io::Result<tokio::process::Child> {
    command.spawn().map_err(|error| {
        crate::events::engine_spawn_failed(trace, kind, &error);
        error
    })
}

#[cfg(test)]
mod spawn_diagnostic_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<String>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                event
                    .fields
                    .iter()
                    .map(|field| match field.value {
                        FieldValue::Code(value) => value.to_string(),
                        FieldValue::Explanation(value) => value.as_str().to_string(),
                        FieldValue::DurationMs(value) => value.to_string(),
                        _ => panic!("unexpected spawn field"),
                    })
                    .collect(),
            ));
            Ok(())
        }
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn diagnostic_browser_termination_observes_child_and_no_child() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        EngineProcess::new()
            .terminate_with_log_trace(&trace, "chromium")
            .await
            .unwrap();
        let child = tokio::process::Command::new("/bin/sleep")
            .arg("60")
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            EngineProcess::new_from_process(child).terminate_with_log_trace(&trace, "chromium"),
        )
        .await
        .unwrap()
        .unwrap();
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].1.iter().any(|value| value == "no_owned_child"));
        assert!(rows[1].1.iter().any(|value| value == "child_exit_observed"));
        assert!(rows
            .iter()
            .all(|(code, _)| code == "product_os.browser.engine.termination_returned"));
    }

    #[tokio::test]
    async fn diagnostic_browser_spawn_preserves_missing_executable_cause() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let path = std::env::temp_dir().join(format!(
            "PRIVATE_MISSING_BROWSER_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        assert!(!path.exists());
        let error =
            spawn_engine(&mut tokio::process::Command::new(path), &trace, "chromium").unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "product_os.browser.engine.spawn_failed");
        assert!(rows[0]
            .1
            .iter()
            .any(|value| value == "executable_not_found"));
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }
}

#[cfg(all(test, unix))]
mod termination_tests {
    use super::{EngineProcess, TerminationObservation};
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event.fields.iter().filter_map(|field| {
                if let FieldValue::Code(code) = field.value {
                    Some((field.key.to_owned(), code.to_owned()))
                } else {
                    None
                }
            }).collect();
            self.0.lock().unwrap().push((event.descriptor.code.as_str().into(), fields));
            Ok(())
        }
    }

    #[tokio::test]
    async fn owned_child_exit_and_dropped_wait_are_distinct() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let child = tokio::process::Command::new("/bin/sleep")
            .arg("30")
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        EngineProcess::new_from_process(child)
            .terminate_with_log_trace(&trace, "chromium")
            .await
            .unwrap();
        {
            let pending = async {
                let _observation = TerminationObservation {
                    trace: &trace, kind: "chromium", started: std::time::Instant::now(),
                    stage: "wait", finished: false,
                };
                std::future::pending::<()>().await;
            };
            tokio::pin!(pending);
            tokio::select! {
                _ = &mut pending => unreachable!(),
                _ = tokio::time::sleep(std::time::Duration::from_millis(1)) => {},
            }
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert!(records[0].0.ends_with("termination_returned"));
        assert!(records[0].1.contains(&("reason".into(), "child_exit_observed".into())));
        assert!(records[1].0.ends_with("termination_interrupted"));
        assert!(records[1].1.contains(&("stage".into(), "wait".into())));
    }

    #[tokio::test]
    async fn already_reaped_child_is_reported_as_exited_without_killing() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let mut child = tokio::process::Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        child.wait().await.unwrap();
        EngineProcess::new_from_process(child)
            .terminate_with_log_trace(&trace, "chromium")
            .await
            .unwrap();
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(records[0].0.ends_with("termination_returned"));
        assert!(records[0].1.contains(&("reason".into(), "child_exit_observed".into())));
        assert!(records[0].1.contains(&("stage".into(), "preflight".into())));
    }
}
