//! Link following and discovery module.
//!
//! The follower module is responsible for:
//! - Extracting links from crawled pages
//! - Validating links against crawl method rules
//! - Resolving relative URLs to absolute URLs
//! - Enqueueing discovered links for future crawling

use crate::seeder::CrawlMethod;
use crate::validation;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use product_os_request::Method;
use product_os_store::{ProductOSKeyValueStore, ProductOSQueueStore};
use std::collections::HashMap;
use std::sync::Arc;
use url::{ParseError, Url};

use crate::logging;
use product_os_browser::{Request, ResponseContent};
use product_os_log_trace::LogTrace;

fn visit_age_seconds(now: i64, stored: i64) -> Option<i64> {
    now.checked_sub(stored)
}

/// Trait for implementing link following strategies.
///
/// Implementors define how to discover and process links from crawled content.
#[async_trait]
pub trait Follower: Send + Sync {
    /// Initialize the follower (setup phase).
    async fn init(&mut self);

    /// Process a page to discover and enqueue links.
    ///
    /// # Parameters
    ///
    /// * `request` - The original request that fetched this page
    /// * `page` - The response content containing links to extract
    async fn follow(&self, request: Request, page: ResponseContent);
}

/// Internal helper for managing follow requests with validation.
#[derive(Clone)]
pub struct FollowerRequest {
    crawl_method: CrawlMethod,
    depth: usize,
    breadth: usize,

    key_value_store: Arc<ProductOSKeyValueStore>,
    queue_store: Arc<ProductOSQueueStore>,
    revisit_delay: u32,
    log_trace: LogTrace,
}

#[derive(Clone, Copy)]
enum EnqueueOutcome {
    QueueReturned,
    RevisitSkipped,
}

impl FollowerRequest {
    fn state(&self) -> crate::state::ObservedState<'_> {
        crate::state::ObservedState::new(&self.key_value_store, &self.log_trace)
    }

    fn is_valid_crawl_domain(&self, url: &Url, request: &Request, _page: &ResponseContent) -> bool {
        validation::is_valid_crawl_domain(
            url,
            request,
            &self.crawl_method,
            self.depth,
            self.breadth,
        )
    }

    fn enqueue(&self, request: &Request) -> Result<EnqueueOutcome, ()> {
        let url_last_visit_tracker_group = "url_last_visit_tracker";

        let mut okay_to_enqueue = false;
        let visit_history = match self.state().optional(
            request.url.to_string().as_str(),
            url_last_visit_tracker_group,
        ) {
            Ok(value) => value,
            Err(_) => {
                logging::emit_operation_failed(&self.log_trace, "link_state_read");
                return Err(());
            }
        };
        if let Some(timestamp) = visit_history {
            match serde_json::from_str::<i64>(timestamp.as_str()) {
                Ok(timestamp_value) => {
                    if let Some(last_download) = DateTime::from_timestamp(timestamp_value, 0) {
                        match visit_age_seconds(Utc::now().timestamp(), last_download.timestamp()) {
                            Some(time_since_last_visit) => {
                                if time_since_last_visit >= i64::from(self.revisit_delay) {
                                    okay_to_enqueue = true;
                                }
                            }
                            None => {
                                logging::emit_visit_history_age_fallback(&self.log_trace);
                                okay_to_enqueue = true;
                            }
                        }
                    } else {
                        logging::emit_visit_history_fallback(&self.log_trace, None);
                        okay_to_enqueue = true;
                    }
                }
                Err(error) => {
                    logging::emit_visit_history_fallback(&self.log_trace, Some(&error));
                    okay_to_enqueue = true;
                }
            }
        } else {
            okay_to_enqueue = true;
        }

        if okay_to_enqueue {
            let serialized = match serde_json::to_string(&request) {
                Ok(s) => s,
                Err(e) => {
                    let _ = e;
                    logging::emit_operation_failed(&self.log_trace, "request_serialization");
                    return Err(());
                }
            };
            match self
                .queue_store
                .queue_specific_push(serialized.as_str(), "crawler_request_queue")
            {
                Ok(()) => Ok(EnqueueOutcome::QueueReturned),
                Err(error) => {
                    logging::emit_store_error(&self.log_trace, "link_enqueue", &error, false);
                    Err(())
                }
            }
        } else {
            Ok(EnqueueOutcome::RevisitSkipped)
        }
    }
}

