//! Explicit destination policy for outbound trace context.

use alloc::{collections::BTreeSet, string::String};
use url::Url;

/// Exact HTTPS origins permitted to receive W3C trace context.
/// No destinations are allowed by default. Paths, credentials and queries are rejected.
#[derive(Clone, Debug, Default)]
pub struct TracePropagation {
    origins: BTreeSet<String>,
}

impl TracePropagation {
    /// Construct an allowlist from HTTPS origins such as `https://api.example.com`.
    pub fn new<'a>(origins: impl IntoIterator<Item = &'a str>) -> Result<Self, &'static str> {
        let mut result = Self::default();
        for origin in origins {
            let url = Url::parse(origin).map_err(|_| "invalid trace origin")?;
            if url.scheme() != "https"
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.path() != "/"
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err("trace origin must be an HTTPS origin without credentials, path, query or fragment");
            }
            result.origins.insert(url.origin().ascii_serialization());
        }
        Ok(result)
    }

    #[cfg(any(feature = "std_hyper", test))]
    pub(crate) fn allows(&self, destination: &str) -> bool {
        Url::parse(destination)
            .map(|url| {
                url.scheme() == "https"
                    && self.origins.contains(&url.origin().ascii_serialization())
            })
            .unwrap_or(false)
    }

    #[cfg(feature = "std_hyper")]
    fn headers(&self, destination: &str) -> Option<(String, Option<String>)> {
        if !self.allows(destination) {
            return None;
        }
        product_os_log_trace::opentelemetry::current_context()
            .map(|c| product_os_log_trace::opentelemetry::inject(&c))
    }

    /// Replace caller supplied context with context from the active span.
    /// Baggage is never propagated by this client.
    #[cfg(feature = "std_hyper")]
    pub(crate) fn apply(
        policy: Option<&Self>,
        headers: &mut product_os_http::HeaderMap,
        destination: &str,
    ) {
        for name in ["traceparent", "tracestate", "baggage"] {
            headers.remove(name);
        }
        if let Some((parent, state)) = policy.and_then(|policy| policy.headers(destination)) {
            if let Ok(parent) = product_os_http::HeaderValue::from_str(&parent) {
                headers.insert("traceparent", parent);
                if let Some(state) =
                    state.and_then(|state| product_os_http::HeaderValue::from_str(&state).ok())
                {
                    headers.insert("tracestate", state);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_https_origins_only() {
        let p = TracePropagation::new(["https://example.com"]).unwrap();
        assert!(p.allows("https://example.com:443/path?secret=x"));
        assert!(!p.allows("https://example.com.evil.test/"));
        assert!(!p.allows("http://example.com/"));
        assert!(!p.allows("https://example.com:444/"));
        for bad in [
            "https://user@example.com",
            "https://example.com/path",
            "https://example.com?q=x",
            "http://example.com",
        ] {
            assert!(TracePropagation::new([bad]).is_err());
        }
    }
}
