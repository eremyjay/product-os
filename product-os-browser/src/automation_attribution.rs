//! Per-client MITM script injection attribution when multiple socket clients share one proxy.
//!
//! Cross-origin pages are attributed via [`crate::automation_navigation::NavigationWindowRegistry`]
//! (WindowID query param / Referer), not cookies.

use product_os_random::RandomGenerator;
use product_os_request::Uri;
use url::Url;

use crate::config::{Browser, LOGIN_HOST};

/// Legacy prefix for per-client bootstrap routes when script masking is off (`c-{origin}`).
pub const WS_ROUTE_PREFIX: &str = "c-";

/// Opaque bootstrap / WSS path token length when script masking is on.
pub const MASKED_ROUTE_SEGMENT_MIN_LEN: usize = 18;
pub const MASKED_ROUTE_SEGMENT_MAX_LEN: usize = 32;
const MASKED_ROUTE_SEGMENT_CHARS: &str =
    "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

/// Build the legacy websocket route segment for a socket client origin (masking off).
pub fn legacy_ws_route_segment(origin: &str) -> String {
    format!("{WS_ROUTE_PREFIX}{origin}")
}

/// Random opaque route token — no `c-` prefix; length varies per client.
pub fn generate_masked_ws_route_segment() -> String {
    let len = RandomGenerator::get_simple_random_usize_one_time(
        MASKED_ROUTE_SEGMENT_MIN_LEN,
        MASKED_ROUTE_SEGMENT_MAX_LEN,
    );
    RandomGenerator::get_random_from_characters_one_time(
        len,
        MASKED_ROUTE_SEGMENT_CHARS,
        &mut None::<product_os_random::RNG>,
    )
}

/// Resolve the bootstrap + WSS path segment for a browser client configuration.
pub fn resolve_ws_route_segment(config: &Browser) -> String {
    if let Some(segment) = config.ws_route_segment.as_deref() {
        if !segment.is_empty() {
            return segment.to_string();
        }
    }
    let origin = config.socket_identifier.as_deref().unwrap_or_default();
    if config.is_script_masking_enabled() {
        generate_masked_ws_route_segment()
    } else {
        legacy_ws_route_segment(origin)
    }
}

/// True when `segment` looks like an opaque masked automation route token.
pub fn is_masked_route_segment(segment: &str) -> bool {
    segment.len() >= MASKED_ROUTE_SEGMENT_MIN_LEN
        && segment.chars().all(|c| c.is_ascii_alphanumeric())
}

fn route_first_segment(path: &str) -> &str {
    path.trim_start_matches('/')
        .trim_end_matches('/')
        .split('/')
        .next()
        .unwrap_or("")
}

/// First path segment from a `wss://` / `https://` URI, if present.
pub fn route_token_from_uri(uri: &str) -> Option<&str> {
    let after_scheme = uri.split("://").nth(1)?;
    let path_start = after_scheme.find('/')?;
    let segment = route_first_segment(&after_scheme[path_start..]);
    if segment.is_empty() {
        None
    } else {
        Some(segment)
    }
}

/// True when `path` is a client bootstrap or websocket route (not a script subpath).
pub fn is_client_route_path(path: &str) -> bool {
    looks_like_client_route_path(path)
}

pub fn looks_like_client_route_path(path: &str) -> bool {
    let segment = route_first_segment(path);
    if segment.is_empty() || segment == "favicon.ico" {
        return false;
    }
    if path.trim_end_matches('/').matches('/').count() > 1 {
        return false;
    }
    segment.starts_with(WS_ROUTE_PREFIX)
        || segment.starts_with("ws-")
        || is_masked_route_segment(segment)
}

/// True when `uri` is the login handoff page configured as this client's `startup_url`.
pub fn login_handoff_paths_match(startup_url: &str, uri: &Uri) -> bool {
    if uri.host() != Some(LOGIN_HOST) {
        return false;
    }
    match Url::parse(startup_url) {
        Ok(startup) => {
            startup.host_str() == uri.host()
                && startup.path().trim_end_matches('/') == uri.path().trim_end_matches('/')
        }
        Err(_) => false,
    }
}

/// True when `Referer` is this client's login handoff page (`login.local/session/{id}`).
pub fn referer_matches_login_handoff(referer: &str, startup_url: &str) -> bool {
    let Ok(startup) = Url::parse(startup_url) else {
        return false;
    };
    let Ok(referer_url) = Url::parse(referer) else {
        return false;
    };
    referer_url.host_str() == Some(LOGIN_HOST)
        && startup.host_str() == Some(LOGIN_HOST)
        && startup.path().trim_end_matches('/') == referer_url.path().trim_end_matches('/')
}

/// True when `Referer` came from this client's bootstrap shell (`/c-{origin}`).
pub fn referer_matches_ws_route(referer: &str, route_segment: &str) -> bool {
    let with_slash = format!("/{route_segment}/");
    referer.contains(&with_slash)
        || referer.contains(&format!("/{route_segment}?"))
        || referer.ends_with(&format!("/{route_segment}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn referer_matches_route_segment() {
        assert!(referer_matches_ws_route(
            "https://bootstrap.local/c-abc123/",
            "c-abc123"
        ));
        assert!(referer_matches_ws_route(
            "https://bootstrap.local/Kp4mN8qR2vXyZaBcDeFg/",
            "Kp4mN8qR2vXyZaBcDeFg"
        ));
    }

    #[test]
    fn masked_route_segment_is_opaque() {
        let seg = generate_masked_ws_route_segment();
        assert!(seg.len() >= MASKED_ROUTE_SEGMENT_MIN_LEN);
        assert!(seg.len() <= MASKED_ROUTE_SEGMENT_MAX_LEN);
        assert!(!seg.starts_with(WS_ROUTE_PREFIX));
        assert!(is_masked_route_segment(seg.as_str()));
    }

    #[test]
    fn looks_like_masked_client_route() {
        let seg = "Kp4mN8qR2vXyZaBcDeFg";
        assert!(looks_like_client_route_path(&format!("/{seg}")));
        assert!(looks_like_client_route_path(&format!("/{seg}/")));
        assert!(!looks_like_client_route_path(&format!(
            "/{seg}/scripts/a.js"
        )));
    }

    #[test]
    fn referer_matches_login_handoff_page() {
        let startup = "https://login.local/session/550e8400-e29b-41d4-a716-446655440000";
        assert!(referer_matches_login_handoff(
            "https://login.local/session/550e8400-e29b-41d4-a716-446655440000/",
            startup
        ));
        assert!(!referer_matches_login_handoff(
            "https://login.local/session/other-id",
            startup
        ));
    }

    #[test]
    fn cross_subdomain_not_applicable() {
        assert_eq!(crate::config::BOOTSTRAP_HOST, "bootstrap.local");
    }
}
