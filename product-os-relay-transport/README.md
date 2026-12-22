# Product OS Relay Transport

`product-os-relay-transport` carries authenticated Product OS Relay
flows directly between a host ingress agent and a selected relay participant
over QUIC. The gateway remains the policy, authorization, selection, and
rendezvous authority; it is not a tunnel payload hop.

The embedding application supplies a QUIC endpoint with mutual TLS peer
authentication, a gateway-signed `DirectSessionGrant` verifier, the expected
scope/revocation validation, and its registered peer identity. The transport
then validates the grant at both ends before accepting a peer connection or
opening a TCP flow. The agent dials the gateway-approved relay endpoint; the
relay accepts it. Each TCP flow uses an
independent QUIC bidirectional stream;
UDP uses bounded QUIC DATAGRAM frames with an association ID and sequence.
Senders must issue contiguous per-association sequence values starting at zero;
receivers reject replayed or reordered values while tolerating gaps caused by
normal QUIC DATAGRAM loss.

The registered identity is not only a label. After the TLS handshake, this
crate hashes the live peer certificate's SubjectPublicKeyInfo with SHA-256 and
requires the lowercase-hex value to equal the identity fingerprint in the
gateway-signed grant. Configure both a trust anchor and the exact SPKI
fingerprint: accepting every certificate from a trusted CA is insufficient.

This crate does not:

- issue grants or choose relay participants;
- choose targets: the provided TCP relay service can dial only the authority
  already bound into a verified grant;
- install CAs or inspect TLS;
- expose OAuth/enrollment credentials to a workload; or
- choose or execute a gateway fallback. A caller that chooses the explicit
  direct-preferred policy must close the direct attempt and obtain a new,
  separately authorized legacy dispatch before using gateway-carried WSS.

For TCP, `bridge_agent_tcp` connects a local agent stream to one authorized
QUIC flow and `serve_relay_tcp` accepts flows and dials only the signed grant
authority from the relay. Both preserve half-close semantics and contain
target failures to the one flow. For UDP, `serve_relay_udp` owns the
tunnel-wide QUIC DATAGRAM receiver and routes bounded, signed-target
associations to relay sockets; `bridge_agent_udp_association` is the matching
single-association helper. A pooled agent must keep one DATAGRAM reader per
tunnel and multiplex its local associations through that owner.

## Agent dialer sequence

An Android foreground service, iOS Network Extension, container agent, or
other native agent receives a `DirectAssignment` and performs:

1. Resolve the supplied gateway-approved host and port; never use a SOCKS or
   WebView-supplied candidate.
2. Construct its QUIC endpoint with its agent certificate/key and trust the
   selected relay identity configured for the deployment.
3. Call `connect_peer` as `IngressAgent` using the cached gateway grant
   verifier, registered agent identity, exact scope, current revocation generation, and configured
   TLS server name.
4. Open grant-bound TCP or UDP flows according to the verified grant operation,
   retaining the tunnel for its grant lifetime.
5. Close and report failure on any certificate, grant, scope, or target-policy
   error. The relay never dials an agent and neither peer creates a WSS data
   fallback; the agent may request a fresh dispatch after an eligible pre-data failure.

## Browser pairing and connectivity

The browser-agent pairing API uses a separate signed pairing grant and supports
typed control streams and bounded TCP/UDP egress. The mobile relay initiates
that pair. Use `connect_browser_agent_pair` and `accept_browser_agent_pair`
with the corresponding role and validation context.

Native endpoints can use a configured TURN allocation through
`allocate_turn_quic_socket` when a direct UDP path is unavailable. The caller
supplies approved endpoints and TURN credentials and retains the allocation for
the connection lifetime. This crate does not provide a general ICE agent or
browser UDP sockets. Ordinary browser JavaScript and WebAssembly cannot open
raw UDP sockets. Browser capture, video decoding and adaptive bitrate are
implemented by the embedding applications.

## Integration

Requires Rust 1.88 or newer. Add `product-os-relay-transport = "0.1.1"` to your dependencies. The public
interfaces use Quinn, Rustls and types from `product-os-relay`. Configure
mutually authenticated TLS, a grant verifier and current scope and revocation
state before calling the connection functions. See the crate's API docs for
individual constructors and the authenticated loopback tests in `src/lib.rs`
for complete handshake and stream examples.

The transport policy can be inspected locally with

```bash
cargo run --release --example transport_config
```

## Testing

Run this crate’s checks from its package directory:

```bash
cargo test --release --package product-os-relay-transport
cargo check --release --package product-os-relay-transport
```


For a local QUIC throughput and control-latency measurement, run

```bash
PRODUCT_OS_BENCH_BROWSER_PAIR=1 cargo test --release --lib persistent_browser_pair_authenticates_and_carries_typed_control -- --nocapture
```

This measures unpaced, reliable loopback streams with concurrent control traffic.
It excludes browser capture, TURN and mobile network conditions.

## License

Licensed under GNU AGPL-3.0-only. See [LICENSE](LICENSE).
