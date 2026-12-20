//! Browser configuration types for Product OS Browser
//!
//! This module defines all configuration structures needed for browser automation,
//! including browser settings, network proxies, VPN configuration, and key-value stores.

use product_os_configuration::{ConfigError, ProductOSConfig};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::string::String;
use std::vec::Vec;

/// Configuration for popup dismissal selectors.
///
/// Popups are automatically detected and dismissed based on these selectors.
/// Common selectors apply to all sites, while site-specific selectors
/// are used for particular domains.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PopupSelectors {
    /// Common popup selectors that apply to all sites
    pub common: Vec<String>,

    /// Site-specific popup selectors keyed by domain
    pub site_specific: BTreeMap<String, Vec<String>>,
}

impl Default for PopupSelectors {
    fn default() -> Self {
        Self {
            common: vec![
                "button:has-text('Accept')".into(),
                "button:has-text('Close')".into(),
                "[class*='close']".into(),
                "[data-testid*='close']".into(),
                ".modal-close".into(),
                ".cookie-accept".into(),
                "[aria-label*='close']".into(),
                "[aria-label*='dismiss']".into(),
            ],
            site_specific: BTreeMap::new(),
        }
    }
}

/// Bot detection avoidance features that can be individually enabled or disabled.
///
/// Each feature adds overhead but improves stealth. Features can be selectively
/// disabled for debugging or performance testing.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotDetectionFeatures {
    /// Automatically detect and dismiss popups with frequency reduction after success.
    ///
    /// When enabled, the browser will try to dismiss popups at strategic points
    /// (before interactions, after errors, during waits) and track which selectors
    /// have already been dismissed to avoid redundant clicks.
    ///
    /// Disable if: Site has no popups or causes conflicts
    #[serde(default = "default_true")]
    pub adaptive_popup_handling: bool,

    /// Verify text actually entered into fields and retry on failure.
    ///
    /// When enabled, after filling a form field, the browser will verify the text
    /// was actually entered by reading it back. If verification fails (e.g., due to
    /// a popup blocking the input), it will retry with popup dismissal.
    ///
    /// Disable if: Simple sites where verification adds unnecessary overhead
    #[serde(default = "default_true")]
    pub verified_input_retry: bool,

    /// Add gaussian noise to delays for more human-like timing variation.
    ///
    /// When enabled, random delays will include small gaussian noise variations
    /// to make timing patterns less predictable and more human-like.
    ///
    /// Disable if: Performance testing or debugging (predictable timings needed)
    #[serde(default = "default_true")]
    pub enhanced_random_delays: bool,

    /// Intelligently classify redirect vs data responses.
    ///
    /// When enabled, the browser will distinguish between redirect instructions
    /// and actual data responses, waiting for the real data endpoint instead of
    /// capturing intermediate redirect responses.
    ///
    /// Disable if: All responses should be captured as-is
    #[serde(default = "default_true")]
    pub response_monitoring: bool,

    /// Inject runtime scripts to mask automation signals.
    ///
    /// When enabled, JavaScript will be injected to override `navigator.webdriver`,
    /// add missing `window.chrome` objects, and mask other automation signals.
    ///
    /// Disable if: Already handled by launch flags or causes conflicts
    #[serde(default = "default_true")]
    pub stealth_script_injection: bool,
}

impl Default for BotDetectionFeatures {
    fn default() -> Self {
        Self {
            adaptive_popup_handling: true,
            verified_input_retry: true,
            enhanced_random_delays: true,
            response_monitoring: true,
            stealth_script_injection: true,
        }
    }
}

/// Helper function for serde default values
#[inline]
fn default_true() -> bool {
    true
}

fn default_screenshot_max_document_height() -> u32 {
    16000
}

fn default_screenshot_chunk_overlap_px() -> u32 {
    120
}

fn default_screenshot_slice_settle_ms() -> u64 {
    200
}

fn default_screenshot_max_chunks() -> u32 {
    40
}

/// Human behavior simulation configuration.
///
/// Controls the timing delays to simulate human-like interaction patterns.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanBehavior {
    /// Minimum milliseconds between keystrokes when typing
    #[serde(default = "default_typing_min")]
    pub typing_min_ms: u64,

    /// Maximum milliseconds between keystrokes when typing
    #[serde(default = "default_typing_max")]
    pub typing_max_ms: u64,

    /// Minimum milliseconds delay between actions
    #[serde(default = "default_action_min")]
    pub action_delay_min_ms: u64,

    /// Maximum milliseconds delay between actions
    #[serde(default = "default_action_max")]
    pub action_delay_max_ms: u64,

    /// Whether to add gaussian noise to delays
    #[serde(default = "default_true")]
    pub gaussian_noise: bool,
}

