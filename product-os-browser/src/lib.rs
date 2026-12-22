//! # Product OS Browser
//!
//! Browser automation through a proxy and WebSocket control interface.
//! Page actions can be defined in an instruction language.
//!
//! ## Cargo Features
//!
//! | Feature | Default | Description |
//! |---------|---------|-------------|
//! | `endpoints` | No | HTTP endpoint handlers for browser control via API |
//! | `redis` | No | Redis-backed key-value store for session/cache data |
//! | `memory` | No | In-memory key-value store for session/cache data |
//! | `local_search` | No | Local HTML/XPath search via `scraper` and `sxd-xpath` |
//! | `webview` | No | Native webview support via `wry` and `tao` |
//!
//! No features are enabled by default.
#![allow(
    clippy::collapsible_match,
    clippy::manual_unwrap_or_default,
    clippy::redundant_pattern_matching,
    clippy::type_complexity,
    clippy::ptr_arg,
    clippy::single_match,
    clippy::vec_init_then_push,
    clippy::unnecessary_unwrap,
    clippy::too_many_arguments,
    clippy::empty_line_after_doc_comments,
    clippy::regex_creation_in_loops,
    clippy::wildcard_in_or_patterns,
    clippy::match_same_arms,
    clippy::needless_borrow,
    clippy::manual_clamp,
    clippy::implicit_clone,
    clippy::should_implement_trait,
    clippy::inherent_to_string,
    clippy::manual_unwrap_or,
    clippy::unused_io_amount,
    clippy::to_string_trait_impl,
    clippy::needless_range_loop
)]

mod action;
mod actor;
mod automation_attribution;
mod automation_csp;
mod automation_injection;
mod automation_navigation;
mod automation_protocol;
#[cfg(feature = "endpoints")]
mod browser_handler;
mod cache;
mod click_strategy;
mod client;
pub mod clipboard;
pub mod config;
mod element;
mod engine;
pub mod events;
mod helper;
mod local_file_registry;
mod local_file_url;
mod logging;
mod proxy_middleware_handler;
mod request;
pub mod response;
mod screenshot;
mod script_masking;
mod socket_connection_client;
mod socket_connection_server;
pub mod virtual_hosts;

pub use crate::engine::BrowserEngine;
pub use crate::engine::EngineProcess;
pub use crate::screenshot::{ScreenshotCaptureDiagnostics, ScreenshotMode};

/// Validate and canonicalize an absolute `file://` URL to an existing local file.
///
/// Network hosts, credentials, directories, and non-file schemes are rejected.
pub fn validate_local_file_url(url: &url::Url) -> Result<url::Url, ProductOSError> {
    local_file_url::validate_local_file_url(url)
}

/// Fallback CDP evaluate when the live page transport cannot run a probe script.
pub async fn chromium_evaluate_in_profile(
    _profile_path: &str,
    _script: &str,
) -> Result<serde_json::Value, String> {
    Err("chromium_evaluate_in_profile is not available in this build".into())
}

use async_trait::async_trait;
use parking_lot::Mutex;
use product_os_capabilities::{RegistryService, Service};
use product_os_configuration::ProductOSConfig;
use product_os_log_trace::LogTrace;

#[cfg(feature = "observability-spans")]
pub mod observability;
use product_os_store::ProductOSKeyValueStore;
use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;

#[cfg(feature = "relay")]
use product_os_proxy::RelayRuntime;
use product_os_proxy::WebSocketObserver;
use product_os_proxy::{Proxy, ProxyMiddleware, ProxyState};
use product_os_request::{ProductOSClient, Protocol, StatusCode};
use regex::Regex;
use serde_json::Value;
use std::ops::Sub;
use std::time::Duration;

pub use crate::request::Request;
pub use crate::response::{DownloadedArtifact, ResponseContent, SearchKind};
#[cfg(feature = "endpoints")]
use product_os_capabilities::{Feature, RegistryFeature, What};
use product_os_random::{RandomGenerator, RNG};
#[cfg(feature = "endpoints")]
use product_os_router::backend::Response;
#[cfg(feature = "endpoints")]
use product_os_router::shared::Body;

pub use crate::actor::{
    actor_script::ActorScript,
    actors::Actors,
    default_actor::{DefaultActor, DEFAULT_ACTOR_UUID},
    multi_step_actor::MultiStepActor,
    Actor, Behaviour, BehaviourKind, PopupDismissalState,
};

pub use crate::action::{Action, ActionInstruction, ActionMemory};

pub use crate::click_strategy::ClickStrategy;
pub use crate::client::{
    BrowserClient, BrowserClientStatus, BrowserWindowStatus, ResultFormat, WindowSelect,
};
pub use crate::clipboard::{
    Clipboard, ClipboardElementTarget, ClipboardPasteMode, ClipboardSource, ClipboardText,
};
pub use crate::element::Element;
pub use crate::helper::BrowserHelper;
pub use crate::helper::{BrowserNetworkObserver, HttpTraceMetadata};
pub use crate::response::SearchResultFormat;
pub use action::{ActionParseDiagnostics, ActionParseNotice};
pub use product_os_request::Method;
pub use product_os_utilities::ProductOSError;

/// Parse an action to inspect its canonical internal representation and migration notices.
/// This does not execute the action or evaluate page-dependent functions.
pub fn parse_action_with_diagnostics(
    json_action: &serde_json::Value,
) -> Result<ActionParseDiagnostics, ProductOSError> {
    action::JsonAction::json_to_action_with_diagnostics(json_action)
        .map(|(_, diagnostics)| diagnostics)
}
pub use proxy_middleware_handler::BrowserProxyMiddlewareHandler;
pub use url::Url;

// Re-export config types for external use
pub use crate::automation_attribution::{
    generate_masked_ws_route_segment, is_client_route_path, legacy_ws_route_segment,
    login_handoff_paths_match, looks_like_client_route_path, referer_matches_ws_route,
    resolve_ws_route_segment, WS_ROUTE_PREFIX,
};
pub use crate::config::{
    default_bootstrap_html,
    default_socket_automation_scripts,
    is_bootstrap_host_url,
    is_collect_host_url,
    is_login_host_url,
    BotDetectionFeatures,
    Browser,
    BrowserAutomation,
    BrowserIdentifiers,
    BrowserLogging,
    BrowserMode,
    BrowserNetwork,
    BrowserRenderMode,
    HumanBehavior,
    KeyValueKind,
    KeyValueStore,
    // Re-export NetworkProxy types from product-os-proxy
    NetworkProxy,
    NetworkProxyManipulatorAction,
    NetworkProxyNetwork,
    PopupSelectors,
    ProductOSFileFormat,
    ShadowMode,
    BOOTSTRAP_HOST,
    COLLECT_FORM_PATH_PREFIX,
    COLLECT_HOST,
    DEFAULT_STARTUP_URL,
    LOGIN_HOST,
    VPN,
};

use crate::client::SocketClient;
use crate::socket_connection_client::SocketConnectionClientHandler;

const DOWNLOADER_STATISTICS: &str = "downloader_statistics";

