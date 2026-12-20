//! Seeder module for managing crawler instances and request queuing.
//!
//! The seeder is responsible for:
//! - Managing multiple browser instances for concurrent crawling
//! - Enqueueing and dequeuing crawl requests
//! - Implementing adaptive throttling strategies
//! - Tracking visit history and enforcing revisit delays

use chrono::{DateTime, Utc};
use product_os_browser::{
    BrowserWindowStatus, NetworkProxy, ProductOSBrowser, Request, WindowSelect, VPN,
};
use product_os_log_trace::LogTrace;
use product_os_store::{ProductOSKeyValueStore, ProductOSQueueStore};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::hash_map::Iter;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

static ADMISSION_STATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock_admission_state(trace: &LogTrace) -> std::sync::MutexGuard<'static, ()> {
    match ADMISSION_STATE_LOCK.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            crate::logging::emit_operation_degraded(trace, "admission_state_lock_recovered");
            poisoned.into_inner()
        }
    }
}

fn panic_browser_construction(trace: &LogTrace, error: product_os_browser::ProductOSError) -> ! {
    crate::logging::emit_browser_error(trace, "browser_create", &error);
    panic!("valid browser config: {error:?}");
}

fn increment_throttle_counter(value: u32, trace: &LogTrace) -> Option<u32> {
    value.checked_add(1).or_else(|| {
        crate::logging::emit_throttle_operation_failed(trace, "throttle_counter_overflow");
        None
    })
}

fn multiply_throttle_value(value: u32, multiplier: u32, trace: &LogTrace) -> Option<u32> {
    value.checked_mul(multiplier).or_else(|| {
        crate::logging::emit_throttle_operation_failed(trace, "throttle_arithmetic_overflow");
        None
    })
}

fn normalize_throttle_elapsed(elapsed: chrono::Duration) -> (chrono::Duration, bool) {
    if elapsed < chrono::Duration::zero() {
        (chrono::Duration::zero(), true)
    } else {
        (elapsed, false)
    }
}

fn throttle_wait_duration(
    current_rate: u32,
    time_passed: chrono::Duration,
    trace: &LogTrace,
) -> Option<Duration> {
    let wait_time = chrono::Duration::seconds(i64::from(current_rate))
        .checked_sub(&time_passed)
        .and_then(|remaining| remaining.checked_add(&chrono::Duration::seconds(1)));
    let Some(wait_time) = wait_time else {
        crate::logging::emit_throttle_operation_failed(trace, "throttle_wait_overflow");
        return None;
    };
    match u64::try_from(wait_time.num_seconds()) {
        Ok(seconds) => Some(Duration::from_secs(seconds)),
        Err(_) => {
            crate::logging::emit_throttle_operation_failed(trace, "throttle_wait_invalid");
            None
        }
    }
}

/// Crawling strategy enumeration.
///
/// Defines how aggressively the crawler should follow links and traverse domains.
///
/// # Variants
///
/// * `Ignore` - Process single URLs without following any links
/// * `FocusCrawl` - Stay strictly within the seed domain
/// * `DeepCrawl` - Follow links deeply within the same domain
/// * `BroadDeepCrawl` - Allow traversal to related domains based on breadth settings
///
/// # Example
///
/// ```
/// use product_os_crawler::CrawlMethod;
///
/// let method = CrawlMethod::parse_crawl_method("focus");
/// assert!(matches!(method, CrawlMethod::FocusCrawl));
/// ```
#[derive(Clone, Serialize, Deserialize, Debug)]
pub enum CrawlMethod {
    Ignore,
    FocusCrawl,
    DeepCrawl,
    BroadDeepCrawl,
}

impl CrawlMethod {
    /// Converts a string slice to a `CrawlMethod`.
    ///
    /// # Parameters
    ///
    /// * `method` - String identifier for the crawl method
    ///
    /// # Returns
    ///
    /// The corresponding `CrawlMethod` variant, defaulting to `Ignore` for unknown values.
    ///
    /// # Recognized Values
    ///
    /// * `"focus"` → `CrawlMethod::FocusCrawl`
    /// * `"deep"` → `CrawlMethod::DeepCrawl`
    /// * `"broad_deep"` → `CrawlMethod::BroadDeepCrawl`
    /// * Any other value → `CrawlMethod::Ignore`
    ///
    /// # Example
    ///
    /// ```
    /// use product_os_crawler::CrawlMethod;
    ///
    /// let method = CrawlMethod::parse_crawl_method("focus");
    /// assert!(matches!(method, CrawlMethod::FocusCrawl));
    ///
    /// let unknown = CrawlMethod::parse_crawl_method("unknown");
    /// assert!(matches!(unknown, CrawlMethod::Ignore));
    /// ```
    #[must_use]
    pub fn parse_crawl_method(method: &str) -> Self {
        match method {
            "focus" => Self::FocusCrawl,
            "broad_deep" => Self::BroadDeepCrawl,
            "deep" => Self::DeepCrawl,
            _ => Self::Ignore,
        }
    }
}

/// Direction for throttling adjustments.
///
/// Used to indicate whether the crawler should become more or less aggressive
/// in its request patterns.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub enum ThrottleDirection {
    /// Reduce request rate (be more conservative)
    Loosen,
    /// Increase request rate (be more aggressive)
    Tighten,
}

/// Represents an active crawl operation for a specific domain.
#[derive(Clone, Serialize, Deserialize, Debug)]
struct ActiveCrawl {
    pub request: Request,
    pub crawl_method: CrawlMethod,
    pub count: u64,
}

/// The Seeder manages browser instances and coordinates crawling operations.
///
/// Responsibilities include:
/// - Managing a pool of browser instances for concurrent crawling
/// - Queuing and dequeuing requests
/// - Implementing adaptive throttling to respect server limits
/// - Tracking visit history and enforcing revisit delays
///
/// # Architecture
///
/// The seeder maintains multiple browser instances (configurable via `multi_instance`
/// setting) to enable concurrent crawling while respecting rate limits on a per-domain
/// basis.
pub struct Seeder {
    instances: HashMap<String, Arc<Mutex<ProductOSBrowser>>>,

    // randomizer: Arc<Mutex<product_os_security::RandomGenerator>>,
    config: crate::config::Crawler,
    browser_config: product_os_browser::Browser,

    key_value_store: Arc<ProductOSKeyValueStore>,
    queue_store: Arc<ProductOSQueueStore>,
    log_trace: LogTrace,
}

