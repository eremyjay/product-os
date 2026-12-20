//! Outbound message content and delivery providers for Product OS.
//!
//! Applications construct a provider-independent [`OutboundMessage`] and send
//! it through an injected [`OutboundProvider`]. Providers include SMTP email,
//! configured for authenticated STARTTLS or a restricted loopback relay, and
//! WhatsApp Business Platform Cloud API delivery.

use async_trait::async_trait;
use std::fmt;

pub mod email;
pub mod mailbox;
pub mod whatsapp;

pub use email::{MailboxAttachment, MailboxEmail, SmtpEmailConfig, SmtpEmailProvider, SmtpTlsMode};
pub use mailbox::{MailboxConfig, MailboxService};
pub use whatsapp::{
    parse_webhook_payload, verify_webhook_signature, WhatsAppCloudApiConfig,
    WhatsAppCloudApiProvider, WhatsAppDeliveryState, WhatsAppDeliveryStatus,
    WhatsAppInboundTextMessage, WhatsAppMessage, WhatsAppTemplateComponent,
    WhatsAppTemplateComponentKind, WhatsAppTemplateMessage, WhatsAppTemplateParameter,
    WhatsAppTextMessage, WhatsAppWebhookEvents,
};

/// Provider-independent outbound email or WhatsApp content. Debug output
/// redacts recipient and message content.
#[derive(Clone, PartialEq, Eq)]
pub enum OutboundMessage {
    Email(EmailMessage),
    WhatsApp(WhatsAppMessage),
}

impl fmt::Debug for OutboundMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Email(message) => formatter.debug_tuple("Email").field(message).finish(),
            Self::WhatsApp(message) => formatter.debug_tuple("WhatsApp").field(message).finish(),
        }
    }
}

/// Email content supplied by an application to an outbound provider.
#[derive(Clone, PartialEq, Eq)]
pub struct EmailMessage {
    pub to: String,
    pub subject: String,
    pub text_body: String,
    pub html_body: Option<String>,
}

impl fmt::Debug for EmailMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EmailMessage")
            .field("to", &"[redacted]")
            .field("subject", &"[redacted]")
            .field("text_body", &"[redacted]")
            .field("html_body", &self.html_body.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

impl EmailMessage {
    pub fn text(
        to: impl Into<String>,
        subject: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            to: to.into(),
            subject: subject.into(),
            text_body: body.into(),
            html_body: None,
        }
    }
}

/// Provider acknowledgement that an outbound message was accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryReceipt {
    pub provider: String,
    /// Provider-assigned identifier, when the transport exposes one.
    pub provider_message_id: Option<String>,
}

/// Errors avoid exposing provider credentials, recipient data, message content,
/// or raw provider diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessagingError {
    Configuration,
    InvalidMessage,
    DeliveryFailed,
    /// A request may have been accepted before its response timed out or was
    /// lost. Callers must not blindly retry this result.
    DeliveryOutcomeUnknown,
    InvalidWebhookPayload,
    InvalidWebhookSignature,
}

impl std::fmt::Display for MessagingError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Configuration => "messaging provider configuration is invalid",
            Self::InvalidMessage => "outbound message is invalid",
            Self::DeliveryFailed => "outbound message delivery failed",
            Self::DeliveryOutcomeUnknown => "outbound message delivery outcome is unknown",
            Self::InvalidWebhookPayload => "WhatsApp webhook payload is invalid",
            Self::InvalidWebhookSignature => "WhatsApp webhook signature is invalid",
        })
    }
}

impl std::error::Error for MessagingError {}

/// Pluggable outbound delivery capability.
#[async_trait]
pub trait OutboundProvider: Send + Sync {
    async fn send(&self, message: OutboundMessage) -> Result<DeliveryReceipt, MessagingError>;
}