impl Default for HumanBehavior {
    fn default() -> Self {
        Self {
            typing_min_ms: 80,
            typing_max_ms: 180,
            action_delay_min_ms: 500,
            action_delay_max_ms: 1500,
            gaussian_noise: true,
        }
    }
}

#[inline]
fn default_typing_min() -> u64 {
    80
}

#[inline]
fn default_typing_max() -> u64 {
    180
}

#[inline]
fn default_action_min() -> u64 {
    500
}

#[inline]
fn default_action_max() -> u64 {
    1500
}

/// Browser mode enumeration
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum BrowserMode {
    /// Socket-based communication mode
    #[default]
    Socket,
    /// Custom communication mode
    Custom,
}

/// Browser render mode enumeration
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum BrowserRenderMode {
    /// Standard rendering
    #[default]
    Standard,
    /// Accelerated rendering
    Accelerated,
    /// Software rendering
    Software,
}

/// Browser network configuration
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BrowserNetwork {
    /// Minimum port number for browser debugging
    pub port_min: u16,
    /// Maximum port number for browser debugging
    pub port_max: u16,
}

/// Browser logging configuration
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserLogging {
    /// Enable structured tracing logs for browser lifecycle and automation.
    #[serde(default = "default_true")]
    pub enable: bool,
    /// Tracing level when no `RUST_LOG` env is set: `info`, `debug`, `warn`, or `off`.
    #[serde(default = "default_log_level")]
    pub level: String,
    /// Optional path to log file (reserved for future file sink).
    pub path: Option<String>,
}

fn default_log_level() -> String {
    "info".to_string()
}

impl Default for BrowserLogging {
    fn default() -> Self {
        Self {
            enable: true,
            level: default_log_level(),
            path: None,
        }
    }
}

/// Browser identifiers configuration
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserIdentifiers {
    /// Custom user agent string
    pub user_agent: Option<String>,
    /// Accept-Language header value
    pub accept_language: Option<String>,
    /// Timezone identifier
    pub timezone: Option<String>,
    /// On-click identifier attribute
    pub on_click_identifier: String,
    /// Window identifier string
    pub window_identifier: String,
    /// Anchor reference string
    pub anchor_reference: String,
}

impl Default for BrowserIdentifiers {
    fn default() -> Self {
        Self {
            user_agent: None,
            accept_language: None,
            timezone: None,
            on_click_identifier: String::from("data-on-click"),
            window_identifier: String::from("_blank"),
            anchor_reference: String::from("#"),
        }
    }
}

/// File format enumeration for browser data export
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProductOSFileFormat {
    /// CSV format
    #[serde(rename = "csv")]
    #[default]
    Csv,
    /// JSON format
    #[serde(rename = "json")]
    Json,
}

/// Shadow Mode — user-invisible browser (headed off-screen or OS-hidden by default).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ShadowMode {
    /// Window on the user's display (debug, collect flows).
    Visible,
    /// Headed browser with window hidden (off-screen or post-launch OS hide).
    OffScreen,
}

impl Default for ShadowMode {
    fn default() -> Self {
        Self::Visible
    }
}

impl ShadowMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "visible" | "on" | "show" => Some(Self::Visible),
            "offscreen" | "off_screen" | "off-screen" | "shadow" => Some(Self::OffScreen),
            _ => None,
        }
    }
}

/// Default off-screen window position for Shadow Mode (Chromium `--window-position`).
pub const SHADOW_OFFSCREEN_X: i32 = -32000;
pub const SHADOW_OFFSCREEN_Y: i32 = -32000;

fn default_shadow_mode_visible() -> ShadowMode {
    ShadowMode::Visible
}

