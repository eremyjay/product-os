use crate::AnalyticsEvent;
use async_trait::async_trait;
use thiserror::Error;

/// Sanitized destination failure suitable for logs and outbox state.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("analytics destination failed: {code}")]
pub struct DestinationError {
    /// Stable, payload-free failure category.
    pub code: &'static str,
    /// Whether a retry may succeed without changing the event.
    pub retryable: bool,
}

/// Provider boundary used by the dispatcher.
#[async_trait]
pub trait AnalyticsDestination: Send + Sync {
    /// Stable destination key used in delivery rows.
    fn name(&self) -> &'static str;

    /// Deliver one already validated event.
    async fn deliver(&self, event: &AnalyticsEvent) -> Result<(), DestinationError>;
}
