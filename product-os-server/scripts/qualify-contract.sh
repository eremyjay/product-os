#!/usr/bin/env bash
# Exercise the portable contract with separate Tower and Axum profiles.
set -euo pipefail
server_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
fixture="$server_dir/tests/fixtures/backend-contract/Cargo.toml"
logs="$(mktemp -d "${TMPDIR:-/tmp}/product-os-contract.XXXXXX")"
echo "Contract logs: $logs"
for backend in tower axum; do
  cargo test --release --locked --manifest-path "$fixture" --no-default-features \
    --features "$backend,portable_extractors" >"$logs/$backend.log" 2>&1 || {
      tail -80 "$logs/$backend.log"; exit 1;
    }
  echo "$backend contract passed"
done
for features in tower,axum none; do
  if [[ "$features" == none ]]; then
    cargo check --release --locked --manifest-path "$fixture" --no-default-features >"$logs/$features.log" 2>&1 && {
      echo "Unexpected success: $features" >&2; exit 1;
    }
  else
    cargo check --release --locked --manifest-path "$fixture" --no-default-features \
      --features "$features" >"$logs/$features.log" 2>&1 && {
      echo "Unexpected success: $features" >&2; exit 1;
    }
  fi
  if ! grep -Eq "Choose either 'framework-flow' or 'framework-axum'|Enable exactly one framework feature" "$logs/$features.log"; then
    tail -80 "$logs/$features.log"; exit 1
  fi
  echo "$features rejected as expected"
done
