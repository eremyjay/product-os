#!/usr/bin/env bash
# Exercise the server integration contract with each backend.
set -euo pipefail
server_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
manifest="$server_dir/Cargo.toml"
for backend in framework_flow framework_axum; do
  features="$backend,core,executor_tokio,ws,sse,csrf,cors,compression,middleware,form,multipart,validation,extract_headers"
  if [[ "$backend" == framework_axum ]]; then
    features="$features,product-os-router/extract_headers_axum"
  fi
  cargo test --release --locked --manifest-path "$manifest" --no-default-features --features "$features" --test backend_contract
done

logs="$(mktemp -d "${TMPDIR:-/tmp}/product-os-backends.XXXXXX")"
trap 'rm -rf "$logs"' EXIT
router="$server_dir/../product-os-router/Cargo.toml"
for features in none framework_flow,framework_axum; do
  args=()
  if [[ "$features" != none ]]; then args=(--features "$features"); fi
  if cargo check --release --locked --manifest-path "$router" --no-default-features "${args[@]}" >"$logs/check.log" 2>&1; then
    echo "Unexpected success: $features" >&2; exit 1
  fi
  if ! grep -Eq "Both 'framework_axum' and 'framework_flow'|At least one framework feature must be enabled" "$logs/check.log"; then
    tail -80 "$logs/check.log"; exit 1
  fi
done
