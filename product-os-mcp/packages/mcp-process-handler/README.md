# @product-os/mcp-process-handler

Small helpers for authoring **process** handlers consumed by
[`product-os-mcp-base`](../../README.md).

The Rust base spawns your command once per tool call, writes one JSON request line to stdin,
and reads one `ToolCallResult` JSON line from stdout.

## Install

From an extension directory:

```bash
npm install @product-os/mcp-process-handler
# or, in this monorepo:
npm install file:../../packages/mcp-process-handler
```

Requires **Node >= 18**.

## Usage

```ts
import { fail, ok, runProcessHandler } from "@product-os/mcp-process-handler";

const tools = {
  my_greet: (args) => {
    const name = typeof args.name === "string" ? args.name : "world";
    return ok(`Hello, ${name}!`);
  },
  my_sum: (args) => {
    const values = Array.isArray(args.values) ? args.values : [];
    if (!values.every((v) => typeof v === "number")) {
      return fail("every value must be a number");
    }
    const total = values.reduce((a: number, b: number) => a + b, 0);
    return ok(`sum = ${total}`, { total });
  },
};

void runProcessHandler(tools);
```

Manifest (`handler` block):

```json
{
  "type": "process",
  "command": "node",
  "args": ["dist/handler.js"],
  "timeoutSecs": 30
}
```

Build with `tsc` (or your bundler) so production deployments do not rely on Node's experimental
TypeScript support.

## API

| Export | Purpose |
|--------|---------|
| `runProcessHandler(tools)` | Entry point: read stdin, dispatch, write stdout |
| `ok(message, structured?)` | Success `ToolCallResult` |
| `fail(message)` | Error `ToolCallResult` |
| `text(value)` | Build a text content block |
| `readOneLine()` | Read first stdin line |
| `parseRequest(line)` | Parse request JSON |
| `dispatchRequest(request, tools)` | Dispatch without I/O (testable) |

See [`docs/extensions.md`](../../docs/extensions.md) for the full manifest schema.
