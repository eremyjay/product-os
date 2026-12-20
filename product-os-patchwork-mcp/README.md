# Patchwork MCP

Package version in this checkout: `0.1.0`.

Install the native CLI and MCP server from their respective packages.

```sh
cargo install --path ../product-os-patchwork --locked
cargo install --path . --locked
patchwork-mcp --workloom /path/to/workloom
```

The server uses the versioned Patchwork API over a subprocess. Set
`PATCHWORK_BIN` or pass `--patchwork-bin` to select the native executable.
Otherwise the server looks beside itself and then on PATH. The configured
Workloom is fixed for the lifetime of the server. Capability tokens can be
provided through `PATCHWORK_CAPABILITY_TOKEN`.

## Git and Patchwork coordination

Install the VCS client package alongside this package when building from source.
For a bootstrapped dual repository, enable the coordinator explicitly:

```sh
patchwork-mcp --workloom /path/to/repository --patchwork-bin /path/to/patchwork \
  --enable-coordinator --allow-coordinator-local-writes \
  --allow-coordinator-remote-writes --allow-coordinator-recovery
```

The configured path must be the repository root with local `.git` and
`.patchwork` directories. Linked worktrees and redirected Git metadata are
currently rejected. Configure the repository for dual mode and bootstrap it
with `vcs-client` before starting the server. Git hooks and configured Git
filters may execute during writes. Use a repository and Git configuration you
trust.

The coordinator exposes these typed tools alongside the native Patchwork tools.

| Tools | Required server permissions |
| --- | --- |
| `vcs.status`, `vcs.reconcile_preview` | `--enable-coordinator` |
| `vcs.stage`, `vcs.commit` | Local writes |
| `vcs.push` | Remote writes |
| `vcs.fetch`, `vcs.pull` | Local and remote writes |
| `vcs.recover` | Local writes and recovery |
| `vcs.retry`, `vcs.reconcile_apply` | Local writes, remote writes and recovery |

Each write requires an `idempotency_key` of 1–128 ASCII letters, digits,
dots, underscores or hyphens. Reusing a key for the identical operation
returns its stored result. Reusing it for a different operation is rejected.
Receipts live under `.patchwork/adapters/git/mcp-operations` and survive
server restarts. They are retained until an operator removes them. Removing
receipts also removes replay protection for those keys.

Cancellation before starting leaves the repository unchanged. Once an operation
starts, it runs to completion and persists its result even if the client
disconnects. An interrupted process or failed receipt write can leave an
unknown outcome. Inspect `vcs.status` and the repository before recovery.
Pending keys are never replayed automatically. Recovery requires explicit
permissions and, when necessary, the exact observed Git HEAD or remote tips.

When native capability enforcement is enabled, the configured token must grant
the corresponding full-repository actions. Path-scoped grants are rejected for
coordinated operations because Git can affect arbitrary paths. Tokens are
redacted from coordinator inspection results and removed from Git and SSH
child environments. The coordinator flags govern the `vcs.*` tools; existing
`patchwork.*` tools retain their native capability policy.

The MCP stdio tests run with `cargo test --release`. The shared
`../product-os-vcs-client/tests/real_sshd_dual.sh` harness also exercises
the coordinator over a temporary authenticated OpenSSH server.

MCP protocol messages use stdout. Diagnostics use stderr. Patchwork and the
VCS client use Apache-2.0. This MCP package uses GPL-3.0-only. Dependencies
retain their own licenses.
