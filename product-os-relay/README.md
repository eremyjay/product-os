# Product OS : Relay

[![Crates.io](https://img.shields.io/crates/v/product-os-relay)](https://crates.io/crates/product-os-relay)
[![Documentation](https://docs.rs/product-os-relay/badge.svg)](https://docs.rs/product-os-relay)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

This crate defines the versioned relay wire protocol, tenant-scoped policy, enrollment claim validation, relay-token contracts, and evidence-capture interfaces. It deliberately opens no sockets and proxies no traffic.

## Use this crate when

You are building a relay gateway, a native relay client, or an integration such as
`product-os-proxy` that must select a consented relay participant and fail closed. The crate owns
protocol and policy contracts; the surrounding application owns TLS termination, authentication
keys, socket lifecycle, secure credential storage, and operational monitoring.

## Installation

Add the crate to the host application's `Cargo.toml`:

```toml
[dependencies]
product-os-relay = "0.0.9"
```

Enable `gateway` only in the host that mounts the Axum WebSocket router. The default feature set
contains the protocol and policy contracts without a listener.

```toml
product-os-relay = { version = "0.0.9", features = ["gateway"] }
```

## Feature flags

- `gateway` enables the Axum and Tokio integration used by a host that mounts the relay WebSocket router.
- `product-os-routing` adapts the gateway router to `ProductOSRouter` for a host served through
  `product-os-server`; it includes `gateway`.
- The default feature set contains only the protocol, policy, routing, and evidence contracts.

## API map

- `protocol` — versioned frames, capabilities, stream sequencing, and frame validation.
- `RelayPolicy` and `RelayScope` — tenant/test-run authorization boundaries.
- `gateway` (feature-gated) — WebSocket router and enrollment validation integration.
- `direct` — peer-bound direct-session grants, scoped agent-to-relay bindings, and direct-tunnel lifecycle contracts.
- `EncryptedEvidenceStore` — bounded, application-encrypted evidence capture.
- `RelayOutbound` — request and byte-stream interfaces consumed by `product-os-proxy`.

## Protocol

Every JSON frame is an object containing `version`, `type`, and `payload`. Version `1` is the only accepted version. Unknown versions, unknown message types, extra top-level fields, malformed JSON, and frames larger than the configured frame limit are rejected before dispatch.

Clients use `hello` / `enroll`, `heartbeat`, and `visibility` for lifecycle; `dispatch`, `stream_chunk`, `stream_credit`, `complete`, and `cancel` for work; and `error` for typed failures. Payload schemas are documented by the Rust types in `protocol`.

## Defaults and limits

`RelayPolicy::default()` is deny-by-default: no origin, method, egress label, or header is allowed until configured. The safe-header allowlist contains only `accept`, `accept-language`, `content-language`, and `content-type`; authorization, cookies, and browser-controlled headers are never forwarded. A single operation can transfer at most 10 GiB in either direction. Default request, idle, and frame limits are intentionally conservative and can be tightened per tenant/test run.

## Direct agent–relay data plane

`DirectSessionGrantAuthority` selects only a relay participant bound to the
authenticated ingress agent, then signs a short-lived grant bound to exact
scope, agent/relay identities, operation, target, endpoint, limits, and
binding revision. The WSS gateway distributes `direct_assignment` and
`direct_peer_offer` control frames but does not carry direct TCP or UDP bytes.

Use `DirectTunnelMode::PreferDirectTurnFallback` when operational
availability permits a separately authorized legacy relay dispatch after an
eligible peer-connectivity failure. It first attempts direct QUIC and cannot
reuse the direct grant for fallback. Identity, signature, policy, revocation,
and target-authorization errors always fail closed. `StrictDirect` prohibits
gateway payload fallback entirely. See
the [direct agent–device data-plane design](https://github.com/eremyjay/product-os/blob/main/docs/architecture/direct-agent-device-data-plane.md)
for roles, lifecycle, and deployment boundaries.

## Browser requirements and limitations

The web client can perform HTTP and WebSocket relay work only. It cannot provide native TCP, bypass CORS, attach arbitrary request headers, or read cross-origin responses unless the target grants the browser origin in CORS. Targets must allow the configured relay web origin, requested methods and safe headers, and expose any response headers the client needs. Enrollment JWT verification must use the configured issuer and audience; a JWKS-backed verifier is supplied to the gateway through `EnrollmentJwtVerifier`.

## Gateway deployment and operations

### Gateway diagnostics

Attach the host's `LogTrace` with `Gateway::with_log_trace`. The Relay Gateway
host forwards its hook to the WSS gateway and mobile bootstrap router.
Standalone bootstrap hosts can use `mobile_relay_bootstrap_router_with_log_trace`.
The default hook is a no-op. Gateway events report reviewed stages, reasons,
outcomes and guidance, with optional gateway-local connection sequences and
byte counts. They exclude credentials, peer addresses, destinations and payloads.
Queued writes and local sink completion do not confirm remote receipt.

Enable the `gateway` feature to mount `gateway::host_router_with_tls_policy` at `/v1/relay`; the host terminates TLS and provides `ConnectInfo<SocketAddr>`. Configure an HTTPS-only canonical public origin with `DeploymentTlsPolicy`. If TLS terminates upstream, the trusted proxy must replace (not append) `X-Forwarded-Proto`, validate it as HTTPS via the policy, and strip client-supplied forwarding headers before traffic reaches Axum. The host router also exposes `/.well-known/jwks.json`, `/metrics`, and `/healthz`; keep metrics on the control plane or require deployment authentication.

For a Product OS host, enable `product-os-routing` and use
`gateway::host_product_os_routing_with_tls_policy`. It returns a `ProductOSRouter` that can be
served by `ProductOSServer`; [`product-os-relay-gateway`](https://github.com/eremyjay/product-os/blob/main/src/product-os-relay-gateway/README.md)
provides the direct-TLS/WSS host composition. This keeps Axum at the framework-integration
boundary rather than in the embedding application.

The WSS Origin must exactly match the tenant/test-run policy. A client sends `hello`, then `enroll`; after verification it receives a short-lived `enrollment_accepted` session. Disconnect, local stop, or heartbeat expiry removes it from selection; hidden web clients drain.

### Mobile participant bootstrap

Mount `gateway::mobile_relay_bootstrap_router` beside the gateway host. It accepts `POST`
`/v1/mobile-relay/bootstrap` with `Authorization: Bearer <bootstrap-token>` and returns the
canonical WSS gateway URL, JWKS URL, issuer, audience, and a short-lived signed enrollment bearer.
The mobile app asks its participant for only the HTTPS relay-server URL and that bootstrap token;
it never asks the participant to enter signing or routing configuration. The embedding host owns
the `MobileRelayBootstrapProvider`: it may validate a temporary agreed token today and use
`product-os-oauth` later. Apply TLS, rate limits, audit logging (without credentials), and
`Cache-Control: no-store` at the deployment boundary.

`list_clients` and `revoke_client` require an exact `RelayScope`. Revocation immediately removes a live client and prevents re-enrollment. Status and audit APIs expose coarse egress metadata only—never a raw source IP or participant browser session.

### Consent and participant controls

Do not issue or accept enrollment credentials until the participant has granted informed consent for
the exact tenant/test-run and declared native or browser capabilities. Show the selected scope,
target-policy summary, and stop/revoke action in the client host. A local stop or revoke must clear
the enrollment bearer from secure storage, close active target streams, and prevent reconnect until
the participant enrolls again. Gateway-side revocation is scoped to the exact tenant/test-run and
must be used for a lost device, compromised browser context, or participant withdrawal.

### Target onboarding checklist

Before enabling a target, record its owner, permitted tenant/test-run scope, methods, headers,
egress labels, redirect policy, and maximum response size. Browser targets must explicitly grant
the relay origin through CORS and validate relay WebSocket tokens through the agreed
`Sec-WebSocket-Protocol` value. Validate issuer, audience, expiry, and dispatch binding before
every target access; do not accept participant cookies or authorization headers as relay identity.

### Incident response checklist

For suspected misuse, revoke the exact client scope, stop new assignments, preserve only
redacted evidence and immutable audit events, rotate affected signing/enrollment credentials,
and notify the participant through the documented consent channel. Do not restore a route by
adding a bypass: the policy remains no direct/VPN/Tor egress. Investigate and re-enroll the
participant before resuming.

## Routing and streams

The Phase 03 router is fail-closed: it selects an eligible relay client or returns a typed unavailable/policy/quota error; it never connects directly to an upstream target. Dispatches retain a stable ID, use a short-lived per-attempt token, and may retry once on a different client only before response bytes begin. Browser HTTP/WebSocket work requires a policy-approved origin, method, and egress label; raw TCP is native-only.

Streams use receiver-issued byte credits, ordered sequence numbers, bounded queues, startup/idle deadlines, and the 10 GiB per-direction hard limit. Native TCP lifecycle frames must be ordered `open`, zero or more `read`/`write`, then `close`.

## Proxy integration

`product-os-proxy` exposes its relay integration behind the `relay` feature. Configure ordinary routes as `Direct`, `Vpn`, or `Tor`; those behaviors are unchanged. A `RelayRequired(RelayRouteConfig)` contains the exact tenant/test-run, allowed egress labels, and declared required capabilities. It must be connected to `RelayOutbound`, which has separate request-level and byte-stream transports.

HTTP(S) and WebSocket handshakes are sent through `RequestOutboundTransport` after middleware has run, preserving the transformed method, target, headers, and body. CONNECT and native TCP use `ByteStreamOutboundTransport` exclusively. A relay-required route does not have a direct, VPN, or Tor fallback: inability to assign a compatible relay client produces a typed error.

## Evidence capture

`EncryptedEvidenceStore` accepts an application-managed `EvidenceEncryptor`; plaintext never crosses its persistence boundary. Capture is streamed into a tenant/test-run quota and should only receive parseable, policy-redacted traffic. Opaque TLS is classified as metadata-only and must not be passed to the capture writer. Access and export require an exact authorized scope and produce immutable audit events. Call `delete_expired(now_ms)` from the scheduled retention job; it deletes records at seven days.

Expose `gateway_jwks(&publisher, now_ms)` unchanged at `/.well-known/jwks.json`. Rotate a new key with a future overlap deadline so controlled targets can validate tokens signed by both the old and new key during rollout. Targets must validate issuer, audience, expiry, and exact dispatch binding; browser targets must also allow the configured relay origin, methods, safe request headers, and needed exposed response headers through CORS.

## Development

```bash
cd src/product-os-relay
cargo test --release
cargo test --release --features gateway
```

## Testing

Run this crate’s checks from its package directory:

```bash
cargo test --release --package product-os-relay
cargo check --release --package product-os-relay
cargo doc --release --package product-os-relay
```

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
