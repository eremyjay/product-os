# Backend contract consumer

This standalone Cargo workspace uses the public Product OS router and server APIs. Select exactly one of `flow` or `axum`. Both selections compile the same application and tests.

Run from the repository root with `bash product-os-server/scripts/qualify-contract.sh` when the current directory is the public repository. The script also checks the expected failures for conflicting and missing backend features.

The fixture covers state, custom extractors, methods, fallback, response conversion, middleware, a Tower service that checks readiness, streamed responses, SSE, WebSocket handler compilation, message-size rejection, close-frame conversion, CSRF, listener startup, bind errors, request trailers, slow uploads, cancellation and graceful draining. The protocol qualification script exercises WebSocket handshakes and other transports over real connections.

The shared facade tests exercise portable handlers, route collections, custom extractors, response conversion, body frames and trailers, JSON rejections, Tower services and middleware readiness, and TCP WebSocket subprotocol negotiation and close handling. The WebSocket contract tests exercise message-size rejection and close-frame conversion without a listener. The server HTTP/3 suite also exercises the portable WebSocket adapter.

See [CONTRACT-DIFFERENCES.md](CONTRACT-DIFFERENCES.md) for comparison rules. Tests requiring local listeners need permission to bind loopback sockets.