pub struct DefaultFollower {
    config: crate::config::Crawler,

    key_value_store: Arc<ProductOSKeyValueStore>,
    queue_store: Arc<ProductOSQueueStore>,

    crawl_method: CrawlMethod,
    breadth: usize,
    depth: usize,

    log_trace: LogTrace,
}

impl DefaultFollower {
    pub fn new(
        config: &crate::config::Crawler,
        _browser_config: &product_os_browser::Browser,
        key_value_store: Arc<ProductOSKeyValueStore>,
        queue_store: Arc<ProductOSQueueStore>,
        crawl_method: CrawlMethod,
        breadth: usize,
        depth: usize,
    ) -> Self {
        Self::new_with_log_trace(
            config,
            _browser_config,
            key_value_store,
            queue_store,
            crawl_method,
            breadth,
            depth,
            LogTrace::noop(),
        )
    }

    /// Creates a link follower with an explicitly supplied consumer event hook.
    pub fn new_with_log_trace(
        config: &crate::config::Crawler,
        _browser_config: &product_os_browser::Browser,
        key_value_store: Arc<ProductOSKeyValueStore>,
        queue_store: Arc<ProductOSQueueStore>,
        crawl_method: CrawlMethod,
        breadth: usize,
        depth: usize,
        log_trace: LogTrace,
    ) -> Self {
        Self {
            config: config.to_owned(),
            key_value_store,
            queue_store,

            crawl_method,
            breadth,
            depth,

            log_trace,
        }
    }
}

#[async_trait]
impl Follower for DefaultFollower {
    async fn init(&mut self) {}

