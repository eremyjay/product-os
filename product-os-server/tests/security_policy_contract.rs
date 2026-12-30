#![cfg(all(feature = "core", feature = "executor_tokio", feature = "tower-compat"))]

use product_os_async_executor::TokioExecutor;
use product_os_router::shared::{Body, Request, RequestBuilder, ResponseBuilder};
use product_os_router::{ProductOSRouter, ServiceExt, StatusCode};
#[cfg(feature = "tower-csrf")]
use product_os_server::CsrfToken;
use product_os_server::{ProductOSServer, ServerConfig};

async fn request() -> Request {
    RequestBuilder::new().uri("/").body(Body::empty()).unwrap()
}

#[tokio::test]
async fn invalid_security_configuration_fails_before_startup() {
    let mut config = ServerConfig::new();
    config.security = Some(serde_json::json!("invalid"));
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    let error = server.start(false).await.unwrap_err();
    assert!(error.to_string().contains("Invalid security configuration"));
}

#[tokio::test]
async fn updates_apply_to_cloned_and_replaced_routers() {
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(ServerConfig::new());
    server.get_router().add_get("/", || async { "ok" });
    let app = server.get_router().clone().into_service();

    let response = app.clone().oneshot(request().await).await.unwrap();
    assert!(!response.headers().contains_key("x-content-type-options"));

    let mut config = server.get_config().clone();
    config.security = Some(serde_json::json!({"enable": true, "csrf": false}));
    server.update_config(config);
    let response = app.clone().oneshot(request().await).await.unwrap();
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");

    let mut replacement = ProductOSRouter::new();
    replacement.add_get("/", || async { "replacement" });
    server.set_router(replacement);
    let replacement = server.get_router().clone().into_service();
    let response = replacement.clone().oneshot(request().await).await.unwrap();
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");

    let mut config = server.get_config().clone();
    config.security = Some(serde_json::json!("invalid"));
    server.update_config(config);
    let response = app.oneshot(request().await).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    for name in [
        "content-security-policy",
        "cross-origin-embedder-policy",
        "cross-origin-opener-policy",
        "referrer-policy",
        "strict-transport-security",
        "x-content-type-options",
        "x-powered-by",
    ] {
        assert!(
            !response.headers().contains_key(name),
            "invalid security configuration applied {name}"
        );
    }
    let response = replacement.oneshot(request().await).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn security_headers_cover_error_and_upgrade_responses_without_leaking_hsts_to_http() {
    let mut config = ServerConfig::new();
    config.security = Some(serde_json::json!({"enable": true, "csrf": false}));
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);
    server
        .get_router()
        .add_get("/failure", || async { StatusCode::INTERNAL_SERVER_ERROR });
    server.get_router().add_get("/upgrade", || async {
        ResponseBuilder::new()
            .status(StatusCode::SWITCHING_PROTOCOLS)
            .body(Body::empty())
            .unwrap()
    });
    let app = server.get_router().clone().into_service();

    for (method, path, expected) in [
        ("GET", "/failure", StatusCode::INTERNAL_SERVER_ERROR),
        ("GET", "/missing", StatusCode::NOT_FOUND),
        ("POST", "/failure", StatusCode::METHOD_NOT_ALLOWED),
        ("GET", "/upgrade", StatusCode::SWITCHING_PROTOCOLS),
    ] {
        let response = app
            .clone()
            .oneshot(
                RequestBuilder::new()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{method} {path}");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        assert_eq!(
            response.headers()["referrer-policy"],
            "strict-origin-when-cross-origin"
        );
        assert!(!response.headers().contains_key("strict-transport-security"));
    }

    let mut config = server.get_config().clone();
    config.network.secure = true;
    server.update_config(config);
    let response = app
        .oneshot(
            RequestBuilder::new()
                .uri("/failure")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response.headers()["strict-transport-security"],
        "max-age=86400; includeSubDomains; preload"
    );
}

#[cfg(feature = "tower-csrf")]
#[tokio::test]
async fn configured_csrf_is_available_on_late_routes() {
    async fn form(token: CsrfToken) -> (CsrfToken, String) {
        let value = token.authenticity_token().unwrap();
        (token, value)
    }
    let mut config = ServerConfig::new();
    config.security = Some(serde_json::json!({"enable": true, "csrf": true}));
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);
    server.get_router().add_get("/", form);
    let response = server
        .get_router()
        .clone()
        .into_service()
        .oneshot(request().await)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers().contains_key("set-cookie"));
}
