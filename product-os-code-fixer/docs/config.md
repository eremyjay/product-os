# Config reference

Config is loaded from `code-fixer.toml` or `.code-fixer.toml` in the crate root, or from the path given by `--config`. Environment variables `CODE_FIXER_*` override file settings.

## Top-level keys

| Key | Type | Description |
|-----|------|-------------|
| `path` | path | Crate/workspace root (overridden by `--path` and `CODE_FIXER_PATH`) |
| `mode` | string | `report` \| `suggest` \| `apply` |
| `exclude` | array of string | Paths/globs to exclude from scanning (e.g. `target/`, `out/`) |
| `output` | section | See [Output](#output) |
| `stub` | section | See [Stub](#stub) |
| `sandbox` | section | See [Sandbox](#sandbox) |
| `checkers` | section | See [Checkers](#checkers) |
| `baseline_path` | path | Path to baseline JSON file |
| `cache_dir` | path | Cache directory for checker outputs (default: `$XDG_CACHE_HOME/product-os-code-fixer` or temp). Use `--no-cache` to bypass. |
| `llm` | section | See [LLM](llm.md) (when feature `llm` enabled) |

### Cache staleness

Cache keys are based on checker id, crate path, exclude list, and source file mtimes/sizes. They do **not** include tool versions (e.g. `cargo clippy --version`). After upgrading a tool (e.g. Clippy or rustfmt), cached results for that checker may be stale until you run with `--no-cache` or until source files change.

## Output

| Key | Type | Description |
|-----|------|-------------|
| `format` | string | `human` \| `json` \| `sarif` |
| `fail_on` | string | `error` \| `warning` \| `info` \| `none` |

## Stub

| Key | Type | Description |
|-----|------|-------------|
| `severity` | string | `error` \| `warning` \| `info` |
| `scan-comments` | bool | Scan for `// TODO`, `// FIXME`, `// STUB` |

## Sandbox

| Key | Type | Description |
|-----|------|-------------|
| `enabled` | bool | Use sandbox for subprocesses (when feature `sandbox` enabled) |
| `config-file` | path | Path to sandbox config (TOML/YAML/JSON) |

## Checkers

| Key | Type | Description |
|-----|------|-------------|
| `parallel` | bool | Run read-only checkers in parallel |
| `enable` | array of string | Only run these checkers (e.g. `["stub", "clippy"]`); default: all enabled by feature |
| `scripts` | array | Script entries: `{ path, args? }` |
| `custom_tools` | array | Custom tool entries: `{ command, args?, output_parser?, pattern? }` |

## Environment variables

- `CODE_FIXER_PATH` — Override path to crate root
- `CODE_FIXER_MODE` — Override mode
- `CODE_FIXER_EXCLUDE` — Comma-separated exclude list
- `CODE_FIXER_STUB_SEVERITY` — Override stub severity
- `CODE_FIXER_STUB_SCAN_COMMENTS` — `1` / `true` / `yes` to enable
- `CODE_FIXER_SANDBOX_ENABLED` — `1` / `true` / `yes` to enable sandbox
- `CODE_FIXER_SANDBOX_CONFIG_FILE` — Path to sandbox config
- `CODE_FIXER_PARALLEL` — `1` / `true` / `yes` to run checkers in parallel
- `CODE_FIXER_BASELINE` — Path to baseline file
- `CODE_FIXER_CACHE_DIR` — Cache directory

CLI `--no-sandbox` overrides sandbox enabled.
