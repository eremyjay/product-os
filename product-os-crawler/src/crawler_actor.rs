//! Actor-based content processing for the crawler.
//!
//! The crawler actor implements the `Actor` trait from `product_os_browser`,
//! enabling pluggable content processing pipelines. It coordinates:
//! - Content validation and domain checking
//! - Infinite scrolling detection and handling
//! - Link extraction and following
//! - Content scoring
//! - Button click automation

use crate::follower::{DefaultFollower, Follower};
use crate::scorer::{DefaultScorer, Scorer};
use crate::validation;
use crate::CrawlMethod;
pub use async_trait::async_trait;
use product_os_browser::{
    Action, ActionMemory, Actor, ActorScript, Actors, DefaultActor, ProductOSError, Request,
    ResponseContent,
};
use product_os_request::Method;
use product_os_server::{BeforeResult, RequestData};
use product_os_server::{HeaderMap, StatusCode};
use product_os_store::{ProductOSKeyValueStore, ProductOSQueueStore};
use std::sync::Arc;
use uuid::{uuid, Uuid};

/// UUID identifier for the crawler actor type.
pub const CRAWLER_ACTOR_UUID: Uuid = uuid!("97adddd9-5578-47fc-a379-41d9db835db8");

/// The main crawler actor that orchestrates content processing.
///
/// `CrawlerActor` implements the `Actor` trait and provides a complete pipeline
/// for processing crawled content, including:
/// - Domain validation based on crawl method
/// - Infinite scroll handling
/// - Link discovery and following
/// - Content scoring
/// - Button click automation
/// - Custom actor execution
///
/// # Configuration
///
/// Behavior is controlled via boolean flags:
/// - `do_infinite_scroll`: Enable automatic scrolling for dynamic content
/// - `do_clicks`: Enable button click automation
/// - `do_scoring`: Enable content scoring
/// - `do_following`: Enable link extraction and following
/// - `do_acting`: Enable custom actor pipeline execution
#[allow(clippy::struct_excessive_bools)]
pub struct CrawlerActor {
    identifier: String,
    specification: ActorScript,

    do_infinite_scroll: bool,
    do_clicks: bool,

    do_scoring: bool,
    do_following: bool,
    do_acting: bool,

    crawl_method: CrawlMethod,
    depth: usize,
    breadth: usize,

    actors: Actors,
    follower: Arc<DefaultFollower>,
    scorer: Arc<DefaultScorer>,

    browser_config: product_os_browser::Browser,

    key_value_store: Arc<ProductOSKeyValueStore>,
    queue_store: Arc<ProductOSQueueStore>,
    log_trace: product_os_log_trace::LogTrace,
}

impl CrawlerActor {
    /// Creates a new `CrawlerActor` with the specified configuration.
    ///
    /// # Parameters
    ///
    /// * `config` - Crawler configuration including method, depth, and feature flags
    /// * `browser_config` - Browser configuration for automation
    /// * `key_value_store` - Key-value store for state management
    /// * `queue_store` - Queue store for request management
    /// * `actors` - Collection of custom actors to execute
    ///
    /// # Returns
    ///
    /// A configured `CrawlerActor` instance ready to process content.
    #[must_use]
    pub fn new(
        config: &crate::config::Crawler,
        browser_config: &product_os_browser::Browser,
        key_value_store: Arc<ProductOSKeyValueStore>,
        queue_store: Arc<ProductOSQueueStore>,
        actors: Actors,
    ) -> Self {
        Self::new_with_log_trace(
            config,
            browser_config,
            key_value_store,
            queue_store,
            actors,
            product_os_log_trace::LogTrace::noop(),
        )
    }

    /// Creates a crawler actor with an explicitly supplied consumer event hook.
    pub fn new_with_log_trace(
        config: &crate::config::Crawler,
        browser_config: &product_os_browser::Browser,
        key_value_store: Arc<ProductOSKeyValueStore>,
        queue_store: Arc<ProductOSQueueStore>,
        actors: Actors,
        log_trace: product_os_log_trace::LogTrace,
    ) -> Self {
        let crawl_method = CrawlMethod::parse_crawl_method(&config.method);

        let depth = match crawl_method {
            CrawlMethod::FocusCrawl => config.focus_depth,
            CrawlMethod::DeepCrawl => config.deep_depth,
            CrawlMethod::BroadDeepCrawl => config.broad_deep_depth,
            CrawlMethod::Ignore => config.link_chain_depth,
        };

        let breadth = match crawl_method {
            CrawlMethod::FocusCrawl | CrawlMethod::DeepCrawl | CrawlMethod::Ignore => 0,
            CrawlMethod::BroadDeepCrawl => config.broad_deep_breadth,
        };

        Self {
            identifier: Uuid::new_v4().to_string(),
            specification: ActorScript::default(),

            do_infinite_scroll: config.do_scrolls,
            do_clicks: config.do_clicks,
            do_scoring: config.do_scoring,
            do_following: config.do_following,
            do_acting: config.do_acting,

            crawl_method: crawl_method.clone(),
            depth,
            breadth,

            actors,
            follower: Arc::new(DefaultFollower::new_with_log_trace(
                config,
                browser_config,
                key_value_store.clone(),
                queue_store.clone(),
                crawl_method,
                breadth,
                depth,
                log_trace.clone(),
            )),
            scorer: Arc::new(DefaultScorer::new()),

            browser_config: browser_config.to_owned(),

            key_value_store,
            queue_store,
            log_trace,
        }
    }
}

