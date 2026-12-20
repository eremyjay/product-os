//! MITM virtual hostnames and well-known paths served by the browser proxy.

use std::collections::HashSet;
use std::sync::Arc;

use parking_lot::Mutex;
use product_os_random::RandomGenerator;

/// Hostname for the engine bootstrap page (`https://bootstrap.local/`).
pub const BOOTSTRAP_HOST: &str = "bootstrap.local";

/// Hostname for agent-browser collect forms (`https://collect.local/form/{id}`).
pub const COLLECT_HOST: &str = "collect.local";

/// Hostname for session-capture login handoff pages (aux browser only).
pub const LOGIN_HOST: &str = "login.local";

/// Default HTTPS startup URL (MITM-forged with automation script injection).
pub const DEFAULT_STARTUP_URL: &str = "https://bootstrap.local/";

/// Path prefix for collect form pages on [`COLLECT_HOST`].
pub const COLLECT_FORM_PATH_PREFIX: &str = "/form/";

/// Per-browser-instance registry of hostnames that serve MITM bootstrap documents.
#[derive(Clone, Default)]
pub struct BootstrapHostRegistry {
    inner: Arc<Mutex<HashSet<String>>>,
}

impl BootstrapHostRegistry {
    /// Registry containing the canonical [`BOOTSTRAP_HOST`].
    pub fn with_defaults() -> Self {
        let mut hosts = HashSet::new();
        hosts.insert(BOOTSTRAP_HOST.to_string());
        Self {
            inner: Arc::new(Mutex::new(hosts)),
        }
    }

    /// Register a per-client bootstrap hostname alias.
    pub fn register_alias(&self, host: &str) {
        if host.is_empty() || host == BOOTSTRAP_HOST {
            return;
        }
        self.inner.lock().insert(host.to_string());
    }

    /// Remove a client alias on teardown.
    pub fn unregister_alias(&self, host: &str) {
        if host.is_empty() || host == BOOTSTRAP_HOST {
            return;
        }
        self.inner.lock().remove(host);
    }

    /// Whether `host` serves bootstrap MITM documents for any client.
    pub fn contains(&self, host: &str) -> bool {
        self.inner.lock().contains(host)
    }
}

/// Fully randomized hostname for per-client bootstrap aliasing (masking mode).
///
/// Both the label and the TLD-like suffix are randomized so the masked host does not expose the
/// fixed `.local` tell (e.g. `k7x2qp9.zqfb` instead of `<random>.local`). The host is never
/// resolved: all traffic flows through the MITM proxy via `CONNECT`, and the proxy serves
/// registered bootstrap hosts locally (see [`BootstrapHostRegistry`] / `host_is_client_bootstrap`),
/// so any synthetic host string works regardless of suffix. A random alphabetic suffix of 3–6
/// chars is effectively guaranteed not to collide with a real public TLD.
pub fn generate_bootstrap_host_alias() -> String {
    let alpha = "abcdefghijklmnopqrstuvwxyz";
    let alnum = "abcdefghijklmnopqrstuvwxyz0123456789";
    // First char alphabetic so the label is always a valid hostname token.
    let head = RandomGenerator::get_random_from_characters_one_time(
        1,
        alpha,
        &mut None::<product_os_random::RNG>,
    );
    let tail = RandomGenerator::get_random_from_characters_one_time(
        7,
        alnum,
        &mut None::<product_os_random::RNG>,
    );
    let suffix_len = 3
        + (RandomGenerator::get_random_usize_one_time(0, 4, &mut None::<product_os_random::RNG>)
            % 4);
    let suffix = RandomGenerator::get_random_from_characters_one_time(
        suffix_len,
        alpha,
        &mut None::<product_os_random::RNG>,
    );
    format!("{head}{tail}.{suffix}")
}

/// Returns true when `url` targets [`COLLECT_HOST`] (exact host match).
pub fn is_collect_host_url(url: &str) -> bool {
    match url::Url::parse(url) {
        Ok(parsed) => parsed.host_str() == Some(COLLECT_HOST),
        Err(_) => false,
    }
}

/// Returns true when `url` targets [`BOOTSTRAP_HOST`] (exact host match).
pub fn is_bootstrap_host_url(url: &str) -> bool {
    match url::Url::parse(url) {
        Ok(parsed) => parsed.host_str() == Some(BOOTSTRAP_HOST),
        Err(_) => false,
    }
}

/// Returns true when `url` targets [`LOGIN_HOST`] (exact host match).
pub fn is_login_host_url(url: &str) -> bool {
    match url::Url::parse(url) {
        Ok(parsed) => parsed.host_str() == Some(LOGIN_HOST),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_host_exact_match() {
        assert!(is_collect_host_url("https://collect.local/form/abc"));
        assert!(!is_collect_host_url("https://evil-collect.local/form/abc"));
        assert!(!is_collect_host_url("https://example.com/collect.local"));
    }

    #[test]
    fn bootstrap_registry_tracks_aliases() {
        let registry = BootstrapHostRegistry::with_defaults();
        assert!(registry.contains(BOOTSTRAP_HOST));
        assert!(!registry.contains("abc123.local"));
        registry.register_alias("abc123.local");
        assert!(registry.contains("abc123.local"));
        registry.unregister_alias("abc123.local");
        assert!(!registry.contains("abc123.local"));
        assert!(registry.contains(BOOTSTRAP_HOST));
    }

    #[test]
    fn generated_alias_is_randomized_host_without_local_suffix() {
        for _ in 0..50 {
            let alias = generate_bootstrap_host_alias();
            // Fully randomized: a label and a TLD-like suffix separated by a single dot, and no
            // fixed `.local` tell.
            assert!(!alias.ends_with(".local"), "alias leaked .local: {alias}");
            let parts: Vec<&str> = alias.split('.').collect();
            assert_eq!(parts.len(), 2, "alias should have one dot: {alias}");
            let (label, suffix) = (parts[0], parts[1]);
            assert!(!label.is_empty(), "empty label: {alias}");
            assert!(
                (3..=6).contains(&suffix.len()),
                "unexpected suffix length: {alias}"
            );
            assert!(
                label.chars().next().unwrap().is_ascii_alphabetic(),
                "label must start alphabetic: {alias}"
            );
            assert!(
                alias.chars().all(|c| c.is_ascii_alphanumeric() || c == '.'),
                "alias has invalid host chars: {alias}"
            );
        }
    }
}
