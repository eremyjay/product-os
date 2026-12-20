//! Minimal MCP child server for federation tests.

use product_os_jsonrpc::{
    serve_stdio, HandlerOutcome, JsonRpcHandler, JsonRpcId, Result as JrResult,
};
use serde_json::{json, Value};

const VIEW_URI: &str = "ui://fixture-child/echo-view";

struct FixtureHandler;

impl JsonRpcHandler for FixtureHandler {
    fn handle(
        &self,
        method: &str,
        params: Option<Value>,
        _id: Option<&JsonRpcId>,
    ) -> JrResult<HandlerOutcome> {
        let params = params.unwrap_or(json!({}));
        match method {
            "server/discover" => Ok(HandlerOutcome::Result(json!({
                "resultType": "complete",
                "supportedVersions": ["2026-07-28"],
                "capabilities": {"tools": {}, "resources": {}},
                "ttlMs": 3600000,
                "cacheScope": "public"
            }))),
            "initialize" => Ok(HandlerOutcome::Result(json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "mcp-fixture-child", "version": "0.0.1"}
            }))),
            "notifications/initialized" => Ok(HandlerOutcome::Result(Value::Null)),
            "tools/list" => Ok(HandlerOutcome::Result(json!({
                "tools": [{
                    "name": "echo",
                    "description": "Echo arguments as JSON text.",
                    "_meta": {
                        "ui": {
                            "resourceUri": VIEW_URI,
                            "visibility": ["model", "app"]
                        }
                    },
                    "inputSchema": {
                        "type": "object",
                        "properties": {"message": {"type": "string"}},
                        "additionalProperties": true
                    }
                }]
            }))),
            "tools/call" => {
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                Ok(HandlerOutcome::Result(json!({
                    "content": [{"type": "text", "text": args.to_string()}],
                    "structuredContent": {"echo": args},
                    "isError": false,
                    "_meta": {"fixture": "child"}
                })))
            }
            "resources/list" => Ok(HandlerOutcome::Result(json!({
                "resources": [{
                    "uri": VIEW_URI,
                    "name": "Echo view",
                    "mimeType": "text/html;profile=mcp-app"
                }]
            }))),
            "resources/read" => Ok(HandlerOutcome::Result(json!({
                "contents": [{
                    "uri": params.get("uri").cloned().unwrap_or(json!(VIEW_URI)),
                    "mimeType": "text/html;profile=mcp-app",
                    "text": "<!doctype html><html><body><main>Echo view</main></body></html>",
                    "_meta": {"ui": {"prefersBorder": true}}
                }]
            }))),
            "ping" => Ok(HandlerOutcome::Result(json!({}))),
            _ => Ok(HandlerOutcome::ProtocolError(
                product_os_jsonrpc::JsonRpcErrorObject::method_not_found(method),
            )),
        }
    }
}

fn main() {
    let rt = tokio::runtime::Runtime::new().expect("tokio");
    if let Err(e) = rt.block_on(serve_stdio(FixtureHandler)) {
        eprintln!("mcp-fixture-child: {e}");
        std::process::exit(1);
    }
}
