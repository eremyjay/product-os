//! Observe ownership of connection tasks without implying a graceful drain.
extern crate std as real_std;
#[allow(unused_imports)]
use self::real_std::{
    borrow::ToOwned,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use core::future::Future;
use product_os_log_trace::{Event, EventDescriptor, EventField, Explanation, FieldValue, LogTrace};
use real_std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use crate::server_core::{events, ConnectionId};

/// Opt-in shutdown control for a Tokio listener.
///
/// Requesting shutdown stops accepting connections and asks active HTTP
/// connections to drain. After the grace period remaining connection tasks
/// are aborted and joined. Transferred TCP transports are closed at the
/// deadline. Application-owned upgrade callbacks must cooperate with closure.
#[derive(Clone)]
pub struct ServerShutdown {
    signal: tokio::sync::watch::Sender<bool>,
    grace_period: Duration,
}

impl ServerShutdown {
    /// Create a shutdown control with a maximum graceful wait.
    pub fn new(grace_period: Duration) -> Self {
        let (signal, _) = tokio::sync::watch::channel(false);
        Self {
            signal,
            grace_period,
        }
    }

    /// Request shutdown. Repeated requests have no additional effect.
    pub fn request(&self) {
        self.signal.send_replace(true);
    }

    /// Whether shutdown has been requested.
    pub fn is_requested(&self) -> bool {
        *self.signal.borrow()
    }

    /// The maximum time allowed for a graceful drain.
    pub fn grace_period(&self) -> Duration {
        self.grace_period
    }
}

/// Own Pathway service WebSocket tasks after Hyper transfers the connection.
#[cfg(all(feature = "framework-flow", feature = "ws"))]
#[derive(Clone, Default)]
pub struct UpgradeTasks(Arc<Mutex<tokio::task::JoinSet<()>>>);

#[cfg(all(feature = "framework-flow", feature = "ws"))]
impl UpgradeTasks {
    pub fn spawn(&self, future: impl Future<Output = ()> + Send + 'static) {
        let mut tasks = self.0.lock().unwrap_or_else(|e| e.into_inner());
        while tasks.try_join_next().is_some() {}
        tasks.spawn(future);
    }

    pub async fn drain(&self, shutdown: Option<&ServerShutdown>, trace: &LogTrace) {
        let mut tasks = core::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()));
        let grace = shutdown.map_or(Duration::from_secs(30), |s| s.grace_period);
        if tokio::time::timeout(grace, async { while tasks.join_next().await.is_some() {} })
            .await
            .is_err()
        {
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
            events::emit_operation_failed(trace, "server", "websocket_drain", "deadline_exceeded");
        }
    }
}

#[derive(Clone, Copy)]
struct ActivityState {
    active: usize,
    last_change: tokio::time::Instant,
}

#[derive(Clone)]
pub struct ConnectionActivity(tokio::sync::watch::Sender<ActivityState>);

impl ConnectionActivity {
    pub fn new() -> Self {
        let (state, _) = tokio::sync::watch::channel(ActivityState {
            active: 0,
            last_change: tokio::time::Instant::now(),
        });
        Self(state)
    }

    fn begin(&self) -> ActivityGuard {
        self.0.send_modify(|state| {
            state.active += 1;
            state.last_change = tokio::time::Instant::now();
        });
        ActivityGuard(self.clone())
    }

    async fn idle(&self, timeout: Duration) {
        let mut receiver = self.0.subscribe();
        loop {
            let state = *receiver.borrow_and_update();
            if state.active == 0 {
                tokio::select! {
                    _ = tokio::time::sleep_until(state.last_change + timeout) => return,
                    changed = receiver.changed() => if changed.is_err() { return },
                }
            } else if receiver.changed().await.is_err() {
                return;
            }
        }
    }
}

struct ActivityGuard(ConnectionActivity);

impl Drop for ActivityGuard {
    fn drop(&mut self) {
        self.0 .0.send_modify(|state| {
            state.active -= 1;
            state.last_change = tokio::time::Instant::now();
        });
    }
}

