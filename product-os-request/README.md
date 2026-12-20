# Product OS Request

[API documentation](https://docs.rs/product-os-request) · [License](LICENSE)

An asynchronous HTTP client using Hyper, Tokio and Rustls. The client uses
TLS providers from `product-os-security`. The crate also exposes alloc-only
request and response types.

## Getting started

No features are enabled by default. For the managed request builder, enable
`http_client` and run requests on a Tokio runtime.

```toml
[dependencies]
product-os-request = { version = "0.0.65", default-features = false, features = ["http_client"] }
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

```rust,no_run
use product_os_request::{http_client::HttpClient, TlsProfile};

async fn fetch() -> Result<String, Box<dyn std::error::Error>> {
    let client = HttpClient::builder()
        .https_only(true)
        .tls_profile(TlsProfile::PublicCa)
        .build()?;
    let response = client.get("https://api.example.com/data").send().await?;
    Ok(response.error_for_status()?.text().await?)
}
```

Reuse or clone the client to share its connection pool. The example selects
hybrid key exchange with public CA authentication. The default profile
requires ML-DSA-65 authentication, which ordinary public sites may not support.

## Requests and streaming

The builder supports query parameters, JSON, forms, authentication and
headers. Responses expose status and headers before the body is consumed.

```rust,no_run
use std::collections::BTreeMap;
use product_os_request::{http_client::HttpClient, TlsProfile};

async fn submit() -> Result<u16, Box<dyn std::error::Error>> {
    let client = HttpClient::builder()
        .https_only(true)
        .tls_profile(TlsProfile::PublicCa)
        .build()?;
    let response = client
        .post("https://api.example.com/items")
        .query(&[("source", "app")])
        .bearer_auth("token")
        .json(&BTreeMap::from([("name", "Example")]))
        .send()
        .await?;
    Ok(response.error_for_status()?.status().as_u16())
}
```

Use `chunk()` or `bytes_stream()` to consume a response incrementally.
Dropping the response or stream releases the associated resources. Text
decoding expects UTF-8. For long-lived responses, `no_timeout()` disables
the total deadline while leaving the connection deadline active.

```rust,no_run
use product_os_request::{http_client::HttpClient, TlsProfile};

async fn consume() -> Result<usize, Box<dyn std::error::Error>> {
    let client = HttpClient::builder()
        .https_only(true)
        .tls_profile(TlsProfile::PublicCa)
        .no_timeout()
        .build()?;
    let mut response = client.get("https://api.example.com/stream").send().await?
        .error_for_status()?;
    let mut size = 0;
    while let Some(chunk) = response.chunk().await? {
        size += chunk.len();
    }
    Ok(size)
}
```

## HTTP/3

Enable `http3` alongside `http_client`. TCP remains the default. Select
`Http3Preferred` to learn authenticated Alt-Svc advertisements and fall back
to the configured TCP route before sending a request. Select `Http3Required`
to use QUIC directly, with no TCP fallback.

```rust,no_run
use product_os_request::{http_client::HttpClient, HttpTransportPolicy, TlsProfile};

async fn fetch_h3() -> Result<String, Box<dyn std::error::Error>> {
    let client = HttpClient::builder()
        .tls_profile(TlsProfile::PublicCa)
        .transport_policy(HttpTransportPolicy::Http3Preferred)
        .build()?;
    let response = client.get("https://api.example.com/data").send().await?;
    let _version = response.version();
    Ok(response.text().await?)
}
```

For an explicitly configured QUIC address, use
`.http3_endpoint("https://api.example.com/", address)`. TLS still verifies
the URL hostname. Required mode uses the origin port when no endpoint is set.
HTTP URLs remain on TCP in preferred mode and are rejected in required mode.
HTTPS DNS discovery and 0-RTT are disabled. A request is never retried over
another transport after its HTTP/3 headers may have been sent.

| API | Configuration |
| --- | --- |
| Managed | `HttpClient::builder().transport_policy(...)` |
| Low-level | `ProductOSRequester::set_transport_policy(...)` |
| Blocking | `blocking_client::Client::builder().transport_policy(...)` |
| WebSocket | Use the managed client's `connect_websocket`, or pass a configured requester to `connect_websocket`. |

The default HTTP/1.1 request version leaves transport selection to the
policy. An explicit HTTP/3 version requires a selected QUIC route. HTTP/1.0
and HTTP/2 requests are rejected if policy selects QUIC. Set the policy to
`Tcp` when a specific TCP version is required.

HTTP/3 uses the same `product-os-security` TLS profiles as TCP. Quinn exposes
TLS 1.3 and ALPN, but its stable API does not expose the negotiated key group.
Consequently `TlsInfo::key_exchange_group` is `None` for HTTP/3. The selected
provider still enforces the permitted key exchanges and signatures.

Configured proxies remain in force. For HTTP/3 through SOCKS5, select
`.http3_proxy_mode(Http3ProxyMode::Socks5Udp)`. HTTPS proxies can use
`Http3ProxyMode::ConnectUdp { uri_template }` with an explicitly configured
HTTPS proxy URI template containing `{target_host}` and `{target_port}`.
The proxy must support HTTP/2 extended CONNECT and capsule protocol.
Ordinary HTTP proxies use TCP fallback in preferred mode and are rejected in
required mode. UDP is never sent directly around a configured proxy.

With `websocket` enabled, `HttpClient::connect_websocket` shares HTTP/3
discovery and routing state. The standalone `connect_websocket` function
accepts a requester with an explicit endpoint or required policy. Both use
HTTP/3 extended CONNECT when the peer advertises support. SSE uses the same
streaming response path. A `ResponseTrailers` handle from `response.trailers()`
can be retained while reading the body and inspected after EOF.

## Requester API

Enable `std_hyper` for the lower-level client. Add `json` and `form` for
the corresponding body helpers. Use `try_build` to surface configuration
errors before sending a request.

```rust,no_run
use std::collections::BTreeMap;
use product_os_request::{
    Method, ProductOSClient, ProductOSRequestClient, ProductOSRequester, TlsProfile,
};

async fn send_json() -> Result<u16, Box<dyn std::error::Error>> {
    let mut config = ProductOSRequester::new();
    config.set_tls_profile(TlsProfile::PublicCa);
    config.set_timeout(5_000);
    config.set_connect_timeout(2_000);
    let mut client = ProductOSRequestClient::new();
    client.try_build(&config)?;
    let mut request = client.new_request(Method::POST, "https://api.example.com/items");
    request.try_set_json(&BTreeMap::from([("name", "Example")]))?;
    Ok(client.request(request).await?.status_code())
}
```

For structured forms, use `request.try_set_form(&pairs)` with the `form`
feature. Repeated keys are supported. Use `set_form_encoded` for data that
is already URL-encoded. Use `request_raw` when the HTTP request's repeated
headers, method, version or extensions must be preserved.

The managed builder also accepts structured forms.

```rust,no_run
use product_os_request::{http_client::HttpClient, TlsProfile};

async fn submit_form() -> Result<u16, Box<dyn std::error::Error>> {
    let client = HttpClient::builder()
        .https_only(true)
        .tls_profile(TlsProfile::PublicCa)
        .build()?;
    let response = client
        .post("https://api.example.com/form")
        .form(&[("tag", "one"), ("tag", "two")])
        .send()
        .await?;
    Ok(response.error_for_status()?.status().as_u16())
}
```

## Policies

### TLS and roots

TLS connections use TLS 1.3.

The requester requires HTTPS by default. The high-level `HttpClient` allows
HTTP by default, so use `https_only(true)` when HTTPS is required.

- `TlsProfile::Quantum` is the default and requires hybrid key exchange
  and ML-DSA-65 authentication.
- `TlsProfile::PublicCa` requires hybrid key exchange and permits conventional
  public CA signatures. It does not provide quantum authentication.
- `TlsProfile::Classical` requires the `classical_tls` feature and explicit
  selection. A failed handshake never silently falls back to classical TLS.
- `mailbox_public_acme_tls` exposes the specialized
  `TlsProfile::MailboxPublicAcme` policy for mailbox ACME endpoints.

The high-level client uses bundled WebPKI roots. Configure `native_roots()`
for operating system roots, or `custom_roots_only()` with
`add_root_certificate` for DER-encoded trust anchors. The lower-level
requester uses native roots unless configured otherwise.

`HttpResponse::tls_info()` reports the negotiated destination TLS version and
key exchange group when available. Low-level responses expose `TlsInfo` through
`try_extensions()`. WSS reports it in `HandshakeMetadata::tls_info`. Plain HTTP
and WS have no destination TLS metadata.

The strict profile restricts handshake and certificate-chain signature
verification to ML-DSA-65. Trust anchors are accepted as configured and their
self-signatures are not validated as part of a chain. Public-CA and classical
profiles retain AWS-LC's supported certificate-chain verification algorithms.
All profiles verify the hostname, validity period and trusted chain.

### Redirects and deadlines

Redirects follow up to ten hops by default. Select `RedirectPolicy::None`
or `RedirectPolicy::Limit` to change this. Each destination is validated.
Cross-origin redirects strip credentials and other non-allowlisted headers.
A redirect that requires replaying a non-replayable body fails.

The high-level client defaults to a 60-second total deadline and a 10-second
connection deadline. The requester defaults to one second for each. The
total deadline covers redirects and response-body reads. The connection
deadline covers DNS, TCP, TLS and proxy negotiation.

### Proxies

Connections are direct by default. Configure an HTTP, HTTPS or SOCKS5 proxy
with `proxy` or `ProductOSRequester::set_proxy`. Proxy credentials on a
plain HTTP proxy connection are visible to that proxy and on the network.

HTTPS proxy TLS follows the destination profile by default. Select a separate
policy with `HttpClient::builder().proxy_tls_profile(...)` or
`ProductOSRequester::set_proxy_tls_profile(Some(...))`. The proxy and destination
each verify their own hostname and certificate using the configured trust roots.
Both policies apply to WSS as well. Proxy policy selection has no effect on
plain HTTP or SOCKS5 proxy connections.

With `system_proxy`, the high-level builder can opt into system and
environment proxy rules using `system_proxy()`. It evaluates bypass rules
for the initial destination. These clients return redirects to the caller
for explicit handling so the next destination can be evaluated separately.
System proxy selection cannot be combined with an explicit proxy or DNS pin.

### Cookies, compression and bodies

Enable `hyper_cookies` for the shared in-memory cookie jar and
`hyper_compression` for incremental gzip and Brotli decoding. Independent
clients have independent cookie jars. Streaming uses backpressure. The managed
client limits decoded bytes buffered by `bytes`, `text`, and `json` to 10 MiB by
default. Configure the limit with
`HttpClient::builder().max_buffered_response_bytes(Some(bytes))`; pass `None`
to disable it. The lower-level `ProductOSRequester` also supports
`set_max_buffered_response_bytes`, and its default remains unlimited.

### Tracing

The `distributed-tracing` feature enables optional OpenTelemetry spans.
The host supplies the subscriber. Configure `TracePropagation` with exact
HTTPS origins and pass it to `ProductOSHyperClient::set_trace_propagation`
to opt into outbound trace context. Propagation is checked at every redirect.
Framework events omit URLs, credentials and payloads.

## WebSockets

Enable `websocket` for an HTTP/1.1 WebSocket client. The requester supplies
secure-only, TLS, certificate, DNS pin, explicit proxy and connection timeout
settings. WSS uses the same `product-os-security` profiles as HTTPS. WS requires
`force_secure(false)`. HTTP total timeouts do not apply to the established
connection.

```rust,no_run
# #[cfg(feature = "websocket")]
# async fn example() -> Result<(), Box<dyn std::error::Error>> {
use product_os_request::{ProductOSRequester, websocket::{connect_websocket, Message, WebSocketOptions}};

let (mut socket, metadata) = connect_websocket(
    "wss://example.com/socket",
    &ProductOSRequester::new(),
    WebSocketOptions::default(),
).await?;
socket.send(Message::text("hello")).await?;
if let Some(message) = socket.recv().await? {
    // Handle text, binary, ping, pong or close.
    let _ = message;
}
socket.close(None).await?;
let _ = metadata;
# Ok(())
# }
```

Redirects are returned as handshake errors and never followed. Supply cookies
and authorization explicitly in the handshake headers. Origin and ordered
subprotocol offers are optional. When offered, a subprotocol must be selected
by the server. Trace context is stripped unless an exact WSS origin is
allowlisted through `TracePropagation` with `distributed-tracing` enabled.
Extensions and HTTP/2 extended CONNECT are unsupported.

The connection has one mutable owner. Sending waits for the sink to flush.
Receiving processes and flushes automatic pong and close replies. Optional
heartbeats run while `recv` is polled. Frame, message, write-buffer, upgrade
and close limits are configurable. Cancelling a send may leave a partial write,
so discard the connection afterward. Dropping the connection closes it
immediately. Use `close` for a graceful handshake. Reconnection and replay
remain caller decisions.

## Server-sent events

Enable `sse` for incremental event parsing and optional GET subscriptions.
The parser follows the [HTML event-stream format](https://html.spec.whatwg.org/multipage/server-sent-events.html).

```rust,no_run
# #[cfg(feature = "sse")]
# async fn example() -> Result<(), Box<dyn std::error::Error>> {
use futures_util::StreamExt;
use product_os_request::{
    http_client::HttpClient,
    sse::{ReconnectOptions, SubscriptionOptions},
};

let options = SubscriptionOptions {
    reconnect: Some(ReconnectOptions::default()),
    ..Default::default()
};
let mut events = HttpClient::new().subscribe_sse("https://example.com/events", options)?;
while let Some(event) = events.next().await {
    let event = event?;
    println!("{}: {}", event.event_type, event.data);
}
# Ok(())
# }
```

For a response to any method, including a streaming POST, pass the
`HttpResponse` to `SseStream::from_response`. Parsing never replays that request.
The HTTP client's redirect policy still applies before the response is returned.
Use `RedirectPolicy::None` when redirects must not replay a POST.
The response keeps its HTTP deadline. Use `no_timeout()` on the request when
a long-lived body needs an independent idle timeout.

GET subscriptions are lazy and reconnect only when configured. They send
`Accept: text/event-stream` and resume with the last committed event ID.
HTTP 204 stops the subscription. Redirects are returned as errors, so
credentials and resume IDs are never automatically forwarded to another origin.
The subscription uses a connection/header deadline and an optional body idle
deadline. Dropping it cancels requests, reads and backoff.

Reconnection is bounded by the configured attempt count and delay bounds.
EOF, body failures, idle/header timeouts, connection failures, and HTTP 408,
429 and 5xx responses are eligible. TLS failures, other statuses, invalid
media types and parser limits terminate the stream. Server retry hints are
clamped to the configured bounds. Line and event size limits are configurable.
Malformed UTF-8 is decoded with replacement characters.

For authenticated connections, add headers to the options for the original
destination. Mark credential values sensitive to keep them out of debug output.
The same header types work for WebSockets and SSE subscriptions.

```rust,no_run
# #[cfg(all(feature = "websocket", feature = "sse"))]
# fn example() -> Result<(), Box<dyn std::error::Error>> {
use product_os_request::{http_client::{header, HeaderValue}, sse::SubscriptionOptions, websocket::WebSocketOptions};

let mut authorization = HeaderValue::from_str("Bearer example-token")?;
authorization.set_sensitive(true);
let mut websocket = WebSocketOptions::default();
websocket.headers.insert(header::AUTHORIZATION, authorization.clone());
let mut subscription = SubscriptionOptions::default();
subscription.headers.insert(header::AUTHORIZATION, authorization);
# Ok(())
# }
```

Configure an explicit proxy on the `ProductOSRequester` supplied to
`connect_websocket`, or on the `HttpClient` used for `subscribe_sse`.
Both use the selected Product OS TLS profile for secure connections. See the
TLS and proxy sections above for profile selection and proxy credential risks.
System proxy discovery is available to the HTTP client through `system_proxy`.
Use `SseStream::with_byte_limit` when a finite response
also needs a total byte limit.

## Features

| Feature | Purpose |
| --- | --- |
| `uri`, `method`, `response`, `request` | Alloc-only types and generic request/response structures |
| `method_std`, `response_std`, `request_std`, `std_base` | Standard-library HTTP types |
| `std_hyper` | Tokio, Hyper and Rustls transport |
| `std_hyper_full` | Hyper with cookies and compression |
| `http_client` | Managed builder, WebPKI roots, JSON, forms and streaming |
| `sse` | Incremental server-sent events and opt-in GET subscriptions |
| `websocket` | Optional WS/WSS client using the shared TLS and proxy policies |
| `blocking_client` | Synchronous adapter using a shared Tokio runtime |
| `system_proxy` | Opt-in system proxy resolution for the managed builder |
| `hyper_cookies`, `hyper_compression` | Optional cookie storage and decoding |
| `json`, `form` | Serialization helpers for standard request types |
| `stream`, `stream_hyper` | Streaming body support and Hyper streaming methods |
| `webpki_roots`, `url` | Bundled roots and URL support |
| `classical_tls`, `mailbox_public_acme_tls` | Additional explicitly selected TLS profiles |
| `distributed-tracing` | OpenTelemetry integration |

The alloc-only features do not provide a network transport. Enable
`request_std` for the standard body helpers.

## Migrating from reqwest

Replace reqwest clients with `HttpClient` or the `blocking_client::Client`
adapter. Configure TLS, timeouts, roots and proxies explicitly. Use
`ProductOSRequestClient` for the lower-level Hyper client.

The `std`, `std_reqwest` and `stream_reqwest` features, the
`ProductOSReqwestClient` type and reqwest-specific constructors have been
removed. Use `std_hyper`, `stream_hyper` or `http_client` as appropriate.
Review TLS policy, proxy handling and timeout defaults during migration.
The managed client does not promise identical behavior for every reqwest API.

## Verification

From the crate directory, run

```sh
./scripts/verify-features.sh
./scripts/verify-features.sh --tests
```

The second command runs release tests using local loopback HTTP, TLS and
proxy fixtures. The feature matrix and platform limitations are recorded in
the [Section 18 checklist](../../private/plans/product-os-request-reqwest-removal/18-feature-and-build-verification.md).

## License

Apache-2.0.