/// Browser configuration
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Browser {
    /// Browser engine kind (e.g., "chromium", "firefox", "webview")
    pub kind: String,
    /// Browser mode (socket or custom)
    pub mode: BrowserMode,
    /// Path to browser executable
    pub path: Option<String>,
    /// Path to browser binary (alias for path)
    pub binary_path: Option<String>,
    /// User profile directory path
    pub profile_path: Option<String>,
    /// Whether to run in headless mode (`false` = headed, the default).
    pub headless: bool,
    /// Shadow Mode — hide the window from the user while keeping a headed engine (default `visible`).
    #[serde(default = "default_shadow_mode_visible")]
    pub shadow_mode: ShadowMode,
    /// Window width in pixels
    pub window_width: u32,
    /// Window height in pixels
    pub window_height: u32,
    /// User data directory
    pub user_data_dir: Option<String>,
    /// Browser preferences
    pub preferences: Vec<String>,
    /// Additional browser arguments
    pub args: Vec<String>,
    /// Network configuration
    pub network: BrowserNetwork,
    /// Automation and bot detection configuration
    pub automation: BrowserAutomation,
    /// Logging configuration
    pub logging: BrowserLogging,
    /// Browser identifiers (user agent, timezone, etc.)
    pub identifiers: BrowserIdentifiers,
    /// Render mode
    pub render_mode: BrowserRenderMode,
    /// Enable development tools
    pub enable_dev_tools: bool,
    /// Discard browser engine stdout/stderr (reduces Chrome/Firefox process noise).
    #[serde(default = "default_true")]
    pub suppress_engine_output: bool,
    /// Automatically start the browser
    pub auto_start: bool,
    /// Enable stealth chromium flags for bot detection avoidance
    pub stealth_chromium_flags: Option<bool>,
    /// Stealth window width (for randomization)
    pub stealth_window_width: Option<u32>,
    /// Stealth window height (for randomization)
    pub stealth_window_height: Option<u32>,
    /// Disable HTTP/2 for stealth
    pub stealth_http2_disabled: Option<bool>,
    /// Perform HEAD check before downloading content
    pub head_check: bool,
    /// Regex pattern for matching document content types
    pub document_matcher: String,
    /// Socket host for communication
    pub socket_host: Option<String>,
    /// Socket port for communication
    pub socket_port: Option<u16>,
    /// Socket endpoint path
    pub socket_endpoint: Option<String>,
    /// Socket identifier
    pub socket_identifier: Option<String>,
    /// Use the trusted-proxy TLS termination and a loopback HTTP hop for the private automation
    /// WebSocket. This is selected by the in-process relay runtime, not user configuration.
    #[serde(skip)]
    pub socket_use_http: bool,
    /// Per-client bootstrap/WSS path segment (`c-{origin}` legacy, or opaque token when masking).
    pub ws_route_segment: Option<String>,
    /// Per-client bootstrap hostname alias (e.g. `x7k2m9p4q1.local`) when script masking is on.
    pub bootstrap_host_alias: Option<String>,

    // Actor/automation fields
    /// Maximum scroll attempts
    pub max_scrolls: usize,
    /// Click matcher regex
    pub on_click_matcher: String,
    /// Maximum click attempts
    pub max_click_attempts: usize,
    /// Maximum successful clicks
    pub max_success_clicks: usize,
    /// XPath search for buttons
    pub button_x_path_search: String,

    // Multi-instance fields
    /// Allow multiple browser instances
    pub multi_instance: bool,
    /// Number of instances to create
    pub instances: usize,
    /// Enable multiple windows
    pub multi_window: bool,
    /// Number of windows
    pub windows: usize,

    // Retry/wait configuration
    /// Retry count for busy state
    pub busy_retry: usize,
    /// Wait time (ms) when busy
    pub busy_wait: usize,
    /// Wait for actions to complete
    pub wait_for_actions: bool,

    // Debug and scripts
    /// Enable debug mode
    pub debug: bool,
    /// When false, automation scripts keep `___` identifiers and literal script paths (no obfuscation).
    pub script_masking_enabled: Option<bool>,
    /// Scripts to execute
    pub scripts: Vec<String>,
    /// When true, an empty [`Self::scripts`] list means no MITM script injection (per-session `none` profile).
    #[serde(default)]
    pub automation_scripts_explicit: bool,
    /// Path to scripts directory
    pub scripts_path: String,

    // Browser automation type
    /// Browser automation configuration
    pub browser_automation: Option<BrowserAutomation>,

    // Stealth fields
    /// Enable stealth mode
    pub stealth_enabled: Option<bool>,
    /// Stealth webdriver property
    pub stealth_webdriver: Option<bool>,
    /// Stealth cookie enabled property
    pub stealth_cookie_enabled: Option<bool>,
    /// Stealth do not track
    pub stealth_do_not_track: Option<bool>,
    /// Stealth global privacy control
    pub stealth_global_privacy_control: Option<bool>,
    /// Stealth online property
    pub stealth_online: Option<bool>,
    /// Stealth PDF viewer
    pub stealth_pdf_viewer: Option<bool>,
    /// Stealth notification permission
    pub stealth_notification_permission: Option<bool>,
    /// Stealth trusted events
    pub stealth_trusted_events: Option<bool>,
    /// Stealth open shadow DOM
    pub stealth_open_shadow_dom: Option<bool>,
    /// Stealth track opened windows
    pub stealth_track_opened_windows: Option<bool>,
    /// Stealth native function toString
    pub stealth_native_function_tostring: Option<bool>,
    /// Stealth conceal globals
    pub stealth_conceal_globals: Option<bool>,
    /// Stealth realistic input
    pub stealth_realistic_input: Option<bool>,
    /// Stealth realistic mouse
    pub stealth_realistic_mouse: Option<bool>,
    /// Stealth focus events
    pub stealth_focus_events: Option<bool>,
    /// Stealth chrome object
    pub stealth_chrome_object: Option<bool>,
    /// Stealth window properties
    pub stealth_window_properties: Option<bool>,
    /// Stealth performance
    pub stealth_performance: Option<bool>,
    /// Stealth timing noise
    pub stealth_timing_noise: Option<bool>,
    /// Stealth speech synthesis
    pub stealth_speech_synthesis: Option<bool>,
    /// Stealth gamepad API
    pub stealth_gamepad: Option<bool>,
    /// Stealth media features
    pub stealth_media_features: Option<bool>,
    /// Stealth document focus
    pub stealth_document_focus: Option<bool>,
    /// Stealth navigator enhanced
    pub stealth_navigator_enhanced: Option<bool>,
    /// Stealth navigator chromium
    pub stealth_navigator_chromium: Option<bool>,
    /// Stealth navigator gecko
    pub stealth_navigator_gecko: Option<bool>,
    /// Stealth WebGL
    pub stealth_webgl: Option<bool>,
    /// Stealth canvas fingerprinting
    pub stealth_canvas: Option<bool>,
    /// Stealth audio fingerprinting
    pub stealth_audio: Option<bool>,
    /// Stealth fonts fingerprinting
    pub stealth_fonts: Option<bool>,
    /// Stealth performance timing
    pub stealth_performance_timing: Option<bool>,
    /// Stealth requestAnimationFrame
    pub stealth_raf: Option<bool>,
    /// Stealth iframe contentWindow
    pub stealth_iframe: Option<bool>,
    /// Stealth hardware concurrency
    pub stealth_hardware_concurrency: Option<u32>,
    /// Stealth device memory
    pub stealth_device_memory: Option<u32>,
    /// Stealth max touch points
    pub stealth_max_touch_points: Option<u32>,
    /// WebGL vendor
    pub stealth_webgl_vendor: Option<String>,
    /// WebGL renderer
    pub stealth_webgl_renderer: Option<String>,
    /// WebRTC mode
    pub stealth_webrtc: Option<String>,
    /// Mouse jitter radius
    pub stealth_mouse_jitter_radius: Option<u32>,
    /// Timing noise range
    pub stealth_timing_noise_range: Option<u32>,
    /// Languages list
    pub stealth_languages: Option<Vec<String>>,
    /// Canvas seed for fingerprinting
    pub stealth_canvas_seed: Option<u64>,
    /// Audio seed for fingerprinting
    pub stealth_audio_seed: Option<u64>,
    /// Blocked script patterns
    pub stealth_blocked_script_patterns: Option<Vec<String>>,
    /// CSP relaxation (stealth mode)
    pub stealth_csp_relaxation: Option<bool>,
    /// Relax CSP on pages where automation scripts are injected (default: on when scripts are enabled).
    pub automation_csp_relaxation: Option<bool>,
    /// Additional CSP source expressions allowed for page scripts while automation CSP
    /// relaxation is enabled. Keep this an explicit origin allowlist for sites whose own
    /// cross-origin scripts are required (for example, login challenge SDKs).
    pub automation_csp_script_sources: Option<Vec<String>>,
    /// Inline automation scripts on third-party HTML instead of external `<script src>` (avoids strict CSP blocking MITM script URLs).
    pub automation_inline_scripts: Option<bool>,
    /// SharedWorker automation transport: `off`, `fallback` (document first), or `always`.
    pub automation_worker_mode: Option<String>,
    /// Verbose `console.log` from injected automation scripts (WebSocket connect, send/recv, script load).
    pub automation_client_debug: Option<bool>,
    /// Stealth headers
    pub stealth_headers: Option<bool>,
    /// Block detection scripts
    pub stealth_block_detection_scripts: Option<bool>,
    /// Resist fingerprinting (Gecko)
    pub stealth_resist_fingerprinting: Option<bool>,
    /// Gecko preferences for stealth
    pub stealth_gecko_preferences: Option<bool>,

    /// Restore native canvas toDataURL during screenshot capture (stealth bypass for capture only)
    #[serde(default = "default_true")]
    pub screenshot_restore_native_canvas: bool,
    /// Maximum stitched document height for scroll-stitch screenshots (pixels)
    #[serde(default = "default_screenshot_max_document_height")]
    pub screenshot_max_document_height: u32,
    /// Vertical overlap between full-page viewport slices (pixels)
    #[serde(default = "default_screenshot_chunk_overlap_px")]
    pub screenshot_chunk_overlap_px: u32,
    /// Wait after scroll before capturing each slice (milliseconds)
    #[serde(default = "default_screenshot_slice_settle_ms")]
    pub screenshot_slice_settle_ms: u64,
    /// Pre-scroll to bottom before full-page capture to trigger lazy-loaded content
    #[serde(default = "default_true")]
    pub screenshot_lazy_load_pass: bool,
    /// Maximum number of viewport slices for full-page capture
    #[serde(default = "default_screenshot_max_chunks")]
    pub screenshot_max_chunks: u32,

    // Engine startup
    /// Initial URL loaded when the engine starts (HTTPS through the MITM proxy or a local file URL).
    pub startup_url: Option<String>,

    // Socket configuration
    /// Mask socket communication
    pub socket_masked: Option<bool>,

    // Browser identification
    /// Browser name
    pub browser_name: String,
    /// Server certificate configuration
    pub server_certificate: Option<String>,

    // Preferences
    /// Path to default preferences file
    pub default_preferences_path: String,
    /// Browser options/preferences map
    pub browser_options: Option<BTreeMap<String, serde_json::Value>>,

    /// Key-value store backing proxy cache and actor persistence.
    #[serde(default)]
    pub key_value_store: KeyValueStore,
}

