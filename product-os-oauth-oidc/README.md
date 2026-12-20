# Product OS: OAuth/OIDC

[![Crates.io](https://img.shields.io/crates/v/product-os-oauth-oidc)](https://crates.io/crates/product-os-oauth-oidc)
[![Documentation](https://docs.rs/product-os-oauth-oidc/badge.svg)](https://docs.rs/product-os-oauth-oidc)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-oauth-oidc)

OAuth 2.0 and OpenID Connect server with authorization code, PKCE, device code, and client credentials flows.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `server` | no | OAuth 2.0 / OIDC authorization server (Product OS router integration) |
| `cimd` | no | CIMD client discovery for public clients, including safe metadata fetching and OAuth server metadata support |
| `dcr` | no | Policy-constrained OAuth Dynamic Client Registration for public-client compatibility |
| `all` | no | Convenience feature that enables `server` |

## Installation

```toml
[dependencies]
product-os-oauth-oidc = { version = "0.0.31", features = ["server"] }
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-oauth-oidc](https://docs.rs/product-os-oauth-oidc).

## Client ID Metadata Documents

Enable the `cimd` feature on the authorization server to let public clients use
their HTTPS Client Identifier URL as `client_id`:

```toml
product-os-oauth-oidc = { version = "0.0.31", features = ["server", "cimd"] }
```

Configure `ProductOSOIDCServer::with_cimd_support(CimdPolicy { .. })` with the
existing consent application, the scopes that public CIMD clients may request,
the exact OAuth resources it may issue tokens for, the resource identifiers
that must not be accepted as client IDs, and bounded transaction/access
lifetimes. Public CIMD refresh remains disabled even when the legacy
`refresh_lifetime_minutes` policy field is non-zero. The default resolver
accepts only safe HTTPS destinations, rejects
redirects, limits concurrent fetches, enforces a six-second fetch deadline,
reads at most 5 KiB, validates the metadata `client_id` using exact string
comparison, and caches only valid documents. It can serve a recently validated
document during a temporary fetch failure. Deployments with their own outbound
network policy can inject a `CimdResolver` through `with_cimd_resolver`.

CIMD clients must use authorization code with PKCE `S256`. Public CIMD clients
do not receive or redeem refresh tokens until the issuer supports rotation and
replay detection; their metadata must not request the `refresh_token` grant,
and the server removes `offline_access` from allowed CIMD scopes.
The crate advertises `client_id_metadata_document_supported` when support is
enabled and continues to use the existing registration path for explicitly
registered clients. This feature implements the active OAuth working-group
Internet-Draft; it is not a published RFC, so deployments should review updates
to the draft before release.

## Dynamic Client Registration compatibility

Enable the optional `dcr` feature only when a supported MCP client cannot use
CIMD. Configure `ProductOSOIDCServer::with_dcr_support(DcrPolicy { .. })` with
an absolute registration endpoint, an exact HTTPS redirect-URI allowlist, an
allowed scope set, and bounded transaction/access token lifetimes. The legacy
`refresh_lifetime_minutes` policy field is reserved until public refresh
rotation is supported. The library issues an opaque
public client ID, stores the registration through the existing client
registrar, and returns no client secret. Clients must use authorization code
with PKCE `S256` and `token_endpoint_auth_method: "none"`. Public DCR clients
cannot request refresh tokens or the `offline_access` scope until rotation and
replay detection are implemented. Apply rate limits at the HTTP host. `register_oidc_routes` mounts
`POST /register` under its base path when DCR is configured. Keep CIMD as the
preferred registration method.


## Features

- **OAuth 2.0 Server**: Full OAuth 2.0 authorization server implementation
- **OpenID Connect**: OIDC provider with ID token support
- **Multiple Grant Types**: Authorization code, PKCE, device code, client credentials
- **Product OS Integration**: Integrates with Product OS Server and Store
- **Secure by Default**: Built on oxide-auth for standards compliance


## Quick Start

### OAuth 2.0 Server

```rust
use product_os_oauth_oidc::*;

#[tokio::main]
async fn main() {
    // OAuth server integrates with Product OS Server
    // Provides /authorize, /token, /revoke, /introspect, and JWKS endpoints
}
```

External OIDC client verification has been sunset because the upstream client
library accepts classical RSA, P-256/P-384, and Ed25519 signatures. The
authorization server continues to issue ML-DSA-signed tokens through
`product-os-security`.

## Supported Grant Types

### Authorization Code Flow

Standard OAuth 2.0 authorization code flow with optional PKCE support:

1. Client redirects user to `/authorize`
2. User authenticates and grants consent
3. Server redirects back with authorization code
4. Client exchanges code for tokens at `/token`

### PKCE (Proof Key for Code Exchange)

Enhanced security for public clients:

- `code_verifier` generated by client
- `code_challenge` sent with authorization request
- Prevents authorization code interception attacks

### Device Code Flow

For devices with limited input capabilities:

1. Device requests device code from `/device/code`
2. User visits verification URL on another device
3. User enters user code and authenticates
4. Device polls `/token` until user completes flow

### Client Credentials

Machine-to-machine authentication:

```rust
// POST /token
// grant_type=client_credentials
// client_id=...
// client_secret=...
// scope=...
```

## Integration with Product OS

The OAuth OIDC server integrates with:

- **Product OS Router**: HTTP endpoint handling via Axum
- **Product OS Store**: Token and client persistence
- **Product OS Security**: Cryptographic operations
- **Product OS Configuration**: Configuration management
- **Product OS Capabilities**: Service registration

## OpenID Connect Endpoints

| Endpoint | Description |
|----------|-------------|
| `/.well-known/openid-configuration` | OAuth authorization-server metadata |
| `/authorize` | Authorization endpoint |
| `/token` | Token endpoint |
| `/introspect` | RFC 7662 access-token introspection for confidential resource-server clients (`client_secret_basic` or `client_secret_post`) |
| `/revoke` | Token revocation |
| `/jwks` | RFC 9964 AKP JWK with ML-DSA-65 public key |

Access and ID tokens are signed with a stable, issuer-held ML-DSA-65 key configured through `token_signing_key_id` and `token_signing_private_key`. The private key is base64-encoded PKCS#8 material and must come from a secret manager or owner-only file. Configure `jwks_uri` to the mounted `/jwks` route. Keys use the RFC 9964 AKP representation (`kty: AKP`, `alg: ML-DSA-65`, `pub`); verifiers must support that algorithm. Resource servers can also use the authenticated RFC 7662 endpoint or the in-process `authenticate_access_token` API.

Confidential clients may receive refresh tokens when configured and must authenticate at the token endpoint when redeeming them. Refresh tokens are rotated on every use; the previous token stops working after the conditional database update succeeds. Public clients do not receive refresh tokens.

For a protected MCP resource, configure the issuer with
`ProductOSOIDCServer::with_mcp_oauth_profile` and the exact HTTPS resource URI(s) it may authorize. This opt-in profile
requires authorization-code requests with PKCE `S256`, requires the same RFC 8707 `resource` value at token exchange
and confidential-client refresh, and only accepts allowlisted resources. Missing, malformed, or unallowlisted resource indicators return the OAuth `invalid_target` error. Public clients do not receive refresh tokens or the `offline_access` scope until rotation and replay detection are supported. The profile requires absolute `issuer`, `authorization_endpoint`,
and `token_endpoint` URLs in the discovery configuration. Resource identifiers must use HTTPS, except for loopback
HTTP during local development. Set `introspection_endpoint` there when using a separately
deployed resource server; the route is mounted by `register_oidc_routes` and supports Basic and form client
authentication. In-process Product OS deployments can use `ProductOSOIDCAuthorizer` without exposing a public JWKS.

## Testing

```bash
# Run all tests
cargo test --release --all-features

# Run server tests
cargo test --release --features "server"

# Generate documentation
cargo doc --release --all-features --open
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).


### Optional public-CA CIMD transport

The 0.0.28 `CimdTlsSecurityMode` and `with_tls_security` API is not
exported by this release. Configure `with_public_ca_client_ids` with the
`cimd_public_ca` feature to select the compatibility transport for exact,
trusted client IDs. The default resolver remains quantum only.

The `cimd_public_ca` feature permits explicitly configured CIMD client IDs
whose metadata endpoints require public CA certificates. Construct the resolver
with `CimdResolver::with_public_ca_client_ids` using exact canonical HTTPS IDs
from trusted application configuration. Other IDs retain the default quantum-only
transport. The WPP integration uses the `CIMD_PUBLIC_CA_CLIENT_IDS` setting.

The compatibility client retains X25519MLKEM768 key exchange, TLS 1.3,
public-root certificate and hostname verification, public DNS validation and
address pinning. Redirects and proxies remain disabled. Its handshake signature
schemes are limited to ML-DSA-65, ECDSA P-256/P-384 and RSA-PSS with SHA-2.
This client is isolated from the process-wide TLS provider. No failed connection
automatically selects compatibility mode.

### CIMD resolution diagnostics

The resolver's injected Log Trace hook distinguishes newly validated metadata,
unexpired cache hits, and stale-cache fallback after temporary fetch failure.
Successful metadata resolution does not authorize a client or issue a token.
Stale fallback and poisoned cache access emit `cimd.degraded` at Warn. Identifier,
destination and document rejections use `cimd.failed` at Warn; fetch/admission
unavailability uses `cimd.unavailable` at Error. Existing caller Results, fetch
limits, destination protections, cache policy and stale-cache behavior are
unchanged.

Each resolution event requires reason, reviewed explanation, stage, outcome,
elapsed time, observed cache state and cache-write state. Fetched document byte
count, bounded cache lifetime and temporary fallback cause are included when
known. An event ending during admission or fetching also includes that wait's
configured `timeout_ms`. Stages distinguish identifier validation, cache lookup,
fetch admission, fetch, size/JSON/shape/schema validation, client-ID matching,
policy validation and cache write. No client IDs, URLs, hostnames, scopes, secrets,
document contents or raw error text are emitted.

Polled resolutions dropped before returning emit `cimd.interrupted` at Info;
unwinding emits `cimd.panicked` at Error. They report an unconfirmed outcome and
the last stage. Unpolled futures remain silent; process abort/termination cannot
be observed. Normal return disarms the guard before consumer emission. The
standard runtime panic hook is unchanged.

Consumers should adopt all CIMD descriptors and fields via
`product_os_oauth_cimd_default_policy` (also included in the shared Server policy).
Consumers of only the previous `cimd.resolved`/`cimd.failed` codes must add the new
fallback, unavailable and interrupted outcomes. Some fetcher and metadata-policy
errors still retain only broad typed categories; stage guidance does not invent
a lower-level cause. Other OAuth endpoint/access-token event enrichment and
production hook/serializer verification remain separate adoption work.


### Authority access-token diagnostics

The server's hook-aware access-token validation records the actual branch:
`token_missing`, `token_expired`, `client_unregistered`, `token_lookup_failed`,
`client_lookup_failed`, or `token_active`. The public authentication error enum
and validation rules are unchanged. Missing records cannot distinguish unknown,
revoked or already removed tokens; logs do not guess a revocation cause. Acceptance
only establishes an unexpired stored grant and an existing client registration;
callers must still enforce audience, resource and scope requirements.

Events require stage, reason, reviewed explanation, outcome and elapsed time.
Storage failures retain safe cause reason/explanation from Store, including row
conversion failures. Token material, digests, client/subject identifiers, scope,
audience, expiry values and raw storage errors are excluded. Supplied request
and trace context is preserved. Success remains Debug, rejection Warn and storage
failure Error. Polled validation dropped before returning is Info with an
unconfirmed outcome; unwinding is Error. Abort/termination is outside Drop
observation and the standard panic hook is unchanged.

The shared Server policy delegates to `product_os_oauth_token_default_policy`.
Consumers filtering the old aggregate rejection reasons must adopt the specific
branch reasons and the new interruption/panic codes. Direct registrar calls keep
their existing return API and do not install or own an event hook. Endpoint-wide
protocol logging, issuance/refresh/revocation scenario detail and deployed
consumer verification remain separate work.

### HTTP endpoint diagnostics

Endpoint events require operation, HTTP status, reason, reviewed explanation,
stage and outcome. Recognized OAuth error codes are retained as finite reasons;
opaque errors remain explicitly opaque. Success is Debug and means a response
was constructed, not delivered. Rejection is Warn, including denial redirects
and inactive introspection responses. HTTP 5xx responses are Error even when
returned through a protocol-error or prepared-response path.

If security auditing fails, the response remains HTTP 503 with `no-store` and
the event reports `audit_record_failed` at `security_audit`, with the original
status and safe reason. Earlier endpoint effects may already exist; audit failure
does not establish rollback or make retry safe. Prepared HTTP 4xx/5xx responses
are classified as denied/error in audit records instead of allowed. Consumers
filtering aggregate protocol reasons or relying on the old severity/outcome
classification must migrate. The shared Server policy delegates endpoint fields
to `product_os_oauth_endpoint_default_policy`.

Explanations include operation-specific limits and investigation hints without
copying credentials, request bodies, redirect URIs or arbitrary error strings.
Endpoint extraction failures, pending audit cancellation, durations, optional
source/stacks and deeper issuance/refresh/revocation causes still need coverage.
