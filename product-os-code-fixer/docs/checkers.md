# Checker reference

Every checker, when to use it, config, and requirements.

## Finding output (what failed)

When a subprocess checker fails, findings can include an **output** field with a snippet of the command’s stdout/stderr so you see what actually failed (e.g. rustfmt diff, failing test name and backtrace, edition fix output). In human format this appears as indented lines under the finding; in JSON it is the `output` property. Checkers that set it when appropriate: **rustfmt** (when no per-file “Diff in” lines are parsed), **tests** (when no thread/source line is parsed), **edition** (when no edition/migration line is parsed).

## Core checkers (default features)

| Checker | Category | When to use | Requirements |
|---------|----------|-------------|--------------|
| **stub** | `stub` | Find `todo!()`, `unimplemented!()`, `unreachable!()`, and comment stubs | None |
| **clippy** | `clippy` | Lints and style; can apply fixes | `cargo`, Rust toolchain |
| **rustfmt** | `rustfmt` | Format check; can apply with `cargo fmt` | `cargo`, `rustfmt` |
| **audit** | `audit` | Known vulnerabilities in dependencies | `cargo-audit` installed |

Config: `[checkers] enable = ["stub", "clippy", ...]` to limit which run.

## Phase 4 checkers (optional features)

| Checker | Feature | Category | Config | Requirements |
|---------|---------|----------|--------|--------------|
| **scripts** | `scripts` | (from script output) | `[checkers.scripts]` list of `{ path, args? }` | Scripts must output `path:line: message` |
| **custom_tools** | `custom_tools` | (from tool) | `[checkers.custom_tools]` list of `{ command, args?, output_parser?, pattern? }` | Commands allowlisted in config |
| **tests** | `tests_checker` | `test` | None | `cargo test` |
| **dependency_checkers** | `dependency_checkers` | `deps` | None | `cargo outdated`, `cargo udeps` (optional) |
| **secrets_scan** | `secrets_scan` | `secrets` | None | None (in-process) |
| **edition** | `edition` | `edition` | None | `cargo fix --edition` |

## Phase 5 checkers

| Checker | Feature | Category | Config | Requirements |
|---------|---------|----------|--------|--------------|
| **llm** | `llm` | `llm` | `[llm]` provider, model, base_url?, api_key_env? | API key in env; network for API calls | See [llm.md](llm.md) |

## Optional / future (documented only)

- **Deprecation / dead-code**: Run `cargo build` with `RUSTFLAGS="-W deprecated -W dead_code"` and parse warnings. Category `deprecation` or `dead_code`. Can be added as a small checker or via `custom_tools`.
- **Doc coverage**: Run `cargo doc` with `#![warn(missing_docs)]` or custom scan for public items without doc comments. Category `doc`. Implement if needed.

## Enabling checkers

- By default, all checkers whose **feature** is enabled at build time run (unless `checkers.enable` is set).
- Set `checkers.enable = ["stub", "clippy"]` to run only those.
- LLM runs only when feature `llm` is enabled **and** `[llm]` is present in config **and** `llm` is in `checkers.enable` (or enable is unset).
