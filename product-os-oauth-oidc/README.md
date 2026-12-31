# Product OS OAuth/OIDC

[![Crates.io](https://img.shields.io/crates/v/product-os-oauth-oidc)](https://crates.io/crates/product-os-oauth-oidc)
[![Documentation](https://docs.rs/product-os-oauth-oidc/badge.svg)](https://docs.rs/product-os-oauth-oidc)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-oauth-oidc)

OAuth 2.0 and OpenID Connect server with authorization code, PKCE, device code, and client credentials flows.

## Feature flags

| Feature | Default | Description |
|---------|---------|-------------|
| `server` | no | OAuth 2.0 / OIDC authorization server (Product OS router integration) |
| `framework_flow` | yes | Selects the Flow framework |
| `framework_axum` | no | Selects the Axum framework |
| `pathway-service` | yes | Flow service execution through Pathway |
| `tower-service` | no | Flow service execution through Tower |
| `cimd` | no | CIMD client discovery for public clients, including safe metadata fetching and OAuth server metadata support |
| `dcr` | no | Policy-constrained OAuth Dynamic Client Registration for public-client compatibility |
| `all` | no | Convenience feature that enables `server` |

The default feature selection uses Flow with Pathway service execution. To use
the Tower-backed Flow service, disable defaults and select
`server,framework_flow,tower-service`. Select `framework_axum` for Axum. The
framework choices are mutually exclusive.

## Installation

```toml
[dependencies]
product-os-oauth-oidc = { version = "0.0.44", features = ["server"] }
```

## Documentation

Full API documentation is available at [docs.rs/product-os-oauth-oidc](https://docs.rs/product-os-oauth-oidc).

## Client ID Metadata Documents

Enable the `cimd` feature on the authorization server to let public clients use
their HTTPS Client Identifier URL as `client_id`:

```toml
product-os-oauth-oidc = { version = "0.0.44", features = ["server", "cimd"] }
```
Configure `ProductOSOIDCServer::with_cimd_support(CimdPolicy { .. })` with the existing
consent application, the scopes that public CIMD clients may request, the exact OAuth
resources it may issue tokens for, the resource identifiers that must not be accepted as
client IDs, and bounded transaction/access lifetimes.

Set `refresh_lifetime_minutes` to a nonzero value to permit CIMD documents that
advertise the `refresh_token` grant to receive rotating refresh tokens. A zero value
rejects that grant. Clients without the grant receive no refresh-token lifetime.

The default resolver accepts only safe HTTPS destinations, rejects redirects, limits
concurrent fetches, enforces a six-second fetch deadline, reads at most 5 KiB, validates
the metadata `client_id` using exact string comparison, and caches only valid documents.

It can serve a recently validated document during a temporary fetch failure. Deployments
with their own outbound network policy can inject a `CimdResolver` through
`with_cimd_resolver`.

CIMD clients must use authorization code with PKCE `S256`. Their metadata may advertise
`refresh_token` only alongside `authorization_code`. Refresh-token issuance requires that
grant and a nonzero `refresh_lifetime_minutes` policy. `offline_access` is an opt-in scope
that is included only when explicitly requested and allowed by policy. When the
authorization request omits `scope`, the server selects the policy scopes without
`offline_access`. Refresh tokens are opaque, single-use credentials. Successful use
rotates the token, and replay detection revokes its token family.

The crate advertises `client_id_metadata_document_supported` when support is enabled and
continues to use the existing registration path for explicitly registered clients. This
feature implements the active OAuth working-group Internet-Draft. It is not a published
RFC, so deployments should review updates to the draft before release.

## Dynamic client registration compatibility

Enable the optional `dcr` feature only when a supported MCP client cannot use CIMD.
Configure `ProductOSOIDCServer::with_dcr_support(DcrPolicy { .. })` with an absolute
registration endpoint, an exact HTTPS redirect-URI allowlist, an allowed scope set, and
bounded transaction/access token lifetimes.

Set `refresh_lifetime_minutes` to a nonzero value to permit DCR clients that request the
`refresh_token` grant to receive rotating refresh tokens. A zero value rejects that grant;
clients that do not request it receive no refresh-token lifetime. Refresh tokens rotate
on each successful use, and replay detection revokes the token family. A DCR client may
request `offline_access` only when it also requests the `refresh_token` grant and the policy
allows that scope. The scope is never added to a client's registration by default. The
authorization server must obtain user consent before issuing offline access. The library
issues an opaque public client ID, stores the registration through the existing client
registrar, and returns no client secret. Clients must use authorization code with PKCE
`S256` and `token_endpoint_auth_method: "none"`.

Apply rate limits at the HTTP host.
`register_oidc_routes` mounts `POST /register` under its base path when DCR is configured.
Keep CIMD as the preferred registration method.

## Features

- Run an OAuth 2.0 authorization server and an OpenID Connect provider.
- Support authorization code with PKCE, device code and client credentials grants.
- Integrate with Product OS Server and Store.
- Issue OpenID Connect ID tokens.

## Quick start

### OAuth 2.0 Server

```rust
use product_os_oauth_oidc::*;

#[tokio::main]
async fn main() {
    // OAuth server integrates with Product OS Server
    // Provides /authorize, /token, /revoke, /introspect, and JWKS endpoints
}
```

External OIDC client verification is unavailable. The authorization server issues
ML-DSA-signed tokens through `product-os-security`.

## Supported grant types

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

## Product OS integration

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

Access and ID tokens are signed with a stable, issuer-held ML-DSA-65 key configured
through `token_signing_key_id` and `token_signing_private_key`. The private key is
base64-encoded PKCS#8 material and must come from a secret manager or owner-only file.
Configure `jwks_uri` to the mounted `/jwks` route.

Keys use the RFC 9964 AKP representation (`kty: AKP`, `alg: ML-DSA-65`, `pub`). Verifiers
must support that algorithm. Resource servers can also use the authenticated RFC 7662
endpoint or the in-process `authenticate_access_token` API.

Confidential clients may receive refresh tokens when configured and must authenticate at the token endpoint when redeeming them. Dynamic public clients may receive them when DCR refresh support is configured. Refresh tokens are rotated on every use. The previous token stops working after the conditional database update succeeds.

For a protected MCP resource, configure the issuer with
`ProductOSOIDCServer::with_mcp_oauth_profile` and the exact HTTPS resource URI(s) it may
authorize.

This opt-in profile requires authorization-code requests with PKCE `S256`, requires the
same RFC 8707 `resource` value at token exchange and confidential-client refresh, and only
accepts allowlisted resources. Missing, malformed, or unallowlisted resource indicators
return the OAuth `invalid_target` error.

Public clients with configured refresh-token support receive rotating refresh tokens, and
may request `offline_access` through DCR when the policy allows it. The profile requires absolute `issuer`,
`authorization_endpoint`, and `token_endpoint` URLs in the discovery configuration.
Resource identifiers must use HTTPS, except for loopback HTTP during local development.

Set `introspection_endpoint` there when using a separately deployed resource server. The
route is mounted by `register_oidc_routes` and supports Basic and form client
authentication. In-process Product OS deployments can use `ProductOSOIDCAuthorizer`
without exposing a public JWKS.

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

### Optional public-CA CIMD transport

The `cimd_public_ca` feature permits explicitly configured CIMD client IDs
whose metadata endpoints require public CA certificates. Construct the resolver
with `CimdResolver::with_public_ca_client_ids` using exact canonical HTTPS IDs
from trusted application configuration. Other IDs retain the default quantum-only
transport.
The compatibility client retains X25519MLKEM768 key exchange, TLS 1.3, public-root
certificate and hostname verification, public DNS validation and address pinning.
Redirects and proxies remain disabled. Its handshake signature schemes are limited to
ML-DSA-65, ECDSA P-256/P-384 and RSA-PSS with SHA-2.

This client is isolated from the process-wide TLS provider. No failed connection
automatically selects compatibility mode.

## CIMD resolution diagnostics

The resolver hook distinguishes validated metadata, cache hits and stale-cache
fallback. Events include the stage, reason, outcome, duration and cache state.
They exclude client IDs, URLs, scopes, secrets and document contents.

Resolution does not authorize a client or issue a token. A dropped resolution
reports an unconfirmed outcome. Use `product_os_oauth_cimd_default_policy` for
the complete descriptor set.

## Access-token and endpoint diagnostics

Token and endpoint events distinguish rejection, failure and interruption.
Endpoint events include the HTTP status and a safe reason. A successful event
means the response was constructed. It does not confirm delivery.

If security auditing fails, the endpoint returns HTTP 503 with `no-store`.
Earlier endpoint effects may already have occurred. Review the outcome before
retrying. The shared Server policy delegates endpoint events to
`product_os_oauth_endpoint_default_policy`.
