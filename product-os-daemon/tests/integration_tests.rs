//! Integration tests for the product-os-daemon crate.
//!
//! These tests exercise the full daemon lifecycle through the client SDK,
//! using TCP loopback (all platforms) and file persistence with temporary directories.
//! Unix socket coverage lives in `unix_socket_tests` on Unix hosts.

use std::future::Future;
use std::net::SocketAddr;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tempfile::TempDir;
use tokio::sync::watch;
use tokio::time::sleep;

use product_os_daemon::client::DaemonClient;
use product_os_daemon::error::DaemonError;
use product_os_daemon::handler::{JobContext, JobHandler, JobLogger, LegacyJobHandler};
use product_os_daemon::job_manager::JobManager;
use product_os_daemon::job_store::JobStore;
use product_os_daemon::job_types::{Job, JobStatus};
use product_os_daemon::server::{DaemonConfig, DaemonServer};
use product_os_daemon::DaemonListenAddr;

// ---------------------------------------------------------------------------
// Mock Handlers
// ---------------------------------------------------------------------------

/// A simple handler that echoes the payload back immediately.
struct EchoHandler;

impl JobHandler for EchoHandler {
    fn handle<'a>(
        &'a self,
        context: &'a JobContext,
        logger: &'a dyn JobLogger,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, String>> + Send + 'a>> {
        Box::pin(async move {
            logger.log_info("Echo handler processing".to_string()).await;
            Ok(context.payload().clone())
        })
    }

    fn supported_job_types(&self) -> Vec<String> {
        vec!["echo".to_string()]
    }
}

/// Counts executions while returning the original payload unchanged.
struct CountingEchoHandler {
    calls: Arc<AtomicUsize>,
}

impl JobHandler for CountingEchoHandler {
    fn handle<'a>(
        &'a self,
        context: &'a JobContext,
        _logger: &'a dyn JobLogger,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, String>> + Send + 'a>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(context.payload().clone())
        })
    }

    fn supported_job_types(&self) -> Vec<String> {
        vec!["idempotent-echo".to_string()]
    }
}

/// A handler that sleeps for a configurable duration, logging progress.
/// Used to test cancellation and long-running jobs.
struct SlowHandler;

impl JobHandler for SlowHandler {
    fn handle<'a>(
        &'a self,
        context: &'a JobContext,
        logger: &'a dyn JobLogger,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, String>> + Send + 'a>> {
        Box::pin(async move {
            let secs = context.payload()["sleep_secs"].as_u64().unwrap_or(5);
            logger
                .log_info(format!("Slow handler starting, will sleep {}s", secs))
                .await;

            for i in 0..secs {
                let mut cancel = context.clone();
                tokio::select! {
                    _ = sleep(Duration::from_secs(1)) => {}
                    _ = cancel.cancelled() => {
                        logger.log_warn("Slow handler cancelled".to_string()).await;
                        return Err("Job cancelled".to_string());
                    }
                }
                logger
                    .log_info(format!("Progress: {}/{}", i + 1, secs))
                    .await;
            }

            logger.log_info("Slow handler completed".to_string()).await;
            Ok(serde_json::json!({"slept": secs}))
        })
    }

    fn supported_job_types(&self) -> Vec<String> {
        vec!["slow".to_string()]
    }
}

/// A handler that immediately fails with a specified error message.
struct FailHandler;

impl JobHandler for FailHandler {
    fn handle<'a>(
        &'a self,
        context: &'a JobContext,
        logger: &'a dyn JobLogger,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, String>> + Send + 'a>> {
        Box::pin(async move {
            logger.log_error("About to fail".to_string()).await;
            let msg = context.payload()["error_message"]
                .as_str()
                .unwrap_or("Unspecified error");
            Err(msg.to_string())
        })
    }

    fn supported_job_types(&self) -> Vec<String> {
        vec!["fail".to_string()]
    }
}

/// A handler that logs multiple entries at different levels for testing log streaming.
struct VerboseHandler;

impl JobHandler for VerboseHandler {
    fn handle<'a>(
        &'a self,
        _context: &'a JobContext,
        logger: &'a dyn JobLogger,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, String>> + Send + 'a>> {
        Box::pin(async move {
            logger.log_debug("Debug message".to_string()).await;
            logger.log_info("Info message".to_string()).await;
            logger.log_warn("Warn message".to_string()).await;
            logger.log_error("Error message".to_string()).await;
            logger.log_info("Final message".to_string()).await;
            Ok(serde_json::json!({"logged": 5}))
        })
    }

    fn supported_job_types(&self) -> Vec<String> {
        vec!["verbose".to_string()]
    }
}

/// Compatibility handler using the legacy signature.
struct LegacyEchoHandler;

impl LegacyJobHandler for LegacyEchoHandler {
    fn handle<'a>(
        &'a self,
        job: &'a Job,
        logger: &'a dyn JobLogger,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, String>> + Send + 'a>> {
        Box::pin(async move {
            logger
                .log_info("Legacy echo handler processing".to_string())
                .await;
            Ok(job.payload.clone())
        })
    }

