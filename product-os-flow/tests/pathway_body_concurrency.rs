#![cfg(feature = "pathway-http-body")]

use futures::{Future, Stream};
use product_os_flow::{Body, Request, Response, Router, StatusCode};
use product_os_http_body::{BodyExt, Bytes};
use product_os_pathway::{
    map_response, recover, AdmissionPolicy, BodyConcurrencyWrapper, ConcurrencyLimit,
    ExecutionError, PermitBody, RequestContext, Service, WrapperStack,
};
use std::{
    convert::Infallible,
    pin::Pin,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll},
};

struct StreamProbe {
    polls: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
    limit: ConcurrencyLimit,
    finish: Arc<AtomicBool>,
    started: bool,
}
impl Stream for StreamProbe {
    type Item = Result<Bytes, std::io::Error>;
    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.polls.fetch_add(1, Ordering::SeqCst);
        if !self.started {
            self.started = true;
            Poll::Ready(Some(Ok(Bytes::from_static(b"chunk"))))
        } else if self.finish.load(Ordering::SeqCst) {
            Poll::Ready(None)
        } else {
            Poll::Pending
        }
    }
}
impl Drop for StreamProbe {
    fn drop(&mut self) {
        assert_eq!(self.limit.available(), 0, "stream must drop before permit");
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn native_flow_body_limit_keeps_capacity_until_stream_drop() {
    let limit = ConcurrencyLimit::new(1, 0).unwrap();
    let polls = Arc::new(AtomicUsize::new(0));
    let drops = Arc::new(AtomicUsize::new(0));
    let finish = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let mut router = Router::new();
    router.add_get("/stream", {
        let limit = limit.clone();
        let polls = polls.clone();
        let drops = drops.clone();
        let finish = finish.clone();
        let calls = calls.clone();
        move || {
            calls.fetch_add(1, Ordering::SeqCst);
            let stream = StreamProbe {
                polls: polls.clone(),
                drops: drops.clone(),
                limit: limit.clone(),
                finish: finish.clone(),
                started: false,
            };
            async move {
                Response::builder()
                    .header("x-stream", "yes")
                    .body(Body::from_stream(stream))
                    .unwrap()
            }
        }
    });
    let wrapper = WrapperStack::new(
        recover(|error: ExecutionError<Infallible>| match error {
            ExecutionError::Inner(never) => match never {},
            _ => Response::builder()
                .status(StatusCode::SERVICE_UNAVAILABLE)
                .body(Body::empty())
                .unwrap(),
        }),
        WrapperStack::new(
            map_response(|response: Response<PermitBody<Body>>| response.map(Body::from_body)),
            BodyConcurrencyWrapper::new(limit.clone(), 1, AdmissionPolicy::Reject),
        ),
    );
    router.add_pathway_wrapper(wrapper, |_: &Request<Body>| RequestContext::new());
    let request = || {
        Request::builder()
            .uri("/stream")
            .body(Body::empty())
            .unwrap()
    };
    let context = RequestContext::new();
    let mut first = router.execute(request(), &context).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(first.headers()["x-stream"], "yes");
    assert_eq!(polls.load(Ordering::SeqCst), 0);
    assert_eq!(limit.available(), 0);
    assert_eq!(
        router.execute(request(), &context).await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        first
            .body_mut()
            .frame()
            .await
            .unwrap()
            .unwrap()
            .into_data()
            .unwrap(),
        Bytes::from_static(b"chunk")
    );
    let mut next = Box::pin(first.body_mut().frame());
    let mut cx = Context::from_waker(futures::task::noop_waker_ref());
    assert!(next.as_mut().poll(&mut cx).is_pending());
    drop(next);
    drop(first);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    assert_eq!(limit.available(), 1);
    let mut next = router.execute(request(), &context).await.unwrap();
    assert_eq!(next.status(), StatusCode::OK);
    assert_eq!(
        next.body_mut()
            .frame()
            .await
            .unwrap()
            .unwrap()
            .into_data()
            .unwrap(),
        Bytes::from_static(b"chunk")
    );
    finish.store(true, Ordering::SeqCst);
    assert!(next.body_mut().frame().await.is_none());
    assert_eq!(limit.available(), 1);
    drop(next);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(drops.load(Ordering::SeqCst), 2);
    assert_eq!(limit.available(), 1);
}
