//! Internal request structures for crawler operations.
//!
//! This module defines internal request types used within the crawler.
//! These differ from the external `product_os_browser::Request` type.

use crate::seeder::CrawlMethod;
use product_os_request::Method;
use serde::{Deserialize, Serialize};
use url::Url;

/// Internal request representation used within the crawler.
///
/// This structure wraps crawler-specific metadata around URLs being processed.
/// It is primarily used for serialization/deserialization in queues and stores.
///
/// # Note
///
/// This type is distinct from `product_os_browser::Request` and is intended
/// for internal use only. It may be removed or made private in future versions.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct InternalRequest {
    pub url: url::Url,
    pub link_chain: Vec<url::Url>,
    pub crawl_method: CrawlMethod,
    pub method: product_os_request::Method,
    pub payload: Option<serde_json::Value>,
}

impl InternalRequest {
    /// Creates a new `InternalRequest` with default/empty values.
    ///
    /// # Returns
    ///
    /// An `InternalRequest` with a placeholder URL and default field values.
    ///
    /// # Example
    ///
    /// ```ignore
    /// // InternalRequest is not publicly exported
    /// let request = InternalRequest::new();
    /// ```
    pub fn new() -> Self {
        Self {
            // Safe unwrap: hardcoded valid URL
            url: Url::parse("http://empty.none/").expect("hardcoded URL should be valid"),
            link_chain: vec![],
            crawl_method: CrawlMethod::FocusCrawl,
            method: Method::GET,
            payload: None,
        }
    }
}

impl Default for InternalRequest {
    fn default() -> Self {
        Self::new()
    }
}
