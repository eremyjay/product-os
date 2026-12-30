//! Email delivery through a remote SMTP submission service.

use std::{env, fmt};

use async_trait::async_trait;
use lettre::address::Envelope;
use lettre::{
    message::{header::ContentType, Attachment, Mailbox, MultiPart, SinglePart},
    transport::smtp::authentication::Credentials,
    Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};

use crate::{DeliveryReceipt, EmailMessage, MessagingError, OutboundMessage, OutboundProvider};

/// SMTP security policy. Credentials are only sent after mandatory STARTTLS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmtpTlsMode {
    StartTls,
    /// Only accepted for localhost or a loopback IP, with no SMTP credentials.
    PlainLoopback,
}

/// Configuration for the SMTP email provider.
#[derive(Clone)]
pub struct SmtpEmailConfig {
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub from_address: String,
    pub from_name: Option<String>,
    pub tls_mode: SmtpTlsMode,
}

impl fmt::Debug for SmtpEmailConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SmtpEmailConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username.as_ref().map(|_| "[configured]"))
            .field("password", &self.password.as_ref().map(|_| "[redacted]"))
            .field("from_address", &self.from_address)
            .field("from_name", &self.from_name)
            .field("tls_mode", &self.tls_mode)
            .finish()
    }
}

impl SmtpEmailConfig {
    /// Reads a deployment-friendly configuration without logging secret values.
    ///
    /// Required for STARTTLS: `SMTP_HOST`, `SMTP_USERNAME` (or `SMTP_USER`),
    /// `SMTP_APP_PASSWORD` (or `SMTP_PASS`), and `SMTP_FROM_EMAIL` (or
    /// `SMTP_FROM`). `SMTP_PORT` defaults to 587 and `SMTP_SECURITY` defaults
    /// to `starttls`. The `loopback` mode omits SMTP credentials and is limited
    /// to a localhost/loopback host.
    pub fn from_env() -> Result<Self, MessagingError> {
        let host = env::var("SMTP_HOST").map_err(|_| MessagingError::Configuration)?;
        let port = env::var("SMTP_PORT")
            .ok()
            .map(|value| {
                value
                    .parse::<u16>()
                    .map_err(|_| MessagingError::Configuration)
            })
            .transpose()?
            .unwrap_or(587);
        let tls_mode = match env::var("SMTP_SECURITY")
            .unwrap_or_else(|_| "starttls".into())
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "starttls" => SmtpTlsMode::StartTls,
            "loopback" => SmtpTlsMode::PlainLoopback,
            _ => return Err(MessagingError::Configuration),
        };
        let (username, password) = match tls_mode {
            SmtpTlsMode::StartTls => (
                Some(
                    env::var("SMTP_USERNAME")
                        .or_else(|_| env::var("SMTP_USER"))
                        .map_err(|_| MessagingError::Configuration)?,
                ),
                Some(
                    env::var("SMTP_APP_PASSWORD")
                        .or_else(|_| env::var("SMTP_PASS"))
                        .map_err(|_| MessagingError::Configuration)?,
                ),
            ),
            SmtpTlsMode::PlainLoopback => (None, None),
        };
        let from_address = env::var("SMTP_FROM_EMAIL")
            .or_else(|_| env::var("SMTP_FROM"))
            .map_err(|_| MessagingError::Configuration)?;
        let from_name = env::var("SMTP_FROM_NAME")
            .ok()
            .filter(|value| !value.trim().is_empty());

        Ok(Self {
            host,
            port,
            username,
            password,
            from_address,
            from_name,
            tls_mode,
        })
    }
}

