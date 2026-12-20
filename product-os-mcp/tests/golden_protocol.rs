//! Golden MCP protocol fixtures and compatibility regressions.

use async_trait::async_trait;
use product_os_jsonrpc::{dispatch, HandlerOutcome, JsonRpcHandler, JsonRpcId, JsonRpcMessage};
use serde_json::{json, Map, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use product_os_mcp::{
    build_info::BuildInfo,
    composition::{McpManifest, McpModule, McpOverlay, ProductOSMcpServerBuilder},
    config::ClientProfile,
    extensions::{TaskHandle, TaskStatus},
    protocol::{
        content::ContentBlock,
        prompts::PromptDefinition,
        prompts::{PromptGetResult, PromptMessage},
        tools::{ToolAnnotations, ToolCallResult, ToolDefinition, ToolsListResult},
    },
    registry::{
        McpRegistry, McpRequestContext, PromptHandler, RegisteredPrompt, RegisteredTool,
        ToolHandler,
    },
    response::McpResponseBuilder,
    server::McpRouter,
    BuiltMcpServer, GovernedMcpRuntime, ProductOSMcpConfig,
};

async fn test_server() -> Arc<BuiltMcpServer> {
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig {
        name: "test-mcp".into(),
        version: None,
        instructions: Some("test instructions".into()),
        protocol_version: "2025-06-18".into(),
        client_profile: ClientProfile::Cursor,
        disabled_tools: vec![],
    })
    .build()
    .await
    .unwrap();
    Arc::new(built)
}

async fn test_server_with_module(module: Arc<dyn McpModule>) -> Arc<BuiltMcpServer> {
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig {
        name: "test-mcp".into(),
        version: None,
        instructions: Some("test instructions".into()),
        protocol_version: "2025-06-18".into(),
        client_profile: ClientProfile::Cursor,
        disabled_tools: vec![],
    })
    .module(module)
    .build()
    .await
    .unwrap();
    Arc::new(built)
}

struct RouterAdapter(Arc<BuiltMcpServer>);

impl JsonRpcHandler for RouterAdapter {
    fn handle(
        &self,
        method: &str,
        params: Option<Value>,
        id: Option<&JsonRpcId>,
    ) -> product_os_jsonrpc::Result<HandlerOutcome> {
        let router = McpRouter::new(
            self.0.clone(),
            GovernedMcpRuntime::default(),
            BuildInfo::from_env(),
        );
        router.handle(method, params, id)
    }
}

#[tokio::test]
async fn initialize_returns_server_info() {
    let server = test_server().await;
    let msg = JsonRpcMessage::from_value(json!({
        "jsonrpc":"2.0","id":1,"method":"initialize",
        "params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}
    }))
    .unwrap();
    let resp = dispatch(&RouterAdapter(server), msg).unwrap().unwrap();
    assert_eq!(resp["result"]["serverInfo"]["name"], "test-mcp");
    assert!(resp["result"]["instructions"].is_string());
}

#[tokio::test]
async fn tools_list_omits_next_cursor() {
    let server = test_server().await;
    let msg = JsonRpcMessage::from_value(json!({
        "jsonrpc":"2.0","id":2,"method":"tools/list","params":{}
    }))
    .unwrap();
    let resp = dispatch(&RouterAdapter(server), msg).unwrap().unwrap();
    assert!(resp["result"].get("nextCursor").is_none());
    assert!(resp["result"]["tools"].as_array().unwrap().len() >= 4);
}

#[tokio::test]
async fn prompts_and_resources_list_always_answer() {
    let server = test_server().await;
    for (id, method) in [(3, "prompts/list"), (4, "resources/list")] {
        let msg = JsonRpcMessage::from_value(json!({
            "jsonrpc":"2.0","id":id,"method":method,"params":{}
        }))
        .unwrap();
        let resp = dispatch(&RouterAdapter(server.clone()), msg)
            .unwrap()
            .unwrap();
        assert!(resp["result"].is_object());
    }
}

#[tokio::test]
async fn unknown_method_returns_32601() {
    let server = test_server().await;
    let msg = JsonRpcMessage::from_value(json!({
        "jsonrpc":"2.0","id":5,"method":"does/not/exist","params":{}
    }))
    .unwrap();
    let resp = dispatch(&RouterAdapter(server), msg).unwrap().unwrap();
    assert_eq!(resp["error"]["code"], -32601);
}

#[test]
fn tools_list_result_skips_null_cursor() {
    let result = ToolsListResult {
        tools: vec![],
        next_cursor: None,
    };
    let v = serde_json::to_value(result).unwrap();
    assert!(v.get("nextCursor").is_none());
}

#[test]
fn merge_tool_name_roundtrip() {
    let merged = product_os_mcp::merge_tool_name("browser", "browser_navigate");
    assert_eq!(merged, "mcp__browser__browser_navigate");
    let (sid, tool) = product_os_mcp::client::split_merged_tool_name(&merged).unwrap();
    assert_eq!(sid, "browser");
    assert_eq!(tool, "browser_navigate");
}

