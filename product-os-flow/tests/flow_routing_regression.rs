#![cfg(feature = "tower-compat")]

use product_os_flow::flow_impl::extractors::Path;
use product_os_flow::flow_impl::Router;
use product_os_flow::{Body, Request, StatusCode};
use product_os_http_body::BodyExt;
use tower::ServiceExt;

#[test]
fn head_and_method_rejection_follow_registered_routes() {
    futures::executor::block_on(async {
        let mut router = Router::new();
        router.add_get("/items", || async { "items" });
        router.add_post("/items", || async { "posted" });
        let response = (&mut router)
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri("/items")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-length"], "5");
        assert!(response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .is_empty());
        let response = (&mut router)
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/items")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert_eq!(response.headers()["allow"], "GET, HEAD, POST");
        let response = (&mut router)
            .oneshot(
                Request::builder()
                    .uri("/missing")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    });
}

#[test]
fn route_changes_invalidate_cached_matches() {
    futures::executor::block_on(async {
        let mut router = Router::new();
        router.add_handler("/cached", product_os_request::Method::ANY, || async {
            "any"
        });
        let request = || {
            Request::builder()
                .uri("/cached")
                .body(Body::empty())
                .unwrap()
        };
        let response = (&mut router).oneshot(request()).await.unwrap();
        assert_eq!(
            response
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .as_ref(),
            b"any"
        );
        router.add_get("/cached", || async { "second" });
        let response = (&mut router).oneshot(request()).await.unwrap();
        assert_eq!(
            response
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .as_ref(),
            b"second"
        );
    });
}

#[test]
fn native_path_extractor_decodes_percent_escapes_once() {
    futures::executor::block_on(async {
        let mut router = Router::new();
        router.add_get("/items/:id", |Path(id): Path<String>| async move { id });
        let request = |path: &str| Request::builder().uri(path).body(Body::empty()).unwrap();

        for (path, expected) in [
            ("/items/a%20b", "a b"),
            ("/items/a%2Fb", "a/b"),
            ("/items/a%252Fb", "a%2Fb"),
            ("/items/%GG", "%GG"),
        ] {
            let response = (&mut router).oneshot(request(path)).await.unwrap();
            let actual = response.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(actual.as_ref(), expected.as_bytes(), "{path}");
        }

        let response = (&mut router).oneshot(request("/items/%FF")).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    });
}

#[test]
fn explicit_head_and_static_paths_take_precedence() {
    futures::executor::block_on(async {
        use product_os_flow::Method;
        let mut router = Router::new();
        router.add_get("/:id", || async { "parameter" });
        router.add_post("/fixed", || async { "static" });
        router.add_get("/head", || async { "get" });
        router.add_handler("/head", Method::HEAD, || async { "head" });
        let request = |method: &str, path: &str| {
            Request::builder()
                .method(method)
                .uri(path)
                .body(Body::empty())
                .unwrap()
        };
        let response = (&mut router)
            .oneshot(request("GET", "/fixed"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
        let response = (&mut router)
            .oneshot(request("HEAD", "/head"))
            .await
            .unwrap();
        assert_eq!(response.headers()["content-length"], "4");
        let response = (&mut router)
            .oneshot(request("CUSTOM", "/head"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    });
}

#[test]
fn services_are_polled_ready_before_call() {
    futures::executor::block_on(async {
        use std::{
            convert::Infallible,
            future::{ready, Ready},
            task::{Context, Poll},
        };
        use tower::Service;
        #[derive(Clone)]
        struct ReadyService(bool);
        impl Service<Request<Body>> for ReadyService {
            type Response = product_os_flow::Response<Body>;
            type Error = Infallible;
            type Future = Ready<Result<Self::Response, Self::Error>>;
            fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
                self.0 = true;
                Poll::Ready(Ok(()))
            }
            fn call(&mut self, _: Request<Body>) -> Self::Future {
                assert!(self.0, "service called before becoming ready");
                ready(Ok(product_os_flow::Response::new(Body::from("ready"))))
            }
        }
        let mut router = Router::new();
        router.add_service("/service", ReadyService(false));
        let response = (&mut router)
            .oneshot(
                Request::builder()
                    .uri("/service")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .as_ref(),
            b"ready"
        );
    });
}

#[test]
fn middleware_state_survives_requests() {
    futures::executor::block_on(async {
        use product_os_flow::NextService;
        use std::{
            convert::Infallible,
            future::Future,
            pin::Pin,
            task::{Context, Poll},
        };
        use tower::{Layer, Service};
        #[derive(Clone)]
        struct CounterLayer;
        #[derive(Clone)]
        struct Counter {
            inner: NextService<()>,
            count: usize,
        }
        impl Layer<NextService<()>> for CounterLayer {
            type Service = Counter;
            fn layer(&self, inner: NextService<()>) -> Counter {
                Counter { inner, count: 0 }
            }
        }
        impl Service<Request<Body>> for Counter {
            type Response = product_os_flow::Response<Body>;
            type Error = Infallible;
            type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Infallible>> + Send>>;
            fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
                self.inner.poll_ready(cx)
            }
            fn call(&mut self, req: Request<Body>) -> Self::Future {
                self.count += 1;
                if self.count > 1 {
                    Box::pin(async {
                        Ok(product_os_flow::Response::builder()
                            .status(429)
                            .body(Body::empty())
                            .unwrap())
                    })
                } else {
                    Box::pin(self.inner.call(req))
                }
            }
        }
        let mut router = Router::new();
        router.add_get("/", || async { "ok" });
        router.add_middleware(CounterLayer);
        let request = || Request::builder().uri("/").body(Body::empty()).unwrap();
        assert_eq!(
            (&mut router).oneshot(request()).await.unwrap().status(),
            StatusCode::OK
        );
        assert_eq!(
            (&mut router).oneshot(request()).await.unwrap().status(),
            StatusCode::TOO_MANY_REQUESTS
        );
    });
}
