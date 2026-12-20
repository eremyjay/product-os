# CI and pre-commit

Use code-fixer in CI to fail on findings and optionally upload reports (e.g. SARIF for GitHub Code Scanning).

## Exit codes

| Code | Meaning |
|------|---------|
| 0 | No findings at or above `--fail-on` severity (and no tool error) |
| 1 | At least one finding at or above `--fail-on`, or a checker/tool error |
| 2 | Invalid CLI args or config (e.g. path is not a crate root) |

## CLI flags for CI

- `--fail-on warning` — Fail if any warning or error (default: `--fail-on error`)
- `--fail-on none` — Never fail on findings (only on tool/config errors)
- `--output-file report.sarif` — Write report to a file (e.g. for upload)
- `--no-sandbox` — Recommended in CI (no interactive sandbox)
- `--format sarif` — For GitHub Code Scanning or other SARIF consumers

## GitHub Actions

An example workflow is in [docs/examples/github-actions.yml](examples/github-actions.yml). Copy it to `.github/workflows/code-fixer.yml` or adapt the job below.

Example job that runs code-fixer and fails on warnings:

```yaml
jobs:
  code-fixer:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
        with:
          components: clippy, rustfmt
      - run: cargo install cargo-audit
      - run: cargo build -p product-os-code-fixer --release
      - run: ./target/release/code-fixer --path . --no-sandbox --fail-on warning --format human
```

With SARIF output and optional upload for Code Scanning:

```yaml
      - run: ./target/release/code-fixer --path . --no-sandbox --fail-on warning --format sarif --output-file report.sarif
      - uses: github/codeql-action/upload-sarif@v3
        if: always()
        with:
          sarif_file: report.sarif
```

## GitLab CI

```yaml
code-fixer:
  image: rust:latest
  script:
    - cargo install cargo-audit
    - cargo build -p product-os-code-fixer --release
    - ./target/release/code-fixer --path . --no-sandbox --fail-on warning
```

## Pre-commit

One-liner to run code-fixer and fail if there are findings:

```bash
code-fixer --path . --no-sandbox --fail-on warning && echo "OK"
```

Pre-commit hook example (`.git/hooks/pre-commit` or via [pre-commit](https://pre-commit.com/)):

```bash
#!/bin/sh
exec code-fixer --path . --no-sandbox --fail-on warning
```

## Remediation URLs

Human and JSON reports can include `remediation_url` for findings (e.g. Clippy lint docs). SARIF puts them in result properties. Use these in CI UX to link from findings to fix instructions.
