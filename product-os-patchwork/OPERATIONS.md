# Patchwork operations and recovery

This guide covers the local Patchwork prototype. Run `pw` commands from the relevant project or Workloom directory. Keep the `.patchwork/` directory intact when diagnosing a problem: recovery journals, seam events, and swatches are needed to determine which changes reached durable state.

## First response after an unexpected stop

Stop other agents from writing to the affected repository until recovery and inspection finish. From the project or Workloom, run:

```sh
pw recover
pw verify
pw status --json
pw history --summary --json
pw seam history --json
```

`recover` completes or cleans up supported interrupted local mutations from their journals. Native commands also perform recovery before normal operations. `verify` checks referenced swatches and rebuilds a damaged derived swatch map when possible. Inspect `status`, revision history, and seam history before retrying the action that was interrupted. Do not delete or hand-edit files under `.patchwork/`; do not rerun an uncertain mutating API request until its idempotency state has been inspected and resolved.

## Recover an exchange prefetch or publication

Prefetch stores authenticated peer thread tips in `.patchwork/exchange-tips.json`; it does not advance a local thread or update Workloom files. If a transfer is interrupted, retry the same `thread exchange prefetch` command so its resumable transfer can continue. Then verify the repository and inspect the exchange tips:

```sh
pw recover
pw thread exchange prefetch homelab
pw verify
pw thread exchange peer show homelab
pw status --json
```

If `recover` reports an interrupted exchange receipt, it completes the exchange-tip update after verifying the received history. Do not hand-edit or delete exchange-tip data or exchange staging files. A peer rewind moves only the exchange tip; received revisions and swatches remain available as roots for verification and pruning. Removing a peer keeps its exchange tips.

Publication uses the server's observed thread tip as a compare-and-swap condition. If another client publishes first, Patchwork rejects the stale update. Prefetch again, inspect `git status -sb` when using the optional Git shim (or `pw thread list --json`), and weave the new peer history into the local thread before retrying. A divergent or protected destination also fails without overwriting peer history.

If recovery or verification stops with an error, preserve the repository and the full diagnostic output. Make a filesystem copy before attempting further repair, and do not remove the journal named in the error. Recovery intentionally fails closed when it cannot prove which state is safe.

## Resolve an uncertain API request

After a request times out or is cancelled, inspect the idempotency ledger before retrying:

```sh
pw api requests --json
pw seam history --json
```

If review shows the mutation was applied, close the key without replaying it:

```sh
pw api resolve <idempotency-key> --acknowledge-applied
```

If review shows it was not applied and retry is safe, explicitly allow a retry:

```sh
pw api resolve <idempotency-key> --allow-retry-after-review
```

The second choice permits a later request to run and can duplicate work if the original outcome was misunderstood. Confirm the repository state and seam history first.

## Preserve a recovery point

Before a risky operation, create a loom mark of the current Workloom:

```sh
pw loom mark create -m "before dependency upgrade"
pw loom mark list --json
```

Before restoring, inspect its effect without writing:

```sh
pw loom mark restore <loom mark-id> --preview --json
pw loom mark restore <loom mark-id> --expect <fingerprint>
pw verify
```

Copy the fingerprint from the preview into the apply command. A missing or stale fingerprint is rejected before Patchwork creates the safety loom mark or changes files. Restore makes a safety loom mark first, restores files and pending changes, and leaves the active thread pointer unchanged. Keep the safety loom mark until the restored result has been reviewed.

## Reconcile a stale Workloom

When `pw status --json` reports that the Workloom is behind its active thread, preview the reconciliation. Preserve the preview's `source_revision` and `target_revision` values and pass them back when applying:

```sh
pw loom sync --preview --json
pw loom sync \
  --expect-workloom-revision <source_revision-or-empty> \
  --expect-thread-tip <target_revision-or-empty>
pw status --json
pw verify
```

If preview reports conflicts, select a side explicitly and include the same revision guards:

```sh
pw loom sync --preview --json
pw loom sync \
  --resolve src/config.rs=workloom \
  --expect-workloom-revision <source_revision-or-empty> \
  --expect-thread-tip <target_revision-or-empty>
```