    async fn follow(&self, request: Request, page: ResponseContent) {
        // let anchor_identifier = self.config.identifiers.anchor_element.to_owned();
        let depth = match self.crawl_method {
            CrawlMethod::FocusCrawl => self.config.focus_depth,
            CrawlMethod::DeepCrawl => self.config.deep_depth,
            CrawlMethod::BroadDeepCrawl => self.config.broad_deep_depth,
            CrawlMethod::Ignore => self.config.link_chain_depth,
        };

        let breadth = match self.crawl_method {
            CrawlMethod::FocusCrawl | CrawlMethod::DeepCrawl | CrawlMethod::Ignore => 0,
            CrawlMethod::BroadDeepCrawl => self.config.broad_deep_breadth,
        };

        if request.link_chain.len() <= depth {
            let follower_request = FollowerRequest {
                crawl_method: self.crawl_method.clone(),
                depth,
                breadth,
                key_value_store: self.key_value_store.clone(),
                queue_store: self.queue_store.clone(),
                revisit_delay: self.config.revisit_delay,
                log_trace: self.log_trace.clone(),
            };

            crate::task_logging::spawn_task(
                &self.log_trace,
                crate::task_logging::TaskKind::LinkSearch,
                async move {
                    match page.search_links().await {
                        Ok(links) => {
                            let started = std::time::Instant::now();
                            let mut summary = logging::LinkSummary {
                                candidates: links.len() as u64,
                                ..Default::default()
                            };
                            logging::emit_links_discovered(
                                &follower_request.log_trace,
                                links.len(),
                            );

                            for link in links {
                                let follower_request = follower_request.clone();

                                let url_result = match url::Url::parse(link.as_str()) {
                                    Ok(url) => Ok(url),
                                    Err(e) => match e {
                                        ParseError::RelativeUrlWithoutBase => {
                                            match request.url.host() {
                                                None => Err(e),
                                                Some(host) => {
                                                    let mut full_url =
                                                        request.url.scheme().to_string();
                                                    full_url.push_str("://");
                                                    full_url.push_str(&host.to_string());

                                                    if link.starts_with('#') {
                                                        full_url.push('/');
                                                        // Ignore hashtags - full_url.push_str(link.as_str());
                                                    } else if link.starts_with('?') {
                                                        full_url.push('/');
                                                        full_url.push_str(link.as_str());
                                                    } else if link.starts_with('/') {
                                                        full_url.push_str(link.as_str());
                                                    } else {
                                                        full_url.push_str(request.url.path());
                                                        full_url.push_str(link.as_str());
                                                    }

                                                    match Url::parse(full_url.as_str()) {
                                                        Ok(url) => Ok(url),
                                                        Err(e) => Err(e),
                                                    }
                                                }
                                            }
                                        }
                                        _ => Err(e),
                                    },
                                };

                                match url_result {
                                    Ok(url) => {
                                        if follower_request
                                            .is_valid_crawl_domain(&url, &request, &page)
                                        {
                                            let link_chain = request.link_chain.clone();

                                            let new_request = Request {
                                                url,
                                                link_chain,
                                                method: Method::GET,
                                                payload: None,
                                                headers: HashMap::new(),
                                                reload: false,
                                            };

                                            match follower_request.enqueue(&new_request) {
                                                Ok(EnqueueOutcome::QueueReturned) => {
                                                    summary.queue_returned += 1
                                                }
                                                Ok(EnqueueOutcome::RevisitSkipped) => {
                                                    summary.revisit_skipped += 1
                                                }
                                                Err(()) => summary.failed += 1,
                                            }
                                        } else {
                                            summary.out_of_scope += 1;
                                        }
                                    }
                                    Err(e) => {
                                        summary.invalid += 1;
                                        let _ = e;
                                        logging::emit_operation_failed(
                                            &follower_request.log_trace,
                                            "link_parse",
                                        );
                                    }
                                }

                                /*
                                match element.get_attribute(anchor_identifier.clone()).await {
                                    Ok(attribute) => {
                                        match attribute {
                                            None => {}
                                            Some(link) => {
                                                match url::Url::parse(link.as_str()) {
                                                    Ok(url) => {
                                                        let new_request = Request {
                                                            url,
                                                            link_chain: link_chain.clone(),
                                                            crawl_method: request.crawl_method.clone(),
                                                            method: Method::GET,
                                                            payload: None
                                                        };

                                                        let seeder_unlocked = seeder.try_lock_for(core::time::Duration::new(10, 0));
                                                        match seeder_unlocked {
                                                            None => (),
                                                            Some(mut seeder) => {
                                                                match seeder.enqueue(&new_request) {
                                                                    Ok(_) => {
                                                                    }
                                                                    Err(_) => {
                                                                    }
                                                                }
                                                            }
                                                        };
                                                    }
                                                    Err(e) => {
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    Err(e) => {
                                    }
                                }
                                */
                            }
                            logging::emit_link_summary(
                                &follower_request.log_trace,
                                &summary,
                                started.elapsed(),
                            );
                        }
                        Err(e) => {
                            let _ = e;
                            logging::emit_operation_failed(
                                &follower_request.log_trace,
                                "link_search",
                            );
                        }
                    }
                },
            );
        }
    }
}

#[cfg(test)]
mod diagnostic_state_tests {
    use super::*;

    #[test]
    fn visit_age_calculation_reports_overflow_without_panicking() {
        assert_eq!(visit_age_seconds(120, 20), Some(100));
        assert_eq!(visit_age_seconds(i64::MAX, i64::MIN), None);

        let capture = Arc::new(crate::state::tests::Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        logging::emit_visit_history_age_fallback(&trace);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, "product_os.crawler.operation.degraded");
        assert!(records[0]
            .1
            .contains(&("reason".into(), "age_arithmetic_overflow".into())));
        assert!(records[0]
            .1
            .contains(&("outcome".into(), "enqueue_permitted".into())));
    }

