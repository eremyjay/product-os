//! HTTP-backed tool handler via `product-os-request`.

use std::collections::HashMap;

use async_trait::async_trait;
use product_os_request::{Method, ProductOSClient, ProductOSRequestClient, ProductOSRequester};
use serde_json::{json, Map, Value};

use crate::protocol::tools::ToolCallResult;
use crate::registry::{McpRequestContext, ToolHandler};
use crate::response::McpResponseBuilder;
use crate::Result;

const DEFAULT_TIMEOUT_SECS: u64 = 30;

/// POST (or configured method) to an HTTP endpoint with JSON body.
pub struct HttpToolHandler {
    tool_name: String,
    url: String,
    method: Method,
    headers: HashMap<String, String>,
    client: ProductOSRequestClient,
}

impl HttpToolHandler {
    pub fn new(
        tool_name: impl Into<String>,
        url: impl Into<String>,
        method: Option<String>,
        headers: HashMap<String, String>,
        timeout_secs: Option<u64>,
    ) -> Result<Self> {
        let url = url.into();
        let timeout_ms = timeout_secs
            .unwrap_or(DEFAULT_TIMEOUT_SECS)
            .saturating_mul(1000);

        let mut requester = ProductOSRequester::new();
        requester.set_timeout(timeout_ms);
        requester.set_connect_timeout(timeout_ms.min(10_000));
        requester.force_secure(url.starts_with("https://"));

        let mut client = ProductOSRequestClient::new();
        requester.build(&mut client);

        let method = Method::from_str(method.as_deref().unwrap_or("POST"));

        Ok(Self {
            tool_name: tool_name.into(),
            url,
            method,
            headers,
            client,
        })
    }
}

#[async_trait]
impl ToolHandler for HttpToolHandler {
    async fn call(
        &self,
        args: Map<String, Value>,
        ctx: &McpRequestContext,
    ) -> Result<ToolCallResult> {
        let body = json!({
            "tool": self.tool_name,
            "arguments": args,
            "context": {
                "protocolVersion": ctx.protocol_version,
                "clientName": ctx.client_name,
                "scopes": ctx.scopes,
            }
        });

        let mut req = self.client.new_request(self.method.clone(), &self.url);
        for (k, v) in &self.headers {
            req.add_header(k, v, false);
        }
        req.add_header("Content-Type", "application/json", false);
        self.client.set_body_json(&mut req, body).await;

        let resp =
            self.client.request(req).await.map_err(|e| {
                crate::error::ProductOSMcpError::Other(format!("http request: {e}"))
            })?;

        let status = resp.status_code();
        if !(200..300).contains(&status) {
            return Ok(McpResponseBuilder::error(format!(
                "http handler returned status {status}"
            )));
        }

        let value = self.client.json(resp).await.map_err(|e| {
            crate::error::ProductOSMcpError::Other(format!("http response json: {e}"))
        })?;

        if let Ok(result) = serde_json::from_value::<ToolCallResult>(value.clone()) {
            return Ok(result);
        }

        Ok(McpResponseBuilder::success_json(&value))
    }
}
