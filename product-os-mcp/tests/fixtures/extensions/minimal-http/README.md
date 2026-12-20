# Minimal HTTP Extension

Demonstrates the `http` handler contract.

The regression test creates a manifest dynamically because the local HTTP server uses an ephemeral port. The handler receives the same request envelope as process handlers and returns a `ToolCallResult` JSON response.

Covered by `tests/runtime_extensions.rs::http_tool_round_trip`.