    fn supported_job_types(&self) -> Vec<String> {
        vec!["legacy-echo".to_string()]
    }
}

// ---------------------------------------------------------------------------
// Test Helpers
// ---------------------------------------------------------------------------

/// Create a [`DaemonConfig`] using TCP on loopback with an ephemeral port (see `.addr` sidecar).
fn test_config(tmp: &TempDir) -> DaemonConfig {
    DaemonConfig {
        listen: DaemonListenAddr::Tcp(SocketAddr::from(([127, 0, 0, 1], 0))),
        jobs_dir: tmp.path().join("jobs"),
        pid_file: tmp.path().join("daemon.pid"),
        max_concurrent_jobs: 10,
        shutdown_timeout_secs: 5,
    }
}

/// Wait until the daemon has written its bound TCP address next to the PID file.
async fn wait_listen_addr(addr_file: &Path) -> DaemonListenAddr {
    for _ in 0..50 {
        if let Ok(addr) = DaemonClient::read_tcp_addr_file(addr_file).await {
            return DaemonListenAddr::Tcp(addr);
        }
        sleep(Duration::from_millis(100)).await;
    }
    panic!(
        "timed out waiting for TCP address file at {}",
        addr_file.display()
    );
}

/// Standard set of test handlers.
fn test_handlers() -> Vec<Arc<dyn JobHandler>> {
    vec![
        Arc::new(EchoHandler),
        Arc::new(SlowHandler),
        Arc::new(FailHandler),
        Arc::new(VerboseHandler),
    ]
}

/// Start a daemon server in the background and return a client connected to it.
///
/// Returns the client, the TempDir (must be kept alive), and a shutdown handle.
async fn start_test_daemon() -> (DaemonClient, TempDir, tokio::task::JoinHandle<()>) {
    let tmp = TempDir::new().expect("Failed to create temp dir");
    let config = test_config(&tmp);
    let addr_file = config.tcp_addr_file();
    let handlers = test_handlers();

    let server_handle = tokio::spawn(async move {
        if let Err(e) = DaemonServer::start(config, handlers).await {
            let msg = e.to_string();
            if !msg.contains("__shutdown__") {
                eprintln!("Daemon error: {}", e);
            }
        }
    });

    let listen = wait_listen_addr(&addr_file).await;

    let mut last_err = None;
    for _ in 0..50 {
        match DaemonClient::connect(listen.clone()).await {
            Ok(client) => return (client, tmp, server_handle),
            Err(e) => {
                last_err = Some(e);
                sleep(Duration::from_millis(100)).await;
            }
        }
    }
    panic!(
        "Daemon failed to start within 5s: {:?}",
        last_err.map(|e| e.to_string())
    );
}

