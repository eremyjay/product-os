# Patchwork smoke-test codebase

A small multi-file Rust crate with a library API and integration test, for exercising Patchwork against a real project directory.

## Try a cross-thread text weave

Run these steps from a disposable copy of this directory. Include the whole fixture before activating another thread; Patchwork refuses thread activation while unignored unrecorded files are present.

```sh
pw init
pw include .patchworkignore Cargo.lock Cargo.toml README.md src/lib.rs src/main.rs tests/messages.rs
pw record -m "sample baseline"
pw thread create agent
pw thread activate agent
```

On the `agent` thread, edit the `headline` text in `src/lib.rs`, include and record it, then refine that same patch piece with `piece evolve <piece-id> --expect-thread-tip`. Activate `weft` and edit the separate `closing` function in the same module. Both threads then have independent edits to one Rust module, while the integration test checks that its public API remains usable. Activate `agent` again and inspect the weave:

```sh
pw weave preview --from-thread weft --json
```

The preview should report `ready: true` and list `src/lib.rs` in `text_weaves`. Apply it, then check that both edits remain. If overlapping lines are reported, inspect the `text_hunks` in the JSON preview. Each hunk supplies a stable ID and base/Workloom/thread text. Resolve every hunk with `--resolve-hunk <path>=<hunk-id>:workloom|thread|base` or provide your edited text with `--resolve-hunk <path>=<hunk-id>:text:<replacement>`. Include `--expected-from-revision <thread_revision>` from the preview so the resolution is rejected if the source thread moves.

```sh
pw weave --from-thread weft
cargo test --release --offline
pw verify
```

## Try Git adoption into Patchwork

Run these steps from a disposable, committed copy of the sample project. The preview checks the imported source-state ID and the native Patchwork store. Apply only after reviewing the reported retained source directory:

```sh
pw migrate git --dry-run --format=json
pw migrate git --apply --format=json
pw migrate git --finalize --dry-run --format=json
pw migrate git --finalize --apply --expect <source-state-id> --format=json
pw verify
cargo test --release --offline
```

Finalization moves a self-contained `.git/` directory beside the project and verifies it there. Keep the printed sibling path as the retained source copy. Linked working directories and external Git object stores are refused because moving their local `.git/` entry would not preserve a complete source copy.

## Try Git export and update

After recording a baseline, create a fresh bare Git export, make another Patchwork record, then update that same export:

```sh
pw migrate git --export --destination ../sample-export.git --dry-run --format=json
pw migrate git --export --destination ../sample-export.git --apply --format=json
```

Edit and include a project file, then record it. Update the export and verify/clone it with ordinary Git:

```sh
pw migrate git --export --destination ../sample-export.git --update --dry-run --format=json
pw migrate git --export --destination ../sample-export.git --update --apply --format=json
git --git-dir ../sample-export.git fsck --full
git clone ../sample-export.git ../sample-export-clone
(cd ../sample-export-clone && cargo test --release --offline)
```

The update requires the destination's Patchwork export manifest and managed thread/tag refs to match the prior export. If another tool changes those refs, Patchwork refuses the update. To test recovery, run the update with `PATCHWORK_CRASH_AT=git-export-ready` and then use `pw recover`; the export is verified and published from its journal.

## Try importing remote history

From a Patchwork repository, fetch all remote threads and tags under a chosen namespace. Preview first, then apply:

```sh
pw migrate git --fetch --remote ../sample-export.git --thread-prefix sample --dry-run --format=json
pw migrate git --fetch --remote ../sample-export.git --thread-prefix sample --apply --format=json
pw thread list --json
pw verify
```

Source Git heads become additive threads named with the remote prefix and a stable remote identity; source tags become namespaced labels. Repeating the fetch is safe. Later fetches advance those threads only when remote history extends the recorded revision. Rewritten history or local movement of a fetched thread is refused, and when a source Git head is removed, its local thread remains available. If a process stops during publication, run `pw recover` to finish the journaled thread updates.

## Try remote publish

Use a local bare Git repository to exercise remote publish without a hosting service. Start from a recorded Patchwork baseline and use a disposable destination:

```sh
git init --bare ../sample-remote.git
pw migrate git --publish --remote ../sample-remote.git --dry-run --format=json
pw migrate git --publish --remote ../sample-remote.git --apply --format=json
```

Edit and record a project file, then publish again. Confirm the reported thread refs advance and inspect the remote with `git --git-dir ../sample-remote.git fsck --full`. Repeating publish without new changes should report `already-published`. If a remote thread ref changes outside Patchwork, publish refuses to overwrite it. Removed thread refs are retained remotely. For network remotes, use a credential helper or SSH agent; do not put HTTP(S) credentials in the remote URL.

