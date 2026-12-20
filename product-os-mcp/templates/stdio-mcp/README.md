# Stdio MCP client templates

These templates are deliberately implementation-neutral. Replace
`{{SERVER_NAME}}` and `{{COMMAND}}` when adding a Product OS stdio MCP server.
Agent crates may copy their binary and configuration into a client-owned folder
before applying the appropriate template.

- `cursor-mcp.json.template`: entry for `~/.cursor/mcp.json`
- `claude-mcp.json.template`: entry for the `mcpServers` object in `~/.claude.json`
- `codex-config.toml.template`: section for `~/.codex/config.toml`
