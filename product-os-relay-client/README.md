# Product OS Relay Client

[![Crates.io](https://img.shields.io/crates/v/product-os-relay-client)](https://crates.io/crates/product-os-relay-client)
[![Documentation](https://docs.rs/product-os-relay-client/badge.svg)](https://docs.rs/product-os-relay-client)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

`product-os-relay-client` is the Tauri-independent credential and state-machine core. The
host must implement `SecureStorage`. Enrollment bearers are never returned from the public
status API or included in traffic payloads.

Hosts provide socket, lifecycle, and UI adapters. The core controls consent and revocation.

## Feature flags

The crate has no default features. Its native protocol, credential, and state-machine interfaces are available without enabling a host UI or platform adapter.

## Installation

Add the client core and relay protocol contracts to your application:

```toml
[dependencies]
product-os-relay-client = "0.0.11"
product-os-relay = "0.0.10"
```

## Responsibilities

- Performs the relay enrollment and reconnect state machine.
- Validates relay tokens before a native target request is executed.
- Defines host extension points for secure credential storage, HTTP requests, TCP bridges, and WebSocket sessions.
- Sends typed protocol frames from `product-os-relay`. It does not own application UI, platform lifecycle, or persistent gateway-session state.
- Reports credential-free lifecycle and transfer-counter status to host UIs, and classifies HTTP,
  WebSocket, and opaque TCP traffic for evidence handling.

## Security model

The host must store enrollment credentials in an OS-backed secure store by implementing
`SecureStorage`. A reconnect repeats enrollment so gateway revocation takes effect immediately.
Implement `RelayTokenValidator` to bind each token to the requested method and target before any
outbound action. Do not log enrollment bearers, relay tokens, or target credentials.

## Integration

Construct a `NativeRelayClient` with a secure-store implementation, then pass host-provided token
validation and request execution to `serve_wss_session`. The public trait documentation in
[`src/lib.rs`](src/lib.rs) defines the required host boundaries.

### Direct tunnel handoff

Direct tunnels are agent-to-relay only. The gateway gives the authenticated agent a signed
`DirectAssignment` with the selected relay listener and direct/STUN/TURN candidates. The
agent validates the grant, establishes mTLS QUIC to that relay, and owns the tunnel
lifecycle.

The relay only accepts that agent-initiated connection and serves its grant-bound flows.
Gateway WSS is control-plane-only and is never a payload fallback.

The Tauri host intentionally grants the WebView only consent, status, lifecycle drain/resume, and
revoke commands. It stores the credential through the OS keychain and keeps gateway endpoint
configuration, signature verification, release signing, and updater configuration in the
host/release boundary.


## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
