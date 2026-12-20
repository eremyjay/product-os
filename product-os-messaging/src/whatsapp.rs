//! WhatsApp Business Platform Cloud API delivery and webhook value helpers.
//!
//! This module sends text messages and approved templates through Meta's
//! versioned Graph API endpoint. Webhook parsing and signature verification
//! are pure helpers; hosting, persistence, account checks, and replay handling
//! remain the consuming application's responsibility.

use std::{env, fmt, time::Duration};

use product_os_request::{
    BodyBytes, Method, ProductOSClient, ProductOSRequestClient, ProductOSRequestError,
    ProductOSRequester, ProductOSResponse, StatusCode,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{DeliveryReceipt, MessagingError, OutboundMessage, OutboundProvider};

const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_API_RESPONSE_BYTES: usize = 64 * 1024;
const WHATSAPP_WEBHOOK_OBJECT: &str = "whatsapp_business_account";

/// Configuration for the WhatsApp Cloud API provider.
///
/// Secret and phone-number values are intentionally private and redacted from
/// debug output. Supply the Graph API version explicitly; this crate does not
/// silently move consumers to a different API version.
#[derive(Clone)]
pub struct WhatsAppCloudApiConfig {
    access_token: String,
    phone_number_id: String,
    graph_api_version: String,
    request_timeout: Duration,
}

impl WhatsAppCloudApiConfig {
    /// Creates configuration for one WhatsApp Business phone number.
    pub fn new(
        access_token: impl Into<String>,
        phone_number_id: impl Into<String>,
        graph_api_version: impl Into<String>,
    ) -> Self {
        Self {
            access_token: access_token.into(),
            phone_number_id: phone_number_id.into(),
            graph_api_version: graph_api_version.into(),
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
        }
    }

    /// Sets the bounded timeout for one API request.
    pub fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    /// Loads the required Cloud API values from environment variables.
    ///
    /// Required variables are `WHATSAPP_CLOUD_API_ACCESS_TOKEN`,
    /// `WHATSAPP_CLOUD_API_PHONE_NUMBER_ID`, and
    /// `WHATSAPP_CLOUD_API_GRAPH_API_VERSION`. The optional
    /// `WHATSAPP_CLOUD_API_TIMEOUT_SECONDS` defaults to 30 and is limited to
    /// 1 through 120 seconds.
    pub fn from_env() -> Result<Self, MessagingError> {
        let access_token = env::var("WHATSAPP_CLOUD_API_ACCESS_TOKEN")
            .map_err(|_| MessagingError::Configuration)?;
        let phone_number_id = env::var("WHATSAPP_CLOUD_API_PHONE_NUMBER_ID")
            .map_err(|_| MessagingError::Configuration)?;
        let graph_api_version = env::var("WHATSAPP_CLOUD_API_GRAPH_API_VERSION")
            .map_err(|_| MessagingError::Configuration)?;
        let timeout = env::var("WHATSAPP_CLOUD_API_TIMEOUT_SECONDS")
            .ok()
            .map(|value| {
                value
                    .parse::<u64>()
                    .map(Duration::from_secs)
                    .map_err(|_| MessagingError::Configuration)
            })
            .transpose()?
            .unwrap_or(DEFAULT_REQUEST_TIMEOUT);

        Ok(Self::new(access_token, phone_number_id, graph_api_version)
            .with_request_timeout(timeout))
    }

    fn validate(&self) -> Result<(), MessagingError> {
        if self.access_token.trim().is_empty()
            || !self.access_token.is_ascii()
            || self
                .access_token
                .bytes()
                .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
            || self.phone_number_id.is_empty()
            || !self
                .phone_number_id
                .bytes()
                .all(|byte| byte.is_ascii_digit())
            || !is_graph_api_version(&self.graph_api_version)
            || self.request_timeout.is_zero()
            || self.request_timeout > MAX_REQUEST_TIMEOUT
        {
            return Err(MessagingError::Configuration);
        }
        Ok(())
    }
}

impl fmt::Debug for WhatsAppCloudApiConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WhatsAppCloudApiConfig")
            .field("access_token", &"[redacted]")
            .field("phone_number_id", &"[redacted]")
            .field("graph_api_version", &self.graph_api_version)
            .field("request_timeout", &self.request_timeout)
            .finish()
    }
}

/// Text or template content accepted by the WhatsApp Cloud API provider.
#[derive(Clone, PartialEq, Eq)]
pub enum WhatsAppMessage {
    Text(WhatsAppTextMessage),
    Template(WhatsAppTemplateMessage),
}