struct TestModule {
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl McpModule for TestModule {
    fn manifest(&self) -> McpManifest {
        McpManifest {
            module_id: "test-module".into(),
            version: "1.0.0".into(),
            dependencies: vec![],
        }
    }

    async fn register(&self, registry: &mut McpRegistry) -> product_os_mcp::Result<()> {
        registry.register_tool(RegisteredTool {
            definition: ToolDefinition {
                name: "secure.echo".into(),
                title: None,
                description: "Echo with required scope.".into(),
                input_schema: json!({"type":"object"}),
                output_schema: None,
                annotations: Some(ToolAnnotations {
                    required_scopes: vec!["secure:read".into()],
                    ..Default::default()
                }),
                meta: None,
            },
            handler: Arc::new(SecureEcho {
                calls: self.calls.clone(),
            }),
        })?;
        registry.register_prompt(RegisteredPrompt {
            definition: PromptDefinition {
                name: "deploy_summary".into(),
                title: None,
                description: Some("Summarize a deployment.".into()),
                arguments: vec![],
            },
            handler: Arc::new(TestPrompt),
        })?;
        Ok(())
    }
}

struct TestPrompt;

#[async_trait]
impl PromptHandler for TestPrompt {
    async fn get(
        &self,
        _args: Map<String, Value>,
        _ctx: &McpRequestContext,
    ) -> product_os_mcp::Result<PromptGetResult> {
        Ok(PromptGetResult {
            description: Some("test prompt".into()),
            messages: vec![PromptMessage {
                role: "user".into(),
                content: ContentBlock::text("test"),
            }],
        })
    }
}

struct SecureEcho {
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl ToolHandler for SecureEcho {
    async fn call(
        &self,
        _args: Map<String, Value>,
        _ctx: &McpRequestContext,
    ) -> product_os_mcp::Result<ToolCallResult> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(McpResponseBuilder::success_text(format!(
            "call={call} Bearer secret api_key=value"
        )))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn scoped_tool_requires_scope_and_redacts_output() {
    let calls = Arc::new(AtomicUsize::new(0));
    let server = test_server_with_module(Arc::new(TestModule {
        calls: calls.clone(),
    }))
    .await;

    let denied = dispatch(
        &RouterAdapter(server.clone()),
        JsonRpcMessage::from_value(json!({
            "jsonrpc":"2.0","id":10,"method":"tools/call",
            "params":{"name":"secure.echo","arguments":{}}
        }))
        .unwrap(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(denied["result"]["isError"], true);
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    let allowed = dispatch(
        &RouterAdapter(server),
        JsonRpcMessage::from_value(json!({
            "jsonrpc":"2.0","id":11,"method":"tools/call",
            "params":{
                "name":"secure.echo",
                "arguments":{},
                "_meta":{"scopes":["secure:read"]}
            }
        }))
        .unwrap(),
    )
    .unwrap()
    .unwrap();
    let text = allowed["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Bearer [REDACTED]"));
    assert!(text.contains("api_key=[REDACTED]"));
}

#[tokio::test(flavor = "multi_thread")]
async fn idempotency_reuses_first_tool_result() {
    let calls = Arc::new(AtomicUsize::new(0));
    let server = test_server_with_module(Arc::new(TestModule {
        calls: calls.clone(),
    }))
    .await;
    for id in [12, 13] {
        let _ = dispatch(
            &RouterAdapter(server.clone()),
            JsonRpcMessage::from_value(json!({
                "jsonrpc":"2.0","id":id,"method":"tools/call",
                "params":{
                    "name":"secure.echo",
                    "arguments":{},
                    "idempotencyKey":"same-call",
                    "_meta":{"scopes":["secure:read"]}
                }
            }))
            .unwrap(),
        )
        .unwrap()
        .unwrap();
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn completion_suggests_registry_prompt_names() {
    let server = test_server_with_module(Arc::new(TestModule {
        calls: Arc::new(AtomicUsize::new(0)),
    }))
    .await;
    let resp = dispatch(
        &RouterAdapter(server),
        JsonRpcMessage::from_value(json!({
            "jsonrpc":"2.0","id":14,"method":"completion/complete",
            "params":{
                "ref":{"type":"ref/prompt"},
                "argument":{"name":"name","value":"deploy"}
            }
        }))
        .unwrap(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(resp["result"]["completion"]["values"][0], "deploy_summary");
}

#[tokio::test(flavor = "multi_thread")]
async fn subscriptions_tasks_and_notifications_are_stateful() {
    let server = test_server().await;
    let sub = dispatch(
        &RouterAdapter(server.clone()),
        JsonRpcMessage::from_value(json!({
            "jsonrpc":"2.0","id":15,"method":"resources/subscribe",
            "params":{"uri":"server://info"}
        }))
        .unwrap(),
    )
    .unwrap()
    .unwrap();
    let sub_id = sub["result"]["subscriptionId"].as_str().unwrap();
    assert_eq!(server.extensions.subscriptions.list().len(), 1);

    let task = TaskHandle {
        task_id: "task-1".into(),
        status: TaskStatus::Running,
        progress: Some(0.25),
        result: None,
        error: None,
    };
    server.extensibility.task_store.put(task).await;
    let progress = dispatch(
        &RouterAdapter(server.clone()),
        JsonRpcMessage::from_value(json!({
            "jsonrpc":"2.0","id":16,"method":"tasks/progress",
            "params":{"taskId":"task-1","progress":0.75}
        }))
        .unwrap(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(progress["result"]["progress"], 0.75);

    let result = dispatch(
        &RouterAdapter(server.clone()),
        JsonRpcMessage::from_value(json!({
            "jsonrpc":"2.0","id":17,"method":"tasks/result",
            "params":{"taskId":"task-1"}
        }))
        .unwrap(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(result["result"]["status"], "running");

    server.extensions.bump_revision();
    let drained = dispatch(
        &RouterAdapter(server.clone()),
        JsonRpcMessage::from_value(json!({
            "jsonrpc":"2.0","id":18,"method":"notifications/drain","params":{}
        }))
        .unwrap(),
    )
    .unwrap()
    .unwrap();
    assert!(drained["result"]["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["method"] == "notifications/tools/list_changed"));

    let unsub = dispatch(
        &RouterAdapter(server.clone()),
        JsonRpcMessage::from_value(json!({
            "jsonrpc":"2.0","id":19,"method":"resources/unsubscribe",
            "params":{"subscriptionId":sub_id}
        }))
        .unwrap(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(unsub["result"]["ok"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn dispatch_full_pushes_notifications_after_response() {
    let server = test_server().await;
    server.extensions.bump_revision();
    let router = McpRouter::new(
        server.clone(),
        GovernedMcpRuntime::default(),
        BuildInfo::from_env(),
    );
    let outcome = product_os_jsonrpc::dispatch_full(
        &router,
        JsonRpcMessage::from_value(json!({
            "jsonrpc":"2.0","id":30,"method":"ping","params":{}
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(outcome.response.is_some());
    assert!(outcome
        .notifications
        .iter()
        .any(|n| n["method"] == "notifications/tools/list_changed"));
}

#[tokio::test(flavor = "multi_thread")]
async fn persist_dir_restores_tasks_and_subscriptions() {
    let dir = tempfile::tempdir().unwrap();
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("persist-test"))
        .persist_dir(dir.path())
        .build()
        .await
        .unwrap();

    let task = TaskHandle {
        task_id: "persisted-task".into(),
        status: TaskStatus::Running,
        progress: Some(0.5),
        result: None,
        error: None,
    };
    built.extensibility.task_store.put(task).await;
    built.extensions.subscribe("server://info");

    drop(built);

    let rebuilt = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("persist-test"))
        .persist_dir(dir.path())
        .build()
        .await
        .unwrap();
    let restored = rebuilt
        .extensibility
        .task_store
        .get("persisted-task")
        .await
        .expect("task restored");
    assert_eq!(restored.progress, Some(0.5));
    assert_eq!(rebuilt.extensions.subscriptions.list().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn overlay_renames_tools_for_list_and_call() {
    let calls = Arc::new(AtomicUsize::new(0));
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("test-mcp"))
        .module(Arc::new(TestModule {
            calls: calls.clone(),
        }))
        .overlay(McpOverlay::new().rename_tool("secure.echo", "safe_echo"))
        .build()
        .await
        .unwrap();
    let server = Arc::new(built);

    let listed = dispatch(
        &RouterAdapter(server.clone()),
        JsonRpcMessage::from_value(json!({
            "jsonrpc":"2.0","id":20,"method":"tools/list","params":{}
        }))
        .unwrap(),
    )
    .unwrap()
    .unwrap();
    assert!(listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["name"] == "safe_echo"));

    let called = dispatch(
        &RouterAdapter(server),
        JsonRpcMessage::from_value(json!({
            "jsonrpc":"2.0","id":21,"method":"tools/call",
            "params":{
                "name":"safe_echo",
                "arguments":{},
                "_meta":{"scopes":["secure:read"]}
            }
        }))
        .unwrap(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(called["result"]["isError"], false);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[cfg(feature = "persist-store")]
#[tokio::test(flavor = "multi_thread")]
async fn persist_store_restores_tasks_and_subscriptions() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("mcp.kv").to_string_lossy().into_owned();

    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("store-persist-test"))
        .persist_store(&db_path)
        .build()
        .await
        .unwrap();

    let task = TaskHandle {
        task_id: "store-task-1".into(),
        status: product_os_mcp::extensions::TaskStatus::Running,
        progress: Some(0.5),
        result: None,
        error: None,
    };
    built.extensibility.task_store.put(task.clone()).await;
    let sub_id = built.extensions.subscribe("file:///example");
    drop(built);

    let rebuilt = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("store-persist-test"))
        .persist_store(&db_path)
        .build()
        .await
        .unwrap();

    let loaded = rebuilt
        .extensibility
        .task_store
        .get("store-task-1")
        .await
        .expect("task restored");
    assert_eq!(loaded.task_id, task.task_id);
    assert!(rebuilt
        .extensions
        .subscriptions
        .list()
        .iter()
        .any(|s| s.subscription_id == sub_id));
}
