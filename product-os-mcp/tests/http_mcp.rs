//! HTTP MCP integration tests through product-os-server.

#![cfg(feature = "http")]

use std::net::TcpListener;

use product_os_async_executor::TokioExecutor;
use product_os_mcp::http::{register_routes, HttpMountConfig, McpHttpState};
use product_os_mcp::{ProductOSMcpConfig, ProductOSMcpServer, ProductOSMcpServerBuilder};
use product_os_server::{ProductOSServer, ServerConfig};
use serde_json::{json, Value};
use tokio::runtime::Handle;

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().unwrap().port()
}

fn modern_params(params: Value) -> Value {
    let mut params = params.as_object().cloned().unwrap_or_default();
    params.insert(
        "_meta".into(),
        json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": {"name":"http-test-client","version":"1"},
            "io.modelcontextprotocol/clientCapabilities": {}
        }),
    );
    Value::Object(params)
}

fn modern_request(id: Option<u64>, method: &str, params: Value) -> Value {
    let mut request = json!({"jsonrpc":"2.0","method":method,"params":modern_params(params)});
    if let Some(id) = id {
        request["id"] = json!(id);
    }
    request
}

fn modern_headers(request: product_os_request::http_client::HttpRequestBuilder, method: &str) -> product_os_request::http_client::HttpRequestBuilder {
    request
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", method)
        .header("Accept", "application/json, text/event-stream")
}

async fn start_server(
    port: u16,
    state: McpHttpState,
    mount: &HttpMountConfig,
) -> ProductOSServer<McpHttpState, TokioExecutor, Handle> {
    let mut config = ServerConfig::new();
    config.network.port = port;
    config.network.host = "127.0.0.1".into();
    config.network.secure = false;
    config.network.protocol = "http".into();

    let mut server: ProductOSServer<McpHttpState, TokioExecutor, Handle> =
        ProductOSServer::new_with_state_with_config(config, state);
    register_routes(&mut server, mount);
    server
        .create_http_server(false, false, Some(port), None, false)
        .await
        .expect("start http server");
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    server
}

#[tokio::test(flavor = "multi_thread")]
async fn http_mcp_rejects_missing_bearer_token() {
    let port = free_port();
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("http-test"))
        .build()
        .await
        .unwrap();
    let mut mount = HttpMountConfig::default();
    mount.bearer_token = Some("secret-token".into());
    let state = McpHttpState::new(ProductOSMcpServer::from_built(built), mount.clone());
    let _server = start_server(port, state, &mount).await;

    let resp = product_os_request::http_client::HttpClient::new()
        .post(format!("http://127.0.0.1:{port}/mcp"))
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"ping","params":{}}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn streamable_http_returns_direct_modern_json_rpc() {
    let port = free_port();
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("http-test"))
        .build()
        .await
        .unwrap();
    let mcp = ProductOSMcpServer::from_built(built);

    let mut mount = HttpMountConfig::default();
    mount.bearer_token = Some("secret-token".into());
    let state = McpHttpState::new(mcp, mount.clone());
    let _server = start_server(port, state, &mount).await;

    let client = product_os_request::http_client::HttpClient::new();
    let request = modern_request(Some(2), "server/discover", json!({}));
    let resp = modern_headers(
        client.post(format!("http://127.0.0.1:{port}/mcp")),
        "server/discover",
    )
    .header("Authorization", "Bearer secret-token")
    .json(&request)
    .send()
    .await
    .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["result"]["resultType"], "complete");
    assert_eq!(body["result"]["supportedVersions"], json!(["2026-07-28"]));
    assert_eq!(
        body["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "http-test"
    );
    assert!(body.get("notifications").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn http_mcp_notification_drain_still_works() {
    let port = free_port();
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("http-test"))
        .build()
        .await
        .unwrap();
    let mcp = ProductOSMcpServer::from_built(built);
    let mut mount = HttpMountConfig::default();
    mount.bearer_token = Some("secret-token".into());
    let state = McpHttpState::new(mcp, mount.clone());
    let _server = start_server(port, state, &mount).await;

    let client = product_os_request::http_client::HttpClient::new();
    let request = modern_request(Some(3), "notifications/drain", json!({}));
    let resp = modern_headers(
        client.post(format!("http://127.0.0.1:{port}/mcp")),
        "notifications/drain",
    )
    .header("Authorization", "Bearer secret-token")
    .json(&request)
    .send()
    .await
    .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert!(body.pointer("/result/notifications").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn http_mcp_sse_streams_live_notifications() {
    let port = free_port();
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("http-sse-test"))
        .build()
        .await
        .unwrap();
    let mcp = ProductOSMcpServer::from_built(built);
    let mut mount = HttpMountConfig::default();
    mount.bearer_token = Some("secret-token".into());
    let state = McpHttpState::new(mcp, mount.clone());
    let mcp_ref = state.mcp.clone();
    let _server = start_server(port, state, &mount).await;

    let client = product_os_request::http_client::HttpClient::new();
    let mut sse = client
        .get(format!("http://127.0.0.1:{port}/mcp/events"))
        .header("Authorization", "Bearer secret-token")
        .header("Accept", "text/event-stream")
        .send()
        .await
        .unwrap();
    assert_eq!(sse.status(), 200);
    assert!(sse
        .headers()
        .get(product_os_request::http_client::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .contains("text/event-stream"));

    mcp_ref.built().extensions.bump_revision();
    let chunk = sse
        .chunk()
        .await
        .expect("sse body")
        .expect("first sse chunk");
    let body = String::from_utf8_lossy(&chunk);
    assert!(body.contains("notifications/tools/list_changed"));
}

#[tokio::test(flavor = "multi_thread")]
async fn streamable_http_accepts_notifications_without_a_response_body() {
    let port = free_port();
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("http-test"))
        .build()
        .await
        .unwrap();
    let mount = HttpMountConfig::default();
    let state = McpHttpState::new(ProductOSMcpServer::from_built(built), mount.clone());
    let _server = start_server(port, state, &mount).await;

    let request = modern_request(None, "notifications/initialized", json!({}));
    let resp = modern_headers(
        product_os_request::http_client::HttpClient::new()
            .post(format!("http://127.0.0.1:{port}/mcp")),
        "notifications/initialized",
    )
    .json(&request)
    .send()
    .await
    .unwrap();
    assert_eq!(resp.status(), 202);
    assert!(resp.bytes().await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn streamable_http_rejects_the_removed_get_stream_endpoint() {
    let port = free_port();
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("http-test"))
        .build()
        .await
        .unwrap();
    let mount = HttpMountConfig::default();
    let state = McpHttpState::new(ProductOSMcpServer::from_built(built), mount.clone());
    let _server = start_server(port, state, &mount).await;

    let response = product_os_request::http_client::HttpClient::new()
        .get(format!("http://127.0.0.1:{port}/mcp"))
        .header("Accept", "text/event-stream")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 405);
}

#[tokio::test(flavor = "multi_thread")]
async fn streamable_http_rejects_mismatched_protocol_headers() {
    let port = free_port();
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("http-test"))
        .build()
        .await
        .unwrap();
    let mount = HttpMountConfig::default();
    let state = McpHttpState::new(ProductOSMcpServer::from_built(built), mount.clone());
    let _server = start_server(port, state, &mount).await;

    let request = modern_request(Some(5), "server/discover", json!({}));
    let response = product_os_request::http_client::HttpClient::new()
        .post(format!("http://127.0.0.1:{port}/mcp"))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2025-11-25")
        .header("Mcp-Method", "server/discover")
        .json(&request)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], -32020);
}