impl fmt::Debug for WhatsAppMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(message) => formatter.debug_tuple("Text").field(message).finish(),
            Self::Template(message) => formatter.debug_tuple("Template").field(message).finish(),
        }
    }
}

/// A plain text message addressed to one E.164 phone number.
#[derive(Clone, PartialEq, Eq)]
pub struct WhatsAppTextMessage {
    pub to: String,
    pub body: String,
}

impl WhatsAppTextMessage {
    /// Creates a text message for an E.164 recipient.
    pub fn new(to: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            to: to.into(),
            body: body.into(),
        }
    }
}

impl fmt::Debug for WhatsAppTextMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WhatsAppTextMessage")
            .field("to", &"[redacted]")
            .field("body", &"[redacted]")
            .finish()
    }
}

/// An approved template message with an explicit locale and parameter values.
#[derive(Clone, PartialEq, Eq)]
pub struct WhatsAppTemplateMessage {
    pub to: String,
    pub name: String,
    pub language_code: String,
    pub components: Vec<WhatsAppTemplateComponent>,
}

impl WhatsAppTemplateMessage {
    /// Creates a template message with its approved name, locale, and values.
    pub fn new(
        to: impl Into<String>,
        name: impl Into<String>,
        language_code: impl Into<String>,
        components: Vec<WhatsAppTemplateComponent>,
    ) -> Self {
        Self {
            to: to.into(),
            name: name.into(),
            language_code: language_code.into(),
            components,
        }
    }
}

impl fmt::Debug for WhatsAppTemplateMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WhatsAppTemplateMessage")
            .field("to", &"[redacted]")
            .field("name", &self.name)
            .field("language_code", &self.language_code)
            .field("components", &"[redacted]")
            .finish()
    }
}

/// Supported template component locations for the v1 provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhatsAppTemplateComponentKind {
    Header,
    Body,
    /// A quick-reply button parameter. The index is zero-based.
    QuickReplyButton {
        index: u8,
    },
}

/// A supported text or quick-reply parameter component.
#[derive(Clone, PartialEq, Eq)]
pub struct WhatsAppTemplateComponent {
    pub kind: WhatsAppTemplateComponentKind,
    pub parameters: Vec<WhatsAppTemplateParameter>,
}

impl WhatsAppTemplateComponent {
    /// Creates a text value for a template header.
    pub fn header_text(value: impl Into<String>) -> Self {
        Self {
            kind: WhatsAppTemplateComponentKind::Header,
            parameters: vec![WhatsAppTemplateParameter::Text(value.into())],
        }
    }

    /// Creates ordered text values for a template body.
    pub fn body_text(values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            kind: WhatsAppTemplateComponentKind::Body,
            parameters: values
                .into_iter()
                .map(|value| WhatsAppTemplateParameter::Text(value.into()))
                .collect(),
        }
    }

    /// Creates a quick-reply button payload component.
    pub fn quick_reply_button(index: u8, payload: impl Into<String>) -> Self {
        Self {
            kind: WhatsAppTemplateComponentKind::QuickReplyButton { index },
            parameters: vec![WhatsAppTemplateParameter::Payload(payload.into())],
        }
    }
}

impl fmt::Debug for WhatsAppTemplateComponent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WhatsAppTemplateComponent")
            .field("kind", &self.kind)
            .field("parameters", &"[redacted]")
            .finish()
    }
}

/// Parameter kinds supported by the v1 text-template API.
#[derive(Clone, PartialEq, Eq)]
pub enum WhatsAppTemplateParameter {
    Text(String),
    Payload(String),
}

impl fmt::Debug for WhatsAppTemplateParameter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Text(_) => "Text([redacted])",
            Self::Payload(_) => "Payload([redacted])",
        })
    }
}

/// WhatsApp Cloud API implementation of the generic outbound provider.
pub struct WhatsAppCloudApiProvider {
    config: WhatsAppCloudApiConfig,
    client: ProductOSRequestClient,
}

impl WhatsAppCloudApiProvider {
    /// Creates a provider with the configured timeout and restricted Product
    /// OS TLS provider.
    pub fn new(config: WhatsAppCloudApiConfig) -> Result<Self, MessagingError> {
        config.validate()?;
        let mut requester = ProductOSRequester::new();
        requester.use_webpki_roots(true);
        requester.set_timeout(config.request_timeout.as_millis() as u64);
        requester.set_connect_timeout(config.request_timeout.as_millis() as u64);
        requester.set_redirect_policy(product_os_request::RedirectPolicy::None);
        let mut client = ProductOSRequestClient::new();
        client
            .try_build(&requester)
            .map_err(|_| MessagingError::Configuration)?;
        Ok(Self { config, client })
    }

