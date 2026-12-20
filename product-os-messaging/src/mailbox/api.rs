use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Extension, Path, Query, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    repository::{
        normalize_address, MailboxRepository, NewAttachment, NewOutboundMessage, NewRoute,
    },
    MailboxConfig, MailboxError, MailboxService, WebhookDispatcher,
};
use crate::{MailboxAttachment, MailboxEmail, SmtpEmailProvider};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<MailboxConfig>,
    pub repository: Arc<dyn MailboxRepository>,
    pub smtp: Arc<SmtpEmailProvider>,
    pub webhook_dispatcher: Arc<WebhookDispatcher>,
    pub worker_heartbeats: Arc<[AtomicU64; 2]>,
    rate_limits: Arc<Mutex<HashMap<String, VecDeque<u64>>>>,
}

impl AppState {
    pub fn new(service: MailboxService, smtp: SmtpEmailProvider) -> Result<Self, MailboxError> {
        let webhook_dispatcher = Arc::new(WebhookDispatcher::new(&service.config)?);
        let now = now_seconds().max(0) as u64;
        Ok(Self {
            config: Arc::new(service.config),
            repository: service.repository,
            smtp: Arc::new(smtp),
            webhook_dispatcher,
            worker_heartbeats: Arc::new([AtomicU64::new(now), AtomicU64::new(now)]),
            rate_limits: Arc::new(Mutex::new(HashMap::new())),
        })
    }
}

#[derive(Clone, Debug)]
struct AuthContext {
    consumer_id: String,
}

#[derive(Serialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

#[derive(Serialize)]
struct ErrorBody {
    code: &'static str,
    message: &'static str,
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    database: &'static str,
    storage: &'static str,
    queue: super::repository::HealthMetrics,
}

#[derive(Deserialize)]
pub struct CreateRouteRequest {
    application_id: String,
    event_id: Option<String>,
    address: String,
    #[serde(default)]
    aliases: Vec<String>,
    retention_seconds: Option<i64>,
    webhook_url: Option<String>,
}

#[derive(Deserialize)]
pub struct UpdateRouteRequest {
    retention_seconds: Option<i64>,
    webhook_url: Option<String>,
    clear_webhook: Option<bool>,
}

#[derive(Deserialize)]
pub struct AddAliasRequest {
    address: String,
}

#[derive(Deserialize, Serialize)]
pub struct OutboundAttachmentRequest {
    filename: String,
    content_type: String,
    data_base64: String,
}

#[derive(Deserialize, Serialize)]
pub struct OutboundRequest {
    route_id: String,
    from_address: Option<String>,
    from_name: Option<String>,
    recipients: Vec<String>,
    reply_to: Option<String>,
    subject: String,
    text_body: String,
    html_body: Option<String>,
    in_reply_to: Option<String>,
    references: Option<Vec<String>>,
    #[serde(default)]
    attachments: Vec<OutboundAttachmentRequest>,
}

