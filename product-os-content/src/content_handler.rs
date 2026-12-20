//! Content handler module
//!
//! Provides HTTP route handlers for content delivery through the Product OS Router.

use crate::{ProductOSContentError, ProductOSContentPlatform};
use product_os_routing::shared::{
    Body, MethodRouter, Request, Response, ResponseBuilder, StatusCode,
};
use product_os_routing::ProductOSRouter;
use std::sync::Arc;

fn emit_content_error(platform: &ProductOSContentPlatform, error: &ProductOSContentError) {
    match error {
        ProductOSContentError::Failure(kind) => {
            crate::events::emit_known_failure(platform.log_trace(), "content_request", *kind);
        }
        ProductOSContentError::AuthenticationError(_) => {
            crate::events::emit_rejected(
                platform.log_trace(),
                "content_request",
                "authorization_denied",
            );
        }
        ProductOSContentError::DoesNotExist(_) => {
            crate::events::emit_rejected(platform.log_trace(), "content_request", "not_found");
        }
        ProductOSContentError::StorageFailure(error) => {
            crate::events::emit_store_failed(platform.log_trace(), "content_request", error);
        }
        ProductOSContentError::StoreError(_) => {
            crate::events::emit_failed(platform.log_trace(), "content_request", "store_error");
        }
        ProductOSContentError::ProcessingError(_) => {
            crate::events::emit_failed(platform.log_trace(), "content_request", "processing_error");
        }
    }
}

/// Registers content routes with the router
///
/// Sets up the content delivery endpoint, either as a fallback route or at a specific base path.
///
/// # Arguments
///
/// * `content_path` - Optional base path for content routes. If None, uses fallback routing.
/// * `router` - The router to register routes with
/// * `content_platform` - The content platform instance to handle requests
pub fn content_handler(
    content_path: Option<String>,
    router: &mut ProductOSRouter,
    content_platform: Arc<ProductOSContentPlatform>,
) {
    let route_platform = content_platform.clone();
    let route = MethodRouter::new().get(move |request: Request| {
        let platform = route_platform.clone();
        async move { generate_content_handler(platform, request).await }
    });
    match content_path {
        None => router.set_fallback(route),
        Some(base_path) => router.add_route(base_path.as_str(), route),
    }
}

/// Internal handler for content generation
///
/// Extracts the domain from the request, calls the platform's generate_content method,
/// and maps errors to appropriate HTTP error responses.
///
/// # Arguments
///
/// * `platform` - The content platform to use for generation
/// * `request` - The incoming HTTP request
///
/// # Returns
///
/// An HTTP response with the content or an error page
async fn generate_content_handler(
    platform: Arc<ProductOSContentPlatform>,
    request: Request,
) -> Response {
    let mut operation = crate::events::RequestOperation::new(platform.log_trace().clone());
    let response = generate_content_response(&platform, request, &mut operation).await;
    operation.response_ready(response.status().as_u16());
    response
}

