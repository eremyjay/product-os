use product_os_server::backend::{Http3Config, ServerConfig, TlsMode};

#[test]
fn defaults_and_legacy_configuration() {
    let defaults = Http3Config::default();
    assert!(!defaults.enabled);
    assert_eq!(defaults.alt_svc_max_age, 86_400);
    assert!(defaults.validate().is_ok());
    let mut json = serde_json::to_value(ServerConfig::new()).unwrap();
    let object = json.as_object_mut().unwrap();
    object.remove("http3");
    object.remove("tlsMode");
    let config: ServerConfig = serde_json::from_value(json).unwrap();
    assert!(!config.http3.enabled);
    assert_eq!(config.tls_mode, TlsMode::Quantum);
}

#[test]
fn invalid_limits_are_rejected() {
    let mut settings = Http3Config::default();
    settings.max_requests = 0;
    assert!(settings.validate().is_err());
    settings = Http3Config::default();
    settings.max_connections = usize::MAX;
    assert!(settings.validate().is_err());
    settings = Http3Config::default();
    settings.advertised_port = Some(0);
    assert!(settings.validate().is_err());
    settings = Http3Config::default();
    settings.max_request_body_bytes = Some(0);
    assert!(settings.validate().is_err());
    settings = Http3Config::default();
    settings.max_response_body_secs = Some(0);
    assert!(settings.validate().is_err());
}

#[cfg(all(
    feature = "core",
    feature = "executor_tokio",
    not(feature = "http3"),
    any(feature = "framework_axum", feature = "framework_flow")
))]
#[tokio::test]
async fn enabling_uncompiled_http3_fails_before_binding() {
    let mut config = ServerConfig::new();
    config.network.secure = true;
    config.network.protocol = "https".into();
    config.http3.enabled = true;
    let mut server: product_os_server::backend::ProductOSServer<
        (),
        product_os_async_executor::TokioExecutor,
        _,
    > = product_os_server::backend::ProductOSServer::new_with_config(config);
    assert!(server.start(false).await.is_err());
}
