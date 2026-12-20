#![allow(dead_code)]

//! # Product OS Crawler
//!
//! Browser-based web crawling with throttling, scoring, and link following.
//!
//! ## Features
//!
//! - **Browser-Based Crawling**: Uses headless browsers for JavaScript-rendered content
//! - **Multiple Crawl Strategies**: Focus, Deep, and Broad-Deep crawling modes
//! - **Throttling**: Adaptive request rate limiting
//! - **Link Following**: Automatic discovery and queueing of related pages
//! - **Content Scoring**: Extensible scoring system for content prioritization
//! - **Actors**: Process crawled content
//!
//! ## Basic Usage
//!
//! ```no_run
//! use product_os_crawler::{Crawler, CrawlMethod};
//!
//! # async fn example() {
//! // Create crawler configuration
//! let crawler_config = product_os_crawler::config::Crawler::default();
//! let browser_config = product_os_browser::Browser::default();
//! let proxy = product_os_proxy::Proxy::new(product_os_proxy::NetworkProxy::default());
//! let kv_config = product_os_store::KeyValueStore::default();
//! let queue_config = product_os_store::QueueStore::default();
//!
//! // Initialize crawler
//! let crawler = Crawler::new(
//!     crawler_config,
//!     browser_config,
//!     proxy,
//!     kv_config,
//!     queue_config,
//!     vec![], // actor_scripts
//!     vec![], // browser_helpers
//! );
//!
//! // Seed a URL to start crawling
//! crawler.seed_url("https://example.com".to_string(), CrawlMethod::FocusCrawl);
//! # }
//! ```
//!
//! ## Crawl Methods
//!
//! - **Focus Crawl**: Stays within the same domain
//! - **Deep Crawl**: Follows links deeply within the same domain
//! - **Broad-Deep Crawl**: Can traverse to related domains based on breadth settings
//! - **Ignore**: Processes URLs without following links
//!
//! ## Cargo Features
//!
//! All features are enabled by default.
//!
//! | Feature | Default | Description |
//! |---------|---------|-------------|
//! | `scoring` | Yes | Content scoring and prioritization |
//! | `following` | Yes | Automatic link discovery and extraction |
//! | `throttling` | Yes | Adaptive request rate limiting |
//! | `actor-support` | Yes | Actor-based content processing pipeline |

#![warn(clippy::all)]
#![warn(clippy::pedantic)]
#![warn(clippy::nursery)]
#![allow(clippy::module_name_repetitions)]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]
#![allow(clippy::future_not_send)]
#![allow(clippy::too_many_lines)]
#![allow(clippy::cast_possible_truncation)]
#![allow(clippy::cast_sign_loss)]
#![allow(clippy::similar_names)]
#![allow(clippy::needless_pass_by_value)]

mod actor_logging;
pub mod config;
mod crawler_actor;
mod dispatch_observation;
pub mod events;
mod follower;
mod logging;
mod request;
mod scorer;
mod seeder;
mod startup;
mod state;
mod task_logging;
mod validation;

use async_trait::async_trait;
use parking_lot::Mutex;
use product_os_browser::{ActorScript, Actors};
use product_os_capabilities::{RegistryService, Service};
use product_os_request::Method;
use product_os_store::{ProductOSKeyValueStore, ProductOSQueueStore};
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;

use crate::seeder::Seeder;

pub use crate::config::{CrawlerSeeder, CrawlerThrottling};
pub use crate::crawler_actor::CrawlerActor;
pub use crate::seeder::CrawlMethod;

/// The main crawler service that coordinates web crawling operations.
///
/// `Crawler` manages the lifecycle of crawling operations, including:
/// - Browser instance management
/// - URL queue management
/// - Proxy configuration
/// - Store connections (key-value and queue)
///
/// # Example
///
/// ```no_run
/// use product_os_crawler::{Crawler, CrawlMethod};
///
/// # async fn example() {
/// let crawler = Crawler::new(
///     product_os_crawler::config::Crawler::default(),
///     product_os_browser::Browser::default(),
///     product_os_proxy::Proxy::new(product_os_proxy::NetworkProxy::default()),
///     product_os_store::KeyValueStore::default(),
///     product_os_store::QueueStore::default(),
///     vec![],
///     vec![],
/// );
///
/// crawler.seed_url("https://example.com".to_string(), CrawlMethod::FocusCrawl);
/// # }
/// ```
pub struct Crawler {
    key: String,

