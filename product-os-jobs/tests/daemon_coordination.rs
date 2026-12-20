#![cfg(all(feature = "daemon", feature = "relational-sqlite-tests", unix))]

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration as Timeout, Instant};

use chrono::{Duration, Utc};
use product_os_daemon::{
    DaemonConfig, DaemonListenAddr, DaemonServer, JobContext, JobHandler, JobLogger,
};
use product_os_jobs::coordination::{
    CoordinatedScheduler, CoordinatedSchedulerStore, IdempotentDispatcher,
};
use product_os_jobs::{
    DaemonIdempotentDispatcher, JobSpec, RelationalSchedulerStore, ScheduledRunStatus,
    SchedulerStore, SystemClock,
};
use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore};

struct CountingHandler(Arc<AtomicUsize>);

impl JobHandler for CountingHandler {
    fn handle<'a>(
        &'a self,
        context: &'a JobContext,
        _: &'a dyn JobLogger,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, String>> + Send + 'a>> {
        Box::pin(async move {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(context.payload().clone())
        })
    }

    fn supported_job_types(&self) -> Vec<String> {
        vec!["echo".into()]
    }
}

fn start_daemon(
    root: &std::path::Path,
    calls: Arc<AtomicUsize>,
) -> (
    DaemonListenAddr,
    tokio::sync::watch::Sender<bool>,
    std::thread::JoinHandle<()>,
) {
    let socket = root.join("daemon.sock");
    let listen = DaemonListenAddr::Unix(socket.clone());
    let config = DaemonConfig {
        listen: listen.clone(),
        jobs_dir: root.join("jobs"),
        pid_file: root.join("daemon.pid"),
        max_concurrent_jobs: 2,
        shutdown_timeout_secs: 5,
    };
    let (shutdown, rx) = tokio::sync::watch::channel(false);
    let thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime
            .block_on(DaemonServer::start_with_external_shutdown(
                config,
                vec![Arc::new(CountingHandler(calls))],
                rx,
            ))
            .unwrap();
    });
    let deadline = Instant::now() + Timeout::from_secs(10);
    while !socket.exists() {
        assert!(
            Instant::now() < deadline && !thread.is_finished(),
            "daemon failed to start"
        );
        std::thread::sleep(Timeout::from_millis(10));
    }
    (listen, shutdown, thread)
}

#[test]
#[ignore = "requires permission to bind a local Unix socket"]
fn daemon_redelivery_and_restart_complete_with_current_claim() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let (listen, shutdown, server) = start_daemon(root.path(), calls.clone());
    let database = root.path().join("scheduler.db");
    std::fs::File::create(&database).unwrap();
    let config = RelationalStore {
        enabled: true,
        kind: RelationalKind::Sqlite,
        host: String::new(),
        port: 0,
        secure: false,
        db_name: database.to_string_lossy().into_owned(),
        username: None,
        password: None,
        pool_size: 1,
        default_limit: 100,
        default_offset: 0,
        prefix: None,
        connection_url: None,
    };
    let store =
        RelationalSchedulerStore::new(ProductOSRelationalStore::try_new(&config).unwrap()).unwrap();
    let dispatcher =
        DaemonIdempotentDispatcher::new(listen.clone(), Timeout::from_secs(5)).unwrap();
    let scheduler = CoordinatedScheduler::new(SystemClock, store.clone(), dispatcher, "scheduler");
    let run = scheduler
        .submit(
            JobSpec::new("echo", serde_json::json!({"message": "hello"})),
            10,
        )
        .unwrap();
    assert!(store
        .prepare_dispatch(run.id, Utc::now(), "scheduler", Duration::milliseconds(100))
        .unwrap());
    let intent = store.take_dispatch(Duration::seconds(30)).unwrap().unwrap();
    let execution = scheduler.dispatcher.deliver(&intent).unwrap();
    assert_eq!(scheduler.dispatcher.deliver(&intent).unwrap(), execution);
    let deadline = Instant::now() + Timeout::from_secs(5);
    while calls.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "handler did not execute");
        std::thread::sleep(Timeout::from_millis(10));
    }
    shutdown.send(true).unwrap();
    server.join().unwrap();

    let (_, shutdown, server) = start_daemon(root.path(), calls.clone());
    std::thread::sleep(Timeout::from_millis(150));
    assert_eq!(scheduler.recover(10).unwrap(), 1);
    assert!(store
        .prepare_dispatch(run.id, Utc::now(), "scheduler", Duration::minutes(1))
        .unwrap());
    let replacement = store.take_dispatch(Duration::seconds(30)).unwrap().unwrap();
    assert!(replacement.claim.generation > intent.claim.generation);
    assert_eq!(
        scheduler.dispatcher.deliver(&replacement).unwrap(),
        execution
    );
    assert!(!store.acknowledge_dispatch(&intent, execution).unwrap());
    assert!(store.acknowledge_dispatch(&replacement, execution).unwrap());
    let deadline = Instant::now() + Timeout::from_secs(5);
    loop {
        let report = scheduler
            .poll_daemon_completions(10, Duration::minutes(1))
            .unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        if report.completed == 1 {
            break;
        }
        assert!(Instant::now() < deadline, "completion was not recorded");
        std::thread::sleep(Timeout::from_millis(10));
    }
    assert_eq!(
        store.load_run(run.id).unwrap().unwrap().status,
        ScheduledRunStatus::Completed
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    shutdown.send(true).unwrap();
    server.join().unwrap();
}
