#!/usr/bin/env bash
# Exercise the checked-in router contracts for Pathway, Tower and Axum backends.
set -euo pipefail
server_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
router_dir="$server_dir/../product-os-router"
logs="$(mktemp -d "${TMPDIR:-/tmp}/product-os-contract.XXXXXX")"
echo "Contract logs: $logs"

run() {
  local name="$1"
  shift
  if ! "$@" >"$logs/$name.log" 2>&1; then
    tail -80 "$logs/$name.log" >&2
    return 1
  fi
  echo "$name passed"
}

run pathway-facade cargo test --release --locked --manifest-path "$router_dir/Cargo.toml" \
  --no-default-features --features framework-flow,pathway-service --test pathway_facade
run pathway-csrf cargo test --release --locked --manifest-path "$router_dir/Cargo.toml" \
  --no-default-features --features framework-flow,pathway-service,csrf --test pathway_csrf_enforcement

for backend in tower axum; do
  if [[ "$backend" == tower ]]; then
    selection="framework-flow,tower-service"
  else
    selection="framework-axum"
  fi
  run "$backend-shared-contract" cargo test --release --locked \
    --manifest-path "$router_dir/Cargo.toml" --no-default-features \
    --features "$selection,sse,tower-csrf" \
    --test shared_backend_contract --test tower_csrf_contract
done

for features in "framework-flow,framework-axum" none; do
  if [[ "$features" == none ]]; then
    log_file="$logs/none.log"
    if cargo check --release --locked --manifest-path "$router_dir/Cargo.toml" \
      --no-default-features >"$log_file" 2>&1; then
      echo "Unexpected success with no framework selected" >&2
      exit 1
    fi
    expected="Enable exactly one framework feature"
  else
    log_file="$logs/conflict.log"
    if cargo check --release --locked --manifest-path "$router_dir/Cargo.toml" \
      --no-default-features --features "$features" >"$log_file" 2>&1; then
      echo "Unexpected success with both frameworks selected" >&2
      exit 1
    fi
    expected="Choose either 'framework-flow' or 'framework-axum'"
  fi
  if ! grep -Fq "$expected" "$log_file"; then
    tail -80 "$log_file" >&2
    exit 1
  fi
  echo "$features rejected as expected"
done
