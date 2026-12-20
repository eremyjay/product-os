//! MCP Apps extension contract coverage.

use async_trait::async_trait;
use product_os_jsonrpc::{dispatch_full, JsonRpcId, JsonRpcMessage};
use product_os_mcp::{
    build_info::BuildInfo,
    composition::{McpManifest, McpModule, ProductOSMcpServerBuilder},
    protocol::{
        apps::{
            McpAppsCsp, McpAppsResource, McpAppsResourceUiMetadata, McpAppsToolUiMetadata,
            McpAppsToolVisibility, MCP_APPS_EXTENSION_ID, MCP_APPS_HTML_MIME_TYPE,
        },
        resources::ResourceContents,
        tools::{ToolCallResult, ToolDefinition},
    },
    registry::{McpRegistry, McpRequestContext, RegisteredTool, ToolHandler},
    server::McpRouter,
    BuiltMcpServer, GovernedMcpRuntime, McpResponseBuilder, ProductOSMcpConfig, ProductOSMcpError,
};
use serde_json::{json, Map, Value};
use std::sync::Arc;

const VIEW_URI: &str = "ui://product-os/example/view";

struct ExampleModule;

#[async_trait]
impl McpModule for ExampleModule {
    fn manifest(&self) -> McpManifest {
        McpManifest {
            module_id: "example-app".into(),
            version: "1.0.0".into(),
            dependencies: vec![],
        }
    }

    async fn register(&self, registry: &mut McpRegistry) -> product_os_mcp::Result<()> {
        registry.register_mcp_app_resource(
            McpAppsResource::new(
                VIEW_URI,
                "Example view",
                "<!doctype html><html><body><main id=\"app\"></main></body></html>",
            )
            .with_description("A small interactive MCP App view.")
            .with_ui_metadata(McpAppsResourceUiMetadata {
                csp: Some(McpAppsCsp {
                    connect_domains: vec!["https://api.example.test".into()],
                    ..McpAppsCsp::default()
                }),
                prefers_border: Some(true),
                ..McpAppsResourceUiMetadata::default()
            }),
        )?;

        registry.register_tool_with_mcp_app_ui(
            RegisteredTool {
                definition: ToolDefinition {
                    name: "example_data".into(),
                    title: Some("Example data".into()),
                    description: "Return example data for the view.".into(),
                    input_schema: json!({"type":"object"}),
                    output_schema: Some(json!({"type":"object"})),
                    annotations: None,
                    meta: None,
                },
                handler: Arc::new(ExampleTool),
            },
            McpAppsToolUiMetadata::new(VIEW_URI).with_visibility(vec![
                McpAppsToolVisibility::Model,
                McpAppsToolVisibility::App,
            ]),
        )?;

        registry.register_tool_with_mcp_app_ui(
            RegisteredTool {
                definition: ToolDefinition {
                    name: "example_refresh".into(),
                    title: Some("Refresh example view".into()),
                    description: "Refresh view data without exposing a model tool.".into(),
                    input_schema: json!({"type":"object"}),
                    output_schema: Some(json!({"type":"object"})),
                    annotations: None,
                    meta: None,
                },
                handler: Arc::new(ExampleTool),
            },
            McpAppsToolUiMetadata::new(VIEW_URI).with_visibility(vec![McpAppsToolVisibility::App]),
        )
    }
}

struct ExampleTool;

#[async_trait]
impl ToolHandler for ExampleTool {
    async fn call(
        &self,
        _args: Map<String, Value>,
        ctx: &McpRequestContext,
    ) -> product_os_mcp::Result<ToolCallResult> {
        let mut result = McpResponseBuilder::success_json(&json!({
            "message": "Hello from the MCP App",
            "mcpAppsAdvertised": ctx.supports_mcp_apps(),
        }));
        result.meta = Some(Map::from_iter([("traceId".into(), json!("example-trace"))]));
        Ok(result)
    }
}

