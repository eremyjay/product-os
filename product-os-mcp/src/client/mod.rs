//! MCP stdio client built on `product-os-jsonrpc`.

use product_os_jsonrpc::{JsonRpcClient, JsonRpcTerminationHandle, StdioFraming};
use product_os_log_trace::{EventContext, LogTrace};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::sync::Mutex;

use crate::error::{ProductOSMcpError, Result};
use crate::protocol::apps::{
    MCP_APPS_EXTENSION_ID, MCP_APPS_HTML_MIME_TYPE, MCP_CLIENT_CAPABILITIES_META_KEY,
    MCP_CLIENT_INFO_META_KEY, MCP_MODERN_PROTOCOL_VERSION, MCP_PROTOCOL_VERSION_META_KEY,
};

const LEGACY_PROTOCOL: &str = "2025-11-25";
const CLIENT_NAME: &str = "product-os-mcp-client";
const MAX_LIST_PAGES: usize = 256;
const MAX_LIST_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
struct ClientProtocol {
    protocol_version: String,
    modern: bool,
}

/// Merged MCP tool name: `mcp__<server_id>__<tool_name>`.
pub fn merge_tool_name(server_id: &str, tool_name: &str) -> String {
    format!("mcp__{server_id}__{tool_name}")
}

/// Parse merged tool name back into (server_id, tool_name).
pub fn split_merged_tool_name(merged: &str) -> Option<(String, String)> {
    let rest = merged.strip_prefix("mcp__")?;
    let (server_id, tool) = rest.split_once("__")?;
    Some((server_id.to_string(), tool.to_string()))
}

