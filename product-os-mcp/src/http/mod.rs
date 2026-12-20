//! Optional HTTP mount through Product OS server.

mod auth;

use std::convert::Infallible;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use futures::StreamExt;
use product_os_routing::{HeaderMap, IntoResponse};
use product_os_server::{Body, Event, Json, ProductOSServer, Response, Sse, State, StatusCode};
use serde_json::{json, Value};
use tokio_stream::wrappers::BroadcastStream;

use crate::build_info::BuildInfo;
use crate::oauth_metadata::{OAuthMetadataError, ProtectedResourceMetadata};
use crate::registry::McpAuthenticatedContext;
use crate::server::ProductOSMcpServer;
use product_os_jsonrpc::{dispatch_full, DispatchResult, JsonRpcMessage};

#[cfg(feature = "http-jwt")]
pub use auth::JwtHs256Authorizer;
#[cfg(feature = "http-oidc")]
pub use auth::OidcIntrospectionAuthorizer;
#[cfg(feature = "http-oidc")]
pub use auth::OidcJwksAuthorizer;
#[cfg(feature = "http-product-os-oauth-oidc")]
pub use auth::ProductOSOIDCAuthorizer;
pub use auth::{
    BearerTokenAuthorizer, ChainedMcpHttpAuthorizer, DefaultMcpHttpAuthorizer, McpHttpAuthError,
    McpHttpAuthorizer,
};

/// Shared HTTP state for MCP routes.
#[derive(Clone)]
pub struct McpHttpState {
    /// MCP server instance.
    pub mcp: Arc<ProductOSMcpServer>,
    /// Route configuration.
    pub mount: HttpMountConfig,
    /// Build metadata for version routes.
    pub build: BuildInfo,
    /// Authorization hook chain.
    pub authorizer: Arc<dyn McpHttpAuthorizer>,
    /// Live notification broadcast for SSE subscribers.
    notification_tx: tokio::sync::broadcast::Sender<String>,
}

impl McpHttpState {
    /// Create HTTP state from a built MCP server.
    pub fn new(mcp: ProductOSMcpServer, mount: HttpMountConfig) -> Self {
        let build = BuildInfo::from_env();
        let (notification_tx, _) = tokio::sync::broadcast::channel(256);
        mcp.wire_notification_broadcast(notification_tx.clone());
        Self {
            mcp: Arc::new(mcp),
            mount,
            build,
            authorizer: Arc::new(DefaultMcpHttpAuthorizer),
            notification_tx,
        }
    }

    /// Override the HTTP authorizer (OIDC gateway, API keys, etc.).
    pub fn with_authorizer(mut self, authorizer: Arc<dyn McpHttpAuthorizer>) -> Self {
        self.authorizer = authorizer;
        self
    }
}

/// HTTP route metadata for MCP mounts.
#[derive(Debug, Clone)]
pub struct HttpMountConfig {
    /// MCP JSON-RPC path.
    pub mcp_path: String,
    /// Server-sent events path for proactive notifications.
    pub events_path: String,
    /// Health check path.
    pub health_path: String,
    /// Readiness path.
    pub ready_path: String,
    /// Version path.
    pub version_path: String,
    /// Build info path.
    pub build_path: String,
    /// Allowed Origin header values for browser clients.
    pub allowed_origins: Vec<String>,
    /// Optional bearer token required for POST /mcp.
    pub bearer_token: Option<String>,
    /// Optional RFC 9728 metadata for this protected MCP resource.
    pub protected_resource_metadata: Option<ProtectedResourceMetadata>,
}

impl Default for HttpMountConfig {
    fn default() -> Self {
        Self {
            mcp_path: "/mcp".into(),
            events_path: "/mcp/events".into(),
            health_path: "/healthz".into(),
            ready_path: "/readyz".into(),
            version_path: "/version".into(),
            build_path: "/build".into(),
            allowed_origins: vec!["http://localhost".into(), "http://127.0.0.1".into()],
            bearer_token: None,
            protected_resource_metadata: None,
        }
    }
}