async fn generate_content_response(
    platform: &Arc<ProductOSContentPlatform>,
    request: Request,
    operation: &mut crate::events::RequestOperation,
) -> Response {
    let uri = request.uri();
    match uri.host() {
        None => match request.headers().get("host") {
            None => {
                crate::events::emit_rejected(
                    platform.log_trace(),
                    "content_request",
                    "host_missing",
                );
                ResponseBuilder::default()
                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                    .body(Body::from(format!("Unknown host for {:?}", uri)))
                    .expect("Failed to build error response")
            }
            Some(h) => match h.to_str() {
                Ok(host_str) => {
                    let host_parts: Vec<&str> = host_str.split(":").collect();
                    match host_parts.first() {
                        Some(host) if !host.is_empty() => {
                            let domain = host.to_string();
                            operation.stage = "generate_content";
                            match platform.generate_content(request).await {
                                Ok(response) => response,
                                Err(e) => {
                                    emit_content_error(platform, &e);
                                    operation.stage = "error_response";
                                    match e {
                                        ProductOSContentError::Failure(kind)
                                            if kind.legacy_unauthorized() =>
                                        {
                                            platform
                                                .error_response(domain, StatusCode::UNAUTHORIZED)
                                                .await
                                        }
                                        ProductOSContentError::AuthenticationError(_) => {
                                            platform
                                                .error_response(domain, StatusCode::UNAUTHORIZED)
                                                .await
                                        }
                                        ProductOSContentError::Failure(
                                            crate::ContentFailureKind::TemplateMissing,
                                        )
                                        | ProductOSContentError::StoreError(_)
                                        | ProductOSContentError::StorageFailure(_) => {
                                            platform
                                                .error_response(
                                                    domain,
                                                    StatusCode::INTERNAL_SERVER_ERROR,
                                                )
                                                .await
                                        }
                                        _ => {
                                            platform
                                                .error_response(domain, StatusCode::NOT_FOUND)
                                                .await
                                        }
                                    }
                                }
                            }
                        }
                        _ => {
                            crate::events::emit_rejected(
                                platform.log_trace(),
                                "content_request",
                                "host_empty",
                            );
                            ResponseBuilder::default()
                                .status(StatusCode::INTERNAL_SERVER_ERROR)
                                .body(Body::from("Invalid host header: empty"))
                                .expect("Failed to build error response")
                        }
                    }
                }
                Err(_) => {
                    crate::events::emit_rejected(
                        platform.log_trace(),
                        "content_request",
                        "host_invalid_encoding",
                    );
                    ResponseBuilder::default()
                        .status(StatusCode::INTERNAL_SERVER_ERROR)
                        .body(Body::from("Invalid host header encoding"))
                        .expect("Failed to build error response")
                }
            },
        },
        Some(dom) => {
            let domain = dom.to_string();
            operation.stage = "generate_content";
            match platform.generate_content(request).await {
                Ok(response) => response,
                Err(e) => {
                    emit_content_error(platform, &e);
                    operation.stage = "error_response";
                    match e {
                        ProductOSContentError::Failure(kind) if kind.legacy_unauthorized() => {
                            platform
                                .error_response(domain, StatusCode::UNAUTHORIZED)
                                .await
                        }
                        ProductOSContentError::AuthenticationError(_) => {
                            platform
                                .error_response(domain, StatusCode::UNAUTHORIZED)
                                .await
                        }
                        ProductOSContentError::Failure(
                            crate::ContentFailureKind::TemplateMissing,
                        )
                        | ProductOSContentError::StoreError(_)
                        | ProductOSContentError::StorageFailure(_) => {
                            platform
                                .error_response(domain, StatusCode::INTERNAL_SERVER_ERROR)
                                .await
                        }
                        _ => platform.error_response(domain, StatusCode::NOT_FOUND).await,
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use product_os_routing::shared::RequestBuilder;
    #[tokio::test]
    async fn diagnostic_content_host_rejections_are_observable() {
        for (header, reason) in [
            (None, "host_missing"),
            (Some(&b"\xff"[..]), "host_invalid_encoding"),
            (Some(&b""[..]), "host_empty"),
        ] {
            let (store, trace, capture) = crate::events::tests::fixture();
            let platform = Arc::new(
                ProductOSContentPlatform::new(store, None, None, "/auth".into())
                    .with_log_trace(trace),
            );
            let mut builder = RequestBuilder::default().uri("/PRIVATE_PATH");
            if let Some(header) = header {
                builder = builder.header("host", header);
            }
            let response =
                generate_content_handler(platform, builder.body(Body::empty()).unwrap()).await;
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            let records = capture.0.lock().unwrap();
            assert_eq!(records.len(), 2);
            assert_eq!(records[1].0, crate::events::RESPONSE_FAILED.code.as_str());
            assert!(records[1]
                .1
                .iter()
                .any(|(k, v)| k == "status" && v == "500"));
            assert_eq!(records[0].0, crate::events::REQUEST_REJECTED.code.as_str());
            assert!(records[0]
                .1
                .iter()
                .any(|(k, v)| k == "reason" && v == reason));
            assert!(!format!("{records:?}").contains("PRIVATE_"));
        }
    }
    #[tokio::test]
    async fn diagnostic_content_missing_page_reports_actual_response() {
        let (store, trace, capture) = crate::events::tests::fixture();
        let platform = Arc::new(
            ProductOSContentPlatform::new(store, None, None, "/auth".into()).with_log_trace(trace),
        );
        let request = RequestBuilder::default()
            .uri("https://PRIVATE_HOST/PRIVATE_PATH")
            .body(Body::empty())
            .unwrap();
        let response = generate_content_handler(platform, request).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 3);
        assert_eq!(
            records[1].0,
            crate::events::ERROR_PAGE_DEFAULT.code.as_str()
        );
        assert_eq!(records[0].0, crate::events::REQUEST_REJECTED.code.as_str());
        assert_eq!(records[2].0, crate::events::RESPONSE_REJECTED.code.as_str());
        assert!(records[2]
            .1
            .iter()
            .any(|(k, v)| k == "status" && v == "404"));
        assert!(records[2]
            .1
            .iter()
            .any(|(k, v)| k == "stage" && v == "error_response"));
        assert!(records[2].1.iter().any(|(k, _)| k == "duration_ms"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[tokio::test]
    async fn diagnostic_content_response_guard_reports_only_observed_outcomes() {
        use std::{future::Future, task::Poll};
        let (_, trace, capture) = crate::events::tests::fixture();
        for status in [200, 302, 401, 503] {
            let mut operation = crate::events::RequestOperation::new(trace.clone());
            operation.stage = "generate_content";
            operation.response_ready(status);
        }
        let mut future = Box::pin(async {
            let mut operation = crate::events::RequestOperation::new(trace);
            operation.stage = "error_response";
            std::future::pending::<()>().await;
            operation.response_ready(200);
        });
        std::future::poll_fn(|cx| {
            assert!(future.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(future);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 5);
        for (record, descriptor) in records.iter().zip([
            &crate::events::RESPONSE_READY,
            &crate::events::RESPONSE_READY,
            &crate::events::RESPONSE_REJECTED,
            &crate::events::RESPONSE_FAILED,
            &crate::events::REQUEST_INTERRUPTED,
        ]) {
            assert_eq!(record.0, descriptor.code.as_str());
        }
        assert!(!records[4].1.iter().any(|(k, _)| k == "status"));
        assert!(records[4]
            .1
            .iter()
            .any(|(k, v)| k == "outcome" && v == "unconfirmed"));
        assert!(records[4]
            .1
            .iter()
            .any(|(k, v)| k == "stage" && v == "error_response"));
    }
}