    /// Creates a provider from the documented `WHATSAPP_CLOUD_API_*` values.
    pub fn from_env() -> Result<Self, MessagingError> {
        Self::new(WhatsAppCloudApiConfig::from_env()?)
    }

    async fn send_whatsapp(
        &self,
        message: WhatsAppMessage,
    ) -> Result<DeliveryReceipt, MessagingError> {
        let payload = build_request_payload(&message)?;
        let endpoint = format!(
            "https://graph.facebook.com/{}/{}/messages",
            self.config.graph_api_version, self.config.phone_number_id
        );
        send_payload(&self.client, &endpoint, &self.config.access_token, &payload).await
    }
}

#[async_trait::async_trait]
impl OutboundProvider for WhatsAppCloudApiProvider {
    async fn send(&self, message: OutboundMessage) -> Result<DeliveryReceipt, MessagingError> {
        match message {
            OutboundMessage::WhatsApp(message) => self.send_whatsapp(message).await,
            OutboundMessage::Email(_) => Err(MessagingError::InvalidMessage),
        }
    }
}

/// A supported inbound WhatsApp text message decoded from a webhook payload.
#[derive(Clone, PartialEq, Eq)]
pub struct WhatsAppInboundTextMessage {
    pub id: String,
    pub from: String,
    pub timestamp: String,
    pub phone_number_id: String,
    pub text: String,
}

impl fmt::Debug for WhatsAppInboundTextMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WhatsAppInboundTextMessage")
            .field("id", &self.id)
            .field("from", &"[redacted]")
            .field("timestamp", &self.timestamp)
            .field("phone_number_id", &"[redacted]")
            .field("text", &"[redacted]")
            .finish()
    }
}

/// Supported delivery state values from a WhatsApp status webhook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhatsAppDeliveryState {
    Sent,
    Delivered,
    Read,
    Failed,
}

impl WhatsAppDeliveryState {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "sent" => Some(Self::Sent),
            "delivered" => Some(Self::Delivered),
            "read" => Some(Self::Read),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// Delivery-status value decoded from a WhatsApp webhook payload.
#[derive(Clone, PartialEq, Eq)]
pub struct WhatsAppDeliveryStatus {
    pub id: String,
    pub recipient_id: String,
    pub timestamp: String,
    pub phone_number_id: String,
    pub state: WhatsAppDeliveryState,
}

impl fmt::Debug for WhatsAppDeliveryStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WhatsAppDeliveryStatus")
            .field("id", &self.id)
            .field("recipient_id", &"[redacted]")
            .field("timestamp", &self.timestamp)
            .field("phone_number_id", &"[redacted]")
            .field("state", &self.state)
            .finish()
    }
}

/// Supported values collected from all entries in one webhook payload.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct WhatsAppWebhookEvents {
    pub messages: Vec<WhatsAppInboundTextMessage>,
    pub statuses: Vec<WhatsAppDeliveryStatus>,
}

impl fmt::Debug for WhatsAppWebhookEvents {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WhatsAppWebhookEvents")
            .field("message_count", &self.messages.len())
            .field("status_count", &self.statuses.len())
            .finish()
    }
}

/// Parses supported inbound text and delivery-status values from raw webhook
/// JSON. Unknown fields and unsupported message or status types are ignored.
pub fn parse_webhook_payload(raw_body: &[u8]) -> Result<WhatsAppWebhookEvents, MessagingError> {
    let envelope: RawWebhookEnvelope =
        serde_json::from_slice(raw_body).map_err(|_| MessagingError::InvalidWebhookPayload)?;
    if envelope.object.as_deref() != Some(WHATSAPP_WEBHOOK_OBJECT) {
        return Err(MessagingError::InvalidWebhookPayload);
    }
    let entries = envelope
        .entry
        .ok_or(MessagingError::InvalidWebhookPayload)?;
    let mut events = WhatsAppWebhookEvents::default();

    for entry in entries {
        for change in entry.changes {
            if change.field.as_deref() != Some("messages") {
                continue;
            }
            let value = change.value.ok_or(MessagingError::InvalidWebhookPayload)?;
            let value: RawWebhookValue =
                serde_json::from_value(value).map_err(|_| MessagingError::InvalidWebhookPayload)?;

            for message in value.messages {
                if message.kind.as_deref() != Some("text") {
                    continue;
                }
                let phone_number_id = value
                    .metadata
                    .as_ref()
                    .and_then(|metadata| metadata.phone_number_id.as_deref())
                    .filter(|value| !value.is_empty())
                    .ok_or(MessagingError::InvalidWebhookPayload)?;
                let id = required_nonempty(message.id)?;
                let from = required_nonempty(message.from)?;
                let timestamp = required_timestamp(message.timestamp)?;
                let text = message
                    .text
                    .as_ref()
                    .and_then(|text| text.get("body"))
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                    .ok_or(MessagingError::InvalidWebhookPayload)?;
                events.messages.push(WhatsAppInboundTextMessage {
                    id,
                    from,
                    timestamp,
                    phone_number_id: phone_number_id.to_owned(),
                    text: text.to_owned(),
                });
            }

            for status in value.statuses {
                let Some(state) = status
                    .status
                    .as_deref()
                    .and_then(WhatsAppDeliveryState::parse)
                else {
                    continue;
                };
                let phone_number_id = value
                    .metadata
                    .as_ref()
                    .and_then(|metadata| metadata.phone_number_id.as_deref())
                    .filter(|value| !value.is_empty())
                    .ok_or(MessagingError::InvalidWebhookPayload)?;
                events.statuses.push(WhatsAppDeliveryStatus {
                    id: required_nonempty(status.id)?,
                    recipient_id: required_nonempty(status.recipient_id)?,
                    timestamp: required_timestamp(status.timestamp)?,
                    phone_number_id: phone_number_id.to_owned(),
                    state,
                });
            }
        }
    }

    Ok(events)
}