async fn app_server() -> Arc<BuiltMcpServer> {
    Arc::new(
        ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("mcp-apps-test"))
            .module(Arc::new(ExampleModule))
            .build()
            .await
            .unwrap(),
    )
}

fn rpc(router: &McpRouter, id: u64, method: &str, params: Value) -> Value {
    dispatch_full(
        router,
        JsonRpcMessage::Request {
            id: JsonRpcId::Number(id),
            method: method.into(),
            params: Some(params),
        },
    )
    .unwrap()
    .response
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn mcp_apps_metadata_resource_and_tool_result_follow_the_extension_contract() {
    let router = McpRouter::new(
        app_server().await,
        GovernedMcpRuntime::default(),
        BuildInfo::from_env(),
    );
    rpc(
        &router,
        1,
        "initialize",
        json!({
            "protocolVersion":"2025-11-25",
            "clientInfo":{"name":"generic-test-host","version":"1"},
            "capabilities":{"extensions":{
                (MCP_APPS_EXTENSION_ID):{"mimeTypes":[MCP_APPS_HTML_MIME_TYPE]}
            }}
        }),
    );

    let tools = rpc(&router, 2, "tools/list", json!({}));
    let tool = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "example_data")
        .unwrap();
    assert_eq!(
        tool.pointer("/_meta/ui/resourceUri"),
        Some(&json!(VIEW_URI))
    );
    assert_eq!(
        tool.pointer("/_meta/ui/visibility"),
        Some(&json!(["model", "app"]))
    );
    let app_only_tool = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "example_refresh")
        .unwrap();
    assert_eq!(
        app_only_tool.pointer("/_meta/ui/visibility"),
        Some(&json!(["app"]))
    );

    let resource = rpc(&router, 3, "resources/read", json!({"uri": VIEW_URI}));
    let content = &resource["result"]["contents"][0];
    assert_eq!(content["mimeType"], MCP_APPS_HTML_MIME_TYPE);
    assert!(content["text"].as_str().unwrap().contains("<main"));
    assert_eq!(
        content.pointer("/_meta/ui/csp/connectDomains"),
        Some(&json!(["https://api.example.test"]))
    );
    assert_eq!(
        content.pointer("/_meta/ui/prefersBorder"),
        Some(&json!(true))
    );

    let called = rpc(
        &router,
        4,
        "tools/call",
        json!({"name":"example_data","arguments":{}}),
    );
    assert_eq!(
        called.pointer("/result/structuredContent/mcpAppsAdvertised"),
        Some(&json!(true))
    );
    assert_eq!(
        called.pointer("/result/_meta/traceId"),
        Some(&json!("example-trace"))
    );
    assert!(called.pointer("/result/content/0/text").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn non_apps_clients_keep_a_readable_tool_fallback() {
    let router = McpRouter::new(
        app_server().await,
        GovernedMcpRuntime::default(),
        BuildInfo::from_env(),
    );
    rpc(
        &router,
        1,
        "initialize",
        json!({"protocolVersion":"2025-11-25","capabilities":{}}),
    );
    let tools = rpc(&router, 2, "tools/list", json!({}));
    let app_tool = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "example_data")
        .unwrap();
    assert!(app_tool.get("_meta").is_none());
    assert!(!tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["name"] == "example_refresh"));
    let called = rpc(
        &router,
        3,
        "tools/call",
        json!({"name":"example_data","arguments":{}}),
    );
    assert_eq!(
        called.pointer("/result/structuredContent/mcpAppsAdvertised"),
        Some(&json!(false))
    );
    assert!(called.pointer("/result/content/0/text").is_some());
    let app_only_call = rpc(
        &router,
        4,
        "tools/call",
        json!({"name":"example_refresh","arguments":{}}),
    );
    assert_eq!(app_only_call["error"]["code"], -32602);
}

