# TypeScript Extension Example

Extends the Rust `product-os-mcp-base` binary with TypeScript — **no Rust linking**.

| Path | Mode | What it demonstrates |
|------|------|----------------------|
| `ts-process/` | Dev (Node >= 22.6 native TS) | `process` handler using `@product-os/mcp-process-handler` |
| `ts-process-built/` | **Production** (`tsc` → `dist/handler.js`) | Same tools, compiled JS for Node >= 18 |
| `ts-mcp-child/` | Dev (native TS) | Federated MCP child over stdio |
| `ts-mcp-child-built/` | **Production** (`tsc` → `dist/server.js`) | Compiled child server |

Helper package: [`packages/mcp-process-handler`](../../packages/mcp-process-handler).

## Quick start (production)

From the crate root (`product-os-mcp`):

```bash
cd examples/typescript-extension
npm install
npm run build
cargo build --release --bin product-os-mcp-base
npm run smoke
```

Or drive the server manually:

```bash
./target/debug/product-os-mcp-base \
  --config examples/typescript-extension/mcp-base.prod.config.json
```

Configs:

| File | Use |
|------|-----|
| `mcp-base.config.json` | Dev manifests (`ts-process/`, `ts-mcp-child/`) |
| `mcp-base.prod.config.json` | Built manifests (`*-built/`) — **used by CI and `.cursor/mcp.json`** |

## Cursor dogfooding

**Install into `~/.cursor` (recommended after building):**

```bash
cd product-os-mcp
./install-mcp.sh
```

This builds release artifacts, stages them under `~/.cursor/product-os-ts-example/`, and
registers `product-os-ts-example` in `~/.cursor/mcp.json`.

**Repo-local dev** (no install): the repo root [`.cursor/mcp.json`](../../../../.cursor/mcp.json)
registers `product-os-ts-example`, which runs
[`scripts/run-ts-example-mcp.sh`](../../scripts/run-ts-example-mcp.sh). That script builds the
TypeScript artifacts if needed, then starts `product-os-mcp-base` with `mcp-base.prod.config.json`.

Reload MCP in Cursor after install or first run (Settings → MCP → restart `product-os-ts-example`).

## Handler helper (`@product-os/mcp-process-handler`)

```ts
import { fail, ok, runProcessHandler } from "@product-os/mcp-process-handler";

void runProcessHandler({
  "my.tool": (args) => ok(`got ${args.q}`),
});
```

See [`packages/mcp-process-handler/README.md`](../../packages/mcp-process-handler/README.md).

## Smoke / CI

- `npm test` — build workspaces, unit-test the helper, run `scripts/smoke-ts-example.sh`
- `cargo test --release --test typescript_example_smoke` — Rust subprocess test (skips if `dist/` not built)
- GitLab job `product-os-mcp` runs `cargo test --release`, helper `npm test`, and example `npm test`

## Expected smoke output

- `ts_greet` → `Hello, Ada, from TypeScript (built)`
- `ts_sum` → `sum = 9`
- `mcp__ts-tools__reverse` → `olleh`
