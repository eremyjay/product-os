use product_os_pathway::{
    service_fn, service_fn_with_context, CancellationToken, ExecutionError, MetadataBuilder,
    RequestContext, Service,
};
use std::{
    convert::Infallible,
    future::Future,
    pin::Pin,
    rc::Rc,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};

struct LocalService(Rc<String>);

struct BorrowingFuture<'a> {
    service: &'a LocalService,
    context: &'a RequestContext,
    request: usize,
    yielded: bool,
}

impl Future for BorrowingFuture<'_> {
    type Output = Result<usize, Infallible>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if !self.yielded {
            self.yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        } else {
            Poll::Ready(Ok(self.service.0.len()
                + self.request
                + usize::from(self.context.deadline().is_some())))
        }
    }
}

impl Service<usize> for LocalService {
    type Response = usize;
    type Error = Infallible;
    type Future<'a> = BorrowingFuture<'a>;

    fn execute<'a>(&'a self, request: usize, context: &'a RequestContext) -> Self::Future<'a>
    where
        usize: 'a,
    {
        BorrowingFuture {
            service: self,
            context,
            request,
            yielded: false,
        }
    }
}

#[tokio::test]
async fn local_service_works_with_stack_context_and_non_send_state() {
    let service = LocalService(Rc::new("local".to_owned()));
    let context = RequestContext::new().child(Some(Instant::now() + Duration::from_secs(5)));
    assert_eq!(service.execute(2, &context).await.unwrap(), 8);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn function_adapter_can_run_inside_spawned_owned_task() {
    let service = service_fn(|number: usize| async move { Ok::<_, Infallible>(number + 1) });
    let task = tokio::spawn(async move {
        let context = RequestContext::new();
        service.execute(41, &context).await.unwrap()
    });
    assert_eq!(task.await.unwrap(), 42);
}

#[tokio::test]
async fn context_function_adapter_shares_cancellation_and_metadata() {
    let token = CancellationToken::new();
    let mut metadata = MetadataBuilder::new(1, 16);
    metadata.insert("region", "west").unwrap();
    let context = RequestContext::new()
        .with_cancellation(token.clone())
        .with_metadata(metadata.build());
    let service = service_fn_with_context(|request: usize, context: RequestContext| async move {
        assert_eq!(context.metadata().unwrap().get("region"), Some("west"));
        context.cancellation().unwrap().cancelled().await;
        Ok::<_, Infallible>(request + 1)
    });
    let future = service.execute(41, &context);
    token.cancel();
    assert_eq!(future.await, Ok(42));
}

#[test]
fn child_deadlines_cannot_extend_parent_or_discard_cancellation() {
    let now = Instant::now();
    let early = now + Duration::from_secs(1);
    let late = now + Duration::from_secs(2);
    let token = CancellationToken::new();
    let parent = RequestContext::new()
        .with_cancellation(token.clone())
        .child(Some(early));
    assert_eq!(parent.child(Some(late)).deadline(), Some(early));
    assert_eq!(parent.child(None).deadline(), Some(early));
    assert_eq!(parent.child(Some(now)).deadline(), Some(now));
    assert!(!parent.is_expired_at(now));
    assert!(parent.is_expired_at(early));
    let child = parent.child(Some(late));
    token.cancel();
    assert!(parent.is_cancelled());
    assert!(child.is_cancelled());
}

struct Counter(AtomicUsize);
impl Wake for Counter {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn cancellation_wakes_live_waiters_and_replaces_stale_wakers() {
    let token = CancellationToken::new();
    let old = Arc::new(Counter(AtomicUsize::new(0)));
    let new = Arc::new(Counter(AtomicUsize::new(0)));
    let other = Arc::new(Counter(AtomicUsize::new(0)));
    let old_waker = Waker::from(old.clone());
    let new_waker = Waker::from(new.clone());
    let other_waker = Waker::from(other.clone());
    let mut first = Box::pin(token.cancelled());
    let mut second = Box::pin(token.cancelled());
    assert!(first
        .as_mut()
        .poll(&mut Context::from_waker(&old_waker))
        .is_pending());
    assert!(first
        .as_mut()
        .poll(&mut Context::from_waker(&new_waker))
        .is_pending());
    assert!(second
        .as_mut()
        .poll(&mut Context::from_waker(&other_waker))
        .is_pending());
    token.cancel();
    token.cancel();
    assert_eq!(old.0.load(Ordering::SeqCst), 0);
    assert_eq!(new.0.load(Ordering::SeqCst), 1);
    assert_eq!(other.0.load(Ordering::SeqCst), 1);
    assert!(first
        .as_mut()
        .poll(&mut Context::from_waker(&new_waker))
        .is_ready());
    assert!(second
        .as_mut()
        .poll(&mut Context::from_waker(&other_waker))
        .is_ready());
    assert!(Box::pin(token.cancelled())
        .as_mut()
        .poll(&mut Context::from_waker(&new_waker))
        .is_ready());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancellation_races_do_not_lose_wakeups() {
    for _ in 0..200 {
        let token = CancellationToken::new();
        let waiter = token.clone();
        let task = tokio::spawn(async move { waiter.cancelled().await });
        tokio::task::yield_now().await;
        token.cancel();
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
    }
}

#[test]
fn inner_errors_can_be_mapped_without_changing_framework_errors() {
    let failure: ExecutionError<&str> = ExecutionError::Inner("bad");
    assert_eq!(failure.map_inner(str::len), ExecutionError::Inner(3));
    let cancelled: ExecutionError<&str> = ExecutionError::Cancelled;
    assert_eq!(cancelled.map_inner(str::len), ExecutionError::Cancelled);
}