Use only paths and choices reported by the current preview. If either revision changed, Patchwork rejects the request without applying the reconciliation; preview again and review the new result. Local files and included changes are retained on a conflict.

## Review and resolve weave conflicts

Preview a weave as JSON to inspect the base, Workloom, and source-thread swatch identities. Text-hunk conflicts also include the exact base, Workloom, and thread text for each hunk. Structural, binary, symlink, add/delete, and rename conflicts remain whole-path choices.

```sh
pw weave preview --from-thread feature --json
```

Use `--resolve-hunk <path>=<hunk-id>:base|workloom|thread|text:<replacement>` for every hunk in a text conflict, or `--resolve <path>=base|workloom|thread` for a whole path. A replacement argument may contain newlines; quote it as one shell argument. Every conflict resolution must include both `--expected-from-revision <thread_revision>` and `--expected-target-revision <workloom_revision>` copied from that exact preview. Patchwork also requires the Workloom to be clean. If either thread tip or the Workloom state changed, the apply fails without publishing a partial weave; preview again and re-review the alternatives.

```sh
pw weave --from-thread feature \
  --expected-from-revision <thread_revision> \
  --expected-target-revision <workloom_revision> \
  --resolve-hunk src/lib.rs=<hunk-id>:text:$'edited line 1\nedited line 2\n' \
  --resolve Cargo.lock=thread
```

The same command and arguments are available through API schema v1 dispatch. Hunk IDs are derived from the exact conflict alternatives, so a stale or unknown ID is rejected. Whole-path and hunk choices must resolve every conflict before the weave is recorded. `seam history --json` records each accepted choice alongside the base, Workloom, and source-thread revisions and content IDs; supplied text includes its content ID, and each entry links to the resulting file content ID and weave revision. These records are written through the weave journal and are retained when `recover` completes an interrupted weave.

To review independent conflicts over multiple steps, create a persisted draft. Resolve any paths or hunks as they are reviewed; the Workloom files and both thread tips remain unchanged until the draft is ready and applied:

```sh
pw weave draft create --from-thread feature --json
pw weave draft list --json
pw weave draft show <draft-id> --json
pw weave draft resolve <draft-id> --resolve src/config.rs=workloom --json
pw weave draft resolve <draft-id> --resolve-hunk src/lib.rs=<hunk-id>:text:$'edited line\n' --json
pw weave draft apply <draft-id>
```

Drafts are bound to the source and target revisions, merge base, conflict paths, and text-hunk IDs from creation. A changed tip, active target, dirty Workloom, or changed conflict set makes a draft stale; create a fresh preview and draft. `apply` requires every conflict to be resolved, then writes the normal guarded weave seam and removes the draft. Use `weave draft discard <draft-id>` to remove an abandoned draft. Up to 128 drafts of 8 MiB each are retained; replacement text is limited to 1 MiB per hunk and 4 MiB across a draft. JSON summaries identify replacement text by content ID and do not return its contents.

## Archive or restore a Workloom

Archive and restore are preview-bound moves. Apply with the fingerprint returned from the matching preview:

```sh
pw loom archive agent-work --preview --json
pw loom archive agent-work --apply --expect <fingerprint>
pw loom restore agent-work --preview --json
pw loom restore agent-work --expect <fingerprint>
```

Patchwork rejects an apply if the Workloom changed after preview or if a restore destination became occupied. The transition is journaled, so `pw recover` can complete a move interrupted by a process crash.

## Undo a completed seam

Find the seam ID in `seam history`, preview its inverse, then apply that exact seam. Native history, undo, and thread-move JSON use schema version 2 with seam-named fields, including a `seams` array, `seam_id`, `seam_kind`, `undo_of_seam_id`, and `inverse_seam`. Newly written event payloads use the same vocabulary; readers continue to normalize historical event payloads without rewriting their bytes or IDs. Only API schema v1 accepts `operation` as input and retains the prior response shape; the native CLI rejects that spelling.