pub use crate::virtual_hosts::{
    is_bootstrap_host_url, is_collect_host_url, is_login_host_url, BOOTSTRAP_HOST,
    COLLECT_FORM_PATH_PREFIX, COLLECT_HOST, DEFAULT_STARTUP_URL, LOGIN_HOST,
};

/// Minimal HTML shell for the bootstrap page before script injection.
pub fn default_bootstrap_html() -> &'static str {
    r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Product OS Browser</title>
  <style>
    body { font-family: system-ui, sans-serif; margin: 2rem; color: #1a1a1a; }
    h1 { font-size: 1.25rem; font-weight: 600; }
    p { color: #444; }
  </style>
</head>
<body data-bootstrap-ready="true">
  <h1>Product OS Browser</h1>
  <p id="bootstrap-status">Session bootstrap complete — automation scripts loading.</p>
</body>
</html>"#
}

/// Automation scripts injected into pages for socket-mode browser control.
pub fn default_socket_automation_scripts() -> Vec<String> {
    vec![
        String::from("automation_helpers"),
        String::from("automation_proxy_handler"),
        String::from("automation_iframe_handler"),
        String::from("event_helper"),
        String::from("element_helper"),
        String::from("shared_worker_helper"),
        String::from("navigator_helper"),
        String::from("window_helper"),
        String::from("webgl_helper"),
        String::from("canvas_audio_helper"),
        String::from("page_snapshot"),
        String::from("screenshot_helper"),
    ]
}

/// Persistent agent-browser data root (`~/.product-os/agent-browser`).
pub fn agent_browser_data_dir() -> PathBuf {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| String::from("/tmp"));
    PathBuf::from(home)
        .join(".product-os")
        .join("agent-browser")
}

