# Product OS : Code Fixer

[![Crates.io](https://img.shields.io/crates/v/product-os-code-fixer)](https://crates.io/crates/product-os-code-fixer)
[![Documentation](https://docs.rs/product-os-code-fixer/badge.svg)](https://docs.rs/product-os-code-fixer)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-code-fixer)

CLI to scan Rust crates for stubs and code-quality findings; report or suggest fixes.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `audit` | yes | Runs `cargo audit` and reports advisory findings. |
| `clippy` | yes | Runs Clippy and reports lint findings. |
| `custom_tools` | no | Enables configured, allowlisted custom checker commands. |
| `dependency_checkers` | no | Runs `cargo outdated` and `cargo udeps`. |
| `edition` | no | Checks Rust edition compatibility. |
| `llm` | no | Enables: reqwest |
| `rustfmt` | yes | Checks Rust formatting and can report or apply formatting fixes. |
| `sandbox` | yes | Enables: product-os-model-sandbox |
| `scripts` | no | Enables configured script checks. |
| `secrets_scan` | no | Scans source for common secret patterns. |
| `tests_checker` | no | Runs Cargo tests and reports failed tests. |
| `watch` | no | Enables: notify |

**`default` features:** `clippy`, `rustfmt`, `audit`, `sandbox`


## Installation

```toml
[dependencies]
product-os-code-fixer = "0.0.5"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Binaries

- `code-fixer` — run with `cargo run --release --bin code-fixer` from `product-os-code-fixer`

## Documentation

Full API documentation is available at [docs.rs/product-os-code-fixer](https://docs.rs/product-os-code-fixer).

## Overview

Product OS : Code Fixer is a CLI that scans Rust crates for stubs, code-quality issues, and fixable problems. It reports findings in human, JSON, SARIF, or structured suggestions format, and can suggest or apply fixes (e.g. `cargo fmt`, `cargo clippy --release --fix`). When a checker fails (e.g. rustfmt, tests, edition), the report includes the command output so you can see exactly what failed.


## Features

- **Stub and comment scan**: Detect `todo!()`, `unimplemented!()`, `unreachable!()`, and `// TODO`, `// FIXME`, `// STUB` in `.rs` files.
- **Clippy**: Run `cargo clippy --release` and map lints to findings with remediation URLs.
- **Rustfmt**: Check formatting with `cargo fmt -- --check`; apply with `cargo fmt`.
- **Audit**: Map `cargo audit` vulnerabilities to findings.
- **Failure details**: Findings from subprocess checkers (rustfmt, tests, edition) include a snippet of command output so you see what failed, not just that it failed.
- **Modes**: Report only, suggest (with fix commands), or apply (interactive or `--apply`).
- **Output formats**: Human-readable, JSON, SARIF 2.1.0, and structured suggestions for editors/IDEs.
- **Baseline**: Suppress known findings via a baseline file; only new findings affect exit code.
- **Optional**: Scripts, custom tools, tests checker, dependency checkers, secrets scan, edition checker, LLM analysis, watch mode, sandbox.

## Installation

From the workspace (this repo):

```bash
cargo build -p product-os-code-fixer --release
```

Or from the crate directory:

```bash
cd product-os-code-fixer && cargo install --path .
```

The binary is named `code-fixer`.

## Quick start

Run from the crate root (directory containing `Cargo.toml`):

```bash
code-fixer --path . --mode report --format human
```

This runs enabled checkers (stub, clippy, rustfmt, audit by default) and prints one finding per line. Use `--format json` to get machine-readable output including an `output` field for command output when a checker fails.

## Options

| Option | Description | Default |
|--------|-------------|---------|
| `--path`, `-p` | Path to the crate or workspace root | `.` |
| `--config` | Path to config file | `./code-fixer.toml` or `./.code-fixer.toml` if present |
| `--mode` | `report` \| `suggest` \| `apply` | `report` |
| `--format` | `human` \| `json` \| `sarif` \| `suggestions-json` | `human` |
| `--fail-on` | Exit with code 1 if any finding has this severity or higher: `error` \| `warning` \| `info` \| `none` | `error` |
| `--output-file` | Write report to this file instead of stdout (parent dirs created if needed) | (stdout) |
| `--no-sandbox` | Disable sandbox; run subprocess commands (e.g. cargo, clippy) with plain `std::process` | (sandbox when feature enabled) |
| `--dry-run` | In apply mode: print what would run (cargo fmt, cargo clippy --release --fix) but do not run | `false` |
| `--apply` | In apply mode: apply fixes without prompting | `false` |
| `--update-baseline` | Write current findings to baseline file (then exit 0) | `false` |
| `--changed-since` | Report only findings in files changed since ref (e.g. `HEAD`) | (none) |
| `--unified-diff` | In suggest mode: output a unified diff (patch) instead of report | `false` |
| `--no-cache` | Disable cache; re-run all checkers | `false` |
| `--watch` | Watch crate for file changes and re-run (requires feature `watch`) | `false` |

## Modes

- **report** (default): List all findings (stub, clippy, rustfmt, audit, etc.). When a checker runs a command that fails, the finding includes the command output (e.g. rustfmt diff, test failure log, edition fix output).
- **suggest**: Same as report, plus print suggestion lines (e.g. "run: cargo clippy --release --fix").
- **apply**: After report, if there are fixable findings (rustfmt, clippy), prompt to apply. Fix order: **rustfmt** then **clippy**. Use `--apply` to skip the prompt; use `--dry-run` to only print the commands that would run.

## Checkers (default features)

By default the following checkers are enabled (build with `default` features):

- **stub**: In-process scan for `todo!()`, `unimplemented!()`, `unreachable!()`, and `// TODO`, `// FIXME`, `// STUB`.
- **clippy**: `cargo clippy --release --message-format=json`; findings include remediation URLs to the Clippy lint docs.
- **rustfmt**: `cargo fmt -- --check`; when formatting fails, the finding includes the diff or file list from the command output; apply with `cargo fmt`.
- **audit**: `cargo audit --json`; maps vulnerabilities to findings (no apply; suggest "update dependencies").

Config: `[checkers]` with `parallel = true` to run read-only checkers in parallel; `enable = ["stub", "clippy"]` to run only those.

## Optional checkers

Enable with `--features scripts`, etc., and list in `checkers.enable`:

- **scripts** (`scripts`): Run config-defined scripts; stdout parsed as `path:line: message`. Config: `[checkers.scripts]` list of `{ path, args? }`.
- **custom_tools** (`custom_tools`): Run allowlisted commands from config; parsers: `line` (path:line: msg), `regex`, `json`. Config: `[checkers.custom_tools]` list of `{ command, args?, output_parser?, pattern? }`.
- **tests** (`tests_checker`): `cargo test --release --no-fail-fast`; map failures to findings (category `test`). When tests fail without a parsed location, the finding includes the test output so you can see which test failed and why.
- **dependency_checkers** (`dependency_checkers`): `cargo outdated`, `cargo udeps`; findings for outdated/unused deps (category `deps`).
- **secrets_scan** (`secrets_scan`): In-process scan for common secret patterns (API keys, passwords, bearer tokens); category `secrets`.
- **edition** (`edition`): `cargo fix --edition --dry-run`; migration hints (category `edition`). When changes are reported, the finding includes the command output.

## LLM, cache, watch, and structured suggestions

- **LLM** (feature `llm`): Send code context to OpenAI, Anthropic, Ollama, or vLLM; parse response into findings (category `llm`). Config: `[llm]` with `provider`, `model`, `base_url` (optional), `api_key_env` (env var for API key). See [docs/llm.md](https://github.com/eremyjay/product-os/blob/main/product-os-code-fixer/docs/llm.md).
- **Cache**: Checker outputs are cached by (checker id, crate path, source hash). Use `--no-cache` to disable. Config: `cache_dir` or env `CODE_FIXER_CACHE_DIR`; default is `$XDG_CACHE_HOME/product-os-code-fixer` or `$TMP/product-os-code-fixer`.
- **Watch** (feature `watch`): `--watch` watches the crate path and re-runs the pipeline after a short debounce (500 ms) on file changes.
- **Structured suggestions**: `--format suggestions-json` emits a JSON array of `{ path, range: { start_line, end_line?, start_col?, end_col? }, replacement_text?, description, command? }` for IDE/editor consumption.

## SARIF output

Use `--format sarif --output-file report.sarif` for SARIF 2.1.0 output (e.g. GitHub Code Scanning). Remediation URLs and command output (when present) are included in result metadata.

## Baseline and suppressions

A baseline file (e.g. `code-fixer.baseline.json` at crate root, or `baseline_path` in config) stores fingerprints of accepted findings. Only findings *not* in the baseline count toward exit code 1. Use `--update-baseline` to overwrite the baseline with the current run's findings.

Baseline failures and watch lifecycle or filesystem notification failures are
reported through the stderr Log Trace hook. A failed baseline read treats all
findings as new. Watch event-stream failures are reported while the watcher
continues. Raw paths, baseline contents and notification error text are excluded
from structured diagnostics.

## Changed files (incremental)

`--changed-since <ref>` (e.g. `HEAD`, `main`) runs `git diff --name-only <ref>` and reports only findings in those files.

## Unified diff (suggest mode)

With `--unified-diff`, suggest mode writes a single unified diff (patch) to stdout or `--output-file`. Grouped by file; findings without replacement text appear as comment lines.

## Sandbox (optional feature)

Build with the `sandbox` feature to run subprocess-based checkers (Phase 3) inside [product-os-model-sandbox](https://github.com/eremyjay/product-os/tree/main/product-os-model-sandbox) for allowlisted commands (`cargo`, `rustfmt`, `clippy`). Without the feature, or with `--no-sandbox`, commands run via `std::process::Command`.

- **Config**: `sandbox.enabled` (bool), `sandbox.config_file` (path to sandbox TOML/YAML/JSON).
- **Env**: `CODE_FIXER_SANDBOX_ENABLED`, `CODE_FIXER_SANDBOX_CONFIG_FILE`.

```bash
cargo build --release -p product-os-code-fixer --features sandbox
cargo run --release -p product-os-code-fixer -- --no-sandbox --path .   # force no sandbox
```

## Config file and environment

- **Config file**: Place `code-fixer.toml` or `.code-fixer.toml` in the crate root. Use `--config /path/to/file` to override.
- **Environment**: Override with `CODE_FIXER_*` (e.g. `CODE_FIXER_PATH`, `CODE_FIXER_MODE`, `CODE_FIXER_EXCLUDE`, `CODE_FIXER_STUB_SEVERITY`, `CODE_FIXER_STUB_SCAN_COMMENTS`).

Example `code-fixer.toml`:

```toml
exclude = ["target/", "out/", "vendor/"]

[stub]
severity = "warning"
scan-comments = true

[sandbox]
enabled = true
config-file = "path/to/sandbox.toml"   # optional

[checkers]
parallel = false
enable = ["stub", "clippy", "rustfmt", "audit"]   # optional; default: all enabled
# scripts = [{ path = "scripts/lint.sh", args = [] }]
# custom_tools = [{ command = "cargo", args = ["udeps"], output_parser = "line" }]

baseline_path = "code-fixer.baseline.json"   # optional
```

## Exclude

Paths matching `exclude` (globs or path prefixes) are not scanned. Default excludes include `target/` and `out/`.

## Output file

Use `--output-file out.json` to write the report to a file. Parent directories are created if they do not exist.

## Exit codes

- **0** — No findings at or above `--fail-on` severity (and no tool error).
- **1** — At least one finding at or above `--fail-on`, or a checker/tool error.
- **2** — Invalid CLI args or config (e.g. path is not a crate root).

Example: with `--fail-on warning`, if any warning or error finding exists, the process exits with code 1. With `--fail-on error`, only error-level findings cause exit 1.

## Guides

- [Config reference](https://github.com/eremyjay/product-os/blob/main/product-os-code-fixer/docs/config.md) — All config keys and env vars.
- [Checker reference](https://github.com/eremyjay/product-os/blob/main/product-os-code-fixer/docs/checkers.md) — Every checker, when to use, requirements.
- [LLM setup](https://github.com/eremyjay/product-os/blob/main/product-os-code-fixer/docs/llm.md) — Providers, env vars, base URL.
- [CI and pre-commit](https://github.com/eremyjay/product-os/blob/main/product-os-code-fixer/docs/ci.md) — GitHub Actions, pre-commit, exit codes.

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

### Operational diagnostics

The CLI installs a stderr tracing subscriber with or without the `sandbox`
feature. JSON, SARIF and other reports retain their stdout or output-file
channel. The default filter is `info`. Set `RUST_LOG=debug` to include
ordinary checker, cache and process outcomes.

Failures include reviewed reasons and explanations. Events can include finding
counts, elapsed time and crate-relative source locations. Raw paths, command
arguments, process output and report contents are excluded from structured
events. The sandbox hook also reports policy decisions and execution outcomes.

Cache failures allow the checker to run and preserve findings for the current
invocation. Report write failures return an error, including when writing a
unified diff. A successful write does not confirm downstream consumption.