Use `exclude <path>...` to remove paths from pending changes while keeping their current Workloom files intact. `seam undo <id> --preview --json` previews restoring the previous pending path state, and `seam undo <id> --json` applies that inverse when no later change has altered those paths. The Git shim maps `git restore --staged [--] <path>...` and `git reset HEAD -- <path>...` to `exclude`; it does not implement filesystem-discarding restore or other reset modes.

```sh
pw seam history --json
pw seam undo <seam-id> --preview --json
pw seam undo <seam-id> --json
pw verify
```

Undo checks that affected paths and pointers still match the seam's expected result. If the preview says the seam is stale or unsupported, do not force it by editing Patchwork state. Create a loom mark before making a manual correction. The inverse may itself have a seam ID and a reusable recovery handle in its JSON result.

Workloom archive and restore operations can also be undone. Undoing an archive restores the retained directory. Undoing a restore creates a fresh loom mark, then archives the directory; if its captured files or pending changes changed before the move, the operation stops and keeps the Workloom available. A later archive, restore, or permanent prune makes an older lifecycle operation stale. Permanent pruning cannot be undone; its retained recovery loom mark can be restored into a new Workloom.

Thread activation can be undone from the Workloom that performed it. Preview shows the active-thread and filesystem transition. Apply requires both the original source and target thread tips to remain unchanged, then switches back through the same durable Workloom update journal. If a crash interrupts the inverse, `pw recover` completes it and publishes one inverse operation event. If either thread tip has moved, make a new activation decision instead of forcing the old inverse.

## Recover a check worker

Inspect the run before retrying it:

```sh
pw stitch check history --json
pw stitch check status <run-id> --json
pw stitch check recover <run-id>
pw stitch check retry <run-id>
```

`stitch check recover` verifies that the recorded worker has stopped, marks a lost run interrupted, and stops its recorded command process when necessary. A retry is a new run bound to the same immutable input as the original. Blocking checks require explicit local trust; they inherit no environment variables unless the definition allowlists them. Saved check definitions and run evidence can be included in a swatch bundle with `--include-stitch-checks`, but local trust markers are always excluded. Restored checks require explicit trust in the receiving container before they can run.

## Retain check outcomes while pruning output

Preview completed check logs older than a chosen Unix timestamp, then apply the matching fingerprint:

```sh
pw stitch check log prune --before <unix-seconds> --preview --json
pw stitch check log prune --before <same-unix-seconds> --apply --expect <fingerprint> --json
pw stitch check history --json
pw seam history --json
pw verify
```

Pruning removes only the saved log payload. Stitch-run records, revision bindings, outcomes, and the retention seam remain. If a process stops during pruning, `pw recover` or the next `stitch check` command resumes the journal. History marks output as unavailable, and `pw stitch check log <run-id>` explains that retention removed it.

## Create and restore a verified swatch bundle

Create the swatch bundle outside the project directory, verify it, and restore to a new destination:

```sh
pw swatch bundle create ../sample.pwsbundle --json
pw swatch bundle verify ../sample.pwsbundle --json
pw swatch bundle restore ../sample.pwsbundle --to ../sample-restored --json
cd ../sample-restored/repository
pw verify
pw status --json
```

By default, the swatch bundle includes the repository and registered Workloom files, but excludes check definitions, run evidence, and Loom coordination. Add `--include-stitch-checks` when those records are part of the recovery requirement. Add `--include-loom-coordination --thread <name>` to export one thread's sessions, exportable events, and exportable handoffs; without `--thread`, the active thread is selected. The create result and manifest show included and omitted record counts. Local-only notes, provider conversation references, transcripts, credentials, availability leases, and local trust markers are never transferred. Imported coordination remains marked unverified. The restore destination must be new; the restored container contains `repository/` and `worklooms/`, and Workloom links are rebuilt to point into that container. Run the project's checks after restoration.

## Record work and hand off

Start a session from the relevant project or Workloom. The session captures its current native thread and revision. Use the CLI without a provider integration; a conversation reference is optional and remains local:

```sh
pw loom coordination session start \
  --task-id task-42 --actor-id agent-review --kind agent \
  --thread feature-auth --profile-id agent-review --json
pw loom coordination session list --task-id task-42 --json
```

