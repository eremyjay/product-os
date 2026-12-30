use std::collections::HashMap;
use std::fs;

use async_trait::async_trait;
use product_os_request::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;

use product_os_server::RequestData;
use product_os_server::Response;

use crate::actor::actors::Actors;
use crate::automation_attribution::{
    is_masked_route_segment, looks_like_client_route_path, referer_matches_login_handoff,
    referer_matches_ws_route, resolve_ws_route_segment, route_token_from_uri, WS_ROUTE_PREFIX,
};
use crate::automation_csp::{
    apply_automation_csp_relaxation_with_sources, escape_inline_script_body,
    helper_id_to_script_name, parse_automation_worker_mode, should_inline_automation_scripts,
    should_relax_csp_for_automation, should_skip_automation_html_injection, AutomationWorkerMode,
};
use crate::automation_injection::{
    inject_automation_script_tag, looks_like_html_document, AutomationInjectionPlacement,
};
use crate::automation_navigation::{
    propagate_window_id_on_redirect, register_window_if_attributed, window_id_from_referer,
    window_id_from_request, NavigationWindowRegistry,
};
use crate::config::{Browser, BOOTSTRAP_HOST, LOGIN_HOST};
use crate::script_masking::{apply_identifier_masking, discover_automation_identifiers};
use crate::BrowserHelper;
use parking_lot::Mutex;
use product_os_random::RandomGenerator;
use product_os_server::BeforeResult;
use product_os_router::BodyBytes;
use product_os_store::ProductOSKeyValueStore;
use product_os_utilities::ProductOSError;
use regex::Regex;

const VARIABLE_CHARACTERS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
/// First character of a masked `window.*` property must be a valid JS identifier start.
const MASKED_IDENTIFIER_FIRST_CHAR: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_";
const VARIABLE_MIN_LENGTH: usize = 10;
const VARIABLE_MAX_LENGTH: usize = 24;