fn args_to_refs(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

fn app_capabilities() -> Value {
    json!({
        "extensions": {
            (MCP_APPS_EXTENSION_ID): {
                "mimeTypes": [MCP_APPS_HTML_MIME_TYPE]
            }
        }
    })
}

fn pagination_params(cursor: Option<&str>) -> Value {
    match cursor {
        Some(cursor) => json!({"cursor": cursor}),
        None => json!({}),
    }
}

/// Connected MCP server session over stdio.
pub struct McpClientSession {
    log_trace: LogTrace,
    client: JsonRpcClient,
    termination: JsonRpcTerminationHandle,
    protocol: Mutex<ClientProtocol>,
}

impl McpClientSession {
    /// Spawn command and complete MCP initialize handshake.
    pub fn spawn(command: &str, args: &[String]) -> Result<Self> {
        Self::spawn_with_options(command, args, None, &std::collections::HashMap::new())
    }

    /// Spawn with optional working directory and extra environment variables.
    pub fn spawn_with_options(
        command: &str,
        args: &[String],
        cwd: Option<&std::path::Path>,
        env: &std::collections::HashMap<String, String>,
    ) -> Result<Self> {
        Self::spawn_with_options_and_log_trace(command, args, cwd, env, LogTrace::noop())
    }

    /// Spawn and negotiate with an injected hook shared with JSON-RPC.
    pub fn spawn_with_options_and_log_trace(
        command: &str,
        args: &[String],
        cwd: Option<&std::path::Path>,
        env: &std::collections::HashMap<String, String>,
        log_trace: LogTrace,
    ) -> Result<Self> {
        let session = Self::spawn_uninitialized_with_options_and_log_trace(
            command, args, cwd, env, log_trace,
        )?;
        if !session.negotiate_modern()? {
            session.initialize(LEGACY_PROTOCOL)?;
            session.notify_initialized()?;
        }
        Ok(session)
    }

    /// Spawn the stdio child without sending MCP initialization requests.
    ///
    /// Callers with their own connection deadline can obtain the termination
    /// handle before a peer has a chance to block the initialization handshake.
    pub fn spawn_uninitialized_with_options(
        command: &str,
        args: &[String],
        cwd: Option<&std::path::Path>,
        env: &std::collections::HashMap<String, String>,
    ) -> Result<Self> {
        Self::spawn_uninitialized_with_options_and_log_trace(
            command,
            args,
            cwd,
            env,
            LogTrace::noop(),
        )
    }

    /// Spawn without a handshake while retaining the host hook for subsequent operations.
    pub fn spawn_uninitialized_with_options_and_log_trace(
        command: &str,
        args: &[String],
        cwd: Option<&std::path::Path>,
        env: &std::collections::HashMap<String, String>,
        log_trace: LogTrace,
    ) -> Result<Self> {
        let arg_refs = args_to_refs(args);
        let env_pairs: Vec<(&str, &str)> =
            env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let client = JsonRpcClient::spawn_with_options_and_log_trace(
            command,
            &arg_refs,
            cwd,
            &env_pairs,
            StdioFraming::ContentLength,
            log_trace.clone(),
        )
        .map_err(ProductOSMcpError::JsonRpc)?;
        Ok(Self {
            log_trace,
            termination: client.termination_handle(),
            client,
            protocol: Mutex::new(ClientProtocol {
                protocol_version: LEGACY_PROTOCOL.into(),
                modern: false,
            }),
        })
    }

    fn negotiate_modern(&self) -> Result<bool> {
        let started = std::time::Instant::now();
        let result = self.client.call(
            "server/discover",
            json!({
                "_meta": self.modern_request_meta(MCP_MODERN_PROTOCOL_VERSION)
            }),
        );
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                let (reason, _) = error.diagnostic_detail();
                self.emit_protocol_fallback(started, reason, "Modern protocol discovery failed; attempting legacy initialization. This does not establish a usable connection.");
                return Ok(false);
            }
        };
        let supported = result
            .get("supportedVersions")
            .and_then(Value::as_array)
            .is_some_and(|versions| {
                versions
                    .iter()
                    .any(|version| version.as_str() == Some(MCP_MODERN_PROTOCOL_VERSION))
            });
        if !supported {
            self.emit_protocol_fallback(started, "modern_protocol_unavailable", "Discovery did not advertise the supported modern protocol version; attempting legacy initialization.");
            return Ok(false);
        }
        let mut protocol = self
            .protocol
            .lock()
            .map_err(|_| ProductOSMcpError::Other("MCP client protocol mutex poisoned".into()))?;
        protocol.protocol_version = MCP_MODERN_PROTOCOL_VERSION.into();
        protocol.modern = true;
        Ok(true)
    }

    fn emit_protocol_fallback(
        &self,
        started: std::time::Instant,
        reason: &'static str,
        explanation: &'static str,
    ) {
        crate::events::emit_operation_detail(
            &self.log_trace,
            &crate::events::PROTOCOL_FALLBACK,
            "server_discover",
            "fallback_selected",
            reason,
            explanation,
            "protocol_negotiation",
            started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            EventContext::default(),
        );
    }

    fn modern_request_meta(&self, protocol_version: &str) -> Map<String, Value> {
        Map::from_iter([
            (
                MCP_PROTOCOL_VERSION_META_KEY.into(),
                Value::String(protocol_version.to_string()),
            ),
            (
                MCP_CLIENT_INFO_META_KEY.into(),
                json!({"name": CLIENT_NAME, "version": env!("CARGO_PKG_VERSION")}),
            ),
            (MCP_CLIENT_CAPABILITIES_META_KEY.into(), app_capabilities()),
        ])
    }

    fn request_params(&self, params: Value) -> Result<Value> {
        let protocol = self
            .protocol
            .lock()
            .map_err(|_| ProductOSMcpError::Other("MCP client protocol mutex poisoned".into()))?
            .clone();
        if !protocol.modern {
            return Ok(params);
        }
        let mut params = params.as_object().cloned().unwrap_or_default();
        params.insert(
            "_meta".into(),
            Value::Object(self.modern_request_meta(&protocol.protocol_version)),
        );
        Ok(Value::Object(params))
    }

    /// MCP initialize.
    pub fn initialize(&self, protocol_version: &str) -> Result<Value> {
        let params = json!({
            "protocolVersion": protocol_version,
            "capabilities": app_capabilities(),
            "clientInfo": {"name": CLIENT_NAME, "version": env!("CARGO_PKG_VERSION")}
        });
        let result = self
            .client
            .call("initialize", params)
            .map_err(ProductOSMcpError::JsonRpc)?;
        if let Ok(mut protocol) = self.protocol.lock() {
            protocol.protocol_version = protocol_version.to_string();
            protocol.modern = false;
        }
        Ok(result)
    }

    /// Send notifications/initialized.
    pub fn notify_initialized(&self) -> Result<()> {
        self.client
            .notify("notifications/initialized", json!({}))
            .map_err(ProductOSMcpError::JsonRpc)
    }

    /// Fetch and aggregate every page of tools/list.
    pub fn list_tools(&self) -> Result<Value> {
        self.list_pages("tools/list", "tools", |cursor| self.list_tools_page(cursor))
    }

    /// Fetch one tools/list page, passing through an opaque cursor from the prior response.
    pub fn list_tools_page(&self, cursor: Option<&str>) -> Result<Value> {
        self.client
            .call(
                "tools/list",
                self.request_params(pagination_params(cursor))?,
            )
            .map_err(ProductOSMcpError::JsonRpc)
    }

    /// tools/call.
    pub fn call_tool(&self, name: &str, arguments: Value) -> Result<Value> {
        let params = self.request_params(json!({"name": name, "arguments": arguments}))?;
        self.client
            .call("tools/call", params)
            .map_err(ProductOSMcpError::JsonRpc)
    }

    /// Fetch and aggregate every page of resources/list.
    pub fn list_resources(&self) -> Result<Value> {
        self.list_pages("resources/list", "resources", |cursor| {
            self.list_resources_page(cursor)
        })
    }

    /// Fetch one resources/list page, passing through an opaque cursor from the prior response.
    pub fn list_resources_page(&self, cursor: Option<&str>) -> Result<Value> {
        self.client
            .call(
                "resources/list",
                self.request_params(pagination_params(cursor))?,
            )
            .map_err(ProductOSMcpError::JsonRpc)
    }

    /// Fetch one prompts/list page, passing through an opaque cursor from the prior response.
    pub fn list_prompts_page(&self, cursor: Option<&str>) -> Result<Value> {
        self.client
            .call(
                "prompts/list",
                self.request_params(pagination_params(cursor))?,
            )
            .map_err(ProductOSMcpError::JsonRpc)
    }

    /// Fetch and aggregate every page of prompts/list.
    pub fn list_prompts(&self) -> Result<Value> {
        self.list_pages("prompts/list", "prompts", |cursor| {
            self.list_prompts_page(cursor)
        })
    }

    fn list_pages<F>(&self, method: &str, result_key: &str, mut fetch: F) -> Result<Value>
    where
        F: FnMut(Option<&str>) -> Result<Value>,
    {
        let first_page = fetch(None)?;
        let mut aggregate = first_page.clone();
        let mut page = first_page;
        let mut items = Vec::new();
        let mut seen_cursors = HashSet::new();
        let mut total_bytes = 0usize;

        for page_index in 0..MAX_LIST_PAGES {
            let page_bytes = serde_json::to_vec(&page)
                .map_err(|error| ProductOSMcpError::Other(error.to_string()))?
                .len();
            total_bytes = total_bytes.saturating_add(page_bytes);
            if total_bytes > MAX_LIST_BYTES {
                return Err(ProductOSMcpError::Other(format!(
                    "stdio MCP {method} exceeded the aggregate size limit"
                )));
            }

            let page_items = page
                .get(result_key)
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    ProductOSMcpError::Other(format!(
                        "stdio MCP {method} result did not contain a {result_key} array"
                    ))
                })?;
            items.extend(page_items.iter().cloned());

            let Some(cursor) = page.get("nextCursor") else {
                break;
            };
            let Some(cursor) = cursor.as_str() else {
                return Err(ProductOSMcpError::Other(format!(
                    "stdio MCP {method} nextCursor was not a string"
                )));
            };
            if !seen_cursors.insert(cursor.to_owned()) {
                return Err(ProductOSMcpError::Other(format!(
                    "stdio MCP {method} repeated a pagination cursor"
                )));
            }
            if page_index + 1 == MAX_LIST_PAGES {
                return Err(ProductOSMcpError::Other(format!(
                    "stdio MCP {method} exceeded the page limit"
                )));
            }
            page = fetch(Some(cursor))?;
        }

        let object = aggregate.as_object_mut().ok_or_else(|| {
            ProductOSMcpError::Other(format!("stdio MCP {method} result was not an object"))
        })?;
        object.insert(result_key.to_owned(), Value::Array(items));
        object.remove("nextCursor");
        Ok(aggregate)
    }

    /// resources/read.
    pub fn read_resource(&self, uri: &str) -> Result<Value> {
        self.client
            .call("resources/read", self.request_params(json!({"uri": uri}))?)
            .map_err(ProductOSMcpError::JsonRpc)
    }

    /// Return a handle that stops the owned stdio server without waiting for request I/O.
    pub fn termination_handle(&self) -> JsonRpcTerminationHandle {
        self.termination.clone()
    }
}