/// Default persistent profile for the browser service singleton.
pub fn default_service_profile_dir() -> PathBuf {
    agent_browser_data_dir().join("profile")
}

/// Default persistent profile for an automation session client (reused across runs).
pub fn default_client_profile_dir() -> PathBuf {
    agent_browser_data_dir().join("client")
}

fn env_flag(name: &str) -> bool {
    match std::env::var(name) {
        Ok(value) => matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Err(_) => false,
    }
}

/// When true, session clients use temp dirs that are deleted on teardown (CI / isolation).
pub fn ephemeral_client_profiles_enabled() -> bool {
    env_flag("AGENT_BROWSER_EPHEMERAL_PROFILE")
}

fn persistent_client_profile_enabled() -> bool {
    env_flag("AGENT_BROWSER_PERSISTENT_CLIENT_PROFILE")
}

fn unique_ephemeral_client_profile_path() -> String {
    std::env::temp_dir()
        .join(format!(
            "product-os-agent-browser-{}",
            product_os_random::RandomGenerator::get_random_string_one_time(
                12,
                &mut None::<product_os_random::RNG>,
            )
        ))
        .to_string_lossy()
        .into_owned()
}

/// Resolve the Chrome `--user-data-dir` for a new socket client.
pub fn resolve_client_profile_path() -> String {
    if let Ok(path) = std::env::var("AGENT_BROWSER_CLIENT_PROFILE") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if persistent_client_profile_enabled() {
        return default_client_profile_dir().to_string_lossy().into_owned();
    }
    // Default: isolated temp profile per client. Sharing one `--user-data-dir` across
    // launches causes SingletonLock conflicts and Chrome renderer crashes on relaunch.
    unique_ephemeral_client_profile_path()
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            kind: String::from("chromium"),
            mode: BrowserMode::Socket,
            path: None,
            binary_path: None,
            profile_path: None,
            headless: false,
            shadow_mode: ShadowMode::Visible,
            window_width: 1920,
            window_height: 1080,
            user_data_dir: None,
            preferences: Vec::new(),
            args: Vec::new(),
            network: BrowserNetwork::default(),
            automation: BrowserAutomation::default(),
            logging: BrowserLogging::default(),
            identifiers: BrowserIdentifiers::default(),
            render_mode: BrowserRenderMode::default(),
            enable_dev_tools: false,
            suppress_engine_output: true,
            auto_start: false,
            stealth_chromium_flags: Some(true),
            stealth_window_width: Some(1920),
            stealth_window_height: Some(1080),
            stealth_http2_disabled: Some(false),
            head_check: false,
            document_matcher: String::from("text/html"),
            socket_host: Some(String::from("localhost")),
            socket_port: Some(9222),
            socket_endpoint: Some(String::from("/devtools")),
            socket_identifier: None,
            socket_use_http: false,
            ws_route_segment: None,
            bootstrap_host_alias: None,
            max_scrolls: 10,
            on_click_matcher: String::from(".*"),
            max_click_attempts: 5,
            max_success_clicks: 3,
            button_x_path_search: String::from("//button"),
            multi_instance: false,
            instances: 1,
            multi_window: false,
            windows: 1,
            busy_retry: 3,
            busy_wait: 1000,
            wait_for_actions: true,
            debug: false,
            script_masking_enabled: None,
            scripts: default_socket_automation_scripts(),
            automation_scripts_explicit: false,
            scripts_path: String::from("./scripts"),
            browser_automation: None,
            stealth_enabled: Some(false),
            stealth_webdriver: Some(true),
            stealth_cookie_enabled: Some(true),
            stealth_do_not_track: Some(true),
            stealth_global_privacy_control: Some(true),
            stealth_online: Some(true),
            stealth_pdf_viewer: Some(true),
            stealth_notification_permission: Some(true),
            stealth_trusted_events: Some(true),
            stealth_open_shadow_dom: Some(true),
            stealth_track_opened_windows: Some(true),
            stealth_native_function_tostring: Some(true),
            stealth_conceal_globals: Some(true),
            stealth_realistic_input: Some(true),
            stealth_realistic_mouse: Some(true),
            stealth_focus_events: Some(true),
            stealth_chrome_object: Some(true),
            stealth_window_properties: Some(true),
            stealth_performance: Some(true),
            stealth_timing_noise: Some(true),
            stealth_speech_synthesis: Some(false),
            stealth_gamepad: Some(false),
            stealth_media_features: Some(true),
            stealth_document_focus: Some(true),
            stealth_navigator_enhanced: Some(true),
            stealth_navigator_chromium: Some(true),
            stealth_navigator_gecko: Some(true),
            stealth_webgl: Some(true),
            stealth_canvas: Some(false),
            stealth_audio: Some(false),
            stealth_fonts: Some(false),
            stealth_performance_timing: Some(false),
            stealth_raf: Some(false),
            stealth_iframe: Some(true),
            stealth_hardware_concurrency: Some(8),
            stealth_device_memory: Some(8),
            stealth_max_touch_points: Some(0),
            stealth_webgl_vendor: Some(String::from("Intel Inc.")),
            stealth_webgl_renderer: Some(String::from("Intel Iris OpenGL Engine")),
            stealth_webrtc: Some(String::from("allow")),
            stealth_mouse_jitter_radius: Some(3),
            stealth_timing_noise_range: Some(5),
            stealth_languages: Some(vec![String::from("en-US"), String::from("en")]),
            stealth_canvas_seed: None,
            stealth_audio_seed: None,
            stealth_blocked_script_patterns: None,
            stealth_csp_relaxation: Some(false),
            automation_csp_relaxation: None,
            automation_csp_script_sources: None,
            automation_inline_scripts: None,
            automation_worker_mode: None,
            automation_client_debug: None,
            stealth_headers: Some(false),
            stealth_block_detection_scripts: Some(false),
            stealth_resist_fingerprinting: Some(false),
            stealth_gecko_preferences: Some(false),
            screenshot_restore_native_canvas: true,
            screenshot_max_document_height: 16000,
            screenshot_chunk_overlap_px: 120,
            screenshot_slice_settle_ms: 200,
            screenshot_lazy_load_pass: true,
            screenshot_max_chunks: 40,
            startup_url: Some(String::from(DEFAULT_STARTUP_URL)),
            socket_masked: Some(false),
            browser_name: String::from("chrome"),
            server_certificate: None,
            default_preferences_path: String::from("./preferences.json"),
            browser_options: None,
            key_value_store: KeyValueStore::default(),
        }
    }
}