    #[test]
    fn diagnostic_link_enqueue_reports_state_and_queue_failures() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let state = crate::state::tests::memory_store();
        let mut queue_config = product_os_store::QueueStore::default();
        queue_config.kind = product_os_store::QueueKind::Memory;
        let mut queue = ProductOSQueueStore::try_new(&queue_config).unwrap();
        queue.connect().unwrap();
        let follower = FollowerRequest {
            crawl_method: CrawlMethod::FocusCrawl,
            depth: 1,
            breadth: 1,
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            revisit_delay: 60,
            log_trace: trace,
        };
        let mut request = Request::new();
        request.url = Url::parse("https://private.example/PRIVATE_link").unwrap();
        assert!(follower.enqueue(&request).is_err());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].0, "product_os.crawler.state.degraded");
        assert!(records[0]
            .1
            .contains(&("stage".into(), "url_last_visit_tracker".into())));
        assert!(records[0]
            .1
            .contains(&("reason".into(), "state_read_failed".into())));
        assert_eq!(records[1].0, "product_os.crawler.operation.failed");
        assert!(records[1]
            .1
            .contains(&("operation".into(), "link_state_read".into())));
        assert!(records[1]
            .1
            .contains(&("reason".into(), "state_unavailable".into())));
        assert!(matches!(
            follower
                .queue_store
                .queue_specific_remove("crawler_request_queue"),
            Err(product_os_store::ProductOSStoreError::BackendError {
                kind: product_os_store::StoreFailureKind::QueueEmpty
                    | product_os_store::StoreFailureKind::TableMissing,
                ..
            })
        ));
    }

    #[test]
    fn diagnostic_link_enqueue_reports_queue_failure_after_absent_history() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let mut state = crate::state::tests::memory_store();
        state.connect().unwrap();
        let mut config = product_os_store::QueueStore::default();
        config.kind = product_os_store::QueueKind::Memory;
        let queue = ProductOSQueueStore::try_new(&config).unwrap();
        let follower = FollowerRequest {
            crawl_method: CrawlMethod::FocusCrawl,
            depth: 1,
            breadth: 1,
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            revisit_delay: 60,
            log_trace: LogTrace::from_arc(capture.clone()),
        };
        let mut request = Request::new();
        request.url = Url::parse("https://private.example/PRIVATE_link").unwrap();
        assert!(follower.enqueue(&request).is_err());
        let records = capture.0.lock().unwrap();
        assert!(records
            .iter()
            .any(|(code, fields)| code.ends_with("operation.failed")
                && fields.contains(&("operation".into(), "link_enqueue".into()))
                && fields.contains(&("reason".into(), "store_not_connected".into()))));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[test]
    fn diagnostic_corrupt_visit_history_reports_permissive_fallback() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let mut state = crate::state::tests::memory_store();
        state.connect().unwrap();
        let mut config = product_os_store::QueueStore::default();
        config.kind = product_os_store::QueueKind::Sink;
        let mut queue = ProductOSQueueStore::try_new(&config).unwrap();
        queue.connect().unwrap();
        let follower = FollowerRequest {
            crawl_method: CrawlMethod::FocusCrawl,
            depth: 1,
            breadth: 1,
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            revisit_delay: 60,
            log_trace: LogTrace::from_arc(capture.clone()),
        };
        let mut request = Request::new();
        request.url = Url::parse("https://private.example/PRIVATE_history").unwrap();
        for (stored, reason) in [
            (String::new(), Some("json_eof")),
            ("PRIVATE_invalid".into(), Some("json_syntax")),
            ("\"PRIVATE_string\"".into(), Some("json_data")),
            (i64::MAX.to_string(), Some("visit_timestamp_invalid")),
            (Utc::now().timestamp().to_string(), None),
            ("0".into(), None),
        ] {
            follower
                .key_value_store
                .group_specific_set(request.url.as_str(), &stored, "url_last_visit_tracker")
                .unwrap();
            let outcome = follower.enqueue(&request).unwrap();
            if stored
                .parse::<i64>()
                .is_ok_and(|timestamp| timestamp > 0 && timestamp != i64::MAX)
            {
                assert!(matches!(outcome, EnqueueOutcome::RevisitSkipped));
            } else {
                assert!(matches!(outcome, EnqueueOutcome::QueueReturned));
            }
            // The diagnostic does not repair or overwrite corrupt persisted history.
            assert_eq!(
                follower
                    .key_value_store
                    .group_specific_get(request.url.as_str(), "url_last_visit_tracker")
                    .unwrap(),
                stored
            );
            let mut records = capture.0.lock().unwrap();
            assert_eq!(records.len(), if reason.is_some() { 2 } else { 1 });
            if let Some(reason) = reason {
                assert_eq!(records[1].0, "product_os.crawler.operation.degraded");
                assert!(records[1].1.contains(&("reason".into(), reason.into())));
                assert!(records[1]
                    .1
                    .contains(&("outcome".into(), "enqueue_permitted".into())));
            }
            records.clear();
        }
    }
}