pub struct ActivityService<S> {
    inner: S,
    activity: ConnectionActivity,
}

impl<S> ActivityService<S> {
    pub fn new(inner: S, activity: ConnectionActivity) -> Self {
        Self { inner, activity }
    }
}

pub struct ActivityBody<B> {
    body: core::pin::Pin<real_std::boxed::Box<B>>,
    guard: Option<ActivityGuard>,
}

impl<B: hyper::body::Body> hyper::body::Body for ActivityBody<B> {
    type Data = B::Data;
    type Error = B::Error;

    fn poll_frame(
        mut self: core::pin::Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        let result = self.body.as_mut().poll_frame(cx);
        if matches!(result, core::task::Poll::Ready(None | Some(Err(_))))
            || self.body.is_end_stream()
        {
            self.guard.take();
        }
        result
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }
    fn size_hint(&self) -> hyper::body::SizeHint {
        self.body.size_hint()
    }
}

impl<S, B> hyper::service::Service<hyper::Request<hyper::body::Incoming>> for ActivityService<S>
where
    S: hyper::service::Service<
        hyper::Request<hyper::body::Incoming>,
        Response = hyper::Response<B>,
    >,
    S::Future: Send + 'static,
    S::Error: 'static,
    B: hyper::body::Body + 'static,
{
    type Response = hyper::Response<ActivityBody<B>>;
    type Error = S::Error;
    type Future = core::pin::Pin<
        real_std::boxed::Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>,
    >;

    fn call(&self, request: hyper::Request<hyper::body::Incoming>) -> Self::Future {
        let guard = self.activity.begin();
        let response = self.inner.call(request);
        real_std::boxed::Box::pin(async move {
            response.await.map(|response| {
                response.map(|body| {
                    let guard = if body.is_end_stream() {
                        None
                    } else {
                        Some(guard)
                    };
                    ActivityBody {
                        body: real_std::boxed::Box::pin(body),
                        guard,
                    }
                })
            })
        })
    }
}

pub async fn wait_for_shutdown(shutdown: Option<&ServerShutdown>) {
    let Some(shutdown) = shutdown else {
        return core::future::pending().await;
    };
    let mut receiver = shutdown.signal.subscribe();
    while !*receiver.borrow_and_update() {
        if receiver.changed().await.is_err() {
            return;
        }
    }
}

/// Drive Hyper to completion after requesting a graceful connection shutdown.
pub async fn serve_observed_connection<I, S, E, B>(
    shutdown: Option<ServerShutdown>,
    connection: hyper_util::server::conn::auto::UpgradeableConnection<'_, I, S, E>,
) -> Result<(), real_std::boxed::Box<dyn real_std::error::Error + Send + Sync>>
where
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
    S: hyper::service::Service<
        hyper::Request<hyper::body::Incoming>,
        Response = hyper::Response<B>,
    >,
    S::Future: 'static,
    S::Error: Into<real_std::boxed::Box<dyn real_std::error::Error + Send + Sync>>,
    B: hyper::body::Body + 'static,
    B::Error: Into<real_std::boxed::Box<dyn real_std::error::Error + Send + Sync>>,
    E: hyper_util::server::conn::auto::HttpServerConnExec<S::Future, B>,
{
    let mut connection = core::pin::pin!(connection);
    tokio::select! {
        biased;
        result = &mut connection => result,
        _ = wait_for_shutdown(shutdown.as_ref()) => {
            connection.as_mut().graceful_shutdown();
            connection.await
        }
    }
}

