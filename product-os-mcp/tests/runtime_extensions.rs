//! Runtime extension loading, mounts, and handler integration tests.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use product_os_jsonrpc::{dispatch, JsonRpcId, JsonRpcMessage};
use product_os_mcp::{
    build_info::BuildInfo,
    composition::ProductOSMcpServerBuilder,
    config::{ClientProfile, ProductOSMcpConfig},
    governance::GovernedMcpRuntime,
    runtime_extensions::{load_manifest, register_manifest, RuntimeExtensionsSettings, SCHEMA_V1},
    server::McpRouter,
    BuiltMcpServer, McpBaseServerConfig,
};
use serde_json::{json, Value};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn process_manifest_path() -> PathBuf {
    manifest_dir().join("tests/fixtures/extensions/minimal-process/manifest.json")
}

fn mounted_docs_manifest_path() -> PathBuf {
    manifest_dir().join("tests/fixtures/extensions/mounted-docs/manifest.json")
}

async fn server_with_extensions(settings: RuntimeExtensionsSettings) -> Arc<BuiltMcpServer> {
    server_with_extensions_and_log_trace(settings, product_os_log_trace::LogTrace::noop()).await
}

async fn server_with_extensions_and_log_trace(
    settings: RuntimeExtensionsSettings,
    log_trace: product_os_log_trace::LogTrace,
) -> Arc<BuiltMcpServer> {
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig {
        name: "test-ext".into(),
        version: None,
        instructions: Some("test".into()),
        protocol_version: "2025-06-18".into(),
        client_profile: ClientProfile::Cursor,
        disabled_tools: vec![],
    })
    .runtime_extensions(settings)
    .log_trace(log_trace)
    .build()
    .await
    .unwrap();
    Arc::new(built)
}

struct RouterAdapter(Arc<BuiltMcpServer>);

impl product_os_jsonrpc::JsonRpcHandler for RouterAdapter {
    fn handle(
        &self,
        method: &str,
        params: Option<Value>,
        id: Option<&JsonRpcId>,
    ) -> product_os_jsonrpc::Result<product_os_jsonrpc::HandlerOutcome> {
        let router = McpRouter::new(
            self.0.clone(),
            GovernedMcpRuntime::default(),
            BuildInfo::from_env(),
        );
        router.handle(method, params, id)
    }
}

async fn rpc(server: &Arc<BuiltMcpServer>, method: &str, params: Value) -> Value {
    let adapter = RouterAdapter(server.clone());
    let msg = JsonRpcMessage::Request {
        id: JsonRpcId::Number(1),
        method: method.into(),
        params: Some(params),
    };
    let resp = dispatch(&adapter, msg).unwrap().expect("response envelope");
    resp.get("result").cloned().unwrap_or(Value::Null)
}

#[test]
fn manifest_rejects_unknown_schema_version() {
    let raw = json!({
        "schemaVersion": "product-os-mcp.extension.v99",
        "moduleId": "bad",
        "version": "0.1.0"
    });
    let manifest: product_os_mcp::ExtensionManifest = serde_json::from_value(raw).unwrap();
    assert!(manifest.validate().is_err());
}

#[test]
fn manifest_rejects_duplicate_tools() {
    let raw = json!({
        "schemaVersion": SCHEMA_V1,
        "moduleId": "dup",
        "version": "0.1.0",
        "tools": [
            {"name":"a","description":"d","inputSchema":{"type":"object"},"handler":{"type":"process","command":"true","args":[]}},
            {"name":"a","description":"d","inputSchema":{"type":"object"},"handler":{"type":"process","command":"true","args":[]}}
        ]
    });
    let manifest: product_os_mcp::ExtensionManifest = serde_json::from_value(raw).unwrap();
    assert!(manifest.validate().is_err());
}