#[tokio::test(flavor = "multi_thread")]
async fn streamable_http_rejects_unapproved_origins() {
    let port = free_port();
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("http-test"))
        .build()
        .await
        .unwrap();
    let mount = HttpMountConfig::default();
    let state = McpHttpState::new(ProductOSMcpServer::from_built(built), mount.clone());
    let _server = start_server(port, state, &mount).await;

    let request = modern_request(Some(6), "server/discover", json!({}));
    let response = modern_headers(
        product_os_request::http_client::HttpClient::new()
            .post(format!("http://127.0.0.1:{port}/mcp")),
        "server/discover",
    )
    .header("Origin", "https://unapproved.example")
    .json(&request)
    .send()
    .await
    .unwrap();
    assert_eq!(response.status(), 403);
}

#[cfg(feature = "http-jwt")]
#[tokio::test(flavor = "multi_thread")]
async fn http_mcp_accepts_hs256_jwt_bearer() {
    use product_os_mcp::http::JwtHs256Authorizer;
    use product_os_security::{EmptyClaims, JWTGenerator, RNG};
    use rand::rngs::StdRng;
    use rand::SeedableRng;
    use std::sync::Arc;

    let port = free_port();
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("http-jwt-test"))
        .build()
        .await
        .unwrap();
    let mcp = ProductOSMcpServer::from_built(built);
    let mount = HttpMountConfig::default();
    let secret = b"integration-test-jwt-secret-key";
    let mut generator = JWTGenerator::new(
        None,
        None,
        "product-os-mcp".into(),
        3600,
        "mcp-clients".into(),
        16,
    );
    let (token, _) = generator
        .jwt_auth::<EmptyClaims>(
            "test-service".into(),
            None,
            None,
            Some(EmptyClaims::default()),
            None,
            secret,
            None,
            Some(RNG::Std(StdRng::from_entropy())),
        )
        .expect("jwt");
    let state = McpHttpState::new(mcp, mount.clone())
        .with_authorizer(Arc::new(JwtHs256Authorizer::new(secret.to_vec())));
    let _server = start_server(port, state, &mount).await;

    let request = modern_request(Some(4), "server/discover", json!({}));
    let resp = modern_headers(
        product_os_request::http_client::HttpClient::new()
            .post(format!("http://127.0.0.1:{port}/mcp")),
        "server/discover",
    )
    .header("Authorization", format!("Bearer {token}"))
    .json(&request)
    .send()
    .await
    .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["result"]["resultType"], "complete");
}
