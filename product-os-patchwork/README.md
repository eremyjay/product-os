# Patchwork prototype

Patchwork stores repository data in `.patchwork/`. It supports native
threads and Worklooms, Git import and export, and an optional Git command
shim. Named SSH peers can exchange thread history. The repository format
and compatibility limits are documented in [SUPPORT.md](SUPPORT.md).

The native CLI rejects the former generic `check` and `check workflow` entry points. API
request schema v1 still translates that legacy command at its boundary to preserve
existing callers. Native capability discovery advertises only `stitch check` and `weave
workflow`.

Portable repository archives use the native `swatch bundle` command family, with version-2
manifests and a reader for version-1 Patchwork archives. Git vocabulary appears only for
actual Git data and the interoperability boundary.

Loom coordination records who worked on a task, what Patchwork revisions and checks they
referenced, and what a successor needs to continue. Sessions, events, versioned handoffs,
agent profiles, and expiring availability live under `.patchwork/loom-coordination/`.
External conversation IDs are optional references.

Full transcripts and credentials are never stored. Actor and imported profile labels are
attribution claims, not proof of identity. Recommendations are advisory: they separate
profile declarations from revision evidence and never dispatch work automatically.

Bundle and thread exchange coordination data only when the sender explicitly opts in.

For local recovery procedures, see [OPERATIONS.md](OPERATIONS.md).
For the implemented repository/API support window, exact optional Git-adapter command subset, platform evidence, and current limits, see [SUPPORT.md](SUPPORT.md).

## Managed CI/CD publication

The native API accepts an optional `ci_cd_guard` for record, weave, thread advance or
rewind, trial promotion and Workloom sync. Guarded requests require an authenticated
all-paths capability and an idempotency key.

The guard pins the event, target thread, source and parent revisions, candidate pattern
and required blocking stitch definitions. Native hooks reject changes before publication
and return a receipt in the API diagnostics after checks pass.