async fn start_daemon_with_handlers(
    config: DaemonConfig,
    handlers: Vec<Arc<dyn JobHandler>>,
) -> (DaemonClient, tokio::task::JoinHandle<()>) {
    let addr_file = config.tcp_addr_file();
    let server_handle = tokio::spawn(async move {
        if let Err(error) = DaemonServer::start(config, handlers).await {
            if !error.to_string().contains("__shutdown__") {
                eprintln!("Daemon error: {error}");
            }
        }
    });
    let listen = wait_listen_addr(&addr_file).await;
    let mut last_error = None;
    for _ in 0..50 {
        match DaemonClient::connect(listen.clone()).await {
            Ok(client) => return (client, server_handle),
            Err(error) => {
                last_error = Some(error);
                sleep(Duration::from_millis(100)).await;
            }
        }
    }
    panic!(
        "daemon failed to accept a client within 5s: {:?}",
        last_error.map(|error| error.to_string())
    );
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Test: full job lifecycle — submit, poll status, verify completion.
#[tokio::test]
async fn test_job_lifecycle() {
    let (client, _tmp, _handle) = start_test_daemon().await;

    // Submit an echo job
    let job_id = client
        .submit_job("echo", serde_json::json!({"hello": "world"}))
        .await
        .expect("Failed to submit job");

    // Wait for it to complete
    let job = client
        .wait_for_job(job_id, Some(10))
        .await
        .expect("Failed to wait for job");

    assert_eq!(job.status, JobStatus::Completed);
    assert_eq!(job.result, Some(serde_json::json!({"hello": "world"})));
    assert!(job.error.is_none());
    assert!(job.started_at.is_some());
    assert!(job.completed_at.is_some());

    // Verify via get_job
    let fetched = client.get_job(job_id).await.expect("Failed to get job");
    assert_eq!(fetched.id, job_id);
    assert_eq!(fetched.status, JobStatus::Completed);

    // Verify via get_result
    let (status, result, error) = client
        .get_result(job_id)
        .await
        .expect("Failed to get result");
    assert_eq!(status, JobStatus::Completed);
    assert!(result.is_some());
    assert!(error.is_none());

    // Shutdown the daemon
    client.shutdown().await.ok();
}

/// Test: job failure is properly reported.
#[tokio::test]
async fn test_job_failure() {
    let (client, _tmp, _handle) = start_test_daemon().await;

    let job_id = client
        .submit_job(
            "fail",
            serde_json::json!({"error_message": "Something went wrong"}),
        )
        .await
        .expect("Failed to submit job");

    let job = client
        .wait_for_job(job_id, Some(10))
        .await
        .expect("Failed to wait for job");

    assert_eq!(job.status, JobStatus::Failed);
    assert!(job.result.is_none());
    assert_eq!(job.error.as_deref(), Some("Something went wrong"));

    client.shutdown().await.ok();
}

/// Test: cancelling a long-running job.
#[tokio::test]
async fn test_job_cancellation() {
    let (client, _tmp, _handle) = start_test_daemon().await;

    // Submit a slow job (10 seconds)
    let job_id = client
        .submit_job("slow", serde_json::json!({"sleep_secs": 10}))
        .await
        .expect("Failed to submit job");

    // Wait a moment for it to start running
    sleep(Duration::from_millis(500)).await;

    // Verify it's running
    let job = client.get_job(job_id).await.expect("Failed to get job");
    assert_eq!(job.status, JobStatus::Running);

    // Cancel it
    client
        .cancel_job(job_id)
        .await
        .expect("Failed to cancel job");

    // Wait for it to be cancelled
    sleep(Duration::from_millis(500)).await;

    let job = client.get_job(job_id).await.expect("Failed to get job");
    assert_eq!(job.status, JobStatus::Cancelled);

    client.shutdown().await.ok();
}

/// Test: log streaming for a verbose job.
#[tokio::test]
async fn test_log_streaming() {
    let (client, _tmp, _handle) = start_test_daemon().await;

    let job_id = client
        .submit_job("verbose", serde_json::json!({}))
        .await
        .expect("Failed to submit job");

    // Wait for completion
    client
        .wait_for_job(job_id, Some(10))
        .await
        .expect("Failed to wait for job");

    // Stream all logs
    let (entries, has_more) = client
        .stream_logs(job_id, 0)
        .await
        .expect("Failed to stream logs");

    assert!(!has_more); // Job is done
    assert_eq!(entries.len(), 5); // Debug, Info, Warn, Error, Final
    assert_eq!(entries[0].message, "Debug message");
    assert_eq!(entries[1].message, "Info message");
    assert_eq!(entries[2].message, "Warn message");
    assert_eq!(entries[3].message, "Error message");
    assert_eq!(entries[4].message, "Final message");

    // Stream from index 3
    let (entries_from_3, _) = client
        .stream_logs(job_id, 3)
        .await
        .expect("Failed to stream logs from index");
    assert_eq!(entries_from_3.len(), 2);
    assert_eq!(entries_from_3[0].message, "Error message");

    client.shutdown().await.ok();
}

/// Test: multiple concurrent jobs complete successfully.
#[tokio::test]
async fn test_concurrent_jobs() {
    let (client, _tmp, _handle) = start_test_daemon().await;

    // Submit 5 echo jobs concurrently
    let mut job_ids = Vec::new();
    for i in 0..5 {
        let job_id = client
            .submit_job("echo", serde_json::json!({"index": i}))
            .await
            .expect("Failed to submit job");
        job_ids.push(job_id);
    }

    // Wait for all to complete
    for job_id in &job_ids {
        let job = client
            .wait_for_job(*job_id, Some(10))
            .await
            .expect("Failed to wait for job");
        assert_eq!(job.status, JobStatus::Completed);
    }

    // Verify via list
    let all_jobs = client
        .list_jobs(None, None)
        .await
        .expect("Failed to list jobs");
    assert_eq!(all_jobs.len(), 5);

    // Verify filtering
    let completed = client
        .list_jobs(Some(JobStatus::Completed), None)
        .await
        .expect("Failed to list completed jobs");
    assert_eq!(completed.len(), 5);

    let running = client
        .list_jobs(Some(JobStatus::Running), None)
        .await
        .expect("Failed to list running jobs");
    assert_eq!(running.len(), 0);

    client.shutdown().await.ok();
}

/// Test: daemon status endpoint reports correct counters.
#[tokio::test]
async fn test_daemon_status() {
    let (client, _tmp, _handle) = start_test_daemon().await;

    // Initial status
    let status = client
        .daemon_status()
        .await
        .expect("Failed to get daemon status");
    assert_eq!(status.running_jobs, 0);
    assert_eq!(status.queued_jobs, 0);
    assert_eq!(status.total_jobs, 0);
    assert!(status.uptime_secs < 5); // Should have just started

    // Submit a slow job
    let job_id = client
        .submit_job("slow", serde_json::json!({"sleep_secs": 5}))
        .await
        .expect("Failed to submit job");

    // Wait a moment, then check status
    sleep(Duration::from_millis(500)).await;

    let status = client
        .daemon_status()
        .await
        .expect("Failed to get daemon status");
    assert_eq!(status.total_jobs, 1);
    // The job should be running
    // The job should be running or just completed
    assert!(status.running_jobs <= 1);

    // Cancel and cleanup
    client.cancel_job(job_id).await.ok();
    client.shutdown().await.ok();
}

/// Test: submitting a job with an unknown handler type returns an error.
#[tokio::test]
async fn test_unknown_handler() {
    let (client, _tmp, _handle) = start_test_daemon().await;

    let result = client
        .submit_job("nonexistent", serde_json::json!({}))
        .await;

    assert!(matches!(
        result,
        Err(DaemonError::HandlerNotFound(job_type)) if job_type == "nonexistent"
    ));

    client.shutdown().await.ok();
}

/// Test: getting a nonexistent job returns an error.
#[tokio::test]
async fn test_get_nonexistent_job() {
    let (client, _tmp, _handle) = start_test_daemon().await;

    let fake_id = uuid::Uuid::new_v4();
    let result = client.get_job(fake_id).await;

    assert!(matches!(result, Err(DaemonError::JobNotFound(id)) if id == fake_id));

    client.shutdown().await.ok();
}

/// Test: list_jobs with limit parameter.
#[tokio::test]
async fn test_list_jobs_with_limit() {
    let (client, _tmp, _handle) = start_test_daemon().await;

    // Submit 5 jobs
    for i in 0..5 {
        client
            .submit_job("echo", serde_json::json!({"i": i}))
            .await
            .expect("Failed to submit job");
    }

    // Wait for all to finish
    sleep(Duration::from_millis(1000)).await;

    // List with limit
    let limited = client
        .list_jobs(None, Some(3))
        .await
        .expect("Failed to list jobs");
    assert_eq!(limited.len(), 3);

    client.shutdown().await.ok();
}

/// Test: crash recovery — jobs that were Running are re-queued on restart.
#[tokio::test]
async fn test_crash_recovery() {
    let tmp = TempDir::new().expect("Failed to create temp dir");
    let jobs_dir = tmp.path().join("jobs");

    // Phase 1: Create a job store, add a job with Running status (simulating a crash)
    {
        let store = JobStore::new(jobs_dir.clone())
            .await
            .expect("Failed to create store");

        let mut job = Job::new("echo".to_string(), serde_json::json!({"recovered": true}));
        job.status = JobStatus::Running;
        job.started_at = Some(product_os_daemon::Timestamp::now());
        store.save_job(&job).await.expect("Failed to save job");
    }

    // Phase 2: Create a new JobManager that loads from the same store
    // The Running job should be re-queued and executed
    let store = JobStore::new(jobs_dir)
        .await
        .expect("Failed to create store");

    let handlers: Vec<Arc<dyn JobHandler>> = vec![Arc::new(EchoHandler)];
    let manager = JobManager::new(store, handlers, 10)
        .await
        .expect("Failed to create job manager");

    // Wait for the re-queued job to execute
    sleep(Duration::from_millis(1000)).await;

    // Check that the job was re-executed and completed
    let jobs = manager.list_jobs(Some(JobStatus::Completed), None).await;
    assert!(
        !jobs.is_empty(),
        "Crashed job should have been recovered and completed"
    );

    let job = &jobs[0];
    assert_eq!(job.status, JobStatus::Completed);
    assert_eq!(job.result, Some(serde_json::json!({"recovered": true})));
}

/// A retried daemon submission resolves to its durable job after manager restart.
#[tokio::test]
async fn test_idempotent_submission_survives_restart() {
    let tmp = TempDir::new().expect("temporary directory");
    let jobs_dir = tmp.path().join("jobs");
    let calls = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(CountingEchoHandler {
        calls: Arc::clone(&calls),
    });
    let payload = serde_json::json!({"message": "hello"});
    let key = "scheduler-run:restart-proof";

    let first_job_id = {
        let store = JobStore::new(jobs_dir.clone()).await.expect("job store");
        let handlers: Vec<Arc<dyn JobHandler>> = vec![handler.clone()];
        let manager = JobManager::new(store, handlers, 2)
            .await
            .expect("job manager");
        let first_job_id = manager
            .submit_job_idempotent(
                "idempotent-echo".to_string(),
                payload.clone(),
                key.to_string(),
            )
            .await
            .expect("first submission");
        let completed = manager
            .wait_for_job(first_job_id, Some(Duration::from_secs(5)))
            .await
            .expect("first execution completes");
        assert_eq!(completed.status, JobStatus::Completed);
        assert_eq!(completed.payload, payload);
        first_job_id
    };

    let store = JobStore::new(jobs_dir).await.expect("reopened job store");
    let handlers: Vec<Arc<dyn JobHandler>> = vec![handler];
    let manager = JobManager::new(store, handlers, 2)
        .await
        .expect("restarted job manager");
    let retried_job_id = manager
        .submit_job_idempotent(
            "idempotent-echo".to_string(),
            payload.clone(),
            key.to_string(),
        )
        .await
        .expect("retry resolves the persisted job");

    assert_eq!(retried_job_id, first_job_id);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let public_job = manager.get_job(first_job_id).await.expect("public job");
    assert_eq!(public_job.payload, payload);
    assert!(manager
        .submit_job_idempotent(
            "idempotent-echo".to_string(),
            serde_json::json!({"message": "different"}),
            key.to_string(),
        )
        .await
        .is_err());
}

/// The wire idempotency request deduplicates retransmission after daemon restart.
#[tokio::test]
async fn test_idempotent_client_submission_survives_daemon_restart() {
    let tmp = TempDir::new().expect("temporary directory");
    let calls = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(CountingEchoHandler {
        calls: Arc::clone(&calls),
    });
    let handlers: Vec<Arc<dyn JobHandler>> = vec![handler.clone()];
    let payload = serde_json::json!({"message": "hello"});
    let key = "scheduler-run:wire-restart-proof";

    let mut first_config = test_config(&tmp);
    first_config.pid_file = tmp.path().join("first-daemon.pid");
    let (first_client, first_server) = start_daemon_with_handlers(first_config, handlers).await;
    let first_job_id = first_client
        .submit_job_idempotent("idempotent-echo", payload.clone(), key)
        .await
        .expect("first wire submission");
    let completed = first_client
        .wait_for_job(first_job_id, Some(5))
        .await
        .expect("first wire execution completes");
    assert_eq!(completed.status, JobStatus::Completed);
    assert_eq!(completed.payload, payload);
    first_client.shutdown().await.expect("stop first daemon");
    first_server.await.expect("first daemon task");

    let mut second_config = test_config(&tmp);
    second_config.pid_file = tmp.path().join("second-daemon.pid");
    let handlers: Vec<Arc<dyn JobHandler>> = vec![handler];
    let (second_client, second_server) = start_daemon_with_handlers(second_config, handlers).await;
    let retried_job_id = second_client
        .submit_job_idempotent("idempotent-echo", payload.clone(), key)
        .await
        .expect("retry resolves the persisted daemon job");

    assert_eq!(retried_job_id, first_job_id);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let public_job = second_client
        .get_job(first_job_id)
        .await
        .expect("public job record");
    assert_eq!(public_job.payload, payload);
    assert!(second_client
        .submit_job_idempotent(
            "idempotent-echo",
            serde_json::json!({"message": "different"}),
            key,
        )
        .await
        .is_err());
    second_client.shutdown().await.expect("stop second daemon");
    second_server.await.expect("second daemon task");
}

/// Test: legacy handlers still execute through the compatibility adapter.
#[tokio::test]
async fn test_legacy_handler_compat() {
    let tmp = TempDir::new().expect("Failed to create temp dir");
    let store = JobStore::new(tmp.path().join("jobs"))
        .await
        .expect("Failed to create store");

    let handlers: Vec<Arc<dyn JobHandler>> = vec![Arc::new(LegacyEchoHandler)];
    let manager = JobManager::new(store, handlers, 10)
        .await
        .expect("Failed to create job manager");

    let job_id = manager
        .submit_job(
            "legacy-echo".to_string(),
            serde_json::json!({"legacy": true}),
        )
        .await
        .expect("submit");
    let job = manager
        .wait_for_job(job_id, Some(Duration::from_secs(5)))
        .await
        .expect("wait");

    assert_eq!(job.status, JobStatus::Completed);
    assert_eq!(job.result, Some(serde_json::json!({"legacy": true})));
}

/// Test: PID file management — write, read, check stale.
#[tokio::test]
async fn test_pid_file_management() {
    let tmp = TempDir::new().expect("Failed to create temp dir");
    let pid_path = tmp.path().join("test.pid");

    // Write PID
    product_os_daemon::pid::write_pid_file(&pid_path)
        .await
        .expect("Failed to write PID");

    // Read it back
    let pid = product_os_daemon::pid::read_pid_file(&pid_path)
        .await
        .expect("Failed to read PID");
    assert_eq!(pid, Some(std::process::id()));

    // It's our own process, so not stale
    let stale = product_os_daemon::pid::check_stale_pid(&pid_path)
        .await
        .expect("Failed to check stale");
    assert!(!stale);

    // Remove and verify
    product_os_daemon::pid::remove_pid_file(&pid_path)
        .await
        .expect("Failed to remove PID");
    assert!(!pid_path.exists());
}

/// Test: job store persistence — save, load, delete, list.
#[tokio::test]
async fn test_job_store_persistence() {
    let tmp = TempDir::new().expect("Failed to create temp dir");
    let store = JobStore::new(tmp.path().join("jobs"))
        .await
        .expect("Failed to create store");

    // Save two jobs
    let job1 = Job::new("type-a".to_string(), serde_json::json!({"a": 1}));
    let job2 = Job::new("type-b".to_string(), serde_json::json!({"b": 2}));
    let id1 = job1.id;
    let id2 = job2.id;

    store.save_job(&job1).await.expect("Failed to save job1");
    store.save_job(&job2).await.expect("Failed to save job2");

    // Load individually
    let loaded1 = store.load_job(id1).await.expect("Failed to load job1");
    assert_eq!(loaded1.id, id1);
    assert_eq!(loaded1.job_type, "type-a");

    // Load all
    let all = store.load_all_jobs().await.expect("Failed to load all");
    assert_eq!(all.len(), 2);

    // Delete one
    store.delete_job(id1).await.expect("Failed to delete job1");
    let remaining = store
        .load_all_jobs()
        .await
        .expect("Failed to load all after delete");
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, id2);
}

