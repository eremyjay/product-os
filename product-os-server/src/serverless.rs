//! Serverless dispatch through the selected Product OS backend.

use crate::ProductOSServer;
use core::str::FromStr;
use product_os_http_body::{Body as HttpBody, BodyExt, Bytes, Frame, SizeHint};
use product_os_router::shared::{Body, IntoResponse, Request, Response, StatusCode, Uri};
use product_os_router::ProductOSRouter;
use std::{
    format,
    future::Future,
    pin::Pin,
    sync::Mutex,
    task::{Context, Poll},
};
#[cfg(not(all(
    feature = "pathway",
    feature = "framework-flow",
    not(feature = "framework-axum")
)))]
use tower::ServiceExt;

async fn dispatch<S: Clone + Send + Sync + 'static>(
    router: ProductOSRouter<S>,
    request: Request,
) -> Response {
    #[cfg(all(
        feature = "pathway",
        feature = "framework-flow",
        not(feature = "framework-axum")
    ))]
    let result = {
        let scope = crate::pathway_request_scope::RequestScope::new();
        product_os_router::pathway::Service::execute(&router, request, scope.context()).await
    };
    #[cfg(not(all(
        feature = "pathway",
        feature = "framework-flow",
        not(feature = "framework-axum")
    )))]
    let result = router.into_shared_service().oneshot(request).await;
    match result {
        Ok(response) => response,
        Err(error) => match error {},
    }
}

impl<S, E, X> ProductOSServer<S, E, X>
where
    S: Clone + Send + Sync + 'static,
    E: product_os_async_executor::Executor<X>
        + product_os_async_executor::ExecutorPerform<X>
        + product_os_async_executor::Timer
        + 'static,
{
    /// Finalize configured middleware before in-process dispatch.
    pub fn finalize(&mut self) {
        #[cfg(any(feature = "compression", feature = "tower-compression"))]
        self.ensure_compression();
    }

    /// Build a finalized Axum router for integrations that explicitly require it.
    #[cfg(feature = "framework-axum")]
    pub fn into_axum_router(&mut self) -> product_os_router::backend::Router {
        self.finalize();
        self.get_router().clone().into_axum_router()
    }

    /// Dispatch a request through the configured server router.
    pub async fn handle_request(&mut self, request: Request) -> Response {
        if self.validate_security().is_err() {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        self.finalize();
        dispatch(self.get_router().clone(), request).await
    }
}

// Axum bodies are Send but may not be Sync. The runtime requires a Sync
// response body. The mutex is held only while polling a frame.
struct SyncBody<B>(Mutex<B>);
impl<B: HttpBody<Data = Bytes> + Unpin> HttpBody for SyncBody<B> {
    type Data = Bytes;
    type Error = B::Error;
    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, B::Error>>> {
        Pin::new(self.get_mut().0.get_mut().expect("body lock poisoned")).poll_frame(cx)
    }
    fn is_end_stream(&self) -> bool {
        self.0.lock().expect("body lock poisoned").is_end_stream()
    }
    fn size_hint(&self) -> SizeHint {
        self.0.lock().expect("body lock poisoned").size_hint()
    }
}

/// Rewrite Vercel's `/api?path=v1/health` form to `/api/v1/health` for the selected router.
pub fn rewrite_vercel_api_path(request: Request) -> Request {
    let path = request.uri().path();
    if !matches!(path, "/api" | "/api/" | "/api/index") {
        return request;
    }

    let Some(query) = request.uri().query() else {
        return request;
    };

    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if key != "path" {
            continue;
        }

        let api_path = if value.starts_with('/') {
            format!("/api{value}")
        } else {
            format!("/api/{value}")
        };

        if let Ok(new_uri) = Uri::from_str(&api_path) {
            let (mut parts, body) = request.into_parts();
            parts.uri = new_uri;
            return Request::from_parts(parts, body);
        }
    }

    request
}

/// Schedule work after the current response through Vercel's Rust runtime.
///
/// This avoids holding a successful product response open for best-effort side
/// effects such as analytics outbox writes. The task still needs to complete
/// within the function's lifetime; use a durable queue for work that must
/// survive a function timeout or process failure.
pub fn wait_until<F>(future: F)
where
    F: Future<Output = ()> + Send + 'static,
{
    #[cfg(unix)]
    let log_context = vercel_runtime::LogContext::new(None, None, None);
    #[cfg(not(unix))]
    let log_context = vercel_runtime::LogContext::new();

    vercel_runtime::AppState::new(log_context).wait_until(future);
}