impl Browser {
    /// Resolved engine startup URL (defaults to [`DEFAULT_STARTUP_URL`]).
    pub fn resolved_startup_url(&self) -> String {
        self.startup_url
            .as_deref()
            .filter(|url| !url.trim().is_empty())
            .map(|url| url.to_string())
            .unwrap_or_else(|| DEFAULT_STARTUP_URL.to_string())
    }

    /// Script identifier/path masking is off when `debug` is true or `script_masking_enabled` is false.
    pub fn is_script_masking_enabled(&self) -> bool {
        if self.debug {
            return false;
        }
        self.script_masking_enabled.unwrap_or(true)
    }

    /// Disable script obfuscation and related stealth masking (for debugging automation).
    pub fn disable_automation_masking(&mut self) {
        self.script_masking_enabled = Some(false);
        self.debug = true;
        self.stealth_conceal_globals = Some(false);
    }

    /// Bootstrap MITM host for this client (alias when masking, else default).
    pub fn effective_bootstrap_host(&self) -> String {
        self.bootstrap_host_alias
            .clone()
            .unwrap_or_else(|| crate::virtual_hosts::BOOTSTRAP_HOST.to_string())
    }

    /// Whether automation should enable screen-capture / fake-media at launch.
    ///
    /// Disabled for `collect.local` and `login.local` startup URLs — those headed flows
    /// block automation screenshots and should not auto-accept capture prompts.
    /// Chromium: `--this-tab-capture-auto-accept` and fake media stream flags.
    /// Gecko: `media.getdisplaymedia.*` prefs in `user.js`.
    pub fn media_capture_automation_enabled(&self) -> bool {
        let url = self.resolved_startup_url();
        !is_collect_host_url(&url) && !is_login_host_url(&url)
    }
}