#[tokio::test(flavor = "multi_thread")]
async fn modern_requests_carry_mcp_apps_capabilities_and_standard_result_metadata() {
    let router = McpRouter::new(
        app_server().await,
        GovernedMcpRuntime::default(),
        BuildInfo::from_env(),
    );
    let request_meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name":"generic-test-host","version":"1"},
        "io.modelcontextprotocol/clientCapabilities": {
            "extensions": {
                (MCP_APPS_EXTENSION_ID): {"mimeTypes":[MCP_APPS_HTML_MIME_TYPE]}
            }
        }
    });
    let discovered = rpc(
        &router,
        1,
        "server/discover",
        json!({"_meta": request_meta}),
    );
    assert_eq!(discovered["result"]["resultType"], "complete");
    assert_eq!(
        discovered["result"]["supportedVersions"],
        json!(["2026-07-28"])
    );
    assert_eq!(
        discovered["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "mcp-apps-test"
    );

    let listed = rpc(&router, 4, "tools/list", json!({"_meta": request_meta}));
    assert!(listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["name"] == "example_refresh"));

    let called = rpc(
        &router,
        2,
        "tools/call",
        json!({
            "name":"example_data",
            "arguments":{},
            "_meta": request_meta
        }),
    );
    assert_eq!(
        called.pointer("/result/structuredContent/mcpAppsAdvertised"),
        Some(&json!(true))
    );
    assert_eq!(called["result"]["resultType"], "complete");
    assert!(called["result"]["_meta"]["io.modelcontextprotocol/serverInfo"].is_object());

    let missing_capability_metadata = rpc(
        &router,
        3,
        "tools/list",
        json!({"_meta": {
            "io.modelcontextprotocol/protocolVersion": "2026-07-28"
        }}),
    );
    assert_eq!(missing_capability_metadata["error"]["code"], -32602);
}

#[tokio::test]
async fn extension_manifest_mounts_and_links_an_mcp_app_resource() {
    let manifest_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/extensions/mcp-app/manifest.json");
    let (manifest, directory) =
        product_os_mcp::runtime_extensions::load_manifest(&manifest_path).unwrap();
    let mut registry = McpRegistry::new();
    product_os_mcp::runtime_extensions::register_manifest(&mut registry, &manifest, &directory)
        .unwrap();

    let tool = registry
        .list_tools(&[])
        .into_iter()
        .find(|tool| tool.name == "example_view_data")
        .unwrap();
    assert_eq!(
        tool.meta
            .as_ref()
            .and_then(|meta| meta.get("ui"))
            .and_then(|ui| ui.get("resourceUri"))
            .and_then(Value::as_str),
        Some("ui://example-mcp-app/view")
    );

    let contents = registry
        .get_resource("ui://example-mcp-app/view")
        .unwrap()
        .handler
        .read("ui://example-mcp-app/view", &McpRequestContext::default())
        .await
        .unwrap();
    assert_eq!(
        contents[0].mime_type.as_deref(),
        Some(MCP_APPS_HTML_MIME_TYPE)
    );
    assert!(contents[0]
        .text
        .as_deref()
        .unwrap()
        .contains("<main id=\"app\">"));
    assert_eq!(
        contents[0]
            .meta
            .as_ref()
            .and_then(|meta| meta.get("ui"))
            .and_then(|ui| ui.get("prefersBorder")),
        Some(&json!(true))
    );
}

#[test]
fn manifest_rejects_unmounted_mcp_app_tool_resources() {
    let raw = json!({
        "schemaVersion":"product-os-mcp.extension.v1",
        "moduleId":"invalid-app",
        "version":"0.1.0",
        "tools":[{
            "name":"invalid_app",
            "description":"References a missing UI resource.",
            "inputSchema":{"type":"object"},
            "_meta":{"ui":{"resourceUri":"ui://invalid/missing"}},
            "handler":{"type":"process","command":"true"}
        }]
    });
    let manifest: product_os_mcp::ExtensionManifest = serde_json::from_value(raw).unwrap();
    assert!(manifest.validate().is_err());
}