For direct CLI revisions during that session, set the existing revision-credit environment fields so a completed session can be joined to the code it recorded. Use the same local actor and session IDs; API requests bind these from the capability and `loom_session_id` automatically:

```sh
export PATCHWORK_ACTOR_ID=agent-review
export PATCHWORK_RUN_ID="paste-session-id-from-start-response"
pw record -m "Implement the API change"
unset PATCHWORK_ACTOR_ID PATCHWORK_RUN_ID
```

Append concise progress or decisions as structured events. Omitted `visibility` defaults to `local`; only set it to `exportable` when the checkpoint may leave this repository:

```sh
cat > /tmp/patchwork-event.json <<'EOF'
{"kind":"decision","summary":"Keep the API change additive","paths":["src/api.rs"],"visibility":"local"}
EOF
pw loom coordination event append <session-id> \
  --from-json /tmp/patchwork-event.json --idempotency-key api-review-1 --json
```

Create a versioned handoff snapshot before stopping. The handoff is the next worker's concise working context; code and check facts remain linked to their Patchwork revisions and stitch-run IDs:

```sh
cat > /tmp/patchwork-handoff.json <<'EOF'
{"goal":"Finish the API change","completed":["Request validation is implemented"],"decisions":["Keep request v1 compatible"],"open_items":["Add receive-side coverage"],"blockers":[],"validation":["cargo check --release passed"],"risks":["Exchange import needs a round-trip check"],"next_actions":["Run the release test suite"],"evidence_ids":[],"visibility":"exportable"}
EOF
pw loom coordination handoff set <session-id> \
  --from-json /tmp/patchwork-handoff.json --json
```

Take over by creating a new session linked to the completed or handed-off one. `context` returns current thread/tip, local sessions, recent checkpoints, latest handoffs, staleness, and imported records marked unverified. If the original provider conversation is unavailable, continue from those Patchwork records:

```sh
pw loom coordination context --task-id task-42 --thread feature-auth --json
pw loom coordination session resume <source-session-id> \
  --actor-id human-reviewer --kind human --json
```

Create or update a versioned profile with `profile set --from-json <file>`. Set `availability` with a short TTL and the tools actually offered in that period. A profile edit clears the old lease. `recommend --task-type <type> --skill <skill> --tool <tool> --path <path>` is advisory: results explain profile declarations, current offered tools, lease expiry, and retained revision/path evidence. It does not assign or start work.

For a portable handoff, the sender must opt in. Offline bundles and thread exchange report coordination records included and omitted; receiving a package does not verify the claimed agent identity:

```sh
pw swatch bundle create ../handoff.pwsbundle \
  --include-loom-coordination --thread feature-auth --json
pw thread exchange prepare feature-auth --to ../handoff-exchange \
  --include-loom-coordination --json
pw thread exchange prefetch team --include-loom-coordination --json
```

## Recover Git adoption

Import leaves the source Git repository intact until finalization. Preview and verify the import before making it native-only:

```sh
pw migrate git --dry-run --format=json
pw migrate git --apply --format=json
pw verify
```

If adoption needs to be rolled back, preview first and apply only with the source-state ID returned by that preview:

```sh
pw migrate git --rollback --dry-run --format=json
pw migrate git --rollback --apply --expect <source-state-id> --format=json
```

Finalization is a separate guarded step. It retains a verified copy of a self-contained source `.git/` directory beside the project; linked or externally backed Git stores are refused. Keep the printed retained-source path and an independent safety copy until native Patchwork operation has been verified.

## End-to-end recovery exercise

The multi-file Rust fixture exercises guarded change evolution, cross-thread weaving, trial-loom promotion, guarded Workloom sync, blocking `cargo test --release --offline`, and a swatch-bundle create/verify/restore cycle. Run it with:

```sh
cargo build --release --offline --manifest-path product-os-patchwork/Cargo.toml
python3 product-os-patchwork/benchmarks/smoke_sample_codebase.py \
  --patchwork product-os-patchwork/target/release/patchwork
```

The smoke restores into a new container, then runs integrity verification, clean-status checks, and the sample integration test from the restored project.
