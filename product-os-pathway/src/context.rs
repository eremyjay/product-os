use crate::{CancellationToken, Metadata};
use std::time::Instant;

/// Execution context with an optional monotonic deadline and cancellation scope.
///
/// A deadline is descriptive: a timer or caller must enforce it. Creating a
/// child preserves the cancellation scope and never extends its deadline.
#[derive(Clone, Debug, Default)]
pub struct RequestContext {
    deadline: Option<Instant>,
    cancellation: Option<CancellationToken>,
    metadata: Option<Metadata>,
}

impl RequestContext {
    /// Create a context without a deadline or cancellation scope.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the context's cancellation scope.
    pub fn with_cancellation(mut self, cancellation: CancellationToken) -> Self {
        self.cancellation = Some(cancellation);
        self
    }

    /// Attach bounded, immutable metadata shared with child contexts.
    pub fn with_metadata(mut self, metadata: Metadata) -> Self {
        self.metadata = Some(metadata);
        self
    }

    /// Return a child with the earliest of the existing and supplied deadlines.
    ///
    /// The child shares the same cancellation scope; cancelling that scope also
    /// cancels the parent and other children using it.
    pub fn child(&self, deadline: Option<Instant>) -> Self {
        let deadline = match (self.deadline, deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, value) => value,
        };
        Self {
            deadline,
            cancellation: self.cancellation.clone(),
            metadata: self.metadata.clone(),
        }
    }

    /// Return the absolute deadline, if one is configured.
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// Return the shared cancellation scope, if configured.
    pub fn cancellation(&self) -> Option<&CancellationToken> {
        self.cancellation.as_ref()
    }

    /// Return attached metadata, if configured.
    pub fn metadata(&self) -> Option<&Metadata> {
        self.metadata.as_ref()
    }

    /// Check whether the scope has been cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.cancellation
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
    }

    /// Check whether the deadline has passed at the supplied instant.
    pub fn is_expired_at(&self, now: Instant) -> bool {
        self.deadline.is_some_and(|deadline| now >= deadline)
    }
}