#[test]
fn app_resource_registration_rejects_non_ui_uris() {
    let mut registry = McpRegistry::new();
    let error = registry
        .register_mcp_app_resource(McpAppsResource::new(
            "resource://view",
            "Invalid view",
            "<html></html>",
        ))
        .unwrap_err();
    assert!(matches!(error, ProductOSMcpError::Registry(_)));
}

#[test]
fn stable_mcp_apps_fixtures_round_trip_through_protocol_types() {
    fn fixture(name: &str) -> Value {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/mcp-app-contract")
            .join(name);
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    let tool_value = fixture("tool.json");
    let tool: ToolDefinition = serde_json::from_value(tool_value.clone()).unwrap();
    let tool_ui: McpAppsToolUiMetadata =
        serde_json::from_value(tool.meta.as_ref().unwrap().get("ui").unwrap().clone()).unwrap();
    assert_eq!(tool_ui.resource_uri, "ui://example/weather/view");
    assert_eq!(serde_json::to_value(tool).unwrap(), tool_value);

    let app_only_value = fixture("app-only-tool.json");
    let app_only: ToolDefinition = serde_json::from_value(app_only_value.clone()).unwrap();
    let app_only_ui: McpAppsToolUiMetadata =
        serde_json::from_value(app_only.meta.as_ref().unwrap().get("ui").unwrap().clone()).unwrap();
    assert_eq!(
        app_only_ui.visibility,
        Some(vec![McpAppsToolVisibility::App])
    );
    assert_eq!(serde_json::to_value(app_only).unwrap(), app_only_value);

    let resource_value = fixture("resource-content.json");
    let resource: ResourceContents = serde_json::from_value(resource_value.clone()).unwrap();
    assert_eq!(resource.mime_type.as_deref(), Some(MCP_APPS_HTML_MIME_TYPE));
    let resource_ui: McpAppsResourceUiMetadata =
        serde_json::from_value(resource.meta.as_ref().unwrap().get("ui").unwrap().clone()).unwrap();
    assert_eq!(resource_ui.prefers_border, Some(true));
    assert_eq!(serde_json::to_value(resource).unwrap(), resource_value);

    let result_value = fixture("tool-result.json");
    let result: ToolCallResult = serde_json::from_value(result_value.clone()).unwrap();
    assert_eq!(
        result
            .structured_content
            .as_ref()
            .and_then(|value| value.get("city"))
            .and_then(Value::as_str),
        Some("Paris")
    );
    assert_eq!(serde_json::to_value(result).unwrap(), result_value);

    let update_context = fixture("view-to-host-update-model-context.json");
    assert_eq!(update_context["method"], "ui/update-model-context");
    assert_eq!(update_context["jsonrpc"], "2.0");
    let content: Vec<product_os_mcp::protocol::content::ContentBlock> =
        serde_json::from_value(update_context["params"]["content"].clone()).unwrap();
    assert!(matches!(
        content.first(),
        Some(product_os_mcp::protocol::content::ContentBlock::Text { .. })
    ));

    let tool_input = fixture("host-to-view-tool-input.json");
    assert_eq!(tool_input["method"], "ui/notifications/tool-input");
    assert_eq!(tool_input["params"]["arguments"]["city"], "Paris");

    let tool_result = fixture("host-to-view-tool-result.json");
    assert_eq!(tool_result["method"], "ui/notifications/tool-result");
    let forwarded_result: ToolCallResult =
        serde_json::from_value(tool_result["params"].clone()).unwrap();
    assert_eq!(
        forwarded_result
            .structured_content
            .as_ref()
            .and_then(|value| value.get("temperatureCelsius"))
            .and_then(Value::as_f64),
        Some(18.0)
    );

    let context_changed = fixture("host-to-view-context-changed.json");
    assert_eq!(
        context_changed["method"],
        "ui/notifications/host-context-changed"
    );
    assert_eq!(context_changed["params"]["theme"], "dark");
    assert_eq!(context_changed["params"]["safeAreaInsets"]["left"], 0);
}
