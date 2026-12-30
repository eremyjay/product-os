use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{engine::general_purpose::STANDARD, Engine as _};

use super::{
    repository::{MailboxRepository, WebhookJob},
    MailboxConfig, MailboxError,
};

/// Sends signed, content-free webhook hints from the durable outbox.
pub struct WebhookDispatcher {
    client: product_os_request::ProductOSRequestClient,
    signing_key: Vec<u8>,
}

impl WebhookDispatcher {
    pub fn new(config: &MailboxConfig) -> Result<Self, MailboxError> {
        let signing_key = std::fs::read(&config.webhook_signing_key_path)
            .map_err(|_| MailboxError::Configuration)?;
        if signing_key.is_empty() {
            return Err(MailboxError::Configuration);
        }
        product_os_security::private_key_sign(&signing_key, b"mailbox webhook configuration check")
            .map_err(|_| MailboxError::Configuration)?;

        let mut requester = product_os_request::ProductOSRequester::new();
        requester.use_webpki_roots(true);
        requester.set_redirect_policy(product_os_request::RedirectPolicy::None);
        requester.set_timeout(10_000);
        requester.set_connect_timeout(10_000);
        let mut client = product_os_request::ProductOSRequestClient::new();
        client
            .try_build(&requester)
            .map_err(|_| MailboxError::Configuration)?;
        Ok(Self {
            client,
            signing_key,
        })
    }

    pub async fn deliver(&self, job: &WebhookJob) -> bool {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let signed = format!("{timestamp}.{}.{}", job.id, job.payload);
        let Ok(signature) =
            product_os_security::private_key_sign(&self.signing_key, signed.as_bytes())
        else {
            return false;
        };
        use product_os_request::ProductOSClient;
        let mut request = self
            .client
            .new_request(product_os_request::Method::POST, &job.url);
        request.add_header("X-Mailbox-Delivery-Id", &job.id, false);
        request.add_header("X-Mailbox-Timestamp", &timestamp.to_string(), false);
        request.add_header(
            "X-Mailbox-Signature",
            &format!("v1={}", STANDARD.encode(signature)),
            true,
        );
        request.add_header("Content-Type", "application/json", false);
        request.set_body(product_os_request::BodyBytes::from(job.payload.clone()));
        self.client
            .request_stream(request)
            .await
            .map(|response| (200..300).contains(&response.status_code()))
            .unwrap_or(false)
    }
}

pub async fn run_outbound_worker(
    repository: Arc<dyn MailboxRepository>,
    smtp: Arc<crate::SmtpEmailProvider>,
    heartbeats: Arc<[AtomicU64; 2]>,
) {
    #[cfg(feature = "observability")]
    return run_outbound_worker_inner(
        repository,
        smtp,
        heartbeats,
        super::observability::Observer::default(),
    )
    .await;
    #[cfg(not(feature = "observability"))]
    run_outbound_worker_inner(repository, smtp, heartbeats).await;
}

/// Run the outbound worker with content-free delivery and commit observations.
#[cfg(feature = "observability")]
pub async fn run_outbound_worker_with_log_trace(
    repository: Arc<dyn MailboxRepository>,
    smtp: Arc<crate::SmtpEmailProvider>,
    heartbeats: Arc<[AtomicU64; 2]>,
    trace: product_os_log_trace::LogTrace,
) {
    run_outbound_worker_inner(
        repository,
        smtp,
        heartbeats,
        super::observability::Observer::new(trace),
    )
    .await;
}

