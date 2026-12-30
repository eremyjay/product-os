# Product OS Browser

[![Crates.io](https://img.shields.io/crates/v/product-os-browser)](https://crates.io/crates/product-os-browser)
[![Documentation](https://docs.rs/product-os-browser/badge.svg)](https://docs.rs/product-os-browser)
[![Rust 1.94+](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-browser)

Browser automation through a proxy and WebSocket control interface.

## Feature flags

- `default`: No features enabled by default
- `endpoints`: HTTP endpoint handlers for browser control via API (`/visit`, `/add_actor`, `/act`, `/status`, etc.)
- `redis`: Redis-backed key-value store for caching and state
- `memory`: In-memory key-value store for caching and state
- `local_search`: XPath and CSS selector search via `scraper`, `sxd-xpath`, and `sxd-document`
- `webview`: Native WebView support via `wry` and `tao`
- `relay`: Product OS Relay transport integration through the configured proxy

## Installation

```toml
[dependencies]
product-os-browser = "0.0.54"
```

## Documentation

Full API documentation is available at [docs.rs/product-os-browser](https://docs.rs/product-os-browser).

## Browser script assets

The JavaScript automation assets are proprietary and are excluded from the published Cargo
package. They are also required for the default automation-script profile.

Obtain the authorized asset bundle separately, place the scripts in a controlled
directory, and set `Browser.scripts_path` to that directory before starting browser
automation. The crate package does not contain a fallback copy of those assets.

## Usage

Create a `ProductOSBrowser` from a `Browser` configuration, then initialize its proxy and browser engine. Choose the browser executable, profile, proxy, and storage settings for your deployment before starting it.

```rust,no_run
use product_os_browser::{config::Browser, ProductOSBrowser};

async fn start_browser() -> Result<(), product_os_browser::ProductOSError> {
    let mut browser = ProductOSBrowser::new(
        "example-browser".to_owned(),
        None,
        Browser::default(),
        None,
        None,
    )?;
    browser.init_proxy().await?;
    browser.init_browser().await?;
    Ok(())
}
```

The `endpoints` feature adds HTTP handlers. Enable `webview` only for native WebView support. See the feature table and [Shadow Mode](#shadow-mode) before enabling optional integrations.

## Features

- **Browser Controller**: Control browsers without Selenium
- **Instruction Language**: Define page actions in an instruction language
- **Multi-Engine Support**: Chromium-based (Chrome, Edge), Gecko-based (Firefox), and native WebView engines
- **Shadow Mode**: User-invisible headed automation (`offscreen` default) plus legacy engine headless and visible debug modes
- **Proxy Integration**: Uses Product OS Proxy for configured VPN or Product OS Relay routes
- **Content Caching**: Proxy-level content caching for performance
- **Actor System**: Pluggable actor-based handlers for HTTP requests and page content
- **WebSocket Automation**: Real-time browser communication via WebSocket
- **Content Filtering**: Proxy middleware for content filtering, replacement, injection, and header manipulation
- **Compression**: Gzip and Brotli compression/decompression support
- **Local Search**: Optional XPath and CSS selector-based content search
- **Bot Detection Avoidance**: Adaptive popup handling, response monitoring, and script injection

## Shadow Mode

**Shadow Mode** runs a headed browser with its window hidden from the user.

| `shadow_mode` | User sees window? | Engine |
|---------------|-------------------|--------|
| `offscreen` | No (off-screen / OS-hidden) | Headed |
| `visible` | Yes | Headed |

Set on `Browser.shadow_mode` or via `ProductOSBrowser::set_shadow_mode()`. Legacy `headless: true`
still uses true engine headless (CI escape hatch).

## Bot Detection Avoidance

The browser provides the following options for reducing automation signals.

### Features

- **Adaptive Popup Dismissal**: Automatically detects and dismisses popups with frequency reduction after successful dismissals
- **Verified Input Retry**: Verifies text was actually entered into fields and retries with popup checks on failure
- **Enhanced Random Delays**: Adds gaussian noise to delays for more human-like timing patterns
- **Response Monitoring**: Classifies redirects and data responses to avoid capturing intermediate states
- **Stealth Script Injection**: Runtime JavaScript injection to mask automation signals (navigator.webdriver, window.chrome, etc.)

### Configuration

All bot detection features can be individually enabled or disabled:

```json
{
  "bot_detection_features": {
    "adaptive_popup_handling": true,
    "verified_input_retry": true,
    "enhanced_random_delays": true,
    "response_monitoring": true,
    "stealth_script_injection": true
  },
  "popup_selectors": {
    "common": [
      "button:has-text('Accept')",
      "button:has-text('Close')",
      "[class*='close']",
      "[aria-label*='close']"
    ],
    "site_specific": {
      "example.com": [
        "#specific-popup-close"
      ]
    }
  },
  "human_behavior": {
    "typing_min_ms": 50,
    "typing_max_ms": 150,
    "action_delay_min_ms": 500,
    "action_delay_max_ms": 1500,
    "gaussian_noise": true
  }
}
```

### Feature Descriptions

| Feature | Default | Description | When to Disable |
|---------|---------|-------------|-----------------|
| `adaptive_popup_handling` | `true` | Automatically detects and dismisses popups with frequency reduction | Site has no popups or causes conflicts |
| `verified_input_retry` | `true` | Verifies text actually entered into fields and retries on failure | Simple sites where verification adds overhead |
| `enhanced_random_delays` | `true` | Adds gaussian noise to delays for more human-like variation | Performance tuning or debugging |
| `response_monitoring` | `true` | Intelligently classifies redirect vs data responses | All responses should be captured as-is |
| `stealth_script_injection` | `true` | Injects runtime scripts to mask automation signals | Already handled by launch flags or causes issues |

### Configuration Modes

#### Maximum Stealth (Default)
All features enabled for maximum bot detection avoidance:

```json
{
  "bot_detection_features": {
    "adaptive_popup_handling": true,
    "verified_input_retry": true,
    "enhanced_random_delays": true,
    "response_monitoring": true,
    "stealth_script_injection": true
  }
}
```

#### Performance Mode
Minimal overhead, only essential features:

```json
{
  "bot_detection_features": {
    "adaptive_popup_handling": false,
    "verified_input_retry": false,
    "enhanced_random_delays": false,
    "response_monitoring": false,
    "stealth_script_injection": true
  }
}
```

#### Debugging Mode
Use this mode for predictable debugging behavior:

```json
{
  "bot_detection_features": {
    "adaptive_popup_handling": true,
    "verified_input_retry": true,
    "enhanced_random_delays": false,
    "response_monitoring": false,
    "stealth_script_injection": true
  }
}
```

### Popup Selector Configuration

Define selectors for automatic popup dismissal:

```json
{
  "popup_selectors": {
    "common": [
      "button:has-text('Accept')",
      "button:has-text('Close')",
      "button:has-text('OK')",
      "[class*='close']",
      "[class*='dismiss']",
      "[data-testid*='close']",
      ".modal-close",
      ".cookie-accept",
      "[aria-label*='close']",
      "[aria-label*='dismiss']"
    ],
    "site_specific": {
      "example.com": [
        "#specific-popup-close",
        ".site-modal-dismiss"
      ],
      "another-site.com": [
        "button[data-test='accept-cookies']"
      ]
    }
  }
}
```

### Response Monitoring

The response monitor distinguishes redirects from data.

```rust
use product_os_browser::response::{ResponseMonitor, classify_response};

let mut monitor = ResponseMonitor::new();

// Check if a response should be captured
if monitor.should_capture(url, body, true) {
    // This is actual data, capture it
    process_response(body);
} else {
    // This is a redirect or loading state, wait for real data
    wait_for_next_response();
}
```

The monitor tracks:
- Redirect URLs that have been seen
- The data endpoint URL (once found)
- Classification of each response (Data, Redirect, or Loading)

## Architecture

The browser uses the following components.

- **Product OS Proxy**: HTTP/HTTPS proxy with middleware for content manipulation
- **WebSocket**: Real-time bidirectional communication with browser extensions/scripts
- **Actor System**: Configurable automation actors with JSON-based instruction scripts
- **Engine Abstraction**: Pluggable browser engine support (Chromium, Gecko, WebView)
- **OXC**: JavaScript minification for injected automation scripts

## Integration

Product OS Browser integrates with the following services.

- **Product OS Proxy**: HTTP/HTTPS proxy tunneling and content manipulation
- **Product OS Server**: WebSocket server and HTTP endpoint hosting
- **Product OS Router**: Request routing for browser API endpoints
- **Product OS Configuration**: Browser, proxy, and VPN configuration management
- **Product OS Request**: HTTP client for content-type head checks
- **Product OS Security**: Random string generation and content hashing
- **Product OS Random**: Random name and user-agent generation
- **Product OS Store**: Key-value store for caching, statistics, and state
- **Product OS Capabilities**: Service and feature registration
- **Product OS Utilities**: File operations and error types

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Operational events

Browser events include reasons and explanations for startup, retries,
readiness and transport state. A readiness timeout does not confirm that the
browser stopped.

`BrowserEngine::start_with_log_trace` reports typed spawn failures without
logging paths, arguments or raw OS messages. Child termination events distinguish
an observed exit, no owned child and a failure. They do not confirm that
detached descendants stopped.

Action and script submission events mark entry into the request method.
Navigation completion means content became available. Capture byte counts do
not establish visual correctness or delivery.

Enable `observability-spans` and install a host-owned `SpanTrace` with
`ProductOSBrowser::with_span_trace` to observe content retrieval and actor
execution. The parent-aware methods accept a `SpanContext` from the caller.
Span attributes exclude URLs, scripts and action content. Cancellation ends
the span with an interrupted outcome. Browser-side trace propagation remains
the responsibility of the embedding application.
