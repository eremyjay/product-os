# Minimal MCP Child Extension

Demonstrates `mcpChild` federation.

The regression test builds a temporary manifest that points at the `mcp-fixture-child` binary, imports its `echo` tool, and exposes it as `mcp__fixture-child__echo`.

Covered by `tests/runtime_extensions.rs::mcp_child_federation_round_trip`.