## Try isolated Worklooms and recovery

Create an `agent` thread and a separate Workloom outside the source directory with `pw loom create --name agent-work --from-thread agent --path <directory>`. Make and record an edit in that Workloom, then verify that the source Workloom files stay unchanged while the shared thread revision and swatch store include the new revision.

From a fresh baseline copy, create a separate Workloom on `weft`. In the source Workloom, add a second `println!` line and include `src/main.rs` without recording it. In the separate Workloom, edit the existing `println!` line, include it, and record the change. Back in the source Workloom, run `pw loom sync --preview --json`; the preview should be ready and list `src/main.rs` in `text_weaves`. Run `pw loom sync`, confirm both edits remain, then record, run `cargo test --release --offline`, and verify with `pw verify`.

On an active thread, try an included edit, create a loom mark, and make another edit. Get the loom mark ID from `pw loom mark list --json`, then run `pw loom mark restore <id> --preview --json` to inspect file and pending-change effects. Confirm the preview leaves files and loom-mark count unchanged, apply with `pw loom mark restore <id>`, then use the resulting `loom-mark-restore` seam ID with `pw seam undo` to return to the pre-restore state. Inspect `pw history --json`, `pw seam history --json`, and `pw loom list --json`. To remove a standalone loom mark you just created, find its `loom-mark-create` seam ID in `pw seam history --json` and run `pw seam undo <seam-id>`. Patchwork refuses if another seam, Workloom, or trial loom still references that loom mark.

To undo selecting a file into pending changes without losing other pending paths, find that `include` seam ID in `pw seam history --json` and run `pw seam undo <seam-id>`. The seam restores only the paths it changed; later changes to those same paths make the undo stale, while unrelated included paths remain pending. The edited file itself stays in the Workloom and can be included again.

To remove a newly created thread pointer, run `pw thread create scratch`, find its `thread-create` seam ID, and run `pw seam undo <seam-id>`. Patchwork refuses when a Workloom, trial loom, loom mark, later seam, or active pointer still uses that thread; the recorded revisions remain available through the other threads that reference them.


## Try Workloom archive and restore

First create `agent-work` from `weft` with `pw loom create --name agent-work --from-thread weft --path <directory>`. In that Workloom, make an included edit and add an ignored generated file; then inspect and archive it:

```sh
pw loom archive agent-work --preview --json
pw loom archive agent-work --apply
pw loom list --json
pw loom restore agent-work --preview --json
pw loom restore agent-work
pw verify
```

The archive preview lists pending and changed paths and calls out files omitted from its recovery checkpoint. The archive keeps the complete Workloom directory, including ignored files, and can be restored after an interrupted move. After 30 days, `pw loom prune agent-work --preview --json` reports checkpoint coverage and a fingerprint. Apply with `--confirm-permanent --expect <fingerprint>`; add `--discard-uncheckpointed` when the preview identifies state the checkpoint cannot restore. Pruning removes the archived directory but retains the checkpoint so its captured state can be restored into another Workloom.

## Try revision-bound checks and retry

From a disposable copy, define and trust a small source-shape check:

```sh
pw stitch check define source-shape --mode advisory --on after-record -- sh -c 'test -f Cargo.toml && test -f src/main.rs'
pw stitch check trust source-shape
```

To run the Rust toolchain from a check's isolated environment, explicitly allow the toolchain cache locations and set them on the Patchwork invocation:

```sh
pw stitch check define rust-check --mode blocking --inherit-env CARGO_HOME --inherit-env RUSTUP_HOME -- cargo test --release --offline
pw stitch check trust rust-check
CARGO_HOME="$HOME/.cargo" RUSTUP_HOME="$HOME/.rustup" pw stitch check run rust-check
```

The allowlist records variable names in the check definition, never their values. If a caller omits one of these variables, it remains unset inside the check.

Edit `src/main.rs`, include it, and record the change. The check runs asynchronously against that exact revision. Inspect `pw stitch check history --json`, then pass the run ID to `pw stitch check status <run-id>`. To repeat the same check against the same captured pattern, run `pw stitch check retry <run-id>`; the new run reports `retry_of` and retains the same input pattern ID. A long-running advisory check can be stopped with `pw stitch check cancel <run-id>`. If a worker process crashes, `pw stitch check recover <run-id>` verifies that its worker lease ended, stops the recorded check process, and marks the run interrupted before it is retried.
