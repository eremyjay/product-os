#![cfg(all(
    feature = "framework-flow",
    feature = "core",
    feature = "executor_tokio",
    not(any()),
    not(feature = "framework-axum")
))]

use product_os_async_executor::TokioExecutor;
use product_os_server::backend::{ProductOSServer, ServerConfig};

#[tokio::test]
#[cfg(not(any(feature = "csrf", feature = "tower-csrf")))]
async fn unsupported_csrf_is_rejected_before_binding() {
    let mut config = ServerConfig::new();
    config.security = Some(serde_json::json!({"enable": true, "csrf": true}));
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);
    let error = server.start(false).await.unwrap_err();
    assert!(error
        .to_string()
        .contains("CSRF token support is unavailable"));
}

#[tokio::test]
#[cfg(any(feature = "csrf", feature = "tower-csrf"))]
async fn pathway_csrf_configuration_is_accepted() {
    let mut config = ServerConfig::new();
    config.security = Some(serde_json::json!({"enable": true, "csrf": true}));
    let server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
    assert!(server.get_config().security.is_some());
}

#[tokio::test]
async fn invalid_security_configuration_is_rejected() {
    let mut config = ServerConfig::new();
    config.security = Some(serde_json::json!("invalid"));
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);
    let error = server.start(false).await.unwrap_err();
    assert!(error.to_string().contains("Invalid security configuration"));
}