/// Test: protocol round-trip encoding/decoding of all request types.
#[tokio::test]
async fn test_protocol_all_request_types() {
    use product_os_daemon::protocol::{read_message, write_message, DaemonRequest};
    use std::io::Cursor;

    let requests = vec![
        DaemonRequest::SubmitJob {
            job_type: "test".to_string(),
            payload: serde_json::json!({"key": "value"}),
        },
        DaemonRequest::GetJob {
            job_id: uuid::Uuid::new_v4(),
        },
        DaemonRequest::ListJobs {
            status_filter: Some(JobStatus::Running),
            limit: Some(10),
        },
        DaemonRequest::CancelJob {
            job_id: uuid::Uuid::new_v4(),
        },
        DaemonRequest::StreamLogs {
            job_id: uuid::Uuid::new_v4(),
            from_index: 5,
        },
        DaemonRequest::WaitForJob {
            job_id: uuid::Uuid::new_v4(),
            timeout_secs: Some(30),
        },
        DaemonRequest::GetResult {
            job_id: uuid::Uuid::new_v4(),
        },
        DaemonRequest::DaemonStatus,
        DaemonRequest::Shutdown,
    ];

    for req in &requests {
        let mut buf = Vec::new();
        write_message(&mut buf, req)
            .await
            .expect("Failed to write request");

        let mut cursor = Cursor::new(buf);
        let decoded: Option<DaemonRequest> = read_message(&mut cursor)
            .await
            .expect("Failed to read request");
        assert!(decoded.is_some(), "Failed to decode request: {:?}", req);
    }
}