/// Run this server as a Vercel function.
pub async fn run_vercel<S, E, X>(
    server: &mut ProductOSServer<S, E, X>,
) -> Result<(), vercel_runtime::Error>
where
    S: Clone + Send + Sync + 'static,
    E: product_os_async_executor::Executor<X>
        + product_os_async_executor::ExecutorPerform<X>
        + product_os_async_executor::Timer
        + 'static,
{
    if server.config.http3.enabled {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "the Vercel adapter does not support a Product OS HTTP/3 listener",
        )
        .into());
    }
    server.validate_security()?;
    server.finalize();
    let router = server.get_router().clone();
    let service = tower::service_fn(
        move |(_state, request): (vercel_runtime::AppState, vercel_runtime::Request)| {
            let router = router.clone();
            async move {
                let (parts, incoming) = request.into_parts();
                let body = Body::from_send_body(incoming);
                let request = rewrite_vercel_api_path(Request::from_parts(parts, body));
                let response = dispatch(router, request).await;
                let response = response.map(|body| {
                    let body = SyncBody(Mutex::new(body))
                        .map_err(|error| -> vercel_runtime::Error { error.into() })
                        .boxed();
                    vercel_runtime::ResponseBody(body)
                });
                Ok::<_, vercel_runtime::Error>(response)
            }
        },
    );
    vercel_runtime::run(service).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_async_executor::TokioExecutor;
    use product_os_router::shared::{IntoResponse, RequestBuilder, StatusCode};
    use std::string::{String, ToString};

    #[cfg(all(
        feature = "pathway",
        feature = "framework-flow",
        not(feature = "framework-axum")
    ))]
    #[tokio::test]
    async fn serverless_rewrite_dispatches_with_native_context() {
        use product_os_router::pathway::{service_fn_with_context, RequestContext};
        use std::convert::Infallible;

        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(crate::ServerConfig::new());
        let (token_sender, mut token_receiver) = tokio::sync::mpsc::unbounded_channel();
        let service = service_fn_with_context(move |request: Request, context: RequestContext| {
            token_sender
                .send(context.cancellation().unwrap().clone())
                .unwrap();
            async move {
                assert_eq!(request.uri().path(), "/api/native");
                assert!(context.deadline().is_none());
                assert!(!context
                    .cancellation()
                    .expect("server cancellation scope")
                    .is_cancelled());
                Ok::<_, Infallible>(Response::new(Body::from("native serverless")))
            }
        });
        server
            .get_router()
            .add_pathway_service("/api/native", service, |_: &Request| {
                panic!("serverless dispatch must supply native context")
            });
        let request = RequestBuilder::new()
            .uri("/api?path=native")
            .body(Body::empty())
            .unwrap();
        let response = server
            .handle_request(rewrite_vercel_api_path(request))
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let token = token_receiver.recv().await.unwrap();
        assert!(
            token.is_cancelled(),
            "scope ends when response headers are returned"
        );
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            "native serverless"
        );
    }

    #[cfg(all(
        feature = "pathway",
        feature = "framework-flow",
        not(feature = "framework-axum")
    ))]
    #[tokio::test]
    async fn cancelling_serverless_dispatch_drops_native_handler() {
        use product_os_router::pathway::{service_fn_with_context, RequestContext};
        use std::{convert::Infallible, sync::Arc};

        struct Guard(Arc<tokio::sync::Notify>);
        impl Drop for Guard {
            fn drop(&mut self) {
                self.0.notify_one();
            }
        }

        let started = Arc::new(tokio::sync::Notify::new());
        let dropped = Arc::new(tokio::sync::Notify::new());
        let (token_sender, mut token_receiver) = tokio::sync::mpsc::unbounded_channel();
        let service = service_fn_with_context({
            let started = started.clone();
            let dropped = dropped.clone();
            move |_: Request, context: RequestContext| {
                let started = started.clone();
                let dropped = dropped.clone();
                token_sender
                    .send(context.cancellation().unwrap().clone())
                    .unwrap();
                async move {
                    let _guard = Guard(dropped);
                    started.notify_one();
                    std::future::pending::<Result<Response, Infallible>>().await
                }
            }
        });
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(crate::ServerConfig::new());
        server
            .get_router()
            .add_pathway_service("/pending", service, |_: &Request| {
                panic!("serverless dispatch must supply native context")
            });
        let request = RequestBuilder::new()
            .uri("/pending")
            .body(Body::empty())
            .unwrap();
        let task = tokio::spawn(async move { server.handle_request(request).await });
        tokio::time::timeout(std::time::Duration::from_secs(2), started.notified())
            .await
            .expect("handler should start");
        let token = token_receiver.recv().await.unwrap();
        assert!(!token.is_cancelled());
        task.abort();
        tokio::time::timeout(std::time::Duration::from_secs(2), token.cancelled())
            .await
            .expect("aborting dispatch should cancel its scope");
        tokio::time::timeout(std::time::Duration::from_secs(2), dropped.notified())
            .await
            .expect("aborting dispatch should drop the handler");
    }

    #[tokio::test]
    async fn handle_request_routes_get() {
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(crate::ServerConfig::new());

        server.get_router().add_get("/api/v1/health", || async {
            (StatusCode::OK, "ok").into_response()
        });

        let response = server
            .handle_request(
                RequestBuilder::new()
                    .uri("/api/v1/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;

        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn run_vercel_rejects_http3_listener_configuration_before_runtime_start() {
        let mut config = crate::ServerConfig::new();
        config.http3.enabled = true;
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(config);

        let error = run_vercel(&mut server)
            .await
            .expect_err("Vercel cannot start a Product OS HTTP/3 listener");
        assert_eq!(
            error.to_string(),
            "the Vercel adapter does not support a Product OS HTTP/3 listener"
        );
    }

    #[tokio::test]
    async fn rewritten_request_preserves_stream_and_security_headers() {
        let mut config = crate::ServerConfig::new();
        config.security = Some(serde_json::json!({"enable": true, "csrf": false}));
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(config);
        server
            .get_router()
            .add_backend_get("/api/stream", || async {
                let chunks = futures::stream::iter([
                    Ok::<_, std::io::Error>(Bytes::from_static(b"first")),
                    Ok(Bytes::from_static(b"second")),
                ]);
                Response::new(Body::from_stream(chunks))
            });
        let request = RequestBuilder::new()
            .uri("/api?path=stream")
            .body(Body::empty())
            .unwrap();
        let response = server
            .handle_request(rewrite_vercel_api_path(request))
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        assert_eq!(
            response
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .as_ref(),
            b"firstsecond"
        );
    }

    #[cfg(any(feature = "compression", feature = "tower-compression"))]
    #[tokio::test]
    async fn in_process_dispatch_applies_shared_security_and_compression() {
        use flate2::read::GzDecoder;
        use std::io::Read;

        let mut config = crate::ServerConfig::new();
        config.security = Some(serde_json::json!({"enable": true, "csrf": false}));
        config.compression = Some(crate::Compression {
            enable: true,
            gzip: true,
            deflate: false,
            brotli: false,
        });
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(config);
        let expected =
            "flow and axum use the same finalized in-process security and compression pipeline "
                .repeat(64);
        let body = expected.clone();
        server.get_router().add_get("/api/compressed", move || {
            let body = body.clone();
            async move { body }
        });

        let response = server
            .handle_request(
                RequestBuilder::new()
                    .uri("/api/compressed")
                    .header("accept-encoding", "gzip")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-encoding"], "gzip");
        assert!(response.headers()["vary"]
            .to_str()
            .unwrap()
            .split(',')
            .any(|value| value.trim().eq_ignore_ascii_case("accept-encoding")));
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");

        let encoded = response.into_body().collect().await.unwrap().to_bytes();
        let mut decoded = String::new();
        GzDecoder::new(encoded.as_ref())
            .read_to_string(&mut decoded)
            .unwrap();
        assert_eq!(decoded, expected);
    }

    #[tokio::test]
    async fn vercel_response_body_adapter_preserves_streamed_frames() {
        let source = Body::from_stream(futures::stream::iter([
            Ok::<_, std::io::Error>(Bytes::from_static(b"first-")),
            Ok(Bytes::from_static(b"second")),
        ]));
        let body = SyncBody(Mutex::new(source))
            .map_err(|error| -> vercel_runtime::Error { error.into() })
            .boxed();
        let response_body = vercel_runtime::ResponseBody(body);
        let collected = response_body.collect().await.unwrap().to_bytes();

        assert_eq!(collected.as_ref(), b"first-second");
    }

    #[test]
    fn rewrite_vercel_query_path() {
        let request = RequestBuilder::new()
            .uri("/api?path=v1/health")
            .body(Body::empty())
            .unwrap();

        let rewritten = rewrite_vercel_api_path(request);
        assert_eq!(rewritten.uri().path(), "/api/v1/health");
    }

    #[tokio::test]
    async fn wait_until_runs_registered_work_without_waiting_for_shutdown() {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        wait_until(async move {
            let _ = sender.send(());
        });

        tokio::time::timeout(std::time::Duration::from_secs(1), receiver)
            .await
            .unwrap()
            .unwrap();
    }
}
