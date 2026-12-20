//! Content scoring module for prioritizing crawled pages.
//!
//! Implement `Scorer` to assign priority scores to crawled content using custom criteria.

pub use async_trait::async_trait;

pub use product_os_browser::{Request, ResponseContent};

/// Trait for implementing content scoring strategies.
///
/// Implementors define how to evaluate and score crawled content.
/// Scores can be used for prioritization, filtering, or analytics.
#[async_trait]
pub trait Scorer: Send + Sync {
    /// Initialize the scorer (setup phase).
    async fn init(&mut self);

    /// Assign a score to crawled content.
    ///
    /// # Parameters
    ///
    /// * `request` - The request that fetched this content
    /// * `page` - The response content to score
    async fn score(&self, request: Request, page: ResponseContent);
}

/// Default no-op implementation of the `Scorer` trait.
///
/// No-op scorer; implement the `Scorer` trait for custom scoring logic.
pub struct DefaultScorer {}

impl DefaultScorer {
    pub const fn new() -> Self {
        Self {}
    }
}

#[async_trait]
impl Scorer for DefaultScorer {
    async fn init(&mut self) {
        // Do nothing
    }

    async fn score(&self, _: Request, _: ResponseContent) {
        // Do nothing
    }
}