/// Drain an idle TCP connection without imposing a duration limit on active streams.
pub async fn serve_with_idle<I, S, E, B>(
    shutdown: Option<ServerShutdown>,
    connection: hyper_util::server::conn::auto::UpgradeableConnection<'_, I, S, E>,
    activity: ConnectionActivity,
    idle_timeout: Option<Duration>,
) -> Result<(), real_std::boxed::Box<dyn real_std::error::Error + Send + Sync>>
where
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
    S: hyper::service::Service<
        hyper::Request<hyper::body::Incoming>,
        Response = hyper::Response<B>,
    >,
    S::Future: 'static,
    S::Error: Into<real_std::boxed::Box<dyn real_std::error::Error + Send + Sync>>,
    B: hyper::body::Body + 'static,
    B::Error: Into<real_std::boxed::Box<dyn real_std::error::Error + Send + Sync>>,
    E: hyper_util::server::conn::auto::HttpServerConnExec<S::Future, B>,
{
    let Some(timeout) = idle_timeout else {
        return serve_observed_connection(shutdown, connection).await;
    };
    let local = ServerShutdown::new(timeout);
    let serving = serve_observed_connection(Some(local.clone()), connection);
    let mut serving = core::pin::pin!(serving);
    tokio::select! {
        biased;
        result = &mut serving => result,
        _ = wait_for_shutdown(shutdown.as_ref()) => {
            local.request();
            serving.await
        }
        _ = activity.idle(timeout) => {
            local.request();
            serving.await
        }
    }
}

struct ListenerState {
    trace: LogTrace,
    transport: &'static str,
    active: AtomicU64,
}

impl ListenerState {
    fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        id: Option<ConnectionId>,
        stage: &'static str,
        reason: &'static str,
        outcome: &'static str,
        detail: &'static str,
        started: Instant,
    ) {
        let mut fields = real_std::vec![
            EventField::new("transport", FieldValue::Code(self.transport)),
            EventField::new("stage", FieldValue::Code(stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(Explanation::from_reviewed(detail).unwrap())
            ),
            EventField::new(
                "active_count",
                FieldValue::Count(self.active.load(Ordering::Relaxed))
            ),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64)
            ),
        ];
        if let Some(id) = id {
            fields.push(EventField::new(
                "connection_id",
                FieldValue::Identifier(id.identifier()),
            ));
        }
        crate::server_core::unwind_observation::observe_safely(|| {
            let _ = self.trace.emit(&Event::new(descriptor, &fields));
        });
    }
}

pub struct ListenerObservation {
    state: Arc<ListenerState>,
    started: Instant,
    shutdown: Option<ServerShutdown>,
    tasks: Mutex<tokio::task::JoinSet<()>>,
    join_failed: AtomicBool,
    accept_loop_entered: AtomicBool,
    drained: bool,
}

impl ListenerObservation {
    #[cfg(test)]
    pub fn new(trace: LogTrace, transport: &'static str) -> Self {
        Self::with_shutdown(trace, transport, None)
    }

    pub fn with_shutdown(
        trace: LogTrace,
        transport: &'static str,
        shutdown: Option<ServerShutdown>,
    ) -> Self {
        Self {
            state: Arc::new(ListenerState {
                trace,
                transport,
                active: AtomicU64::new(0),
            }),
            started: Instant::now(),
            shutdown,
            tasks: Mutex::new(tokio::task::JoinSet::new()),
            join_failed: AtomicBool::new(false),
            accept_loop_entered: AtomicBool::new(false),
            drained: false,
        }
    }

    pub fn shutdown_handle(&self) -> Option<ServerShutdown> {
        self.shutdown.clone()
    }

    pub async fn accept(
        &self,
        listener: &tokio::net::TcpListener,
    ) -> Option<(tokio::net::TcpStream, real_std::net::SocketAddr)> {
        if self
            .shutdown
            .as_ref()
            .is_some_and(ServerShutdown::is_requested)
        {
            return None;
        }
        if !self.accept_loop_entered.swap(true, Ordering::Relaxed) {
            events::emit_operation_completed(&self.state.trace, "server", "listener_accept_loop");
        }
        tokio::select! {
            biased;
            _ = wait_for_shutdown(self.shutdown.as_ref()) => None,
            connection = crate::server_core::listener_accept::accept_with_backoff(
                listener, &self.state.trace, self.state.transport,
            ) => Some(connection),
        }
    }