impl ProductOSConfig for Browser {
    const SECTION_KEY: &'static str = "browser";

    fn validate(&self) -> Result<(), ConfigError> {
        let mut errors = Vec::new();

        if self.kind.is_empty() {
            errors.push("browser kind must not be empty".into());
        }

        if self.window_width == 0 {
            errors.push("window_width must be greater than 0".into());
        }

        if self.window_height == 0 {
            errors.push("window_height must be greater than 0".into());
        }

        if self.screenshot_max_document_height == 0 {
            errors.push("screenshot_max_document_height must be greater than 0".into());
        }

        if self.screenshot_max_chunks == 0 {
            errors.push("screenshot_max_chunks must be greater than 0".into());
        }

        if let Err(ConfigError::ValidationError(kv_errors)) = self.key_value_store.validate() {
            errors.extend(kv_errors);
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(ConfigError::ValidationError(errors))
        }
    }
}

fn default_trust_proxy_ca() -> bool {
    true
}

/// Browser automation configuration
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserAutomation {
    /// Bot detection avoidance features
    #[serde(default)]
    pub bot_detection_features: BotDetectionFeatures,
    /// Popup selector configuration
    #[serde(default)]
    pub popup_selectors: PopupSelectors,
    /// Human behavior simulation settings
    #[serde(default)]
    pub human_behavior: HumanBehavior,
    /// Use browser agent list
    #[serde(default)]
    pub use_browser_agent_list: bool,
    /// Browser agent list type (e.g., "csv", "json")
    #[serde(default = "default_agent_list_type")]
    pub browser_agent_list_type: String,
    /// Path to browser agent list file
    #[serde(default = "default_agent_list_path")]
    pub browser_agent_list_path: String,
    /// Install and trust the proxy MITM root CA before browser launch.
    #[serde(default = "default_trust_proxy_ca")]
    pub trust_proxy_ca: bool,
    /// Ignore TLS certificate errors in Chromium (disabled when `trust_proxy_ca` is true).
    #[serde(default)]
    pub ignore_certificate_errors: bool,
}

impl Default for BrowserAutomation {
    fn default() -> Self {
        Self {
            bot_detection_features: BotDetectionFeatures::default(),
            popup_selectors: PopupSelectors::default(),
            human_behavior: HumanBehavior::default(),
            use_browser_agent_list: false,
            browser_agent_list_type: default_agent_list_type(),
            browser_agent_list_path: default_agent_list_path(),
            trust_proxy_ca: true,
            ignore_certificate_errors: false,
        }
    }
}

#[inline]
fn default_agent_list_type() -> String {
    String::from("csv")
}

