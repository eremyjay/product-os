# Runtime Extensions

`product-os-mcp-base` is a reusable MCP host. It loads extension manifests at startup, registers their tools/resources/prompts into the normal `McpRegistry`, then serves MCP over stdio.

```bash
cargo run --bin product-os-mcp-base -- --config tests/fixtures/mcp-base.config.json
```

## Cursor Setup

Point Cursor at the built binary and pass a config file:

```json
{
  "mcpServers": {
    "product-os-base": {
      "command": "/absolute/path/to/product-os-mcp-base",
      "args": ["--config", "/absolute/path/to/mcp-base.config.json"]
    }
  }
}
```

## Base Config

The base config uses normal `ProductOSMcpConfig` fields plus an `extensions` block. Manifest paths are resolved relative to the config file.

```json
{
  "name": "my-product-os-base",
  "version": "1.2.3",
  "instructions": "Use mounted docs before calling write tools.",
  "clientProfile": "cursor",
  "extensions": {
    "manifests": ["extensions/my-extension/manifest.json"],
    "dirs": ["extensions"]
  }
}
```

`manifests` loads explicit files. `dirs` scans each directory for `manifest.json`, `*.extension.json`, and nested `*/manifest.json` files.

## Manifest Schema

Every manifest must use `schemaVersion: "product-os-mcp.extension.v1"`.

```json
{
  "schemaVersion": "product-os-mcp.extension.v1",
  "moduleId": "my-extension",
  "version": "0.1.0",
  "mountRoots": ["docs"],
  "resources": [],
  "directoryMounts": [],
  "tools": [],
  "prompts": []
}
```

Important fields:

- `moduleId`: stable extension id for diagnostics and future collision handling.
- `mountRoots`: allowed filesystem roots for file-backed resources and prompts, relative to the manifest directory. If omitted, the manifest directory is the root.
- `resources`: exact file resources.
- `directoryMounts`: one-level directory resource mounts.
- `tools`: process, HTTP, or `mcpChild` tool handlers.
- `prompts`: inline or file-backed static prompt templates.

### Tool naming

**Tool names must not contain dots (`.`).** Use underscores instead — `my_tool`, not `my.tool`.

Some clients (notably Cursor) map `.` to `_` when exposing tools, so a tool registered as
`my.tool` becomes uncallable: the client calls `my_tool`, which the server does not recognize.
Manifest loading **fails at startup** if any tool name contains a dot. Allowed characters are
letters, digits, `_`, and `-`. The same applies to `mcpChild` `serverId` values, since federated
tools are exposed as `mcp__<serverId>__<tool>`.

## Mounted Resources

Single file resource:

```json
{
  "uri": "docs://my-extension/readme",
  "name": "My Extension README",
  "description": "How to use the extension.",
  "path": "docs/README.md",
  "mimeType": "text/markdown"
}
```

Directory mount:

```json
{
  "uriPrefix": "docs://my-extension/files",
  "path": "docs",
  "mimeType": "text/markdown"
}
```

Paths must be relative and cannot contain `..`. Startup fails if a path escapes its allowed mount roots.

## Process Handler Protocol

A process handler is spawned per tool call. It receives one JSON line on stdin and must write one JSON line on stdout.

Manifest:

```json
{
  "name": "my_extension_search",
  "description": "Search my extension index.",
  "inputSchema": {
    "type": "object",
    "properties": { "query": { "type": "string" } },
    "required": ["query"]
  },
  "handler": {
    "type": "process",
    "command": "node",
    "args": ["dist/handler.js"],
    "timeoutSecs": 30
  }
}
```

Request envelope:

```json
{
  "tool": "my_extension_search",
  "arguments": { "query": "ledger" },
  "context": {
    "protocolVersion": "2025-06-18",
    "clientName": "Cursor",
    "scopes": []
  }
}
```

Response envelope is a normal MCP `ToolCallResult`:

```json
{
  "content": [{ "type": "text", "text": "result text" }],
  "isError": false
}
```

Timeouts and malformed JSON are returned to clients as `isError: true` tool results.

## HTTP Handler Protocol

HTTP handlers are called with `product-os-request`. The request body matches the process request envelope. The response can be either a full `ToolCallResult` or arbitrary JSON, which is wrapped as successful structured content.

```json
{
  "name": "my_extension_http_search",
  "description": "Search over HTTP.",
  "inputSchema": { "type": "object", "properties": {} },
  "handler": {
    "type": "http",
    "url": "http://127.0.0.1:8080/tool",
    "method": "POST",
    "headers": { "X-Extension": "my-extension" },
    "timeoutSecs": 30
  }
}
```

Non-2xx responses are returned as `isError: true`.

## Child MCP Federation

Use `mcpChild` when the extension is already an MCP server. The base process starts the child, imports `tools/list`, and exposes imported tools as `mcp__<serverId>__<tool>`.

```json
{
  "name": "my_extension_child",
  "description": "Import a child MCP server.",
  "inputSchema": { "type": "object", "properties": {} },
  "handler": {
    "type": "mcpChild",
    "command": "node",
    "args": ["dist/server.js"],
    "serverId": "my-child"
  }
}
```

If the child lists a tool named `search`, clients call `mcp__my-child__search`.

## TypeScript Example

A complete example (no Rust linking) lives in
[`examples/typescript-extension`](../examples/typescript-extension). It includes:

- **`@product-os/mcp-process-handler`** — small helper for `process` handlers ([`packages/mcp-process-handler`](../packages/mcp-process-handler))
- **Dev mode** — run `.ts` sources directly on Node >= 22.6
- **Production mode** — `tsc` builds under `*-built/dist/` for Node >= 18 (used by CI and `.cursor/mcp.json`)

```bash
cd examples/typescript-extension && npm install && npm run build && npm run smoke
```

## Prompts

Inline prompt:

```json
{
  "name": "explain_extension",
  "description": "Explain this extension.",
  "message": "Explain {topic} using the mounted docs.",
  "arguments": [{ "name": "topic", "required": true }]
}
```

File-backed prompts use `path` instead of `message`. Placeholders use `{argumentName}` replacement.

## Troubleshooting

- `unsupported schemaVersion`: update the manifest to `product-os-mcp.extension.v1`.
- `duplicate tool`: rename the tool or use a namespaced prefix.
- `path traversal rejected`: remove `..` from mounted paths.
- `path escapes allowed mount roots`: add the directory to `mountRoots` or move the file.
- `spawn ...`: check `command`, `args`, `cwd`, and executable permissions.
- `http handler returned status ...`: inspect the downstream endpoint response.
- `mcp-child ... tools/list parse failed`: verify the child server returns MCP `tools/list` output.

## Regression Fixtures

The checked-in fixtures under `tests/fixtures/extensions` are part of the contract:

- `minimal-process`: process handler protocol.
- `mounted-docs`: resource mounts, directory mounts, and static prompts.
- `minimal-http`: documented HTTP handler shape; tests create a local dynamic manifest with an ephemeral port.
- `minimal-mcp-child`: documented child-server shape; tests use the `mcp-fixture-child` binary.

Breaking changes to the manifest or handler protocols should update this guide and the corresponding tests in the same PR.
