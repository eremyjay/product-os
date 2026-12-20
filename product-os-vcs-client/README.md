# Product OS VCS client

Package version in this checkout: `0.1.0`.

A directory-routed Git shim and Rust library for Git and Patchwork. Git-only
requests use the installed Git executable. Patchwork mode supports native
status, diff, staging, commits, history, safe branch operations, init and local
clone. Dual mode coordinates supported local and remote operations.
See [the compatibility matrix](COMPATIBILITY.md).
The [release guide](RELEASE.md) covers packaging, installation, migration and
rollback. [Verification](VERIFICATION.md) records platform evidence and limits.

## Configuration

Place a versioned configuration in a repository or subdirectory.

```toml
schema_version = 1
mode = "patchwork" # git | patchwork | dual
```

Use `git init` in Patchwork mode to create a native Workloom, or create one
with `patchwork init`. Use `git clone <local-workloom> <new-directory>` to
copy the active committed thread into a new directory.
The nearest configuration applies to the whole request. Discovery stops at
repository boundaries and respects Git's ceiling directories. Explicit Git
worktree and Git directory options take precedence over the current directory.
For `init` and `clone`, discovery uses the destination, including missing paths.
Unknown creation options that make routing ambiguous are rejected.

User-controlled directory rules override repository configuration. The default
file is `$XDG_CONFIG_HOME/product-os/vcs-client.toml`, or
`~/.config/product-os/vcs-client.toml`. Set `PRODUCT_OS_VCS_CONFIG` to an
absolute path to select a different file. Rules use canonical absolute existing
directories and the longest matching path wins.

```toml
schema_version = 1

[[directories]]
path = "/absolute/path/to/repository"
[directories.client]
schema_version = 1
mode = "git"

[[directories]]
path = "/absolute/path/to/repository/agent-area"
[directories.client]
schema_version = 1
mode = "patchwork"
```

`PRODUCT_OS_VCS_MODE=git|patchwork|dual` overrides the selected mode for an
invocation. Repository configuration cannot select executables or credentials.
Unknown fields and invalid versions fail closed. Executable selection uses the
trusted `PRODUCT_OS_VCS_REAL_GIT` absolute path or searches PATH while excluding
the shim. Git itself retains its normal configuration, hooks and credentials.

## Build and install

```sh
cargo build --release
cargo test --release
./target/release/vcs-client explain .
./target/release/vcs-client install --directory "$HOME/.local/product-os-vcs/bin"
export PATH="$HOME/.local/product-os-vcs/bin:$PATH"
./target/release/vcs-client uninstall --directory "$HOME/.local/product-os-vcs/bin"
```

Installation creates symlinks to the built binaries in a dedicated directory.
Keep those binaries in place. Uninstall verifies the links and refuses to
remove changed files. System Git and shell startup files are untouched.

## Real SSH integration test

Run `sh tests/real_sshd_dual.sh` from this package directory. The test needs
OpenSSH client and server, `ssh-keygen`, Python 3, Git, a non-root login,
cached Cargo dependencies, and permission to bind a loopback port. It builds
the release binaries, creates temporary keys and
repositories, starts a loopback-only server, and cleans them up on exit.
It covers dual publication and retrieval, unauthorized-key rejection, and
repository-root confinement.

## Library

Embedding hosts can open a `Coordinator` for one bootstrapped dual
repository and use typed `CoordinatorOperation` requests. This interface
validates repository boundaries and native grants, runs Git non-interactively
without writing to the host's stdout, and preserves the coordinator journals.
It requires a conventional local `.git` directory. Hosts are responsible for
permission policy, cancellation before starting and idempotency keys.
The [MCP server](../product-os-patchwork-mcp/README.md) provides these controls.

Construct a `GitRequest` with the original OS arguments, call `plan`, then
`execute`. Plans expose the route and action. Execution revalidates routing
before starting. Git execution inherits the caller's streams. Native results
contain output as data, and errors identify the backend and whether a mutation
may have an uncertain outcome. The CLI uses process replacement on Unix for
Git passthrough. Callers should inspect state before retrying uncertain writes.

Native Workloom operations use the public `product_os_patchwork::workloom`
facade. Scoped callers can open a handle with a capability token, which is
checked on each operation. The facade rejects recording when configured
checks or policies require a native CLI worker. Cancellation is observed
before an operation starts. Once started, native transactions run to completion
and return their actual result.

Local clone excludes pending and untracked files. Initialization and clone
publish from private staging directories on macOS and Linux. Inspect the
destination before retrying a failed publication. See the compatibility matrix
for supported forms and interruption behavior.

## Dual local coordination