impl HttpMountConfig {
    /// Configure standards-based OAuth discovery for this MCP endpoint.
    pub fn with_protected_resource_metadata(
        mut self,
        metadata: ProtectedResourceMetadata,
    ) -> Result<Self, OAuthMetadataError> {
        metadata.validate()?;
        let resource =
            url::Url::parse(&metadata.resource).map_err(|_| OAuthMetadataError::InvalidUrl)?;
        let configured_path = if self.mcp_path.is_empty() {
            "/"
        } else {
            self.mcp_path.as_str()
        };
        let metadata_path = metadata.metadata_path()?;
        if !configured_path.starts_with('/')
            || resource.path() != configured_path
            || metadata.authorization_servers.is_empty()
            || [
                self.mcp_path.as_str(),
                self.events_path.as_str(),
                self.health_path.as_str(),
                self.ready_path.as_str(),
                self.version_path.as_str(),
                self.build_path.as_str(),
            ]
            .contains(&metadata_path.as_str())
        {
            return Err(OAuthMetadataError::InvalidConfiguration);
        }
        self.protected_resource_metadata = Some(metadata);
        Ok(self)
    }

    /// Validate Origin header when present.
    pub fn origin_allowed(&self, origin: Option<&str>) -> bool {
        match origin {
            None => true,
            Some(o) => self.allowed_origins.iter().any(|a| a == o),
        }
    }

    /// Validate Authorization header against configured bearer token.
    pub fn authorization_allowed(&self, authorization: Option<&str>) -> bool {
        match &self.bearer_token {
            None => true,
            Some(expected) => authorization
                .and_then(|value| auth::parse_bearer_token(Some(value)))
                .map(|token| token == expected)
                .unwrap_or(false),
        }
    }
}

/// Return the JSON-RPC response without adding a transport-specific envelope.
pub fn wrap_http_dispatch(outcome: DispatchResult) -> Value {
    outcome.response.unwrap_or(Value::Null)
}

/// Snapshot payloads for HTTP observability routes.
pub fn health_json() -> Value {
    json!({"status":"ok"})
}

/// Readiness probe payload.
pub fn ready_json() -> Value {
    json!({"ready":true})
}

/// Version payload from build info.
pub fn version_json(build: &BuildInfo) -> Value {
    json!({"version": build.version})
}

/// Full build-info payload.
pub fn build_json(build: &BuildInfo) -> Value {
    serde_json::to_value(build).unwrap_or_else(|_| json!({}))
}

/// Register MCP HTTP routes on a Product OS server that carries [`McpHttpState`].
pub fn register_routes<E, X>(
    server: &mut ProductOSServer<McpHttpState, E, X>,
    mount: &HttpMountConfig,
) where
    E: product_os_async_executor::Executor<X>
        + product_os_async_executor::ExecutorPerform<X>
        + product_os_async_executor::Timer
        + 'static,
{
    server.add_post(&mount.mcp_path, mcp_post_handler);
    server.add_get(&mount.mcp_path, mcp_method_not_allowed_handler);
    if let Some(metadata) = &mount.protected_resource_metadata {
        if let Ok(path) = metadata.metadata_path() {
            server.add_get(&path, protected_resource_metadata_handler);
        }
    }
    // Retained as a compatibility alias; Streamable HTTP clients use the MCP endpoint itself.
    server.add_sse_handler(&mount.events_path, mcp_events_handler);
    server.add_get(&mount.health_path, health_handler);
    server.add_get(&mount.ready_path, ready_handler);
    server.add_get(&mount.version_path, version_handler);
    server.add_get(&mount.build_path, build_handler);
}