#[async_trait]
impl Actor for CrawlerActor {
    async fn init(&mut self) {
        crate::logging::emit(&self.log_trace, &crate::events::CRAWL_STARTED);
    }

    async fn check_response_content_valid(
        &self,
        request: &Request,
        response_content: &mut ResponseContent,
    ) -> Result<(), ProductOSError> {
        let response_url = match response_content.get_response_url() {
            Ok(url) => url,
            Err(e) => {
                let _ = e;
                crate::logging::emit_operation_failed(&self.log_trace, "response_url");
                return Err(ProductOSError::GenericError(
                    "Invalid response URL".to_string(),
                ));
            }
        };

        let is_valid = validation::is_valid_crawl_domain(
            &response_url,
            request,
            &self.crawl_method,
            self.depth,
            self.breadth,
        );

        if is_valid {
            Ok(())
        } else {
            crate::logging::emit_url_rejected(&self.log_trace, "out_of_scope_domain");
            Err(ProductOSError::GenericError("Not valid".to_string()))
        }
    }

    async fn act_on_response_content(
        &self,
        response_content: &mut ResponseContent,
        memory: &mut ActionMemory,
        _input_action: &Option<Action>,
    ) -> Result<Option<Action>, ProductOSError> {
        // Attempting to handle scrolling to find out if the content performs infinite scrolling
        if self.do_infinite_scroll {
            crate::actor_logging::observe_step(
                &self.log_trace,
                "refresh_before_scroll",
                None,
                async { response_content.update_content().await.map(|_| false) },
            )
            .await;

            crate::actor_logging::observe_step(&self.log_trace, "scroll", None, async {
                DefaultActor::handle_scrolling(
                    response_content.clone(),
                    self.browser_config.clone(),
                    self.key_value_store.clone(),
                )
                .await
                .map(|_| false)
            })
            .await;
        }

        // Process content
        // - No special processing

        // Score content
        if self.do_scoring {
            let scorer_clone = Arc::clone(&self.scorer);
            let request_clone = response_content.get_request().clone();
            let content_clone = response_content.clone();

            crate::task_logging::spawn_task(
                &self.log_trace,
                crate::task_logging::TaskKind::Score,
                async move {
                    scorer_clone.score(request_clone, content_clone).await;
                },
            );
        }

        // Find all links
        if self.do_following {
            let follower_clone = Arc::clone(&self.follower);
            let request_clone = response_content.get_request().clone();
            let content_clone = response_content.clone();

            crate::task_logging::spawn_task(
                &self.log_trace,
                crate::task_logging::TaskKind::Follow,
                async move {
                    follower_clone.follow(request_clone, content_clone).await;
                },
            );
        }

        // Perform content actor actors
        if self.do_acting {
            for (index, actor) in self.actors.get_actors().iter().enumerate() {
                crate::actor_logging::observe_step(
                    &self.log_trace,
                    "custom_actor",
                    Some(index),
                    async {
                        actor
                            .act_on_response_content(response_content, memory, &None)
                            .await
                            .map(|action| action.is_some())
                    },
                )
                .await;
            }
        }

        // Attempting to handle button clicks to find contents only available from clicks and not links
        if self.do_clicks {
            crate::actor_logging::observe_step(
                &self.log_trace,
                "refresh_before_click",
                None,
                async { response_content.update_content().await.map(|_| false) },
            )
            .await;

            crate::actor_logging::observe_step(&self.log_trace, "click", None, async {
                DefaultActor::handle_button_clicks(
                    response_content.clone(),
                    self.browser_config.clone(),
                    self.key_value_store.clone(),
                )
                .await
                .map(|_| false)
            })
            .await;
        }

        Ok(None)
    }

    async fn act_on_http_request(
        &self,
        _uri: &mut String,
        _method: &mut Method,
        _headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn act_on_http_response(
        &self,
        _status: &mut StatusCode,
        _headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
        _request_data: &RequestData,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn act_on_http_and_bypass(
        &self,
        _uri: &mut String,
        _method: &mut Method,
        _headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
    ) -> Result<Option<BeforeResult>, ProductOSError> {
        Ok(None)
    }

    async fn get_kind(&self) -> Uuid {
        CRAWLER_ACTOR_UUID
    }

    fn get_identifier(&self) -> String {
        self.identifier.clone()
    }
}
