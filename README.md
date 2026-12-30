# Product OS

**A modular Rust toolkit for building services, applications, and infrastructure.**

Product OS is a collection of independently usable Rust crates for HTTP services, data storage, authentication, observability, machine learning, and infrastructure. Combine crates as needed for your application.

[Crates.io](https://crates.io/keywords/product-os) · [API documentation](https://docs.rs/releases/search?query=product-os) · [Repository license](LICENSE)

---

## What can I build?

| If you want to… | Start with |
| --- | --- |
| Serve HTTP APIs and real-time endpoints | [Server](product-os-server/), [Router](product-os-router/), and [Flow](product-os-flow/) |
| Call external HTTP APIs | [Request](product-os-request/) |
| Store application data | [Store](product-os-store/) and [Store Macros](product-os-store-macros/) |
| Add identity and sign-in | [Authentication](product-os-authentication/) and [OAuth/OIDC](product-os-oauth-oidc/) |
| Manage encryption keys and credentials | [Key Management](product-os-key-management/) and [Secret Store](product-os-secret-store/) |
| Grant temporary access to protected ports | [Port Knock](product-os-port-knock/) |
| Expose tools to AI clients | [MCP](product-os-mcp/) and [JSON-RPC](product-os-jsonrpc/) |
| Run models or build ML workflows | [Models](product-os-models/) and [Compute](product-os-compute/) |
| Automate browser tasks | [Browser](product-os-browser/) and [Crawler](product-os-crawler/) |
| Route Git requests by working directory | [VCS Client](product-os-vcs-client/) |
| Run persistent background jobs | [Jobs](product-os-jobs/) and [Daemon](product-os-daemon/) |
| Observe application behavior | [Log Trace](product-os-log-trace/) and [Monitoring](product-os-monitoring/) |

## Getting started

### Use a published crate

Install a [Rust toolchain](https://www.rust-lang.org/tools/install) with Cargo, then add the crate to your application.

```bash
cargo new my-app
cd my-app
cargo add product-os-urlencoding
```

Replace `src/main.rs` with the following.

```rust
use product_os_urlencoding::{decode, encode};

fn main() {
    let encoded = encode("Hello, Product OS!");
    println!("{encoded}");

    let decoded = decode(&encoded).expect("valid UTF-8");
    assert_eq!(decoded, "Hello, Product OS!");
}
```

```bash
cargo run --release
```

The output is `Hello%2C%20Product%20OS%21`. See the [URL Encoding README](product-os-urlencoding/README.md) for binary data, UTF-8, and `no_std` usage.

### HTTP services

[Server's HTTP example](product-os-server/examples/basic_http.rs) shows how to
register routes and serve requests. The [Server README](product-os-server/README.md)
covers configuration and optional integrations.

Use [Flow](product-os-flow/README.md) for native routing and standalone listeners.
Use [Router](product-os-router/README.md) for shared route registration and
[Pathway](product-os-pathway/README.md) for async service and middleware contracts. Server
defaults to `framework-flow` with `pathway-service`. To serve with Axum, disable
Server's default features and enable `framework-axum`, `core`, and
`executor_tokio`. See the
[Flow feature flags](product-os-flow/README.md#feature-flags) for optional route
indexing and capture storage.

## Choosing features

Many crates use Cargo features to enable optional integrations and limit dependencies. Check the individual crate's README and `[features]` section for its defaults, platform requirements, and supported combinations.

For example, enable JSON file configuration with the `config_file` feature:

```toml
[dependencies]
product-os-configuration = { version = "0.0.50", features = ["config_file"] }
```

Some crates support `no_std` with default features disabled. Others require a standard library, native libraries, GPU tooling, or a specific operating system. Server and Router offer alternative framework selections. Choose one framework as described in their READMEs. Avoid enabling every feature indiscriminately.

## Crate catalog

Each link opens a crate directory in this repository. Its README and manifest
describe how to use it.

### HTTP, APIs, and services

| Crate | Purpose |
| --- | --- |
| [`product-os-capabilities`](product-os-capabilities/) | Modular server features and services. |
| [`product-os-connector`](product-os-connector/) | Configuration-driven API connectors and data workflows. |
| [`product-os-flow`](product-os-flow/) | Native HTTP routing, extractors, and middleware. |
| [`product-os-http`](product-os-http/) | HTTP types adapted for standard and `no_std` environments. |
| [`product-os-http-body`](product-os-http-body/) | HTTP body types and utilities for standard and `no_std` environments. |
| [`product-os-jsonrpc`](product-os-jsonrpc/) | JSON-RPC 2.0 dispatch and stdio framing. |
| [`product-os-mcp`](product-os-mcp/) | Model Context Protocol client and server composition, tools, resources, and prompts. |
| [`product-os-openapi`](product-os-openapi/) | OpenAPI specification types with optional serialization support. |
| [`product-os-request`](product-os-request/) | Async HTTP client with reusable request configuration and selectable backends. |
| [`product-os-flow`](product-os-flow/) | Native HTTP routing and standalone listeners. |
| [`product-os-pathway`](product-os-pathway/) | Protocol-independent async services, middleware and request contexts. |
| [`product-os-router`](product-os-router/) | Routing helpers for HTTP, WebSockets, and server-sent events. |
| [`product-os-server`](product-os-server/) | Configurable HTTP server with optional TLS, middleware, and service integrations. |
| [`product-os-service-handler`](product-os-service-handler/) | FeathersJS-compatible HTTP service handlers and query conversion. |

### Data, content, and messaging

| Crate | Purpose |
| --- | --- |
| [`product-os-content`](product-os-content/) | Content management and serving integrations. |
| [`product-os-content-setup`](product-os-content-setup/) | Build a content database from files on disk. |
| [`product-os-messaging`](product-os-messaging/) | Provider-independent outbound email and WhatsApp messaging. |
| [`product-os-store`](product-os-store/) | Interfaces and optional backends for key-value, queue, relational, vector, and keyword storage. |
| [`product-os-store-macros`](product-os-store-macros/) | Macros for defining SQL queries in Rust with Store. |
| [`product-os-web-analytics`](product-os-web-analytics/) | Analytics event validation and provider-neutral delivery adapters. |

### Identity and security

| Crate | Purpose |
| --- | --- |
| [`product-os-authentication`](product-os-authentication/) | User authentication, identity management, and associated APIs. |
| [`product-os-key-management`](product-os-key-management/) | Workspace-only scoped envelope encryption with file-backed and pluggable key providers. |
| [`product-os-oauth-oidc`](product-os-oauth-oidc/) | OAuth 2.0 and OpenID Connect flows and integrations. |
| [`product-os-port-knock`](product-os-port-knock/) | Temporary, credential-based firewall access for TCP and UDP services. |
| [`product-os-random`](product-os-random/) | Random value, text, and key generation utilities. |
| [`product-os-security`](product-os-security/) | Feature-gated cryptographic helpers for hashing, encryption, tokens, and signatures. |
| [`product-os-secret-store`](product-os-secret-store/) | Workspace-only named secret storage, provider integration, and credential lifecycle management. |

### Runtime, configuration, and observability

| Crate | Purpose |
| --- | --- |
| [`product-os-async-executor`](product-os-async-executor/) | Common async executor, timer, and I/O abstractions. |
| [`product-os-code-fixer`](product-os-code-fixer/) | CLI for reporting Rust code-quality findings and suggesting fixes. |
| [`product-os-command-control`](product-os-command-control/) | Coordination across distributed Product OS servers. |
| [`product-os-configuration`](product-os-configuration/) | Shared configuration types and optional JSON file loading. |
| [`product-os-daemon`](product-os-daemon/) | Persistent job queue, daemon server, and client SDK. |
| [`product-os-io-uring`](product-os-io-uring/) | I/O runtime facade with Linux io_uring and portable Tokio backends. |
| [`product-os-jobs`](product-os-jobs/) | Scheduling, durable runs, and optional coordinated dispatch. |
| [`product-os-log-trace`](product-os-log-trace/) | Typed, structured event contracts with consumer-provided hooks. |
| [`product-os-monitoring`](product-os-monitoring/) | System and process monitoring utilities. |
| [`product-os-utilities`](product-os-utilities/) | Helpers for files, text, JSON, YAML, networking, and data handling. |

### Models, compute, and automation

| Crate | Purpose |
| --- | --- |
| [`product-os-browser`](product-os-browser/) | Browser control and instruction-based automation. |
| [`product-os-compute`](product-os-compute/) | Unified compute API for CPU, CUDA, and Metal backends. |
| [`product-os-crawler`](product-os-crawler/) | Browser-based URL crawling and content extraction. |
| [`product-os-model-sandbox`](product-os-model-sandbox/) | Sandboxed model and tool execution CLI with an optional gateway. |
| [`product-os-models`](product-os-models/) | Local and API-based model inference, classical ML, and deep learning modules. |
| [`product-os-models-ffi`](product-os-models-ffi/) | Foreign-function interface for using model capabilities on mobile platforms. |
| [`product-os-voice`](product-os-voice/) | Text-to-speech and voice generation with pluggable backends. |

### Networking, infrastructure, and formats

| Crate | Purpose |
| --- | --- |
| [`product-os-escp-parser`](product-os-escp-parser/) | ESC/P, ESC/P2, ESC/POS, and 9-pin printer protocol parsing. |
| [`product-os-net`](product-os-net/) | Network types for standard and `no_std` environments. |
| [`product-os-png-encoder`](product-os-png-encoder-decoder/) | PNG encoding and decoding with standard library support. |
| [`product-os-print-server`](product-os-print-server/) | IPP printing server with optional mDNS discovery. |
| [`product-os-proxy`](product-os-proxy/) | HTTP proxy server with optional VPN integration. |
| [`product-os-relay`](product-os-relay/) | Relay contracts and gateway with integrated TURN/STUN support. |
| [`product-os-relay-client`](product-os-relay-client/) | Native relay client and transport. |
| [`product-os-relay-transport`](product-os-relay-transport/) | Authenticated QUIC streams and datagrams for relay peers. |
| [`product-os-urlencoding`](product-os-urlencoding/) | RFC 3986 percent-encoding and decoding. |
| [`product-os-usb-mitm`](product-os-usb-mitm/) | Experimental Linux USB gadget for printing and data transfer. |
| [`product-os-vm`](product-os-vm/) | Isolated Linux workloads with Product OS Relay integration. |
| [`product-os-vpn`](product-os-vpn/) | VPN connectivity automation and traffic tunneling integration. |

### Version control

| Crate | Purpose |
| --- | --- |
| [`product-os-vcs-client`](product-os-vcs-client/) | Client for routing Git requests by working directory. |

## Requirements

Rust requirements vary by crate and feature. See the crate's `rust-version`
and `[features]` entries in `Cargo.toml` for its supported configuration.

## Local crate checks

The crates are separate Cargo packages, so use the shared runner to test or lint
all of them from the repository root:

```bash
./scripts/check-crates.sh test
./scripts/check-crates.sh clippy
```

Both commands use the optimized release profile and default Cargo features. Pass
crate directory names or Cargo package names to check only selected crates, for
example `./scripts/check-crates.sh test product-os-urlencoding`.

The runner also supports `geiger`, `miri`, `semgrep`, and `fuzz`:

```bash
./scripts/check-crates.sh geiger
./scripts/check-crates.sh miri product-os-urlencoding product-os-escp-parser
./scripts/check-crates.sh semgrep
./scripts/check-crates.sh semgrep product-os-urlencoding
./scripts/check-crates.sh fuzz
```

Install [cargo-geiger](https://github.com/geiger-rs/cargo-geiger) with
`cargo install --locked cargo-geiger`. Miri and cargo-fuzz need nightly Rust;
install them with `rustup toolchain install nightly`,
`rustup +nightly component add miri`, and `cargo install --locked cargo-fuzz`.
Install [Semgrep](https://semgrep.dev/docs/getting-started/) separately. Its
runner command loads `p/rust`, `p/security-audit`, and `p/secrets` from the
Semgrep Registry. The command exits nonzero when the scan reports findings.
The local CLI uses available community rules. Semgrep's Pro rules and
organization policies require Semgrep AppSec Platform; run `semgrep ci` with an
authenticated account to use those configured policies.

Fuzzing currently covers the ESC/P parser and URL encoding crate. Each target
runs for 60 seconds by default; set `FUZZ_TIME_SECONDS` to change that limit,
such as `FUZZ_TIME_SECONDS=300 ./scripts/check-crates.sh fuzz`.

## Documentation and releases

Find published versions on [crates.io](https://crates.io/keywords/product-os)
and API documentation on [docs.rs](https://docs.rs/releases/search?query=product-os).
Check the registry for the published version of each crate.

## License

See the repository [LICENSE](LICENSE). Individual crates and bundled
third-party code may have different terms. Check each crate's manifest and
license files for details.