/// Poll until the MITM proxy accept loop reports [`ProxyState::Started`].
async fn wait_for_proxy_started(proxy: &mut Proxy, timeout: Duration, log_trace: &LogTrace) {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        match proxy.get_state() {
            ProxyState::Started | ProxyState::StopRequested => return,
            ProxyState::Stopped => {
                events::proxy_wait_timeout(
                    log_trace,
                    "startup",
                    timeout.as_millis().min(u64::MAX as u128) as u64,
                );
                return;
            }
            _ => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
    events::proxy_wait_timeout(
        log_trace,
        "startup",
        timeout.as_millis().min(u64::MAX as u128) as u64,
    );
}

/// Poll until the MITM proxy has shut down (state stopped or listen port closed).
async fn wait_for_proxy_shutdown(proxy: &Proxy, timeout: Duration, log_trace: &LogTrace) {
    let port = proxy.get_port();
    let host = proxy.get_config().network.host.as_str();
    let connect_host = if host.is_empty() || host == "0.0.0.0" {
        "127.0.0.1"
    } else {
        host
    };
    let addr = format!("{connect_host}:{port}");
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        if matches!(proxy.get_state(), ProxyState::Stopped) {
            return;
        }
        if tokio::net::TcpStream::connect(&addr).await.is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    events::proxy_wait_timeout(
        log_trace,
        "shutdown",
        timeout.as_millis().min(u64::MAX as u128) as u64,
    );
}

/// Attach script-injection middleware and restart the proxy when it is already running.
///
/// `init_proxy` may start the proxy before automation helpers exist; Chrome's initial
/// bootstrap URL navigation must pass through middleware or injected scripts
/// never open the automation WebSocket.
async fn attach_browser_proxy_middleware(
    proxy: &mut Proxy,
    middleware: ProxyMiddleware,
    log_trace: &LogTrace,
) {
    let state = proxy.get_state();

    match state {
        ProxyState::Uninitialized => {
            proxy.set_middleware(Some(middleware));
            if proxy.run().await.is_err() {
                events::proxy_start_failed(log_trace, "middleware_setup");
            }
        }
        ProxyState::Initialized => {
            wait_for_proxy_started(proxy, Duration::from_secs(15), log_trace).await;
            if matches!(
                proxy.get_state(),
                ProxyState::Started | ProxyState::StopRequested
            ) {
                if proxy.halt().await.is_err() {
                    events::proxy_start_failed(log_trace, "middleware_restart");
                }
                wait_for_proxy_shutdown(proxy, Duration::from_secs(5), log_trace).await;
            }
            proxy.set_middleware(Some(middleware));
            if proxy.run().await.is_err() {
                events::proxy_start_failed(log_trace, "middleware_restart");
            }
        }
        ProxyState::Started | ProxyState::StopRequested => {
            if proxy.halt().await.is_err() {
                events::proxy_start_failed(log_trace, "middleware_restart");
            }
            wait_for_proxy_shutdown(proxy, Duration::from_secs(5), log_trace).await;
            proxy.set_middleware(Some(middleware));
            if proxy.run().await.is_err() {
                events::proxy_start_failed(log_trace, "middleware_restart");
            }
        }
        ProxyState::Stopped => {
            proxy.set_middleware(Some(middleware));
            if proxy.run().await.is_err() {
                events::proxy_start_failed(log_trace, "middleware_setup");
            }
        }
    }
}

struct BrowserWebSocketObserver {
    observer: Arc<dyn BrowserNetworkObserver>,
}
impl WebSocketObserver for BrowserWebSocketObserver {
    fn observe(
        &self,
        ctx: &product_os_proxy::WebSocketContext,
        message: &product_os_proxy::tokio_tungstenite::tungstenite::Message,
    ) {
        let (connection, direction) = match ctx {
            product_os_proxy::WebSocketContext::ClientToServer { connection, .. } => {
                (connection, "client_to_server")
            }
            product_os_proxy::WebSocketContext::ServerToClient { connection, .. } => {
                (connection, "server_to_client")
            }
        };
        if connection.internal {
            return;
        }
        let Some(browser_id) = connection.browser_id.as_deref() else {
            return;
        };
        let (opcode, payload) = match message {
            product_os_proxy::tokio_tungstenite::tungstenite::Message::Text(v) => {
                ("text", v.as_bytes().to_vec())
            }
            product_os_proxy::tokio_tungstenite::tungstenite::Message::Binary(v) => {
                ("binary", v.to_vec())
            }
            product_os_proxy::tokio_tungstenite::tungstenite::Message::Ping(v) => {
                ("ping", v.to_vec())
            }
            product_os_proxy::tokio_tungstenite::tungstenite::Message::Pong(v) => {
                ("pong", v.to_vec())
            }
            product_os_proxy::tokio_tungstenite::tungstenite::Message::Close(v) => (
                "close",
                v.as_ref()
                    .map(|v| v.reason.as_bytes().to_vec())
                    .unwrap_or_default(),
            ),
            _ => return,
        };
        self.observer
            .record_websocket(browser_id, &connection.url, direction, opcode, payload);
    }
}

/**
 * Web Client trait to define implementations of a client
 */
/// Cloned MITM handler inputs so per-client handler setup can await without an external lock.
#[derive(Clone)]
pub struct ClientProxyHandlerInputs {
    key_value_store: Arc<ProductOSKeyValueStore>,
    navigation_registry: crate::automation_navigation::NavigationWindowRegistry,
    actors: Arc<Actors>,
}

pub struct ProductOSBrowser {
    #[cfg(feature = "observability-spans")]
    span_trace: product_os_log_trace::spans::SpanTrace,
    key: String,

    identifier: String,

    enabled: bool,
    active: bool,

    clients: Vec<Arc<dyn BrowserClient>>,

    config: Browser,

    proxy_config: Option<NetworkProxy>,
    vpn_config: Option<VPN>,

    proxy: Option<Arc<Mutex<Proxy>>>,
    /// True only when a live relay runtime is attached to the embedded proxy.
    relay_runtime_enabled: bool,

    key_value_store: Arc<ProductOSKeyValueStore>,

    navigation_registry: crate::automation_navigation::NavigationWindowRegistry,
    bootstrap_host_registry: crate::virtual_hosts::BootstrapHostRegistry,
    local_file_registry: crate::local_file_registry::LocalFileRegistry,

    actors: Arc<Actors>,
    socket_connection_client_handler: Option<Arc<Mutex<SocketConnectionClientHandler>>>,
    /// Socket proxy helper + MITM middleware are registered once per browser instance.
    socket_proxy_setup_done: bool,

    helpers: Arc<Mutex<Vec<Arc<dyn BrowserHelper>>>>,
    network_observer: Option<Arc<dyn BrowserNetworkObserver>>,
    /// Consumer-owned structured event handler.
    log_trace: LogTrace,
}

/// Inputs for one-time MITM proxy setup (cloned under a brief lock, then awaited outside it).
struct ClientPrerequisitesSnapshot {
    proxy_config: NetworkProxy,
    key_value_store: Arc<ProductOSKeyValueStore>,
    helpers: Arc<Mutex<Vec<Arc<dyn BrowserHelper>>>>,
    network_observer: Option<Arc<dyn BrowserNetworkObserver>>,
    navigation_registry: crate::automation_navigation::NavigationWindowRegistry,
    bootstrap_host_registry: crate::virtual_hosts::BootstrapHostRegistry,
    local_file_registry: crate::local_file_registry::LocalFileRegistry,
    trust_proxy_ca: bool,
    mode: BrowserMode,
    proxy: Option<Arc<Mutex<Proxy>>>,
    log_trace: LogTrace,
}

/// Per-client bootstrap URL and masked WSS path so the shared MITM proxy routes each Chrome
/// instance to its own automation WebSocket listener.
fn configure_per_client_socket_routes(config: &mut Browser) {
    let origin = config
        .socket_identifier
        .clone()
        .unwrap_or_else(|| RandomGenerator::get_random_string_one_time(12, &mut None::<RNG>));
    config.socket_identifier = Some(origin.clone());
    let ws_segment = if config.is_script_masking_enabled() {
        crate::automation_attribution::generate_masked_ws_route_segment()
    } else {
        crate::automation_attribution::legacy_ws_route_segment(&origin)
    };
    config.ws_route_segment = Some(ws_segment.clone());
    config.socket_endpoint = Some(format!("/{ws_segment}"));
    // The bootstrap document must be served by the *currently running* embedded proxy. A random
    // hostname is scoped to one proxy instance; a persistent Chrome profile can restore that old
    // hostname after the proxy has been replaced, yielding an opaque browser 502 before a new
    // session gets a chance to register. Keep the bootstrap host stable by default and make host
    // masking an explicit opt-in. The per-client WebSocket route remains masked either way.
    let mask_bootstrap_host = std::env::var("PRODUCT_OS_MASK_BOOTSTRAP_HOST")
        .ok()
        .is_some_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        });
    if config.is_script_masking_enabled() && mask_bootstrap_host {
        let alias = crate::virtual_hosts::generate_bootstrap_host_alias();
        config.bootstrap_host_alias = Some(alias);
    } else {
        config.bootstrap_host_alias = None;
    }
    let bootstrap_host = config.effective_bootstrap_host();
    let is_default_startup = config
        .startup_url
        .as_deref()
        .map(|url| url.is_empty() || url == DEFAULT_STARTUP_URL)
        .unwrap_or(true);
    if is_default_startup {
        config.startup_url = Some(format!("https://{bootstrap_host}/{ws_segment}/"));
    }
}

/// Inputs for initializing a socket browser client without holding a registry lock across I/O.
#[derive(Clone)]
pub struct NewClientLaunchParams {
    pub config: Browser,
    pub proxy_config: Option<NetworkProxy>,
    pub vpn_config: Option<VPN>,
    pub helpers: Arc<Mutex<Vec<Arc<dyn BrowserHelper>>>>,
    pub diagnostic_observer: Option<Arc<dyn BrowserNetworkObserver>>,
    /// Consumer-owned structured event handler propagated to the client.
    pub log_trace: LogTrace,
    local_file_registry: crate::local_file_registry::LocalFileRegistry,
}

#[derive(Clone)]
pub struct BrowserDownloadRuntime {
    clients: Vec<Arc<dyn BrowserClient>>,
    requester: product_os_request::ProductOSRequestClient,
    key_value_store: Arc<ProductOSKeyValueStore>,
    navigation_registry: crate::automation_navigation::NavigationWindowRegistry,
    identifier: String,
}

impl ProductOSBrowser {
    pub fn new(
        identifier: String,
        key_value_store: Option<Arc<ProductOSKeyValueStore>>,
        config: Browser,
        proxy_config: Option<NetworkProxy>,
        vpn_config: Option<VPN>,
    ) -> Result<Self, ProductOSError> {
        Self::new_with_log_trace(
            identifier,
            key_value_store,
            config,
            proxy_config,
            vpn_config,
            LogTrace::noop(),
        )
    }

    /// Creates a browser instance with a consumer-owned event hook.
    pub fn new_with_log_trace(
        identifier: String,
        key_value_store: Option<Arc<ProductOSKeyValueStore>>,
        mut config: Browser,
        mut proxy_config: Option<NetworkProxy>,
        vpn_config: Option<VPN>,
        log_trace: LogTrace,
    ) -> Result<Self, ProductOSError> {
        config
            .validate()
            .map_err(|e| ProductOSError::GenericError(format!("invalid browser config: {e}")))?;

        let opaque_tls = proxy_config.as_ref().is_some_and(|proxy| proxy.opaque_tls);
        if opaque_tls {
            config.automation.trust_proxy_ca = false;
            config.automation.ignore_certificate_errors = false;
        }

        let key = product_os_security::RandomGenerator::get_random_string_one_time(
            10,
            &mut None::<product_os_random::RNG>,
        );

        let clients = vec![];

        let key_value_store = match key_value_store {
            None => {
                let store_config = config.key_value_store.to_store_config();
                let mut kv = ProductOSKeyValueStore::try_new(&store_config).map_err(|e| {
                    ProductOSError::GenericError(format!("failed to create key value store: {e}"))
                })?;
                kv.connect().map_err(|e| {
                    ProductOSError::GenericError(format!("failed to connect key value store: {e}"))
                })?;
                Arc::new(kv)
            }
            Some(kv) => kv,
        };

        match config.mode {
            BrowserMode::Socket => {
                config.socket_host = Some(String::from("localhost"));
                config.socket_endpoint = Some(String::from("/socket_endpoint"));
                config.socket_port = Some(
                    u16::try_from(
                        product_os_random::RandomGenerator::get_random_usize_one_time(
                            1025,
                            65535,
                            &mut None::<product_os_random::RNG>,
                        ),
                    )
                    .unwrap(),
                );
                config.socket_identifier = Some(
                    product_os_random::RandomGenerator::get_random_string_one_time(
                        12,
                        &mut None::<product_os_random::RNG>,
                    ),
                );
                if config.scripts.is_empty() {
                    config.scripts = crate::config::default_socket_automation_scripts();
                }
                if opaque_tls {
                    config.automation.ignore_certificate_errors = false;
                } else if config.automation.trust_proxy_ca {
                    config.automation.ignore_certificate_errors = false;
                } else {
                    config.automation.ignore_certificate_errors = true;
                }
            }
            BrowserMode::Custom => {}
        }

        let proxy = match proxy_config {
            None => None,
            Some(ref mut proxy_config) => {
                if proxy_config.network.port == 0 {
                    proxy_config.network.port = u16::try_from(
                        RandomGenerator::get_random_usize_one_time(1025, 65535, &mut None::<RNG>),
                    )
                    .unwrap()
                };

                if proxy_config.network.insecure_port == 0 {
                    proxy_config.network.insecure_port = u16::try_from(
                        RandomGenerator::get_random_usize_one_time(1025, 65535, &mut None::<RNG>),
                    )
                    .unwrap()
                };

                let mut proxy = Proxy::new(proxy_config.to_owned());
                proxy.with_log_trace(log_trace.clone());
                proxy.set_vpn_config(vpn_config.to_owned());

                Some(Arc::new(Mutex::new(proxy)))
            }
        };

        let browser = Self {
            key,
            identifier: identifier.clone(),

            clients,

            config,
            key_value_store,
            navigation_registry: crate::automation_navigation::NavigationWindowRegistry::default(),
            bootstrap_host_registry: crate::virtual_hosts::BootstrapHostRegistry::with_defaults(),
            local_file_registry: crate::local_file_registry::LocalFileRegistry::default(),

            enabled: true,
            active: false,

            proxy,
            relay_runtime_enabled: false,
            proxy_config,
            vpn_config,

            actors: Arc::new(Actors::new()),
            socket_connection_client_handler: None,
            socket_proxy_setup_done: false,

            helpers: Arc::new(Mutex::new(vec![])),
            network_observer: None,
            log_trace,
            #[cfg(feature = "observability-spans")]
            span_trace: product_os_log_trace::spans::SpanTrace::noop(),
        };
        logging::log_browser_created(&browser.log_trace, &browser.config);
        Ok(browser)
    }

    /// Replaces the event hook before browser clients are created.
    pub fn set_log_trace(&mut self, log_trace: LogTrace) {
        self.log_trace = log_trace;
    }

    /// Clones the consumer event hook for an explicitly scoped child operation.
    pub fn log_trace(&self) -> LogTrace {
        self.log_trace.clone()
    }

    /// Install a host-owned span backend for navigation and actor execution.
    #[cfg(feature = "observability-spans")]
    pub fn with_span_trace(mut self, trace: product_os_log_trace::spans::SpanTrace) -> Self {
        self.span_trace = trace;
        self
    }