async fn mcp_post_handler(
    State(state): State<McpHttpState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response<Body>, StatusCode> {
    let trace = &state.mcp.built().log_trace;
    let auth_context = match crate::events::observe_http_auth(
        trace,
        state.authorizer.authenticate_with_trace(&headers, &state.mount, trace),
    ).await {
        Ok(context) => context,
        Err(error) => return auth_failure_response(&state, error),
    };
    if !state
        .mount
        .origin_allowed(headers.get("origin").and_then(|value| value.to_str().ok()))
    {
        return Err(StatusCode::FORBIDDEN);
    }
    if !accepts_media_type(&headers, "application/json")
        || !accepts_media_type(&headers, "text/event-stream")
    {
        return Err(StatusCode::NOT_ACCEPTABLE);
    }

    let method = body
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = body.get("params").unwrap_or(&Value::Null);
    let request_meta = params.get("_meta");
    let protocol_version = request_meta
        .and_then(|meta| meta.get(crate::protocol::apps::MCP_PROTOCOL_VERSION_META_KEY))
        .and_then(Value::as_str);
    let Some(protocol_version) = protocol_version else {
        return Ok(json_rpc_http_error(
            StatusCode::BAD_REQUEST,
            &body,
            -32602,
            "Missing required MCP protocol metadata",
            Value::Null,
        ));
    };
    let Some(client_capabilities) = request_meta
        .and_then(|meta| meta.get(crate::protocol::apps::MCP_CLIENT_CAPABILITIES_META_KEY))
    else {
        return Ok(json_rpc_http_error(
            StatusCode::BAD_REQUEST,
            &body,
            -32602,
            "Missing required client capabilities",
            Value::Null,
        ));
    };
    if !client_capabilities.is_object() {
        return Ok(json_rpc_http_error(
            StatusCode::BAD_REQUEST,
            &body,
            -32602,
            "Client capabilities must be an object",
            Value::Null,
        ));
    }

    let version_header = headers
        .get("mcp-protocol-version")
        .and_then(|value| value.to_str().ok());
    if version_header != Some(protocol_version) {
        return Ok(json_rpc_http_error(
            StatusCode::BAD_REQUEST,
            &body,
            -32020,
            "MCP protocol version header does not match request metadata",
            json!({"header": version_header, "body": protocol_version}),
        ));
    }
    if protocol_version != crate::protocol::apps::MCP_MODERN_PROTOCOL_VERSION {
        return Ok(json_rpc_http_error(
            StatusCode::BAD_REQUEST,
            &body,
            -32022,
            "Unsupported protocol version",
            json!({
                "supported": [crate::protocol::apps::MCP_MODERN_PROTOCOL_VERSION],
                "requested": protocol_version,
            }),
        ));
    }

    let method_header = headers
        .get("mcp-method")
        .and_then(|value| value.to_str().ok());
    if method_header != Some(method) {
        return Ok(json_rpc_http_error(
            StatusCode::BAD_REQUEST,
            &body,
            -32020,
            "MCP method header does not match request body",
            json!({"header": method_header, "body": method}),
        ));
    }

    let expected_name = match method {
        "tools/call" | "prompts/get" => params.get("name").and_then(Value::as_str),
        "resources/read" => params.get("uri").and_then(Value::as_str),
        _ => None,
    };
    let requires_name = matches!(method, "tools/call" | "prompts/get" | "resources/read");
    if requires_name && expected_name.is_none() {
        return Ok(json_rpc_http_error(
            StatusCode::BAD_REQUEST,
            &body,
            -32602,
            "MCP request is missing its name or URI",
            Value::Null,
        ));
    }
    if let Some(expected_name) = expected_name {
        let name_header = headers
            .get("mcp-name")
            .and_then(|value| value.to_str().ok());
        if name_header.and_then(decode_mcp_header_value).as_deref() != Some(expected_name) {
            return Ok(json_rpc_http_error(
                StatusCode::BAD_REQUEST,
                &body,
                -32020,
                "MCP name header does not match request body",
                json!({"header": name_header, "body": expected_name}),
            ));
        }
    }

    if method == "initialize" {
        return Ok(json_rpc_http_error(
            StatusCode::BAD_REQUEST,
            &body,
            -32600,
            "Modern MCP requests do not use initialize",
            Value::Null,
        ));
    }

    if let Some(metadata) = &state.mount.protected_resource_metadata {
        if !authentication_matches_resource(&auth_context, metadata) {
            return auth_failure_response(
                &state,
                McpHttpAuthError {
                    status: StatusCode::UNAUTHORIZED,
                    error: Some("invalid_token"),
                    scopes: Vec::new(),
                    description: Some(
                        "The access token was not issued for this MCP resource.".into(),
                    ),
                },
            );
        }
    }

    let required_scopes = match method {
        "tools/call" => params
            .get("name")
            .and_then(Value::as_str)
            .map(|tool_name| {
                let resolved_name = state.mcp.built().overlay.resolve_tool_name(tool_name);
                state
                    .mcp
                    .built()
                    .registry
                    .tool_required_scopes(&resolved_name)
            })
            .unwrap_or_default(),
        "resources/read" => params
            .get("uri")
            .and_then(Value::as_str)
            .map(|uri| state.mcp.built().registry.resource_required_scopes(uri))
            .unwrap_or_default(),
        "prompts/get" => params
            .get("name")
            .and_then(Value::as_str)
            .map(|name| state.mcp.built().registry.prompt_required_scopes(name))
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    if !required_scopes
        .iter()
        .all(|scope| auth_context.scopes.contains(scope))
    {
        return auth_failure_response(
            &state,
            McpHttpAuthError::insufficient_scope(required_scopes),
        );
    }

    let msg = JsonRpcMessage::from_value(body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let is_notification = matches!(msg, JsonRpcMessage::Notification { .. });
    let router = if authentication_context_is_populated(&auth_context) {
        state.mcp.router().with_authentication_context(auth_context)
    } else {
        state.mcp.router()
    };
    let outcome = dispatch_full(&router, msg).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if is_notification {
        return Response::builder()
            .status(StatusCode::ACCEPTED)
            .body(Body::empty())
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR);
    }

    let response = wrap_http_dispatch(outcome);
    if response.pointer("/error/code").and_then(Value::as_i64) == Some(-32601) {
        return Ok(json_response(StatusCode::NOT_FOUND, response));
    }
    Ok(json_response(StatusCode::OK, response))
}

fn authentication_context_is_populated(context: &McpAuthenticatedContext) -> bool {
    context.principal.is_some()
        || context.issuer.is_some()
        || !context.audience.is_empty()
        || !context.scopes.is_empty()
        || context.expires_at.is_some()
        || !context.claims.is_empty()
}

fn auth_failure_response(
    state: &McpHttpState,
    error: McpHttpAuthError,
) -> Result<Response<Body>, StatusCode> {
    let mut builder = Response::builder().status(error.status);
    if let Some(metadata) = state
        .mount
        .protected_resource_metadata
        .as_ref()
        .filter(|_| {
            matches!(
                error.status,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            )
        })
    {
        let scopes = if error.scopes.is_empty() {
            None
        } else {
            Some(error.scopes.join(" "))
        };
        let challenge = metadata
            .bearer_challenge_with_description(
                error.error,
                scopes.as_deref(),
                error.description.as_deref(),
            )
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        builder = builder.header("WWW-Authenticate", challenge);
    }
    builder
        .body(Body::empty())
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn protected_resource_metadata_handler(
    State(state): State<McpHttpState>,
) -> Result<Json<ProtectedResourceMetadata>, StatusCode> {
    state
        .mount
        .protected_resource_metadata
        .clone()
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

fn authentication_matches_resource(
    context: &McpAuthenticatedContext,
    metadata: &ProtectedResourceMetadata,
) -> bool {
    context
        .audience
        .iter()
        .any(|audience| audience == &metadata.resource)
        && context
            .issuer
            .as_ref()
            .is_some_and(|issuer| metadata.authorization_servers.contains(issuer))
}

fn decode_mcp_header_value(value: &str) -> Option<String> {
    if let Some(encoded) = value
        .strip_prefix("=?base64?")
        .and_then(|value| value.strip_suffix("?="))
    {
        String::from_utf8(BASE64.decode(encoded).ok()?).ok()
    } else {
        Some(value.to_string())
    }
}

async fn mcp_method_not_allowed_handler() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

async fn mcp_events_handler(
    State(state): State<McpHttpState>,
    headers: HeaderMap,
) -> Result<Response<Body>, StatusCode> {
    notification_stream(state, headers).await
}

async fn notification_stream(
    state: McpHttpState,
    headers: HeaderMap,
) -> Result<Response<Body>, StatusCode> {
    let trace = &state.mcp.built().log_trace;
    let auth_context = match crate::events::observe_http_auth(
        trace,
        state.authorizer.authenticate_with_trace(&headers, &state.mount, trace),
    ).await {
        Ok(context) => context,
        Err(error) => return auth_failure_response(&state, error),
    };
    if let Some(metadata) = &state.mount.protected_resource_metadata {
        if !authentication_matches_resource(&auth_context, metadata) {
            return auth_failure_response(
                &state,
                McpHttpAuthError {
                    status: StatusCode::UNAUTHORIZED,
                    error: Some("invalid_token"),
                    scopes: Vec::new(),
                    description: Some(
                        "The access token was not issued for this MCP resource.".into(),
                    ),
                },
            );
        }
    }
    if !state
        .mount
        .origin_allowed(headers.get("origin").and_then(|value| value.to_str().ok()))
    {
        return Err(StatusCode::FORBIDDEN);
    }
    if !accepts_media_type(&headers, "text/event-stream") {
        return Err(StatusCode::NOT_ACCEPTABLE);
    }
    let rx = state.notification_tx.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|msg| async move {
        msg.ok()
            .map(|data| Ok::<Event, Infallible>(Event::default().data(data)))
    });
    Ok(Sse::new(stream).into_response())
}

fn accepts_media_type(headers: &HeaderMap, expected: &str) -> bool {
    headers
        .get("accept")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|accept| {
            accept.split(',').any(|part| {
                let mut fields = part.trim().split(';');
                let matches = fields
                    .next()
                    .is_some_and(|media_type| media_type.trim().eq_ignore_ascii_case(expected));
                let quality = fields
                    .filter_map(|parameter| parameter.trim().strip_prefix("q="))
                    .find_map(|value| value.parse::<f32>().ok())
                    .unwrap_or(1.0);
                matches && quality > 0.0
            })
        })
}

fn json_response(status: StatusCode, value: Value) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(value.to_string()))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

fn json_rpc_http_error(
    status: StatusCode,
    request: &Value,
    code: i64,
    message: &str,
    data: Value,
) -> Response<Body> {
    let mut response = json!({
        "jsonrpc": "2.0",
        "error": {"code": code, "message": message, "data": data},
    });
    if let Some(id) = request.get("id") {
        response["id"] = id.clone();
    }
    json_response(status, response)
}

async fn health_handler() -> Result<Json<Value>, StatusCode> {
    Ok(Json(health_json()))
}

async fn ready_handler() -> Result<Json<Value>, StatusCode> {
    Ok(Json(ready_json()))
}

async fn version_handler(State(state): State<McpHttpState>) -> Result<Json<Value>, StatusCode> {
    Ok(Json(version_json(&state.build)))
}

async fn build_handler(State(state): State<McpHttpState>) -> Result<Json<Value>, StatusCode> {
    Ok(Json(build_json(&state.build)))
}

#[cfg(test)]
mod tests {
    use super::decode_mcp_header_value;

    #[test]
    fn mcp_name_header_decodes_base64_sentinel_and_preserves_plain_values() {
        assert_eq!(
            decode_mcp_header_value("get_weather").as_deref(),
            Some("get_weather")
        );
        assert_eq!(
            decode_mcp_header_value("=?base64?dWk6Ly8v5pel5pys?=").as_deref(),
            Some("ui:///日本")
        );
        assert!(decode_mcp_header_value("=?base64?not-base64?=").is_none());
    }
}

/// Deprecated alias — use [`register_routes`] with [`McpHttpState`].
pub fn mount_paths(_server: &ProductOSMcpServer, config: &HttpMountConfig) -> HttpMountConfig {
    config.clone()
}