/// SMTP implementation of the generic outbound provider interface.
pub struct SmtpEmailProvider {
    mailer: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl SmtpEmailProvider {
    pub fn new(config: SmtpEmailConfig) -> Result<Self, MessagingError> {
        if !product_os_security::install_quantum_tls_provider() {
            return Err(MessagingError::Configuration);
        }
        Self::build(config)
    }

    /// Use classical TLS for SMTP servers with public CA certificates.
    ///
    /// Lettre obtains its rustls provider from the process default. Call this
    /// before installing another provider; certificate and hostname validation
    /// remain enabled. The explicit opt-in applies to the whole process.
    pub fn from_env_classical_tls() -> Result<Self, MessagingError> {
        let mut provider = rustls::crypto::aws_lc_rs::default_provider();
        provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519];
        let installed = match rustls::crypto::CryptoProvider::get_default() {
            Some(current) => {
                current.kx_groups.len() == 1
                    && current.kx_groups[0].name() == rustls::NamedGroup::X25519
                    && current
                        .signature_verification_algorithms
                        .mapping
                        .iter()
                        .any(|(scheme, _)| {
                            *scheme == rustls::SignatureScheme::ECDSA_NISTP256_SHA256
                        })
            }
            None => provider.install_default().is_ok(),
        };
        if !installed {
            return Err(MessagingError::Configuration);
        }
        Self::build(SmtpEmailConfig::from_env()?)
    }

    /// Verify TLS and SMTP authentication without sending a message.
    pub async fn check_connection(&self) -> Result<bool, MessagingError> {
        self.mailer
            .test_connection()
            .await
            .map_err(|_| MessagingError::DeliveryFailed)
    }

