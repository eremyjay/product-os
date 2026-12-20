# Local behavioral fixtures

`scripted::Fixture` binds an ephemeral loopback port. Use `Fixture::http` for
plain HTTP or `Fixture::tls` for a TLS 1.3 server with a generated localhost
certificate. Pass `certificate()` to a client configured with the
`PublicCa` profile and a custom trust root. No public service is required.

Each route maps a path to a `Reply`. Replies support repeated headers, status
codes, redirects, cookies, delayed headers and chunks, compressed bytes,
premature EOF and a connection closed before headers. The fixture records
methods, request targets, repeated headers and decoded request bodies.
Dropping it aborts the listener and active connections. Each response closes
its connection. The separate `transport_pool` tests cover keep-alive and reuse.

Run the suite with loopback socket access:

```sh
cargo test --release --all-features -- --include-ignored
```

The proxy tests route synthetic hostnames through local proxy fixtures.
Tests that use `localhost` or pinned synthetic names do not require public DNS.
The two ignored unit tests also use loopback listeners.

## Behavioral contract

The reqwest backend and its differential harness were retired in section 15.
Earlier releases compared both backends. The remaining tests assert the
managed client's behavior directly and keep the wire-level fixtures reusable.

- TLS defaults to strict quantum authentication. The public-CA profile
  requires hybrid key exchange and allows conventional certificate signatures.
  Classical TLS requires an explicit feature and profile selection.
- HTTP is permitted by the high-level client unless `https_only(true)` is
  selected. Redirects are checked at each hop and credentials are stripped
  on origin changes.
- System proxy use is opt-in. These clients return redirects for explicit
  handling so the caller can re-evaluate proxy rules for each destination.
- The high-level client defaults to a 60-second total deadline and a
  10-second connection deadline. Streaming bodies share the request deadline.
- Text decoding expects UTF-8. Compression and cookie storage require their
  corresponding features. Buffered and streaming bodies surface read errors.