    /// Join tracked connection tasks after stopping acceptance.
    pub async fn drain(&mut self) -> Result<(), real_std::io::Error> {
        let Some(shutdown) = self.shutdown.as_ref() else {
            return Ok(());
        };
        // JoinSet aborts remaining tasks if the drain future is dropped.
        let mut tasks = core::mem::take(&mut *self.tasks.lock().unwrap_or_else(|e| e.into_inner()));
        let mut join_failed = self.join_failed.load(Ordering::Relaxed);
        let finished = tokio::time::timeout(shutdown.grace_period, async {
            while let Some(result) = tasks.join_next().await {
                join_failed |= result.is_err();
            }
        })
        .await
        .is_ok();
        if !finished {
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
        }
        self.drained = true;
        if finished && !join_failed {
            events::emit_operation_completed(&self.state.trace, "server", "listener_drain");
        } else {
            events::emit_operation_failed(
                &self.state.trace,
                "server",
                "listener_drain",
                if finished {
                    "task_join_failed"
                } else {
                    "deadline_exceeded"
                },
            );
        }
        if !finished {
            Err(real_std::io::Error::new(
                real_std::io::ErrorKind::TimedOut,
                "listener drain deadline exceeded",
            ))
        } else if join_failed {
            Err(real_std::io::Error::other(
                "a connection task failed to join",
            ))
        } else {
            Ok(())
        }
    }

    /// Count the task before spawning so cancellation before its first poll is visible.
    pub fn spawn(
        &self,
        id: Option<ConnectionId>,
        future: impl Future<Output = ()> + Send + 'static,
    ) -> Option<tokio::task::JoinHandle<()>> {
        self.state.active.fetch_add(1, Ordering::Relaxed);
        let task = ConnectionObservation {
            state: self.state.clone(),
            id,
            started: Instant::now(),
            active: true,
        };
        let future = async move {
            let task = task;
            future.await;
            task.returned();
        };
        if self.shutdown.is_some() {
            let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
            while let Some(result) = tasks.try_join_next() {
                if result.is_err() {
                    self.join_failed.store(true, Ordering::Relaxed);
                }
            }
            tasks.spawn(future);
            return None;
        }
        Some(tokio::spawn(future))
    }
}

impl Drop for ListenerObservation {
    fn drop(&mut self) {
        if self.drained {
            return;
        }
        self.tasks
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .abort_all();
        let panicked = real_std::thread::panicking();
        self.state.emit(
            if panicked { &events::TASK_PANICKED } else { &events::LISTENER_INTERRUPTED },
            None, "listener",
            if panicked { "panic_unwind" } else { "future_dropped" },
            if panicked { "failed" } else { "interrupted" },
            "The listener future ended. The count covers connection tasks still active at this snapshot. Detached tasks and upgraded handlers may continue. A graceful drain is unconfirmed.",
            self.started,
        );
    }
}

struct ConnectionObservation {
    state: Arc<ListenerState>,
    id: Option<ConnectionId>,
    started: Instant,
    active: bool,
}

impl ConnectionObservation {
    fn finish(&mut self, returned: bool) {
        if !self.active {
            return;
        }
        self.active = false;
        self.state.active.fetch_sub(1, Ordering::Relaxed);
        let panicked = real_std::thread::panicking();
        let (descriptor, reason, outcome, detail) = if panicked {
            (&events::TASK_PANICKED, "panic_unwind", "failed",
             "The connection task unwound before returning. Panic details are excluded and peer state is unconfirmed.")
        } else if returned {
            (&events::CONNECTION_TASK_RETURNED, "task_returned", "completed",
             "The connection serving future returned, including possible early error returns. Peer receipt and upgraded handler completion are unconfirmed.")
        } else {
            (&events::CONNECTION_TASK_INTERRUPTED, "task_dropped", "interrupted",
             "The connection task was dropped before returning. Cancellation or runtime shutdown may explain this; peer state is unconfirmed.")
        };
        self.state.emit(
            descriptor,
            self.id,
            "connection_task",
            reason,
            outcome,
            detail,
            self.started,
        );
    }