    fn build(config: SmtpEmailConfig) -> Result<Self, MessagingError> {
        if config.host.trim().is_empty() || config.port == 0 {
            return Err(MessagingError::Configuration);
        }
        let from = Mailbox::new(
            config.from_name.clone(),
            config
                .from_address
                .parse()
                .map_err(|_| MessagingError::Configuration)?,
        );
        let mailer = match config.tls_mode {
            SmtpTlsMode::StartTls => {
                let (Some(username), Some(password)) = (config.username, config.password) else {
                    return Err(MessagingError::Configuration);
                };
                AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&config.host)
                    .map_err(|_| MessagingError::Configuration)?
                    .port(config.port)
                    .credentials(Credentials::new(username, password))
                    .build()
            }
            SmtpTlsMode::PlainLoopback => {
                if !is_loopback_host(&config.host)
                    || config.username.is_some()
                    || config.password.is_some()
                {
                    return Err(MessagingError::Configuration);
                }
                AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&config.host)
                    .port(config.port)
                    .build()
            }
        };
        Ok(Self { mailer, from })
    }

    pub fn from_env() -> Result<Self, MessagingError> {
        Self::new(SmtpEmailConfig::from_env()?)
    }

    /// Builds and queues an API mailbox message through the configured SMTP provider.
    ///
    /// The caller persists the formatted MIME bytes before invoking this method,
    /// so retries use the same durable message content and envelope.
    pub async fn send_mailbox_raw(
        &self,
        from_address: &str,
        recipients: &[String],
        raw_message: &[u8],
    ) -> Result<DeliveryReceipt, MessagingError> {
        if raw_message.is_empty() || recipients.is_empty() {
            return Err(MessagingError::InvalidMessage);
        }
        let sender = from_address
            .parse::<Address>()
            .map_err(|_| MessagingError::InvalidMessage)?;
        let recipients = recipients
            .iter()
            .map(|recipient| {
                recipient
                    .parse::<Address>()
                    .map_err(|_| MessagingError::InvalidMessage)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let envelope =
            Envelope::new(Some(sender), recipients).map_err(|_| MessagingError::InvalidMessage)?;
        self.mailer
            .send_raw(&envelope, raw_message)
            .await
            .map_err(|_| MessagingError::DeliveryFailed)?;
        Ok(DeliveryReceipt {
            provider: "smtp".into(),
            provider_message_id: None,
        })
    }

    /// Creates the durable MIME representation for a mailbox send request.
    pub fn format_mailbox_message(request: &MailboxEmail) -> Result<Vec<u8>, MessagingError> {
        if request.subject.trim().is_empty()
            || request.text_body.is_empty()
            || request.recipients.is_empty()
        {
            return Err(MessagingError::InvalidMessage);
        }
        let from = Mailbox::new(
            request.from_name.clone(),
            request
                .from_address
                .parse()
                .map_err(|_| MessagingError::InvalidMessage)?,
        );
        let mut builder = Message::builder().from(from);
        for recipient in &request.recipients {
            builder = builder.to(recipient
                .parse::<Mailbox>()
                .map_err(|_| MessagingError::InvalidMessage)?);
        }
        if let Some(reply_to) = &request.reply_to {
            builder = builder.reply_to(
                reply_to
                    .parse::<Mailbox>()
                    .map_err(|_| MessagingError::InvalidMessage)?,
            );
        }
        if let Some(in_reply_to) = &request.in_reply_to {
            builder = builder.in_reply_to(in_reply_to.clone());
        }
        if let Some(references) = &request.references {
            builder = builder.references(references.clone());
        }
        builder = builder.message_id(Some(request.message_id.clone()));
        builder = builder.subject(&request.subject);

        let body = if let Some(html) = &request.html_body {
            MultiPart::alternative()
                .singlepart(SinglePart::plain(request.text_body.clone()))
                .singlepart(
                    SinglePart::builder()
                        .header(ContentType::TEXT_HTML)
                        .body(html.clone()),
                )
        } else {
            MultiPart::alternative().singlepart(SinglePart::plain(request.text_body.clone()))
        };
        let body = request.attachments.iter().try_fold(
            MultiPart::mixed().multipart(body),
            |multipart, attachment| {
                let content_type = ContentType::parse(&attachment.content_type)
                    .map_err(|_| MessagingError::InvalidMessage)?;
                let part = Attachment::new(attachment.filename.clone())
                    .body(attachment.bytes.clone(), content_type);
                Ok::<_, MessagingError>(multipart.singlepart(part))
            },
        )?;
        builder
            .multipart(body)
            .map(|message| message.formatted())
            .map_err(|_| MessagingError::InvalidMessage)
    }

    async fn send_email(&self, email: EmailMessage) -> Result<DeliveryReceipt, MessagingError> {
        let to = email
            .to
            .parse::<Mailbox>()
            .map_err(|_| MessagingError::InvalidMessage)?;
        if email.subject.trim().is_empty() || email.text_body.is_empty() {
            return Err(MessagingError::InvalidMessage);
        }
        let builder = Message::builder()
            .from(self.from.clone())
            .to(to)
            .subject(email.subject);
        let message = if let Some(html) = email.html_body {
            builder
                .multipart(
                    MultiPart::alternative()
                        .singlepart(SinglePart::plain(email.text_body))
                        .singlepart(
                            SinglePart::builder()
                                .header(ContentType::TEXT_HTML)
                                .body(html),
                        ),
                )
                .map_err(|_| MessagingError::InvalidMessage)?
        } else {
            builder
                .body(email.text_body)
                .map_err(|_| MessagingError::InvalidMessage)?
        };
        self.mailer
            .send(message)
            .await
            .map_err(|_| MessagingError::DeliveryFailed)?;
        Ok(DeliveryReceipt {
            provider: "smtp".into(),
            provider_message_id: None,
        })
    }
}

/// Email data used by the durable API mailbox queue.
#[derive(Clone)]
pub struct MailboxEmail {
    pub message_id: String,
    pub from_address: String,
    pub from_name: Option<String>,
    pub recipients: Vec<String>,
    pub reply_to: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub subject: String,
    pub text_body: String,
    pub html_body: Option<String>,
    pub attachments: Vec<MailboxAttachment>,
}

/// An attachment already decoded and size-checked by the mailbox API.
#[derive(Clone)]
pub struct MailboxAttachment {
    pub filename: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

#[async_trait]
impl OutboundProvider for SmtpEmailProvider {
    async fn send(&self, message: OutboundMessage) -> Result<DeliveryReceipt, MessagingError> {
        match message {
            OutboundMessage::Email(email) => self.send_email(email).await,
            OutboundMessage::WhatsApp(_) => Err(MessagingError::InvalidMessage),
        }
    }
}

fn is_loopback_host(host: &str) -> bool {
    let host = host
        .trim()
        .trim_matches(|character| character == '[' || character == ']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .map(|address| address.is_loopback())
            .unwrap_or(false)
}