/// Verifies Meta's `X-Hub-Signature-256` value against the exact raw request
/// body. The app secret is borrowed for this call and is not retained.
pub fn verify_webhook_signature(
    raw_body: &[u8],
    signature_header: &str,
    app_secret: &str,
) -> Result<(), MessagingError> {
    let signature =
        decode_signature_header(signature_header).ok_or(MessagingError::InvalidWebhookSignature)?;
    if app_secret.is_empty()
        || !product_os_security::verify_hmac_sha256(app_secret.as_bytes(), raw_body, &signature)
    {
        return Err(MessagingError::InvalidWebhookSignature);
    }
    Ok(())
}

fn build_request_payload(message: &WhatsAppMessage) -> Result<Value, MessagingError> {
    match message {
        WhatsAppMessage::Text(message) => {
            validate_recipient(&message.to)?;
            if message.body.trim().is_empty() {
                return Err(MessagingError::InvalidMessage);
            }
            Ok(json!({
                "messaging_product": "whatsapp",
                "to": message.to,
                "type": "text",
                "text": { "body": message.body },
            }))
        }
        WhatsAppMessage::Template(message) => {
            validate_recipient(&message.to)?;
            if !is_template_name(&message.name)
                || message.language_code.trim().is_empty()
                || !message.language_code.is_ascii()
                || message
                    .components
                    .iter()
                    .any(|component| !valid_component(component))
            {
                return Err(MessagingError::InvalidMessage);
            }
            let components = message
                .components
                .iter()
                .map(template_component_json)
                .collect::<Vec<_>>();
            let mut template = json!({
                "name": message.name,
                "language": { "code": message.language_code },
            });
            if !components.is_empty() {
                template["components"] = json!(components);
            }
            Ok(json!({
                "messaging_product": "whatsapp",
                "to": message.to,
                "type": "template",
                "template": template,
            }))
        }
    }
}

fn valid_component(component: &WhatsAppTemplateComponent) -> bool {
    match component.kind {
        WhatsAppTemplateComponentKind::Header | WhatsAppTemplateComponentKind::Body => {
            component
                .parameters
                .iter()
                .all(|parameter| matches!(parameter, WhatsAppTemplateParameter::Text(value) if !value.is_empty()))
        }
        WhatsAppTemplateComponentKind::QuickReplyButton { .. } => {
            matches!(component.parameters.as_slice(), [WhatsAppTemplateParameter::Payload(value)] if !value.is_empty())
        }
    }
}

fn template_component_json(component: &WhatsAppTemplateComponent) -> Value {
    let parameters = component
        .parameters
        .iter()
        .map(|parameter| match parameter {
            WhatsAppTemplateParameter::Text(value) => json!({ "type": "text", "text": value }),
            WhatsAppTemplateParameter::Payload(value) => {
                json!({ "type": "payload", "payload": value })
            }
        })
        .collect::<Vec<_>>();

    match component.kind {
        WhatsAppTemplateComponentKind::Header => json!({
            "type": "header",
            "parameters": parameters,
        }),
        WhatsAppTemplateComponentKind::Body => json!({
            "type": "body",
            "parameters": parameters,
        }),
        WhatsAppTemplateComponentKind::QuickReplyButton { index } => json!({
            "type": "button",
            "sub_type": "quick_reply",
            "index": index.to_string(),
            "parameters": parameters,
        }),
    }
}

