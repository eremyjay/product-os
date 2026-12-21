# Backend contract consumer

This standalone Cargo workspace uses the public router and server APIs.
Select exactly one of `flow` or `axum`. Both backends use the same application.

The contract includes routing, extractors, middleware, streamed bodies,
WebSocket upgrades and listener lifecycle behavior. See
[Contract differences](CONTRACT-DIFFERENCES.md) for comparison rules.