#[test]
fn manifest_rejects_dotted_tool_names() {
    let raw = json!({
        "schemaVersion": SCHEMA_V1,
        "moduleId": "dotted",
        "version": "0.1.0",
        "tools": [
            {"name":"my.tool","description":"d","inputSchema":{"type":"object"},"handler":{"type":"process","command":"true","args":[]}}
        ]
    });
    let manifest: product_os_mcp::ExtensionManifest = serde_json::from_value(raw).unwrap();
    let err = manifest.validate().unwrap_err().to_string();
    assert!(
        err.contains("must not contain '.'"),
        "unexpected error: {err}"
    );
    assert!(
        err.contains("my_tool"),
        "error should suggest underscore form: {err}"
    );
}

#[test]
fn mount_path_rejects_traversal() {
    use product_os_mcp::runtime_extensions::resolve_mount_path;
    let dir = manifest_dir();
    assert!(resolve_mount_path(&dir, &[], Path::new("../Cargo.toml")).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn mounted_docs_resource_readable() {
    let settings = RuntimeExtensionsSettings {
        manifests: vec![mounted_docs_manifest_path()],
        dirs: vec![],
    };
    let server = server_with_extensions(settings).await;
    let result = rpc(
        &server,
        "resources/read",
        json!({"uri": "docs://mounted-docs/readme"}),
    )
    .await;
    let text = result["contents"][0]["text"].as_str().unwrap();
    assert!(text.contains("Mounted Docs Fixture"));
}

#[tokio::test(flavor = "multi_thread")]
async fn mounted_docs_search_finds_extension() {
    let settings = RuntimeExtensionsSettings {
        manifests: vec![mounted_docs_manifest_path()],
        dirs: vec![],
    };
    let server = server_with_extensions(settings).await;
    let result = rpc(
        &server,
        "tools/call",
        json!({"name":"server.docs.search","arguments":{"query":"mounted-docs"}}),
    )
    .await;
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("mounted-docs") || text.contains("Mounted"));
}

#[tokio::test(flavor = "multi_thread")]
async fn process_tool_round_trip() {
    let settings = RuntimeExtensionsSettings {
        manifests: vec![process_manifest_path()],
        dirs: vec![],
    };
    let server = server_with_extensions(settings).await;
    let list = rpc(&server, "tools/list", json!({})).await;
    let names: Vec<String> = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t.get("name").and_then(|n| n.as_str()).map(str::to_string))
        .collect();
    assert!(names.iter().any(|n| n == "fixture_process_echo"));

    let result = rpc(
        &server,
        "tools/call",
        json!({"name":"fixture_process_echo","arguments":{"query":"hello"}}),
    )
    .await;
    assert_eq!(result["isError"], false);
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("echo: hello"));
}

#[tokio::test(flavor = "multi_thread")]
async fn http_tool_round_trip() {
    let url = start_http_fixture();
    let dir = tempfile::tempdir().unwrap();
    let manifest_path = dir.path().join("manifest.json");
    let manifest = json!({
        "schemaVersion": SCHEMA_V1,
        "moduleId": "test-http",
        "version": "0.1.0",
        "tools": [{
            "name": "fixture_http_echo",
            "description": "Echo through a local HTTP handler.",
            "inputSchema": {
                "type": "object",
                "properties": {"query": {"type": "string"}},
                "required": ["query"]
            },
            "handler": {
                "type": "http",
                "url": url,
                "timeoutSecs": 5
            }
        }]
    });
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let settings = RuntimeExtensionsSettings {
        manifests: vec![manifest_path],
        dirs: vec![],
    };
    let server = server_with_extensions(settings).await;
    let result = rpc(
        &server,
        "tools/call",
        json!({"name":"fixture_http_echo","arguments":{"query":"hello-http"}}),
    )
    .await;
    assert_eq!(result["isError"], false);
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("hello-http"));
}

