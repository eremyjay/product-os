# MCP Apps contract fixtures

These minimal fixtures cover the stable MCP Apps contract (SEP-1865, 2026-01-26):
tool-to-resource linkage and visibility, HTML resource metadata, tool results, and the
standard view/host JSON-RPC messages used by the reference app. They follow the stable
specification's JSON shapes. The build validates UI metadata and bridge-message fixtures with the
published `@modelcontextprotocol/ext-apps` SDK schemas; `tests/mcp_apps.rs` also round-trips core
tool, resource, and result fixtures through Product OS protocol types. These are not snapshots of
any host application's private wire format.

The MCP core envelope and tool/resource schemas remain defined by the pinned core protocol
schema. UI-only bridge methods are host/view messages and are therefore asserted as JSON-RPC
fixtures rather than being routed through the MCP server's core request dispatcher.