#[inline]
fn default_agent_list_path() -> String {
    String::from("./agents.csv")
}

// Re-export NetworkProxy types from product-os-proxy (they own this config domain)
pub use product_os_proxy::{
    NetworkProxy, NetworkProxyCertificateAuthority, NetworkProxyCompression,
    NetworkProxyManipulatorAction, NetworkProxyNetwork, NetworkProxyTunnel, TunnelType,
};

// Re-export VPN types from product-os-vpn (they own this config domain)
pub use product_os_vpn::VPN;

/// Key-value store kind
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum KeyValueKind {
    /// Memory-based store
    #[default]
    Memory,
    /// Redis-based store
    Redis,
}

/// Key-value store configuration
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct KeyValueStore {
    /// Store kind (memory or redis)
    pub kind: KeyValueKind,
    /// Redis connection URL (if using Redis)
    pub redis_url: Option<String>,
}

impl KeyValueStore {
    /// Build a `product-os-store` key-value config from browser settings.
    pub fn to_store_config(&self) -> product_os_store::KeyValueStore {
        use product_os_store::{KeyValueKind as StoreKind, KeyValueStore as StoreConfig};

        match self.kind {
            KeyValueKind::Memory => StoreConfig {
                enabled: true,
                kind: StoreKind::Memory,
                ..Default::default()
            },
            KeyValueKind::Redis => {
                let url = self
                    .redis_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("redis://127.0.0.1:6379");
                let (host, port, secure, db_number) = parse_redis_url(url);
                StoreConfig {
                    enabled: true,
                    kind: StoreKind::Redis,
                    host,
                    port,
                    secure,
                    db_number,
                    ..Default::default()
                }
            }
        }
    }
}

fn parse_redis_url(url: &str) -> (String, u16, bool, u8) {
    let parsed = match url::Url::parse(url) {
        Ok(u) => u,
        Err(_) => return (String::from("127.0.0.1"), 6379, false, 0),
    };
    let secure = parsed.scheme() == "rediss";
    let host = parsed.host_str().unwrap_or("127.0.0.1").to_string();
    let port = parsed.port().unwrap_or(if secure { 6380 } else { 6379 });
    let db_number = parsed
        .path()
        .trim_start_matches('/')
        .parse::<u8>()
        .unwrap_or(0);
    (host, port, secure, db_number)
}

impl ProductOSConfig for KeyValueStore {
    const SECTION_KEY: &'static str = "store";

    fn validate(&self) -> Result<(), ConfigError> {
        if self.kind == KeyValueKind::Redis {
            let url = self.redis_url.as_deref().unwrap_or("").trim();
            if url.is_empty() {
                return Err(ConfigError::ValidationError(vec![
                    "redis_url is required when key_value_store kind is redis".into(),
                ]));
            }
            if url::Url::parse(url).is_err() {
                return Err(ConfigError::ValidationError(vec![
                    "redis_url must be a valid URL".into(),
                ]));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod logging_config_tests {
    use super::{Browser, BrowserLogging, KeyValueKind, KeyValueStore};
    use product_os_configuration::ProductOSConfig;

    #[test]
    fn browser_logging_defaults_enabled() {
        let logging = BrowserLogging::default();
        assert!(logging.enable);
        assert_eq!(logging.level, "info");
    }

    #[test]
    fn browser_logging_can_disable_via_json() {
        let logging: BrowserLogging =
            serde_json::from_str(r#"{"enable":false,"level":"warn"}"#).unwrap();
        assert!(!logging.enable);
        assert_eq!(logging.level, "warn");
    }

    #[test]
    fn browser_validate_rejects_zero_screenshot_height() {
        let mut browser = Browser::default();
        browser.screenshot_max_document_height = 0;
        assert!(browser.validate().is_err());
    }

    #[test]
    fn key_value_store_redis_requires_url() {
        let store = KeyValueStore {
            kind: KeyValueKind::Redis,
            redis_url: None,
        };
        assert!(store.validate().is_err());
    }
}

#[cfg(test)]
mod media_capture_flag_tests {
    use super::Browser;

    #[test]
    fn media_capture_flags_disabled_for_collect_and_login_startup() {
        let mut collect = Browser::default();
        collect.startup_url = Some("https://collect.local/form/abc".into());
        assert!(!collect.media_capture_automation_enabled());

        let mut login = Browser::default();
        login.startup_url = Some("https://login.local/session/abc".into());
        assert!(!login.media_capture_automation_enabled());
    }

    #[test]
    fn media_capture_flags_enabled_for_automation_startup() {
        let browser = Browser::default();
        assert!(browser.media_capture_automation_enabled());
    }
}
