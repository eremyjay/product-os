# Minimal Process Extension

Demonstrates a `process` handler. The base server spawns `handler.py`, sends one JSON request line on stdin, and reads one `ToolCallResult` JSON line from stdout.

Covered by `tests/runtime_extensions.rs` and the `product-os-mcp-base` stdio fixture test.