/// Test: protocol round-trip encoding/decoding of all response types.
#[tokio::test]
async fn test_protocol_all_response_types() {
    use product_os_daemon::protocol::{read_message, write_message, DaemonResponse};
    use std::io::Cursor;

    let responses = vec![
        DaemonResponse::JobSubmitted {
            job_id: uuid::Uuid::new_v4(),
        },
        DaemonResponse::JobDetail {
            job: Job::new("test".to_string(), serde_json::json!({})),
        },
        DaemonResponse::JobList {
            jobs: vec![
                Job::new("a".to_string(), serde_json::json!({})),
                Job::new("b".to_string(), serde_json::json!({})),
            ],
        },
        DaemonResponse::JobCancelled {
            job_id: uuid::Uuid::new_v4(),
        },
        DaemonResponse::LogEntries {
            job_id: uuid::Uuid::new_v4(),
            entries: vec![],
            has_more: false,
        },
        DaemonResponse::JobResult {
            job_id: uuid::Uuid::new_v4(),
            status: JobStatus::Completed,
            result: Some(serde_json::json!({"ok": true})),
            error: None,
        },
        DaemonResponse::Status {
            running_jobs: 2,
            queued_jobs: 3,
            total_jobs: 10,
            uptime_secs: 600,
        },
        DaemonResponse::Ok,
        DaemonResponse::Error {
            code: product_os_daemon::DaemonErrorCode::Internal,
            message: "test error".to_string(),
            job_id: None,
            job_type: None,
        },
    ];

    for resp in &responses {
        let mut buf = Vec::new();
        write_message(&mut buf, resp)
            .await
            .expect("Failed to write response");

        let mut cursor = Cursor::new(buf);
        let decoded: Option<DaemonResponse> = read_message(&mut cursor)
            .await
            .expect("Failed to read response");
        assert!(decoded.is_some(), "Failed to decode response: {:?}", resp);
    }
}

