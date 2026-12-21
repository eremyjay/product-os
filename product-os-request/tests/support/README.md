# HTTP fixtures

`scripted::Fixture` provides HTTP and TLS listeners on an ephemeral loopback
port. Use `Fixture::http` for HTTP or `Fixture::tls` for TLS 1.3. Pass
`certificate()` to a client using the `PublicCa` profile and a custom trust
root.

Routes map paths to `Reply` values. Replies support repeated headers,
redirects, cookies, delays, compressed bytes and early connection closure.
The fixture records request methods, targets, headers and bodies. Dropping it
stops the listener and active connections.