    enabled: bool,
    active: bool,

    seeder: Arc<Mutex<Seeder>>,
    proxy: Arc<AsyncMutex<product_os_proxy::Proxy>>,
    actor: CrawlerActor,
    log_trace: product_os_log_trace::LogTrace,
}

impl Crawler {
    /// Creates a new `Crawler` instance with the specified configuration.
    ///
    /// # Parameters
    ///
    /// * `config` - Crawler-specific configuration including crawl methods, depth, breadth
    /// * `browser_config` - Browser configuration for headless browser instances
    /// * `proxy` - Proxy service for routing requests
    /// * `key_value_store_config` - Configuration for the key-value storage backend
    /// * `queue_store_config` - Configuration for the queue storage backend
    /// * `actor_scripts` - Vector of actor scripts for content processing
    /// * `browser_helpers` - Vector of browser helper implementations
    ///
    /// # Returns
    ///
    /// A new `Crawler` instance ready to start crawling operations.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use product_os_crawler::Crawler;
    ///
    /// let crawler = Crawler::new(
    ///     product_os_crawler::config::Crawler::default(),
    ///     product_os_browser::Browser::default(),
    ///     product_os_proxy::Proxy::new(product_os_proxy::NetworkProxy::default()),
    ///     product_os_store::KeyValueStore::default(),
    ///     product_os_store::QueueStore::default(),
    ///     vec![],
    ///     vec![],
    /// );
    /// ```
    pub fn new(
        config: crate::config::Crawler,
        browser_config: product_os_browser::Browser,
        proxy: product_os_proxy::Proxy,
        key_value_store_config: &product_os_store::KeyValueStore,
        queue_store_config: &product_os_store::QueueStore,
        actor_scripts: Vec<ActorScript>,
        browser_helpers: Vec<Arc<dyn product_os_browser::BrowserHelper>>,
    ) -> Self {
        Self::new_with_log_trace(
            config,
            browser_config,
            proxy,
            key_value_store_config,
            queue_store_config,
            actor_scripts,
            browser_helpers,
            product_os_log_trace::LogTrace::noop(),
        )
    }

    /// Creates a crawler with a consumer-owned event hook.
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_log_trace(
        config: crate::config::Crawler,
        browser_config: product_os_browser::Browser,
        mut proxy: product_os_proxy::Proxy,
        key_value_store_config: &product_os_store::KeyValueStore,
        queue_store_config: &product_os_store::QueueStore,
        actor_scripts: Vec<ActorScript>,
        browser_helpers: Vec<Arc<dyn product_os_browser::BrowserHelper>>,
        log_trace: product_os_log_trace::LogTrace,
    ) -> Self {
        let key = product_os_random::random_string(10);

        // Setup stores
        let mut key_value = match ProductOSKeyValueStore::try_new(key_value_store_config) {
            Ok(store) => store,
            Err(error) => {
                logging::emit_store_error(&log_trace, "key_value_store_create", &error, false);
                panic!("Failed to create key-value store: {error:?}");
            }
        };
        key_value.set_log_trace(log_trace.clone());
        if let Err(e) = key_value.connect() {
            logging::emit_store_error(&log_trace, "store_connection", &e, true);
        }

        let key_value_store = Arc::new(key_value);

        let mut queue = match ProductOSQueueStore::try_new(queue_store_config) {
            Ok(store) => store,
            Err(error) => {
                logging::emit_store_error(&log_trace, "queue_store_create", &error, false);
                panic!("Failed to create queue store: {error:?}");
            }
        };
        queue.set_log_trace(log_trace.clone());
        if let Err(e) = queue.connect() {
            logging::emit_store_error(&log_trace, "store_connection", &e, true);
        }

        let queue_store = Arc::new(queue);

        proxy.add_log_trace(log_trace.clone());
        let proxy_config = Some(proxy.get_config().clone());
        let proxy = Arc::new(AsyncMutex::new(proxy));

        let input_actors = Actors::new_from_script(key_value_store.clone(), actor_scripts);
        let crawler_actor = CrawlerActor::new_with_log_trace(
            &config,
            &browser_config,
            key_value_store.clone(),
            queue_store.clone(),
            input_actors,
            log_trace.clone(),
        );

        let seeder_underlying = Seeder::new_with_log_trace(
            config,
            browser_config,
            proxy_config.as_ref(),
            None,
            key_value_store,
            queue_store,
            browser_helpers.as_slice(),
            log_trace.clone(),
        );
        let seeder: Arc<Mutex<Seeder>> = Arc::new(Mutex::new(seeder_underlying));

        Self {
            key,
            enabled: true,
            active: true,
            seeder,
            proxy,
            actor: crawler_actor,
            log_trace,
        }
    }