impl Seeder {
    fn state(&self) -> crate::state::ObservedState<'_> {
        crate::state::ObservedState::new(&self.key_value_store, &self.log_trace)
    }

    pub fn new(
        config: crate::config::Crawler,
        browser_config: product_os_browser::Browser,
        proxy_config: Option<&NetworkProxy>,
        vpn_config: Option<&VPN>,
        key_value_store: Arc<ProductOSKeyValueStore>,
        queue_store: Arc<ProductOSQueueStore>,
        browser_helpers: &[Arc<dyn product_os_browser::BrowserHelper>],
    ) -> Self {
        Self::new_with_log_trace(
            config,
            browser_config,
            proxy_config,
            vpn_config,
            key_value_store,
            queue_store,
            browser_helpers,
            LogTrace::noop(),
        )
    }

    /// Creates a seeder with an explicitly supplied consumer event hook.
    pub fn new_with_log_trace(
        config: crate::config::Crawler,
        browser_config: product_os_browser::Browser,
        proxy_config: Option<&NetworkProxy>,
        vpn_config: Option<&VPN>,
        key_value_store: Arc<ProductOSKeyValueStore>,
        queue_store: Arc<ProductOSQueueStore>,
        browser_helpers: &[Arc<dyn product_os_browser::BrowserHelper>],
        log_trace: LogTrace,
    ) -> Self {
        let mut instances = HashMap::new();

        let instance_count = if config.seeder.multi_instance {
            config.seeder.instances
        } else {
            1
        };
        for _ in 0..instance_count {
            let identifier = product_os_random::random_string(10);

            let instance = match ProductOSBrowser::new_with_log_trace(
                identifier.clone(),
                Some(key_value_store.clone()),
                browser_config.clone(),
                proxy_config.cloned(),
                vpn_config.cloned(),
                log_trace.clone(),
            ) {
                Ok(instance) => instance,
                Err(error) => panic_browser_construction(&log_trace, error),
            };
            for helper in browser_helpers {
                instance.add_helper(helper.to_owned());
            }
            instances.insert(identifier, Arc::new(Mutex::new(instance)));
        }

        Self {
            instances,

            // randomizer: Arc::new(Mutex::new(underlying_randomizer)),
            config,
            browser_config,

            key_value_store,
            queue_store,
            log_trace,
        }
    }

    pub fn get_downloaders(&self) -> Iter<'_, String, Arc<Mutex<ProductOSBrowser>>> {
        self.instances.iter()
    }

    pub fn enqueue(&self, request: &Request) -> Result<(), ()> {
        if !self.may_enqueue(request)? {
            crate::logging::emit(&self.log_trace, &crate::events::SEED_SKIPPED);
            return Ok(());
        }
        self.enqueue_validated(request)
    }

    fn may_enqueue(&self, request: &Request) -> Result<bool, ()> {
        let url_last_visit_tracker_group = "url_last_visit_tracker";

        let visit_history = match self.state().optional(
            request.url.to_string().as_str(),
            url_last_visit_tracker_group,
        ) {
            Ok(value) => value,
            Err(_) => {
                crate::logging::emit_operation_failed(&self.log_trace, "seed_state_read");
                return Err(());
            }
        };
        if let Some(timestamp) = visit_history {
            let timestamp_value: i64 = match serde_json::from_str(timestamp.as_str()) {
                Ok(value) => value,
                Err(_) => {
                    crate::logging::emit_operation_failed(&self.log_trace, "visit_history_decode");
                    return Err(());
                }
            };
            if let Some(last_download) = DateTime::from_timestamp(timestamp_value, 0) {
                let Some(time_since_last_visit) = Utc::now()
                    .timestamp()
                    .checked_sub(last_download.timestamp())
                else {
                    crate::logging::emit_operation_failed(&self.log_trace, "visit_age_overflow");
                    return Err(());
                };
                if time_since_last_visit >= i64::from(self.config.revisit_delay) {
                    return Ok(true);
                }
            } else {
                crate::logging::emit_operation_failed(&self.log_trace, "visit_timestamp_invalid");
                return Err(());
            }
            return Ok(false);
        }
        Ok(true)
    }

    fn enqueue_validated(&self, request: &Request) -> Result<(), ()> {
        let serialized = match serde_json::to_string(request) {
            Ok(value) => value,
            Err(_) => {
                crate::logging::emit_operation_failed(&self.log_trace, "request_serialization");
                return Err(());
            }
        };
        match self
            .queue_store
            .queue_specific_push(serialized.as_str(), "crawler_request_queue")
        {
            Ok(()) => {
                crate::logging::emit(&self.log_trace, &crate::events::SEED_ACCEPTED);
                Ok(())
            }
            Err(error) => {
                crate::logging::emit_store_error(&self.log_trace, "seed_enqueue", &error, false);
                Err(())
            }
        }
    }

    fn enqueue_registered(&self, request: &Request) -> bool {
        if self.enqueue_validated(request).is_err() {
            crate::logging::emit_operation_failed(
                &self.log_trace,
                "registered_enqueue_unconfirmed",
            );
            return false;
        }
        true
    }

    pub fn enqueue_queued_domain(&self, request: &Request, crawl_method: &CrawlMethod) {
        let _ = self.try_enqueue_queued_domain(request, crawl_method);
    }

    fn initialize_throttle_state(&self, domain: &str) -> bool {
        let config = &self.config.seeder.throttling;
        let values = [
            ("current_frequencies", config.default_frequency.to_string()),
            ("current_rates", config.default_rate.to_string()),
            ("current_waits", config.default_wait.to_string()),
            ("number_of_downloads_within_rates", "0".into()),
            ("last_throttle_window_times", Utc::now().to_rfc3339()),
            ("wait_counters", "0".into()),
            ("change_tight_counters", "0".into()),
            ("change_loose_counters", "0".into()),
            ("last_adjust_requests", "0".into()),
            ("crawl_download_count", "0".into()),
        ];
        for (group, value) in values {
            if self
                .state()
                .group_specific_set(domain, &value, group)
                .is_err()
            {
                crate::logging::emit_operation_failed(&self.log_trace, "throttle_initialization");
                return false;
            }
        }
        true
    }

    fn try_enqueue_queued_domain(&self, request: &Request, crawl_method: &CrawlMethod) -> bool {
        let Some(domain) = request.url.domain().map(str::to_owned) else {
            crate::logging::emit_url_rejected(&self.log_trace, "host_missing");
            return false;
        };
        let _admission_state_guard = lock_admission_state(&self.log_trace);
        let Some(mut focus_active_crawl_domains): Option<HashMap<String, ActiveCrawl>> = self
            .state()
            .json_or_default("focus", "active_crawl_domains")
        else {
            return false;
        };
        let Some(mut deep_active_crawl_domains): Option<HashMap<String, ActiveCrawl>> =
            self.state().json_or_default("deep", "active_crawl_domains")
        else {
            return false;
        };
        let Some(mut broad_deep_active_crawl_domains): Option<HashMap<String, ActiveCrawl>> = self
            .state()
            .json_or_default("broad_deep", "active_crawl_domains")
        else {
            return false;
        };

        match self.may_enqueue(request) {
            Ok(true) => {}
            Ok(false) => {
                crate::logging::emit(&self.log_trace, &crate::events::SEED_SKIPPED);
                return true;
            }
            Err(()) => return false,
        }
        if !self.initialize_throttle_state(&domain) {
            return false;
        }
        match *crawl_method {
            CrawlMethod::FocusCrawl => {
                focus_active_crawl_domains.insert(
                    domain.clone(),
                    ActiveCrawl {
                        request: request.clone(),
                        crawl_method: CrawlMethod::FocusCrawl,
                        count: 0,
                    },
                );
                if !self.state().set_json(
                    "focus",
                    &focus_active_crawl_domains,
                    "active_crawl_domains",
                ) {
                    return false;
                }
            }
            CrawlMethod::DeepCrawl => {
                deep_active_crawl_domains.insert(
                    domain.clone(),
                    ActiveCrawl {
                        request: request.clone(),
                        count: 0,
                        crawl_method: CrawlMethod::DeepCrawl,
                    },
                );
                if !self.state().set_json(
                    "deep",
                    &deep_active_crawl_domains,
                    "active_crawl_domains",
                ) {
                    return false;
                }
            }
            CrawlMethod::BroadDeepCrawl => {
                broad_deep_active_crawl_domains.insert(
                    domain.clone(),
                    ActiveCrawl {
                        request: request.clone(),
                        count: 0,
                        crawl_method: CrawlMethod::BroadDeepCrawl,
                    },
                );
                if !self.state().set_json(
                    "broad_deep",
                    &broad_deep_active_crawl_domains,
                    "active_crawl_domains",
                ) {
                    return false;
                }
            }
            CrawlMethod::Ignore => {}
        }

        self.enqueue_registered(request)
    }

    pub fn seed(
        &self,
        url: &url::Url,
        crawl_method: &CrawlMethod,
        method: product_os_request::Method,
        payload: Option<Value>,
    ) {
        let request = Request {
            url: url.clone(),
            link_chain: vec![],
            method,
            payload,
            headers: HashMap::new(),
            reload: false,
        };

        crate::logging::emit(&self.log_trace, &crate::events::SEED_RECEIVED);

        let _admission_state_guard = lock_admission_state(&self.log_trace);

        // let now = Utc::now();

        let Some(mut focus_active_crawl_domains): Option<HashMap<String, ActiveCrawl>> = self
            .state()
            .json_or_default("focus", "active_crawl_domains")
        else {
            return;
        };
        let Some(mut deep_active_crawl_domains): Option<HashMap<String, ActiveCrawl>> =
            self.state().json_or_default("deep", "active_crawl_domains")
        else {
            return;
        };
        let Some(mut broad_deep_active_crawl_domains): Option<HashMap<String, ActiveCrawl>> = self
            .state()
            .json_or_default("broad_deep", "active_crawl_domains")
        else {
            return;
        };
        let Some(mut queue_crawl_domains): Option<Vec<Request>> = self
            .state()
            .json_or_default("queue", "active_crawl_domains")
        else {
            return;
        };

        let concurrent_crawls = focus_active_crawl_domains.len()
            + deep_active_crawl_domains.len()
            + broad_deep_active_crawl_domains.len();

        let Some(domain) = url.domain().map(str::to_owned) else {
            crate::logging::emit_url_rejected(&self.log_trace, "host_missing");
            return;
        };

        if focus_active_crawl_domains.contains_key(&domain)
            || deep_active_crawl_domains.contains_key(&domain)
            || broad_deep_active_crawl_domains.contains_key(&domain)
            || queue_crawl_domains
                .iter()
                .any(|queued| queued.url.domain() == Some(domain.as_str()))
        {
            crate::logging::emit_seed_admission(&self.log_trace, &crate::events::SEED_DUPLICATE);
            return;
        }

        let (group, active) = match crawl_method {
            CrawlMethod::FocusCrawl => ("focus", &mut focus_active_crawl_domains),
            CrawlMethod::DeepCrawl => ("deep", &mut deep_active_crawl_domains),
            CrawlMethod::BroadDeepCrawl => ("broad_deep", &mut broad_deep_active_crawl_domains),
            CrawlMethod::Ignore => {
                crate::logging::emit_seed_admission(&self.log_trace, &crate::events::SEED_IGNORED);
                return;
            }
        };

        if concurrent_crawls >= self.config.max_concurrent_crawls {
            queue_crawl_domains.push(request);
            if self
                .state()
                .set_json("queue", &queue_crawl_domains, "active_crawl_domains")
            {
                crate::logging::emit_seed_admission(&self.log_trace, &crate::events::SEED_DEFERRED);
            }
            return;
        }

        match self.may_enqueue(&request) {
            Ok(true) => {}
            Ok(false) => {
                crate::logging::emit(&self.log_trace, &crate::events::SEED_SKIPPED);
                return;
            }
            Err(()) => return,
        }
        if !self.initialize_throttle_state(&domain) {
            return;
        }
        active.insert(
            domain.clone(),
            ActiveCrawl {
                request: request.clone(),
                crawl_method: crawl_method.clone(),
                count: 0,
            },
        );
        if !self.state().set_json(group, active, "active_crawl_domains") {
            return;
        }

        self.enqueue_registered(&request);
    }

    pub async fn download(&self) {
        let browser_instances: Vec<_> = self.instances.values().cloned().collect();
        let mut dispatch = crate::dispatch_observation::DispatchObservation::new(
            self.log_trace.clone(),
            browser_instances.len(),
        );
        let crawl_method = CrawlMethod::parse_crawl_method(self.config.method.as_str());
        let log_trace = self.log_trace.clone();

        for browser in browser_instances {
            dispatch.visited += 1;
            let idle = match tokio::time::timeout(core::time::Duration::new(10, 0), browser.lock())
                .await
            {
                Ok(browser) => match browser.get_status(&WindowSelect::Visible) {
                    Ok(status) => {
                        let idle = status == BrowserWindowStatus::Idle;
                        if idle {
                            dispatch.idle += 1;
                        } else {
                            dispatch.busy += 1;
                        }
                        idle
                    }
                    Err(error) => {
                        dispatch.status_failed += 1;
                        crate::logging::emit_browser_error(&log_trace, "browser_status", &error);
                        false
                    }
                },
                Err(_) => {
                    dispatch.lock_timeouts += 1;
                    crate::logging::emit_operation_failed(&log_trace, "browser_lock_timeout");
                    false
                }
            };

            if idle {
                match self.get_request(&crawl_method, &mut dispatch).await {
                    None => {
                        dispatch.no_request += 1;
                    }
                    Some(request) => {
                        dispatch.selected += 1;
                        let browser_for_spawn = Arc::clone(&browser);
                        let task_log_trace = log_trace.clone();
                        crate::task_logging::spawn_task_with_dispatch(
                            &log_trace,
                            crate::task_logging::TaskKind::Download,
                            Some(dispatch.id),
                            async move {
                                let Ok(browser_locked) = tokio::time::timeout(
                                    core::time::Duration::new(10, 0),
                                    browser_for_spawn.lock(),
                                )
                                .await
                                else {
                                    crate::logging::emit_operation_failed(
                                        &task_log_trace,
                                        "browser_lock_timeout",
                                    );
                                    return;
                                };
                                let started = std::time::Instant::now();
                                match browser_locked
                                    .download_content(&WindowSelect::Visible, request)
                                    .await
                                {
                                    Ok(_) => crate::logging::emit_download_completed(
                                        &task_log_trace,
                                        started.elapsed(),
                                    ),
                                    Err(error) => crate::logging::emit_browser_error(
                                        &task_log_trace,
                                        "download",
                                        &error,
                                    ),
                                }
                            },
                        );
                        dispatch.submitted += 1;
                    }
                }
            }
        }
        dispatch.returned();
    }

    fn requeue_after_state_failure(
        &self,
        request: &Request,
        dispatch: &mut crate::dispatch_observation::DispatchObservation,
    ) {
        crate::logging::emit_operation_failed(&self.log_trace, "dispatch_state_read");
        dispatch.state_failed += 1;
        let serialized = match serde_json::to_string(request) {
            Ok(value) => value,
            Err(_) => {
                crate::logging::emit_operation_failed(&self.log_trace, "request_serialization");
                dispatch.requeue_failed += 1;
                return;
            }
        };
        match self
            .queue_store
            .queue_specific_push(&serialized, "crawler_request_queue")
        {
            Ok(()) => dispatch.requeue_returned += 1,
            Err(error) => {
                crate::logging::emit_store_error(
                    &self.log_trace,
                    "dispatch_requeue",
                    &error,
                    false,
                );
                dispatch.requeue_failed += 1;
            }
        }
    }

    async fn get_request(
        &self,
        crawl_method: &CrawlMethod,
        dispatch: &mut crate::dispatch_observation::DispatchObservation,
    ) -> Option<Request> {
        macro_rules! read_counter {
            ($key:expr, $group:literal) => {
                match self.state().counter($key, $group) {
                    Some(value) => value,
                    None => {
                        dispatch.state_failed += 1;
                        return None;
                    }
                }
            };
        }
        let mut request = Some(Request::new());

        while request.clone().is_some() {
            let removed = self
                .queue_store
                .queue_specific_remove("crawler_request_queue");
            let empty = matches!(
                &removed,
                Err(product_os_store::ProductOSStoreError::BackendError {
                    kind: product_os_store::StoreFailureKind::QueueEmpty,
                    ..
                })
            );
            let failed = removed.is_err();
            request = crate::logging::decode_queue_result(&self.log_trace, removed);
            if request.is_some() {
                dispatch.queue_decoded += 1;
            } else if empty {
                dispatch.queue_empty += 1;
            } else if failed {
                dispatch.queue_failed += 1;
            } else {
                dispatch.queue_invalid += 1;
            }

            if request.is_none() {
                let Some(mut queue_crawl_domains): Option<Vec<Request>> = self
                    .state()
                    .json_or_default("queue", "active_crawl_domains")
                else {
                    dispatch.state_failed += 1;
                    return None;
                };

                if let Some(domain) = queue_crawl_domains.first() {
                    // Leave the queued entry in place if activation fails.
                    // These writes and the request queue are separate stores.
                    if self.try_enqueue_queued_domain(domain, crawl_method) {
                        queue_crawl_domains.remove(0);
                        self.state().set_json(
                            "queue",
                            &queue_crawl_domains,
                            "active_crawl_domains",
                        );
                    }
                }
            }

            match request.clone() {
                None => return request,
                Some(req) => {
                    // Check if page has already been downloaded previously

                    let url_last_visit_tracker_group = "url_last_visit_tracker";

                    let mut okay_to_visit = false;
                    let visit_history = match self
                        .state()
                        .optional(req.url.to_string().as_str(), url_last_visit_tracker_group)
                    {
                        Ok(value) => value,
                        Err(_) => {
                            self.requeue_after_state_failure(&req, dispatch);
                            return None;
                        }
                    };
                    if let Some(timestamp) = visit_history {
                        let timestamp_value: i64 = match serde_json::from_str(timestamp.as_str()) {
                            Ok(value) => value,
                            Err(_) => {
                                crate::logging::emit_operation_failed(
                                    &self.log_trace,
                                    "visit_history_decode",
                                );
                                dispatch.state_failed += 1;
                                request = None;
                                continue;
                            }
                        };
                        if let Some(last_download) = DateTime::from_timestamp(timestamp_value, 0) {
                            let Some(time_since_last_visit) = Utc::now()
                                .timestamp()
                                .checked_sub(last_download.timestamp())
                            else {
                                crate::logging::emit_operation_failed(
                                    &self.log_trace,
                                    "visit_age_overflow",
                                );
                                dispatch.state_failed += 1;
                                request = None;
                                continue;
                            };
                            if time_since_last_visit >= i64::from(self.config.revisit_delay) {
                                okay_to_visit = true;
                            } else {
                            }
                        } else {
                            crate::logging::emit_operation_failed(
                                &self.log_trace,
                                "visit_timestamp_invalid",
                            );
                            dispatch.state_failed += 1;
                            request = None;
                            continue;
                        }
                    } else {
                        okay_to_visit = true;
                    }

                    if okay_to_visit {
                        let domain = req
                            .url
                            .domain()
                            .map_or_else(|| String::from("unknown"), String::from);

                        let throttling_config = &self.config.seeder.throttling;

                        let throttle_window = match self
                            .state()
                            .optional(domain.as_str(), "last_throttle_window_times")
                        {
                            Ok(value) => value,
                            Err(_) => {
                                self.requeue_after_state_failure(&req, dispatch);
                                return None;
                            }
                        };
                        if let Some(timestamp) = throttle_window {
                            let last_throttle_window_time =
                                match DateTime::parse_from_rfc3339(&timestamp) {
                                    Ok(value) => value,
                                    Err(_) => {
                                        crate::logging::emit_operation_failed(
                                            &self.log_trace,
                                            "throttle_timestamp_decode",
                                        );
                                        dispatch.state_failed += 1;
                                        return None;
                                    }
                                };
                            let elapsed_since_window =
                                Utc::now().signed_duration_since(last_throttle_window_time);
                            let (time_passed, clock_skew) =
                                normalize_throttle_elapsed(elapsed_since_window);
                            if clock_skew {
                                crate::logging::emit_throttle_operation_degraded(
                                    &self.log_trace,
                                    "throttle_clock_skew",
                                );
                                // A persisted future window can otherwise create a sleep far
                                // beyond the configured rate interval. Treat its age as zero.
                            }

                            let last_adjust_request =
                                read_counter!(domain.as_str(), "last_adjust_requests");
                            let wait_counter = read_counter!(domain.as_str(), "wait_counters");

                            let tight_adjuster =
                                if throttling_config.change_tight_range > wait_counter {
                                    wait_counter
                                } else {
                                    wait_counter - throttling_config.change_tight_range
                                };
                            let change_tight_counter =
                                read_counter!(domain.as_str(), "change_tight_counters");
                            if change_tight_counter > 0 && last_adjust_request < tight_adjuster {
                                matches!(
                                    self.state().group_specific_set(
                                        domain.as_str(),
                                        0.to_string().as_str(),
                                        "change_tight_counters"
                                    ),
                                    Ok(())
                                );
                            }

                            let loose_adjuster =
                                if throttling_config.change_loose_range > wait_counter {
                                    wait_counter
                                } else {
                                    wait_counter - throttling_config.change_loose_range
                                };
                            let change_loose_counter =
                                read_counter!(domain.as_str(), "change_loose_counters");
                            if change_loose_counter > 0 && last_adjust_request < loose_adjuster {
                                matches!(
                                    self.state().group_specific_set(
                                        domain.as_str(),
                                        0.to_string().as_str(),
                                        "change_loose_counters"
                                    ),
                                    Ok(())
                                );
                            }

                            let current_rate = read_counter!(domain.as_str(), "current_rates");
                            let current_frequency =
                                read_counter!(domain.as_str(), "current_frequencies");
                            let number_of_downloads_within_rate =
                                read_counter!(domain.as_str(), "number_of_downloads_within_rates");

                            let seeder_statistics_group = "seeder_statistics";
                            let mut statistics = match self
                                .state()
                                .optional(domain.as_str(), seeder_statistics_group)
                            {
                                Ok(Some(stats)) => match serde_json::from_str::<
                                    serde_json::Map<String, serde_json::Value>,
                                >(&stats)
                                {
                                    Ok(value) => value,
                                    Err(_) => {
                                        crate::logging::emit_operation_failed(
                                            &self.log_trace,
                                            "statistics_decode",
                                        );
                                        dispatch.state_failed += 1;
                                        return None;
                                    }
                                },
                                Ok(None) => serde_json::Map::new(),
                                Err(_) => {
                                    self.requeue_after_state_failure(&req, dispatch);
                                    return None;
                                }
                            };
                            statistics.insert(
                                "downloads_within_rate".to_string(),
                                serde_json::Value::Number(serde_json::Number::from(
                                    number_of_downloads_within_rate,
                                )),
                            );
                            statistics.insert(
                                "time_passed".to_string(),
                                serde_json::Value::Number(serde_json::Number::from(
                                    time_passed.num_seconds(),
                                )),
                            );
                            let serialized_statistics = match serde_json::to_string(&statistics) {
                                Ok(value) => value,
                                Err(_) => {
                                    crate::logging::emit_operation_failed(
                                        &self.log_trace,
                                        "statistics_encode",
                                    );
                                    dispatch.state_failed += 1;
                                    return None;
                                }
                            };
                            if matches!(
                                self.state().group_specific_set(
                                    domain.as_str(),
                                    &serialized_statistics,
                                    seeder_statistics_group
                                ),
                                Ok(())
                            ) {}

                            if time_passed.gt(&chrono::Duration::seconds(i64::from(current_rate))) {
                                let now = Utc::now();
                                matches!(
                                    self.state().group_specific_set(
                                        domain.as_str(),
                                        now.to_rfc3339().as_str(),
                                        "last_throttle_window_times"
                                    ),
                                    Ok(())
                                );
                                // time_passed = now.signed_duration_since(now); // zero
                                matches!(
                                    self.state().group_specific_set(
                                        domain.as_str(),
                                        0.to_string().as_str(),
                                        "number_of_downloads_within_rates"
                                    ),
                                    Ok(())
                                );
                                let Some(next_wait_counter) =
                                    increment_throttle_counter(wait_counter, &self.log_trace)
                                else {
                                    dispatch.state_failed += 1;
                                    return None;
                                };
                                matches!(
                                    self.state().group_specific_set(
                                        domain.as_str(),
                                        next_wait_counter.to_string().as_str(),
                                        "wait_counters"
                                    ),
                                    Ok(())
                                );

                                let Some(next_download_count) = increment_throttle_counter(
                                    number_of_downloads_within_rate,
                                    &self.log_trace,
                                ) else {
                                    dispatch.state_failed += 1;
                                    return None;
                                };
                                matches!(
                                    self.state().group_specific_set(
                                        domain.as_str(),
                                        next_download_count.to_string().as_str(),
                                        "number_of_downloads_within_rates"
                                    ),
                                    Ok(())
                                );
                                return Some(req);
                            } else if throttling_config.enable
                                && number_of_downloads_within_rate >= current_frequency
                            {
                                let Some(wait_time) = throttle_wait_duration(
                                    current_rate,
                                    time_passed,
                                    &self.log_trace,
                                ) else {
                                    dispatch.state_failed += 1;
                                    return None;
                                };
                                if self
                                    .adjust_throttle(&domain, &ThrottleDirection::Loosen)
                                    .is_none()
                                {
                                    dispatch.state_failed += 1;
                                }

                                tokio::time::sleep(wait_time).await;

                                if self.enqueue(&req).is_ok() {
                                    dispatch.requeue_returned += 1;
                                } else {
                                    dispatch.requeue_failed += 1;
                                }
                            } else {
                                return Some(req);
                            }
                        } else {
                            matches!(
                                self.state().group_specific_set(
                                    domain.as_str(),
                                    throttling_config.default_frequency.to_string().as_str(),
                                    "current_frequencies"
                                ),
                                Ok(())
                            );
                            matches!(
                                self.state().group_specific_set(
                                    domain.as_str(),
                                    Duration::new(u64::from(throttling_config.default_rate), 0)
                                        .as_secs()
                                        .to_string()
                                        .as_str(),
                                    "current_rates"
                                ),
                                Ok(())
                            );
                            matches!(
                                self.state().group_specific_set(
                                    domain.as_str(),
                                    throttling_config.default_wait.to_string().as_str(),
                                    "current_waits"
                                ),
                                Ok(())
                            );

                            matches!(
                                self.state().group_specific_set(
                                    domain.as_str(),
                                    0.to_string().as_str(),
                                    "number_of_downloads_within_rates"
                                ),
                                Ok(())
                            );
                            matches!(
                                self.state().group_specific_set(
                                    domain.as_str(),
                                    Utc::now().to_rfc3339().as_str(),
                                    "last_throttle_window_times"
                                ),
                                Ok(())
                            );
                            matches!(
                                self.state().group_specific_set(
                                    domain.as_str(),
                                    0.to_string().as_str(),
                                    "wait_counters"
                                ),
                                Ok(())
                            );

                            matches!(
                                self.state().group_specific_set(
                                    domain.as_str(),
                                    0.to_string().as_str(),
                                    "change_tight_counters"
                                ),
                                Ok(())
                            );
                            matches!(
                                self.state().group_specific_set(
                                    domain.as_str(),
                                    0.to_string().as_str(),
                                    "change_loose_counters"
                                ),
                                Ok(())
                            );
                            matches!(
                                self.state().group_specific_set(
                                    domain.as_str(),
                                    0.to_string().as_str(),
                                    "last_adjust_requests"
                                ),
                                Ok(())
                            );

                            return Some(req);
                        }
                    } else {
                        dispatch.revisit_skipped += 1;
                    }

                    // self.number_of_downloads_within_rates.insert(domain.as_str(), self.number_of_downloads_within_rates.get(domain.as_str()).unwrap() + 1);
                    // return Some(req)
                }
            }
        }

        None
    }

    fn adjust_throttle(&self, domain: &str, direction: &ThrottleDirection) -> Option<()> {
        let throttling_config = &self.config.seeder.throttling;
        if throttling_config.multiplier == 0 {
            crate::logging::emit_throttle_operation_failed(
                &self.log_trace,
                "throttle_config_invalid",
            );
            return None;
        }

        let last_adjust_request = self.state().counter(domain, "last_adjust_requests")?;
        let wait_counter = self.state().counter(domain, "wait_counters")?;

        let current_wait = self.state().counter(domain, "current_waits")?;

        match *direction {
            ThrottleDirection::Tighten => {
                let tight_adjuster = if throttling_config.change_tight_range > wait_counter {
                    wait_counter
                } else {
                    wait_counter - throttling_config.change_tight_range
                };
                if last_adjust_request >= tight_adjuster {
                    let change_tight_counter =
                        self.state().counter(domain, "change_tight_counters")?;
                    let next_change_tight_counter =
                        increment_throttle_counter(change_tight_counter, &self.log_trace)?;
                    matches!(
                        self.state().group_specific_set(
                            domain,
                            next_change_tight_counter.to_string().as_str(),
                            "change_tight_counters"
                        ),
                        Ok(())
                    );
                    if matches!(
                        self.state().group_specific_set(
                            domain,
                            tight_adjuster.to_string().as_str(),
                            "last_adjust_requests"
                        ),
                        Ok(())
                    ) {}
                } else if matches!(
                    self.state().group_specific_set(
                        domain,
                        1.to_string().as_str(),
                        "change_tight_counters"
                    ),
                    Ok(())
                ) {
                }

                let next_wait = multiply_throttle_value(
                    current_wait,
                    throttling_config.multiplier,
                    &self.log_trace,
                )?;
                if next_wait <= throttling_config.wait_limit {
                    matches!(
                        self.state().group_specific_set(
                            domain,
                            next_wait.to_string().as_str(),
                            "current_waits"
                        ),
                        Ok(())
                    );
                }

                let change_tight_counter = self.state().counter(domain, "change_tight_counters")?;

                if change_tight_counter >= throttling_config.change_tight_threshold {
                    let current_frequency = self.state().counter(domain, "current_frequencies")?;
                    let current_rate = self.state().counter(domain, "current_rates")?;

                    if current_frequency > 1 {
                        let new_frequency = (f64::from(current_frequency)
                            / f64::from(throttling_config.multiplier))
                        .ceil();
                        if matches!(
                            self.state().group_specific_set(
                                domain,
                                new_frequency.to_string().as_str(),
                                "current_frequencies"
                            ),
                            Ok(())
                        ) {}
                    } else if current_rate < throttling_config.rate_limit {
                        let next_rate = increment_throttle_counter(current_rate, &self.log_trace)?;
                        if matches!(
                            self.state().group_specific_set(
                                domain,
                                next_rate.to_string().as_str(),
                                "current_rates"
                            ),
                            Ok(())
                        ) {}
                    }

                    matches!(
                        self.state().group_specific_set(
                            domain,
                            0.to_string().as_str(),
                            "change_tight_counters"
                        ),
                        Ok(())
                    );
                    matches!(
                        self.state().group_specific_set(
                            domain,
                            0.to_string().as_str(),
                            "change_loose_counters"
                        ),
                        Ok(())
                    );
                    if matches!(
                        self.state().group_specific_set(
                            domain,
                            0.to_string().as_str(),
                            "wait_counters"
                        ),
                        Ok(())
                    ) {}
                }
            }
            ThrottleDirection::Loosen => {
                let loose_adjuster = if throttling_config.change_loose_range > wait_counter {
                    wait_counter
                } else {
                    wait_counter - throttling_config.change_loose_range
                };
                if wait_counter > current_wait && last_adjust_request >= loose_adjuster {
                    let change_loose_counter =
                        self.state().counter(domain, "change_loose_counters")?;
                    let next_change_loose_counter =
                        increment_throttle_counter(change_loose_counter, &self.log_trace)?;
                    matches!(
                        self.state().group_specific_set(
                            domain,
                            next_change_loose_counter.to_string().as_str(),
                            "change_loose_counters"
                        ),
                        Ok(())
                    );
                    if matches!(
                        self.state().group_specific_set(
                            domain,
                            loose_adjuster.to_string().as_str(),
                            "last_adjust_requests"
                        ),
                        Ok(())
                    ) {}
                } else if matches!(
                    self.state().group_specific_set(
                        domain,
                        1.to_string().as_str(),
                        "change_loose_counters"
                    ),
                    Ok(())
                ) {
                }

                if wait_counter <= current_wait {
                    if wait_counter <= throttling_config.change_loose_range
                        && current_wait < throttling_config.wait_limit
                    {
                        let next_wait = increment_throttle_counter(current_wait, &self.log_trace)?;
                        if matches!(
                            self.state().group_specific_set(
                                domain,
                                next_wait.to_string().as_str(),
                                "current_waits"
                            ),
                            Ok(())
                        ) {}
                    }
                } else {
                    let new_wait =
                        (f64::from(current_wait) / f64::from(throttling_config.multiplier)).ceil();
                    if new_wait >= 1.0 {
                        matches!(
                            self.state().group_specific_set(
                                domain,
                                new_wait.to_string().as_str(),
                                "current_waits"
                            ),
                            Ok(())
                        );
                    }

                    let change_loose_counter =
                        self.state().counter(domain, "change_loose_counters")?;

                    if change_loose_counter >= throttling_config.change_loose_threshold {
                        let current_frequency =
                            self.state().counter(domain, "current_frequencies")?;
                        let current_rate = self.state().counter(domain, "current_rates")?;

                        if current_rate > 1 {
                            let new_rate = (f64::from(current_rate)
                                / f64::from(throttling_config.multiplier))
                            .ceil();
                            if matches!(
                                self.state().group_specific_set(
                                    domain,
                                    new_rate.to_string().as_str(),
                                    "current_rates"
                                ),
                                Ok(())
                            ) {}
                        } else if current_frequency < throttling_config.frequency_limit {
                            let next_frequency =
                                increment_throttle_counter(current_frequency, &self.log_trace)?;
                            if matches!(
                                self.state().group_specific_set(
                                    domain,
                                    next_frequency.to_string().as_str(),
                                    "current_frequencies"
                                ),
                                Ok(())
                            ) {}
                        }
                    }

                    matches!(
                        self.state().group_specific_set(
                            domain,
                            0.to_string().as_str(),
                            "change_tight_counters"
                        ),
                        Ok(())
                    );
                    matches!(
                        self.state().group_specific_set(
                            domain,
                            0.to_string().as_str(),
                            "change_loose_counters"
                        ),
                        Ok(())
                    );
                    if matches!(
                        self.state().group_specific_set(
                            domain,
                            0.to_string().as_str(),
                            "wait_counters"
                        ),
                        Ok(())
                    ) {}
                }
            }
        }

        if matches!(
            self.state().group_specific_set(
                domain,
                wait_counter.to_string().as_str(),
                "last_adjust_requests"
            ),
            Ok(())
        ) {}
        Some(())
    }
}