fn validate_recipient(recipient: &str) -> Result<(), MessagingError> {
    let Some(digits) = recipient.strip_prefix('+') else {
        return Err(MessagingError::InvalidMessage);
    };
    let first_digit = digits.as_bytes().first().copied();
    if !(2..=15).contains(&digits.len())
        || !first_digit.is_some_and(|digit| digit.is_ascii_digit() && digit != b'0')
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(MessagingError::InvalidMessage);
    }
    Ok(())
}

fn is_graph_api_version(value: &str) -> bool {
    let Some(version) = value.strip_prefix('v') else {
        return false;
    };
    let Some((major, minor)) = version.split_once('.') else {
        return false;
    };
    !major.is_empty()
        && !minor.is_empty()
        && major.bytes().all(|byte| byte.is_ascii_digit())
        && minor.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_template_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

fn map_request_error(error: ProductOSRequestError) -> MessagingError {
    if matches!(
        error,
        ProductOSRequestError::Connection | ProductOSRequestError::Tls(_)
    ) {
        MessagingError::DeliveryFailed
    } else {
        MessagingError::DeliveryOutcomeUnknown
    }
}

fn map_http_status(status: StatusCode) -> MessagingError {
    if status.is_server_error() {
        MessagingError::DeliveryOutcomeUnknown
    } else {
        MessagingError::DeliveryFailed
    }
}

async fn send_payload(
    client: &ProductOSRequestClient,
    endpoint: &str,
    access_token: &str,
    payload: &Value,
) -> Result<DeliveryReceipt, MessagingError> {
    let mut request = client.new_request(Method::POST, endpoint);
    request.bearer_auth(access_token.to_owned());
    request
        .try_set_json(payload)
        .map_err(|_| MessagingError::Configuration)?;
    let response = client
        .request_stream(request)
        .await
        .map_err(map_request_error)?;
    let status = response
        .try_status()
        .ok_or(MessagingError::DeliveryOutcomeUnknown)?;
    if !status.is_success() {
        return Err(map_http_status(status));
    }
    let response_body = read_bounded_response(client, response).await?;
    let provider_message_id = parse_provider_message_id(&response_body)?;
    Ok(DeliveryReceipt {
        provider: "whatsapp_cloud_api".into(),
        provider_message_id: Some(provider_message_id),
    })
}

async fn read_bounded_response(
    client: &ProductOSRequestClient,
    mut response: ProductOSResponse<BodyBytes>,
) -> Result<Vec<u8>, MessagingError> {
    if response
        .try_headers()
        .and_then(|headers| headers.get("content-length"))
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|length| length > MAX_API_RESPONSE_BYTES as u64)
    {
        return Err(MessagingError::DeliveryOutcomeUnknown);
    }

    let mut body = Vec::new();
    while let Some(chunk) = client
        .next_bytes(&mut response)
        .await
        .map_err(map_request_error)?
    {
        append_bounded_response_chunk(&mut body, &chunk)?;
    }
    Ok(body)
}

fn append_bounded_response_chunk(body: &mut Vec<u8>, chunk: &[u8]) -> Result<(), MessagingError> {
    if body.len().saturating_add(chunk.len()) > MAX_API_RESPONSE_BYTES {
        return Err(MessagingError::DeliveryOutcomeUnknown);
    }
    body.extend_from_slice(chunk);
    Ok(())
}

fn parse_provider_message_id(response_body: &[u8]) -> Result<String, MessagingError> {
    let response: CloudApiResponse = serde_json::from_slice(response_body)
        .map_err(|_| MessagingError::DeliveryOutcomeUnknown)?;
    response
        .messages
        .into_iter()
        .next()
        .map(|message| message.id)
        .filter(|id| !id.is_empty() && id.len() <= 512 && !id.chars().any(char::is_control))
        .ok_or(MessagingError::DeliveryOutcomeUnknown)
}

fn decode_signature_header(header: &str) -> Option<[u8; 32]> {
    let hex = header.strip_prefix("sha256=")?;
    if hex.len() != 64 {
        return None;
    }
    let mut tag = [0u8; 32];
    for (index, pair) in hex.as_bytes().chunks_exact(2).enumerate() {
        let high = decode_hex_nibble(*pair.first()?)?;
        let low = decode_hex_nibble(*pair.get(1)?)?;
        *tag.get_mut(index)? = (high << 4) | low;
    }
    Some(tag)
}

