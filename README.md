# 🦀 Product OS

**A modular Rust toolkit for building services, applications, and infrastructure.**

Product OS is a collection of independently usable Rust crates for HTTP services, data storage, authentication, observability, machine learning, and more. Start with one crate or combine several to build a larger application.

[Crates.io](https://crates.io/keywords/product-os) · [API documentation](https://docs.rs/releases/search?query=product-os) · [Repository license](LICENSE)

---

## 🧭 What can I build?

| If you want to… | Start with |
| --- | --- |
| Serve HTTP APIs and real-time endpoints | [Server](product-os-server/) and [Flow](product-os-flow/) |
| Call external HTTP APIs | [Request](product-os-request/) |
| Store application data | [Store](product-os-store/) and [Store Macros](product-os-store-macros/) |
| Add identity and sign-in | [Authentication](product-os-authentication/) and [OAuth/OIDC](product-os-oauth-oidc/) |
| Expose tools to AI clients | [MCP](product-os-mcp/) and [JSON-RPC](product-os-jsonrpc/) |
| Run models or build ML workflows | [Models](product-os-models/) and [Compute](product-os-compute/) |
| Automate browser tasks | [Browser](product-os-browser/) and [Crawler](product-os-crawler/) |
| Manage local version control for agents | [Patchwork](product-os-patchwork/) (experimental) |
| Route Git requests to Git or Patchwork | [VCS Client](product-os-vcs-client/) |
| Run persistent background jobs | [Jobs](product-os-jobs/) and [Daemon](product-os-daemon/) |
| Observe application behavior | [Log Trace](product-os-log-trace/) and [Monitoring](product-os-monitoring/) |

## 🚀 Getting started

### 📦 Use a published crate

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

### 📂 Use the source in this repository

To try the local source, create an application alongside the crate directories in the repository root and use a path dependency.

```toml
[dependencies]
product-os-urlencoding = { path = "../product-os-urlencoding" }
```

Each crate has its own `Cargo.toml`. Some manifests include local `[patch.crates-io]` entries for development. Cargo only applies patches from the root of the application or workspace, so a downstream application may need to add its own patches for local sibling crates. Match dependency requirements to the versions in their manifests.

### 🌐 Build an HTTP service

For a fuller example, see [Server's basic HTTP example](product-os-server/examples/basic_http.rs). To run it from the repository root:

```bash
cargo run --release --manifest-path product-os-server/Cargo.toml --example basic_http
```

The example listens on port 3000. In another terminal, try these requests.

```bash
curl http://localhost:3000/
curl http://localhost:3000/hello
curl -X POST -d 'Hello' http://localhost:3000/echo
```

### Flow or Axum

Use [Flow](product-os-flow/README.md) directly for native routing and standalone listeners. Use [Router](product-os-router/README.md) for native Axum exports. Applications that need to support either backend can use [Routing](product-os-routing/README.md) and its `shared` API with [Server](product-os-server/README.md).

The [separation guide](FLOW-SEPARATION.md) describes the breaking migration, dependency boundaries, and qualification steps.

## ⚙️ Choosing features

Many crates use Cargo features to enable optional integrations and limit dependencies. Check the individual crate's README and `[features]` section for its defaults, platform requirements, and supported combinations.

For example, enable JSON file configuration when using the local source from a sibling application:

```toml
[dependencies]
product-os-configuration = { path = "../product-os-configuration", features = ["config_file"] }
```

To inspect available features in the local source:

```bash
cargo metadata --no-deps --format-version 1 --manifest-path product-os-configuration/Cargo.toml
```

Some crates support `no_std` with default features disabled. Others require a standard library, native libraries, GPU tooling, or a specific operating system. Server and Routing offer alternative framework selections. Flow is the default. For Axum, disable default features and enable `framework_axum` consistently across your dependencies. See the [backend guide](product-os-routing/BACKENDS.md). Avoid enabling every feature indiscriminately.

## 📚 Crate catalog

Each link opens the crate directory, where you can find its README, manifest, source, and available examples or tests.

### 🌐 HTTP, APIs, and services

| Crate | Purpose |
| --- | --- |
| [`product-os-capabilities`](product-os-capabilities/) | Modular server features and services. |
| [`product-os-connector`](product-os-connector/) | Configuration-driven API connectors and data workflows. |
| [`product-os-http`](product-os-http/) | HTTP types adapted for standard and `no_std` environments. |
| [`product-os-http-body`](product-os-http-body/) | HTTP body types and utilities for standard and `no_std` environments. |
| [`product-os-jsonrpc`](product-os-jsonrpc/) | JSON-RPC 2.0 dispatch and stdio framing. |
| [`product-os-mcp`](product-os-mcp/) | Model Context Protocol client and server composition, tools, resources, and prompts. |
| [`product-os-openapi`](product-os-openapi/) | OpenAPI specification types with optional serialization support. |
| [`product-os-request`](product-os-request/) | Async HTTP client with reusable request configuration and selectable backends. |
| [`product-os-flow`](product-os-flow/) | Native Flow routing, extractors, middleware, and standalone HTTP, HTTPS, and WebSocket serving. |
| [`product-os-router`](product-os-router/) | Axum routing exports for native Axum applications. |
| [`product-os-routing`](product-os-routing/) | Portable handlers and route registration with a choice of Flow or Axum. |
| [`product-os-server-core`](product-os-server-core/) | Shared listener lifecycle, TLS configuration, and transport observation. |
| [`product-os-server`](product-os-server/) | Configurable HTTP server with optional TLS, middleware, and service integrations. |
| [`product-os-service-handler`](product-os-service-handler/) | FeathersJS-compatible HTTP service handlers and query conversion. |

### 🗄️ Data, content, and messaging

| Crate | Purpose |
| --- | --- |
| [`product-os-content`](product-os-content/) | Content management and serving integrations. |
| [`product-os-content-setup`](product-os-content-setup/) | Build a content database from files on disk. |
| [`product-os-messaging`](product-os-messaging/) | Provider-independent outbound email and WhatsApp messaging. |
| [`product-os-store`](product-os-store/) | Interfaces and optional backends for key-value, queue, relational, vector, and keyword storage. |
| [`product-os-store-macros`](product-os-store-macros/) | Macros for defining SQL queries in Rust with Store. |
| [`product-os-web-analytics`](product-os-web-analytics/) | Analytics event validation and provider-neutral delivery adapters. |

### 🔐 Identity and security

| Crate | Purpose |
| --- | --- |
| [`product-os-authentication`](product-os-authentication/) | User authentication, identity management, and associated APIs. |
| [`product-os-oauth-oidc`](product-os-oauth-oidc/) | OAuth 2.0 and OpenID Connect flows and integrations. |
| [`product-os-random`](product-os-random/) | Random value, text, and key generation utilities. |
| [`product-os-security`](product-os-security/) | Feature-gated cryptographic helpers for hashing, encryption, tokens, and signatures. |

### ⚙️ Runtime, configuration, and observability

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
| [`product-os-log-trace-tracing`](product-os-log-trace-tracing/) | Adapter for routing Log Trace events through Rust's `tracing` ecosystem. |
| [`product-os-monitoring`](product-os-monitoring/) | System and process monitoring utilities. |
| [`product-os-utilities`](product-os-utilities/) | Helpers for files, text, JSON, YAML, networking, and data handling. |

### 🤖 Models, compute, and automation

| Crate | Purpose |
| --- | --- |
| [`product-os-browser`](product-os-browser/) | Browser control and instruction-based automation. |
| [`product-os-compute`](product-os-compute/) | Unified compute API for CPU, CUDA, and Metal backends. |
| [`product-os-crawler`](product-os-crawler/) | Browser-based URL crawling and content extraction. |
| [`product-os-model-sandbox`](product-os-model-sandbox/) | Sandboxed model and tool execution CLI with an optional gateway. |
| [`product-os-models`](product-os-models/) | Local and API-based model inference, classical ML, and deep learning modules. |
| [`product-os-models-ffi`](product-os-models-ffi/) | Foreign-function interface for using model capabilities on mobile platforms. |
| [`product-os-voice`](product-os-voice/) | Text-to-speech and voice generation with pluggable backends. |

### 🔌 Networking, infrastructure, and formats

| Crate | Purpose |
| --- | --- |
| [`product-os-escp-parser`](product-os-escp-parser/) | ESC/P, ESC/P2, ESC/POS, and 9-pin printer protocol parsing. |
| [`product-os-net`](product-os-net/) | Network types for standard and `no_std` environments. |
| [`product-os-png-encoder`](product-os-png-encoder-decoder/) | PNG encoding and decoding with `no_std` support. |
| [`product-os-print-server`](product-os-print-server/) | IPP printing server with optional mDNS discovery. |
| [`product-os-proxy`](product-os-proxy/) | HTTP proxy server with optional VPN integration. |
| [`product-os-relay`](product-os-relay/) | Relay contracts and gateway with integrated TURN/STUN support. |
| [`product-os-relay-client`](product-os-relay-client/) | Native relay client and transport. |
| [`product-os-urlencoding`](product-os-urlencoding/) | RFC 3986 percent-encoding and decoding. |
| [`product-os-usb-mitm`](product-os-usb-mitm/) | Experimental Linux USB gadget testing for printing and data transfer. |
| [`product-os-vm`](product-os-vm/) | Isolated Linux workloads with Product OS Relay integration. |
| [`product-os-vpn`](product-os-vpn/) | VPN connectivity automation and traffic tunneling integration. |

### 🌿 Version control

| Crate | Purpose |
| --- | --- |
| [`product-os-patchwork`](product-os-patchwork/) | Experimental native version control for agent workflows. |
| [`product-os-patchwork-mcp`](product-os-patchwork-mcp/) | MCP server for the Patchwork API and VCS coordination. |
| [`product-os-vcs-client`](product-os-vcs-client/) | Client for routing supported Git and Patchwork operations. |

## 🛠️ Developing in this repository

Run commands from the repository root and select the crate you want to work on. There is no single root Cargo workspace for all crates.

```bash
# Build and test one crate
cargo build --release --manifest-path product-os-urlencoding/Cargo.toml
cargo test --release --manifest-path product-os-urlencoding/Cargo.toml

# Check formatting, lint, and generate local API docs
cargo fmt --manifest-path product-os-urlencoding/Cargo.toml -- --check
cargo clippy --release --manifest-path product-os-urlencoding/Cargo.toml
cargo doc --release --no-deps --open --manifest-path product-os-urlencoding/Cargo.toml
```

Rust version requirements vary by crate and feature. Check `rust-version` in the relevant manifest and the crate README for additional prerequisites. Some integration tests need external services or platform-specific dependencies.

## 📖 Documentation and releases

- **Versions** — Each crate declares its checkout version in `Cargo.toml`. Installation examples target this checkout and may require a release first.
- **Local source** — Use each crate's README, examples, and manifest for the revision in this checkout.
- **Published packages** — Browse [crates.io](https://crates.io/keywords/product-os) for released versions and [docs.rs](https://docs.rs/releases/search?query=product-os) for their generated API documentation.
- **Versioning** — A crate name with a publication history may have newer, unreleased source in this checkout. Verify the available registry version before using it in a dependency declaration or publishing a package.

## 📄 License

See the repository [LICENSE](LICENSE). Individual crates and bundled
third-party code may have different terms. Check each crate's manifest and
license files for details.
