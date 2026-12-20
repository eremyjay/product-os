//! Generic JSON-RPC handler trait.

use serde_json::Value;

use crate::error::Result;
use crate::types::{response_err, response_ok, JsonRpcErrorObject, JsonRpcId, JsonRpcMessage};

/// Outcome of handling one JSON-RPC request.
#[derive(Debug, Clone)]
pub enum HandlerOutcome {
    /// Successful result payload.
    Result(Value),
    /// Standard JSON-RPC protocol error.
    ProtocolError(JsonRpcErrorObject),
}

/// Result of dispatching one inbound message, including side-channel notifications.
#[derive(Debug, Clone)]
pub struct DispatchResult {
    /// Primary JSON-RPC response envelope, if the message expected one.
    pub response: Option<Value>,
    /// Server-initiated JSON-RPC notifications to flush after the response.
    pub notifications: Vec<Value>,
    /// Whether the handler requested a graceful transport restart after this
    /// response and its notifications have been written.
    pub restart_requested: bool,
}

/// Handle JSON-RPC methods; return protocol errors for malformed/unknown calls.
pub trait JsonRpcHandler: Send + Sync {
    /// Dispatch a method. For notifications, the outcome is ignored.
    fn handle(
        &self,
        method: &str,
        params: Option<Value>,
        id: Option<&JsonRpcId>,
    ) -> Result<HandlerOutcome>;

    /// Pending server notifications to push after handling a request.
    fn take_notifications(&self) -> Vec<Value> {
        Vec::new()
    }

    /// Consume a pending graceful-restart request after dispatch.
    ///
    /// The stdio loop writes the request response and any queued notifications
    /// before honoring this flag. Other transports may ignore it and should
    /// provide their own lifecycle integration.
    fn take_restart_request(&self) -> bool {
        false
    }

    /// Called when the stdio transport reaches EOF.
    ///
    /// Implementations can use this to report an actionable diagnostic when a
    /// client closes the transport before the protocol handshake completes.
    fn on_stdio_eof(&self, _messages_processed: usize) {}
}

/// Dispatch one parsed message through a handler, producing an optional response envelope.
pub fn dispatch<H: JsonRpcHandler>(handler: &H, message: JsonRpcMessage) -> Result<Option<Value>> {
    Ok(dispatch_full(handler, message)?.response)
}

/// Dispatch one message and return both the response and any pending notifications.
pub fn dispatch_full<H: JsonRpcHandler>(
    handler: &H,
    message: JsonRpcMessage,
) -> Result<DispatchResult> {
    Ok(dispatch_diagnosed(handler, message)?.0)
}

pub(crate) fn dispatch_diagnosed<H: JsonRpcHandler>(
    handler: &H,
    message: JsonRpcMessage,
) -> Result<(DispatchResult, Option<(&'static str, &'static str)>)> {
    let mut failure_detail = None;
    let response = match message {
        JsonRpcMessage::Notification { method, params } => {
            let _ = handler.handle(&method, params, None)?;
            None
        }
        JsonRpcMessage::Request { id, method, params } => {
            match handler.handle(&method, params, Some(&id)) {
                Ok(HandlerOutcome::Result(result)) => Some(response_ok(&id, result)),
                Ok(HandlerOutcome::ProtocolError(error)) => Some(response_err(&id, error)),
                Err(e) => {
                    failure_detail = Some(e.diagnostic_detail());
                    Some(response_err(
                        &id,
                        JsonRpcErrorObject::internal(e.to_string()),
                    ))
                }
            }
        }
    };
    let restart_requested = handler.take_restart_request();
    let notifications = handler.take_notifications();
    Ok((
        DispatchResult {
            response,
            notifications,
            restart_requested,
        },
        failure_detail,
    ))
}