    /// Attach a relay-only runtime to the embedded proxy before it is started.
    ///
    /// The runtime is intentionally supplied in memory instead of browser configuration so
    /// gateway connections and credentials cannot be serialized into a browser profile.
    #[cfg(feature = "relay")]
    pub fn use_proxy_relay_runtime(
        &mut self,
        relay_runtime: Arc<RelayRuntime>,
    ) -> Result<(), ProductOSError> {
        let proxy = self.proxy.as_ref().ok_or_else(|| {
            ProductOSError::GenericError("no embedded MITM proxy configured".into())
        })?;
        let mut proxy = proxy.try_lock_for(Duration::from_secs(10)).ok_or_else(|| {
            ProductOSError::GenericError("timed out acquiring embedded MITM proxy lock".into())
        })?;
        proxy.use_relay_runtime(relay_runtime);
        self.relay_runtime_enabled = true;
        Ok(())
    }

    /// Override headless mode before creating clients (e.g. agent-browser sessions).
    pub fn set_headless(&mut self, headless: bool) {
        self.config.headless = headless;
    }

    /// Current headless setting for new clients / windows.
    pub fn is_headless(&self) -> bool {
        self.config.headless
    }

    /// Override Shadow Mode before creating clients (user-invisible headed window).
    pub fn set_shadow_mode(&mut self, shadow_mode: ShadowMode) {
        self.config.shadow_mode = shadow_mode;
    }

    /// Current Shadow Mode for new clients / windows.
    pub fn shadow_mode(&self) -> ShadowMode {
        self.config.shadow_mode
    }

    /// Override DevTools before creating a client (`--auto-open-devtools-for-tabs` on Chromium).
    pub fn set_enable_dev_tools(&mut self, enable: bool) {
        self.config.enable_dev_tools = enable;
    }

    pub fn enable_dev_tools(&self) -> bool {
        self.config.enable_dev_tools
    }

    /// Override injected automation scripts before creating a client (per-session profile).
    pub fn set_automation_scripts(&mut self, scripts: Vec<String>) {
        self.config.automation_scripts_explicit = true;
        self.config.scripts = scripts;
    }

    /// Override startup URL before creating a client (e.g. collect form).
    pub fn set_startup_url(&mut self, url: Option<String>) {
        self.config.startup_url = url;
    }

    /// Override profile path before creating a client (e.g. ephemeral collect profile).
    pub fn set_profile_path(&mut self, path: Option<String>) {
        self.config.profile_path = path;
    }

    pub fn startup_url(&self) -> Option<String> {
        self.config.startup_url.clone()
    }

    pub fn profile_path(&self) -> Option<String> {
        self.config.profile_path.clone()
    }

    pub fn automation_scripts(&self) -> Vec<String> {
        self.config.scripts.clone()
    }

    /// Resolved MITM proxy listen address after port assignment (`host`, `port`).
    pub fn proxy_endpoint(&self) -> Option<(String, u16)> {
        self.proxy_config
            .as_ref()
            .map(|cfg| (cfg.network.host.clone(), cfg.network.port))
    }

    /// Clone handles needed to start the embedded MITM proxy without holding an outer lock across await.
    pub fn proxy_init_parts(&self) -> (Option<Arc<Mutex<Proxy>>>, Option<NetworkProxy>) {
        (self.proxy.clone(), self.proxy_config.clone())
    }

    pub async fn init_proxy(&self) -> Result<(), ProductOSError> {
        let (proxy, proxy_config) = self.proxy_init_parts();
        Self::init_proxy_with_log_trace(proxy, proxy_config, self.log_trace.clone()).await
    }

    pub async fn init_proxy_with(
        proxy: Option<Arc<Mutex<Proxy>>>,
        proxy_config: Option<NetworkProxy>,
    ) -> Result<(), ProductOSError> {
        Self::init_proxy_with_log_trace(proxy, proxy_config, LogTrace::noop()).await
    }

    /// Starts a prepared proxy using the consumer's structured event hook.
    pub async fn init_proxy_with_log_trace(
        proxy: Option<Arc<Mutex<Proxy>>>,
        proxy_config: Option<NetworkProxy>,
        log_trace: LogTrace,
    ) -> Result<(), ProductOSError> {
        match proxy {
            None => {
                events::proxy_start_failed(&log_trace, "configuration");
                Err(ProductOSError::GenericError(
                    "no embedded MITM proxy configured".into(),
                ))
            }
            Some(proxy_locked) => {
                let proxy_unlocked = proxy_locked.try_lock_for(core::time::Duration::new(10, 0));
                match proxy_unlocked {
                    None => {
                        events::proxy_start_failed(&log_trace, "lock_timeout");
                        Err(ProductOSError::GenericError(
                            "timed out acquiring MITM proxy lock".into(),
                        ))
                    }
                    Some(mut proxy) => {
                        if proxy.start_mut().await.is_err() {
                            events::proxy_start_failed(&log_trace, "startup");
                            return Err(ProductOSError::GenericError(
                                "failed to start MITM proxy".into(),
                            ));
                        }
                        wait_for_proxy_started(&mut proxy, Duration::from_secs(15), &log_trace)
                            .await;
                        if !matches!(
                            proxy.get_state(),
                            ProxyState::Started | ProxyState::StopRequested
                        ) {
                            events::proxy_start_failed(&log_trace, "startup_timeout");
                            return Err(ProductOSError::GenericError(
                                "MITM proxy did not reach started state".into(),
                            ));
                        }
                        if let Some(ref cfg) = proxy_config {
                            logging::log_proxy_started(
                                &log_trace,
                                &cfg.network.host,
                                cfg.network.port,
                                cfg.network.insecure_port,
                            );
                        }
                        Ok(())
                    }
                }
            }
        }
    }

    pub async fn init_browser(&mut self) -> Result<(), ProductOSError> {
        if self.config.auto_start {
            // Prevent multiple inits
            if !self.active {
                if self.config.multi_instance {
                    for _ in 0..self.config.instances {
                        match self.new_client(None).await {
                            Ok(_) => {}
                            Err(e) => return Err(e),
                        }
                    }
                } else {
                    match self.new_client(None).await {
                        Ok(_) => {}
                        Err(e) => return Err(e),
                    }
                }

                self.active = true;
            }
        }

        Ok(())
    }

    fn snapshot_client_prerequisites(
        &self,
    ) -> Result<Option<ClientPrerequisitesSnapshot>, ProductOSError> {
        if self.socket_proxy_setup_done {
            return Ok(None);
        }
        let proxy_config = match self.proxy_config.to_owned() {
            None => {
                return Err(ProductOSError::GenericError(
                    "attempt to define proxy settings when no proxy defined".into(),
                ));
            }
            Some(proxy_config) => proxy_config,
        };
        Ok(Some(ClientPrerequisitesSnapshot {
            proxy_config,
            key_value_store: self.key_value_store.clone(),
            helpers: self.helpers.clone(),
            network_observer: self.network_observer.clone(),
            navigation_registry: self.navigation_registry.clone(),
            bootstrap_host_registry: self.bootstrap_host_registry.clone(),
            local_file_registry: self.local_file_registry.clone(),
            trust_proxy_ca: self.config.automation.trust_proxy_ca,
            mode: self.config.mode.clone(),
            proxy: self.proxy.clone(),
            log_trace: self.log_trace.clone(),
        }))
    }

    async fn run_client_prerequisites(
        snapshot: ClientPrerequisitesSnapshot,
    ) -> Result<(), ProductOSError> {
        let opaque_tls = snapshot.proxy_config.opaque_tls;
        let proxy_config = snapshot.proxy_config;
        let certificate_authority = match &proxy_config.certificate_authority {
            Some(ca_config) => match product_os_proxy::load_certificate_authority(ca_config) {
                Ok(loaded) => loaded.certificates,
                Err(_) => Proxy::generate_certificate_authority(
                    ca_config
                        .files
                        .as_ref()
                        .map(|f| (f.cert_file.clone(), f.key_file.clone())),
                ),
            },
            None => Proxy::generate_certificate_authority(None),
        };

        if snapshot.trust_proxy_ca {
            if let Some(ca_config) = &proxy_config.certificate_authority {
                if let Some(trust) = &ca_config.trust {
                    if let Ok(loaded) = product_os_proxy::load_certificate_authority(ca_config) {
                        if let Some(managed_config) = loaded.to_managed_config() {
                            if let Ok(managed) =
                                product_os_security::certificates::ManagedCa::load_or_create(
                                    &managed_config,
                                )
                            {
                                let _ = product_os_proxy::run_startup_trust_guide(
                                    &managed,
                                    trust,
                                    &proxy_config.network.host,
                                    proxy_config.network.port,
                                )
                                .await;
                            }
                        }
                    }
                }
            }
        }

        if snapshot.mode == BrowserMode::Socket {
            let middleware_handler = BrowserProxyMiddlewareHandler::new(
                proxy_config.to_owned(),
                snapshot.key_value_store,
                certificate_authority,
                snapshot.helpers,
                snapshot.navigation_registry,
                snapshot.bootstrap_host_registry,
                snapshot.local_file_registry,
                snapshot.network_observer.clone(),
            );
            let mut middleware =
                ProxyMiddleware::new(Arc::new(middleware_handler)).with_opaque_tls(opaque_tls);
            if let Some(observer) = snapshot.network_observer {
                middleware = middleware
                    .with_websocket_observer(Arc::new(BrowserWebSocketObserver { observer }));
            }

            if let Some(proxy) = &snapshot.proxy {
                if let Some(mut proxy_locked) = proxy.try_lock_for(Duration::from_secs(10)) {
                    attach_browser_proxy_middleware(
                        &mut proxy_locked,
                        middleware,
                        &snapshot.log_trace,
                    )
                    .await;
                } else {
                    events::proxy_start_failed(&snapshot.log_trace, "lock_timeout");
                }
            }
        }

        Ok(())
    }

    /// One-time proxy/trust setup before registering additional browser clients.
    pub async fn ensure_new_client_prerequisites(&mut self) -> Result<(), ProductOSError> {
        if let Some(snapshot) = self.snapshot_client_prerequisites()? {
            Self::run_client_prerequisites(snapshot).await?;
            self.socket_proxy_setup_done = true;
        }
        Ok(())
    }

    /// Same as [`ensure_new_client_prerequisites`] without holding an external mutex across `.await`.
    pub async fn ensure_new_client_prerequisites_shared(
        browser: Arc<Mutex<ProductOSBrowser>>,
    ) -> Result<(), ProductOSError> {
        let snapshot = {
            let browser = browser.lock();
            browser.snapshot_client_prerequisites()?
        };
        if let Some(snapshot) = snapshot {
            Self::run_client_prerequisites(snapshot).await?;
            browser.lock().socket_proxy_setup_done = true;
        }
        Ok(())
    }

    /// Register a MITM helper for one browser client (unique WSS port + bootstrap path).
    pub async fn register_client_proxy_handler(
        &mut self,
        client_config: &Browser,
    ) -> Result<(), ProductOSError> {
        let inputs = self.client_proxy_handler_inputs();
        let handler = Self::create_client_proxy_handler(&inputs, client_config).await?;
        self.attach_client_proxy_handler(client_config, handler);
        Ok(())
    }

    /// Whether shared socket MITM middleware has already been attached.
    pub fn socket_proxy_setup_done(&self) -> bool {
        self.socket_proxy_setup_done
    }

    pub fn set_network_observer(&mut self, observer: Arc<dyn BrowserNetworkObserver>) {
        self.network_observer = Some(observer);
    }