    fn returned(mut self) {
        self.finish(true);
    }
}

impl Drop for ConnectionObservation {
    fn drop(&mut self) {
        self.finish(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_async_executor::Executor;
    use product_os_log_trace::{EmitError, EventHook};
    use real_std::{boxed::Box, prelude::v1::*, sync::Mutex};

    struct StreamingTestBody(tokio::sync::mpsc::Receiver<hyper::body::Bytes>);

    impl hyper::body::Body for StreamingTestBody {
        type Data = hyper::body::Bytes;
        type Error = core::convert::Infallible;

        fn poll_frame(
            mut self: core::pin::Pin<&mut Self>,
            cx: &mut core::task::Context<'_>,
        ) -> core::task::Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
            self.0
                .poll_recv(cx)
                .map(|frame| frame.map(|data| Ok(hyper::body::Frame::data(data))))
        }
    }

    async fn verify_tcp_drain(http2: bool) {
        tokio::time::timeout(Duration::from_secs(15), async {
            let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let shutdown = ServerShutdown::new(Duration::from_secs(5));
            let signal = shutdown.clone();
            let (body_tx, body_rx) = tokio::sync::mpsc::channel(2);
            body_tx
                .send(hyper::body::Bytes::from_static(b"first"))
                .await
                .unwrap();
            let task = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let body = Mutex::new(Some(body_rx));
                let service = hyper::service::service_fn(move |_| {
                    let receiver = body.lock().unwrap().take().unwrap();
                    async move {
                        Ok::<_, core::convert::Infallible>(hyper::Response::new(StreamingTestBody(
                            receiver,
                        )))
                    }
                });
                let builder = hyper_util::server::conn::auto::Builder::new(
                    product_os_async_executor::TokioExecutor::context_sync().unwrap(),
                );
                serve_observed_connection(
                    Some(signal),
                    builder.serve_connection_with_upgrades(
                        hyper_util::rt::TokioIo::new(stream),
                        service,
                    ),
                )
                .await
                .unwrap();
            });
            let socket = tokio::net::TcpStream::connect(address).await.unwrap();
            let io = hyper_util::rt::TokioIo::new(socket);
            let request = hyper::Request::builder()
                .uri(if http2 {
                    real_std::format!("http://{address}/")
                } else {
                    "/".into()
                })
                .header("host", address.to_string())
                .body(http_body_util::Empty::<hyper::body::Bytes>::new())
                .unwrap();
            let response = if http2 {
                let (mut sender, connection) =
                    hyper::client::conn::http2::handshake(hyper_util::rt::TokioExecutor::new(), io)
                        .await
                        .unwrap();
                tokio::spawn(async move {
                    let _ = connection.await;
                });
                sender.send_request(request).await.unwrap()
            } else {
                let (mut sender, connection) =
                    hyper::client::conn::http1::handshake(io).await.unwrap();
                tokio::spawn(async move {
                    let _ = connection.await;
                });
                sender.send_request(request).await.unwrap()
            };
            assert_eq!(
                response.version(),
                if http2 {
                    hyper::http::Version::HTTP_2
                } else {
                    hyper::http::Version::HTTP_11
                }
            );
            use http_body_util::BodyExt;
            let mut body = response.into_body();
            let mut first = real_std::vec::Vec::new();
            while first.len() < 5 {
                first.extend_from_slice(&body.frame().await.unwrap().unwrap().into_data().unwrap());
            }
            assert_eq!(first, b"first");
            shutdown.request();
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(!task.is_finished());
            body_tx
                .send(hyper::body::Bytes::from_static(b"last"))
                .await
                .unwrap();
            drop(body_tx);
            let mut last = real_std::vec::Vec::new();
            while let Some(frame) = body.frame().await {
                if let Ok(chunk) = frame.unwrap().into_data() {
                    last.extend_from_slice(&chunk);
                }
            }
            assert_eq!(last, b"last");
            task.await.unwrap();
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn http1_gracefully_drains_streaming_response() {
        verify_tcp_drain(false).await;
    }

    #[tokio::test]
    async fn http2_gracefully_drains_streaming_response() {
        verify_tcp_drain(true).await;
    }

    struct Capture(Mutex<real_std::vec::Vec<(real_std::string::String, u64)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            if !event.fields.iter().any(|field| field.key == "active_count") {
                return Ok(());
            }
            let count = event
                .fields
                .iter()
                .find_map(|field| match (field.key, field.value) {
                    ("active_count", FieldValue::Count(count)) => Some(count),
                    _ => None,
                })
                .unwrap();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), count));
            Ok(())
        }
    }

    #[tokio::test]
    async fn tracks_return_panic_and_unpolled_cancellation_after_listener_drop() {
        let capture = Box::leak(Box::new(Capture(Mutex::new(real_std::vec::Vec::new()))));
        let listener = ListenerObservation::new(LogTrace::from_static(capture), "http");
        listener
            .spawn(ConnectionId::next(), async {})
            .unwrap()
            .await
            .unwrap();
        let panic = listener
            .spawn(ConnectionId::next(), async { core::panic!("private") })
            .unwrap();
        assert!(panic.await.unwrap_err().is_panic());
        let pending = listener
            .spawn(ConnectionId::next(), core::future::pending())
            .unwrap();
        drop(listener);
        pending.abort();
        assert!(pending.await.unwrap_err().is_cancelled());
        let records = capture.0.lock().unwrap();
        assert_eq!(
            &*records,
            &[
                ("product_os.server.connection.task_returned".into(), 0),
                ("product_os.server.task.panicked".into(), 0),
                ("product_os.server.listener.interrupted".into(), 1),
                ("product_os.server.connection.task_interrupted".into(), 0),
            ]
        );
    }

    #[tokio::test]
    async fn controlled_listener_joins_or_aborts_owned_tasks() {
        let shutdown = ServerShutdown::new(Duration::from_secs(1));
        let mut listener =
            ListenerObservation::with_shutdown(LogTrace::noop(), "http", Some(shutdown.clone()));
        let signal = shutdown.clone();
        assert!(listener
            .spawn(ConnectionId::next(), async move {
                wait_for_shutdown(Some(&signal)).await;
            })
            .is_none());
        shutdown.request();
        assert!(shutdown.is_requested());
        listener.drain().await.unwrap();
        assert_eq!(listener.state.active.load(Ordering::Relaxed), 0);

        let shutdown = ServerShutdown::new(Duration::from_millis(5));
        let mut listener =
            ListenerObservation::with_shutdown(LogTrace::noop(), "http", Some(shutdown.clone()));
        assert!(listener
            .spawn(ConnectionId::next(), core::future::pending())
            .is_none());
        shutdown.request();
        let error = listener.drain().await.unwrap_err();
        assert_eq!(error.kind(), real_std::io::ErrorKind::TimedOut);
        assert_eq!(listener.state.active.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn controlled_listener_reports_join_failure() {
        let shutdown = ServerShutdown::new(Duration::from_secs(1));
        let mut listener =
            ListenerObservation::with_shutdown(LogTrace::noop(), "http", Some(shutdown.clone()));
        assert!(listener
            .spawn(ConnectionId::next(), async { core::panic!("private") })
            .is_none());
        shutdown.request();
        assert!(listener.drain().await.is_err());
        assert_eq!(listener.state.active.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn controlled_listener_retains_pruned_join_failure() {
        let shutdown = ServerShutdown::new(Duration::from_secs(1));
        let mut listener =
            ListenerObservation::with_shutdown(LogTrace::noop(), "http", Some(shutdown.clone()));
        listener.spawn(ConnectionId::next(), async { core::panic!("private") });
        tokio::task::yield_now().await;
        listener.spawn(ConnectionId::next(), async {});
        shutdown.request();
        assert!(listener.drain().await.is_err());
        assert_eq!(listener.state.active.load(Ordering::Relaxed), 0);
    }
}