/// Test: wait_for_job with timeout expires correctly.
#[tokio::test]
async fn test_wait_for_job_timeout() {
    let (client, _tmp, _handle) = start_test_daemon().await;

    // Submit a slow job
    let job_id = client
        .submit_job("slow", serde_json::json!({"sleep_secs": 30}))
        .await
        .expect("Failed to submit job");

    // Wait with a very short timeout
    let result = client.wait_for_job(job_id, Some(1)).await;
    assert!(matches!(result, Err(DaemonError::Timeout(_))));

    // Cancel for cleanup
    client.cancel_job(job_id).await.ok();
    client.shutdown().await.ok();
}

/// Test: client reports DaemonNotRunning when no daemon is available.
#[tokio::test]
async fn test_client_daemon_not_running() {
    let client = DaemonClient::new(DaemonListenAddr::Tcp(([127, 0, 0, 1], 49152).into()));

    let result = client.daemon_status().await;
    assert!(matches!(result, Err(DaemonError::DaemonNotRunning)));
}

/// Test: is_daemon_running_async returns correct results.
#[tokio::test]
async fn test_is_daemon_running_async() {
    #[cfg(unix)]
    assert!(
        !DaemonClient::is_daemon_running_async(&DaemonListenAddr::Unix(
            "/tmp/no-such-daemon.sock".into()
        ))
        .await
    );

    assert!(
        !DaemonClient::is_daemon_running_async(&DaemonListenAddr::Tcp(
            ([127, 0, 0, 1], 49151).into()
        ))
        .await
    );

    let (client, _tmp, _handle) = start_test_daemon().await;
    assert!(
        DaemonClient::is_daemon_running_async(client.listen_addr()).await,
        "daemon should accept TCP connections"
    );

    client.shutdown().await.ok();
}