    /// Clone handler inputs under a brief lock so handler construction can await without
    /// holding an external mutex across `.await`.
    pub fn client_proxy_handler_inputs(&self) -> ClientProxyHandlerInputs {
        ClientProxyHandlerInputs {
            key_value_store: self.key_value_store.clone(),
            navigation_registry: self.navigation_registry.clone(),
            actors: self.actors.clone(),
        }
    }

    /// Build a per-client MITM helper without holding `ProductOSBrowser` mutably across await.
    pub async fn create_client_proxy_handler(
        inputs: &ClientProxyHandlerInputs,
        client_config: &Browser,
    ) -> Result<Arc<SocketConnectionClientHandler>, ProductOSError> {
        let mut handler = SocketConnectionClientHandler::new(
            client_config,
            inputs.key_value_store.clone(),
            inputs.navigation_registry.clone(),
        );
        handler.init()?;
        handler.update_actors(inputs.actors.clone()).await;
        Ok(Arc::new(handler))
    }

    /// Attach a prepared per-client MITM helper.
    pub fn attach_client_proxy_handler(
        &mut self,
        client_config: &Browser,
        handler: Arc<SocketConnectionClientHandler>,
    ) {
        if let Some(alias) = client_config.bootstrap_host_alias.as_deref() {
            self.bootstrap_host_registry.register_alias(alias);
        }
        self.add_helper(handler);
    }

    /// Build launch parameters for a new socket client (sync; safe under a brief lock).
    pub fn new_client_launch_params(
        &self,
        browser_client_kind: Option<String>,
    ) -> Result<NewClientLaunchParams, ProductOSError> {
        if self.proxy_config.is_none() {
            return Err(ProductOSError::GenericError(
                "attempt to define proxy settings when no proxy defined".into(),
            ));
        }
        match self.config.mode {
            BrowserMode::Socket => {}
            BrowserMode::Custom => {
                return Err(ProductOSError::GenericError(
                    "custom client type not currently supported".into(),
                ));
            }
        }

        let mut config = self.config.to_owned();
        config.socket_use_http = self.relay_runtime_enabled;
        if self.relay_runtime_enabled {
            // The local automation listener binds one resolved address. Pin both the
            // listener and injected WebSocket URL to IPv4 so Chromium and the proxy do
            // not choose different localhost families (for example, ::1 vs 127.0.0.1).
            config.socket_host = Some(String::from("127.0.0.1"));
        }

        // Each Chrome client must have its own profile — sharing `--user-data-dir` prevents launch.
        // Default: unique temp profile per client (set AGENT_BROWSER_PERSISTENT_CLIENT_PROFILE=1
        // to reuse ~/.product-os/agent-browser/client).
        config.profile_path = Some(crate::config::resolve_client_profile_path());

        if let Some(browser_client_kind) = browser_client_kind {
            config.kind = browser_client_kind;
        }

        // Each client needs its own automation websocket listener (including after failed
        // sessions unregister, which would otherwise reuse the browser singleton's port).
        config.socket_port = Some(
            u16::try_from(RandomGenerator::get_random_usize_one_time(
                1025,
                65535,
                &mut None::<RNG>,
            ))
            .unwrap(),
        );
        config.socket_identifier = Some(RandomGenerator::get_random_string_one_time(
            12,
            &mut None::<RNG>,
        ));

        configure_per_client_socket_routes(&mut config);
        Ok(NewClientLaunchParams {
            config,
            proxy_config: self.proxy_config.clone(),
            vpn_config: self.vpn_config.clone(),
            helpers: self.helpers.clone(),
            diagnostic_observer: self.network_observer.clone(),
            log_trace: self.log_trace.clone(),
            local_file_registry: self.local_file_registry.clone(),
        })
    }

    /// Initialize a socket client without holding `ProductOSBrowser`'s registry lock.
    pub async fn init_client_from_params(
        params: NewClientLaunchParams,
    ) -> Result<Arc<dyn BrowserClient>, ProductOSError> {
        let mut client = SocketClient::new_with_local_file_registry_and_log_trace(
            params.config,
            params.proxy_config,
            params.vpn_config,
            params.helpers,
            params.diagnostic_observer,
            params.local_file_registry,
            params.log_trace,
        );
        client.init_client().await?;
        Ok(Arc::new(client))
    }

    /// Register an initialized client and return its id.
    pub fn register_client(&mut self, client: Arc<dyn BrowserClient>) -> String {
        let client_id = client.get_client_id().to_owned();
        self.clients.push(client);
        logging::log_client_registered(&self.log_trace, &self.config.kind, self.config.headless);
        client_id
    }

    pub async fn new_client(
        &mut self,
        browser_client_kind: Option<String>,
    ) -> Result<String, ProductOSError> {
        self.ensure_new_client_prerequisites().await?;
        let params = self.new_client_launch_params(browser_client_kind)?;
        self.register_client_proxy_handler(&params.config).await?;
        let client = Self::init_client_from_params(params).await?;
        Ok(self.register_client(client))
    }

    pub fn get_client(&self, client_id: &str) -> Option<&Arc<dyn BrowserClient>> {
        self.clients
            .iter()
            .find(|&client| client.get_client_id() == client_id)
            .map(|v| v as _)
    }

    /// Register a browser tab for MITM attribution (header-only `WindowID` path).
    pub fn register_navigation_window_for_client(&self, client_id: &str, window_id: &str) {
        let Some(client) = self.get_client(client_id) else {
            return;
        };
        let Some(origin) = client.socket_origin() else {
            return;
        };
        if window_id.is_empty()
            || window_id == crate::automation_navigation::UNKNOWN_BROWSER
            || origin.is_empty()
        {
            return;
        }
        self.navigation_registry.register(window_id, origin);
    }

    /// Remove a client from the registry after its process has been stopped.
    pub fn unregister_client(&mut self, client_id: &str) {
        if let Some(client) = self.get_client(client_id) {
            #[cfg(feature = "relay")]
            if let (Some(port), Some(proxy)) = (client.socket_port(), &self.proxy) {
                proxy.lock().unregister_local_automation_port(port);
            }
            if let Some(alias) = client.bootstrap_host_alias() {
                self.bootstrap_host_registry.unregister_alias(alias);
            }
            if let Some(origin) = client.socket_origin() {
                self.navigation_registry.remove_origin(origin);
                self.remove_client_proxy_handler(origin);
            }
        }
        self.clients.retain(|c| c.get_client_id() != client_id);
    }

    /// Registers the exact loopback port used by a client's private automation socket.
    /// Agent-browser may start a `BrowserClient` directly, so this lifecycle hook
    /// is also available to service adapters that do not call `start_client` here.
    #[cfg(feature = "relay")]
    pub fn register_local_automation_client_port(
        &self,
        client_id: &str,
    ) -> Result<(), ProductOSError> {
        let client = self.get_client(client_id).ok_or_else(|| {
            ProductOSError::GenericError(format!("No client with ID {:?} found", client_id))
        })?;
        let port = client.socket_port().ok_or_else(|| {
            ProductOSError::GenericError(format!(
                "Browser client {:?} has no local automation socket port",
                client_id
            ))
        })?;
        let proxy = self.proxy.as_ref().ok_or_else(|| {
            ProductOSError::GenericError("no embedded MITM proxy configured".into())
        })?;
        proxy.lock().register_local_automation_port(port);
        Ok(())
    }

    pub async fn start_client(&self, client_id: &str) -> Result<EngineProcess, ProductOSError> {
        match self.get_client(client_id) {
            None => Err(ProductOSError::GenericError(format!(
                "No client with ID {:?} found",
                client_id
            ))),
            Some(client) => {
                #[cfg(feature = "relay")]
                if let (Some(port), Some(proxy)) = (client.socket_port(), &self.proxy) {
                    proxy.lock().register_local_automation_port(port);
                }
                let process = match client.start_client().await {
                    Ok(process) => process,
                    Err(error) => {
                        #[cfg(feature = "relay")]
                        if let (Some(port), Some(proxy)) = (client.socket_port(), &self.proxy) {
                            proxy.lock().unregister_local_automation_port(port);
                        }
                        return Err(error);
                    }
                };
                let client_for_init = client.clone();

                tokio::spawn(async move {
                    client_for_init.init_windows().await;
                    client_for_init
                        .wait_for_window_socket(&WindowSelect::Visible, Duration::from_secs(45))
                        .await;
                    client_for_init
                        .wait_for_actions_for_time(&WindowSelect::Visible, Some(2000))
                        .await;
                    let _ = client_for_init.gather_windows().await;
                });

                Ok(process)
            }
        }
    }

    pub async fn start_all_clients(
        &self,
    ) -> Result<BTreeMap<String, EngineProcess>, ProductOSError> {
        let mut engine_processes = BTreeMap::new();

        for client in &self.clients {
            let client_id = client.get_client_id();
            match self.start_client(client_id).await {
                Ok(engine_process) => {
                    engine_processes.insert(client_id.to_owned(), engine_process);
                }
                Err(e) => return Err(e),
            }
        }

        Ok(engine_processes)
    }

    pub async fn stop_client(
        &mut self,
        client_id: &str,
        engine_process: EngineProcess,
    ) -> Result<(), ProductOSError> {
        let client = match self.get_client(client_id) {
            None => {
                return Err(ProductOSError::GenericError(format!(
                    "Client cannot be found: {:?}",
                    client_id
                )));
            }
            Some(client) => client.clone(),
        };
        client.stop_client(engine_process).await?;
        #[cfg(feature = "relay")]
        if let (Some(port), Some(proxy)) = (client.socket_port(), &self.proxy) {
            proxy.lock().unregister_local_automation_port(port);
        }
        self.clients.retain(|c| c.get_client_id() != client_id);
        Ok(())
    }

    pub fn get_status(&self, window: &WindowSelect) -> Result<BrowserWindowStatus, ProductOSError> {
        for client in &self.clients {
            if let Ok(status) = client.get_window_status(window) {
                return Ok(status);
            }
        }

        Err(ProductOSError::GenericError(String::from(
            "Could not find window",
        )))
    }

    pub fn set_status(
        &self,
        window_id: String,
        status: BrowserWindowStatus,
    ) -> Result<(), ProductOSError> {
        Self::set_status_for_clients(&self.clients, window_id, status)
    }

    pub fn add_helper(&self, helper: Arc<dyn BrowserHelper>) {
        match self.helpers.try_lock_for(Duration::from_secs(10)) {
            None => {}
            Some(mut helpers_locked) => {
                helpers_locked.push(helper);
            }
        }
    }

    /// Drop the MITM helper registered for one browser client origin.
    pub fn remove_client_proxy_handler(&self, origin: &str) {
        match self.helpers.try_lock_for(Duration::from_secs(10)) {
            None => {}
            Some(mut helpers_locked) => {
                let before = helpers_locked.len();
                helpers_locked.retain(|helper| match helper.helper_origin() {
                    Some(o) if o == origin => false,
                    _ => true,
                });
                if helpers_locked.len() != before {}
            }
        }
    }

    pub fn clear_helpers(&self) {
        match self.helpers.try_lock_for(Duration::from_secs(10)) {
            None => {}
            Some(mut helpers_locked) => {
                helpers_locked.clear();
            }
        }
    }

