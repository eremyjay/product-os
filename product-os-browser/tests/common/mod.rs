//! Common test utilities, mocks, and helpers for product-os-browser tests.
//!
//! This module provides:
//! - Mock implementations of browser clients and engines
//! - Test configuration generators
//! - Sample HTML and response content generators
//! - Utility functions for test setup and teardown

use parking_lot::Mutex;
use product_os_browser::{
    Browser, BrowserClientStatus, BrowserMode, EngineProcess, NetworkProxy, NetworkProxyNetwork,
};

/// Mock browser client for testing without real browser instances
pub struct MockBrowserClient {
    pub id: String,
    pub status: Mutex<BrowserClientStatus>,
}

impl MockBrowserClient {
    pub fn new(id: String) -> Self {
        Self {
            id,
            status: Mutex::new(BrowserClientStatus::Created),
        }
    }

    pub fn set_status(&self, status: BrowserClientStatus) {
        *self.status.lock() = status;
    }

    pub fn get_id(&self) -> String {
        self.id.clone()
    }

    pub fn get_status(&self) -> BrowserClientStatus {
        self.status.lock().clone()
    }

    pub async fn init(&self) {
        self.set_status(BrowserClientStatus::Initialized);
    }

    pub async fn start(&self, _engine: EngineProcess) {
        self.set_status(BrowserClientStatus::Started);
    }
}

/// Create a test browser configuration
pub fn create_test_config() -> Browser {
    let mut config = Browser::default();
    config.kind = "chromium".to_string();
    config.mode = BrowserMode::Socket;
    config.headless = true;
    config.window_width = 1920;
    config.window_height = 1080;
    config.socket_host = Some("localhost".to_string());
    config.socket_port = Some(9222);
    config.socket_endpoint = Some("/devtools".to_string());
    config.socket_identifier = Some("test-browser".to_string());
    config
}

/// Create a test proxy configuration
pub fn create_test_proxy_config() -> NetworkProxy {
    NetworkProxy {
        network: NetworkProxyNetwork {
            host: "127.0.0.1".to_string(),
            port: 8888,
            insecure_port: 8080,
            ..Default::default()
        },
        enable: true,
        ..Default::default()
    }
}

/// Generate sample HTML for testing
pub fn create_sample_html(title: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1.0">
    <title>{}</title>
</head>
<body>
    <header>
        <h1>{}</h1>
        <nav>
            <a href="/home" id="home-link">Home</a>
            <a href="/about" id="about-link">About</a>
        </nav>
    </header>
    <main>
        <p class="content">This is sample content for testing.</p>
        <button id="test-button" class="btn btn-primary">Click Me</button>
        <form id="test-form">
            <input type="text" id="username" name="username" placeholder="Username" />
            <input type="password" id="password" name="password" placeholder="Password" />
            <input type="submit" value="Submit" />
        </form>
    </main>
    <footer>
        <p>Copyright 2026</p>
    </footer>
</body>
</html>"#,
        title, title
    )
}

/// Generate sample HTML with forms
pub fn create_sample_html_with_forms() -> String {
    r#"<!DOCTYPE html>
<html>
<head><title>Form Test</title></head>
<body>
    <form id="login-form" action="/login" method="post">
        <label for="email">Email:</label>
        <input type="email" id="email" name="email" required />
        
        <label for="password">Password:</label>
        <input type="password" id="password" name="password" required />
        
        <label for="remember">
            <input type="checkbox" id="remember" name="remember" />
            Remember me
        </label>
        
        <select id="role" name="role">
            <option value="user">User</option>
            <option value="admin">Admin</option>
        </select>
        
        <button type="submit" id="submit-btn">Login</button>
    </form>
    
    <form id="search-form">
        <input type="search" id="search-query" name="q" placeholder="Search..." />
        <button type="submit">Search</button>
    </form>
</body>
</html>"#
        .to_string()
}

/// Generate sample HTML with popups
pub fn create_sample_html_with_popups() -> String {
    r#"<!DOCTYPE html>
<html>
<head><title>Popup Test</title></head>
<body>
    <div class="content">
        <h1>Main Content</h1>
        <p>This page has popups.</p>
    </div>
    
    <div id="cookie-banner" class="banner">
        <p>We use cookies</p>
        <button class="accept-cookies">Accept</button>
        <button class="close" aria-label="Close banner">×</button>
    </div>
    
    <div class="modal" id="newsletter-modal">
        <div class="modal-content">
            <button class="modal-close" data-dismiss="modal">Close</button>
            <h2>Subscribe to Newsletter</h2>
            <form>
                <input type="email" placeholder="Enter email" />
                <button type="submit">Subscribe</button>
            </form>
        </div>
    </div>
    
    <div class="notification">
        <span>New notification!</span>
        <button class="dismiss-notification">Dismiss</button>
    </div>
</body>
</html>"#
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_create_test_config() {
        let config = create_test_config();
        assert_eq!(config.kind, "chromium");
        assert!(config.headless);
        assert_eq!(config.window_width, 1920);
    }

    #[test]
    fn test_create_test_proxy_config() {
        let proxy = create_test_proxy_config();
        assert_eq!(proxy.network.host, "127.0.0.1");
        assert!(proxy.enable);
    }

    #[test]
    fn test_create_sample_html() {
        let html = create_sample_html("Test Title");
        assert!(html.contains("<title>Test Title</title>"));
        assert!(html.contains("<h1>Test Title</h1>"));
        assert!(html.contains("test-button"));
    }

    #[test]
    fn test_create_sample_html_with_forms() {
        let html = create_sample_html_with_forms();
        assert!(html.contains("login-form"));
        assert!(html.contains("type=\"email\""));
        assert!(html.contains("type=\"password\""));
    }

    #[test]
    fn test_create_sample_html_with_popups() {
        let html = create_sample_html_with_popups();
        assert!(html.contains("cookie-banner"));
        assert!(html.contains("accept-cookies"));
        assert!(html.contains("modal-close"));
    }

    #[tokio::test]
    async fn test_mock_browser_client() {
        let client = MockBrowserClient::new("test-client".to_string());

        assert_eq!(client.get_id(), "test-client");
        assert_eq!(client.get_status(), BrowserClientStatus::Created);

        client.init().await;
        assert_eq!(client.get_status(), BrowserClientStatus::Initialized);

        let mock_engine = EngineProcess::new();
        client.start(mock_engine).await;
        assert_eq!(client.get_status(), BrowserClientStatus::Started);
    }
}
