# crate-with-issues

Fixture crate for code-fixer tests. Contains intentional issues so that stub detector and (in later phases) other checkers have something to find.

**Intentional issues:**

- `src/lib.rs` line ~12: `todo!("not implemented")`
- `src/lib.rs` line ~16: `unimplemented!()`
- `src/lib.rs` line ~18: `// FIXME: remove before release`

Run from code-fixer crate root:

```bash
cargo run --release -p product-os-code-fixer -- --path tests/fixtures/crate-with-issues --format human
```

Expect at least 3 stub findings (todo, unimplemented, FIXME comment).