    /// Seeds a URL to start or continue a crawl operation.
    ///
    /// This method parses the provided URL and adds it to the crawl queue if valid.
    /// The URL will be processed according to the specified crawl method.
    ///
    /// # Parameters
    ///
    /// * `url_string` - The URL to seed (must be a valid HTTP/HTTPS URL)
    /// * `crawl_method` - The crawling strategy to use for this URL
    ///
    /// # Example
    ///
    /// ```no_run
    /// use product_os_crawler::{Crawler, CrawlMethod};
    /// # let crawler = Crawler::new(
    /// #     product_os_crawler::config::Crawler::default(),
    /// #     product_os_browser::Browser::default(),
    /// #     product_os_proxy::Proxy::new(product_os_proxy::NetworkProxy::default()),
    /// #     product_os_store::KeyValueStore::default(),
    /// #     product_os_store::QueueStore::default(),
    /// #     vec![],
    /// #     vec![],
    /// # );
    ///
    /// crawler.seed_url(
    ///     "https://example.com".to_string(),
    ///     CrawlMethod::FocusCrawl
    /// );
    /// ```
    ///
    /// # Note
    ///
    /// Invalid URLs are silently ignored. Consider using `seed_url_checked` for
    /// error reporting (if available in future versions).
    ///
    /// # Security
    ///
    /// Only HTTP and HTTPS schemes are supported for security reasons.
    pub fn seed_url(&self, url_string: &str, crawl_method: &CrawlMethod) {
        let seeder_clone = self.seeder.clone();

        match url::Url::parse(url_string) {
            Ok(url) => {
                // Security: Only allow HTTP/HTTPS schemes
                let scheme = url.scheme();
                if scheme != "http" && scheme != "https" {
                    logging::emit_url_rejected(&self.log_trace, "unsupported_scheme");
                    return;
                }

                // Security: Validate URL has a host
                if url.host().is_none() {
                    logging::emit_url_rejected(&self.log_trace, "host_missing");
                    return;
                }

                if let Some(seeder_locked) =
                    seeder_clone.try_lock_for(core::time::Duration::from_secs(10))
                {
                    seeder_locked.seed(&url, crawl_method, Method::GET, None);
                } else {
                    logging::emit_url_rejected(&self.log_trace, "seeder_lock_timeout");
                }
            }
            Err(e) => {
                let _ = e;
                logging::emit_url_rejected(&self.log_trace, "invalid_url");
            }
        }
    }
}

#[async_trait]
impl Service for Crawler {
    async fn register(&self, service: Arc<dyn Service>) -> RegistryService {
        logging::emit_operation_failed(&self.log_trace, "mutable_service_required");
        RegistryService {
            identifier: "Crawler".to_string(),
            key: String::new(),
            kind: "Crawler".to_string(),
            active: false,
            enabled: false,
            created_at: Default::default(),
            updated_at: Default::default(),
            service: Some(service),
            service_mut: None,
        }
    }

    async fn register_mut(&self, service: Arc<Mutex<dyn Service>>) -> RegistryService {
        RegistryService {
            identifier: "Crawler".to_string(),
            key: self.key.clone(),
            kind: "Crawler".to_string(),
            active: false,
            enabled: false,
            created_at: Default::default(),
            updated_at: Default::default(),
            service: None,
            service_mut: Some(service),
        }
    }

    fn identifier(&self) -> String {
        "Crawler".to_string()
    }