#[tokio::test(flavor = "multi_thread")]
async fn manifest_prompt_rendered() {
    let settings = RuntimeExtensionsSettings {
        manifests: vec![mounted_docs_manifest_path()],
        dirs: vec![],
    };
    let server = server_with_extensions(settings).await;
    let result = rpc(
        &server,
        "prompts/get",
        json!({"name":"mounted_docs_greeting","arguments":{"module":"mounted-docs"}}),
    )
    .await;
    let text = result["messages"][0]["content"]["text"].as_str().unwrap();
    assert!(text.contains("mounted-docs"));
}

#[test]
fn base_config_loads_and_discovers_manifests() {
    let path = manifest_dir().join("tests/fixtures/mcp-base.config.json");
    let (config, _) = McpBaseServerConfig::load_from_file(&path).unwrap();
    let manifests = config.extensions.discover_manifests().unwrap();
    assert!(manifests.len() >= 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn register_manifest_directly() {
    let (manifest, dir) = load_manifest(&mounted_docs_manifest_path()).unwrap();
    let mut registry = product_os_mcp::McpRegistry::new();
    register_manifest(&mut registry, &manifest, &dir).unwrap();
    let resources = registry.list_resources();
    assert!(resources
        .iter()
        .any(|r| r.uri == "docs://mounted-docs/readme"));
}

fn fixture_child_bin() -> PathBuf {
    if let Ok(p) = std::env::var("CARGO_BIN_EXE_mcp_fixture_child") {
        return p.into();
    }
    manifest_dir().join("target/release/mcp-fixture-child")
}

fn start_http_fixture() -> String {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0_u8; 8192];
        let n = stream.read(&mut buf).unwrap_or(0);
        let request = String::from_utf8_lossy(&buf[..n]);
        let query = if request.contains("hello-http") {
            "hello-http"
        } else {
            "missing"
        };
        let body = serde_json::json!({
            "content": [{"type": "text", "text": format!("http echo: {query}")}],
            "isError": false
        })
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
    });
    format!("http://{addr}/tool")
}

#[derive(Default)]
struct Capture(std::sync::Mutex<Vec<(String, Vec<(String, String)>)>>);
impl product_os_log_trace::EventHook for Capture {
    fn emit(
        &self,
        event: &product_os_log_trace::Event<'_>,
    ) -> Result<(), product_os_log_trace::EmitError> {
        event.validate().unwrap();
        self.0.lock().unwrap().push((
            event.descriptor.code.as_str().into(),
            event
                .fields
                .iter()
                .map(|field| {
                    (
                        field.key.into(),
                        match field.value {
                            product_os_log_trace::FieldValue::Code(value) => value.into(),
                            product_os_log_trace::FieldValue::Explanation(value) => {
                                value.as_str().into()
                            }
                            _ => String::new(),
                        },
                    )
                })
                .collect(),
        ));
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mcp_child_federation_round_trip() {
    let child_bin = fixture_child_bin();
    assert!(
        child_bin.exists(),
        "build mcp-fixture-child first: {}",
        child_bin.display()
    );
    let dir = tempfile::tempdir().unwrap();
    let manifest_path = dir.path().join("manifest.json");
    let manifest = json!({
        "schemaVersion": SCHEMA_V1,
        "moduleId": "test-child",
        "version": "0.1.0",
        "tools": [{
            "name": "fixture_import_child",
            "description": "Import child MCP tools.",
            "inputSchema": {"type":"object","properties":{}},
            "handler": {
                "type": "mcpChild",
                "command": child_bin.to_string_lossy(),
                "args": [],
                "serverId": "fixture-child"
            }
        }]
    });
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let settings = RuntimeExtensionsSettings {
        manifests: vec![manifest_path],
        dirs: vec![],
    };
    let capture = Box::leak(Box::new(Capture::default()));
    let server = server_with_extensions_and_log_trace(
        settings,
        product_os_log_trace::LogTrace::from_static(capture),
    )
    .await;
    let list = rpc(
        &server,
        "tools/list",
        json!({
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {
                    "extensions": {
                        "io.modelcontextprotocol/ui": {
                            "mimeTypes": ["text/html;profile=mcp-app"]
                        }
                    }
                }
            }
        }),
    )
    .await;
    let names: Vec<String> = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t.get("name").and_then(|n| n.as_str()).map(str::to_string))
        .collect();
    assert!(
        names.iter().any(|n| n == "mcp__fixture-child__echo"),
        "tool names: {names:?}"
    );

