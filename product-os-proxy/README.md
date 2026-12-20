# Product OS : Proxy

[![Crates.io](https://img.shields.io/crates/v/product-os-proxy)](https://crates.io/crates/product-os-proxy)
[![Documentation](https://docs.rs/product-os-proxy/badge.svg)](https://docs.rs/product-os-proxy)
[![Rust 1.81+](https://img.shields.io/badge/rust-1.81%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-proxy)

HTTP and HTTPS interception proxy based on hudsucker, with optional VPN and Tor tunneling.

## Feature Flags

Product OS : Proxy uses feature flags to minimize dependencies and binary size:

- **`default`**: Enables `decoder`, `rcgen_ca`, `rustls_client`, and `http2` (recommended for most use cases)
- **`decoder`**: HTTP content encoding/decoding support (gzip, brotli, deflate, zstd)
- **`http2`**: HTTP/2 protocol support
- **`rcgen_ca`**: Certificate authority using rcgen (recommended, pure Rust)
- **`rustls_client`**: TLS client using rustls (recommended, pure Rust)
- **`vpn`**: Route traffic through VPN connections
- **`relay`**: Enable Product OS Relay transport integration
- **`interactive`**: Enable interactive prompts
- **`cli`**: Enable the command-line interface and its interactive prompts


## Installation

```toml
[dependencies]
product-os-proxy = "0.0.26"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-proxy](https://docs.rs/product-os-proxy).


## Capabilities

- **MITM Proxying**: Intercept and modify HTTP/HTTPS traffic with custom middleware
- **WebSocket Support**: Handle WebSocket connections with custom message processing
- **TLS Certificate Authority**: Automatic certificate generation for HTTPS interception
- **Content Decoding**: Support for gzip, brotli, deflate, and zstd compression (with `decoder` feature)
- **VPN Tunneling**: Route proxy traffic through VPN connections (with `vpn` feature)
- **Relay Transport**: Use a configured Product OS Relay runtime (with `relay` feature)
- **⚡ HTTP/2 Support**: Full HTTP/2 protocol support (with `http2` feature)
- **Custom Middleware**: Implement custom request/response handlers

## Quick Start

### Basic Proxy

```rust
use product_os_proxy::{
    NetworkProxy, NetworkProxyCertificateAuthority, NetworkProxyCertificateAuthorityManaged,
    NetworkProxyCompression, NetworkProxyNetwork, NetworkProxyTunnel, Proxy, TunnelType,
};

#[tokio::main]
async fn main() -> Result<(), product_os_utilities::ProductOSError> {
    // Configure the proxy (use ..Default::default() for other fields)
    let config = NetworkProxy {
        enable: true,
        network: NetworkProxyNetwork {
            secure: true,
            host: "127.0.0.1".to_string(),
            port: 8080,
            listen_all_interfaces: false,
            allow_insecure: false,
            insecure_port: 0,
        },
        certificate_authority: Some(NetworkProxyCertificateAuthority {
            managed: Some(NetworkProxyCertificateAuthorityManaged {
                enabled: true,
                serve_cert_endpoint: true,
                ..Default::default()
            }),
            ..Default::default()
        }),
        compression: NetworkProxyCompression::None,
        custom_requester: false,
        enable_tunnel: false,
        tunnel_settings: NetworkProxyTunnel {
            tunnel_type: TunnelType::Vpn,
            ..Default::default()
        },
        ..Default::default()
    };

    // Create and start the proxy
    let mut proxy = Proxy::new(config);
    proxy.run().await?;

    // Proxy is now running in the background after startup has succeeded
    Ok(())
}
```

### Custom Middleware

Implement custom middleware to inspect and modify traffic:

```rust
use product_os_proxy::{Proxy, ProxyMiddleware};
use product_os_server::{ProductOSMiddlewareAsync, BeforeResult, RequestData};
use product_os_http::{Request, Response};
use product_os_http_body::BodyBytes as Body;
use async_trait::async_trait;
use std::sync::Arc;

#[derive(Clone)]
struct LoggingMiddleware;

#[async_trait]
impl ProductOSMiddlewareAsync for LoggingMiddleware {
    async fn before(&self, request: Request<Body>) -> BeforeResult {
        println!("Request: {} {}", request.method(), request.uri());
        BeforeResult::Result(request)
    }

    async fn after(&self, response: Response<Body>, _request_data: RequestData) -> Response<Body> {
        println!("Response: {}", response.status());
        response
    }

    // ... implement other required methods (success, failure, error, etc.)
}

// Use the middleware
let middleware = ProxyMiddleware::new(Arc::new(LoggingMiddleware));
proxy.set_middleware(Some(middleware));
```

## Certificate Authority Setup

### Managed CA (recommended)

```json
"certificateAuthority": {
  "managed": {
    "enabled": true,
    "storagePath": "~/.product-os/proxy",
    "serveCertEndpoint": true
  },
  "trust": {
    "verifyOnStartup": true,
    "onMissingTrust": "guide",
    "allowAutoInstall": true,
    "activeHttpsProbe": true,
    "targets": ["system", "firefox", "chromium-profile"]
  }
}
```

Default storage: `~/.product-os/proxy/` (or `$PRODUCT_OS_HOME/proxy/`).

Generate and install trust via CLI:

```bash
cargo run --release --features cli --bin pos-proxy -- cert generate
cargo run --release --features cli --bin pos-proxy -- cert guide
cargo run --release --features cli --bin pos-proxy -- cert install --trust
cargo run --release --features cli --bin pos-proxy -- cert install --target firefox --trust
cargo run --release --features cli --bin pos-proxy -- cert install --target chromium-profile --trust
cargo run --release --features cli --bin pos-proxy -- cert install --target macos-user --trust   # macOS, no sudo
cargo run --release --features cli --bin pos-proxy -- cert status
```

### Trust targets

| Target | Description |
|--------|-------------|
| `system` | OS trust store (Keychain, Windows Root, Linux CA bundle) |
| `firefox` | Firefox NSS certificate databases |
| `chromium-profile` | Chrome/Chromium profile NSS databases |
| `macos-user` | macOS login keychain without sudo |

### Active HTTPS probe

When `activeHttpsProbe` is `true`, the proxy waits until its listen port accepts connections, then performs a CONNECT + TLS request to `example.com:443` through itself using only the managed CA as trust anchor. This validates end-to-end MITM signing after store trust checks pass.

The probe runs **after** the proxy starts (not during preflight store checks). Use `pos-proxy cert guide` → “Run active HTTPS self-test” when the proxy is already running.

### Interactive cert guide

`pos-proxy cert guide` launches a dialoguer menu (with `--features cli`):

1. Auto-install and trust
2. Manual steps
3. Export CA to Desktop
4. Re-check trust status
5. Run active HTTPS self-test through proxy
6. Skip

### mkcert migration

Reuse an existing mkcert CA (already trusted via `mkcert -install`):

```json
"certificateAuthority": {
  "files": {
    "certFile": "/path/to/mkcert/rootCA.pem",
    "keyFile": "/path/to/mkcert/rootCA-key.pem"
  }
}
```

### Programmatic API

```rust
use product_os_proxy::Proxy;

let ca = Proxy::generate_certificate_authority(None); // in-memory CA
let managed = Proxy::load_or_create_managed_certificate_authority(None)?;
```

**Security:** Configure proxy clients to trust the proxy CA certificate while keeping certificate verification enabled. Never bypass certificate validation. Never share the CA private key; store it securely with appropriate access controls.

## TLS compatibility

External HTTPS supports two modes. The default intercepted mode terminates TLS at the proxy and requires TLS 1.3 with the Product OS quantum provider (X25519MLKEM768 hybrid key exchange and ML-DSA-65 certificate signatures) on both TLS legs. A legacy TLS or classical-only peer will not negotiate in this mode.

For legacy clients or destinations, set `opaque_tls: true` in `NetworkProxy`:

```rust
use product_os_proxy::NetworkProxy;

let config = NetworkProxy {
    opaque_tls: true,
    ..Default::default()
};
```

External HTTPS `CONNECT` traffic then passes through as an opaque byte tunnel, so the client and destination negotiate TLS directly. This supports their mutually compatible legacy TLS versions and non-quantum algorithms, but the proxy cannot inspect or modify the encrypted HTTP traffic. Product OS local pseudo-hosts remain interceptable for bootstrap and control pages. The TLS version requirement for intercepted connections is unchanged.

## Configuration boundary

`NetworkProxy`, `NetworkProxyCertificateAuthority`, and related MITM types are owned by **product-os-proxy**. Downstream crates (`product-os-agents-browser`, `product-os-runner`) depend on `product-os-proxy` for proxy configuration and CA material — they should not duplicate proxy config structs or path-resolution logic. Use `load_certificate_authority` and `LoadedCa::to_managed_config()` when you need a managed CA from loaded cert/key paths.

## Architecture

The proxy operates as a MITM proxy with the following flow:

```mermaid
graph LR
    Client --> Proxy
    Proxy --> CA[Certificate Authority]
    CA --> TLS[TLS Handshake]
    TLS --> Middleware
    Middleware --> Tunnel[VPN/Relay Optional]
    Tunnel --> Server
    Server --> Tunnel
    Tunnel --> Middleware
    Middleware --> Client
```

1. **Accept Connection**: Client connects to proxy
2. **HTTPS CONNECT**: Intercept CONNECT requests for HTTPS traffic
3. **Certificate Generation**: Generate temporary certificates signed by CA
4. **TLS Termination**: Establish TLS connections with clients
5. **Middleware Processing**: Apply custom request/response transformations
6. **Tunneling** (optional): Route through VPN or Product OS Relay (with the `relay` feature)
7. **Forward Request**: Send request to destination server
8. **Response Processing**: Apply middleware transformations
9. **Return Response**: Send response back to client

## Examples

See the [`examples/`](https://github.com/eremyjay/product-os/tree/main/product-os-proxy/examples) directory for complete working examples:

- [`basic_proxy.rs`](https://github.com/eremyjay/product-os/blob/main/product-os-proxy/examples/basic_proxy.rs) - Minimal proxy setup
- [`custom_middleware.rs`](https://github.com/eremyjay/product-os/blob/main/product-os-proxy/examples/custom_middleware.rs) - Custom request/response handling

Run examples with:

```bash
cargo run --release --example basic_proxy --features="default"
cargo run --release --example custom_middleware --features="default"
```

## Connection handling

- **Async I/O**: Uses Tokio
- **Streaming**: Uses `Bytes` to limit data copying
- **Connection Pooling**: Reuses connections to backend servers
- **Certificate Caching**: Caches generated certificates to reduce overhead
- **Parallel Processing**: Handles multiple connections concurrently

## Security Considerations

When using MITM proxying, be aware of security implications:

1. **Certificate Trust**: Clients must trust your CA certificate
2. **Private Key Security**: Protect your CA private key
3. **Traffic Inspection**: Only inspect traffic you have authorization to intercept
4. **Compliance**: Ensure compliance with relevant regulations (GDPR, CCPA, etc.)
5. **Logging**: Be mindful of sensitive data in logs
6. **Encryption**: All traffic between client and proxy should be encrypted

## Thread Safety

The `Proxy` struct is not `Send` or `Sync` by design, as it manages mutable state. However:

- Use it within a single async task
- The internal proxy implementation is thread-safe
- Handles multiple concurrent connections safely
- Middleware should implement `Clone + Send + Sync`

## Minimum Supported Rust Version

This crate requires Rust 1.81 or later.

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
cargo doc --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).


### Operational explanations

Proxy lifecycle/network events include required reviewed explanations and finite
reason/stage categories. They suggest relevant checks without claiming an exact
cause from a generic error. Immediate HTTP response records distinguish status
classes and upgrade acknowledgments; they do not confirm full body delivery or
remote application effects. Agents Browser preserves these fields. Typed dependency
causes and live runtime scenario coverage remain incomplete.

Listener bind/accept failures preserve typed OS cause categories and reviewed checks,
including address conflicts, permissions and resource pressure. These optional cause
fields exclude raw errors and endpoint values; generic lifecycle explanations remain
available for call sites that do not yet preserve a typed dependency error.

HTTP response codes now select `request.completed` (100–399), `request.rejected`
(400–499), `request.failed` (500–599), or `request.unexpected_status` (other).
Agents Browser renders these at Debug, Warn, Error and Warn respectively. Consumers
that filtered only `request.completed` must include the new codes to retain error
response visibility. Only one immediate-response event is emitted per request.

Shutdown completion includes tracked connections at drain entry and elapsed drain
time. Stop-wait timeouts include measured duration and the configured limit. A
caller timeout may precede later drain completion; neither record confirms rollback
of upstream work or termination of detached upgraded tunnels.

### Additional structured-log consumers

`Proxy::add_log_trace` adds a hook alongside the current hook, preserving existing
consumer counters and attempting both consumers if one returns an error.
`with_log_trace` continues to replace the configured hook. Additions are not
deduplicated; explicitly adding the same consumer twice delivers twice. This
allows an embedding crawler to receive proxy diagnostics without erasing a hook
configured by its caller. No proxy configuration, traffic or TLS policy changes.
