# Command compatibility

Git mode delegates the original arguments and streams to the installed Git.
Unconfigured directories use Git. `--version` and `-v` always use Git.

## Patchwork mode

| Request | Supported forms |
| --- | --- |
| `init` | `[-q\|--quiet] [directory]` |
| `clone` | `[-q\|--quiet] <local-workloom> [new-directory]` |
| `status` | Plain, `-s`, `--short`, `--porcelain[=v1]`, `-b`, `-sb`, `-bs`, `-z`, `-uno`, `-uall`, and corresponding long untracked options |
| `diff` | Working tree or `--cached\|--staged`, optional `--name-only`, `--quiet`, `--exit-code`, and paths after `--` |
| `add` | Files, directories, `.`, `-A\|--all`, optional `--` before paths |
| `restore` / `reset` | `restore --staged [--] <paths>`, `reset HEAD [--] <paths>` |
| `commit` | `-m MESSAGE`, `--message MESSAGE`, `--message=MESSAGE` |
| `log` | `--oneline`, `-n N`, `--max-count N`, `--max-count=N` |
| `branch` | List, `--list`, `--show-current`, or create a named branch |
| `switch` / `checkout` | Switch to an existing named branch from a clean, current Workloom |

Creation routes by destination, including missing paths. Git destinations use
Git's normal init and clone behavior. Patchwork init preserves existing files
and refuses an existing Workloom. A local Patchwork clone requires a new
destination with an existing parent. It copies the active committed thread and
its history, excluding pending and untracked files. Remote sources, bare
repositories and clone options beyond quiet are unsupported. Dual initialization
and local cloning are supported as described below.

Initialization and clone build in private sibling staging directories and
publish without replacing existing destinations on macOS and Linux. A process
terminated before publication may leave a private staging directory. Remove
such a directory only after verifying no operation is using it. A failure after
publication or during the final directory sync can leave the published result
in place. Inspect the destination before retrying.

Short status and text diff have differential coverage against Git for the
listed forms. Plain status, log, commit and creation messages use native
presentation. Revision IDs are Patchwork IDs and cannot be used as Git object
IDs. Git pathspec magic, custom indexes, Git worktree environment overrides,
advanced diff formats, merge/rebase, and destructive checkout/reset forms are
unsupported. Branch names follow native naming restrictions. History is capped
at 10,000 revisions. Patchwork uses its native `.patchworkignore` rules.
Unsupported native forms are rejected before mutation.

## Dual local mode

| Request | Behavior |
| --- | --- |
| `status`, `diff`, `log`, branch listing | Supported Git-shaped forms delegate to Git |
| `add` | Git stages once; project the exact index, including `-p`, `-A`, `-u` and `--chmod=+x\|--chmod=-x` |
| `restore --staged`, `reset HEAD --` | Git unstages the selected paths; project the index without changing working files |
| `commit -m` / `--message` | Git commits once; project the actual resulting tree and parent |
| `init`, local `clone` | Create both stores in a new destination; quiet and default destination forms supported |
| `push [remote] [current-branch]` | Publish the pinned current branch to configured destinations |
| `fetch [remote]` | Fetch the configured branch into private Git and Patchwork observation refs |
| `pull [--ff-only] [remote] [current-branch]` | Fast-forward matching linear histories from a clean tracked worktree and index |
| Other operations | Rejected before execution |

Dual mode requires an explicit bootstrap for existing repositories. It uses Git
authority and a durable local journal. Recovery inspects the Git result and
never repeats a write. An interrupted commit with an unrecorded outcome
requires explicit acceptance of the observed HEAD. See the README for recovery
commands and restrictions.

Fetch and pull require explicit `git.remote` and `patchwork.peer` mappings.
Push requires the mapping for each selected destination. With Patchwork-only
publication, the peer name also serves as the Git-shaped remote name when
`git.remote` is absent.
Push also accepts `HEAD`, `HEAD:refs/heads/<current-branch>` and equivalent
same-branch refspecs. Force, wildcard, deletion and alternate-branch refspecs
are unsupported. Pull supports up to 256 linear commits and requires matching
Git and Patchwork identities. Fetch does not move the active branch or thread.
Merge commits, divergence and unknown mappings require manual reconciliation.