    pub async fn add_actors_from_script_path(
        &mut self,
        actors_script_path: String,
    ) -> Result<(), ProductOSError> {
        let actors_script_raw = fs::read_to_string(&actors_script_path).map_err(|e| {
            let reason = match e.kind() {
                std::io::ErrorKind::NotFound => "file_missing",
                std::io::ErrorKind::PermissionDenied => "permission_denied",
                _ => "read_failed",
            };
            events::actor_script_load(&self.log_trace, false, "read", reason, 0);
            ProductOSError::GenericError(format!(
                "failed to read actors script {actors_script_path}: {e}"
            ))
        })?;

        let actors_script: Vec<ActorScript> = serde_json::from_str(actors_script_raw.as_str())
            .map_err(|e| {
                events::actor_script_load(&self.log_trace, false, "decode", "invalid_json", 0);
                ProductOSError::GenericError(format!(
                    "failed to parse actors script {actors_script_path}: {e}"
                ))
            })?;

        let mut registered = 0_u64;
        for actor_script in actors_script {
            let kind = actor_script.kind.to_owned();
            self.add_actor_from_script(actor_script)
                .await
                .map_err(|e| {
                    events::actor_script_load(
                        &self.log_trace,
                        false,
                        "registration",
                        "registration_failed",
                        registered,
                    );
                    ProductOSError::GenericError(format!("failed to load actor {kind:?}: {e}"))
                })?;
            registered = registered.saturating_add(1);
        }
        events::actor_script_load(
            &self.log_trace,
            true,
            "registration",
            "load_returned",
            registered,
        );
        Ok(())
    }