async fn run_outbound_worker_inner(
    repository: Arc<dyn MailboxRepository>,
    smtp: Arc<crate::SmtpEmailProvider>,
    heartbeats: Arc<[AtomicU64; 2]>,
    #[cfg(feature = "observability")] observer: super::observability::Observer,
) {
    loop {
        heartbeats[0].store(now_seconds() as u64, Ordering::Relaxed);
        #[cfg(feature = "observability")]
        let claim_started = std::time::Instant::now();
        let result = repository.claim_outbound();
        match result {
            Ok(Some(job)) => {
                #[cfg(feature = "observability")]
                let started = std::time::Instant::now();
                let accepted = smtp
                    .send_mailbox_raw(&job.from_address, &job.recipients, &job.raw_message)
                    .await
                    .is_ok();
                #[cfg(feature = "observability")]
                observer.report(
                    "outbound",
                    "delivery",
                    if accepted { "accepted" } else { "unconfirmed" },
                    started,
                    None,
                    Some(&job.message_id),
                );
                #[cfg(feature = "observability")]
                let commit_started = std::time::Instant::now();
                let _committed = repository.finish_outbound(&job.message_id, accepted);
                #[cfg(feature = "observability")]
                observer.report(
                    "outbound",
                    "commit",
                    if _committed.is_ok() {
                        "stored"
                    } else {
                        "failed"
                    },
                    commit_started,
                    None,
                    Some(&job.message_id),
                );
            }
            Ok(None) => tokio::time::sleep(std::time::Duration::from_secs(2)).await,
            Err(_) => {
                #[cfg(feature = "observability")]
                observer.report("outbound", "claim", "failed", claim_started, None, None);
                tokio::time::sleep(std::time::Duration::from_secs(5)).await
            }
        }
    }
}

pub async fn run_webhook_worker(
    repository: Arc<dyn MailboxRepository>,
    dispatcher: Arc<WebhookDispatcher>,
    heartbeats: Arc<[AtomicU64; 2]>,
) {
    #[cfg(feature = "observability")]
    return run_webhook_worker_inner(
        repository,
        dispatcher,
        heartbeats,
        super::observability::Observer::default(),
    )
    .await;
    #[cfg(not(feature = "observability"))]
    run_webhook_worker_inner(repository, dispatcher, heartbeats).await;
}

/// Run the webhook worker with content-free delivery and commit observations.
#[cfg(feature = "observability")]
pub async fn run_webhook_worker_with_log_trace(
    repository: Arc<dyn MailboxRepository>,
    dispatcher: Arc<WebhookDispatcher>,
    heartbeats: Arc<[AtomicU64; 2]>,
    trace: product_os_log_trace::LogTrace,
) {
    run_webhook_worker_inner(
        repository,
        dispatcher,
        heartbeats,
        super::observability::Observer::new(trace),
    )
    .await;
}

async fn run_webhook_worker_inner(
    repository: Arc<dyn MailboxRepository>,
    dispatcher: Arc<WebhookDispatcher>,
    heartbeats: Arc<[AtomicU64; 2]>,
    #[cfg(feature = "observability")] observer: super::observability::Observer,
) {
    loop {
        heartbeats[1].store(now_seconds() as u64, Ordering::Relaxed);
        #[cfg(feature = "observability")]
        let claim_started = std::time::Instant::now();
        match repository.claim_webhook() {
            Ok(Some(job)) => {
                #[cfg(feature = "observability")]
                let started = std::time::Instant::now();
                let delivered = dispatcher.deliver(&job).await;
                #[cfg(feature = "observability")]
                observer.report(
                    "webhook",
                    "delivery",
                    if delivered { "accepted" } else { "unconfirmed" },
                    started,
                    Some(job.attempts.saturating_add(1)),
                    Some(&job.id),
                );
                #[cfg(feature = "observability")]
                let commit_started = std::time::Instant::now();
                let _committed = repository.finish_webhook(&job, delivered);
                #[cfg(feature = "observability")]
                observer.report(
                    "webhook",
                    "commit",
                    if _committed.is_ok() {
                        "stored"
                    } else {
                        "failed"
                    },
                    commit_started,
                    Some(job.attempts.saturating_add(1)),
                    Some(&job.id),
                );
            }
            Ok(None) => tokio::time::sleep(std::time::Duration::from_secs(2)).await,
            Err(_) => {
                #[cfg(feature = "observability")]
                observer.report("webhook", "claim", "failed", claim_started, None, None);
                tokio::time::sleep(std::time::Duration::from_secs(5)).await
            }
        }
    }
}

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs() as i64)
        .unwrap_or(0)
}
