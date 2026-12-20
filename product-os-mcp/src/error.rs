//! Error types for Product OS MCP.

use thiserror::Error;

/// MCP framework errors.
#[derive(Debug, Error)]
pub enum ProductOSMcpError {
    /// JSON-RPC transport error.
    #[error("jsonrpc: {0}")]
    JsonRpc(#[from] product_os_jsonrpc::JsonRpcError),

    /// JSON (de)serialization error.
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),

    /// Streamable HTTP transport error. Reqwest URLs are stripped before storage so
    /// endpoint paths cannot leak through diagnostics.
    #[cfg(feature = "client-http")]
    #[error("http transport: {0}")]
    HttpTransport(#[source] product_os_request::http_client::HttpError),

    /// Failed while reading a bounded Streamable HTTP response body.
    #[cfg(feature = "client-http")]
    #[error("http response transport: {0}")]
    HttpBodyTransport(#[source] std::io::Error),

    /// Registry/build/validation error.
    #[error("{0}")]
    Registry(String),

    /// Tool/resource/prompt not found.
    #[error("not found: {0}")]
    NotFound(String),

    /// Policy denied the operation.
    #[error("policy denied: {0}")]
    PolicyDenied(String),

    /// Approval required before execution.
    #[error("approval required: {0}")]
    ApprovalRequired(String),

    /// Rate limit exceeded.
    #[error("rate limited: {0}")]
    RateLimited(String),

    /// Generic operational error.
    #[error("{0}")]
    Other(String),
}

impl ProductOSMcpError {
    /// Whether this error came from a broken JSON-RPC connection.
    ///
    /// Replaying is only safe when the caller independently knows the operation is
    /// read-only or idempotent. A peer-returned JSON-RPC error is never classified as
    /// a connection failure.
    pub fn is_connection_failure(&self) -> bool {
        let json_rpc_failure = matches!(
            self,
            Self::JsonRpc(error) if error.is_connection_failure()
        );
        #[cfg(feature = "client-http")]
        {
            if json_rpc_failure
                || matches!(self, Self::HttpTransport(error) if error.is_connect() || error.is_timeout())
            {
                return true;
            }
            if let Self::HttpBodyTransport(error) = self {
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::UnexpectedEof
                ) {
                    return true;
                }
                if let Some(source) = error.get_ref() {
                    if let Some(error) = source.downcast_ref::<product_os_request::http_client::HttpError>() {
                        return error.is_connect() || error.is_timeout();
                    }
                }
            }
            false
        }
        #[cfg(not(feature = "client-http"))]
        {
            json_rpc_failure
        }
    }
}

/// Convenience result type for MCP operations.
pub type Result<T> = std::result::Result<T, ProductOSMcpError>;