Changes to the fixed policy file or the guard's protected paths are rejected. Use `stitch
policy --thread <name> --expect-revision <revision> --json` to read the policy from an
immutable thread revision with an all-paths grant.

An `inspect_only` guard stops at the native hook and reports the candidate
pattern ID. Inspection may write content-addressed swatches or request records
and may recover an existing interrupted operation. Trial promotion requires
the resulting weave pattern to match the checked trial pattern. Its candidate
constraint is retained in the recovery journal.

The managed service must protect its token and prevent direct untrusted CLI
or filesystem writes. See the Product OS CI/CD crate's Patchwork integration
guide for policy mapping and the request contract exposed by `api schema`.

## Small-swatch sync workers

Small swatches are written and each file is synced before publication. Directory syncs and
recovery barriers remain mandatory. To reduce concurrency on a resource-constrained
machine, set `PATCHWORK_SWATCH_SYNC_WORKERS` to a value from `1` to `32`.

The default uses up to 32 workers, capped by the number of newly written swatches in the
include batch. The setting changes scheduling and leaves the sync barriers in place.

## Thread exchange

Prepare one thread's reachable history, verify the package, then receive it into another Patchwork repository:

```sh
pw thread exchange prepare agent --to ../agent-exchange --json
pw thread exchange verify ../agent-exchange --json
cd ../other-project
pw thread exchange receive ../agent-exchange --as upstream-agent --json
pw thread activate upstream-agent
```
Receipt creates a separate local thread. Repeating receipt at its current tip is a no-op.
To advance an existing thread, pass `--expect-current-revision <revision-id>` from `thread
list --json`. Receipt advances only when the current tip matches and is an ancestor of the
package tip.

Stale or divergent updates leave the thread pointer unchanged. Package hashes verify content integrity. Sender authentication and signed
provenance are not implemented.

To publish over OpenSSH, set `PATCHWORK_EXCHANGE_ROOT` on the server to a
directory containing authorized repositories. The account must be able to run
`patchwork` without an interactive shell.

Preview publication with `pw thread exchange publish <thread> --to <user@host>
--repository <selector> --preview --json`. Omit `--preview` to publish.
Transfers use resumable 4 MiB chunks and are limited to 4 GiB per pack.
Retry the same command after interruption.

Discover peer thread names and tips with `pw thread exchange list --from <user@host>
--repository <selector> --json`. The result includes protected status so a client can
identify threads that reject publication.

Listing is read-only, requires the SSH account to access the selected repository, and is
bounded to 10,000 entries and a 1 MiB response. Larger repositories fail with an explicit
limit error. API-v1 readers may list peer threads when granted `thread.exchange.list`.

Listing does not create peer or exchange-tip state. Direct receive still requires an
explicit source thread and local target name.

Receive one remote thread with `pw thread exchange receive --from <user@host> --repository
<selector> --thread <remote-thread> --as <local-thread> --json`. Preview with `--preview
--json`. It downloads and verifies the transfer, assembles the complete history locally,
and reports the network bytes.

To advance an existing local thread, pass `--expect-current-revision <revision-id|empty>`
from `thread list --json`. Receipt rejects stale or divergent histories without moving the
local pointer. Remote receive uses the same server setup and per-pack limit as publish.

## Named SSH exchange peers

Configure a remote once with the SSH config alias and repository selector exposed by the restricted SSH host:

```sh
pw thread exchange peer add homelab --to patchwork-nas --repository demo
pw thread exchange peer list
pw thread exchange prefetch homelab       # record every peer thread tip locally
pw thread exchange prefetch homelab main  # record one peer thread tip
pw status                                  # local thread and Workloom stay unchanged
pw thread exchange publish main --peer homelab --set-destination
pw thread exchange publish                # use the active thread's saved destination
pw thread exchange peer show homelab
pw thread exchange peer remove homelab    # preserves received history and tips
```

`thread exchange prefetch` updates the exchange tip without changing the
local thread, Workloom or pending changes. A peer rewind retains prior history.
Publication rejects divergent or protected destinations and stale updates.

Use `--peer <name>` to publish to a named peer. Add `--as <peer-thread>` to
select a different destination thread. `--set-destination` saves the mapping
after a successful publication. The Git shim supports a single thread mapping
for fetch and push. Configure peers through `patchwork thread exchange peer`.

## MCP server

The native package includes `patchwork` and `pw`. The MCP server is distributed
in the separate `product-os-patchwork-mcp` package.

```sh
cargo install --path . --locked
cargo install --path ../product-os-patchwork-mcp --locked
patchwork-mcp --workloom /path/to/workloom
```
The server speaks MCP over stdio and binds to one existing Workloom. It finds the
`patchwork` executable beside itself, then falls back to PATH. Set `PATCHWORK_BIN` or pass
`--patchwork-bin PATH` to select a different executable.

Set `PATCHWORK_WORKING_DIRECTORY` instead of `--workloom` when configuring an MCP client
through environment variables. If capability enforcement is enabled, provide the grant
through `PATCHWORK_CAPABILITY_TOKEN`. Keep the token out of client configuration files and
logs.

Build the native CLI without MCP dependencies using
`cargo build --release --no-default-features --bin patchwork`. The library
exposes the MCP entry point as `product_os_patchwork::mcp::serve_stdio` with
the default `mcp` feature.

## Optional Git command shim

The `git-shim` feature builds a Git-compatible command for a limited set of
operations. For directory routing and coordinated Git and Patchwork writes,
use `product-os-vcs-client`.

In a Patchwork repository, the shim maps supported status, diff, add, commit,
log, branch, switch, checkout, merge and revision lookup forms to native
operations. Unsupported forms fail. In ordinary Git repositories, the shim
delegates to Git. See [SUPPORT.md](SUPPORT.md) for the exact forms.

## Repository operations

- `include` stages file changes and deletions. `exclude` removes pending entries
  without changing Workloom files. A seam records the change for recovery.
- `record` creates a revision. Use `--expect-thread-tip` to reject a stale
  thread tip. `piece evolve` creates a successor to an existing patch piece.
- `thread create`, `thread activate`, `thread advance` and `thread rewind`
  manage named lines of history. Activation and moves require a clean Workloom.
- `weave preview` reports conflicts without changing either thread. Apply can
  require the source and target revisions from the preview. Resolve conflicting
  paths or text hunks explicitly.
- `seam history` lists recoverable changes. `seam undo` can reverse supported
  changes when their preconditions still hold. Use `--preview` to inspect
  the effects first.

## Worklooms

`loom create` creates an isolated Workloom from a thread. `loom sync` brings
its files and pending changes up to date with the thread. Preview and supply
the expected revisions to reject stale changes.

`loom mark` captures and restores Workloom state. `loom trial` creates an
isolated trial, compares it with its source and can promote its recorded work.
Archive, restore and discard operations use preview fingerprints to protect
against changes after review. Pruning permanently removes archived files
outside the recovery checkpoint only with explicit acknowledgement.

Loom coordination stores sessions, checkpoints, handoffs and agent profiles.
Recommendations use declared profiles and revision evidence. They do not
dispatch work.

## Checks and API

`stitch check` defines and runs trusted checks. Blocking checks gate configured
records. Advisory checks can run asynchronously. Checks execute with the
invoking user's host permissions. The runner has no operating-system sandbox
or network isolation.

`weave workflow` defines dependencies between trusted blocking checks.
`stitch bind` attaches a check or workflow to a lifecycle event. Definitions,
local trust and run records are shared across Worklooms.

The `api` command accepts a versioned JSON request on stdin. `api stream`
accepts one request per line and may return replies out of order. Match replies
by `request_id`. Completed requests with matching idempotency keys can replay
their results. Unknown outcomes require review before retrying.

`capability issue|list|revoke` manages API grants. Path-scoped grants restrict
supported inspection and mutation commands to the granted paths. Use an
all-paths grant for operations whose output can contain arbitrary Workloom data.

## Storage and limits

Patchwork stores content-addressed swatches and immutable revisions. `verify`
checks swatch integrity. `swatch prune` removes unreachable data only after
a preview and a matching fingerprint. Keep independent swatch bundles of
valuable work.

`swatch bundle create` writes a checksummed archive of the repository and
registered Worklooms. Check definitions and coordination data are optional.
`swatch bundle restore` restores into a new container. Local trust markers
are not transferred.

Native ignore rules use `.patchworkignore`. Patchwork does not read
`.gitignore`. Project and nested rules override global rules. Project paths
must be representable as UTF-8.

The repository container format is v12. Formats 7 through 11 upgrade on first
access. Formats 2 through 6 are rejected. See [OPERATIONS.md](OPERATIONS.md)
for recovery and conflict resolution procedures.

## License

Licensed under [Apache License 2.0](LICENSE).