/// High-level MCP client helper.
pub struct McpClient;

impl McpClient {
    /// Spawn and connect.
    pub fn connect(command: &str, args: &[String]) -> Result<McpClientSession> {
        McpClientSession::spawn(command, args)
    }
}

#[cfg(all(test, unix))]
mod logging_tests {
    use super::*;
    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl product_os_log_trace::EventHook for Capture {
        fn emit(
            &self,
            event: &product_os_log_trace::Event<'_>,
        ) -> std::result::Result<(), product_os_log_trace::EmitError> {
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

    #[test]
    fn legacy_negotiation_retains_shared_transport_hook_and_fallback_reason() {
        let script = r#"import sys,json
while True:
 line=sys.stdin.readline()
 if not line: break
 size=int(line.split(':')[1])
 while sys.stdin.readline().strip(): pass
 r=json.loads(sys.stdin.read(size))
 if 'id' not in r: continue
 if r['method']=='server/discover': o={'jsonrpc':'2.0','id':r['id'],'error':{'code':-32601,'message':'PRIVATE_DISCOVERY'}}
 else: o={'jsonrpc':'2.0','id':r['id'],'result':{}}
 print(json.dumps(o),flush=True)
"#;
        let capture = Box::leak(Box::new(Capture::default()));
        let args = ["python3", "-u", "-c", script].map(str::to_string);
        let session = McpClientSession::spawn_with_options_and_log_trace(
            "/usr/bin/env",
            &args,
            None,
            &std::collections::HashMap::new(),
            LogTrace::from_static(capture),
        )
        .unwrap();
        assert!(!session.protocol.lock().unwrap().modern);
        drop(session);
        let rows = capture.0.lock().unwrap();
        assert!(rows
            .iter()
            .any(|(code, _)| code == "product_os.jsonrpc.client.completed"));
        assert!(rows
            .iter()
            .any(|(code, fields)| code == "product_os.mcp.protocol.fallback"
                && fields.contains(&("reason".into(), "method_not_found".into()))));
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
        for descriptor in crate::events::ALL {
            assert_eq!(
                product_os_log_trace::tracing::validate_policy_coverage(
                    descriptor,
                    product_os_log_trace::tracing::product_os_mcp_default_policy(
                        descriptor.code.as_str()
                    ),
                    &[]
                ),
                Ok(())
            );
        }
    }
}
