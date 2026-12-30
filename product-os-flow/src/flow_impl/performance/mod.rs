//! Performance optimizations

pub mod buffer_pool;
pub mod simd;

#[cfg(any(feature = "tower-perf-native", feature = "perf-native"))]
pub mod io_uring;

#[cfg(any(feature = "tower-perf-native", feature = "perf-native"))]
pub mod thread_per_core;

#[cfg(any(feature = "tower-perf-portable", feature = "perf-portable"))]
pub mod portable_server;

mod flow_server;
pub use flow_server::FlowServer;

#[cfg(any(feature = "tower-perf-portable", feature = "perf-portable"))]
mod connection_observation;

#[cfg(any(feature = "tower-perf-portable", feature = "perf-portable"))]
async fn dispatch<S: Clone + Send + Sync + 'static>(
    router: crate::flow_impl::Router<S>,
    request: crate::Request<crate::Body>,
) -> Result<crate::FlowResponse, core::convert::Infallible> {
    #[cfg(feature = "perf-portable")]
    {
        use product_os_pathway::{CancellationToken, RequestContext, Service};
        struct Scope(CancellationToken);
        impl Drop for Scope {
            fn drop(&mut self) {
                self.0.cancel();
            }
        }
        let scope = Scope(CancellationToken::new());
        let context = RequestContext::new().with_cancellation(scope.0.clone());
        router.execute(request, &context).await
    }
    #[cfg(not(feature = "perf-portable"))]
    {
        use tower::Service;
        let mut router = router;
        router.call(request).await
    }
}

#[cfg(all(test, feature = "perf-portable"))]
mod native_dispatch_tests {
    use super::*;
    use product_os_pathway::{service_fn_with_context, RequestContext};
    use std::{
        convert::Infallible,
        future::{pending, Future},
        sync::{Arc, Mutex},
        task::{Context, Waker},
    };

    #[test]
    fn dropping_dispatch_cancels_the_request_context() {
        let seen = Arc::new(Mutex::new(None));
        let mut router = crate::flow_impl::Router::<()>::new();
        router.add_pathway_service(
            "/native",
            service_fn_with_context({
                let seen = seen.clone();
                move |_: crate::Request<crate::Body>, context: RequestContext| {
                    *seen.lock().unwrap() = context.cancellation().cloned();
                    pending::<Result<crate::FlowResponse, Infallible>>()
                }
            }),
            |_: &crate::Request<crate::Body>| panic!("transport context expected"),
        );
        let request = crate::Request::builder()
            .uri("/native")
            .body(crate::Body::empty())
            .unwrap();
        let mut future = Box::pin(dispatch(router, request));
        assert!(future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending());
        let token = seen.lock().unwrap().clone().unwrap();
        assert!(!token.is_cancelled());
        drop(future);
        assert!(token.is_cancelled());
    }
}
