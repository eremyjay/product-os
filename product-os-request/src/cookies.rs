//! Shared, destination-scoped cookie storage for the standard clients.

use alloc::{borrow::ToOwned, format, string::String, vec::Vec};
use cookie_store::{Cookie, CookieDomain, CookieStore};
use publicsuffix::{List, Psl};
use std::sync::{Mutex, OnceLock};
use url::Url;

// Parse once for the process. Domain cookies fail closed if the bundled list
// cannot be parsed. See data/README.md for provenance and update instructions.
fn suffix_list() -> Option<&'static List> {
    static LIST: OnceLock<Option<List>> = OnceLock::new();
    LIST.get_or_init(|| List::from_bytes(include_bytes!("../data/public_suffix_list.dat")).ok())
        .as_ref()
}

#[derive(Default)]
pub(crate) struct CookieJar {
    store: Mutex<CookieStore>,
}

impl CookieJar {
    pub(crate) fn store<'a>(&self, headers: impl Iterator<Item = &'a str>, url: &Url) {
        let Ok(mut store) = self.store.lock() else {
            return;
        };
        for header in headers {
            let Ok(mut cookie) = Cookie::parse(header.to_owned(), url) else {
                continue;
            };
            // cookie_store treats loopback as secure. Require HTTPS for Secure
            // cookies even on loopback, consistently with our transport policy.
            if cookie.secure().unwrap_or(false) && url.scheme() != "https" {
                continue;
            }
            if (cookie.name().starts_with("__Secure-") || cookie.name().starts_with("__Host-"))
                && (!cookie.secure().unwrap_or(false) || url.scheme() != "https")
            {
                continue;
            }
            if cookie.name().starts_with("__Host-")
                && (!matches!(cookie.domain, CookieDomain::HostOnly(_))
                    || !cookie.path.is_from_path_attr()
                    || &*cookie.path != "/")
            {
                continue;
            }
            if let CookieDomain::Suffix(domain) = &cookie.domain {
                let Some(list) = suffix_list() else { continue };
                let suffix = list.suffix(domain.as_bytes());
                if suffix
                    .as_ref()
                    .is_some_and(|s| s.as_bytes() == domain.as_bytes())
                {
                    // A public suffix may only be retained as a host-only cookie
                    // when it is the request host itself.
                    if url.host_str() != Some(domain.as_str()) {
                        continue;
                    }
                    cookie.domain = CookieDomain::HostOnly(domain.clone());
                }
            }
            if url.scheme() != "https"
                && store.iter_unexpired().any(|existing| {
                    existing.secure().unwrap_or(false)
                        && existing.name() == cookie.name()
                        && existing.domain.as_cow() == cookie.domain.as_cow()
                })
            {
                continue;
            }
            let _ = store.insert(cookie.into_owned(), url);
        }
    }

    pub(crate) fn header(&self, url: &Url) -> Option<String> {
        let store = self.store.lock().ok()?;
        let mut cookies = store.matches(url);
        // More specific paths precede less specific ones for duplicate names.
        cookies.sort_by_key(|cookie| std::cmp::Reverse(cookie.path.len()));
        let values: Vec<_> = cookies
            .into_iter()
            .filter(|cookie| !cookie.secure().unwrap_or(false) || url.scheme() == "https")
            .map(|cookie| format!("{}={}", cookie.name(), cookie.value()))
            .collect();
        (!values.is_empty()).then(|| values.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(value: &str) -> Url {
        Url::parse(value).unwrap()
    }

    #[test]
    fn scopes_domain_path_expiry_and_secure_cookies() {
        let jar = CookieJar::default();
        let origin = url("https://api.example.com/private/start");
        jar.store(
            [
                "host=one; Path=/",
                "shared=two; Domain=example.com; Path=/",
                "private=three; Path=/private",
                "secret=four; Secure; Path=/",
                "gone=five; Max-Age=0; Path=/",
                "bad=six; Domain=other.com; Path=/",
            ]
            .into_iter(),
            &origin,
        );
        let header = jar.header(&origin).unwrap();
        assert!(header.starts_with("private=three; "));
        for value in ["host=one", "shared=two", "secret=four"] {
            assert!(header.contains(value));
        }
        assert!(!header.contains("gone="));
        assert!(!header.contains("bad="));
        let sibling = jar.header(&url("https://other.example.com/")).unwrap();
        assert_eq!(sibling, "shared=two");
        let insecure = jar.header(&url("http://api.example.com/")).unwrap();
        assert!(!insecure.contains("secret="));
        assert!(!insecure.contains("private="));
        assert!(jar.header(&url("https://notexample.com/")).is_none());
        jar.store(["host=; Max-Age=0; Path=/"].into_iter(), &origin);
        assert!(!jar.header(&origin).unwrap().contains("host="));
    }

    #[test]
    fn rejects_public_suffixes_and_insecure_secure_cookies() {
        let jar = CookieJar::default();
        jar.store(
            [
                "bad=one; Domain=com; Path=/",
                "bad=two; Domain=co.uk; Path=/",
            ]
            .into_iter(),
            &url("https://shop.example.co.uk/"),
        );
        jar.store(
            ["bad=three; Domain=github.io; Path=/"].into_iter(),
            &url("https://a.github.io/"),
        );
        jar.store(
            ["secret=four; Secure; Path=/"].into_iter(),
            &url("http://127.0.0.1/"),
        );
        assert!(jar.header(&url("https://other.co.uk/")).is_none());
        assert!(jar.header(&url("https://b.github.io/")).is_none());
        assert!(jar.header(&url("https://127.0.0.1/")).is_none());
    }

    #[test]
    fn protects_secure_cookies_and_prefixes() {
        let jar = CookieJar::default();
        let secure = url("https://example.com/");
        jar.store(
            [
                "session=original; Secure; Path=/",
                "__Host-valid=one; Secure; Path=/",
                "__Host-invalid=two; Secure; Domain=example.com; Path=/",
                "__Secure-invalid=three; Path=/",
            ]
            .into_iter(),
            &secure,
        );
        jar.store(
            ["session=attacker; Path=/"].into_iter(),
            &url("http://example.com/"),
        );
        let header = jar.header(&secure).unwrap();
        assert!(header.contains("session=original"));
        assert!(header.contains("__Host-valid=one"));
        assert!(!header.contains("invalid"));
        assert!(!header.contains("attacker"));
    }
}