fn bootstrap_route_diagnostics_enabled() -> bool {
    std::env::var("PRODUCT_OS_BROWSER_STARTUP_DIAGNOSTICS").is_ok_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

fn automation_injection_diagnostics_enabled() -> bool {
    std::env::var("PRODUCT_OS_BROWSER_AUTOMATION_INJECTION_DIAGNOSTICS").is_ok_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

/// Keep diagnostic origins useful while excluding URL paths, query strings, and fragments.
#[cfg(test)]
fn safe_request_origin(uri: &Uri) -> String {
    match (uri.scheme_str(), uri.host()) {
        (Some(scheme), Some(host)) => match uri.port_u16() {
            Some(port) => format!("{scheme}://{host}:{port}"),
            None => format!("{scheme}://{host}"),
        },
        _ => "unknown".to_string(),
    }
}

/// Automation tags are HTML. Chrome does not reliably include `Sec-Fetch-Dest`
/// for every proxied subresource, so header-based document detection alone can
/// mistake a JavaScript bundle for a page and corrupt it with an injected tag.
fn should_inject_into_response_body(bootstrap_page: bool, contents: &str) -> bool {
    bootstrap_page || looks_like_html_document(contents)
}

fn masked_js_identifier() -> String {
    let len =
        RandomGenerator::get_simple_random_usize_one_time(VARIABLE_MIN_LENGTH, VARIABLE_MAX_LENGTH);
    let mut value = RandomGenerator::get_simple_random_from_characters_one_time(
        1,
        MASKED_IDENTIFIER_FIRST_CHAR,
    );
    if len > 1 {
        value.push_str(
            RandomGenerator::get_simple_random_from_characters_one_time(
                len - 1,
                VARIABLE_CHARACTERS,
            )
            .as_str(),
        );
    }
    value
}

#[derive(Debug, PartialEq, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
enum BrowserScriptKind {
    AutomationHelpers,
    AutomationProxyHandler,
    AutomationIframeHandler,
    AutomationWorkerBridge,
    SharedWorkerHelper,
    EventHelper,
    ElementHelper,
    NavigatorHelper,
    WindowHelper,
    WebglHelper,
    CanvasAudioHelper,
    PageSnapshot,
    ScreenshotHelper,
}

impl BrowserScriptKind {
    pub fn from_str(string: &str) -> Result<Self, ProductOSError> {
        match string {
            "automation_helpers" => Ok(BrowserScriptKind::AutomationHelpers),
            "automation_proxy_handler" => Ok(BrowserScriptKind::AutomationProxyHandler),
            "automation_iframe_handler" => Ok(BrowserScriptKind::AutomationIframeHandler),
            "automation_worker_bridge" => Ok(BrowserScriptKind::AutomationWorkerBridge),
            "shared_worker_helper" => Ok(BrowserScriptKind::SharedWorkerHelper),
            "event_helper" => Ok(BrowserScriptKind::EventHelper),
            "element_helper" => Ok(BrowserScriptKind::ElementHelper),
            "navigator_helper" => Ok(BrowserScriptKind::NavigatorHelper),
            "navigator_helper_v2" | "navigator_helper_legacy" => {
                Ok(BrowserScriptKind::NavigatorHelper)
            }
            "window_helper" => Ok(BrowserScriptKind::WindowHelper),
            "webgl_helper" => Ok(BrowserScriptKind::WebglHelper),
            "canvas_audio_helper" => Ok(BrowserScriptKind::CanvasAudioHelper),
            "page_snapshot" => Ok(BrowserScriptKind::PageSnapshot),
            "screenshot_helper" => Ok(BrowserScriptKind::ScreenshotHelper),
            _ => Err(ProductOSError::GenericError(String::from(
                "Unknown script kind",
            ))),
        }
    }
}

fn scripts_enabled_from_config(config: &Browser) -> Vec<BrowserScriptKind> {
    let script_names = if config.scripts.is_empty() {
        if config.automation_scripts_explicit {
            Vec::new()
        } else {
            crate::config::default_socket_automation_scripts()
        }
    } else {
        config.scripts.clone()
    };

    let mut scripts_enabled = Vec::new();
    for script in &script_names {
        if let Ok(kind) = BrowserScriptKind::from_str(script.as_str()) {
            scripts_enabled.push(kind);
        }
    }

    if scripts_enabled.is_empty() {
        return scripts_enabled;
    }

    if !config
        .automation
        .bot_detection_features
        .stealth_script_injection
    {
        scripts_enabled.retain(|kind| !matches!(kind, BrowserScriptKind::NavigatorHelper));
        return scripts_enabled;
    }

    let has_navigator = scripts_enabled
        .iter()
        .any(|kind| matches!(kind, BrowserScriptKind::NavigatorHelper));
    if !has_navigator {
        scripts_enabled.push(BrowserScriptKind::NavigatorHelper);
    }

    scripts_enabled
}

#[derive(Clone)]
struct MaskIdentifiers {
    identifier_values: HashMap<String, String>,
    file_values: HashMap<String, String>,
    masking_filepath: String,
    identifiers_files_mapping: Vec<(String, String)>,
}

impl MaskIdentifiers {
    pub fn new(masking_enabled: bool) -> Self {
        let mut identifier_values = HashMap::new();
        let mut file_values = HashMap::new();
        let mut identifiers_files_mapping = vec![];
        let mut masking_filepath = String::from("scripts_path");

        if !masking_enabled {
            for identifier in MaskIdentifiers::identifiers() {
                identifier_values.insert(identifier.to_string(), identifier.to_string());
            }

            for file in MaskIdentifiers::files() {
                file_values.insert(file.to_string(), file.to_string());
            }
        } else {
            for identifier in MaskIdentifiers::identifiers() {
                identifier_values.insert(identifier.to_string(), masked_js_identifier());
            }

            for file in MaskIdentifiers::files() {
                file_values.insert(
                    file.to_string(),
                    RandomGenerator::get_random_from_characters_one_time(
                        12,
                        "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789",
                        &mut None::<product_os_random::RNG>,
                    ),
                );
            }

            masking_filepath = RandomGenerator::get_random_from_characters_one_time(
                12,
                "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789",
                &mut None::<product_os_random::RNG>,
            );
        }

        for (identifier, file) in MaskIdentifiers::identifiers_to_files() {
            identifiers_files_mapping.push((identifier.to_string(), file.to_string()));
        }

        Self {
            identifier_values,
            file_values,
            masking_filepath,
            identifiers_files_mapping,
        }
    }
    pub fn identifiers<'a>() -> Vec<&'a str> {
        let mut identifiers = vec![];

        identifiers.push("___makeid");
        identifiers.push("___socket_send");
        identifiers.push("___post_message");
        identifiers.push("___construct_instruction");
        identifiers.push("___construct_client_instruction");
        identifiers.push("___construct_iframe_instruction");
        identifiers.push("___get_content");
        identifiers.push("___get_element_html");
        identifiers.push("___select_which");
        identifiers.push("___act_on_iframes");
        identifiers.push("___message_queue");
        identifiers.push("___name");
        identifiers.push("___socket_instance");
        identifiers.push("___iframe_window_names");
        identifiers.push("___sleep");
        identifiers.push("___finish_processing_message");
        identifiers.push("___busy_processing");
        identifiers.push("___process_queue");
        identifiers.push("___process_action");
        identifiers.push("___send_or_queue");
        identifiers.push("___find_shadow_roots");
        identifiers.push("___search");
        identifiers.push("___search_results");
        identifiers.push("___get_coords");
        identifiers.push("___is_visible");
        identifiers.push("___iframe_window_ports");
        identifiers.push("___wait_for_response");
        identifiers.push("___is_on_screen");
        identifiers.push("___mouse_event");
        identifiers.push("___type_text");
        identifiers.push("___type_text_additive");
        identifiers.push("___report_automation_transport");
        identifiers.push("___try_socket_connect");
        identifiers.push("___socket");
        identifiers.push("___socket_alive");
        identifiers.push("___socket_endpoint");
        identifiers.push("___opened_windows");
        identifiers.push("___queue_action");
        identifiers.push("___product_os_automation_helper");
        identifiers.push("___product_os_automation_worker_bridge");
        identifiers.push("___product_os_automation_worker");
        identifiers.push("___pos_worker_active");
        identifiers.push("___pos_session_registered");
        identifiers.push("___pos_automation_debug_enabled");
        identifiers.push("___pos_debug");
        identifiers.push("___pos_log_error");
        identifiers.push("___pos_automation_transport_booted");
        identifiers.push("___product_os_automation_transport");
        identifiers.push("___pos_automation_iframe_booted");
        identifiers.push("___product_os_automation_iframe_transport");
        identifiers.push("___pos_worker_bridge_installed");
        identifiers.push("___force_socket_reconnect");
        identifiers.push("___pos_last_server_inbound_at");
        identifiers.push("___pos_automation_session");
        identifiers.push("___product_os_shared_worker_helper");
        identifiers.push("___product_os_event_helper");
        identifiers.push("___product_os_element_helper");
        identifiers.push("___product_os_proxy_helper");
        identifiers.push("___product_os_iframe_helper");
        identifiers.push("___product_os_navigator_helper");
        identifiers.push("___product_os_window_helper");
        identifiers.push("___execute_action");
        identifiers.push("___script_tag");
        identifiers.push("___head_tags");
        identifiers.push("___proxy_helper_presence_check");
        identifiers.push("___current_instruction_identifier");
        identifiers.push("___message_count");
        identifiers.push("___modify_event");
        identifiers.push("___is_function");
        identifiers.push("___product_os_webgl_helper");
        identifiers.push("___product_os_canvas_audio_helper");
        identifiers.push("___product_os_page_snapshot_helper");
        identifiers.push("___product_os_screenshot_helper");
        identifiers.push("___pageSnapshot");
        identifiers.push("___captureScreenshot");
        identifiers.push("___screenshotScrollTo");
        identifiers.push("___patch_to_string");
        identifiers.push("___patch_fn_tostring");
        identifiers.push("___dispatch_focus_events");
        identifiers.push("___last_focused_element");
        identifiers.push("___postback_message");
        identifiers.push("___channel_port1");
        identifiers.push("___channel_port2");
        identifiers.push("___message_channel");
        identifiers.push("___pos_last_reported_url");
        identifiers.push("___pos_outbound_flush_on_open_installed");
        identifiers.push("___post_message_listener_installed");
        identifiers.push("___pos_debug_ws_payload");
        identifiers.push("___socket_connecting");
        identifiers.push("___report_live_url");
        identifiers.push("___report_automation_transport");
        identifiers.push("___native_click");
        identifiers.push("___execute_click");
        identifiers.push("___mouse_sequence_click");
        identifiers.push("___pos_resolve_observed_element");
        identifiers.push("___pos_scroll_by");
        identifiers.push("___pos_pointer_click");
        identifiers.push("___pos_pointer_drag");
        identifiers.push("___pos_pointer_transition");
        identifiers.push("___pos_press_key");
        identifiers.push("___pos_clipboard_element_text");
        identifiers.push("___pos_paste_clipboard_text");
        identifiers.push("___pos_assign_upload");
        identifiers.push("___pos_snapshot_storage");
        identifiers.push("___pos_probe_injection");
        identifiers.push("___pos_maybe_set_window_id_param");
        identifiers.push("___pos_open_with_window_id");
        identifiers.push("___pos_bootstrap_next_navigation");
        identifiers.push("___ensure_outbound_flush_on_open");
        identifiers.push("___flush_pending_outbound");
        identifiers.push("___pos_is_top_document");
        identifiers.push("___pos_virtual_host_frame");

        identifiers
    }

    pub fn files<'a>() -> Vec<&'a str> {
        let mut files = vec![];

        files.push("automation_helper_file");
        files.push("automation_worker_bridge_file");
        files.push("automation_worker_file");
        files.push("proxy_helper_file");
        files.push("iframe_helper_file");
        files.push("event_helper_file");
        files.push("element_helper_file");
        files.push("navigator_helper_file");
        files.push("window_helper_file");
        files.push("shared_worker_helper_file");
        files.push("webgl_helper_file");
        files.push("canvas_audio_helper_file");
        files.push("page_snapshot_helper_file");
        files.push("screenshot_helper_file");

        files
    }

    pub fn identifiers_to_files<'a>() -> Vec<(&'a str, &'a str)> {
        let mut identifiers_to_files = vec![];

        identifiers_to_files.push(("___product_os_automation_helper", "automation_helper_file"));
        identifiers_to_files.push((
            "___product_os_automation_worker_bridge",
            "automation_worker_bridge_file",
        ));
        identifiers_to_files.push(("___product_os_automation_worker", "automation_worker_file"));
        identifiers_to_files.push(("___product_os_proxy_helper", "proxy_helper_file"));
        identifiers_to_files.push(("___product_os_iframe_helper", "iframe_helper_file"));
        identifiers_to_files.push(("___product_os_event_helper", "event_helper_file"));
        identifiers_to_files.push(("___product_os_element_helper", "element_helper_file"));
        identifiers_to_files.push(("___product_os_navigator_helper", "navigator_helper_file"));
        identifiers_to_files.push(("___product_os_window_helper", "window_helper_file"));
        identifiers_to_files.push((
            "___product_os_shared_worker_helper",
            "shared_worker_helper_file",
        ));
        identifiers_to_files.push(("___product_os_webgl_helper", "webgl_helper_file"));
        identifiers_to_files.push((
            "___product_os_canvas_audio_helper",
            "canvas_audio_helper_file",
        ));
        identifiers_to_files.push((
            "___product_os_page_snapshot_helper",
            "page_snapshot_helper_file",
        ));
        identifiers_to_files.push(("___product_os_screenshot_helper", "screenshot_helper_file"));

        identifiers_to_files
    }

    pub fn get_identifier_value(&self, id: &str) -> Option<&str> {
        match self.identifier_values.get(id) {
            None => None,
            Some(v) => Some(v.as_str()),
        }
    }

    fn set_identifier_value(&mut self, identifier: &str, value: String) {
        self.identifier_values.insert(identifier.to_string(), value);
    }

    pub fn get_identifier_file(&self, id: &str) -> Option<&str> {
        for (identifier, file) in &self.identifiers_files_mapping {
            if id == identifier {
                match self.file_values.get(file.as_str()) {
                    None => {}
                    Some(file_value) => return Some(file_value.as_str()),
                }
            }
        }

        None
    }

    pub fn is_masking_enabled(&self) -> bool {
        self.identifier_values
            .get("___socket")
            .is_some_and(|v| v != "___socket")
    }

    /// Register any discovered identifiers not already in the map.
    pub fn ensure_identifiers(&mut self, ids: &[String]) {
        if !self.is_masking_enabled() {
            return;
        }
        for id in ids {
            if !self.identifier_values.contains_key(id) {
                self.identifier_values
                    .insert(id.clone(), masked_js_identifier());
            }
        }
    }

    pub fn apply_to_script(&self, script: &str) -> String {
        apply_identifier_masking(&self.identifier_values, script)
    }

    pub fn automation_global_names(&self) -> Vec<String> {
        let mut values: Vec<String> = self.identifier_values.values().cloned().collect();
        values.sort();
        values.dedup();
        values
    }
}

#[derive(Clone, Default)]
pub struct BrowserUserAgent {
    user_agent_str: String,
    model: String,
    version: String,
    platform: String,
    os: String,
    revision: String,
    product: String,
    product_sub: String,
}

fn is_chromium_kind(kind: &str) -> bool {
    kind == "chromium" || kind == "chrome"
}

/// Strip the `HeadlessChrome` token from Chromium's default headless user agent.
fn rewrite_headless_chrome_user_agent(ua: &str) -> String {
    ua.replace("HeadlessChrome", "Chrome")
}

fn effective_headless_user_agent(config: &Browser, incoming: &str) -> String {
    if let Some(configured) = config.identifiers.user_agent.as_deref() {
        if !configured.trim().is_empty() {
            return configured.to_string();
        }
    }
    rewrite_headless_chrome_user_agent(incoming)
}

fn apply_headless_user_agent_header_rewrite(config: &Browser, headers: &mut HeaderMap) {
    if !config.headless || !is_chromium_kind(config.kind.as_str()) {
        return;
    }
    let Some(current) = headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
    else {
        return;
    };
    let rewritten = effective_headless_user_agent(config, &current);
    if rewritten == current {
        return;
    }
    if let Ok(value) = product_os_request::HeaderValue::from_str(&rewritten) {
        headers.insert("user-agent", value);
    }
}

fn chrome_major_version_from_ua(ua: &str) -> Option<String> {
    for token in ua.split_whitespace() {
        if let Some(rest) = token.strip_prefix("Chrome/") {
            return rest.split('.').next().map(str::to_string);
        }
        if let Some(rest) = token.strip_prefix("HeadlessChrome/") {
            return rest.split('.').next().map(str::to_string);
        }
    }
    None
}

fn client_hints_platform_from_ua(ua: &str) -> Option<String> {
    let start = ua.find('(')?;
    let end = ua[start..].find(')')? + start;
    let inner = ua[start + 1..end].trim();
    let first = inner.split(';').next()?.trim();
    Some(match first {
        "Macintosh" => "macOS".to_string(),
        "Windows" => "Windows".to_string(),
        "Linux" | "X11" => "Linux".to_string(),
        "Android" => "Android".to_string(),
        "iPhone" | "iPad" => "iOS".to_string(),
        other => other.to_string(),
    })
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct BrowserName {
    name: String,
    version: String,
    frequency: String,
}

#[derive(Clone)]
pub struct SocketConnectionClientHandler {
    browser_config: Browser,
    listener_endpoint_name: String,
    host: String,
    port: u16,
    origin: String,

    nonce: Arc<Mutex<String>>,

    #[allow(dead_code)]
    files: HashMap<String, String>,

    masking: MaskIdentifiers,
    socket_masking_replacer: Regex,

    debug: bool,
    custom_user_agent: Option<BrowserUserAgent>,

    actors: Arc<Actors>,
    #[allow(dead_code)]
    store: Arc<ProductOSKeyValueStore>,
    navigation_registry: NavigationWindowRegistry,

    script_root: String,
    scripts: HashMap<String, String>,
    scripts_enabled: Vec<BrowserScriptKind>,
}

#[allow(dead_code)]
impl SocketConnectionClientHandler {
    pub fn new(
        config: &Browser,
        key_value_store: Arc<ProductOSKeyValueStore>,
        navigation_registry: NavigationWindowRegistry,
    ) -> Self {
        // self.config.scripts_path.as_str(), self.config.socket_host.to_owned(), self.config.socket_port, self.config.socket_endpoint.to_owned(), self.config.socket_identifier.to_owned(), , self.config.debug
        // script_root: &str, host: Option<String>, port: Option<u16>, endpoint: Option<String>, origin: Option<String>, debug: bool
        let host = match &config.socket_host {
            None => String::from("localhost"),
            Some(h) => h.to_owned(),
        };

        let port = match &config.socket_port {
            None => u16::try_from(
                product_os_random::RandomGenerator::get_random_usize_one_time(
                    1025,
                    65535,
                    &mut None::<product_os_random::RNG>,
                ),
            )
            .unwrap(),
            Some(p) => p.to_owned(),
        };

        let endpoint = match &config.socket_endpoint {
            None => String::from("/socket_endpoint"),
            Some(e) => e.to_owned(),
        };

        let origin = match &config.socket_identifier {
            None => product_os_random::RandomGenerator::get_random_string_one_time(
                12,
                &mut None::<product_os_random::RNG>,
            ),
            Some(o) => o.to_owned(),
        };

        let debug = config.debug;

        let nonce = Arc::new(Mutex::new(
            RandomGenerator::get_random_from_characters_one_time(
                12,
                "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789",
                &mut None::<product_os_random::RNG>,
            ),
        ));

        let mut masking = MaskIdentifiers::new(config.is_script_masking_enabled());

        let endpoint_segment = endpoint.trim_start_matches('/');
        masking.set_identifier_value("___socket_endpoint", endpoint_segment.to_string());
        let socket_endpoint = endpoint_segment.to_string();

        let scripts_enabled = scripts_enabled_from_config(config);

        Self {
            browser_config: config.to_owned(),
            host,
            port,
            origin,
            listener_endpoint_name: endpoint,

            nonce,

            files: HashMap::new(),

            masking,
            socket_masking_replacer: Regex::new(format!("^.*{socket_endpoint}").as_str()).unwrap(),
            debug,
            custom_user_agent: None,

            actors: Arc::new(Actors::new()),
            store: key_value_store,
            navigation_registry,

            script_root: config.scripts_path.to_string(),
            scripts: HashMap::new(),
            scripts_enabled,
        }
    }

    fn host_is_client_bootstrap(&self, host: &str) -> bool {
        host == BOOTSTRAP_HOST || host == self.browser_config.effective_bootstrap_host()
    }

    fn serves_client_bootstrap(&self, uri: &Uri) -> bool {
        let Some(host) = uri.host() else {
            return false;
        };
        if !self.host_is_client_bootstrap(host) {
            return false;
        }
        let route = self.ws_route_segment();
        uri.path() == format!("/{route}") || uri.path() == format!("/{route}/")
    }

    fn ws_route_segment(&self) -> String {
        resolve_ws_route_segment(&self.browser_config)
    }

    fn is_foreign_client_route_path(&self, uri_path: &str) -> bool {
        if !looks_like_client_route_path(uri_path) {
            return false;
        }
        let mine = self.ws_route_segment();
        let trimmed = uri_path.trim_start_matches('/').trim_end_matches('/');
        !trimmed.eq(mine.as_str()) && !trimmed.starts_with(&format!("{mine}/"))
    }

    fn serves_client_script_path(&self, uri_path: &str) -> bool {
        let prefix = format!("{}/", self.ws_route_segment());
        uri_path.starts_with(prefix.as_str())
    }

    /// Only inject when this handler owns the browser profile (WindowID registry or bootstrap referer).
    fn should_inject_automation_scripts(&self, request_data: &RequestData) -> bool {
        if self.scripts_enabled.is_empty() {
            return false;
        }

        if request_data
            .uri
            .host()
            .is_some_and(|host| self.host_is_client_bootstrap(host))
        {
            return self.serves_client_bootstrap(&request_data.uri);
        }

        // login.local documents are skipped earlier in alter_text_response (static handoff HTML).
        let request_uri = request_data.uri.to_string();
        if let Some(window_id) = window_id_from_request(&request_data.headers, request_uri.as_str())
            .or_else(|| window_id_from_referer(&request_data.headers))
        {
            register_window_if_attributed(
                &self.navigation_registry,
                window_id.as_str(),
                self.origin.as_str(),
                &request_data.headers,
            );
            match self.navigation_registry.lookup(window_id.as_str()) {
                Some(origin) if origin == self.origin => return true,
                Some(_) => {}
                None if !window_id.is_empty()
                    && window_id != crate::automation_navigation::UNKNOWN_BROWSER =>
                {
                    // WindowID is on the outbound request (goto / redirect propagation) but was
                    // never registered — e.g. agents-browser calls client.download_content and
                    // bypasses ProductOSBrowser::download_content registry setup.
                    self.navigation_registry
                        .register(window_id.as_str(), self.origin.as_str());
                    return true;
                }
                None => {}
            }
        }

        if let Some(referer) = request_data
            .headers
            .get("referer")
            .and_then(|v| v.to_str().ok())
        {
            if referer_matches_ws_route(referer, &self.ws_route_segment()) {
                return true;
            }
            if let Some(startup) = self.browser_config.startup_url.as_deref() {
                if referer_matches_login_handoff(referer, startup) {
                    return true;
                }
            }
        }

        if self
            .navigation_registry
            .is_sole_active_owner(self.origin.as_str())
        {
            return true;
        }

        let document_nav =
            crate::automation_navigation::is_top_level_document_navigation(&request_data.headers);
        if document_nav {
            let header_wid = request_data
                .headers
                .get("WindowID")
                .and_then(|v| v.to_str().ok());
            let attribution_lost = header_wid
                .map(|w| w.is_empty() || w == crate::automation_navigation::UNKNOWN_BROWSER)
                .unwrap_or(true);
            if attribution_lost
                && self
                    .navigation_registry
                    .has_active_windows_for_origin(self.origin.as_str())
            {
                return true;
            }
        }

        if document_nav {
        } else {
        }
        false
    }

    pub fn init(&mut self) -> Result<(), ProductOSError> {
        match self.import_script("automation_helpers") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match self.import_script("automation_iframe_handler") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match self.import_script("automation_proxy_handler") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match self.import_script("automation_worker_bridge") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match self.import_script("automation_worker") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match self.import_script("event_helper") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match self.import_script("element_helper") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match self.import_script("shared_worker_helper") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match self.import_script("navigator_helper") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match self.import_script("window_helper") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match self.import_script("webgl_helper") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match self.import_script("canvas_audio_helper") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match self.import_script("screenshot_helper") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match self.import_script("page_snapshot") {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        match &self.browser_config.browser_automation {
            None => {}
            Some(automation) => {
                if automation.use_browser_agent_list {
                    self.custom_user_agent = Some(self.define_custom_user_agent())
                }
            }
        }

        Ok(())
    }

    pub async fn update_actors(&mut self, actors: Arc<Actors>) {
        self.actors = actors;
    }

    fn define_variables(&self) -> HashMap<&str, String> {
        let mut variables = HashMap::new();

        variables.insert(
            "__listener_endpoint_name",
            self.listener_endpoint_name.to_owned(),
        );
        variables.insert("__host", self.host.to_owned());

        let port = self.port.to_string();
        variables.insert("__port", port.to_owned());

        variables.insert("__origin", self.origin.to_owned());

        variables.insert(
            "__stealth_headless_user_agent",
            (self.browser_config.headless && is_chromium_kind(self.browser_config.kind.as_str()))
                .to_string(),
        );

        variables.insert(
            "__use_custom_user_agent",
            self.custom_user_agent.is_some().to_string().to_owned(),
        );
        match &self.custom_user_agent {
            None => {}
            Some(user_agent) => {
                variables.insert("__user_agent_str", user_agent.user_agent_str.to_owned());
                variables.insert("__model", user_agent.model.to_owned());
                variables.insert("__os", user_agent.os.to_owned());
                variables.insert("__platform", user_agent.platform.to_owned());
                variables.insert("__version", user_agent.version.to_owned());
                variables.insert("__product", user_agent.product.to_owned());
                variables.insert("__product_sub", user_agent.product_sub.to_owned());
                variables.insert("__revision", user_agent.revision.to_owned());
            }
        }

        // Stealth feature-gate variables (existing features)
        variables.insert(
            "__stealth_webdriver",
            self.browser_config
                .stealth_webdriver
                .unwrap_or(true)
                .to_string(),
        );
        variables.insert(
            "__stealth_cookie_enabled",
            self.browser_config
                .stealth_cookie_enabled
                .unwrap_or(true)
                .to_string(),
        );
        variables.insert(
            "__stealth_do_not_track",
            self.browser_config
                .stealth_do_not_track
                .unwrap_or(true)
                .to_string(),
        );
        variables.insert(
            "__stealth_global_privacy_control",
            self.browser_config
                .stealth_global_privacy_control
                .unwrap_or(true)
                .to_string(),
        );
        variables.insert(
            "__stealth_online",
            self.browser_config
                .stealth_online
                .unwrap_or(true)
                .to_string(),
        );
        variables.insert(
            "__stealth_pdf_viewer",
            self.browser_config
                .stealth_pdf_viewer
                .unwrap_or(true)
                .to_string(),
        );
        variables.insert(
            "__stealth_notification_permission",
            self.browser_config
                .stealth_notification_permission
                .unwrap_or(true)
                .to_string(),
        );
        variables.insert(
            "__stealth_trusted_events",
            self.browser_config
                .stealth_trusted_events
                .unwrap_or(true)
                .to_string(),
        );
        variables.insert(
            "__stealth_open_shadow_dom",
            self.browser_config
                .stealth_open_shadow_dom
                .unwrap_or(true)
                .to_string(),
        );
        variables.insert(
            "__stealth_track_opened_windows",
            self.browser_config
                .stealth_track_opened_windows
                .unwrap_or(true)
                .to_string(),
        );

        // Stealth feature-gate variables (new features)
        let stealth = self.browser_config.stealth_enabled.unwrap_or(false);
        variables.insert(
            "__stealth_native_function_tostring",
            self.browser_config
                .stealth_native_function_tostring
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_conceal_globals",
            self.browser_config
                .stealth_conceal_globals
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_realistic_input",
            self.browser_config
                .stealth_realistic_input
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_realistic_mouse",
            self.browser_config
                .stealth_realistic_mouse
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_focus_events",
            self.browser_config
                .stealth_focus_events
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_chrome_object",
            self.browser_config
                .stealth_chrome_object
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_window_properties",
            self.browser_config
                .stealth_window_properties
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_performance",
            self.browser_config
                .stealth_performance
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_timing_noise",
            self.browser_config
                .stealth_timing_noise
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_speech_synthesis",
            self.browser_config
                .stealth_speech_synthesis
                .unwrap_or(false)
                .to_string(),
        );
        variables.insert(
            "__stealth_gamepad",
            self.browser_config
                .stealth_gamepad
                .unwrap_or(false)
                .to_string(),
        );
        variables.insert(
            "__stealth_media_features",
            self.browser_config
                .stealth_media_features
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_document_focus",
            self.browser_config
                .stealth_document_focus
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_navigator_enhanced",
            self.browser_config
                .stealth_navigator_enhanced
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_navigator_chromium",
            self.browser_config
                .stealth_navigator_chromium
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_navigator_gecko",
            self.browser_config
                .stealth_navigator_gecko
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_webgl",
            self.browser_config
                .stealth_webgl
                .unwrap_or(stealth)
                .to_string(),
        );
        variables.insert(
            "__stealth_canvas",
            self.browser_config
                .stealth_canvas
                .unwrap_or(false)
                .to_string(),
        );
        variables.insert(
            "__stealth_audio",
            self.browser_config
                .stealth_audio
                .unwrap_or(false)
                .to_string(),
        );
        variables.insert(
            "__stealth_fonts",
            self.browser_config
                .stealth_fonts
                .unwrap_or(false)
                .to_string(),
        );
        variables.insert(
            "__stealth_performance_timing",
            self.browser_config
                .stealth_performance_timing
                .unwrap_or(false)
                .to_string(),
        );
        variables.insert(
            "__stealth_raf",
            self.browser_config.stealth_raf.unwrap_or(false).to_string(),
        );
        variables.insert(
            "__stealth_iframe",
            self.browser_config
                .stealth_iframe
                .unwrap_or(stealth)
                .to_string(),
        );

        // Stealth configurable values
        variables.insert("__browser_kind", self.browser_config.kind.to_owned());
        variables.insert(
            "__window_width",
            self.browser_config
                .stealth_window_width
                .unwrap_or(1920)
                .to_string(),
        );
        variables.insert(
            "__window_height",
            self.browser_config
                .stealth_window_height
                .unwrap_or(1080)
                .to_string(),
        );
        variables.insert(
            "__hardware_concurrency",
            self.browser_config
                .stealth_hardware_concurrency
                .unwrap_or(8)
                .to_string(),
        );
        variables.insert(
            "__device_memory",
            self.browser_config
                .stealth_device_memory
                .unwrap_or(8)
                .to_string(),
        );
        variables.insert(
            "__max_touch_points",
            self.browser_config
                .stealth_max_touch_points
                .unwrap_or(0)
                .to_string(),
        );
        variables.insert(
            "__webgl_vendor",
            self.browser_config
                .stealth_webgl_vendor
                .clone()
                .unwrap_or_else(|| "Intel Inc.".to_string()),
        );
        variables.insert(
            "__webgl_renderer",
            self.browser_config
                .stealth_webgl_renderer
                .clone()
                .unwrap_or_else(|| "Intel Iris OpenGL Engine".to_string()),
        );
        variables.insert(
            "__webrtc_mode",
            self.browser_config
                .stealth_webrtc
                .clone()
                .unwrap_or_else(|| "allow".to_string()),
        );
        variables.insert(
            "__mouse_jitter_radius",
            self.browser_config
                .stealth_mouse_jitter_radius
                .unwrap_or(3)
                .to_string(),
        );
        variables.insert(
            "__typing_min_ms",
            self.browser_config
                .automation
                .human_behavior
                .typing_min_ms
                .to_string(),
        );
        variables.insert(
            "__typing_max_ms",
            self.browser_config
                .automation
                .human_behavior
                .typing_max_ms
                .to_string(),
        );
        variables.insert(
            "__timing_noise_range",
            self.browser_config
                .stealth_timing_noise_range
                .unwrap_or(5)
                .to_string(),
        );

        let languages = self
            .browser_config
            .stealth_languages
            .clone()
            .unwrap_or_else(|| vec!["en-US".to_string(), "en".to_string()]);
        variables.insert(
            "__languages",
            serde_json::to_string(&languages).unwrap_or_else(|_| "[\"en-US\",\"en\"]".to_string()),
        );

        let canvas_seed = self.browser_config.stealth_canvas_seed.unwrap_or_else(|| {
            RandomGenerator::get_random_usize_one_time(
                1,
                2147483647,
                &mut None::<product_os_random::RNG>,
            ) as u64
        });
        variables.insert("__canvas_seed", canvas_seed.to_string());

        let audio_seed = self.browser_config.stealth_audio_seed.unwrap_or_else(|| {
            RandomGenerator::get_random_usize_one_time(
                1,
                2147483647,
                &mut None::<product_os_random::RNG>,
            ) as u64
        });
        variables.insert("__audio_seed", audio_seed.to_string());

        match self.browser_config.socket_masked {
            Some(true) => {
                // Route WSS through the per-client bootstrap host so reconnect works after
                // cross-origin navigation (e.g. Google). When masking is enabled this is the
                // randomized `<alias>.local` host (so the literal `bootstrap.local` never appears
                // on the wire); otherwise it falls back to `bootstrap.local`. Both are served by
                // the MITM proxy for this client (see `host_is_client_bootstrap`). Same-origin
                // masking via document.location.host is avoided because it breaks when the remote
                // host MITM path differs from the bootstrap host.
                let mut socket_url = String::new();
                socket_url.push_str("wss://");
                socket_url.push_str(&self.browser_config.effective_bootstrap_host());
                socket_url.push('/');
                socket_url.push_str(
                    self.masking
                        .get_identifier_value("___socket_endpoint")
                        .unwrap(),
                );

                variables.insert("__socket_url", socket_url);
            }
            Some(false) | None => {
                let mut socket_url = String::new();
                socket_url.push_str("wss://");
                socket_url.push_str(variables.get("__host").unwrap().as_str());
                socket_url.push(':');
                socket_url.push_str(variables.get("__port").unwrap().as_str());
                socket_url.push('/');
                socket_url.push_str(
                    self.masking
                        .get_identifier_value("___socket_endpoint")
                        .unwrap(),
                );

                variables.insert("__socket_url", socket_url);
            }
        }

        variables.insert(
            "__bootstrap_host",
            self.browser_config.effective_bootstrap_host(),
        );
        variables.insert("__login_host", LOGIN_HOST.to_string());
        variables.insert("__collect_host", crate::COLLECT_HOST.to_string());

        variables.insert("__ws_route_segment", self.ws_route_segment());
        variables.insert(
            "__socket_endpoint",
            self.masking
                .get_identifier_value("___socket_endpoint")
                .map(|s| s.to_string())
                .unwrap_or_else(|| self.ws_route_segment()),
        );
        variables.insert("__route_prefix", {
            if self.browser_config.is_script_masking_enabled() {
                String::new()
            } else {
                WS_ROUTE_PREFIX.to_string()
            }
        });

        let worker_mode =
            parse_automation_worker_mode(self.browser_config.automation_worker_mode.as_deref());
        variables.insert(
            "__automation_worker_mode",
            match worker_mode {
                AutomationWorkerMode::Fallback => String::from("fallback"),
                AutomationWorkerMode::Always => String::from("always"),
                AutomationWorkerMode::Off => String::from("off"),
            },
        );
        if worker_mode != AutomationWorkerMode::Off {
            variables.insert(
                "__automation_worker_path",
                self.generate_script_filepath("___product_os_automation_worker"),
            );
        }

        let client_debug = self
            .browser_config
            .automation_client_debug
            .unwrap_or(self.debug);
        variables.insert("__automation_client_debug", client_debug.to_string());
        variables.insert(
            "__automation_global_names",
            serde_json::to_string(&self.masking.automation_global_names())
                .unwrap_or_else(|_| String::from("[]")),
        );

        variables
    }

    fn import_script(&mut self, script_name: &str) -> Result<String, ProductOSError> {
        let mut script_path = self.script_root.to_owned();
        script_path = match script_path.strip_suffix("/") {
            None => script_path,
            Some(stripped) => stripped.to_string(),
        };
        script_path.push('/');
        script_path.push_str(script_name.strip_prefix("/").unwrap_or(script_name));
        script_path.push_str(".js");

        match fs::read_to_string(script_path.as_str()) {
            Ok(mut script) => {
                if self.browser_config.is_script_masking_enabled() {
                    let discovered = discover_automation_identifiers(script.as_str());
                    self.masking.ensure_identifiers(&discovered);
                    script = self.masking.apply_to_script(script.as_str());
                }

                let variables = self.define_variables();
                let variable_matcher = Regex::new("__[a-z][a-z_]+").unwrap();

                let script_copy = script.to_owned();
                for (value, []) in variable_matcher
                    .captures_iter(script_copy.as_str())
                    .map(|c| c.extract())
                {
                    let exact_matcher = Regex::new(value).unwrap();

                    match variables.get(value) {
                        None => {}
                        Some(v) => {
                            script = exact_matcher
                                .replace(script.as_str(), v.to_string())
                                .to_string();
                        }
                    }
                }

                let minified_script = self.minify_script_content(script.to_owned());

                self.scripts
                    .insert(script_name.to_string(), minified_script.clone());

                Ok(minified_script)
            }
            Err(e) => Err(ProductOSError::GenericError(format!(
                "Unable to import script: {:?}",
                e
            ))),
        }
    }

    fn minify_script_content(&self, script: String) -> String {
        if self.debug {
            return script;
        }
        let allocator = oxc::allocator::Allocator::default();
        let parsed =
            oxc::parser::Parser::new(&allocator, script.as_str(), oxc::span::SourceType::mjs())
                .parse();
        if !parsed.errors.is_empty() {
            return script;
        }

        let mut program = parsed.program;
        let (symbols, scopes) = oxc::semantic::SemanticBuilder::new()
            .build(&program)
            .semantic
            .into_symbol_table_and_scope_tree();

        let options = oxc::minifier::CompressOptions::all_true();

        oxc::minifier::Compressor::new(&allocator, options).build_with_symbols_and_scopes(
            symbols,
            scopes,
            &mut program,
        );

        let mangler = oxc::mangler::Mangler::new()
            .with_options(oxc::mangler::MangleOptions {
                top_level: false,
                debug: self.debug,
            })
            .build(&program);

        let codegen_options = oxc::codegen::CodegenOptions {
            single_quote: true,
            minify: true,
            comments: false,
            annotation_comments: false,
            legal_comments: Default::default(),
            source_map_path: None,
        };

        oxc::codegen::CodeGenerator::new()
            .with_symbol_table(Some(mangler))
            .with_options(codegen_options)
            .build(&program)
            .code
    }

    fn define_custom_user_agent(&self) -> BrowserUserAgent {
        match &self.browser_config.browser_automation {
            None => BrowserUserAgent::default(),
            Some(automation_config) => {
                let browser_agent = match automation_config.use_browser_agent_list {
                    true => match automation_config.browser_agent_list_type.as_str() {
                        "csv" => {
                            let mut browser_agent_list = vec![];
                            let csv_contents = match fs::read_to_string(
                                &automation_config.browser_agent_list_path,
                            ) {
                                Ok(contents) => contents,
                                Err(_e) => {
                                    return BrowserUserAgent::default();
                                }
                            };
                            for (index, line) in csv_contents.lines().enumerate() {
                                if index == 0 {
                                    continue;
                                }
                                let trimmed = line.trim();
                                if trimmed.is_empty() {
                                    continue;
                                }
                                if let Some(name_end) = trimmed.find(',') {
                                    browser_agent_list.push(trimmed[..name_end].to_string());
                                }
                            }

                            if browser_agent_list.is_empty() {
                                None
                            } else {
                                let pick_browser_agent = RandomGenerator::get_random_usize_one_time(
                                    0,
                                    browser_agent_list.len().saturating_sub(1),
                                    &mut None::<product_os_random::RNG>,
                                );
                                browser_agent_list.get(pick_browser_agent).cloned()
                            }
                        }
                        "json" => None,
                        _ => None,
                    },
                    false => None,
                };

                let (user_agent_str, model, version, platform, os, revision, product, product_sub) =
                    match browser_agent {
                        None => (
                            String::new(),
                            String::new(),
                            String::new(),
                            String::new(),
                            String::new(),
                            String::new(),
                            String::new(),
                            String::new(),
                        ),
                        Some(user_agent) => {
                            // "Mozilla/5.0 (Android; Tablet; rv:19.0) Gecko/19.0 Firefox/19.0"
                            let user_agent_matcher = Regex::new("([-_/.:;a-zA-Z0-9\\s]+) [(]([-_/.:;a-zA-Z0-9\\s]+)[)] ([-_/.:;()a-zA-Z0-9\\s]+)").unwrap();

                            let matches = user_agent_matcher.captures(user_agent.as_str());

                            let (model, version, platform, os, revision, product, product_sub) =
                                match matches {
                                    None => (
                                        String::new(),
                                        String::new(),
                                        String::new(),
                                        String::new(),
                                        String::new(),
                                        String::new(),
                                        String::new(),
                                    ),
                                    Some(matches) => {
                                        let (model, version) = match matches.get(1) {
                                            None => (String::new(), String::new()),
                                            Some(first_section) => {
                                                let slash_split = first_section
                                                    .as_str()
                                                    .split("/")
                                                    .collect::<Vec<&str>>();

                                                let model = match slash_split.first() {
                                                    None => String::new(),
                                                    Some(m) => m.trim().to_owned(),
                                                };

                                                let version = match slash_split.get(1) {
                                                    None => String::new(),
                                                    Some(v) => v.trim().to_owned(),
                                                };

                                                (model, version)
                                            }
                                        };

                                        let (platform, os, revision) = match matches.get(2) {
                                            None => (String::new(), String::new(), String::new()),
                                            Some(second_section) => {
                                                let semicolon_split = second_section
                                                    .as_str()
                                                    .split(";")
                                                    .collect::<Vec<&str>>();

                                                let platform = match semicolon_split.first() {
                                                    None => String::new(),
                                                    Some(m) => m.trim().to_owned(),
                                                };

                                                let os = match semicolon_split.get(1) {
                                                    None => String::new(),
                                                    Some(v) => v.trim().to_owned(),
                                                };

                                                let revision = match semicolon_split.get(2) {
                                                    None => String::new(),
                                                    Some(v) => v.trim().to_owned(),
                                                };

                                                (platform, os, revision)
                                            }
                                        };

                                        let (product, product_sub) = match matches.get(3) {
                                            None => (String::new(), String::new()),
                                            Some(third_section) => {
                                                let space_split = third_section
                                                    .as_str()
                                                    .split(" ")
                                                    .collect::<Vec<&str>>();

                                                let (product, product_sub) = match space_split
                                                    .first()
                                                {
                                                    None => (String::new(), String::new()),
                                                    Some(p_parts) => {
                                                        let slash_split = p_parts
                                                            .split("/")
                                                            .collect::<Vec<&str>>();

                                                        let product = match slash_split.first() {
                                                            None => String::new(),
                                                            Some(prod) => prod.trim().to_owned(),
                                                        };

                                                        let product_sub = match slash_split.get(1) {
                                                            None => String::new(),
                                                            Some(sub) => sub.trim().to_owned(),
                                                        };

                                                        (product, product_sub)
                                                    }
                                                };

                                                (product, product_sub)
                                            }
                                        };

                                        (
                                            model,
                                            version,
                                            platform,
                                            os,
                                            revision,
                                            product,
                                            product_sub,
                                        )
                                    }
                                };

                            (
                                user_agent,
                                model,
                                version,
                                platform,
                                os,
                                revision,
                                product,
                                product_sub,
                            )
                        }
                    };

                BrowserUserAgent {
                    user_agent_str: user_agent_str.to_string(),
                    model: model.to_string(),
                    version: version.to_string(),
                    platform: platform.to_string(),
                    os: os.to_string(),
                    revision: revision.to_string(),
                    product: product.to_string(),
                    product_sub: product_sub.to_string(),
                }
            }
        }
    }

    pub async fn add_automation_helpers(&self) -> Option<&String> {
        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::AutomationHelpers)
        {
            self.scripts.get("automation_helpers")
        } else {
            None
        }
    }

    pub async fn add_shared_worker_helper(&self) -> Option<&String> {
        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::SharedWorkerHelper)
        {
            self.scripts.get("shared_worker_helper")
        } else {
            None
        }
    }

    pub async fn add_automation_worker_bridge(&self) -> Option<&String> {
        if self.should_use_automation_worker_bridge() {
            self.scripts.get("automation_worker_bridge")
        } else {
            None
        }
    }

    pub async fn add_automation_worker(&self) -> Option<&String> {
        if self.automation_worker_mode() != AutomationWorkerMode::Off {
            self.scripts.get("automation_worker")
        } else {
            None
        }
    }

    fn automation_worker_mode(&self) -> AutomationWorkerMode {
        parse_automation_worker_mode(self.browser_config.automation_worker_mode.as_deref())
    }

    fn should_use_automation_worker_bridge(&self) -> bool {
        self.automation_worker_mode() != AutomationWorkerMode::Off
            && self
                .scripts_enabled
                .contains(&BrowserScriptKind::AutomationHelpers)
    }

    fn should_inject_document_proxy_handler(&self) -> bool {
        self.scripts_enabled
            .contains(&BrowserScriptKind::AutomationProxyHandler)
            && self.automation_worker_mode() != AutomationWorkerMode::Always
    }

    /// Concatenate helpers + iframe handler for atomic iframe injection (no document WebSocket).
    pub fn build_iframe_automation_bundle(&self) -> Option<String> {
        if self.scripts_enabled.is_empty() {
            return None;
        }

        let mut parts: Vec<String> = Vec::new();

        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::AutomationHelpers)
        {
            match self.scripts.get("automation_helpers") {
                Some(script) => parts.push(script.clone()),
                None => return None,
            }
        }

        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::AutomationIframeHandler)
        {
            if let Some(script) = self.scripts.get("automation_iframe_handler") {
                parts.push(script.clone());
            }
        }

        if parts.is_empty() {
            return None;
        }

        let body = parts.join("\n");
        let booted = self
            .masking
            .get_identifier_value("___pos_automation_iframe_booted")
            .unwrap();
        Some(format!(
            "if(window['{booted}'])throw 0;window['{booted}']=1;{body}",
            booted = booted,
            body = body
        ))
    }

    fn should_inject_iframe_automation_bundle(&self) -> bool {
        self.use_inline_automation_scripts()
            && self
                .scripts_enabled
                .contains(&BrowserScriptKind::AutomationHelpers)
            && self
                .scripts_enabled
                .contains(&BrowserScriptKind::AutomationIframeHandler)
    }

    fn inject_iframe_automation_bundle(
        &self,
        contents: &mut String,
        bootstrap_page: bool,
        nonce: &str,
    ) -> Option<AutomationInjectionPlacement> {
        let booted = self
            .masking
            .get_identifier_value("___pos_automation_iframe_booted")
            .unwrap();
        if contents.contains(booted) {
            return Some(AutomationInjectionPlacement::Head);
        }
        let bundle = self.build_iframe_automation_bundle()?;
        let body = escape_inline_script_body(&bundle);
        let transport_id = self
            .masking
            .get_identifier_value("___product_os_automation_iframe_transport")
            .unwrap();
        let tag = format!(
            r#"<script id="{transport_id}" nonce="{nonce}">{body}</script>"#,
            transport_id = transport_id,
            nonce = nonce,
            body = body
        );
        let (updated, placement) = inject_automation_script_tag(contents, &tag, bootstrap_page);
        *contents = updated;
        Some(placement)
    }

    /// Concatenate helpers + worker bridge + proxy handler for atomic document injection.
    pub fn build_automation_transport_bundle(&self) -> Option<String> {
        if self.scripts_enabled.is_empty() {
            return None;
        }

        let mut parts: Vec<String> = Vec::new();

        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::AutomationHelpers)
        {
            match self.scripts.get("automation_helpers") {
                Some(script) => parts.push(script.clone()),
                None => return None,
            }
        }

        if self.should_use_automation_worker_bridge() {
            if let Some(script) = self.scripts.get("automation_worker_bridge") {
                parts.push(script.clone());
            }
        }

        if self.should_inject_document_proxy_handler() {
            if let Some(script) = self.scripts.get("automation_proxy_handler") {
                parts.push(script.clone());
            }
        }

        if parts.is_empty() {
            return None;
        }

        let body = parts.join("\n");
        let booted = self
            .masking
            .get_identifier_value("___pos_automation_transport_booted")
            .unwrap();
        // `throw` aborts re-injection without an IIFE/block — helpers must stay on `window`.
        Some(format!(
            "if(window['{booted}'])throw 0;window['{booted}']=1;{body}",
            booted = booted,
            body = body
        ))
    }

    fn should_inject_automation_transport_bundle(&self) -> bool {
        self.use_inline_automation_scripts()
            && self
                .scripts_enabled
                .contains(&BrowserScriptKind::AutomationHelpers)
            && (self.should_use_automation_worker_bridge()
                || self.should_inject_document_proxy_handler())
    }

    fn inject_automation_transport_bundle(
        &self,
        contents: &mut String,
        bootstrap_page: bool,
        nonce: &str,
    ) -> Option<AutomationInjectionPlacement> {
        let booted = self
            .masking
            .get_identifier_value("___pos_automation_transport_booted")
            .unwrap();
        if contents.contains(booted) {
            return Some(AutomationInjectionPlacement::Head);
        }
        let bundle = self.build_automation_transport_bundle()?;
        let body = escape_inline_script_body(&bundle);
        let transport_id = self
            .masking
            .get_identifier_value("___product_os_automation_transport")
            .unwrap();
        let tag = format!(
            r#"<script id="{transport_id}" nonce="{nonce}">{body}</script>"#,
            transport_id = transport_id,
            nonce = nonce,
            body = body
        );
        let (updated, placement) = inject_automation_script_tag(contents, &tag, bootstrap_page);
        *contents = updated;
        Some(placement)
    }

    pub async fn add_event_helper(&self) -> Option<&String> {
        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::EventHelper)
        {
            self.scripts.get("event_helper")
        } else {
            None
        }
    }

    pub async fn add_element_helper(&self) -> Option<&String> {
        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::ElementHelper)
        {
            self.scripts.get("element_helper")
        } else {
            None
        }
    }

    pub async fn add_automation_proxy_handler(&self) -> Option<&String> {
        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::AutomationProxyHandler)
        {
            self.scripts.get("automation_proxy_handler")
        } else {
            None
        }
    }

    pub async fn add_automation_iframe_handler(&self) -> Option<&String> {
        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::AutomationIframeHandler)
        {
            self.scripts.get("automation_iframe_handler")
        } else {
            None
        }
    }

    pub async fn add_navigator_helper(&self) -> Option<&String> {
        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::NavigatorHelper)
        {
            self.scripts.get("navigator_helper")
        } else {
            None
        }
    }

    pub async fn add_window_helper(&self) -> Option<&String> {
        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::WindowHelper)
        {
            self.scripts.get("window_helper")
        } else {
            None
        }
    }

    pub async fn add_webgl_helper(&self) -> Option<&String> {
        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::WebglHelper)
        {
            self.scripts.get("webgl_helper")
        } else {
            None
        }
    }

    pub async fn add_canvas_audio_helper(&self) -> Option<&String> {
        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::CanvasAudioHelper)
        {
            self.scripts.get("canvas_audio_helper")
        } else {
            None
        }
    }

    pub async fn add_page_snapshot_helper(&self) -> Option<&String> {
        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::PageSnapshot)
        {
            self.scripts.get("page_snapshot")
        } else {
            None
        }
    }

    pub async fn add_screenshot_helper(&self) -> Option<&String> {
        if self
            .scripts_enabled
            .contains(&BrowserScriptKind::ScreenshotHelper)
        {
            self.scripts.get("screenshot_helper")
        } else {
            None
        }
    }

    fn generate_script_filepath(&self, id: &str) -> String {
        let path = self.masking.masking_filepath.to_owned();
        let ws_segment = self.ws_route_segment();

        let file = match self.masking.get_identifier_file(id) {
            None => "error".to_string(),
            Some(f) => f.to_string(),
        };

        format!("{ws_segment}/{path}/{file}")
    }

    fn is_blocked_detection_script(&self, uri: &str) -> bool {
        let default_patterns = vec![
            r"/[0-9a-f]{8}/init\.js",
            r"/dd\.js",
            r"/cdn-cgi/challenge-platform/",
            r"/akam/",
            r"/recaptcha/api",
            r"/hcaptcha\.com/",
            r"px\.js",
            r"datadome",
        ];

        for pattern in &default_patterns {
            if let Ok(re) = Regex::new(pattern) {
                if re.is_match(uri) {
                    return true;
                }
            }
        }

        if let Some(ref custom_patterns) = self.browser_config.stealth_blocked_script_patterns {
            for pattern in custom_patterns {
                if let Ok(re) = Regex::new(pattern.as_str()) {
                    if re.is_match(uri) {
                        return true;
                    }
                }
            }
        }

        false
    }

    fn generate_script_element(&self, id: &str, bootstrap_page: bool) -> String {
        let nonce = match self.nonce.try_lock_for(Duration::from_secs(10)) {
            None => String::from("error"),
            Some(nonce) => (*nonce).to_owned(),
        };

        let id_masking = match self.masking.get_identifier_value(id) {
            None => "error".to_string(),
            Some(i) => i.to_string(),
        };

        // Bootstrap must use inline transport (masked external script URLs are unreliable on bootstrap.local).
        if bootstrap_page {
            if let Some(script_name) = helper_id_to_script_name(id) {
                if let Some(script) = self.scripts.get(script_name) {
                    let body = escape_inline_script_body(script);
                    return format!(r#"<script id="{id_masking}" nonce="{nonce}">{body}</script>"#);
                }
            }
        }

        if !bootstrap_page && self.use_inline_automation_scripts() {
            if let Some(script_name) = helper_id_to_script_name(id) {
                if let Some(script) = self.scripts.get(script_name) {
                    let body = escape_inline_script_body(script);
                    return format!(r#"<script id="{id_masking}" nonce="{nonce}">{body}</script>"#);
                }
            }
        }

        let path = self.masking.masking_filepath.to_owned();
        let ws_segment = self.ws_route_segment();

        let file = match self.masking.get_identifier_file(id) {
            None => "error".to_string(),
            Some(f) => f.to_string(),
        };

        format!(
            r#"<script id="{id_masking}" nonce="{nonce}" src="/{ws_segment}/{path}/{file}"></script>"#
        )
    }

    fn generate_script_tag(&self, id: &str) -> String {
        format!("<head>{}", self.generate_script_element(id, true))
    }

    fn script_already_injected(&self, html: &str, id: &str) -> bool {
        let id_masking = match self.masking.get_identifier_value(id) {
            None => return false,
            Some(i) => i,
        };
        html.contains(&format!("id=\"{id_masking}\""))
            || html.contains(&format!("id='{id_masking}'"))
    }

    fn inject_enabled_script(
        &self,
        contents: &mut String,
        id: &str,
        bootstrap_page: bool,
    ) -> AutomationInjectionPlacement {
        if self.script_already_injected(contents, id) {
            return AutomationInjectionPlacement::Head;
        }
        let tag = if bootstrap_page {
            self.generate_script_tag(id)
        } else {
            self.generate_script_element(id, bootstrap_page)
        };
        let (updated, placement) =
            inject_automation_script_tag(contents, tag.as_str(), bootstrap_page);
        *contents = updated;
        placement
    }

    fn relax_csp_for_automation(&self, headers: &mut HeaderMap, nonce: &str) {
        if !should_relax_csp_for_automation(
            self.browser_config.stealth_csp_relaxation.unwrap_or(false),
            self.browser_config
                .automation_csp_relaxation
                .unwrap_or(false),
            !self.scripts_enabled.is_empty(),
        ) {
            return;
        }
        apply_automation_csp_relaxation_with_sources(
            headers,
            nonce,
            self.automation_worker_mode() != AutomationWorkerMode::Off,
            self.browser_config
                .automation_csp_script_sources
                .as_deref()
                .unwrap_or_default(),
        );
    }

    fn use_inline_automation_scripts(&self) -> bool {
        should_inline_automation_scripts(
            self.browser_config.automation_inline_scripts,
            !self.scripts_enabled.is_empty(),
        )
    }
}

fn proxy_uri_path_without_query(uri: &str) -> String {
    let path = match uri.splitn(2, "//").collect::<Vec<&str>>().get(1) {
        None => "",
        Some(uri_no_protocol) => {
            match uri_no_protocol.splitn(2, "/").collect::<Vec<&str>>().get(1) {
                None => "",
                Some(s) => s,
            }
        }
    };
    path.split('?').next().unwrap_or(path).to_string()
}

#[async_trait]
impl BrowserHelper for SocketConnectionClientHandler {
    fn helper_origin(&self) -> Option<&str> {
        Some(self.origin.as_str())
    }

    fn refresh_navigation_owner(&self, window_id: &str) {
        self.navigation_registry
            .register(window_id, self.origin.as_str());
    }

    fn set_user_agent(&self, _input_agent: &str) -> Option<String> {
        None
    }

    fn mask_automation_script(&self, script: &str) -> String {
        if !self.browser_config.is_script_masking_enabled() {
            return script.to_string();
        }
        self.masking.apply_to_script(script)
    }

    async fn alter_text_response(
        &self,
        status: &mut StatusCode,
        headers: &mut HeaderMap,
        contents: &mut String,
        request_data: &RequestData,
    ) -> Result<(), ()> {
        let request_uri = request_data.uri.to_string();
        if let Some(window_id) = window_id_from_request(&request_data.headers, request_uri.as_str())
        {
            register_window_if_attributed(
                &self.navigation_registry,
                window_id.as_str(),
                self.origin.as_str(),
                &request_data.headers,
            );
        }
        propagate_window_id_on_redirect(
            status,
            headers,
            &request_data.headers,
            request_uri.as_str(),
        );

        // Attempt to set current nonce
        let mut csp_string_list = vec![];

        for (name, value) in &mut *headers {
            match name.as_str() {
                "content-security-policy" | "content-security-policy-report-only" => {
                    match value.to_str() {
                        Ok(csp_string) => {
                            csp_string_list.push(csp_string.to_owned());
                        }
                        Err(_e) => {}
                    }
                }
                _ => {}
            }
        }
        let matcher = Regex::new("'nonce-([-_a-zA-Z0-9]+)'").unwrap();
        for csp_string in csp_string_list {
            match matcher.captures(csp_string.as_str()) {
                None => {}
                Some(captures) => {
                    if captures.len() == 2 {
                        match captures.get(1) {
                            None => {}
                            Some(a_match) => {
                                let match_string = a_match.as_str();
                                match self.nonce.try_lock_for(Duration::from_secs(10)) {
                                    None => {}
                                    Some(mut nonce) => {
                                        *nonce = match_string.to_string();
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let nonce_value = match self.nonce.try_lock_for(Duration::from_secs(10)) {
            None => String::new(),
            Some(nonce) => (*nonce).to_owned(),
        };
        let _nonce = nonce_value.as_str();

        let document_fetch = match request_data.headers.get("sec-fetch-dest") {
            None => true,
            Some(result) => match result.to_str() {
                Ok(dest) => dest == "document",
                Err(_) => false,
            },
        };

        let iframe_fetch = match request_data.headers.get("sec-fetch-dest") {
            None => false,
            Some(result) => match result.to_str() {
                Ok(dest) => dest == "iframe",
                Err(_) => false,
            },
        };

        if document_fetch
            && request_data
                .uri
                .host()
                .is_some_and(|host| self.host_is_client_bootstrap(host))
        {
            let route_matches = self.serves_client_bootstrap(&request_data.uri);
            if bootstrap_route_diagnostics_enabled() {}
            if !route_matches {
                return Ok(());
            }
        }

        if document_fetch && request_data.uri.host() == Some(crate::COLLECT_HOST) {
            return Ok(());
        }

        // login.local handoff pages are MITM-bypass static HTML (see LoginHandoffHelper).
        // They do not need the automation websocket or URL polling — only a Continue click.
        // Cookie capture runs in the MITM layer (CaptureHelper); scripts load after the user
        // navigates to the real sign-in site (referer + WindowID attribution).
        if document_fetch && request_data.uri.host() == Some(LOGIN_HOST) {
            return Ok(());
        }

        if should_skip_automation_html_injection(request_data.uri.path()) {
            return Ok(());
        }

        if document_fetch || iframe_fetch {
            let attributed = self.should_inject_automation_scripts(request_data);
            if !attributed {
                if document_fetch && automation_injection_diagnostics_enabled() {
                    let request_uri = request_data.uri.to_string();
                    let window_id =
                        window_id_from_request(&request_data.headers, request_uri.as_str());
                    let _window_owner_matches = window_id.as_deref().is_some_and(|id| {
                        self.navigation_registry.lookup(id).as_deref() == Some(self.origin.as_str())
                    });
                    let _window_has_other_owner = window_id.as_deref().is_some_and(|id| {
                        self.navigation_registry
                            .lookup(id)
                            .is_some_and(|owner| owner != self.origin)
                    });
                    let _referer_owner_matches = window_id_from_referer(&request_data.headers)
                        .as_deref()
                        .is_some_and(|id| {
                            self.navigation_registry.lookup(id).as_deref()
                                == Some(self.origin.as_str())
                        });
                }
                return Ok(());
            }
        }

        if document_fetch && status.is_redirection() {
            return Ok(());
        }

        let bootstrap_page = request_data
            .uri
            .host()
            .is_some_and(|host| self.host_is_client_bootstrap(host));
        if !should_inject_into_response_body(bootstrap_page, contents) {
            return Ok(());
        }

        self.relax_csp_for_automation(headers, nonce_value.as_str());

        if bootstrap_page {
            headers.insert("cache-control", HeaderValue::from_static("no-store"));
        }

        if document_fetch {
            let _original_body_bytes = contents.len();

            // bootstrap.local only needs the transport bundle for WebSocket registration.
            // Stealth/observe helpers run on real navigations (google.com, etc.).
            if !bootstrap_page {
                if self
                    .scripts_enabled
                    .contains(&BrowserScriptKind::EventHelper)
                {
                    self.inject_enabled_script(
                        contents,
                        "___product_os_event_helper",
                        bootstrap_page,
                    );
                }

                if self
                    .scripts_enabled
                    .contains(&BrowserScriptKind::ElementHelper)
                {
                    self.inject_enabled_script(
                        contents,
                        "___product_os_element_helper",
                        bootstrap_page,
                    );
                }

                if self
                    .scripts_enabled
                    .contains(&BrowserScriptKind::CanvasAudioHelper)
                {
                    self.inject_enabled_script(
                        contents,
                        "___product_os_canvas_audio_helper",
                        bootstrap_page,
                    );
                }

                if self
                    .scripts_enabled
                    .contains(&BrowserScriptKind::WebglHelper)
                {
                    self.inject_enabled_script(
                        contents,
                        "___product_os_webgl_helper",
                        bootstrap_page,
                    );
                }

                if self
                    .scripts_enabled
                    .contains(&BrowserScriptKind::NavigatorHelper)
                {
                    self.inject_enabled_script(
                        contents,
                        "___product_os_navigator_helper",
                        bootstrap_page,
                    );
                }

                if self
                    .scripts_enabled
                    .contains(&BrowserScriptKind::WindowHelper)
                {
                    self.inject_enabled_script(
                        contents,
                        "___product_os_window_helper",
                        bootstrap_page,
                    );
                }

                if self
                    .scripts_enabled
                    .contains(&BrowserScriptKind::PageSnapshot)
                {
                    self.inject_enabled_script(
                        contents,
                        "___product_os_page_snapshot_helper",
                        bootstrap_page,
                    );
                }

                if self
                    .scripts_enabled
                    .contains(&BrowserScriptKind::ScreenshotHelper)
                {
                    self.inject_enabled_script(
                        contents,
                        "___product_os_screenshot_helper",
                        bootstrap_page,
                    );
                }
            }

            // automation_helpers must load before proxy/iframe handlers (they define ___makeid, ___construct_client_instruction, etc.).
            if self.should_inject_automation_transport_bundle() {
                let _ = self.inject_automation_transport_bundle(
                    contents,
                    bootstrap_page,
                    nonce_value.as_str(),
                );
            } else {
                if self
                    .scripts_enabled
                    .contains(&BrowserScriptKind::AutomationHelpers)
                {
                    self.inject_enabled_script(
                        contents,
                        "___product_os_automation_helper",
                        bootstrap_page,
                    );
                }

                if self.should_use_automation_worker_bridge() {
                    self.inject_enabled_script(
                        contents,
                        "___product_os_automation_worker_bridge",
                        bootstrap_page,
                    );
                }

                if self.should_inject_document_proxy_handler() {
                    self.inject_enabled_script(
                        contents,
                        "___product_os_proxy_helper",
                        bootstrap_page,
                    );
                }
            }
            if bootstrap_page && bootstrap_route_diagnostics_enabled() {
                let _transport_marker = self
                    .masking
                    .get_identifier_value("___pos_automation_transport_booted")
                    .is_some_and(|marker| contents.contains(marker));
            }
            if !bootstrap_page && automation_injection_diagnostics_enabled() {
                let _injected = |id: &str| self.script_already_injected(contents, id);
            }
        }

        if iframe_fetch {
            if self
                .scripts_enabled
                .contains(&BrowserScriptKind::EventHelper)
            {
                self.inject_enabled_script(contents, "___product_os_event_helper", bootstrap_page);
            }

            if self
                .scripts_enabled
                .contains(&BrowserScriptKind::ElementHelper)
            {
                self.inject_enabled_script(
                    contents,
                    "___product_os_element_helper",
                    bootstrap_page,
                );
            }

            if self
                .scripts_enabled
                .contains(&BrowserScriptKind::CanvasAudioHelper)
            {
                self.inject_enabled_script(
                    contents,
                    "___product_os_canvas_audio_helper",
                    bootstrap_page,
                );
            }

            if self
                .scripts_enabled
                .contains(&BrowserScriptKind::WebglHelper)
            {
                self.inject_enabled_script(contents, "___product_os_webgl_helper", bootstrap_page);
            }

            if self
                .scripts_enabled
                .contains(&BrowserScriptKind::NavigatorHelper)
            {
                self.inject_enabled_script(
                    contents,
                    "___product_os_navigator_helper",
                    bootstrap_page,
                );
            }

            if self
                .scripts_enabled
                .contains(&BrowserScriptKind::WindowHelper)
            {
                self.inject_enabled_script(contents, "___product_os_window_helper", bootstrap_page);
            }

            if self
                .scripts_enabled
                .contains(&BrowserScriptKind::PageSnapshot)
            {
                self.inject_enabled_script(
                    contents,
                    "___product_os_page_snapshot_helper",
                    bootstrap_page,
                );
            }

            if self
                .scripts_enabled
                .contains(&BrowserScriptKind::ScreenshotHelper)
            {
                self.inject_enabled_script(
                    contents,
                    "___product_os_screenshot_helper",
                    bootstrap_page,
                );
            }

            if self.should_inject_iframe_automation_bundle() {
                let _ = self.inject_iframe_automation_bundle(
                    contents,
                    bootstrap_page,
                    nonce_value.as_str(),
                );
            } else {
                if self
                    .scripts_enabled
                    .contains(&BrowserScriptKind::AutomationHelpers)
                {
                    self.inject_enabled_script(
                        contents,
                        "___product_os_automation_helper",
                        bootstrap_page,
                    );
                }

                if self
                    .scripts_enabled
                    .contains(&BrowserScriptKind::AutomationIframeHandler)
                {
                    self.inject_enabled_script(
                        contents,
                        "___product_os_iframe_helper",
                        bootstrap_page,
                    );
                }
            }
        }

        Ok(())
    }

    async fn alter_raw_response(
        &self,
        status: &mut StatusCode,
        headers: &mut HeaderMap,
        body: &mut Vec<u8>,
        request_data: &RequestData,
    ) -> Result<(), ()> {
        // Handle persisting
        for actor in self.actors.get_actors() {
            let _ = actor
                .act_on_http_response(status, headers, body, request_data)
                .await;
        }

        Ok(())
    }

    async fn alter_request(
        &self,
        uri: &mut String,
        method: &mut Method,
        headers: &mut HeaderMap,
        body: &mut Vec<u8>,
    ) -> Result<(), ()> {
        let endpoint = self
            .masking
            .get_identifier_value("___socket_endpoint")
            .unwrap();
        let route = self.ws_route_segment();
        if !uri.contains(endpoint) {
            if let Some(token) = route_token_from_uri(uri.as_str()) {
                if token != route.as_str()
                    && (token.starts_with(WS_ROUTE_PREFIX)
                        || token.starts_with("ws-")
                        || is_masked_route_segment(token))
                {
                    return Ok(());
                }
            }
        }
        if uri.contains(endpoint) {
            // The browser page is HTTPS, so its browser-facing automation connection must
            // remain WSS. The trusted worker proxy terminates that TLS hop and may downgrade
            // only the registered loopback hop to plain WS when the relay runtime is attached.
            let mut replacement_uri = String::from("wss://");
            replacement_uri.push_str(self.host.as_str());
            replacement_uri.push(':');
            replacement_uri.push_str(self.port.to_string().as_str());
            replacement_uri.push_str(self.listener_endpoint_name.as_str());

            *uri = self
                .socket_masking_replacer
                .replace(uri.as_str(), replacement_uri)
                .to_string();
        }

        // Headless Chromium sends `HeadlessChrome/<version>` — rewrite outbound requests to `Chrome/<version>`.
        apply_headless_user_agent_header_rewrite(&self.browser_config, headers);

        // Stealth header injection (only inject missing headers)
        if self.browser_config.stealth_headers.unwrap_or(false) {
            if !headers.contains_key("accept-language") {
                let languages = self
                    .browser_config
                    .stealth_languages
                    .clone()
                    .unwrap_or_else(|| vec!["en-US".to_string(), "en".to_string()]);
                let accept_lang = languages
                    .iter()
                    .enumerate()
                    .map(|(i, l)| {
                        if i == 0 {
                            l.to_owned()
                        } else {
                            format!("{};q={:.1}", l, 1.0 - (i as f64 * 0.1).min(0.9))
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                if let Ok(v) = product_os_request::HeaderValue::from_str(&accept_lang) {
                    headers.insert("accept-language", v);
                }
            }

            if !headers.contains_key("upgrade-insecure-requests") {
                let dest = headers
                    .get("sec-fetch-dest")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if dest == "document" || dest.is_empty() {
                    if let Ok(v) = product_os_request::HeaderValue::from_str("1") {
                        headers.insert("upgrade-insecure-requests", v);
                    }
                }
            }

            if self.browser_config.kind == "chromium" || self.browser_config.kind == "chrome" {
                let request_ua = headers
                    .get("user-agent")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                let chrome_version = self
                    .custom_user_agent
                    .as_ref()
                    .and_then(|ua| {
                        if ua.version.is_empty() {
                            None
                        } else {
                            ua.version.split('.').next().map(str::to_string)
                        }
                    })
                    .or_else(|| request_ua.as_deref().and_then(chrome_major_version_from_ua));
                let platform = self
                    .custom_user_agent
                    .as_ref()
                    .filter(|ua| !ua.platform.is_empty())
                    .map(|ua| ua.platform.clone())
                    .or_else(|| {
                        request_ua
                            .as_deref()
                            .and_then(client_hints_platform_from_ua)
                    })
                    .unwrap_or_else(|| "macOS".to_string());

                if !headers.contains_key("sec-ch-ua") {
                    if let Some(chrome_version) = chrome_version {
                        let sec_ch_ua = format!(
                            "\"Not A(Brand\";v=\"99\", \"Google Chrome\";v=\"{chrome_version}\", \"Chromium\";v=\"{chrome_version}\""
                        );
                        if let Ok(v) = product_os_request::HeaderValue::from_str(&sec_ch_ua) {
                            headers.insert("sec-ch-ua", v);
                        }
                    }
                }
                if !headers.contains_key("sec-ch-ua-mobile") {
                    if let Ok(v) = product_os_request::HeaderValue::from_str("?0") {
                        headers.insert("sec-ch-ua-mobile", v);
                    }
                }
                if !headers.contains_key("sec-ch-ua-platform") {
                    let platform_quoted = format!("\"{platform}\"");
                    if let Ok(v) = product_os_request::HeaderValue::from_str(&platform_quoted) {
                        headers.insert("sec-ch-ua-platform", v);
                    }
                }
            }
        }

        if let Some(window_id) = window_id_from_request(headers, uri.as_str()) {
            register_window_if_attributed(
                &self.navigation_registry,
                window_id.as_str(),
                self.origin.as_str(),
                headers,
            );
        }

        // Handle persisting
        for actor in self.actors.get_actors() {
            let _ = actor.act_on_http_request(uri, method, headers, body).await;
        }

        Ok(())
    }

    async fn bypass_request(
        &self,
        uri: &mut String,
        _method: &mut Method,
        _headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
    ) -> Result<Option<BeforeResult>, ()> {
        let uri_path = proxy_uri_path_without_query(uri.as_str());

        if self.is_foreign_client_route_path(uri_path.as_str()) {
            return Ok(None);
        }

        if uri_path.eq(self
            .generate_script_filepath("___product_os_proxy_helper")
            .as_str())
        {
            match self.add_automation_proxy_handler().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if uri_path.eq(self
            .generate_script_filepath("___product_os_iframe_helper")
            .as_str())
        {
            match self.add_automation_iframe_handler().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if uri_path.eq(self
            .generate_script_filepath("___product_os_event_helper")
            .as_str())
        {
            match self.add_event_helper().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if uri_path.eq(self
            .generate_script_filepath("___product_os_element_helper")
            .as_str())
        {
            match self.add_element_helper().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if uri_path.eq(self
            .generate_script_filepath("___product_os_automation_helper")
            .as_str())
        {
            match self.add_automation_helpers().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if uri_path.eq(self
            .generate_script_filepath("___product_os_navigator_helper")
            .as_str())
        {
            match self.add_navigator_helper().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if uri_path.eq(self
            .generate_script_filepath("___product_os_window_helper")
            .as_str())
        {
            match self.add_window_helper().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if uri_path.eq(self
            .generate_script_filepath("___product_os_automation_worker")
            .as_str())
        {
            if automation_injection_diagnostics_enabled() {}
            match self.add_automation_worker().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if uri_path.eq(self
            .generate_script_filepath("___product_os_automation_worker_bridge")
            .as_str())
        {
            match self.add_automation_worker_bridge().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if uri_path.eq(self
            .generate_script_filepath("___product_os_shared_worker_helper")
            .as_str())
        {
            match self.add_shared_worker_helper().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if uri_path.eq(self
            .generate_script_filepath("___product_os_webgl_helper")
            .as_str())
        {
            match self.add_webgl_helper().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if uri_path.eq(self
            .generate_script_filepath("___product_os_canvas_audio_helper")
            .as_str())
        {
            match self.add_canvas_audio_helper().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if uri_path.eq(self
            .generate_script_filepath("___product_os_page_snapshot_helper")
            .as_str())
        {
            match self.add_page_snapshot_helper().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if uri_path.eq(self
            .generate_script_filepath("___product_os_screenshot_helper")
            .as_str())
        {
            match self.add_screenshot_helper().await {
                Some(script) => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(script.to_owned()))
                        .unwrap(),
                ))),
                None => Ok(Some(BeforeResult::Bypass(
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/javascript")
                        .body(BodyBytes::from(String::from(
                            "function script_unknown() {}",
                        )))
                        .unwrap(),
                ))),
            }
        } else if self
            .browser_config
            .stealth_block_detection_scripts
            .unwrap_or(false)
            && self.is_blocked_detection_script(uri)
        {
            Ok(Some(BeforeResult::Bypass(
                Response::builder()
                    .status(StatusCode::OK)
                    .header("content-type", "text/javascript")
                    .body(BodyBytes::from(String::from("(function(){})()")))
                    .unwrap(),
            )))
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod headless_user_agent_tests {
    use super::*;
    use product_os_request::HeaderMap;

    #[test]
    fn rewrite_headless_chrome_user_agent_strips_token() {
        let ua = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/131.0.6778.109 Safari/537.36";
        assert_eq!(
            rewrite_headless_chrome_user_agent(ua),
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.6778.109 Safari/537.36"
        );
    }

    #[test]
    fn chrome_major_version_from_headless_ua() {
        let ua = "Mozilla/5.0 HeadlessChrome/131.0.6778.109 Safari/537.36";
        assert_eq!(chrome_major_version_from_ua(ua).as_deref(), Some("131"));
    }

    #[test]
    fn safe_request_origin_omits_path_query_and_fragment() {
        let uri: Uri = "https://example.test:8443/private/path?token=secret#fragment"
            .parse()
            .unwrap();
        assert_eq!(safe_request_origin(&uri), "https://example.test:8443");
    }

    #[test]
    fn apply_headless_user_agent_header_rewrite_updates_header() {
        let mut config = Browser::default();
        config.kind = "chromium".to_string();
        config.headless = true;

        let mut headers = HeaderMap::new();
        headers.insert(
            "user-agent",
            product_os_request::HeaderValue::from_static(
                "Mozilla/5.0 HeadlessChrome/131.0.6778.109 Safari/537.36",
            ),
        );

        apply_headless_user_agent_header_rewrite(&config, &mut headers);

        assert_eq!(
            headers.get("user-agent").and_then(|v| v.to_str().ok()),
            Some("Mozilla/5.0 Chrome/131.0.6778.109 Safari/537.36")
        );
    }

    #[test]
    fn configured_user_agent_overrides_headless_rewrite() {
        let mut config = Browser::default();
        config.kind = "chromium".to_string();
        config.headless = true;
        config.identifiers.user_agent =
            Some("Mozilla/5.0 Custom Chrome/120.0.0.0 Safari/537.36".to_string());

        let incoming = "Mozilla/5.0 HeadlessChrome/131.0.6778.109 Safari/537.36";
        assert_eq!(
            effective_headless_user_agent(&config, incoming),
            "Mozilla/5.0 Custom Chrome/120.0.0.0 Safari/537.36"
        );
    }

    #[test]
    fn mask_identifiers_apply_masks_mixed_case_tokens() {
        let mut masking = MaskIdentifiers::new(true);
        masking.ensure_identifiers(&[
            "___pageSnapshot".to_string(),
            "___channel_port1".to_string(),
        ]);
        let script = "window.___pageSnapshot(); ___channel_port1.postMessage();";
        let masked = masking.apply_to_script(script);
        assert!(!masked.contains("___pageSnapshot"));
        assert!(!masked.contains("___channel_port1"));
    }

    #[test]
    fn automation_global_names_exposes_masked_values_for_concealment() {
        let masking = MaskIdentifiers::new(true);
        let names = masking.automation_global_names();

        assert!(names.iter().all(|name| !name.is_empty()));
        assert!(names.iter().all(|name| !name.starts_with("___")));
    }

    #[test]
    fn injection_never_treats_javascript_as_a_document_when_fetch_headers_are_missing() {
        assert!(!should_inject_into_response_body(
            false,
            "const uZXDNSbd5IhtEZcQS2xuTr = () => {};"
        ));
        assert!(should_inject_into_response_body(
            false,
            "<!doctype html><html><head></head><body></body></html>"
        ));
    }

    #[test]
    fn automation_helper_reports_all_console_levels_without_self_feedback() {
        let Some(asset_dir) = std::env::var_os("PRODUCT_OS_BROWSER_ASSET_DIR") else {
            eprintln!("PRODUCT_OS_BROWSER_ASSET_DIR is unset; skipping asset-content assertions");
            return;
        };
        let helper_path = std::path::PathBuf::from(asset_dir)
            .join("scripts/automation_helpers.js");
        let Ok(helper) = std::fs::read_to_string(helper_path) else {
            eprintln!("proprietary automation helper is not present in this source package; skipping asset-content assertions");
            return;
        };
        for level in ["error", "warn", "info", "log", "debug"] {
            assert!(helper.contains(&format!("\"{level}\"")));
        }
        assert!(helper.contains("text.indexOf(\"[product-os-automation\") !== 0"));
        assert!(helper.contains("page.console_\" + level"));
    }
}