#[cfg(test)]
mod diagnostic_state_tests {
    use super::*;

    #[test]
    fn diagnostic_revisit_skip_does_not_register_an_active_domain() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let mut state = crate::state::tests::memory_store();
        state.connect().unwrap();
        let url = url::Url::parse("https://private.example/PRIVATE_recent").unwrap();
        state
            .group_specific_set(
                url.as_str(),
                &Utc::now().timestamp().to_string(),
                "url_last_visit_tracker",
            )
            .unwrap();
        let mut config = product_os_store::QueueStore::default();
        config.kind = product_os_store::QueueKind::Memory;
        let mut queue = ProductOSQueueStore::try_new(&config).unwrap();
        queue.connect().unwrap();
        let mut crawler_config = crate::config::Crawler::default();
        crawler_config.max_concurrent_crawls = 1;
        crawler_config.revisit_delay = 60;
        let seeder = Seeder {
            instances: HashMap::new(),
            config: crawler_config,
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            log_trace: LogTrace::from_arc(capture.clone()),
        };
        let mut request = Request::new();
        request.url = url.clone();
        seeder.seed(&url, &CrawlMethod::FocusCrawl, request.method.clone(), None);
        assert!(seeder.try_enqueue_queued_domain(&request, &CrawlMethod::FocusCrawl));
        assert!(seeder
            .key_value_store
            .group_specific_get("focus", "active_crawl_domains")
            .is_err());
        assert!(seeder
            .key_value_store
            .group_specific_get("private.example", "current_rates")
            .is_err());
        assert!(seeder
            .queue_store
            .queue_specific_remove("crawler_request_queue")
            .is_err());
        let records = capture.0.lock().unwrap();
        assert_eq!(
            records
                .iter()
                .filter(|(code, _)| code.ends_with("seed.skipped"))
                .count(),
            2
        );
        assert!(!records
            .iter()
            .any(|(_, fields)| fields.contains(&("operation".into(), "state_write".into()))));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[test]
    fn diagnostic_registered_enqueue_failure_reports_partial_effects() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let mut state = crate::state::tests::memory_store();
        state.connect().unwrap();
        let mut config = product_os_store::QueueStore::default();
        config.kind = product_os_store::QueueKind::Memory;
        // Leave the queue disconnected after a successful state registration.
        let mut crawler_config = crate::config::Crawler::default();
        crawler_config.max_concurrent_crawls = 1;
        let seeder = Seeder {
            instances: HashMap::new(),
            config: crawler_config,
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(ProductOSQueueStore::try_new(&config).unwrap()),
            log_trace: LogTrace::from_arc(capture.clone()),
        };
        let url = url::Url::parse("https://private.example/PRIVATE_request").unwrap();
        seeder.seed(&url, &CrawlMethod::FocusCrawl, Request::new().method, None);
        assert!(seeder
            .key_value_store
            .group_specific_get("focus", "active_crawl_domains")
            .is_ok());
        let records = capture.0.lock().unwrap();
        assert!(records
            .iter()
            .any(|(code, fields)| code.ends_with("operation.failed")
                && fields.contains(&("reason".into(), "enqueue_unconfirmed".into()))));
        assert!(!records
            .iter()
            .any(|(code, _)| code.ends_with("seed.accepted")));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[test]
    fn diagnostic_throttle_initialization_stops_on_failed_write() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let mut config = product_os_store::QueueStore::default();
        config.kind = product_os_store::QueueKind::Memory;
        let seeder = Seeder {
            instances: HashMap::new(),
            config: crate::config::Crawler::default(),
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(crate::state::tests::memory_store()),
            queue_store: Arc::new(ProductOSQueueStore::try_new(&config).unwrap()),
            log_trace: trace,
        };
        assert!(!seeder.initialize_throttle_state("PRIVATE_domain"));
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert!(records[0]
            .1
            .contains(&("reason".into(), "state_write_failed".into())));
        assert!(records[1]
            .1
            .contains(&("operation".into(), "throttle_initialization".into())));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[test]
    fn diagnostic_failed_requeue_reports_unconfirmed_recovery() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let mut config = product_os_store::QueueStore::default();
        config.kind = product_os_store::QueueKind::Memory;
        let queue = ProductOSQueueStore::try_new(&config).unwrap();
        let seeder = Seeder {
            instances: HashMap::new(),
            config: crate::config::Crawler::default(),
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(crate::state::tests::memory_store()),
            queue_store: Arc::new(queue),
            log_trace: trace.clone(),
        };
        let mut request = Request::new();
        request.url = url::Url::parse("https://private.example/PRIVATE_request").unwrap();
        let mut dispatch = crate::dispatch_observation::DispatchObservation::new(trace, 1);
        seeder.requeue_after_state_failure(&request, &mut dispatch);
        assert_eq!(dispatch.state_failed, 1);
        assert_eq!(dispatch.requeue_failed, 1);
        assert_eq!(dispatch.requeue_returned, 0);
        dispatch.returned();
        let records = capture.0.lock().unwrap();
        assert!(records
            .iter()
            .any(|(code, fields)| code.ends_with("operation.failed")
                && fields.contains(&("operation".into(), "dispatch_requeue".into()))
                && fields.contains(&("reason".into(), "store_not_connected".into()))));
        assert!(records
            .iter()
            .any(|(code, fields)| code.ends_with("dispatch.degraded")
                && fields.contains(&("requeue_failed_count".into(), "1".into()))));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[test]
    fn diagnostic_enqueue_requires_readable_visit_history() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let state = crate::state::tests::memory_store();
        let mut config = product_os_store::QueueStore::default();
        config.kind = product_os_store::QueueKind::Memory;
        let mut queue = ProductOSQueueStore::try_new(&config).unwrap();
        queue.connect().unwrap();
        let seeder = Seeder {
            instances: HashMap::new(),
            config: crate::config::Crawler::default(),
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            log_trace: trace,
        };
        let mut request = Request::new();
        request.url = url::Url::parse("https://private.example/PRIVATE_seed").unwrap();
        assert!(seeder.enqueue(&request).is_err());
        assert!(matches!(
            seeder
                .queue_store
                .queue_specific_remove("crawler_request_queue"),
            Err(product_os_store::ProductOSStoreError::BackendError {
                kind: product_os_store::StoreFailureKind::QueueEmpty
                    | product_os_store::StoreFailureKind::TableMissing,
                ..
            })
        ));
        let records = capture.0.lock().unwrap();
        assert!(records
            .iter()
            .any(|(code, fields)| code.ends_with("operation.failed")
                && fields.contains(&("operation".into(), "seed_state_read".into()))));
        assert!(!records
            .iter()
            .any(|(code, _)| code.ends_with("seed.accepted")));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[tokio::test]
    async fn diagnostic_dispatch_stops_after_state_read_failure() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        // A disconnected store produces a real backend error.
        let state = crate::state::tests::memory_store();
        let mut config = product_os_store::QueueStore::default();
        config.kind = product_os_store::QueueKind::Memory;
        let mut queue = ProductOSQueueStore::try_new(&config).unwrap();
        queue.connect().unwrap();
        for path in ["PRIVATE_first", "PRIVATE_second"] {
            let mut request = Request::new();
            request.url = url::Url::parse(&format!("https://private.example/{path}")).unwrap();
            queue
                .queue_specific_push(
                    &serde_json::to_string(&request).unwrap(),
                    "crawler_request_queue",
                )
                .unwrap();
        }
        let seeder = Seeder {
            instances: HashMap::new(),
            config: crate::config::Crawler::default(),
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            log_trace: trace.clone(),
        };
        let mut dispatch = crate::dispatch_observation::DispatchObservation::new(trace, 1);
        assert!(seeder
            .get_request(&CrawlMethod::FocusCrawl, &mut dispatch)
            .await
            .is_none());
        assert_eq!(dispatch.state_failed, 1);
        assert_eq!(dispatch.queue_decoded, 1);
        assert_eq!(dispatch.requeue_returned, 1);
        assert_eq!(dispatch.requeue_failed, 0);
        let remaining = seeder
            .queue_store
            .queue_specific_remove("crawler_request_queue")
            .unwrap();
        assert!(remaining.contains("PRIVATE_second"));
        let retried = seeder
            .queue_store
            .queue_specific_remove("crawler_request_queue")
            .unwrap();
        assert!(retried.contains("PRIVATE_first"));
        dispatch.returned();
        let records = capture.0.lock().unwrap();
        assert!(records
            .iter()
            .any(|(_, fields)| fields.contains(&("reason".into(), "state_read_failed".into()))));
        assert!(records
            .iter()
            .any(|(code, fields)| code.ends_with("operation.failed")
                && fields.contains(&("operation".into(), "dispatch_state_read".into()))));
        assert!(records
            .iter()
            .any(|(code, _)| code.ends_with("dispatch.degraded")));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
        assert!(!format!("{records:?}").contains("private.example"));
    }

    #[tokio::test]
    async fn diagnostic_dispatch_observes_queue_results_and_interruption() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let mut state = crate::state::tests::memory_store();
        state.connect().unwrap();
        let mut config = product_os_store::QueueStore::default();
        config.kind = product_os_store::QueueKind::Memory;
        let mut queue = ProductOSQueueStore::try_new(&config).unwrap();
        queue.connect().unwrap();
        let seeder = Seeder {
            instances: HashMap::new(),
            config: crate::config::Crawler::default(),
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            log_trace: trace.clone(),
        };
        // An actual empty pass does not establish whole-crawl completion.
        seeder.download().await;
        let mut dispatch = crate::dispatch_observation::DispatchObservation::new(trace.clone(), 1);
        seeder
            .queue_store
            .queue_specific_push("PRIVATE_invalid", "crawler_request_queue")
            .unwrap();
        assert!(seeder
            .get_request(&CrawlMethod::FocusCrawl, &mut dispatch)
            .await
            .is_none());
        assert!(seeder
            .get_request(&CrawlMethod::FocusCrawl, &mut dispatch)
            .await
            .is_none());
        let mut request = Request::new();
        request.url = url::Url::parse("https://private.example/PRIVATE_request").unwrap();
        seeder
            .queue_store
            .queue_specific_push(
                &serde_json::to_string(&request).unwrap(),
                "crawler_request_queue",
            )
            .unwrap();
        assert!(seeder
            .get_request(&CrawlMethod::FocusCrawl, &mut dispatch)
            .await
            .is_some());
        dispatch.returned();
        drop(dispatch);
        let mut interrupted = crate::dispatch_observation::DispatchObservation::new(trace, 3);
        interrupted.visited = 1;
        interrupted.queue_decoded = 1;
        drop(interrupted);
        let records = capture.0.lock().unwrap();
        let summaries: Vec<_> = records
            .iter()
            .filter(|(code, _)| code.contains(".dispatch."))
            .collect();
        assert_eq!(summaries.len(), 3);
        assert_eq!(summaries[0].0, "product_os.crawler.dispatch.returned");
        assert_eq!(summaries[1].0, "product_os.crawler.dispatch.degraded");
        for (key, value) in [
            ("queue_invalid_count", "1"),
            ("queue_empty_count", "1"),
            ("queue_decoded_count", "1"),
        ] {
            assert!(summaries[1].1.contains(&(key.into(), value.into())));
        }
        assert_eq!(summaries[2].0, "product_os.crawler.dispatch.interrupted");
        assert!(summaries[2]
            .1
            .contains(&("visited_count".into(), "1".into())));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[test]
    fn diagnostic_seed_stops_when_state_cannot_be_read() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        // Leave state disconnected to exercise the real backend error path.
        let state = crate::state::tests::memory_store();
        let mut queue_config = product_os_store::QueueStore::default();
        queue_config.kind = product_os_store::QueueKind::Memory;
        let queue = ProductOSQueueStore::try_new(&queue_config).unwrap();
        let seeder = Seeder {
            instances: HashMap::new(),
            config: crate::config::Crawler::default(),
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            log_trace: trace,
        };
        let mut request = Request::new();
        request.url = url::Url::parse("https://private.example/PRIVATE_path").unwrap();
        seeder.enqueue_queued_domain(&request, &CrawlMethod::FocusCrawl);
        assert!(matches!(
            seeder
                .queue_store
                .queue_specific_remove("crawler_request_queue"),
            Err(product_os_store::ProductOSStoreError::BackendError {
                kind: product_os_store::StoreFailureKind::NotConnected,
                ..
            })
        ));
        let records = capture.0.lock().unwrap();
        assert!(records
            .iter()
            .any(|(code, fields)| code.ends_with("state.degraded")
                && fields.contains(&("reason".into(), "state_read_failed".into()))));
        assert!(!records
            .iter()
            .any(|(_, fields)| fields.contains(&("operation".into(), "state_write".into()))));
        assert!(!records
            .iter()
            .any(|(code, _)| code == "product_os.crawler.seed.accepted"));
        let (code, fields) = records.last().unwrap();
        assert_eq!(code, "product_os.crawler.state.degraded");
        assert!(fields.contains(&("cause_reason".into(), "store_not_connected".into())));
    }

    #[test]
    fn diagnostic_corrupt_active_state_is_preserved() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let mut state = crate::state::tests::memory_store();
        state.connect().unwrap();
        state
            .group_specific_set("deep", "PRIVATE_invalid_json", "active_crawl_domains")
            .unwrap();
        let mut queue_config = product_os_store::QueueStore::default();
        queue_config.kind = product_os_store::QueueKind::Memory;
        let mut queue = ProductOSQueueStore::try_new(&queue_config).unwrap();
        queue.connect().unwrap();
        let seeder = Seeder {
            instances: HashMap::new(),
            config: crate::config::Crawler::default(),
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            log_trace: LogTrace::from_arc(capture.clone()),
        };
        let url = url::Url::parse("https://private.example/PRIVATE_path").unwrap();
        let mut request = Request::new();
        request.url = url.clone();
        seeder.enqueue_queued_domain(&request, &CrawlMethod::DeepCrawl);
        seeder.seed(&url, &CrawlMethod::DeepCrawl, request.method.clone(), None);
        assert_eq!(
            seeder
                .key_value_store
                .group_specific_get("deep", "active_crawl_domains")
                .unwrap(),
            "PRIVATE_invalid_json"
        );
        assert!(seeder
            .queue_store
            .queue_specific_remove("crawler_request_queue")
            .is_err());
        let records = capture.0.lock().unwrap();
        let failures: Vec<_> = records
            .iter()
            .filter(|(_, fields)| fields.contains(&("operation".into(), "state_decode".into())))
            .collect();
        assert_eq!(failures.len(), 2);
        assert!(failures.iter().all(|(code, fields)| {
            code.ends_with("state.degraded")
                && fields.contains(&("stage".into(), "active_crawl_domains".into()))
                && fields.contains(&("reason".into(), "json_syntax".into()))
        }));
    }

    #[test]
    fn diagnostic_seed_admission_distinguishes_deferred_duplicate_and_ignored() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let mut state = crate::state::tests::memory_store();
        state.connect().unwrap();
        let mut queue_config = product_os_store::QueueStore::default();
        queue_config.kind = product_os_store::QueueKind::Memory;
        let mut queue = ProductOSQueueStore::try_new(&queue_config).unwrap();
        queue.connect().unwrap();
        let mut config = crate::config::Crawler::default();
        config.max_concurrent_crawls = 1;
        let seeder = Seeder {
            instances: HashMap::new(),
            config,
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            log_trace: LogTrace::from_arc(capture.clone()),
        };
        let method = Request::new().method;
        let first = url::Url::parse("https://first.example/PRIVATE_first").unwrap();
        let second = url::Url::parse("https://second.example/PRIVATE_second").unwrap();
        let third = url::Url::parse("https://third.example/PRIVATE_third").unwrap();
        seeder.seed(&first, &CrawlMethod::DeepCrawl, method.clone(), None);
        seeder.seed(&second, &CrawlMethod::BroadDeepCrawl, method.clone(), None);
        seeder.seed(&second, &CrawlMethod::FocusCrawl, method.clone(), None);
        seeder.seed(&third, &CrawlMethod::Ignore, method, None);
        let records = capture.0.lock().unwrap();
        for (code, reason) in [
            ("product_os.crawler.seed.deferred", "concurrency_limit"),
            ("product_os.crawler.seed.duplicate", "domain_present"),
            ("product_os.crawler.seed.ignored", "crawl_ignored"),
        ] {
            assert_eq!(
                records
                    .iter()
                    .filter(|(c, fields)| {
                        c == code && fields.contains(&("reason".into(), reason.into()))
                    })
                    .count(),
                1
            );
        }
        assert_eq!(
            records
                .iter()
                .filter(|(code, _)| code == "product_os.crawler.seed.accepted")
                .count(),
            1
        );
    }

    #[test]
    fn concurrent_seed_admission_preserves_active_domain_updates() {
        let mut state = crate::state::tests::memory_store();
        state.connect().unwrap();
        let mut queue_config = product_os_store::QueueStore::default();
        queue_config.kind = product_os_store::QueueKind::Sink;
        let mut queue = ProductOSQueueStore::try_new(&queue_config).unwrap();
        queue.connect().unwrap();
        let mut config = crate::config::Crawler::default();
        config.max_concurrent_crawls = 24;
        let seeder = Arc::new(Seeder {
            instances: HashMap::new(),
            config,
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            log_trace: LogTrace::noop(),
        });

        let threads: Vec<_> = (0..24)
            .map(|index| {
                let seeder = seeder.clone();
                std::thread::spawn(move || {
                    let url =
                        url::Url::parse(&format!("https://domain-{index}.example/path")).unwrap();
                    seeder.seed(&url, &CrawlMethod::DeepCrawl, Request::new().method, None);
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }

        let stored = seeder
            .key_value_store
            .group_specific_get("deep", "active_crawl_domains")
            .unwrap();
        let active: HashMap<String, ActiveCrawl> = serde_json::from_str(&stored).unwrap();
        assert_eq!(active.len(), 24);
        assert!(active.contains_key("domain-0.example"));
        assert!(active.contains_key("domain-23.example"));
    }

    #[test]
    fn seed_duplicate_lookup_uses_the_same_domain_key_as_active_state() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let mut state = crate::state::tests::memory_store();
        state.connect().unwrap();
        let mut queue_config = product_os_store::QueueStore::default();
        queue_config.kind = product_os_store::QueueKind::Sink;
        let mut queue = ProductOSQueueStore::try_new(&queue_config).unwrap();
        queue.connect().unwrap();
        let mut config = crate::config::Crawler::default();
        config.max_concurrent_crawls = 2;
        let seeder = Seeder {
            instances: HashMap::new(),
            config,
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            log_trace: LogTrace::from_arc(capture.clone()),
        };
        let method = Request::new().method;
        seeder.seed(
            &url::Url::parse("https://EXAMPLE.com:443/PRIVATE_first").unwrap(),
            &CrawlMethod::DeepCrawl,
            method.clone(),
            None,
        );
        seeder.seed(
            &url::Url::parse("https://example.com/PRIVATE_second").unwrap(),
            &CrawlMethod::FocusCrawl,
            method,
            None,
        );

        let stored = seeder
            .key_value_store
            .group_specific_get("deep", "active_crawl_domains")
            .unwrap();
        let active: HashMap<String, ActiveCrawl> = serde_json::from_str(&stored).unwrap();
        assert_eq!(active.len(), 1);
        assert!(active.contains_key("example.com"));
        assert!(capture.0.lock().unwrap().iter().any(|(code, fields)| {
            code == "product_os.crawler.seed.duplicate"
                && fields.contains(&("reason".into(), "domain_present".into()))
        }));
    }

    #[tokio::test]
    async fn diagnostic_failed_activation_keeps_queued_domain() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let mut state = crate::state::tests::memory_store();
        state.connect().unwrap();
        let mut request = Request::new();
        request.url = url::Url::parse("https://private.example/PRIVATE_queued").unwrap();
        let queued = serde_json::to_string(&vec![request]).unwrap();
        state
            .group_specific_set("queue", &queued, "active_crawl_domains")
            .unwrap();
        state
            .group_specific_set("deep", "PRIVATE_invalid_json", "active_crawl_domains")
            .unwrap();
        let mut queue_config = product_os_store::QueueStore::default();
        queue_config.kind = product_os_store::QueueKind::Memory;
        let mut queue = ProductOSQueueStore::try_new(&queue_config).unwrap();
        queue.connect().unwrap();
        let trace = LogTrace::from_arc(capture.clone());
        let seeder = Seeder {
            instances: HashMap::new(),
            config: crate::config::Crawler::default(),
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            log_trace: trace.clone(),
        };
        let mut dispatch = crate::dispatch_observation::DispatchObservation::new(trace, 1);
        assert!(seeder
            .get_request(&CrawlMethod::DeepCrawl, &mut dispatch)
            .await
            .is_none());
        assert_eq!(
            seeder
                .key_value_store
                .group_specific_get("queue", "active_crawl_domains")
                .unwrap(),
            queued
        );
        assert!(capture.0.lock().unwrap().iter().any(|(code, fields)| {
            code.ends_with("state.degraded")
                && fields.contains(&("operation".into(), "state_decode".into()))
        }));
    }

    #[tokio::test]
    async fn diagnostic_invalid_throttle_counter_degrades_dispatch() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let mut state = crate::state::tests::memory_store();
        state.connect().unwrap();
        state
            .group_specific_set(
                "private.example",
                &Utc::now().to_rfc3339(),
                "last_throttle_window_times",
            )
            .unwrap();
        state
            .group_specific_set(
                "private.example",
                "PRIVATE_bad_counter",
                "last_adjust_requests",
            )
            .unwrap();
        let mut queue_config = product_os_store::QueueStore::default();
        queue_config.kind = product_os_store::QueueKind::Memory;
        let mut queue = ProductOSQueueStore::try_new(&queue_config).unwrap();
        queue.connect().unwrap();
        let mut request = Request::new();
        request.url = url::Url::parse("https://private.example/PRIVATE_request").unwrap();
        queue
            .queue_specific_push(
                &serde_json::to_string(&request).unwrap(),
                "crawler_request_queue",
            )
            .unwrap();
        let trace = LogTrace::from_arc(capture.clone());
        let seeder = Seeder {
            instances: HashMap::new(),
            config: crate::config::Crawler::default(),
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            log_trace: trace.clone(),
        };
        let mut dispatch = crate::dispatch_observation::DispatchObservation::new(trace, 1);
        assert!(seeder
            .get_request(&CrawlMethod::FocusCrawl, &mut dispatch)
            .await
            .is_none());
        assert_eq!(dispatch.state_failed, 1);
        dispatch.returned();
        let records = capture.0.lock().unwrap();
        assert!(records.iter().any(|(code, fields)| {
            code.ends_with("state.degraded")
                && fields.contains(&("stage".into(), "last_adjust_requests".into()))
                && fields.contains(&("reason".into(), "integer_invalid".into()))
        }));
        assert!(records.iter().any(|(code, fields)| {
            code.ends_with("dispatch.degraded")
                && fields.contains(&("state_failed_count".into(), "1".into()))
        }));
    }

    #[tokio::test]
    async fn diagnostic_invalid_statistics_are_preserved_without_dispatch() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let mut state = crate::state::tests::memory_store();
        state.connect().unwrap();
        state
            .group_specific_set(
                "private.example",
                &Utc::now().to_rfc3339(),
                "last_throttle_window_times",
            )
            .unwrap();
        state
            .group_specific_set(
                "private.example",
                "PRIVATE_invalid_statistics",
                "seeder_statistics",
            )
            .unwrap();
        for (group, value) in [
            ("last_adjust_requests", "0"),
            ("wait_counters", "0"),
            ("change_tight_counters", "0"),
            ("change_loose_counters", "0"),
            ("current_rates", "10"),
            ("current_frequencies", "1"),
            ("number_of_downloads_within_rates", "0"),
        ] {
            state
                .group_specific_set("private.example", value, group)
                .unwrap();
        }
        let mut queue_config = product_os_store::QueueStore::default();
        queue_config.kind = product_os_store::QueueKind::Memory;
        let mut queue = ProductOSQueueStore::try_new(&queue_config).unwrap();
        queue.connect().unwrap();
        let mut request = Request::new();
        request.url = url::Url::parse("https://private.example/PRIVATE_request").unwrap();
        queue
            .queue_specific_push(
                &serde_json::to_string(&request).unwrap(),
                "crawler_request_queue",
            )
            .unwrap();
        let trace = LogTrace::from_arc(capture.clone());
        let seeder = Seeder {
            instances: HashMap::new(),
            config: crate::config::Crawler::default(),
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            log_trace: trace.clone(),
        };
        let mut dispatch = crate::dispatch_observation::DispatchObservation::new(trace, 1);

        assert!(seeder
            .get_request(&CrawlMethod::FocusCrawl, &mut dispatch)
            .await
            .is_none());
        assert_eq!(dispatch.state_failed, 1);
        assert_eq!(
            seeder
                .key_value_store
                .group_specific_get("private.example", "seeder_statistics")
                .unwrap(),
            "PRIVATE_invalid_statistics"
        );
        assert!(capture.0.lock().unwrap().iter().any(|(code, fields)| {
            code == "product_os.crawler.operation.failed"
                && fields.contains(&("reason".into(), "statistics_invalid".into()))
        }));
    }
    #[test]
    fn diagnostic_sink_acceptance_does_not_claim_persistence() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let mut state = crate::state::tests::memory_store();
        state.connect().unwrap();
        let mut queue_config = product_os_store::QueueStore::default();
        queue_config.kind = product_os_store::QueueKind::Sink;
        let mut queue = ProductOSQueueStore::try_new(&queue_config).unwrap();
        queue.connect().unwrap();
        let seeder = Seeder {
            instances: HashMap::new(),
            config: crate::config::Crawler::default(),
            browser_config: product_os_browser::Browser::default(),
            key_value_store: Arc::new(state),
            queue_store: Arc::new(queue),
            log_trace: LogTrace::from_arc(capture.clone()),
        };
        let mut request = Request::new();
        request.url = url::Url::parse("https://private.example/PRIVATE_sink").unwrap();
        assert!(seeder.enqueue(&request).is_ok());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert!(records[0]
            .1
            .contains(&("reason".into(), "state_absent".into())));
        assert_eq!(records[1].0, "product_os.crawler.seed.accepted");
        assert!(records[1]
            .1
            .contains(&("reason".into(), "queue_returned".into())));
        assert!(records[1]
            .1
            .contains(&("outcome".into(), "accepted".into())));
        assert!(
            records[1]
                .1
                .iter()
                .any(|(key, value)| key == "explanation"
                    && value.contains("sink backend may discard"))
        );
    }

    #[test]
    fn diagnostic_throttle_arithmetic_is_checked_and_rate_limited() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let trace = LogTrace::from_arc(capture.clone());

        assert_eq!(increment_throttle_counter(41, &trace), Some(42));
        assert_eq!(increment_throttle_counter(u32::MAX, &trace), None);
        assert_eq!(increment_throttle_counter(u32::MAX, &trace), None);
        assert_eq!(multiply_throttle_value(12, 3, &trace), Some(36));
        assert_eq!(multiply_throttle_value(u32::MAX, 2, &trace), None);
        assert_eq!(
            throttle_wait_duration(4, chrono::Duration::zero(), &trace),
            Some(Duration::from_secs(5))
        );
        assert_eq!(
            throttle_wait_duration(4, chrono::Duration::seconds(6), &trace),
            None
        );
        let (elapsed, clock_skew) = normalize_throttle_elapsed(chrono::Duration::seconds(-30));
        assert_eq!(elapsed, chrono::Duration::zero());
        assert!(clock_skew);
        let (elapsed, clock_skew) = normalize_throttle_elapsed(chrono::Duration::seconds(30));
        assert_eq!(elapsed, chrono::Duration::seconds(30));
        assert!(!clock_skew);

        let records = capture.0.lock().unwrap();
        let overflow_events: Vec<_> = records
            .iter()
            .filter(|(_, fields)| {
                fields.contains(&("operation".into(), "throttle_counter_overflow".into()))
            })
            .collect();
        assert_eq!(overflow_events.len(), 1);
        assert!(overflow_events[0].0.ends_with("operation.failed"));
        assert!(records.iter().any(|(_, fields)| {
            fields.contains(&("operation".into(), "throttle_arithmetic_overflow".into()))
        }));
        assert!(records.iter().any(|(_, fields)| {
            fields.contains(&("operation".into(), "throttle_wait_invalid".into()))
        }));
        assert!(!format!("{records:?}").contains("4294967295"));
    }

    #[test]
    fn diagnostic_browser_construction_failure_is_emitted_before_preserved_panic() {
        let capture = Arc::new(crate::state::tests::Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            panic_browser_construction(
                &trace,
                product_os_browser::ProductOSError::GenericError(
                    "PRIVATE_browser_error".to_string(),
                ),
            );
        }));

        assert!(panic.is_err());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, "product_os.crawler.operation.failed");
        assert!(records[0]
            .1
            .contains(&("operation".into(), "browser_create".into())));
        assert!(!format!("{records:?}").contains("PRIVATE_browser_error"));
    }
}