    pub async fn add_actor_from_script(
        &mut self,
        script: ActorScript,
    ) -> Result<(), ProductOSError> {
        match self
            .actors
            .add_actor_by_script(script, self.key_value_store.clone())
        {
            Ok(actors) => {
                self.actors = Arc::new(actors);
                match &self.socket_connection_client_handler {
                    None => {}
                    Some(socket_handler) => {
                        match socket_handler.try_lock_for(Duration::from_secs(10)) {
                            None => {}
                            Some(mut socket_handler_locked) => {
                                let _ = socket_handler_locked
                                    .update_actors(self.actors.clone())
                                    .await;
                            }
                        }
                    }
                }

                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    pub async fn add_actor(&mut self, actor: Arc<dyn Actor>) -> Result<(), ProductOSError> {
        let actors = self.actors.add_actor(actor);

        self.actors = Arc::new(actors);

        match &self.socket_connection_client_handler {
            None => {}
            Some(socket_handler) => match socket_handler.try_lock_for(Duration::from_secs(10)) {
                None => {
                    return Err(ProductOSError::GenericError(
                        "Unable to get socket handler".to_string(),
                    ))
                }
                Some(mut socket_handler_locked) => {
                    let _ = socket_handler_locked
                        .update_actors(self.actors.clone())
                        .await;
                }
            },
        }

        Ok(())
    }

    pub async fn clear_actors(&mut self) {
        self.actors = Arc::new(Actors::new());

        match &self.socket_connection_client_handler {
            None => {}
            Some(socket_handler) => match socket_handler.try_lock_for(Duration::from_secs(10)) {
                None => {}
                Some(mut socket_handler_locked) => {
                    let _ = socket_handler_locked
                        .update_actors(self.actors.clone())
                        .await;
                }
            },
        }
    }

    pub async fn get_client_ids(&self) -> Vec<String> {
        let mut client_ids = vec![];

        for client in &self.clients {
            client_ids.push(client.get_client_id().to_owned());
        }

        client_ids
    }

    pub async fn get_window_ids(&self) -> Vec<(String, BrowserWindowStatus)> {
        let mut window_ids = vec![];

        for client in &self.clients {
            if let Ok(windows) = client.get_windows() {
                for window in windows {
                    if let Ok(status) =
                        client.get_window_status(&WindowSelect::Id(window.to_string()))
                    {
                        window_ids.push((window, status))
                    }
                }
            }
        }

        window_ids
    }

    pub async fn get_current_content(
        &self,
        window: &WindowSelect,
    ) -> Result<ResponseContent, ProductOSError> {
        for client in &self.clients {
            match client.has_window(window) {
                Ok(has_window) => {
                    if has_window {
                        return client.get_current_content(window, client.to_owned()).await;
                    }
                }
                Err(e) => return Err(e),
            }
        }

        Err(ProductOSError::GenericError(
            "Window does not exist".to_string(),
        ))
    }

    /// Lightweight URL read (get_url WS only — no DOM snapshot).
    pub async fn get_window_url(&self, window: &WindowSelect) -> Result<url::Url, ProductOSError> {
        for client in &self.clients {
            match client.has_window(window) {
                Ok(has_window) => {
                    if has_window {
                        return client.get_window_url(window).await;
                    }
                }
                Err(e) => return Err(e),
            }
        }

        Err(ProductOSError::GenericError(
            "Window does not exist".to_string(),
        ))
    }

    /// Take a screenshot without fetching DOM content first.
    pub async fn take_screenshot(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<Vec<u8>, ProductOSError> {
        for client in &self.clients {
            match client.has_window(window) {
                Ok(has_window) => {
                    if has_window {
                        return client
                            .take_screenshot(window, search, search_kind, which, behaviour)
                            .await;
                    }
                }
                Err(e) => return Err(e),
            }
        }

        Err(ProductOSError::GenericError(
            "Window does not exist".to_string(),
        ))
    }

    /// Take a screenshot and return decoded metadata (dimensions, warnings).
    pub async fn take_screenshot_capture(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<crate::screenshot::ScreenshotCapture, ProductOSError> {
        for client in &self.clients {
            match client.has_window(window) {
                Ok(has_window) => {
                    if has_window {
                        return client
                            .take_screenshot_capture(window, search, search_kind, which, behaviour)
                            .await;
                    }
                }
                Err(e) => return Err(e),
            }
        }

        Err(ProductOSError::GenericError(
            "Window does not exist".to_string(),
        ))
    }

    /// Last live URL reported by the page (`window.location.href`), without a WS round-trip.
    pub fn get_last_live_window_url(&self, window: &WindowSelect) -> Option<String> {
        for client in &self.clients {
            if client.has_window(window).ok() == Some(true) {
                if let Some(url) = client.get_last_live_window_url(window) {
                    return Some(url);
                }
            }
        }
        None
    }

    pub fn get_current_cached_content(
        &self,
        window: &WindowSelect,
    ) -> Result<ResponseContent, ProductOSError> {
        for client in &self.clients {
            match client.has_window(window) {
                Ok(has_window) => {
                    if has_window {
                        return client.get_cached_content(window);
                    }
                }
                Err(e) => return Err(e),
            }
        }

        Err(ProductOSError::GenericError(
            "Window does not exist".to_string(),
        ))
    }

    pub async fn refresh_current_cached_content(
        &self,
        window: &WindowSelect,
    ) -> Result<ResponseContent, ProductOSError> {
        for client in &self.clients {
            match client.has_window(window) {
                Ok(has_window) => {
                    if has_window {
                        return client.update_content(window, client.to_owned()).await;
                    }
                }
                Err(e) => return Err(e),
            }
        }

        Err(ProductOSError::GenericError(
            "Window does not exist".to_string(),
        ))
    }

    fn complete_download_stats_in(
        window_id: &str,
        key_value_store: &Arc<ProductOSKeyValueStore>,
        statistics: &mut serde_json::Map<String, serde_json::Value>,
        start_time: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), ProductOSError> {
        let last_download_time = chrono::Utc::now();
        let response_content_load_time = last_download_time.sub(start_time);
        let number_of_downloads = match statistics.get("number_of_downloads") {
            None => 1,
            Some(val) => match val {
                Value::Number(num) => num.as_i64().unwrap_or(0) + 1,
                _ => 1,
            },
        };
        let average_download_time = match statistics.get("average_download_time") {
            None => response_content_load_time.num_milliseconds(),
            Some(val) => match val {
                Value::Number(num) => {
                    let average_time = num.as_i64().unwrap_or(0);
                    (average_time * (number_of_downloads - 1)
                        + response_content_load_time.num_milliseconds())
                        / number_of_downloads
                }
                _ => response_content_load_time.num_milliseconds(),
            },
        };

        statistics.insert(
            "last_download_time".to_string(),
            serde_json::Value::String(last_download_time.to_string()),
        );
        statistics.insert(
            "download_time".to_string(),
            serde_json::Value::String(response_content_load_time.to_string()),
        );
        statistics.insert(
            "number_of_downloads".to_string(),
            serde_json::Value::Number(serde_json::Number::from(number_of_downloads)),
        );
        statistics.insert(
            "average_download_time".to_string(),
            serde_json::Value::Number(serde_json::Number::from(average_download_time)),
        );
        Self::update_statistics_in(key_value_store, window_id, statistics)?;
        Ok(())
    }

    fn suggested_filename_from_headers_and_url(
        headers: &std::collections::BTreeMap<String, String>,
        final_url: &Url,
    ) -> Option<String> {
        if let Some(disposition) = headers.get("content-disposition") {
            for part in disposition.split(';') {
                let trimmed = part.trim();
                if let Some((key, value)) = trimmed.split_once('=') {
                    let key = key.trim().to_ascii_lowercase();
                    if key == "filename" || key == "filename*" {
                        let value = value
                            .trim()
                            .trim_matches('"')
                            .rsplit_once("''")
                            .map(|(_, rest)| rest)
                            .unwrap_or(value.trim().trim_matches('"'));
                        if !value.is_empty() {
                            return Some(value.to_string());
                        }
                    }
                }
            }
        }

        final_url
            .path_segments()
            .and_then(|segments| segments.filter(|segment| !segment.is_empty()).last())
            .map(|segment| segment.to_string())
            .filter(|segment| !segment.is_empty())
    }

    fn build_request_client(&self) -> product_os_request::ProductOSRequestClient {
        let mut requester = product_os_request::ProductOSRequestClient::new();
        if let Some(proxy_config) = &self.proxy_config {
            let proxy_protocol = if proxy_config.network.secure {
                Protocol::HTTPS
            } else {
                Protocol::HTTP
            };
            let proxy_host = proxy_config.network.host.to_owned();
            let proxy_port = proxy_config.network.port;
            let proxy_address = format!(
                "{}:{}",
                if proxy_config.network.listen_all_interfaces {
                    "0.0.0.0"
                } else {
                    proxy_host.as_str()
                },
                proxy_port
            );
            let mut requester_setup = product_os_request::ProductOSRequester::new();
            requester_setup.set_proxy(Some((proxy_protocol, proxy_address)));
            requester.build(&requester_setup);
        }
        requester
    }

    pub fn download_runtime(&self) -> BrowserDownloadRuntime {
        BrowserDownloadRuntime {
            clients: self.clients.clone(),
            requester: self.build_request_client(),
            key_value_store: self.key_value_store.clone(),
            navigation_registry: self.navigation_registry.clone(),
            identifier: self.identifier.clone(),
        }
    }

    fn set_status_for_clients(
        clients: &[Arc<dyn BrowserClient>],
        window_id: String,
        status: BrowserWindowStatus,
    ) -> Result<(), ProductOSError> {
        let window = WindowSelect::Id(window_id);

        for client in clients {
            if client.set_window_status(&window, status.to_owned()).is_ok() {
                return Ok(());
            }
        }

        Err(ProductOSError::GenericError(
            "Unable to set status - no window available: {:?}".to_string(),
        ))
    }

    fn track_download_start_in(
        window_id: &str,
        client: &Arc<dyn BrowserClient>,
        request: &Request,
        key_value_store: &Arc<ProductOSKeyValueStore>,
        navigation_registry: &crate::automation_navigation::NavigationWindowRegistry,
    ) -> Result<serde_json::Map<String, serde_json::Value>, ProductOSError> {
        let url = request.url.to_owned();
        let url_chain_tracker_group = String::from("url_chain_tracker");
        let _ = key_value_store.group_specific_set(
            window_id,
            serde_json::to_string(&vec![url.to_string()])
                .unwrap()
                .as_str(),
            url_chain_tracker_group.as_str(),
        );

        if let Some(origin) = client.socket_origin() {
            navigation_registry.register(window_id, origin);
        }
        let mut statistics: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
        statistics.insert(
            "last_response_content".to_string(),
            serde_json::Value::String(url.to_string()),
        );
        statistics.insert(
            "action".to_string(),
            serde_json::Value::String("downloading".to_string()),
        );
        Self::update_statistics_in(key_value_store, window_id, &mut statistics)?;
        Ok(statistics)
    }

    pub async fn download_artifact(
        &self,
        window: &WindowSelect,
        request: Request,
    ) -> Result<DownloadedArtifact, ProductOSError> {
        let client = self.auto_select_browser().await?;
        self.download_runtime()
            .download_artifact_for_client(client, window, request)
            .await
    }

    pub async fn download_artifact_for_client(
        &self,
        client: Arc<dyn BrowserClient>,
        window: &WindowSelect,
        request: Request,
    ) -> Result<DownloadedArtifact, ProductOSError> {
        self.download_runtime()
            .download_artifact_for_client(client, window, request)
            .await
    }

    /// Open a local file in the selected browser window through its temporary proxy-backed origin.
    #[cfg(feature = "endpoints")]
    pub(crate) async fn open_local_file(
        &self,
        window: &WindowSelect,
        url: &url::Url,
    ) -> Result<String, ProductOSError> {
        let url = validate_local_file_url(url)?;
        let client = self.auto_select_browser().await?;
        let window_id = client.get_window_id(window)?;
        self.register_navigation_window_for_client(client.get_client_id(), &window_id);
        client.goto_url(window, &url).await?;
        Ok(window_id)
    }

    pub async fn download_content(
        &self,
        window: &WindowSelect,
        request: Request,
    ) -> Result<ResponseContent, ProductOSError> {
        #[cfg(feature = "observability-spans")]
        {
            return self.download_content_with_parent(window, request, None).await;
        }
        #[cfg(not(feature = "observability-spans"))]
        self.download_content_inner(window, request).await
    }

    /// Retrieve content under the supplied parent span without recording the URL.
    #[cfg(feature = "observability-spans")]
    pub async fn download_content_with_parent(
        &self,
        window: &WindowSelect,
        request: Request,
        parent: Option<&product_os_log_trace::spans::SpanContext>,
    ) -> Result<ResponseContent, ProductOSError> {
        observability::observe(&self.span_trace, &observability::DOWNLOAD, parent,
            self.download_content_inner(window, request)).await
    }

    async fn download_content_inner(
        &self,
        window: &WindowSelect,
        request: Request,
    ) -> Result<ResponseContent, ProductOSError> {
        let _downloader_identifier = self.identifier.to_owned();

        match self.auto_select_browser().await {
            Ok(client) => {
                let window_id = client.get_window_id(window)?;

                let key_value_store = self.key_value_store.to_owned();

                // Establish current time
                let start_time = chrono::Utc::now();

                // Define URL browsing
                let url = request.url.to_owned();
                let url_chain_tracker_group = String::from("url_chain_tracker");
                let _ = key_value_store.group_specific_set(
                    window_id.as_str(),
                    serde_json::to_string(&vec![url.to_string()])
                        .unwrap()
                        .as_str(),
                    url_chain_tracker_group.as_str(),
                );

                if let Some(origin) = client.socket_origin() {
                    self.navigation_registry
                        .register(window_id.as_str(), origin);
                }
                let mut statistics: serde_json::Map<String, serde_json::Value> =
                    serde_json::Map::new();
                statistics.insert(
                    "last_response_content".to_string(),
                    serde_json::Value::String(url.to_string()),
                );
                statistics.insert(
                    "action".to_string(),
                    serde_json::Value::String("downloading".to_string()),
                );
                self.update_statistics(window_id.as_str(), &mut statistics)?;

                // Perform a Content Type check if content type matchers are enabled
                match &self.proxy_config {
                    None => {}
                    Some(proxy_config) => {
                        if self.config.head_check {
                            let proxy_protocol = if proxy_config.network.secure {
                                Protocol::HTTPS
                            } else {
                                Protocol::HTTP
                            };
                            let proxy_host = proxy_config.network.host.to_owned();
                            let proxy_port = proxy_config.network.port;
                            let proxy_address = format!(
                                "{}:{}",
                                if proxy_config.network.listen_all_interfaces {
                                    "0.0.0.0"
                                } else {
                                    proxy_host.as_str()
                                },
                                proxy_port
                            );

                            let mut head_requester =
                                product_os_request::ProductOSRequestClient::new();
                            let mut head_requester_setup =
                                product_os_request::ProductOSRequester::new();
                            head_requester_setup
                                .set_proxy(Some((proxy_protocol, proxy_address.to_string())));
                            head_requester.build(&head_requester_setup);

                            let document_matcher =
                                Regex::new(self.config.document_matcher.as_str()).unwrap();
                            let head_request = head_requester
                                .new_request(product_os_request::Method::HEAD, url.as_str());
                            match head_requester.request(head_request).await {
                                Ok(response) => {
                                    let headers = response.try_get_headers().unwrap_or_default();

                                    // Check by content type whether to continue
                                    match headers.get("content-type") {
                                        None => {}
                                        Some(content_type) => {
                                            if document_matcher
                                                .find(content_type.as_str())
                                                .is_none()
                                            {
                                                let url_status_tracker_group =
                                                    String::from("url_status_tracker");

                                                let _ = self.key_value_store.group_specific_set(
                                                    url.as_str(),
                                                    serde_json::to_string(&998).unwrap().as_str(),
                                                    url_status_tracker_group.as_str(),
                                                );

                                                match self.set_status(
                                                    window_id.to_owned(),
                                                    BrowserWindowStatus::Idle,
                                                ) {
                                                    Ok(_) => {}
                                                    Err(e) => return Err(e),
                                                }

                                                return Err(ProductOSError::GenericError("Skipping download of URL due to head content type".to_string()));
                                            } else {
                                            }
                                        }
                                    }
                                }
                                Err(_e) => {}
                            }
                        }
                    }
                }

                // Obtain the response content and take actions based on instructions
                match client
                    .download_content(window, request.to_owned(), client.to_owned())
                    .await
                {
                    Ok(mut response_content) => {
                        response_content.set_client(client.to_owned());
                        response_content.set_request_start(start_time);

                        let last_download_time = chrono::Utc::now();
                        let response_content_load_time = last_download_time.sub(start_time);
                        let number_of_downloads = match statistics.get("number_of_downloads") {
                            None => 1,
                            Some(val) => match val {
                                Value::Number(num) => {
                                    let number_of_downloads = num.as_i64().unwrap();
                                    number_of_downloads + 1
                                }
                                _ => 1,
                            },
                        };
                        let average_download_time = match statistics.get("average_download_time") {
                            None => response_content_load_time.num_milliseconds(),
                            Some(val) => match val {
                                Value::Number(num) => {
                                    let average_time = num.as_i64().unwrap();
                                    (average_time * (number_of_downloads - 1)
                                        + response_content_load_time.num_milliseconds())
                                        / number_of_downloads
                                }
                                _ => response_content_load_time.num_milliseconds(),
                            },
                        };

                        let mut statistics: serde_json::Map<String, serde_json::Value> =
                            serde_json::Map::new();
                        statistics.insert(
                            "last_download_time".to_string(),
                            serde_json::Value::String(last_download_time.to_string()),
                        );
                        statistics.insert(
                            "download_time".to_string(),
                            serde_json::Value::String(response_content_load_time.to_string()),
                        );
                        statistics.insert(
                            "number_of_downloads".to_string(),
                            serde_json::Value::Number(serde_json::Number::from(
                                number_of_downloads,
                            )),
                        );
                        statistics.insert(
                            "average_download_time".to_string(),
                            serde_json::Value::Number(serde_json::Number::from(
                                average_download_time,
                            )),
                        );
                        self.update_statistics(window_id.as_str(), &mut statistics)?;

                        match self.set_status(window_id.to_owned(), BrowserWindowStatus::Idle) {
                            Ok(_) => {}
                            Err(e) => return Err(e),
                        }

                        Ok(response_content)
                    }
                    Err(e) => {
                        match self.set_status(window_id.to_owned(), BrowserWindowStatus::Idle) {
                            Ok(_) => {}
                            Err(e) => return Err(e),
                        }

                        Err(e)
                    }
                }
            }
            Err(e) => Err(e),
        }
    }

    pub async fn validate_response_content(
        &mut self,
        mut response_content: ResponseContent,
    ) -> Result<bool, ProductOSError> {
        let _downloader_identifier = self.identifier.to_owned();
        let window_id = response_content.get_window_id().to_string();
        let last_download_time = response_content.get_request_start();

        let key_value_store = self.key_value_store.to_owned();

        let request = response_content.get_request().to_owned();

        let url = request.url.to_owned();
        let url_status_tracker_group = "url_status_tracker";

        match key_value_store.group_specific_get(url.as_str(), url_status_tracker_group) {
            Ok(status_string) => {
                let status_code: StatusCode =
                    StatusCode::from_u16(serde_json::from_str(status_string.as_str()).unwrap())
                        .unwrap();

                match status_code {
                    StatusCode::TOO_MANY_REQUESTS
                    | StatusCode::SERVICE_UNAVAILABLE
                    | StatusCode::GATEWAY_TIMEOUT => {
                        match self.set_status(window_id.to_owned(), BrowserWindowStatus::Idle) {
                            Ok(_) => {}
                            Err(e) => return Err(e),
                        }

                        return match self
                            .handle_download_error(
                                window_id.to_owned(),
                                status_code,
                                request.to_owned(),
                                String::from("Problem with service"),
                            )
                            .await
                        {
                            Ok(_) => Ok(false),
                            Err(e) => Err(e),
                        };
                        // throw new TooManyRequestsException(status)
                    }
                    StatusCode::NOT_FOUND => {
                        // ScoringEngine.resetScore(Tools.urlToIdentifier(url), Configuration.IGNORE, visits)
                        // getPageClassifyRouter ! ClassifyPage(url, MiscellaneousCategory())
                        match self.set_status(window_id.to_owned(), BrowserWindowStatus::Idle) {
                            Ok(_) => {}
                            Err(e) => return Err(e),
                        }

                        return match self
                            .handle_download_error(
                                window_id.to_owned(),
                                status_code,
                                request.to_owned(),
                                String::from("Not found"),
                            )
                            .await
                        {
                            Ok(_) => Ok(false),
                            Err(e) => Err(e),
                        };
                        // throw new PageNotFoundException(status)
                    }
                    _ => {
                        let status_number = status_code.as_u16();

                        if (200..=499).contains(&status_number) {
                            let raw_html = match response_content.raw_content() {
                                Ok(html) => html,
                                Err(_) => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "Failed to get raw response content data",
                                    )))
                                }
                            };

                            let response_content_length = raw_html.len();

                            let last_parsing_time = chrono::Utc::now();
                            let _response_content_parsing_time =
                                last_parsing_time.sub(last_download_time);

                            match self
                                .set_status(window_id.to_owned(), BrowserWindowStatus::Parsing)
                            {
                                Ok(_) => {}
                                Err(e) => return Err(e),
                            }

                            let mut statistics: serde_json::Map<String, serde_json::Value> =
                                serde_json::Map::new();
                            statistics.insert(
                                "download_size".to_string(),
                                serde_json::Value::Number(serde_json::Number::from(
                                    response_content_length,
                                )),
                            );
                            statistics.insert(
                                "response_content_status".to_string(),
                                serde_json::Value::Number(serde_json::Number::from(status_number)),
                            );
                            statistics.insert(
                                "last_parsing_time".to_string(),
                                serde_json::Value::String(last_parsing_time.to_string()),
                            );
                            statistics.insert(
                                "action".to_string(),
                                serde_json::Value::String("parsing".to_string()),
                            );
                            self.update_statistics(window_id.as_str(), &mut statistics)?;

                            // Perform further error handling and adjustment throttling
                            if raw_html.contains("Gateway Timeout") {
                                match self
                                    .set_status(window_id.to_owned(), BrowserWindowStatus::Idle)
                                {
                                    Ok(_) => {}
                                    Err(e) => return Err(e),
                                }

                                let _ = self
                                    .handle_download_error(
                                        window_id.to_owned(),
                                        StatusCode::GATEWAY_TIMEOUT,
                                        request.to_owned(),
                                        String::from("Gateway Timeout"),
                                    )
                                    .await;
                                // throw new TooManyRequestsException(504)
                            }
                            // Start with is valid
                            for actor in self.actors.get_actors() {
                                match actor
                                    .check_response_content_valid(&request, &mut response_content)
                                    .await
                                {
                                    Ok(_) => {}
                                    Err(e) => {
                                        return Err(e);
                                    }
                                }
                            }
                            match self.set_status(window_id.to_owned(), BrowserWindowStatus::Idle) {
                                Ok(_) => {}
                                Err(e) => return Err(e),
                            }

                            Ok(true)
                        } else {
                            // throw new PageProcessException(status)
                            return match self
                                .handle_download_error(
                                    window_id,
                                    status_code,
                                    request.to_owned(),
                                    String::from("Status is abnormal"),
                                )
                                .await
                            {
                                Ok(_) => Ok(false),
                                Err(e) => Err(e),
                            };
                        }
                    }
                }
            }
            Err(_e) => match self.set_status(window_id.to_owned(), BrowserWindowStatus::Idle) {
                Ok(_) => Ok(false),
                Err(e) => Err(ProductOSError::GenericError(format!("{}", e))),
            },
        }
    }

    pub async fn act_with_predefined_actor_on_response_content(
        &mut self,
        actor_identifier: &str,
        window_select: &WindowSelect,
        memory: &mut ActionMemory,
    ) -> Result<Option<Action>, ProductOSError> {
        #[cfg(feature = "observability-spans")]
        {
            let trace = self.span_trace.clone();
            return observability::observe(&trace, &observability::ACTION, None,
                self.act_with_predefined_actor_inner(actor_identifier, window_select, memory)).await;
        }
        #[cfg(not(feature = "observability-spans"))]
        self.act_with_predefined_actor_inner(actor_identifier, window_select, memory).await
    }

    async fn act_with_predefined_actor_inner(
        &mut self,
        actor_identifier: &str,
        window_select: &WindowSelect,
        memory: &mut ActionMemory,
    ) -> Result<Option<Action>, ProductOSError> {
        let mut response_content = match self.get_current_content(window_select).await {
            Ok(content) => content,
            Err(e) => return Err(e),
        };

        match self.actors.get_actor_by_identifier(actor_identifier) {
            Ok(actor) => {
                actor
                    .act_on_response_content(&mut response_content, memory, &None)
                    .await
            }
            Err(e) => Err(e),
        }
    }

    pub async fn act_with_actor_on_response_content(
        &mut self,
        actor: Arc<dyn Actor>,
        window_select: &WindowSelect,
        memory: &mut ActionMemory,
    ) -> Result<Option<Action>, ProductOSError> {
        #[cfg(feature = "observability-spans")]
        {
            return self.act_with_actor_and_parent(actor, window_select, memory, None).await;
        }
        #[cfg(not(feature = "observability-spans"))]
        self.act_with_actor_inner(actor, window_select, memory).await
    }

    /// Execute an actor under an explicitly supplied parent span.
    #[cfg(feature = "observability-spans")]
    pub async fn act_with_actor_and_parent(
        &mut self,
        actor: Arc<dyn Actor>,
        window_select: &WindowSelect,
        memory: &mut ActionMemory,
        parent: Option<&product_os_log_trace::spans::SpanContext>,
    ) -> Result<Option<Action>, ProductOSError> {
        let trace = self.span_trace.clone();
        observability::observe(&trace, &observability::ACTION, parent,
            self.act_with_actor_inner(actor, window_select, memory)).await
    }

    async fn act_with_actor_inner(
        &mut self,
        actor: Arc<dyn Actor>,
        window_select: &WindowSelect,
        memory: &mut ActionMemory,
    ) -> Result<Option<Action>, ProductOSError> {
        let mut response_content = match self.get_current_content(window_select).await {
            Ok(content) => content,
            Err(e) => return Err(e),
        };

        actor
            .act_on_response_content(&mut response_content, memory, &None)
            .await
    }

    pub async fn act_on_cached_response_content(
        &mut self,
        actor_identifier: &str,
        window_select: &WindowSelect,
        memory: &mut ActionMemory,
    ) -> Result<Option<Action>, ProductOSError> {
        #[cfg(feature = "observability-spans")]
        {
            let trace = self.span_trace.clone();
            return observability::observe(&trace, &observability::ACTION, None,
                self.act_on_cached_response_content_inner(actor_identifier, window_select, memory)).await;
        }
        #[cfg(not(feature = "observability-spans"))]
        self.act_on_cached_response_content_inner(actor_identifier, window_select, memory).await
    }

    async fn act_on_cached_response_content_inner(
        &mut self,
        actor_identifier: &str,
        window_select: &WindowSelect,
        memory: &mut ActionMemory,
    ) -> Result<Option<Action>, ProductOSError> {
        let mut response_content = match self.get_current_cached_content(window_select) {
            Ok(content) => content,
            Err(e) => return Err(e),
        };

        match self.actors.get_actor_by_identifier(actor_identifier) {
            Ok(actor) => {
                actor
                    .act_on_response_content(&mut response_content, memory, &None)
                    .await
            }
            Err(e) => Err(e),
        }
    }

    pub async fn all_actors_act_on_response_content(
        &mut self,
        response_content: &mut ResponseContent,
        memory: &mut ActionMemory,
    ) -> Result<(), ProductOSError> {
        #[cfg(feature = "observability-spans")]
        {
            let trace = self.span_trace.clone();
            return observability::observe(&trace, &observability::ACTION, None,
                self.all_actors_act_on_response_content_inner(response_content, memory)).await;
        }
        #[cfg(not(feature = "observability-spans"))]
        self.all_actors_act_on_response_content_inner(response_content, memory).await
    }

    async fn all_actors_act_on_response_content_inner(
        &mut self,
        response_content: &mut ResponseContent,
        memory: &mut ActionMemory,
    ) -> Result<(), ProductOSError> {
        let _downloader_identifier = self.identifier.to_owned();
        let window_id = response_content.get_window_id().to_string();

        match self.set_status(window_id.to_owned(), BrowserWindowStatus::Processing) {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        let mut statistics: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
        statistics.insert(
            "action".to_string(),
            serde_json::Value::String("processing".to_string()),
        );
        self.update_statistics(window_id.as_str(), &mut statistics)?;

        // let response_content_hash = product_os_security::create_string_hash(raw_html.to_owned());
        let url = response_content.get_request().url.to_string();
        let _url_hash = product_os_security::create_string_hash_hex(url.as_str());

        for actor in self.actors.get_actors() {
            match actor
                .act_on_response_content(response_content, memory, &None)
                .await
            {
                Ok(_) => {}
                Err(e) => return Err(e),
            }
        }

        self.set_status(window_id.to_owned(), BrowserWindowStatus::Idle)?;

        Ok(())
    }

    async fn auto_select_browser(&self) -> Result<Arc<dyn BrowserClient>, ProductOSError> {
        let mut retry_counter = 0;

        loop {
            for client in &self.clients {
                match client.get_window_status(&WindowSelect::Visible) {
                    Ok(status) => {
                        if status == BrowserWindowStatus::Idle {
                            return Ok(client.to_owned());
                        } else {
                        }
                    }
                    Err(e) => return Err(e),
                }
            }

            if retry_counter < self.config.busy_retry {
                retry_counter += 1;
                tokio::time::sleep(core::time::Duration::from_millis(
                    u64::try_from(self.config.busy_wait).unwrap(),
                ))
                .await;
            } else {
                return Err(ProductOSError::GenericError(
                    "All browsers busy".to_string(),
                ));
            }
        }
    }

    fn load_statistics_in(
        key_value_store: &Arc<ProductOSKeyValueStore>,
        window_id: &str,
    ) -> Result<serde_json::Map<String, serde_json::Value>, ProductOSError> {
        let downloader_statistics_group = DOWNLOADER_STATISTICS.to_string();
        Ok(
            match key_value_store
                .group_specific_get(window_id, downloader_statistics_group.to_owned().as_str())
            {
                Ok(stats) => {
                    if stats.trim().is_empty() {
                        serde_json::Map::new()
                    } else {
                        let statistics: serde_json::Map<String, serde_json::Value> =
                            match serde_json::from_str(stats.as_str()) {
                                Ok(value) => value,
                                Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                            };

                        statistics
                    }
                }
                Err(_) => serde_json::Map::new(),
            },
        )
    }

    fn save_statistics_in(
        key_value_store: &Arc<ProductOSKeyValueStore>,
        window_id: &str,
        statistics: serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), ProductOSError> {
        let downloader_statistics_group = DOWNLOADER_STATISTICS.to_string();
        match key_value_store.group_specific_set(
            window_id,
            serde_json::to_string(&statistics).unwrap().as_str(),
            downloader_statistics_group.as_str(),
        ) {
            Ok(_) => Ok(()),
            Err(e) => Err(ProductOSError::GenericError(e.to_string())),
        }
    }

    fn update_statistics(
        &self,
        window_id: &str,
        additional_statistics: &mut serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), ProductOSError> {
        Self::update_statistics_in(&self.key_value_store, window_id, additional_statistics)
    }

    fn update_statistics_in(
        key_value_store: &Arc<ProductOSKeyValueStore>,
        window_id: &str,
        additional_statistics: &mut serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), ProductOSError> {
        let mut current_statistics = Self::load_statistics_in(key_value_store, window_id)?;
        current_statistics.append(additional_statistics);
        Self::save_statistics_in(key_value_store, window_id, current_statistics)
    }

    /**
     * Obtain the ID of the client browser
     *
     * @return
     */
    pub fn id(&self) -> String {
        self.identifier.to_owned()
    }

    async fn handle_download_error(
        &mut self,
        window_id: String,
        status_code: StatusCode,
        request: Request,
        error: String,
    ) -> Result<(), ProductOSError> {
        let _ = self.set_status(window_id.to_owned(), BrowserWindowStatus::Idle);

        match status_code {
            StatusCode::TOO_MANY_REQUESTS
            | StatusCode::SERVICE_UNAVAILABLE
            | StatusCode::GATEWAY_TIMEOUT => {
                let error = format!(
                    "Handling error: Status code {} for browser {} for url {} - error: {}",
                    status_code, window_id, request.url, error
                );
                // throw new TooManyRequestsException(status)
                // client_unlocked.set_status(BrowserStatus::Idle);

                Err(ProductOSError::GenericError(error))
            }
            StatusCode::NOT_FOUND => {
                let error = format!(
                    "Handling error: Status code {} for browser {} for url {} - error: {}",
                    status_code, window_id, request.url, error
                );
                // throw new PageNotFoundException(status)
                // client_unlocked.set_status(BrowserStatus::Idle);

                Err(ProductOSError::GenericError(error))
            }
            _ => {
                let error = format!(
                    "Handling generic error for browser {} for url {} - error: {}",
                    window_id, request.url, error
                );
                // client_unlocked.set_status(BrowserStatus::Idle);

                Err(ProductOSError::GenericError(error))
            }
        }
    }
}

impl BrowserDownloadRuntime {
    pub async fn download_artifact_for_client(
        &self,
        client: Arc<dyn BrowserClient>,
        window: &WindowSelect,
        request: Request,
    ) -> Result<DownloadedArtifact, ProductOSError> {
        let _downloader_identifier = self.identifier.to_owned();
        let window_id = client.get_window_id(window)?;
        let start_time = chrono::Utc::now();
        let mut statistics = ProductOSBrowser::track_download_start_in(
            window_id.as_str(),
            &client,
            &request,
            &self.key_value_store,
            &self.navigation_registry,
        )?;
        let _ = ProductOSBrowser::set_status_for_clients(
            &self.clients,
            window_id.to_owned(),
            BrowserWindowStatus::Downloading,
        );

        let mut raw_request = self
            .requester
            .new_request(request.method.clone(), request.url.as_str());
        if !request.headers.is_empty() {
            raw_request.add_headers(
                request
                    .headers
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
                false,
            );
        }

        match self.requester.request(raw_request).await {
            Ok(response) => {
                let status_code = response.status_code();
                let headers = response.try_get_headers().unwrap_or_default();
                let final_url = Url::parse(response.response_url())
                    .map_err(|e| ProductOSError::GenericError(format!("{e}")))?;
                let content_type = headers.get("content-type").cloned();
                let suggested_filename =
                    ProductOSBrowser::suggested_filename_from_headers_and_url(&headers, &final_url);
                let bytes = self
                    .requester
                    .bytes(response)
                    .await
                    .map_err(|e| ProductOSError::GenericError(e.to_string()))?
                    .to_vec();

                ProductOSBrowser::complete_download_stats_in(
                    window_id.as_str(),
                    &self.key_value_store,
                    &mut statistics,
                    start_time,
                )?;
                let _ = ProductOSBrowser::set_status_for_clients(
                    &self.clients,
                    window_id.to_owned(),
                    BrowserWindowStatus::Idle,
                );

                Ok(DownloadedArtifact {
                    final_url,
                    status_code,
                    headers,
                    content_type,
                    bytes,
                    suggested_filename,
                })
            }
            Err(e) => {
                let _ = ProductOSBrowser::set_status_for_clients(
                    &self.clients,
                    window_id.to_owned(),
                    BrowserWindowStatus::Idle,
                );
                Err(ProductOSError::GenericError(e.to_string()))
            }
        }
    }
}

#[async_trait]
impl Service for ProductOSBrowser {
    async fn register(&self, _service: Arc<dyn Service>) -> RegistryService {
        RegistryService {
            identifier: String::new(),
            key: String::new(),
            kind: String::new(),
            active: false,
            enabled: false,
            created_at: 0,
            updated_at: 0,
            service: None,
            service_mut: None,
        }
    }

    async fn register_mut(&self, service: Arc<Mutex<dyn Service>>) -> RegistryService {
        RegistryService {
            identifier: "Browser".to_string(),
            key: self.key.to_string(),
            kind: "Browser".to_string(),
            active: false,
            enabled: false,
            created_at: Default::default(),
            updated_at: Default::default(),
            service: None,
            service_mut: Some(service),
        }
    }

    fn identifier(&self) -> String {
        "Browser".to_string()
    }

    fn key(&self) -> String {
        self.key.to_owned()
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn is_active(&self) -> bool {
        self.active
    }

    async fn status(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn init_service(&self) -> Result<(), ()> {
        Err(())
    }

    async fn start(&self) -> Result<(), ()> {
        Err(())
    }

    async fn stop(&self) -> Result<(), ()> {
        Err(())
    }

    async fn restart(&self) -> Result<(), ()> {
        Err(())
    }

    async fn init_service_mut(&mut self) -> Result<(), ()> {
        match &self.proxy {
            None => {}
            Some(proxy_locked) => {
                let proxy_unlocked = proxy_locked.try_lock_for(core::time::Duration::new(10, 0));
                match proxy_unlocked {
                    None => (),
                    Some(mut proxy) => if let Ok(_) = proxy.start_mut().await {},
                }
            }
        };

        let _ = self.init_browser().await;

        Ok(())
    }

    async fn start_mut(&mut self) -> Result<(), ()> {
        match self.config.auto_start {
            true => match self.start_all_clients().await {
                Ok(_) => Ok(()),
                Err(_) => Err(()),
            },
            false => Ok(()),
        }
    }

    async fn stop_mut(&mut self) -> Result<(), ()> {
        Err(())
    }

    async fn restart_mut(&mut self) -> Result<(), ()> {
        Err(())
    }
}

#[cfg(feature = "endpoints")]
#[async_trait]
impl Feature for ProductOSBrowser {
    async fn register(
        &self,
        _feature: Arc<dyn Feature>,
        _base_path: String,
        _router: &mut product_os_router::ProductOSRouter,
    ) -> RegistryFeature {
        RegistryFeature {
            identifier: String::new(),
            paths: vec![],
            feature: None,
            feature_mut: None,
        }
    }

    async fn register_mut(
        &self,
        feature: Arc<Mutex<dyn Feature>>,
        base_path: String,
        router: &mut product_os_router::ProductOSRouter,
    ) -> RegistryFeature {
        browser_handler::browser_handler_mut(base_path.to_owned(), router, feature.to_owned());

        let path_string = match base_path.as_str() {
            "" => "/*fallback_path".to_string(),
            _ => base_path.to_owned(),
        };

        RegistryFeature {
            identifier: "Browser".to_string(),
            paths: vec![path_string],
            feature: None,
            feature_mut: Some(feature),
        }
    }

    fn identifier(&self) -> String {
        "Browser".to_string()
    }

    async fn request(&self, action: &What, input: &Option<Value>, semver: &str) -> Response<Body> {
        browser_handler::browser_input_output(self, action, input, semver).await
    }

    async fn request_mut(
        &mut self,
        action: &What,
        input: &Option<Value>,
        semver: &str,
    ) -> Response<Body> {
        browser_handler::browser_mut_input_output(self, action, input, semver).await
    }
}

#[cfg(all(test, feature = "memory"))]
mod download_runtime_tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::thread;

    use super::*;

    #[tokio::test]
    async fn diagnostic_actor_script_load_reports_read_decode_and_completion() {
        use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
        use std::sync::Mutex;

        #[derive(Default)]
        struct Capture(Mutex<Vec<(String, String, String, u64)>>);
        impl EventHook for Capture {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                if event
                    .descriptor
                    .code
                    .as_str()
                    .contains("actor_script.load_")
                {
                    let mut reason = String::new();
                    let mut explanation = String::new();
                    let mut count = 0;
                    for field in event.fields {
                        match (field.key, field.value) {
                            ("reason", FieldValue::Code(value)) => reason = value.into(),
                            ("explanation", FieldValue::Explanation(value)) => {
                                explanation = value.as_str().into()
                            }
                            ("actors_registered", FieldValue::Count(value)) => count = value,
                            _ => {}
                        }
                    }
                    self.0.lock().unwrap().push((
                        event.descriptor.code.as_str().into(),
                        reason,
                        explanation,
                        count,
                    ));
                }
                Ok(())
            }
        }
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let mut config = crate::config::Browser::default();
        config.mode = crate::config::BrowserMode::Custom;
        let mut browser = ProductOSBrowser::new_with_log_trace(
            "actor-script-test".into(),
            None,
            config,
            None,
            None,
            trace,
        )
        .unwrap();
        struct TestDirectory(std::path::PathBuf);
        impl Drop for TestDirectory {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let directory = std::env::temp_dir().join(format!(
            "PRIVATE_actor_script_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        fs::create_dir(&directory).unwrap();
        let directory = TestDirectory(directory);
        let path = directory.0.join("actors.json");
        let path_text = path.to_string_lossy().into_owned();
        assert!(browser
            .add_actors_from_script_path(path_text.clone())
            .await
            .is_err());
        fs::write(&path, b"PRIVATE_invalid_json").unwrap();
        assert!(browser
            .add_actors_from_script_path(path_text.clone())
            .await
            .is_err());
        fs::write(&path, b"[]").unwrap();
        assert!(browser.add_actors_from_script_path(path_text).await.is_ok());
        let valid = ActorScript::default();
        let mut invalid = ActorScript::default();
        invalid.kind = "PRIVATE_UNKNOWN_KIND".into();
        fs::write(&path, serde_json::to_vec(&[valid, invalid]).unwrap()).unwrap();
        assert!(browser
            .add_actors_from_script_path(path.to_string_lossy().into_owned())
            .await
            .is_err());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 4);
        assert_eq!(records[0].1, "file_missing");
        assert_eq!(records[1].1, "invalid_json");
        assert_eq!(records[2].1, "load_returned");
        assert!(records[2].0.ends_with("load_completed"));
        assert_eq!(records[3].1, "registration_failed");
        assert_eq!(records[3].3, 1);
        assert!(records
            .iter()
            .all(|(_, _, explanation, _)| !explanation.contains("PRIVATE_")));
    }

    #[tokio::test]
    async fn direct_artifact_download_preserves_image_bytes_without_canvas() {
        let expected = b"\x89PNG\r\n\x1a\noriginal-image-bytes".to_vec();
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind image server");
        let address = listener.local_addr().expect("image server address");
        let response_bytes = expected.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("image request");
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request).expect("read image request");
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nContent-Disposition: inline; filename=photo.png\r\nConnection: close\r\n\r\n",
                response_bytes.len()
            );
            stream
                .write_all(response.as_bytes())
                .expect("write headers");
            stream
                .write_all(&response_bytes)
                .expect("write image bytes");
        });

        let mut config = crate::config::Browser::default();
        config.mode = crate::config::BrowserMode::Custom;
        let mut browser =
            ProductOSBrowser::new("direct-download-test".into(), None, config, None, None)
                .expect("browser runtime");
        let client: Arc<dyn BrowserClient> =
            Arc::new(crate::client::test_client::TestBrowserClient);
        browser.register_client(client.clone());

        let mut request = Request::new();
        request.url = Url::parse(&format!("http://{address}/photo.png")).expect("image URL");
        request.method = Method::GET;
        let artifact = browser
            .download_artifact_for_client(client, &WindowSelect::Visible, request)
            .await
            .expect("direct image download");

        server.join().expect("image server joined");
        assert_eq!(artifact.content_type.as_deref(), Some("image/png"));
        assert_eq!(artifact.suggested_filename.as_deref(), Some("photo.png"));
        assert_eq!(artifact.bytes, expected);
    }
}
