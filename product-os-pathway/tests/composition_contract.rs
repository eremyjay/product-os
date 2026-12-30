use product_os_pathway::{
    from_fn, map_error, map_request, map_response, service_fn, wrapper_fn, LocalBoxFuture,
    RequestContext, Service, ServiceBuilder,
};
use std::{
    cell::{Cell, RefCell},
    convert::Infallible,
    future::{ready, Future, Ready},
    marker::PhantomPinned,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

#[tokio::test]
async fn first_wrapper_is_outermost_for_requests_and_innermost_for_responses() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let request_outer = {
        let trace = trace.clone();
        move |value: i32| {
            trace.borrow_mut().push("request outer");
            value + 1
        }
    };
    let request_inner = {
        let trace = trace.clone();
        move |value: i32| {
            trace.borrow_mut().push("request inner");
            value * 2
        }
    };
    let response_outer = {
        let trace = trace.clone();
        move |value: i32| {
            trace.borrow_mut().push("response outer");
            value * 2
        }
    };
    let response_inner = {
        let trace = trace.clone();
        move |value: i32| {
            trace.borrow_mut().push("response inner");
            value + 3
        }
    };
    let handler_trace = trace.clone();
    let handler = service_fn(move |value: i32| {
        handler_trace.borrow_mut().push("handler");
        ready(Ok::<_, Infallible>(value))
    });
    let service = ServiceBuilder::new()
        .wrap(map_request(request_outer))
        .wrap(map_response(response_outer))
        .wrap(map_request(request_inner))
        .wrap(map_response(response_inner))
        .build(handler);
    assert_eq!(service.execute(1, &RequestContext::new()).await, Ok(14));
    assert_eq!(
        *trace.borrow(),
        [
            "request outer",
            "request inner",
            "handler",
            "response inner",
            "response outer"
        ]
    );
}

#[tokio::test]
async fn response_mapper_is_cloned_per_execution() {
    let mapper_state = Cell::new(0usize);
    let service = ServiceBuilder::new()
        .wrap(map_response(move |value: usize| {
            let next = mapper_state.get() + 1;
            mapper_state.set(next);
            value + next
        }))
        .build(service_fn(|value| ready(Ok::<_, Infallible>(value))));
    let context = RequestContext::new();

    assert_eq!(service.execute(10, &context).await, Ok(11));
    assert_eq!(service.execute(10, &context).await, Ok(11));
}

#[derive(Clone)]
struct Handler(Rc<Cell<usize>>);
impl Service<u32> for Handler {
    type Response = u32;
    type Error = &'static str;
    type Future<'a> = Ready<Result<u32, &'static str>>;
    fn execute<'a>(&'a self, request: u32, _: &'a RequestContext) -> Self::Future<'a>
    where
        u32: 'a,
    {
        self.0.set(self.0.get() + 1);
        ready(Ok(request + 1))
    }
}

fn reject_zero<'a>(
    request: u32,
    context: &'a RequestContext,
    next: &'a Handler,
) -> LocalBoxFuture<'a, Result<u32, &'static str>> {
    Box::pin(async move {
        if request == 0 {
            Err("rejected")
        } else {
            next.execute(request, context).await
        }
    })
}

#[tokio::test]
async fn function_wrapper_short_circuits_and_outer_error_transform_runs() {
    let calls = Rc::new(Cell::new(0));
    let service = ServiceBuilder::new()
        .wrap(map_error(|error: &'static str| format!("outer: {error}")))
        .wrap(from_fn(reject_zero))
        .build(Handler(calls.clone()));
    let context = RequestContext::new();
    assert_eq!(
        service.execute(0, &context).await,
        Err("outer: rejected".to_string())
    );
    assert_eq!(calls.get(), 0);
    assert_eq!(service.execute(1, &context).await, Ok(2));
    assert_eq!(calls.get(), 1);
}

#[tokio::test]
async fn nested_error_transforms_run_inner_to_outer() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let outer = {
        let trace = trace.clone();
        move |error: String| {
            trace.borrow_mut().push("error outer");
            format!("{error}:outer")
        }
    };
    let inner = {
        let trace = trace.clone();
        move |error: &'static str| {
            trace.borrow_mut().push("error inner");
            format!("{error}:inner")
        }
    };
    let handler_trace = trace.clone();
    let handler = service_fn(move |()| {
        handler_trace.borrow_mut().push("handler");
        ready(Err::<(), _>("failed"))
    });
    let service = ServiceBuilder::new()
        .wrap(map_error(outer))
        .wrap(map_error(inner))
        .build(handler);
    assert_eq!(
        service.execute((), &RequestContext::new()).await,
        Err("failed:inner:outer".to_string())
    );
    assert_eq!(*trace.borrow(), ["handler", "error inner", "error outer"]);
}

fn trim_first(input: &str) -> &str {
    &input[1..]
}

#[tokio::test]
async fn request_mapping_accepts_a_non_static_borrow() {
    let handler = service_fn(|value: &str| ready(Ok::<_, Infallible>(value.len())));
    let service = ServiceBuilder::new()
        .wrap(map_request(trim_first))
        .wrap(wrapper_fn(|inner| inner))
        .build(handler);
    let owned = String::from("hello");
    let context = RequestContext::new();
    assert_eq!(service.execute(owned.as_str(), &context).await, Ok(4));
}

struct PendingPinned {
    dropped: Rc<Cell<usize>>,
    _pinned: PhantomPinned,
}
impl Future for PendingPinned {
    type Output = Result<i32, &'static str>;
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        Poll::Pending
    }
}
impl Drop for PendingPinned {
    fn drop(&mut self) {
        self.dropped.set(self.dropped.get() + 1);
    }
}

#[test]
fn dropping_mapped_non_unpin_future_drops_inner_once() {
    let dropped = Rc::new(Cell::new(0));
    let count = dropped.clone();
    let handler = service_fn(move |()| PendingPinned {
        dropped: count.clone(),
        _pinned: PhantomPinned,
    });
    let service = ServiceBuilder::new()
        .wrap(map_response(|value: i32| value + 1))
        .wrap(map_error(|error: &'static str| error.len()))
        .build(handler);
    let context = RequestContext::new();
    let mut future = Box::pin(service.execute((), &context));
    assert!(future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_pending());
    drop(future);
    assert_eq!(dropped.get(), 1);
}
