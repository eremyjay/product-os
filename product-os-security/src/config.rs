//! Security configuration types
//!
//! Security and Content Security Policy configuration for Product OS.

extern crate no_std_compat as std;
use core::default::Default;
use serde::{Deserialize, Serialize};
use std::prelude::v1::*;

/// Security configuration
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Security {
    /// Enable security features
    pub enable: bool,
    /// Enable CSRF protection
    pub csrf: bool,
    /// Content Security Policy configuration
    pub csp: Option<CSPConfig>,
}

/// Content Security Policy configuration
///
/// Provides fine-grained control over which resources can be loaded and executed.
///
/// `Default::default()` returns the same secure config as `CSPConfig::new()`.
/// Use `CSPConfig::empty()` if you explicitly need a configuration with no directives set.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct CSPConfig {
    /// Restricts the URLs which can be used as the document base URL
    pub base_uri: Option<Vec<String>>,
    /// Prevents loading any assets over HTTP when page is loaded over HTTPS
    pub block_all_mixed_content: Option<Vec<String>>,
    /// Defines valid sources for web workers and nested browsing contexts
    pub child_src: Option<Vec<String>>,
    /// Restricts URLs which can be loaded using script interfaces
    pub connect_src: Option<Vec<String>>,
    /// Fallback for other fetch directives
    pub default_src: Option<Vec<String>>,
    /// Specifies valid sources for fonts
    pub font_src: Option<Vec<String>>,
    /// Restricts URLs which can be used as the target of form submissions
    pub form_action: Option<Vec<String>>,
    /// Specifies valid parents that may embed a page using frame, iframe, etc.
    pub frame_ancestors: Option<Vec<String>>,
    /// Specifies valid sources for nested browsing contexts
    pub frame_src: Option<Vec<String>>,
    /// Specifies valid sources of images
    pub img_src: Option<Vec<String>>,
    /// Specifies valid sources of application manifest files
    pub manifest_src: Option<Vec<String>>,
    /// Specifies valid sources for audio and video
    pub media_src: Option<Vec<String>>,
    /// Restricts URLs to which a document can navigate
    pub navigate_to: Option<Vec<String>>,
    /// Specifies valid sources for the object, embed, and applet elements
    pub object_src: Option<Vec<String>>,
    /// Restricts the set of plugins that can be embedded
    pub plugin_types: Option<Vec<Vec<String>>>,
    /// Specifies valid sources for prefetch and prerender
    pub prefetch_src: Option<Vec<String>>,
    /// Instructs browser to POST violation reports to specified URI
    pub report_to: Option<Vec<String>>,
    /// Deprecated URI for posting violation reports
    pub report_uri: Option<Vec<String>>,
    /// Requires use of Subresource Integrity for scripts or styles
    pub require_sri_for: Option<Vec<String>>,
    /// Enables sandbox for requested resource
    pub sandbox_allow: Option<Vec<String>>,
    /// Specifies valid sources for JavaScript
    pub script_src: Option<Vec<String>>,
    /// Specifies valid sources for JavaScript inline event handlers
    pub script_src_attr: Option<Vec<String>>,
    /// Specifies valid sources for JavaScript script elements
    pub script_src_elem: Option<Vec<String>>,
    /// Specifies valid sources for stylesheets
    pub style_src: Option<Vec<String>>,
    /// Specifies valid sources for inline styles
    pub style_src_attr: Option<Vec<String>>,
    /// Specifies valid sources for stylesheet style elements
    pub style_src_elem: Option<Vec<String>>,
    /// Specifies valid sources for trusted type policies
    pub trusted_types: Option<Vec<String>>,
    /// Instructs user agents to treat all insecure URLs as if they were secure
    pub upgrade_insecure_requests: Option<Vec<String>>,
    /// Specifies valid sources for `Worker`, `SharedWorker`, or `ServiceWorker` scripts
    pub worker_src: Option<Vec<String>>,
}

impl CSPConfig {
    /// Creates a new CSP configuration with secure defaults
    ///
    /// All directives default to `'self'` which only allows resources from the same origin.
    #[must_use]
    pub fn new() -> Self {
        Self {
            base_uri: Some(vec!["self".to_string()]),
            block_all_mixed_content: Some(vec![]),
            child_src: Some(vec!["self".to_string()]),
            connect_src: Some(vec!["self".to_string()]),
            default_src: Some(vec!["self".to_string()]),
            font_src: Some(vec!["self".to_string()]),
            form_action: Some(vec!["self".to_string()]),
            frame_ancestors: Some(vec!["self".to_string()]),
            frame_src: Some(vec!["self".to_string()]),
            img_src: Some(vec!["self".to_string()]),
            manifest_src: Some(vec!["self".to_string()]),
            media_src: Some(vec!["self".to_string()]),
            navigate_to: Some(vec!["self".to_string()]),
            object_src: Some(vec!["self".to_string()]),
            plugin_types: Some(vec![]),
            prefetch_src: Some(vec!["self".to_string()]),
            report_to: Some(vec![]),
            report_uri: Some(vec![]),
            require_sri_for: Some(vec![]),
            sandbox_allow: Some(vec![]),
            script_src: Some(vec!["self".to_string()]),
            script_src_attr: Some(vec!["self".to_string()]),
            script_src_elem: Some(vec!["self".to_string()]),
            style_src: Some(vec!["self".to_string()]),
            style_src_attr: Some(vec!["self".to_string()]),
            style_src_elem: Some(vec!["self".to_string()]),
            trusted_types: Some(vec![]),
            upgrade_insecure_requests: Some(vec![]),
            worker_src: Some(vec!["self".to_string()]),
        }
    }

    /// Creates a CSP configuration with no directives set
    ///
    /// All fields are `None`. Use this when you need to build a CSP config
    /// entirely from scratch or when no CSP restrictions are desired.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            base_uri: None,
            block_all_mixed_content: None,
            child_src: None,
            connect_src: None,
            default_src: None,
            font_src: None,
            form_action: None,
            frame_ancestors: None,
            frame_src: None,
            img_src: None,
            manifest_src: None,
            media_src: None,
            navigate_to: None,
            object_src: None,
            plugin_types: None,
            prefetch_src: None,
            report_to: None,
            report_uri: None,
            require_sri_for: None,
            sandbox_allow: None,
            script_src: None,
            script_src_attr: None,
            script_src_elem: None,
            style_src: None,
            style_src_attr: None,
            style_src_elem: None,
            trusted_types: None,
            upgrade_insecure_requests: None,
            worker_src: None,
        }
    }
}

impl Default for CSPConfig {
    /// Returns a secure default CSP configuration (same as `CSPConfig::new()`).
    fn default() -> Self {
        Self::new()
    }
}
