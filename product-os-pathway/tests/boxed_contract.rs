use product_os_pathway::{
    service_fn, service_fn_with_context, BoxService, BoxWrapper, RequestContext, SendBoxService,
    SendBoxWrapper, Service, ServiceBuilder,
};
use std::{
    cell::Cell,
    convert::Infallible,
    future::Future,
    pin::Pin,
    rc::Rc,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll},
};

struct BorrowInput;
impl<'r> Service<&'r str> for BorrowInput {
    type Response = usize;
    type Error = Infallible;
    type Future<'a>
        = std::future::Ready<Result<usize, Infallible>>
    where
        Self: 'a,
        &'r str: 'a;
    fn execute<'a>(&'a self, value: &'r str, _: &'a RequestContext) -> Self::Future<'a>
    where
        &'r str: 'a,
    {
        std::future::ready(Ok(value.len()))
    }
}

struct BorrowContext;
struct BorrowContextFuture<'a> {
    context: &'a RequestContext,
    value: u32,
}
impl Future for BorrowContextFuture<'_> {
    type Output = Result<u32, Infallible>;
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        Poll::Ready(Ok(self.value + u32::from(self.context.deadline().is_some())))
    }
}
impl Service<u32> for BorrowContext {
    type Response = u32;
    type Error = Infallible;
    type Future<'a> = BorrowContextFuture<'a>;
    fn execute<'a>(&'a self, value: u32, context: &'a RequestContext) -> Self::Future<'a>
    where
        u32: 'a,
    {
        BorrowContextFuture { context, value }
    }
}

#[tokio::test]
async fn local_boxes_support_different_non_send_services_and_borrowed_context() {
    let count = Rc::new(Cell::new(0));
    let local_count = count.clone();
    let first = service_fn_with_context(move |value: u32, context: RequestContext| {
        let count = local_count.clone();
        async move {
            count.set(count.get() + 1);
            Ok::<_, Infallible>(value + u32::from(context.deadline().is_some()))
        }
    });
    let second = service_fn(|value: u32| async move { Ok::<_, Infallible>(value * 2) });
    let services: Vec<BoxService<u32, u32, Infallible>> = vec![
        BoxService::new(first),
        BoxService::new(second),
        BoxService::new(BorrowContext),
    ];
    let context = RequestContext::new().child(Some(
        std::time::Instant::now() + std::time::Duration::from_secs(1),
    ));
    assert_eq!(services[0].execute(2, &context).await, Ok(3));
    assert_eq!(services[1].execute(2, &context).await, Ok(4));
    assert_eq!(services[2].execute(4, &context).await, Ok(5));
    assert_eq!(count.get(), 1);
}

#[tokio::test]
async fn box_wrapper_builds_a_dynamic_boundary() {
    let handler = service_fn(|value: u32| async move { Ok::<_, Infallible>(value + 1) });
    let service = ServiceBuilder::new()
        .wrap(BoxWrapper::<u32, u32, Infallible>::new())
        .build(handler);
    assert_eq!(service.execute(41, &RequestContext::new()).await, Ok(42));
}

#[tokio::test]
async fn local_box_accepts_a_borrowed_request() {
    let input = String::from("borrowed");
    let service = BoxService::<&str, usize, Infallible>::new(BorrowInput);
    let context = RequestContext::new();
    assert_eq!(service.execute(input.as_str(), &context).await, Ok(8));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_box_and_wrapper_support_spawned_owned_tasks() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<SendBoxService<u32, u32, Infallible>>();
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = calls.clone();
    let handler = service_fn(move |value: u32| {
        let calls = handler_calls.clone();
        async move {
            tokio::task::yield_now().await;
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<_, Infallible>(value + 1)
        }
    });
    let service = ServiceBuilder::new()
        .wrap(SendBoxWrapper::<u32, u32, Infallible>::new())
        .build(handler);
    let task =
        tokio::spawn(async move { service.execute(41, &RequestContext::new()).await.unwrap() });
    assert_eq!(task.await.unwrap(), 42);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