fn decode_hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn required_nonempty(value: Option<String>) -> Result<String, MessagingError> {
    value
        .filter(|value| !value.is_empty())
        .ok_or(MessagingError::InvalidWebhookPayload)
}

fn required_timestamp(value: Option<String>) -> Result<String, MessagingError> {
    let value = required_nonempty(value)?;
    if !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(MessagingError::InvalidWebhookPayload);
    }
    Ok(value)
}

#[derive(Deserialize)]
struct RawWebhookEnvelope {
    object: Option<String>,
    entry: Option<Vec<RawWebhookEntry>>,
}

#[derive(Deserialize)]
struct RawWebhookEntry {
    #[serde(default)]
    changes: Vec<RawWebhookChange>,
}

#[derive(Deserialize)]
struct RawWebhookChange {
    field: Option<String>,
    value: Option<Value>,
}

#[derive(Deserialize)]
struct RawWebhookValue {
    metadata: Option<RawMetadata>,
    #[serde(default)]
    messages: Vec<RawMessage>,
    #[serde(default)]
    statuses: Vec<RawStatus>,
}

#[derive(Deserialize)]
struct RawMetadata {
    phone_number_id: Option<String>,
}

#[derive(Deserialize)]
struct RawMessage {
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<String>,
    from: Option<String>,
    timestamp: Option<String>,
    text: Option<Value>,
}

#[derive(Deserialize)]
struct RawStatus {
    id: Option<String>,
    recipient_id: Option<String>,
    timestamp: Option<String>,
    status: Option<String>,
}

#[derive(Deserialize)]
struct CloudApiResponse {
    #[serde(default)]
    messages: Vec<CloudApiMessage>,
}