#[derive(Deserialize)]
pub struct ChangesQuery {
    cursor: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
pub struct RouteListQuery {
    after: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
pub struct MessageListQuery {
    #[serde(rename = "from")]
    from_timestamp: Option<i64>,
    #[serde(rename = "to")]
    to_timestamp: Option<i64>,
    cursor: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
pub struct CursorAckRequest {
    cursor: String,
}

#[derive(Deserialize)]
pub struct DeliveryStatusRequest {
    state: String,
}

#[derive(Serialize)]
struct CursorAckResponse {
    acknowledged_sequence: i64,
}

#[derive(Serialize)]
struct OutboundResponse {
    id: String,
    state: String,
    created_at: i64,
    idempotent_replay: bool,
}

pub fn health_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .with_state(state)
}

pub fn router(state: Arc<AppState>) -> Router {
    let max_body = state
        .config
        .maximum_message_bytes
        .saturating_mul(2)
        .max(2 * 1024 * 1024);
    let protected = Router::new()
        .route("/v1/routes", get(list_routes).post(create_route))
        .route("/v1/routes/{route_id}", get(get_route).patch(update_route))
        .route("/v1/routes/{route_id}/messages", get(list_messages))
        .route("/v1/routes/{route_id}/disable", post(disable_route))
        .route("/v1/routes/{route_id}/aliases", post(add_alias))
        .route(
            "/v1/routes/{route_id}/aliases/{alias}",
            delete(remove_alias),
        )
        .route("/v1/outbound", post(queue_outbound))
        .route("/v1/outbound/{message_id}/delivery", post(report_delivery))
        .route("/v1/changes", get(list_changes))
        .route("/v1/messages/{message_id}", get(get_message))
        .route("/v1/messages/{message_id}/raw", get(get_raw_message))
        .route(
            "/v1/messages/{message_id}/attachments/{attachment_id}",
            get(get_attachment),
        )
        .route("/v1/cursors/ack", post(acknowledge_cursor))
        .route_layer(middleware::from_fn_with_state(state.clone(), authenticate));

    Router::new()
        .route("/healthz", get(health))
        .merge(protected)
        .layer(DefaultBodyLimit::max(max_body))
        .with_state(state)
}

async fn authenticate(
    State(state): State<Arc<AppState>>,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(token) = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.strip_prefix("Bearer "))
    else {
        return ApiError(MailboxError::Unauthorized).into_response();
    };
    let consumer_id = state
        .config
        .consumer_tokens
        .iter()
        .find_map(|(consumer_id, tokens)| {
            tokens
                .iter()
                .any(|candidate| {
                    product_os_security::constant_time_eq(candidate.as_bytes(), token.as_bytes())
                })
                .then(|| consumer_id.clone())
        });
    let Some(consumer_id) = consumer_id else {
        return ApiError(MailboxError::Unauthorized).into_response();
    };
    request.extensions_mut().insert(AuthContext {
        consumer_id: consumer_id.clone(),
    });
    let path = request.uri().path();
    let (limit, class) = if path == "/v1/routes" && request.method() == axum::http::Method::POST {
        (10, "route-create")
    } else if path == "/v1/outbound" {
        (30, "outbound")
    } else if path.contains("/attachments/") {
        (60, "attachment")
    } else {
        (120, "api")
    };
    if !state.allow_request(&consumer_id, class, limit) {
        return (StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded").into_response();
    }
    next.run(request).await
}

async fn health(State(state): State<Arc<AppState>>) -> Response {
    if state.repository.database_health().is_err() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let now = now_seconds().max(0) as u64;
    if state
        .worker_heartbeats
        .iter()
        .any(|heartbeat| now.saturating_sub(heartbeat.load(Ordering::Relaxed)) > 90)
    {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    match state.repository.health_metrics() {
        Ok(queue) => Json(HealthResponse {
            status: "ok",
            database: "ok",
            storage: "ok",
            queue,
        })
        .into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

impl AppState {
    fn allow_request(&self, consumer: &str, class: &str, limit: usize) -> bool {
        let now = now_seconds().max(0) as u64;
        let key = format!("{consumer}:{class}");
        let Ok(mut limits) = self.rate_limits.lock() else {
            return false;
        };
        let bucket = limits.entry(key).or_default();
        while bucket
            .front()
            .is_some_and(|time| now.saturating_sub(*time) >= 60)
        {
            bucket.pop_front();
        }
        if bucket.len() >= limit {
            return false;
        }
        bucket.push_back(now);
        true
    }
}

async fn create_route(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Json(request): Json<CreateRouteRequest>,
) -> Result<(StatusCode, Json<super::repository::RouteRecord>), ApiError> {
    validate_identifier(&request.application_id)?;
    if let Some(event_id) = &request.event_id {
        validate_identifier(event_id)?;
    }
    let address = normalize_address(&request.address)?;
    let aliases = request
        .aliases
        .iter()
        .map(|value| normalize_address(value))
        .collect::<Result<Vec<_>, _>>()?;
    let webhook_url = validate_webhook_url(&state.config, request.webhook_url.as_deref())?;
    let route = state.repository.create_route(NewRoute {
        consumer_id: auth.consumer_id,
        application_id: request.application_id,
        event_id: request.event_id,
        address,
        aliases,
        retention_seconds: request.retention_seconds,
        webhook_url,
    })?;
    Ok((StatusCode::CREATED, Json(route)))
}

async fn get_route(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Path(route_id): Path<String>,
) -> Result<Json<super::repository::RouteRecord>, ApiError> {
    Ok(Json(
        state.repository.get_route(&auth.consumer_id, &route_id)?,
    ))
}

async fn list_routes(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Query(query): Query<RouteListQuery>,
) -> Result<Json<super::repository::RoutePage>, ApiError> {
    Ok(Json(state.repository.list_routes(
        &auth.consumer_id,
        query.after.as_deref(),
        query.limit.unwrap_or(50),
    )?))
}

async fn update_route(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Path(route_id): Path<String>,
    Json(request): Json<UpdateRouteRequest>,
) -> Result<Json<super::repository::RouteRecord>, ApiError> {
    let webhook = if request.clear_webhook.unwrap_or(false) {
        Some(None)
    } else if let Some(url) = request.webhook_url.as_deref() {
        Some(Some(
            validate_webhook_url(&state.config, Some(url))?.ok_or(MailboxError::InvalidRequest)?,
        ))
    } else {
        None
    };
    let route = state.repository.update_route(
        &auth.consumer_id,
        &route_id,
        request.retention_seconds,
        webhook.as_ref().map(|value| value.as_deref()),
    )?;
    Ok(Json(route))
}

async fn disable_route(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Path(route_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .repository
        .disable_route(&auth.consumer_id, &route_id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn add_alias(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Path(route_id): Path<String>,
    Json(request): Json<AddAliasRequest>,
) -> Result<StatusCode, ApiError> {
    let alias = normalize_address(&request.address)?;
    state
        .repository
        .add_alias(&auth.consumer_id, &route_id, &alias)?;
    Ok(StatusCode::CREATED)
}

async fn remove_alias(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Path((route_id, alias)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    state
        .repository
        .remove_alias(&auth.consumer_id, &route_id, &alias)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn queue_outbound(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    headers: HeaderMap,
    Json(request): Json<OutboundRequest>,
) -> Result<(StatusCode, Json<OutboundResponse>), ApiError> {
    let request_fingerprint = STANDARD.encode(product_os_security::create_hash(
        &serde_json::to_vec(&request).map_err(|_| MailboxError::InvalidRequest)?,
        None,
    ));
    let idempotency_key = headers
        .get("Idempotency-Key")
        .and_then(|value| value.to_str().ok())
        .filter(|value| {
            !value.trim().is_empty() && value.len() <= 128 && !value.chars().any(char::is_control)
        })
        .ok_or(MailboxError::InvalidRequest)?
        .to_owned();
    if request.subject.trim().is_empty()
        || request.subject.len() > 998
        || request.text_body.is_empty()
        || request.subject.chars().any(char::is_control)
        || request
            .from_name
            .as_ref()
            .is_some_and(|name| name.len() > 256 || name.chars().any(char::is_control))
    {
        return Err(MailboxError::InvalidRequest.into());
    }
    if request
        .in_reply_to
        .as_deref()
        .is_some_and(|value| !valid_message_id_list(value))
        || request.references.as_ref().is_some_and(|values| {
            values.len() > 50 || values.iter().any(|value| !valid_message_id_list(value))
        })
    {
        return Err(MailboxError::InvalidRequest.into());
    }
    let route = state
        .repository
        .get_route(&auth.consumer_id, &request.route_id)?;
    if !route.enabled {
        return Err(MailboxError::NotFound.into());
    }
    let from_address =
        normalize_address(request.from_address.as_deref().unwrap_or(&route.address))?;
    if from_address != route.address {
        return Err(MailboxError::InvalidRequest.into());
    }
    let recipients = request
        .recipients
        .iter()
        .map(|value| normalize_address(value))
        .collect::<Result<Vec<_>, _>>()?;
    if recipients.is_empty() || recipients.len() > 25 {
        return Err(MailboxError::InvalidRequest.into());
    }
    let reply_to = request
        .reply_to
        .as_deref()
        .map(normalize_address)
        .transpose()?;
    if let Some(reply_to) = &reply_to {
        let valid = reply_to == &route.address
            || state
                .repository
                .address_belongs_to_route(&auth.consumer_id, &route.id, reply_to)?;
        if !valid {
            return Err(MailboxError::InvalidRequest.into());
        }
    }

    let mut attachments = Vec::with_capacity(request.attachments.len());
    let mut total_attachment_bytes = 0usize;
    for item in request.attachments {
        let filename = super::mime::sanitize_filename(item.filename);
        let content_type = item.content_type.trim().to_ascii_lowercase();
        if content_type.is_empty() || content_type.chars().any(char::is_control) {
            return Err(MailboxError::InvalidRequest.into());
        }
        let bytes = STANDARD
            .decode(item.data_base64)
            .map_err(|_| MailboxError::InvalidRequest)?;
        if bytes.len() > state.config.maximum_attachment_bytes {
            return Err(MailboxError::MessageTooLarge.into());
        }
        total_attachment_bytes = total_attachment_bytes.saturating_add(bytes.len());
        attachments.push(NewAttachment {
            id: Uuid::new_v4().to_string(),
            filename,
            content_type,
            bytes,
        });
    }
    if total_attachment_bytes > state.config.maximum_message_bytes {
        return Err(MailboxError::MessageTooLarge.into());
    }
    let message_id = format!(
        "<{}@{}>",
        Uuid::new_v4(),
        from_address
            .rsplit_once('@')
            .map(|(_, domain)| domain)
            .unwrap_or("localhost")
    );
    let in_reply_to = request.in_reply_to.clone();
    let references = request.references.clone().unwrap_or_default();
    let email = MailboxEmail {
        message_id: message_id.clone(),
        from_address: from_address.clone(),
        from_name: request.from_name,
        recipients: recipients.clone(),
        reply_to: reply_to.clone(),
        in_reply_to: request.in_reply_to,
        references: request.references.map(|values| values.join(" ")),
        subject: request.subject.clone(),
        text_body: request.text_body.clone(),
        html_body: request.html_body.clone(),
        attachments: attachments
            .iter()
            .map(|attachment| MailboxAttachment {
                filename: attachment.filename.clone(),
                content_type: attachment.content_type.clone(),
                bytes: attachment.bytes.clone(),
            })
            .collect(),
    };
    let raw_message = SmtpEmailProvider::format_mailbox_message(&email)
        .map_err(|_| MailboxError::InvalidRequest)?;
    if raw_message.len() > state.config.maximum_message_bytes {
        return Err(MailboxError::MessageTooLarge.into());
    }
    let (summary, created) = state.repository.queue_outbound(NewOutboundMessage {
        consumer_id: auth.consumer_id,
        route_id: route.id,
        idempotency_key,
        request_hash: request_fingerprint,
        from_address,
        recipients,
        reply_to,
        subject: request.subject,
        message_id_header: message_id,
        in_reply_to,
        references,
        text_body: request.text_body,
        html_body: request.html_body,
        raw_message,
        attachments,
    })?;
    Ok((
        if created {
            StatusCode::ACCEPTED
        } else {
            StatusCode::OK
        },
        Json(OutboundResponse {
            id: summary.id,
            state: summary.state,
            created_at: summary.created_at,
            idempotent_replay: !created,
        }),
    ))
}

async fn list_changes(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Query(query): Query<ChangesQuery>,
) -> Result<Json<super::repository::ChangePage>, ApiError> {
    Ok(Json(state.repository.list_changes(
        &auth.consumer_id,
        query.cursor.as_deref(),
        query.limit.unwrap_or(50),
    )?))
}

async fn get_message(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Path(message_id): Path<String>,
) -> Result<Json<super::repository::MessageRecord>, ApiError> {
    Ok(Json(
        state
            .repository
            .get_message(&auth.consumer_id, &message_id)?,
    ))
}

async fn list_messages(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Path(route_id): Path<String>,
    Query(query): Query<MessageListQuery>,
) -> Result<Json<super::repository::MessagePage>, ApiError> {
    let from_timestamp = query.from_timestamp.ok_or(MailboxError::InvalidRequest)?;
    let to_timestamp = query.to_timestamp.ok_or(MailboxError::InvalidRequest)?;
    if from_timestamp >= to_timestamp {
        return Err(MailboxError::InvalidRequest.into());
    }
    Ok(Json(state.repository.list_messages(
        &auth.consumer_id,
        &route_id,
        from_timestamp,
        to_timestamp,
        query.cursor.as_deref(),
        query.limit.unwrap_or(50),
    )?))
}

async fn get_raw_message(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Path(message_id): Path<String>,
) -> Result<Response, ApiError> {
    let bytes = state.repository.read_raw(&auth.consumer_id, &message_id)?;
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("message/rfc822"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

async fn get_attachment(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Path((message_id, attachment_id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let (metadata, stream) =
        state
            .repository
            .read_attachment(&auth.consumer_id, &message_id, &attachment_id)?;
    let mut response = Response::new(Body::from_stream(stream));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&metadata.content_type)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!(
            "attachment; filename=\"{}\"",
            ascii_filename(&metadata.filename)
        ))
        .unwrap_or(HeaderValue::from_static("attachment")),
    );
    response.headers_mut().insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&metadata.size_bytes.to_string())
            .unwrap_or(HeaderValue::from_static("0")),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

async fn acknowledge_cursor(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Json(request): Json<CursorAckRequest>,
) -> Result<Json<CursorAckResponse>, ApiError> {
    let sequence = state
        .repository
        .acknowledge_cursor(&auth.consumer_id, &request.cursor)?;
    Ok(Json(CursorAckResponse {
        acknowledged_sequence: sequence,
    }))
}

async fn report_delivery(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthContext>,
    Path(message_id): Path<String>,
    Json(request): Json<DeliveryStatusRequest>,
) -> Result<StatusCode, ApiError> {
    state
        .repository
        .set_delivery_state(&auth.consumer_id, &message_id, &request.state)?;
    Ok(StatusCode::NO_CONTENT)
}

fn validate_identifier(value: &str) -> Result<(), MailboxError> {
    if value.trim().is_empty() || value.len() > 128 || value.chars().any(char::is_control) {
        Err(MailboxError::InvalidRequest)
    } else {
        Ok(())
    }
}

fn valid_message_id_list(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 2_000
        && !value.chars().any(char::is_control)
        && value.split_whitespace().all(|item| {
            item.starts_with('<')
                && item.ends_with('>')
                && item[1..item.len().saturating_sub(1)].contains('@')
        })
}

fn validate_webhook_url(
    config: &MailboxConfig,
    value: Option<&str>,
) -> Result<Option<String>, MailboxError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let url = url::Url::parse(value).map_err(|_| MailboxError::InvalidRequest)?;
    let host = url
        .host_str()
        .ok_or(MailboxError::InvalidRequest)?
        .to_ascii_lowercase();
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() != Some(443)
        || !config
            .webhook_allowed_hosts
            .iter()
            .any(|allowed| allowed == &host)
    {
        return Err(MailboxError::InvalidRequest);
    }
    Ok(Some(url.to_string()))
}

fn ascii_filename(value: &str) -> String {
    value
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
        .take(100)
        .collect()
}

impl From<MailboxError> for ApiError {
    fn from(error: MailboxError) -> Self {
        Self(error)
    }
}

struct ApiError(MailboxError);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self.0 {
            MailboxError::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "authorization failed",
            ),
            MailboxError::NotFound => {
                (StatusCode::NOT_FOUND, "not_found", "resource was not found")
            }
            MailboxError::Conflict => (
                StatusCode::CONFLICT,
                "conflict",
                "resource conflicts with an existing resource",
            ),
            MailboxError::CursorExpired => (
                StatusCode::GONE,
                "cursor_expired",
                "cursor expired; restart synchronization from an empty cursor",
            ),
            MailboxError::PayloadExpired => (
                StatusCode::GONE,
                "message_expired",
                "message payload expired under its retention policy",
            ),
            MailboxError::CapacityExceeded => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "capacity_exceeded",
                "configured mailbox size limit was exceeded",
            ),
            MailboxError::MessageTooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "message_too_large",
                "message exceeds the configured size limit",
            ),
            MailboxError::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "request is invalid",
            ),
            _ => (
                StatusCode::SERVICE_UNAVAILABLE,
                "mailbox_unavailable",
                "mailbox service is temporarily unavailable",
            ),
        };
        (
            status,
            Json(ErrorEnvelope {
                error: ErrorBody { code, message },
            }),
        )
            .into_response()
    }
}

pub(crate) fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs() as i64)
        .unwrap_or(0)
}