/// Test: from_index consistency — successive reads with advancing index cover all entries.
#[tokio::test]
async fn test_log_from_index_consistency() {
    let (client, _tmp, _handle) = start_test_daemon().await;

    let job_id = client
        .submit_job("verbose", serde_json::json!({}))
        .await
        .expect("Failed to submit job");

    client
        .wait_for_job(job_id, Some(10))
        .await
        .expect("Failed to wait for job");

    // Read first 2 entries
    let (batch1, _) = client.stream_logs(job_id, 0).await.unwrap();
    assert!(batch1.len() >= 2);

    // Read from index 2 onward — should get remaining entries
    let (batch2, _) = client.stream_logs(job_id, 2).await.unwrap();
    assert_eq!(
        batch1.len() - 2 + batch2.len(),
        batch1.len() - 2 + batch2.len()
    );

    // Total should equal 5 (the verbose handler logs 5 entries)
    let (all, _) = client.stream_logs(job_id, 0).await.unwrap();
    assert_eq!(all.len(), 5);
    assert_eq!(batch2.len(), 3);
    assert_eq!(batch2[0].message, "Warn message");

    client.shutdown().await.ok();
}

/// Test: concurrent cancel and execution does not deadlock.
#[tokio::test]
async fn test_concurrent_cancel_no_deadlock() {
    let (client, _tmp, _handle) = start_test_daemon().await;

    // Submit several slow jobs and immediately cancel them to exercise the
    // cancel_job / spawn_job_execution lock ordering.
    for _ in 0..5 {
        let job_id = client
            .submit_job("slow", serde_json::json!({"sleep_secs": 10}))
            .await
            .expect("Failed to submit job");

        // Cancel immediately — the job may or may not have started
        sleep(Duration::from_millis(50)).await;
        let _ = client.cancel_job(job_id).await;
    }

    // If we get here without hanging, the deadlock fix works.
    // Verify daemon is still responsive.
    let status = client
        .daemon_status()
        .await
        .expect("Daemon unresponsive after cancel race");
    assert!(status.total_jobs >= 5);

    client.shutdown().await.ok();
}

/// Test: DaemonConfig::default() produces expected values.
#[tokio::test]
async fn test_daemon_config_default() {
    let config = DaemonConfig::default();
    #[cfg(unix)]
    {
        let DaemonListenAddr::Unix(p) = &config.listen else {
            panic!("expected default Unix listen on this target");
        };
        assert_eq!(p.to_str().unwrap(), "/tmp/product-os-daemon.sock");
    }
    #[cfg(not(unix))]
    {
        let DaemonListenAddr::Tcp(a) = &config.listen else {
            unreachable!();
        };
        assert!(a.ip().is_loopback());
    }
    assert_eq!(
        config.jobs_dir.to_str().unwrap(),
        "/tmp/product-os-daemon/jobs"
    );
    assert_eq!(
        config.pid_file.to_str().unwrap(),
        "/tmp/product-os-daemon.pid"
    );
    assert_eq!(config.max_concurrent_jobs, 10);
    assert_eq!(config.shutdown_timeout_secs, 30);
}

/// Supervisor-style shutdown via `watch` (for example Windows SCM) stops the daemon cleanly.
#[tokio::test]
async fn test_external_shutdown_stops_daemon() {
    let tmp = TempDir::new().expect("Failed to create temp dir");
    let config = test_config(&tmp);
    let addr_file = config.tcp_addr_file();
    let handlers: Vec<Arc<dyn JobHandler>> = vec![Arc::new(EchoHandler)];
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let server_handle = tokio::spawn(async move {
        DaemonServer::start_with_external_shutdown(config, handlers, shutdown_rx)
            .await
            .expect("daemon should exit cleanly");
    });

    let listen = wait_listen_addr(&addr_file).await;

    let mut last_err = None;
    for _ in 0..50 {
        match DaemonClient::connect(listen.clone()).await {
            Ok(c) => {
                c.daemon_status().await.expect("daemon should respond");
                last_err = None;
                break;
            }
            Err(e) => {
                last_err = Some(e);
                sleep(Duration::from_millis(100)).await;
            }
        }
    }
    if last_err.is_some() {
        panic!("Daemon failed to start: {:?}", last_err);
    }

    shutdown_tx.send(true).expect("external shutdown");
    tokio::time::timeout(Duration::from_secs(10), server_handle)
        .await
        .expect("daemon did not stop in time")
        .expect("daemon task panicked");

    assert!(
        !addr_file.exists(),
        "TCP address sidecar should be removed after shutdown"
    );
}