    fn key(&self) -> String {
        self.key.clone()
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn is_active(&self) -> bool {
        self.active
    }

    #[allow(clippy::await_holding_lock)]
    async fn status(&self) -> Result<(), ()> {
        let seeder = self.seeder.clone();
        let log_trace = self.log_trace.clone();

        task_logging::spawn_task(
            &self.log_trace,
            task_logging::TaskKind::Status,
            async move {
                if let Some(seeder_guard) = seeder.try_lock_for(core::time::Duration::from_secs(10))
                {
                    seeder_guard.download().await;
                } else {
                    logging::emit_operation_failed(&log_trace, "browser_lock_timeout");
                }
            },
        );
        Ok(())
    }

    async fn init_service(&self) -> Result<(), ()> {
        logging::emit_operation_failed(&self.log_trace, "mutable_service_required");
        Err(())
    }

    async fn start(&self) -> Result<(), ()> {
        logging::emit_operation_failed(&self.log_trace, "mutable_service_required");
        Err(())
    }

    async fn stop(&self) -> Result<(), ()> {
        logging::emit_operation_failed(&self.log_trace, "mutable_service_required");
        Err(())
    }

    async fn restart(&self) -> Result<(), ()> {
        logging::emit_operation_failed(&self.log_trace, "mutable_service_required");
        Err(())
    }

    async fn init_service_mut(&mut self) -> Result<(), ()> {
        let mut progress = startup::Startup::new(self.log_trace.clone());
        progress.begin("seeder_lock");
        let downloaders: Vec<Arc<AsyncMutex<product_os_browser::ProductOSBrowser>>> = {
            let seeder_clone = self.seeder.clone();
            let Some(seeder_locked) =
                seeder_clone.try_lock_for(core::time::Duration::from_secs(10))
            else {
                progress.seeder_lock_failed();
                return Err(());
            };
            seeder_locked
                .get_downloaders()
                .map(|(_, downloader)| Arc::clone(downloader))
                .collect()
        };
        progress.discovered(downloaders.len());
        for (index, downloader) in downloaders.into_iter().enumerate() {
            progress.browser_lock(index);
            let Ok(mut browser) =
                tokio::time::timeout(core::time::Duration::from_secs(10), downloader.lock()).await
            else {
                progress.browser_lock_timeout();
                continue;
            };
            progress.browser_start();
            progress.browser_result(browser.init_browser().await);
        }
        progress.proxy_lock();
        let proxy_arc = Arc::clone(&self.proxy);
        match tokio::time::timeout(core::time::Duration::from_secs(30), async {
            let mut proxy = proxy_arc.lock().await;
            progress.begin("proxy_start");
            proxy.start_mut().await
        })
        .await
        {
            Ok(Ok(())) => {
                progress.returned();
                Ok(())
            }
            Ok(Err(())) => {
                progress.proxy_failed(false);
                Err(())
            }
            Err(_) => {
                progress.proxy_failed(true);
                Err(())
            }
        }
    }

    async fn start_mut(&mut self) -> Result<(), ()> {
        Ok(())
    }

    async fn stop_mut(&mut self) -> Result<(), ()> {
        logging::emit_operation_failed(&self.log_trace, "unsupported_operation");
        Err(())
    }

    async fn restart_mut(&mut self) -> Result<(), ()> {
        logging::emit_operation_failed(&self.log_trace, "unsupported_operation");
        Err(())
    }
}

#[cfg(test)]
mod startup_diagnostic_tests {
    use super::*;
    use crate::startup::tests::{field, Capture};
    fn crawler(capture: &Arc<Capture>, count: usize) -> Crawler {
        let mut config = config::Crawler::default();
        config.seeder.multi_instance = true;
        config.seeder.instances = count;
        let mut browser = product_os_browser::Browser::default();
        browser.auto_start = false;
        let mut kv = product_os_store::KeyValueStore::default();
        kv.kind = product_os_store::KeyValueKind::Sink;
        let mut queue = product_os_store::QueueStore::default();
        queue.kind = product_os_store::QueueKind::Sink;
        Crawler::new_with_log_trace(
            config,
            browser,
            product_os_proxy::Proxy::new(product_os_proxy::NetworkProxy::default()),
            &kv,
            &queue,
            vec![],
            vec![],
            product_os_log_trace::LogTrace::from_arc(capture.clone()),
        )
    }
    #[tokio::test]
    async fn diagnostic_actual_init_drop_after_browser_noop() {
        use std::future::Future;
        let capture = Arc::new(Capture::default());
        let mut crawler = crawler(&capture, 1);
        let proxy = crawler.proxy.clone();
        let _held = proxy.lock().await; // Prevent proxy.run, listeners or certificate work.
        let mut init = Box::pin(crawler.init_service_mut());
        std::future::poll_fn(|cx| {
            assert!(init.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        drop(init);
        let records = capture.0.lock().unwrap();
        let (code, fields) = records.last().unwrap();
        assert_eq!(code, "product_os.crawler.startup.interrupted");
        assert_eq!(field(fields, "stage"), Some("proxy_lock"));
        assert_eq!(field(fields, "browser_count"), Some("1"));
        assert_eq!(field(fields, "browser_attempted"), Some("1"));
        assert_eq!(field(fields, "browser_returned"), Some("1"));
        assert_eq!(field(fields, "discovery_complete"), Some("true"));
        assert!(!records
            .iter()
            .any(|(_, fields)| field(fields, "stage") == Some("proxy_start")));
    }
    #[tokio::test(start_paused = true)]
    async fn diagnostic_actual_init_browser_and_proxy_lock_deadlines() {
        let capture = Arc::new(Capture::default());
        let mut crawler = crawler(&capture, 1);
        let browser = crawler
            .seeder
            .lock()
            .get_downloaders()
            .next()
            .unwrap()
            .1
            .clone();
        let _browser_held = browser.lock().await;
        let proxy = crawler.proxy.clone();
        let _proxy_held = proxy.lock().await;
        assert!(crawler.init_service_mut().await.is_err());
        let records = capture.0.lock().unwrap();
        assert!(records
            .iter()
            .any(|(_, fields)| field(fields, "reason") == Some("browser_lock_timeout")));
        let (code, fields) = records.last().unwrap();
        assert_eq!(code, "product_os.crawler.startup.failed");
        assert_eq!(field(fields, "reason"), Some("proxy_lock_timeout"));
        assert_eq!(field(fields, "stage"), Some("proxy_lock"));
        assert_eq!(field(fields, "timeout_ms"), Some("30000"));
        assert_eq!(field(fields, "browser_lock_timeouts"), Some("1"));
        assert_eq!(field(fields, "browser_attempted"), Some("0"));
    }
}

#[cfg(test)]
mod dependency_hook_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    #[derive(Default)]
    struct Capture {
        records: std::sync::Mutex<Vec<(String, Vec<(String, String)>)>>,
        reject: bool,
    }
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            product_os_log_trace::tracing::validate_policy_coverage(
                event.descriptor,
                product_os_log_trace::tracing::product_os_server_default_policy(
                    event.descriptor.code.as_str(),
                ),
                &[],
            )
            .unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    (
                        field.key.to_owned(),
                        match field.value {
                            FieldValue::Code(value) => value.to_owned(),
                            FieldValue::Explanation(value) => value.as_str().to_owned(),
                            FieldValue::Count(value) | FieldValue::DurationMs(value) => {
                                value.to_string()
                            }
                            FieldValue::Bool(value) => value.to_string(),
                            FieldValue::StatusCode(value) => value.to_string(),
                            FieldValue::CodeLocation(value) => {
                                format!("{}:{}", value.component(), value.path())
                            }
                            _ => panic!("unexpected field"),
                        },
                    )
                })
                .collect::<Vec<_>>();
            assert!(!format!("{fields:?}").contains("PRIVATE_"));
            self.records
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().to_owned(), fields));
            if self.reject {
                Err(EmitError)
            } else {
                Ok(())
            }
        }
    }
    fn configured_proxy(capture: &Arc<Capture>) -> product_os_proxy::Proxy {
        let mut config = product_os_proxy::NetworkProxy::default();
        config.certificate_authority = None; // Reject before CA, listener or trust work.
        let mut proxy = product_os_proxy::Proxy::new(config);
        proxy.with_log_trace(LogTrace::from_arc(capture.clone()));
        proxy
    }
    #[tokio::test]
    async fn diagnostic_crawler_hook_reaches_dependencies_and_preserves_proxy_consumer() {
        for reject_existing in [false, true] {
            let capture = Arc::new(Capture::default());
            let existing = Arc::new(Capture {
                reject: reject_existing,
                ..Default::default()
            });
            let mut kv = product_os_store::KeyValueStore::default();
            kv.kind = product_os_store::KeyValueKind::Memory;
            let mut queue = product_os_store::QueueStore::default();
            queue.kind = product_os_store::QueueKind::Sink;
            let mut browser = product_os_browser::Browser::default();
            browser.auto_start = false;
            let mut crawler = Crawler::new_with_log_trace(
                config::Crawler::default(),
                browser,
                configured_proxy(&existing),
                &kv,
                &queue,
                vec![],
                vec![],
                LogTrace::from_arc(capture.clone()),
            );
            {
                let records = capture.records.lock().unwrap();
                assert_eq!(
                    records
                        .iter()
                        .filter(
                            |(code, fields)| code == "product_os.store.operation.completed"
                                && fields.contains(&("operation".into(), "connect".into()))
                        )
                        .count(),
                    2
                );
                assert_eq!(
                    records
                        .iter()
                        .filter(|(code, _)| code == "product_os.browser.created")
                        .count(),
                    1
                );
            }
            let mut request = product_os_browser::Request::new();
            request.url = url::Url::parse("https://private.example/PRIVATE_request").unwrap();
            assert!(crawler.seeder.lock().enqueue(&request).is_ok());
            assert!(crawler.init_service_mut().await.is_err());
            let records = capture.records.lock().unwrap();
            assert!(records.iter().any(|(code, fields)| code
                == "product_os.store.operation.rejected"
                && fields.contains(&("reason".into(), "table_missing".into()))));
            assert!(records.iter().any(|(code, fields)| code
                == "product_os.store.operation.completed"
                && fields.contains(&("operation".into(), "enqueue".into()))));
            let new_proxy: Vec<_> = records
                .iter()
                .filter(|(code, _)| code == "product_os.proxy.lifecycle.failed")
                .collect();
            let old_records = existing.records.lock().unwrap();
            assert_eq!(new_proxy.len(), 2);
            assert_eq!(old_records.len(), 2);
            assert!(old_records[0]
                .1
                .contains(&("stage".into(), "ca_load".into())));
            assert!(old_records[1]
                .1
                .contains(&("stage".into(), "server_start".into())));
            for (forwarded, original) in new_proxy.iter().zip(old_records.iter()) {
                assert_eq!(*forwarded, original);
            }
        }
        for manifest in [
            events::ALL,
            product_os_browser::events::ALL,
            product_os_proxy::events::ALL,
            product_os_store::events::ALL,
        ] {
            for descriptor in manifest {
                product_os_log_trace::tracing::validate_policy_coverage(
                    descriptor,
                    product_os_log_trace::tracing::product_os_server_default_policy(
                        descriptor.code.as_str(),
                    ),
                    &[],
                )
                .unwrap();
            }
        }
    }
    #[tokio::test]
    async fn diagnostic_legacy_constructor_retains_preconfigured_proxy_hook() {
        let existing = Arc::new(Capture::default());
        let mut kv = product_os_store::KeyValueStore::default();
        kv.kind = product_os_store::KeyValueKind::Sink;
        let mut queue = product_os_store::QueueStore::default();
        queue.kind = product_os_store::QueueKind::Sink;
        let mut browser = product_os_browser::Browser::default();
        browser.auto_start = false;
        let mut crawler = Crawler::new(
            config::Crawler::default(),
            browser,
            configured_proxy(&existing),
            &kv,
            &queue,
            vec![],
            vec![],
        );
        assert!(crawler.init_service_mut().await.is_err());
        let records = existing.records.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].0, "product_os.proxy.lifecycle.failed");
        assert!(records[0].1.contains(&("stage".into(), "ca_load".into())));
        assert!(records[1]
            .1
            .contains(&("stage".into(), "server_start".into())));
    }
}
