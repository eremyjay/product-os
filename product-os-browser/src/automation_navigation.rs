//! Proxy-internal WindowID → client attribution for MITM script injection.
//!
//! Survives cross-subdomain redirects without relying on site cookies. When a new
//! tab/window navigates without `WindowID`, the proxy can allocate a child id from
//! the opener referer so MITM injection and websocket registration still succeed.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::Utc;
use parking_lot::Mutex;
use product_os_request::HeaderMap;
use product_os_request::StatusCode;
use serde::{Deserialize, Serialize};
use url::Url;

const NAV_WINDOW_TTL_SECS: i64 = 120;

/// Sentinel when no window could be attributed.
pub const UNKNOWN_BROWSER: &str = "unknown_browser";

/// Whether `WindowID` may be embedded in a URL query string.
///
/// Always false: attribution uses the proxy-internal `WindowID` header and
/// [`NavigationWindowRegistry`] only. Embedding in URLs caused visible address-bar
/// params, upstream query noise, redirect leakage, and bootstrap re-injection loops.
pub fn window_id_url_embedding_allowed(_host: Option<&str>) -> bool {
    false
}

pub fn window_id_url_embedding_allowed_for_url(url: &str) -> bool {
    match Url::parse(url) {
        Ok(parsed) => window_id_url_embedding_allowed(parsed.host_str()),
        Err(_) => false,
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct NavWindowEntry {
    origin: String,
    expires_unix: i64,
}

/// In-process registry mapping browser window ids to automation client origins.
#[derive(Clone, Default)]
pub struct NavigationWindowRegistry {
    inner: Arc<Mutex<BTreeMap<String, NavWindowEntry>>>,
}

impl NavigationWindowRegistry {
    pub fn register(&self, window_id: &str, client_origin: &str) {
        if window_id.is_empty() || window_id == "unknown_browser" || client_origin.is_empty() {
            return;
        }
        let mut guard = self.inner.lock();
        if let Some(existing) = guard.get(window_id) {
            if existing.origin != client_origin {
                return;
            }
        }
        guard.insert(
            window_id.to_string(),
            NavWindowEntry {
                origin: client_origin.to_string(),
                expires_unix: Utc::now().timestamp() + NAV_WINDOW_TTL_SECS,
            },
        );
    }

    /// Drop all windows owned by a client (e.g. aux browser teardown).
    pub fn remove_origin(&self, client_origin: &str) {
        if client_origin.is_empty() {
            return;
        }
        self.inner
            .lock()
            .retain(|_, entry| entry.origin != client_origin);
    }

    pub fn lookup(&self, window_id: &str) -> Option<String> {
        if window_id.is_empty() || window_id == "unknown_browser" {
            return None;
        }
        let mut guard = self.inner.lock();
        let entry = guard.get(window_id)?;
        if entry.expires_unix < Utc::now().timestamp() {
            guard.remove(window_id);
            return None;
        }
        Some(entry.origin.clone())
    }

    pub fn refresh_if_owned(&self, window_id: &str, client_origin: &str) {
        if self.lookup(window_id).as_deref() == Some(client_origin) {
            self.register(window_id, client_origin);
        }
    }

    /// When exactly one navigation window is active, return its id and client origin.
    pub fn sole_active_window(&self) -> Option<(String, String)> {
        let guard = self.inner.lock();
        let now = Utc::now().timestamp();
        let active: Vec<_> = guard
            .iter()
            .filter(|(_, entry)| entry.expires_unix >= now)
            .collect();
        if active.len() == 1 {
            Some((active[0].0.clone(), active[0].1.origin.clone()))
        } else {
            None
        }
    }

    pub fn is_sole_active_owner(&self, client_origin: &str) -> bool {
        let guard = self.inner.lock();
        let now = Utc::now().timestamp();
        let mut active_owners = guard
            .values()
            .filter(|entry| entry.expires_unix >= now)
            .map(|entry| entry.origin.as_str());
        matches!(active_owners.next(), Some(origin) if origin == client_origin)
            && active_owners.all(|origin| origin == client_origin)
    }

    /// True when this client still has at least one non-expired navigation window registered.
    pub fn has_active_windows_for_origin(&self, client_origin: &str) -> bool {
        let guard = self.inner.lock();
        let now = Utc::now().timestamp();
        guard
            .values()
            .any(|entry| entry.expires_unix >= now && entry.origin == client_origin)
    }

    /// Allocate a fresh window id for a cross-site child tab, inheriting the referer parent's client.
    pub fn allocate_child_from_referer(&self, headers: &HeaderMap, uri: &str) -> Option<String> {
        if !should_establish_child_window(headers, uri) {
            return None;
        }
        let parent_id = window_id_from_referer(headers)?;
        let origin = self.lookup(parent_id.as_str())?;
        let child_id = product_os_random::RandomGenerator::get_random_string_one_time(
            10,
            &mut None::<product_os_random::RNG>,
        );
        self.register(child_id.as_str(), origin.as_str());
        Some(child_id)
    }
}

/// Parse `WindowID` from proxy-internal header or request URL query.
pub fn window_id_from_request(headers: &HeaderMap, uri: &str) -> Option<String> {
    if let Some(wid) = headers
        .get("WindowID")
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty() && *s != "unknown_browser")
    {
        return Some(wid.to_string());
    }
    if let Ok(url) = Url::parse(uri) {
        for (key, value) in url.query_pairs() {
            if key == "WindowID" && !value.is_empty() {
                return Some(value.into_owned());
            }
        }
    }
    None
}

pub fn sec_fetch_dest(headers: &HeaderMap) -> Option<&str> {
    headers.get("sec-fetch-dest").and_then(|v| v.to_str().ok())
}

pub fn sec_fetch_mode(headers: &HeaderMap) -> Option<&str> {
    headers.get("sec-fetch-mode").and_then(|v| v.to_str().ok())
}

pub fn sec_fetch_site(headers: &HeaderMap) -> Option<&str> {
    headers.get("sec-fetch-site").and_then(|v| v.to_str().ok())
}

pub fn is_top_level_document_navigation(headers: &HeaderMap) -> bool {
    matches!(sec_fetch_dest(headers), Some("document") | None)
        && matches!(sec_fetch_mode(headers), Some("navigate") | None)
}

/// True when a top-level document navigation likely opened a new tab/window (no `WindowID` on URL yet).
pub fn should_establish_child_window(headers: &HeaderMap, uri: &str) -> bool {
    if window_id_from_request(headers, uri).is_some() {
        return false;
    }
    if !is_top_level_document_navigation(headers) {
        return false;
    }
    if window_id_from_referer(headers).is_none() {
        return false;
    }
    matches!(
        sec_fetch_site(headers),
        Some("cross-site") | Some("none") | None
    )
}

/// Resolve the outbound `WindowID` for a proxied request and refresh registry entries.
pub fn resolve_outbound_window_id(
    registry: &NavigationWindowRegistry,
    headers: &HeaderMap,
    uri: &str,
) -> String {
    if let Some(window_id) = window_id_from_request(headers, uri) {
        if let Some(origin) = registry.lookup(window_id.as_str()) {
            registry.register(window_id.as_str(), origin.as_str());
        }
        return window_id;
    }

    // Prefer reusing the referer tab's WindowID (same-tab redirect chains) before allocating
    // a proxy child id. Child allocation is for genuinely new tabs without WindowID on the URL.
    if let Some(window_id) = window_id_from_referer(headers) {
        if let Some(origin) = registry.lookup(window_id.as_str()) {
            registry.register(window_id.as_str(), origin.as_str());
        }
        return window_id;
    }

    if let Some(child_id) = registry.allocate_child_from_referer(headers, uri) {
        return child_id;
    }

    if let Some((window_id, origin)) = registry.sole_active_window() {
        registry.register(window_id.as_str(), origin.as_str());
        return window_id;
    }

    UNKNOWN_BROWSER.to_string()
}

/// Register a window id for this client when attribution can be inferred from registry/referer.
pub fn register_window_if_attributed(
    registry: &NavigationWindowRegistry,
    window_id: &str,
    client_origin: &str,
    headers: &HeaderMap,
) {
    if window_id.is_empty() || window_id == UNKNOWN_BROWSER {
        return;
    }
    if registry.lookup(window_id).as_deref() == Some(client_origin) {
        registry.register(window_id, client_origin);
        return;
    }
    if registry.lookup(window_id).is_some() {
        return;
    }
    if let Some(parent_id) = window_id_from_referer(headers) {
        if registry.lookup(parent_id.as_str()).as_deref() == Some(client_origin) {
            registry.register(window_id, client_origin);
            return;
        }
    }
    if registry.is_sole_active_owner(client_origin) {
        registry.register(window_id, client_origin);
    }
}

/// Parse `WindowID` from the request `Referer` when the top-level navigation lost it.
pub fn window_id_from_referer(headers: &HeaderMap) -> Option<String> {
    headers
        .get("referer")
        .and_then(|v| v.to_str().ok())
        .and_then(|referer| window_id_from_request(&HeaderMap::new(), referer))
}

/// Append `WindowID` to redirect `Location` when the initiating request carried one.
pub fn propagate_window_id_on_redirect(
    status: &StatusCode,
    headers: &mut HeaderMap,
    request_headers: &HeaderMap,
    request_uri: &str,
) {
    if !status.is_redirection() {
        return;
    }
    let Some(window_id) = window_id_from_request(request_headers, request_uri)
        .or_else(|| window_id_from_referer(request_headers))
    else {
        return;
    };
    let Some(location) = headers.get_mut("location") else {
        return;
    };
    let Ok(loc_str) = location.to_str() else {
        return;
    };
    if !window_id_url_embedding_allowed_for_url(loc_str) {
        return;
    }
    let updated = append_window_id_to_url(loc_str, window_id.as_str());
    if updated == loc_str {
        return;
    }
    if let Ok(value) = product_os_request::HeaderValue::from_str(&updated) {
        *location = value;
    }
}

/// Append or replace `WindowID` on a URL (used to propagate through proxy redirects).
pub fn append_window_id_to_url(url: &str, window_id: &str) -> String {
    if window_id.is_empty() || window_id == "unknown_browser" {
        return url.to_string();
    }
    let Ok(mut parsed) = Url::parse(url) else {
        return url.to_string();
    };
    if !window_id_url_embedding_allowed(parsed.host_str()) {
        return url.to_string();
    }
    let pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, _)| k != "WindowID")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in &pairs {
        query.append_pair(k, v);
    }
    query.append_pair("WindowID", window_id);
    parsed.set_query(Some(&query.finish()));
    parsed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_request::HeaderValue;

    #[test]
    fn window_id_from_header_or_query() {
        let mut headers = HeaderMap::new();
        headers.insert("WindowID", HeaderValue::from_static("win-abc"));
        assert_eq!(
            window_id_from_request(&headers, "https://example.com/"),
            Some("win-abc".to_string())
        );
        assert_eq!(
            window_id_from_request(&HeaderMap::new(), "https://example.com/?WindowID=win-q"),
            Some("win-q".to_string())
        );
        assert_eq!(
            window_id_from_request(&HeaderMap::new(), "https://example.com/"),
            None
        );
    }

    #[test]
    fn register_and_lookup_navigation_window() {
        let registry = NavigationWindowRegistry::default();
        registry.register("win-1", "client-a");
        assert_eq!(registry.lookup("win-1"), Some("client-a".to_string()));
        assert_eq!(registry.lookup("win-missing"), None);
    }

    #[test]
    fn append_window_id_to_url_never_embeds_in_urls() {
        let bootstrap = "https://bootstrap.local/c-client/?locale=en-sg";
        assert_eq!(append_window_id_to_url(bootstrap, "win-99"), bootstrap);
        let google = "https://www.google.com/search?q=test";
        assert_eq!(append_window_id_to_url(google, "win-99"), google);
    }

    #[test]
    fn refresh_only_when_origin_matches() {
        let registry = NavigationWindowRegistry::default();
        registry.register("win-2", "client-a");
        registry.refresh_if_owned("win-2", "client-b");
        assert_eq!(registry.lookup("win-2"), Some("client-a".to_string()));
        registry.refresh_if_owned("win-2", "client-a");
        assert_eq!(registry.lookup("win-2"), Some("client-a".to_string()));
    }

    #[test]
    fn allocates_child_window_for_cross_site_document_without_window_id() {
        let registry = NavigationWindowRegistry::default();
        registry.register("parent-1", "client-a");

        let mut headers = HeaderMap::new();
        headers.insert(
            "referer",
            HeaderValue::from_static("https://bootstrap.local/c-client/?WindowID=parent-1"),
        );
        headers.insert("sec-fetch-dest", HeaderValue::from_static("document"));
        headers.insert("sec-fetch-mode", HeaderValue::from_static("navigate"));
        headers.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));

        let child = registry
            .allocate_child_from_referer(&headers, "https://accounts.google.com/signin")
            .expect("child window");
        assert_ne!(child, "parent-1");
        assert_eq!(
            registry.lookup(child.as_str()),
            Some("client-a".to_string())
        );
    }

    #[test]
    fn resolve_outbound_reuses_referer_on_cross_site_redirect() {
        let registry = NavigationWindowRegistry::default();
        registry.register("win-parent", "client-a");

        let mut headers = HeaderMap::new();
        headers.insert(
            "referer",
            HeaderValue::from_static("https://www.google.com/?WindowID=win-parent"),
        );
        headers.insert("sec-fetch-dest", HeaderValue::from_static("document"));
        headers.insert("sec-fetch-mode", HeaderValue::from_static("navigate"));
        headers.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));

        let resolved =
            resolve_outbound_window_id(&registry, &headers, "https://consent.google.com/ml");
        assert_eq!(resolved, "win-parent");
    }

    #[test]
    fn register_collision_keeps_first_owner() {
        let registry = NavigationWindowRegistry::default();
        registry.register("win-1", "client-a");
        registry.register("win-1", "client-b");
        assert_eq!(registry.lookup("win-1"), Some("client-a".to_string()));
    }

    #[test]
    fn remove_origin_clears_client_windows() {
        let registry = NavigationWindowRegistry::default();
        registry.register("win-a", "client-a");
        registry.register("win-b", "client-b");
        registry.remove_origin("client-a");
        assert_eq!(registry.lookup("win-a"), None);
        assert_eq!(registry.lookup("win-b"), Some("client-b".to_string()));
    }

    #[test]
    fn has_active_windows_for_origin() {
        let registry = NavigationWindowRegistry::default();
        assert!(!registry.has_active_windows_for_origin("client-a"));
        registry.register("win-1", "client-a");
        assert!(registry.has_active_windows_for_origin("client-a"));
        assert!(!registry.has_active_windows_for_origin("client-b"));
    }

    #[test]
    fn sole_active_owner_allows_multiple_windows_but_not_multiple_clients() {
        let registry = NavigationWindowRegistry::default();
        registry.register("win-a", "client-a");
        registry.register("win-b", "client-a");
        assert!(registry.is_sole_active_owner("client-a"));
        assert!(!registry.is_sole_active_owner("client-b"));

        registry.register("win-c", "client-b");
        assert!(!registry.is_sole_active_owner("client-a"));
        assert!(!registry.is_sole_active_owner("client-b"));
    }

    #[test]
    fn resolve_outbound_reuses_referer_on_same_site_navigation() {
        let registry = NavigationWindowRegistry::default();
        registry.register("win-parent", "client-a");

        let mut headers = HeaderMap::new();
        headers.insert(
            "referer",
            HeaderValue::from_static("https://app.example/page?WindowID=win-parent"),
        );
        headers.insert("sec-fetch-dest", HeaderValue::from_static("document"));
        headers.insert("sec-fetch-mode", HeaderValue::from_static("navigate"));
        headers.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));

        let resolved = resolve_outbound_window_id(&registry, &headers, "https://app.example/other");
        assert_eq!(resolved, "win-parent");
    }
}