    let app_tool = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "mcp__fixture-child__echo")
        .unwrap();
    let public_uri = app_tool
        .pointer("/_meta/ui/resourceUri")
        .and_then(Value::as_str)
        .expect("federated tool retains its MCP Apps resource link");
    assert!(public_uri.starts_with("ui://product-os-mcp/"));
    let resources = rpc(&server, "resources/list", json!({})).await;
    assert!(resources["resources"]
        .as_array()
        .unwrap()
        .iter()
        .any(|resource| resource["uri"] == public_uri));
    let resource = rpc(&server, "resources/read", json!({"uri": public_uri})).await;
    assert_eq!(
        resource.pointer("/contents/0/mimeType"),
        Some(&json!("text/html;profile=mcp-app"))
    );
    assert!(resource
        .pointer("/contents/0/text")
        .and_then(Value::as_str)
        .unwrap()
        .contains("<main>Echo view</main>"));
    assert_eq!(
        resource.pointer("/contents/0/_meta/ui/prefersBorder"),
        Some(&json!(true))
    );

    let result = rpc(
        &server,
        "tools/call",
        json!({"name":"mcp__fixture-child__echo","arguments":{"message":"PRIVATE_TOOL_ARGUMENT"}}),
    )
    .await;
    assert_eq!(result["isError"], false);
    assert_eq!(result.pointer("/_meta/fixture"), Some(&json!("child")));
    let rows = capture.0.lock().unwrap();
    assert!(rows.iter().any(
        |(code, fields)| code == "product_os.jsonrpc.client.completed"
            && fields.contains(&("stage".into(), "child_spawn".into()))
    ));
    assert!(rows.iter().any(
        |(code, fields)| code == "product_os.jsonrpc.client.completed"
            && fields.contains(&("operation".into(), "tools_call".into()))
    ));
    assert!(rows
        .iter()
        .any(|(code, _)| code == "product_os.mcp.operation.completed"));
    assert!(!format!("{rows:?}").contains("PRIVATE_TOOL_ARGUMENT"));
}

#[test]
fn manifest_diagnostics_preserve_read_decode_validation_stages() {
    use product_os_mcp::runtime_extensions::load_manifest_with_log_trace;
    let dir = tempfile::tempdir().unwrap();
    for (body, reason, stage) in [
        (None, "manifest_missing", "manifest_read"),
        (
            Some(b"{\"PRIVATE_FIELD\": ".as_slice()),
            "manifest_truncated_json",
            "manifest_decode",
        ),
        (
            Some(b"{\"schemaVersion\":42}".as_slice()),
            "manifest_schema_mismatch",
            "manifest_decode",
        ),
        (
            Some(
                b"{\"schemaVersion\":\"PRIVATE_VERSION\",\"moduleId\":\"test\",\"version\":\"1\"}"
                    .as_slice(),
            ),
            "manifest_validation_failed",
            "manifest_validate",
        ),
        (
            Some(b"\xff".as_slice()),
            "manifest_invalid_encoding",
            "manifest_read",
        ),
    ] {
        let path = dir.path().join("PRIVATE_MANIFEST.json");
        if path.exists() {
            std::fs::remove_file(&path).unwrap();
        }
        if let Some(bytes) = body {
            std::fs::write(&path, bytes).unwrap();
        }
        let capture = Box::leak(Box::new(Capture::default()));
        assert!(load_manifest_with_log_trace(
            &path,
            &product_os_log_trace::LogTrace::from_static(capture)
        )
        .is_err());
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].1.contains(&("reason".into(), reason.into())));
        assert!(rows[0].1.contains(&("stage".into(), stage.into())));
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }
}
