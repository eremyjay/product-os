//! JSON-RPC 2.0 message types.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// JSON-RPC request id (string or number).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum JsonRpcId {
    /// Numeric id.
    Number(u64),
    /// String id.
    String(String),
    /// Null id (notifications).
    Null,
}

impl JsonRpcId {
    /// Whether this id represents a request expecting a response.
    pub fn is_request(&self) -> bool {
        !matches!(self, Self::Null)
    }
}

/// Standard JSON-RPC error object.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcErrorObject {
    /// Error code.
    pub code: i32,
    /// Human-readable message.
    pub message: String,
    /// Optional structured data.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl JsonRpcErrorObject {
    /// Parse error (-32700).
    pub fn parse_error(message: impl Into<String>) -> Self {
        Self {
            code: -32700,
            message: message.into(),
            data: None,
        }
    }

    /// Invalid request (-32600).
    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self {
            code: -32600,
            message: message.into(),
            data: None,
        }
    }

    /// Method not found (-32601).
    pub fn method_not_found(method: &str) -> Self {
        Self {
            code: -32601,
            message: format!("unknown method '{method}'"),
            data: None,
        }
    }

    /// Invalid params (-32602).
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: -32602,
            message: message.into(),
            data: None,
        }
    }

    /// Internal error (-32603).
    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            code: -32603,
            message: message.into(),
            data: None,
        }
    }
}

/// Parsed inbound JSON-RPC message.
#[derive(Debug, Clone)]
pub enum JsonRpcMessage {
    /// Request with id.
    Request {
        /// Request id echoed back in the response.
        id: JsonRpcId,
        /// Method name being invoked.
        method: String,
        /// Optional method parameters.
        params: Option<Value>,
    },
    /// Notification (no id).
    Notification {
        /// Method name being notified.
        method: String,
        /// Optional method parameters.
        params: Option<Value>,
    },
}

impl JsonRpcMessage {
    /// Parse a raw JSON value into a request or notification.
    pub fn from_value(value: Value) -> crate::error::Result<Self> {
        let version = value.get("jsonrpc").and_then(|v| v.as_str()).unwrap_or("");
        if version != "2.0" {
            return Err(crate::error::JsonRpcError::InvalidMessage(format!(
                "unsupported jsonrpc version: {version}"
            )));
        }
        let method = value
            .get("method")
            .and_then(|v| v.as_str())
            .ok_or_else(|| crate::error::JsonRpcError::InvalidMessage("missing method".into()))?
            .to_string();
        let params = value.get("params").cloned();
        if value.get("id").is_none() {
            return Ok(Self::Notification { method, params });
        }
        let id = serde_json::from_value(value.get("id").cloned().unwrap_or(Value::Null))
            .map_err(|e| crate::error::JsonRpcError::InvalidMessage(e.to_string()))?;
        Ok(Self::Request { id, method, params })
    }
}

/// Outbound JSON-RPC success response.
pub fn response_ok(id: &JsonRpcId, result: Value) -> Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

/// Outbound JSON-RPC notification envelope (no `id`).
pub fn notification(method: impl Into<String>, params: Option<Value>) -> Value {
    let mut value = serde_json::json!({
        "jsonrpc": "2.0",
        "method": method.into(),
    });
    if let Some(params) = params {
        if let Some(obj) = value.as_object_mut() {
            obj.insert("params".into(), params);
        }
    }
    value
}

/// Outbound JSON-RPC error response.
pub fn response_err(id: &JsonRpcId, error: JsonRpcErrorObject) -> Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": error,
    })
}