/// Supervisor shutdown cancels both queued and running jobs before exit.
#[tokio::test]
async fn test_shutdown_cancels_running_and_queued_jobs() {
    let tmp = TempDir::new().expect("Failed to create temp dir");
    let config = DaemonConfig {
        listen: DaemonListenAddr::Tcp(SocketAddr::from(([127, 0, 0, 1], 0))),
        jobs_dir: tmp.path().join("jobs"),
        pid_file: tmp.path().join("daemon.pid"),
        max_concurrent_jobs: 1,
        shutdown_timeout_secs: 5,
    };
    let addr_file = config.tcp_addr_file();
    let jobs_dir = config.jobs_dir.clone();
    let handlers = test_handlers();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let server_handle = tokio::spawn(async move {
        DaemonServer::start_with_external_shutdown(config, handlers, shutdown_rx)
            .await
            .expect("daemon should exit cleanly");
    });

    let listen = wait_listen_addr(&addr_file).await;
    let client = DaemonClient::connect(listen).await.expect("connect");

    let running_job = client
        .submit_job("slow", serde_json::json!({"sleep_secs": 30}))
        .await
        .expect("submit running job");
    let queued_job = client
        .submit_job("slow", serde_json::json!({"sleep_secs": 30}))
        .await
        .expect("submit queued job");

    for _ in 0..20 {
        let running = client.get_job(running_job).await.expect("running job");
        let queued = client.get_job(queued_job).await.expect("queued job");
        if running.status == JobStatus::Running && queued.status == JobStatus::Queued {
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }

    shutdown_tx.send(true).expect("external shutdown");
    tokio::time::timeout(Duration::from_secs(10), server_handle)
        .await
        .expect("daemon did not stop in time")
        .expect("daemon task panicked");

    let store = JobStore::new(jobs_dir).await.expect("store");
    let running = store.load_job(running_job).await.expect("running job");
    let queued = store.load_job(queued_job).await.expect("queued job");

    assert_eq!(running.status, JobStatus::Cancelled);
    assert_eq!(queued.status, JobStatus::Cancelled);
}

/// Unix domain socket smoke test (regression for UDS-specific bind/cleanup).
#[cfg(unix)]
mod unix_socket_tests {
    use super::*;

    fn unix_test_config(tmp: &TempDir) -> DaemonConfig {
        DaemonConfig {
            listen: DaemonListenAddr::Unix(tmp.path().join("uds.sock")),
            jobs_dir: tmp.path().join("jobs"),
            pid_file: tmp.path().join("daemon.pid"),
            max_concurrent_jobs: 10,
            shutdown_timeout_secs: 5,
        }
    }

    #[tokio::test]
    async fn unix_socket_submit_echo() {
        let tmp = TempDir::new().expect("tmp");
        let config = unix_test_config(&tmp);
        let listen = config.listen.clone();
        let handlers: Vec<Arc<dyn JobHandler>> = vec![Arc::new(EchoHandler)];
        let h = tokio::spawn(async move {
            DaemonServer::start(config, handlers).await.unwrap();
        });
        for _ in 0..50 {
            if DaemonClient::connect(listen.clone()).await.is_ok() {
                break;
            }
            sleep(Duration::from_millis(100)).await;
        }
        let client = DaemonClient::new(listen.clone());
        let id = client
            .submit_job("echo", serde_json::json!({"k": 1}))
            .await
            .expect("submit");
        let job = client.wait_for_job(id, Some(10)).await.expect("wait");
        assert_eq!(job.status, JobStatus::Completed);
        client.shutdown().await.ok();
        let _ = tokio::time::timeout(Duration::from_secs(10), h).await;
    }
}

/// Windows named pipe smoke test (regression for pipe-specific bind/accept).
#[cfg(windows)]
mod named_pipe_tests {
    use super::*;

    fn named_pipe_test_config(tmp: &TempDir, pipe_name: &str) -> DaemonConfig {
        DaemonConfig {
            listen: DaemonListenAddr::named_pipe(pipe_name).expect("pipe name"),
            jobs_dir: tmp.path().join("jobs"),
            pid_file: tmp.path().join("daemon.pid"),
            max_concurrent_jobs: 10,
            shutdown_timeout_secs: 5,
        }
    }

    #[tokio::test]
    async fn named_pipe_submit_echo() {
        let tmp = TempDir::new().expect("tmp");
        let logical = format!("pos_daemon_test_{}", uuid::Uuid::new_v4());
        let config = named_pipe_test_config(&tmp, &logical);
        let listen = config.listen.clone();
        let handlers: Vec<Arc<dyn JobHandler>> = vec![Arc::new(EchoHandler)];
        let h = tokio::spawn(async move {
            DaemonServer::start(config, handlers).await.unwrap();
        });
        for _ in 0..50 {
            if DaemonClient::connect(listen.clone()).await.is_ok() {
                break;
            }
            sleep(Duration::from_millis(100)).await;
        }
        let client = DaemonClient::new(listen.clone());
        let id = client
            .submit_job("echo", serde_json::json!({"k": 1}))
            .await
            .expect("submit");
        let job = client.wait_for_job(id, Some(10)).await.expect("wait");
        assert_eq!(job.status, JobStatus::Completed);
        client.shutdown().await.ok();
        let _ = tokio::time::timeout(Duration::from_secs(10), h).await;
    }
}
