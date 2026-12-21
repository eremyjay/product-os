# Changelog

## 0.0.5

- Share route storage across snapshots and optimize method lookup and buffer pools.
- Add optional `compiled-routes` and `borrowed-captures` features.
- Make `PathParams` fields private. Use `iter()`, `get()`, `to_vec()` or `PathParams::from(pairs)`.
- Preserve braced wildcard routes during normalization.
