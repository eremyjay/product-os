#!/usr/bin/env bash
# Run the standalone consumer contract and expected feature conflicts.
set -euo pipefail
server_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
fixture="$server_dir/tests/fixtures/backend-contract/Cargo.toml"
logs="$(mktemp -d "${TMPDIR:-/tmp}/product-os-contract.XXXXXX")"
echo "Contract logs: $logs"
for backend in flow axum; do
  cargo test --release --locked --manifest-path "$fixture" --no-default-features --features "$backend,portable_extractors" >"$logs/$backend.log" 2>&1 || {
    tail -80 "$logs/$backend.log"
    exit 1
  }
  echo "$backend contract passed"
done
for features in flow,axum flow,legacy-debug; do
  name="${features//,/-}"
  if cargo check --release --locked --manifest-path "$fixture" --no-default-features --features "$features" >"$logs/$name.log" 2>&1; then
    echo "Unexpected success: $features" >&2
    exit 1
  fi
  if ! grep -Fq "Both 'framework_axum' and 'framework_flow'" "$logs/$name.log"; then
    tail -80 "$logs/$name.log"
    exit 1
  fi
  echo "$features rejected as expected"
done
if cargo check --release --locked --manifest-path "$fixture" --no-default-features >"$logs/no-backend.log" 2>&1; then
  echo "Unexpected success without a backend" >&2
  exit 1
fi
if ! grep -Fq "At least one framework feature must be enabled" "$logs/no-backend.log"; then
  tail -80 "$logs/no-backend.log"
  exit 1
fi
echo "Missing backend rejected as expected"

# Root-level Axum exports require an explicit legacy API selection.
if cargo check --release --locked --manifest-path "$fixture" --no-default-features \
  --features axum,probe-legacy-exports --bin legacy-export-probe >"$logs/legacy-private.log" 2>&1; then
  echo "Unexpected public Axum root exports without legacy-api" >&2
  exit 1
fi
if ! grep -Fq 'struct `Path` is private' "$logs/legacy-private.log"; then
  tail -80 "$logs/legacy-private.log"
  exit 1
fi
if ! grep -Fq 'no method named `add_backend_get`' "$logs/legacy-private.log"; then
  tail -80 "$logs/legacy-private.log"
  exit 1
fi
cargo check --release --locked --manifest-path "$fixture" --no-default-features \
  --features axum,probe-legacy-exports,legacy-api --bin legacy-export-probe >"$logs/legacy-enabled.log" 2>&1 || {
  tail -80 "$logs/legacy-enabled.log"
  exit 1
}
echo "Legacy Axum exports require explicit opt-in"
