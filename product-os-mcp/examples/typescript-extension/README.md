# TypeScript Extension Example

Extend the Rust `product-os-mcp-base` binary with TypeScript process handlers or MCP child servers.

| Path | Mode | What it demonstrates |
|------|------|----------------------|
| `ts-process/` | TypeScript (Node 22.6 or later) | `process` handler using `@product-os/mcp-process-handler` |
| `ts-process-built/` | Compiled (`dist/handler.js`) | Same tools, compiled JS for Node >= 18 |
| `ts-mcp-child/` | TypeScript | Federated MCP child over stdio |
| `ts-mcp-child-built/` | Compiled (`dist/server.js`) | Compiled child server |

Helper package: [`packages/mcp-process-handler`](../../packages/mcp-process-handler).

## Configuration

The example includes two manifests. `mcp-base.config.json` references the
TypeScript handlers, and `mcp-base.prod.config.json` references their compiled
JavaScript versions.

## Handler helper (`@product-os/mcp-process-handler`)

```ts
import { fail, ok, runProcessHandler } from "@product-os/mcp-process-handler";

void runProcessHandler({
  "my.tool": (args) => ok(`got ${args.q}`),
});
```

See [`packages/mcp-process-handler/README.md`](../../packages/mcp-process-handler/README.md).
