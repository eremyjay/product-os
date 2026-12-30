use product_os_request::{BodyBytes, ProductOSRequestClient, ProductOSRequester, RedirectPolicy};

// Permit plaintext only for explicitly local model endpoints. Disable redirects
// for these clients so a local response cannot redirect a request off-host.
fn is_loopback_http_root(root: &str) -> bool {
    let Some(rest) = root.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if let Some((host, port)) = authority.rsplit_once(':') {
        if host.eq_ignore_ascii_case("localhost") && port.parse::<u16>().is_ok_and(|p| p > 0) {
            return true;
        }
    }
    if let Ok(address) = authority.parse::<std::net::SocketAddr>() {
        return address.ip().is_loopback() && address.port() > 0;
    }
    let host = authority
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(authority);
    host.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

pub(super) fn model_http_client(root: &str) -> ProductOSRequestClient {
    let mut client = ProductOSRequestClient::new();
    if is_loopback_http_root(root) {
        let mut requester = ProductOSRequester::new();
        requester.force_secure(false);
        requester.disable_timeout();
        requester.set_redirect_policy(RedirectPolicy::None);
        requester.build::<BodyBytes, BodyBytes>(&mut client);
    }
    client
}

/// Keep authenticated OpenRouter requests on their configured HTTPS origin.
pub(super) fn openrouter_http_client() -> ProductOSRequestClient {
    let mut client = ProductOSRequestClient::new();
    let mut requester = ProductOSRequester::new();
    requester.set_redirect_policy(RedirectPolicy::None);
    requester.set_connect_timeout(10_000);
    requester.set_timeout(600_000);
    requester.use_webpki_roots(true);
    requester.set_tls_profile(product_os_request::TlsProfile::PublicCa);
    requester.build::<BodyBytes, BodyBytes>(&mut client);
    client
}

#[cfg(test)]
mod tests {
    #[test]
    fn loopback_http_roots_only() {
        for root in [
            "http://localhost:11434",
            "http://127.0.0.1:11434",
            "http://[::1]:11434",
            "http://127.0.0.2",
        ] {
            assert!(super::is_loopback_http_root(root), "{root}");
        }
        for root in [
            "https://localhost:11434",
            "http://localhost.example:11434",
            "http://localhost:11434@example.com",
            "http://192.168.1.1:11434",
            "http://127.0.0.1:invalid",
        ] {
            assert!(!super::is_loopback_http_root(root), "{root}");
        }
    }
}