#[derive(Deserialize)]
struct CloudApiMessage {
    id: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        time::timeout,
    };

    async fn local_client(request_timeout: Duration) -> ProductOSRequestClient {
        let mut requester = ProductOSRequester::new();
        requester.force_secure(false);
        requester.use_webpki_roots(true);
        requester.set_timeout(request_timeout.as_millis() as u64);
        requester.set_connect_timeout(request_timeout.as_millis() as u64);
        requester.set_redirect_policy(product_os_request::RedirectPolicy::None);
        let mut client = ProductOSRequestClient::new();
        client.try_build(&requester).unwrap();
        client
    }

    async fn read_request_headers(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
        let mut request = Vec::new();
        let mut chunk = [0u8; 1024];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let bytes_read = stream.read(&mut chunk).await.expect("read request");
            if bytes_read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..bytes_read]);
        }
        request
    }

    async fn local_response(status: &str, body: &str) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local mock server");
        let address = listener.local_addr().expect("mock server address");
        let body = body.to_owned();
        let status = status.to_owned();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept request");
            let request = read_request_headers(&mut stream).await;
            assert!(String::from_utf8_lossy(&request)
                .to_ascii_lowercase()
                .contains("authorization: bearer test-token"));
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream
                .write_all(response.as_bytes())
                .await
                .expect("write mock response");
        });
        (format!("http://{address}/messages"), server)
    }

    #[test]
    fn serializes_text_message_to_cloud_api_shape() {
        let message =
            WhatsAppMessage::Text(WhatsAppTextMessage::new("+14155552671", "Hello there"));

        let payload = build_request_payload(&message).expect("valid text message");
        assert_eq!(
            payload,
            json!({
                "messaging_product": "whatsapp",
                "to": "+14155552671",
                "type": "text",
                "text": { "body": "Hello there" },
            })
        );
    }

    #[test]
    fn serializes_template_components_to_cloud_api_shape() {
        let template = WhatsAppTemplateMessage::new(
            "+14155552671",
            "appointment_reminder",
            "en_US",
            vec![
                WhatsAppTemplateComponent::header_text("Tomorrow"),
                WhatsAppTemplateComponent::body_text(["Avery", "9:30 AM"]),
                WhatsAppTemplateComponent::quick_reply_button(0, "confirm-42"),
            ],
        );
        let payload =
            build_request_payload(&WhatsAppMessage::Template(template)).expect("valid template");

        assert_eq!(payload["type"], "template");
        assert_eq!(payload["template"]["name"], "appointment_reminder");
        assert_eq!(payload["template"]["language"]["code"], "en_US");
        assert_eq!(payload["template"]["components"][0]["type"], "header");
        assert_eq!(
            payload["template"]["components"][1]["parameters"][1]["text"],
            "9:30 AM"
        );
        assert_eq!(
            payload["template"]["components"][2]["sub_type"],
            "quick_reply"
        );
        assert_eq!(payload["template"]["components"][2]["index"], "0");
    }

    #[test]
    fn omits_template_components_when_the_approved_template_has_no_parameters() {
        let template =
            WhatsAppTemplateMessage::new("+14155552671", "hello_world", "en_US", Vec::new());
        let payload =
            build_request_payload(&WhatsAppMessage::Template(template)).expect("valid template");

        assert_eq!(
            payload["template"],
            json!({"name":"hello_world", "language":{"code":"en_US"}})
        );
    }

    #[test]
    fn rejects_invalid_recipients_and_template_parameters() {
        let invalid = WhatsAppMessage::Text(WhatsAppTextMessage::new("4155552671", "Hello"));
        assert_eq!(
            build_request_payload(&invalid),
            Err(MessagingError::InvalidMessage)
        );

        let invalid_template = WhatsAppTemplateMessage::new(
            "+14155552671",
            "Appointment Reminder",
            "en_US",
            vec![WhatsAppTemplateComponent {
                kind: WhatsAppTemplateComponentKind::QuickReplyButton { index: 0 },
                parameters: vec![WhatsAppTemplateParameter::Text("wrong kind".into())],
            }],
        );
        assert_eq!(
            build_request_payload(&WhatsAppMessage::Template(invalid_template)),
            Err(MessagingError::InvalidMessage)
        );
    }

    #[test]
    fn parses_provider_message_id_without_retaining_response_details() {
        let id = parse_provider_message_id(br#"{"messages":[{"id":"wamid.HBg..."}]}"#)
            .expect("accepted message ID");
        assert_eq!(id, "wamid.HBg...");
        assert_eq!(
            parse_provider_message_id(br#"{"error":{"message":"private detail"}}"#),
            Err(MessagingError::DeliveryOutcomeUnknown)
        );
    }

    #[test]
    fn bounds_success_response_body_size() {
        let mut body = Vec::new();
        append_bounded_response_chunk(&mut body, &vec![b'a'; MAX_API_RESPONSE_BYTES])
            .expect("limit-sized response chunk");
        assert_eq!(
            append_bounded_response_chunk(&mut body, b"b"),
            Err(MessagingError::DeliveryOutcomeUnknown)
        );
        assert_eq!(body.len(), MAX_API_RESPONSE_BYTES);
    }

    #[test]
    fn maps_provider_errors_to_sanitized_categories() {
        assert_eq!(
            map_http_status(StatusCode::BAD_REQUEST),
            MessagingError::DeliveryFailed
        );
        assert_eq!(
            map_http_status(StatusCode::INTERNAL_SERVER_ERROR),
            MessagingError::DeliveryOutcomeUnknown
        );
        assert_eq!(
            MessagingError::DeliveryOutcomeUnknown.to_string(),
            "outbound message delivery outcome is unknown"
        );
    }

    #[tokio::test]
    async fn sends_payload_and_returns_the_accepted_provider_id() {
        let (endpoint, server) = local_response(
            "200 OK",
            r#"{"messaging_product":"whatsapp","messages":[{"id":"wamid.accepted-1"}]}"#,
        )
        .await;
        let client = local_client(Duration::from_secs(2)).await;
        let receipt = send_payload(
            &client,
            &endpoint,
            "test-token",
            &json!({"messaging_product":"whatsapp","to":"+14155552671"}),
        )
        .await
        .expect("accepted message response");
        server.await.expect("mock server completes");

        assert_eq!(receipt.provider, "whatsapp_cloud_api");
        assert_eq!(
            receipt.provider_message_id.as_deref(),
            Some("wamid.accepted-1")
        );
    }

    #[tokio::test]
    async fn provider_http_errors_do_not_expose_response_details() {
        let (endpoint, server) = local_response(
            "400 Bad Request",
            r#"{"error":{"message":"private body for +14155552671"}}"#,
        )
        .await;
        let client = local_client(Duration::from_secs(2)).await;
        let error = send_payload(
            &client,
            &endpoint,
            "test-token",
            &json!({"messaging_product":"whatsapp"}),
        )
        .await
        .expect_err("provider rejects request");
        server.await.expect("mock server completes");

        assert_eq!(error, MessagingError::DeliveryFailed);
        assert!(!error.to_string().contains("private body"));
        assert!(!error.to_string().contains("+14155552671"));
    }

    #[tokio::test]
    async fn timed_out_send_is_ambiguous_and_is_not_retried() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local mock server");
        let address = listener.local_addr().expect("mock server address");
        let server = tokio::spawn(async move {
            let (mut first, _) = listener.accept().await.expect("accept initial request");
            let _ = read_request_headers(&mut first).await;
            tokio::time::sleep(Duration::from_millis(80)).await;
            if let Ok(Ok((mut retry, _))) =
                timeout(Duration::from_millis(100), listener.accept()).await
            {
                let _ = read_request_headers(&mut retry).await;
                2
            } else {
                1
            }
        });
        let endpoint = format!("http://{address}/messages");
        let client = local_client(Duration::from_millis(20)).await;
        let error = send_payload(
            &client,
            &endpoint,
            "test-token",
            &json!({"messaging_product":"whatsapp"}),
        )
        .await
        .expect_err("request times out before a response");
        let request_count = server.await.expect("mock server completes");

        assert_eq!(error, MessagingError::DeliveryOutcomeUnknown);
        assert_eq!(request_count, 1);
    }

    #[test]
    fn parses_batched_webhook_values_and_ignores_unknown_types_and_fields() {
        let raw = json!({
            "object": "whatsapp_business_account",
            "unknown_envelope_field": true,
            "entry": [
                {"id": "account-a", "changes": [{"field": "messages", "value": {
                    "metadata": {"phone_number_id": "12345", "display_phone_number": "+10000000000"},
                    "messages": [
                        {"from": "14155552671", "id": "wamid.in-1", "timestamp": "1700000000", "type": "text", "text": {"body": "Hi", "extra": 1}},
                        {"from": "14155552671", "id": "wamid.image", "timestamp": "1700000001", "type": "image", "image": {"id": "media-id"}}
                    ],
                    "statuses": [{"id": "wamid.out-1", "recipient_id": "14155552671", "timestamp": "1700000002", "status": "delivered", "extra": true}]
                }}]},
                {"id": "account-b", "changes": [{"field": "messages", "value": {
                    "metadata": {"phone_number_id": "67890"},
                    "messages": [{"from": "447700900123", "id": "wamid.in-2", "timestamp": "1700000003", "type": "text", "text": {"body": "Hello"}}],
                    "statuses": [{"id": "wamid.out-2", "recipient_id": "447700900123", "timestamp": "1700000004", "status": "read"}, {"id": "unknown", "recipient_id": "x", "timestamp": "1", "status": "future_state"}]
                }}]}
            ]
        });
        let body = serde_json::to_vec(&raw).expect("serialize fixture");

        let events = parse_webhook_payload(&body).expect("supported webhook values");
        assert_eq!(events.messages.len(), 2);
        assert_eq!(events.messages[0].text, "Hi");
        assert_eq!(events.messages[1].phone_number_id, "67890");
        assert_eq!(events.statuses.len(), 2);
        assert_eq!(events.statuses[0].state, WhatsAppDeliveryState::Delivered);
        assert_eq!(events.statuses[1].state, WhatsAppDeliveryState::Read);
    }

    #[test]
    fn rejects_malformed_webhook_and_tolerates_unknown_json_fields() {
        assert_eq!(
            parse_webhook_payload(b"not-json"),
            Err(MessagingError::InvalidWebhookPayload)
        );
        assert_eq!(
            parse_webhook_payload(br#"{"object":"whatsapp_business_account"}"#),
            Err(MessagingError::InvalidWebhookPayload)
        );
        assert!(parse_webhook_payload(
            br#"{"object":"whatsapp_business_account","entry":[{"changes":[],"future":1}],"future":true}"#
        )
        .expect("unknown fields are ignored")
        .messages
        .is_empty());
    }

    #[test]
    fn verifies_meta_signature_over_exact_raw_bytes() {
        let body = b"Hi There";
        let signature = "sha256=b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7";
        assert_eq!(
            verify_webhook_signature(body, signature, &"\x0b".repeat(20)),
            Ok(())
        );
        assert_eq!(
            verify_webhook_signature(b"Hi there", signature, &"\x0b".repeat(20)),
            Err(MessagingError::InvalidWebhookSignature)
        );
        assert_eq!(
            verify_webhook_signature(body, "sha1=bad", &"\x0b".repeat(20)),
            Err(MessagingError::InvalidWebhookSignature)
        );
    }

    #[test]
    fn debug_output_redacts_credentials_recipients_and_content() {
        let config = WhatsAppCloudApiConfig::new("token-secret", "12345", "v27.0");
        let config_debug = format!("{config:?}");
        assert!(!config_debug.contains("token-secret"));
        assert!(!config_debug.contains("12345"));

        let message =
            WhatsAppMessage::Text(WhatsAppTextMessage::new("+14155552671", "private message"));
        let message_debug = format!("{message:?}");
        assert!(!message_debug.contains("+14155552671"));
        assert!(!message_debug.contains("private message"));
    }
}