Configure `mode = "dual"` for the directory. Bootstrap an existing Git
worktree explicitly:

```sh
vcs-client bootstrap /path/to/repo
vcs-client bootstrap --apply --expect SOURCE_STATE_ID /path/to/repo
vcs-client coordination-status /path/to/repo
```

The preview returns `preview.source_state_id`. Apply checks that Git refs
still match the preview. It imports reachable history and tags, retains original
Git objects in a private bare repository under `.patchwork/adapters/git/`,
and projects the current Git index. Git refs, staged content and working files
are preserved. Bootstrap appends `/.patchwork/` to Git's local
`info/exclude` when needed. Linked worktrees may share this exclude file.
Existing Patchwork stores are never replaced.

Dual mode currently coordinates `add`, `restore --staged`, `reset HEAD --`,
and `commit -m` and delegates supported
status, diff, log and branch-list reads to Git. Git runs once, including its
hooks and signing configuration. The coordinator projects the actual index and
resulting commit, including changes made by hooks. Partial staging, symlinks,
executable bits and deletions are preserved. New-directory `init` and local
`clone` build both stores in a private sibling directory and publish without
replacing an existing destination on macOS and Linux.
When creation inherits a repository configuration, the client writes that
configuration into the new root if the clone does not already contain one.
An existing configuration selecting another mode causes creation to stop.

A durable operation journal blocks subsequent dual writes until recovery:

```sh
vcs-client coordination-status /path/to/repo
vcs-client recover /path/to/repo
# If a Git outcome is unknown, ensure Git has stopped, inspect it, and accept HEAD.
vcs-client recover --accept-head GIT_OBJECT_ID /path/to/repo
```

Use `--accept-head unborn` when the branch has no commits. Interrupted staging
also requires acknowledgment when the Git process outcome was not recorded.

Recovery never repeats a Git write. `vcs-client sync /path/to/repo` projects
an externally changed index when HEAD and native state still match. External
history changes, branch changes or native edits require manual reconciliation.
The client detects competing changes where possible; independent Git processes
and editors do not take the client lock. Keep them away from a repository
while coordinating a write.

Dual mode rejects protected threads, configured native check policies and
repositories requiring a capability token. It also rejects unmerged,
intent-to-add, sparse and assume-unchanged index entries, submodules, detached
HEAD, unsupported native paths, and history-changing commands such as amend,
merge and rebase. A crash during
new-directory creation can leave a private `.product-os-vcs-create-*` directory;
inspect it before removing it. If publication succeeded but the final sync
failed, inspect the destination before retrying.

## Dual remote coordination

Configure the Git remote and a locally approved Patchwork exchange peer, then
map them in `.patchwork-client.toml`.

```toml
schema_version = 1
mode = "dual"
authority = "git"
[git]
remote = "origin"
[patchwork]
peer = "origin"
[dual]
publish = "both"
```

```sh
patchwork thread exchange peer add origin --to user@host --repository demo
git push origin
git fetch origin
git pull --ff-only origin
vcs-client coordination-status .
vcs-client reconcile --dry-run .
vcs-client reconcile --apply --expect-git GIT_OID --expect-patchwork REVISION_ID .
vcs-client retry .
```

Push pins the current Git object and Patchwork revision and transfers them
concurrently. Git publication checks ancestry and uses an expected-tip lease.
Partial or uncertain publication returns failure and retains a receipt. Retry
inspects destinations before repeating unfinished writes. `dual.publish` can
select `both`, `git`, `patchwork` or `disabled` for explicit pushes.
Only the selected push destinations need to be configured. Fetch and pull
require both mappings.

Fetch stores observations under private refs and leaves the worktree alone.
Pull fetches both destinations first and only fast-forwards matching linear
histories. It requires a clean tracked worktree and index. Before integration,
the client saves the original index, affected files and a Git checkpoint ref
under `.patchwork/adapters/git/checkpoints/` and `refs/patchwork/checkpoints/`.
Completed receipts and their checkpoints are retained for the latest 20
operations. No automatic rollback or force publication is performed.

For an interrupted pull, inspect Git and ensure its process has stopped before
running `vcs-client retry --accept-head OID .`. To stop retrying an operation
that has not begun integration, use `vcs-client reconcile --abandon
--expect-operation ID .` with the ID from coordination status. The receipt is
retained and a fresh fetch is required before further dual writes. Divergent
histories require explicit external reconciliation. The dry run reports the
last observation and a suggested action without contacting servers.
Apply accepts the full observed IDs and performs only a matching linear
fast-forward. Changed tips and divergent histories are refused.

## License

Licensed under [Apache License 2.0](LICENSE).
