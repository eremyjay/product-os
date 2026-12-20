#!/usr/bin/env bash
# Run from any directory. Set CARGO_NET_OFFLINE=true to use the local cache.
set -euo pipefail
server_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
router_dir="$server_dir/../product-os-routing"
flow_dir="$server_dir/../product-os-flow"
core_dir="$server_dir/../product-os-server-core"
auth_dir="$server_dir/../product-os-authentication"
logs="$(mktemp -d "${TMPDIR:-/tmp}/product-os-backends.XXXXXX")"
echo "Qualification logs: $logs"

run() {
  local name="$1"
  shift
  echo "Running $name"
  if ! "$@" >"$logs/$name.log" 2>&1; then
    tail -n 60 "$logs/$name.log" >&2
    return 1
  fi
}

(
  cd "$flow_dir"
  run standalone-flow-tree cargo tree --locked --edges normal,build --features server,tls,ws
  if grep -Eq 'product-os-(router|routing|server) v' "$logs/standalone-flow-tree.log"; then
    echo "Standalone Flow depends on router or server" >&2; exit 1
  fi
  run standalone-flow-tests cargo test --release --locked --features server,tls,ws,sse,cors,csrf,compression,extract_headers,multipart,validation --tests
)
(
  cd "$core_dir"
  run server-core-tests cargo test --release --locked --all-features --lib
)

features="core,executor_tokio,controller,oidc,authentication,content,service_handler,csrf,extract_headers,multipart,compression,sse,ws,cors,tls,http3,serverless-vercel,dual_server,cspolicy,middleware"
for backend in framework_flow framework_axum; do
  (
    cd "$server_dir"
    run "$backend-server-check" cargo check --release --locked --lib --no-default-features --features "$backend,$features"
    run "$backend-server-tree" cargo tree --locked --edges normal,build --no-default-features --features "$backend,$features"
    if [[ "$backend" == framework_flow ]] && grep -Eq '(^|[[:space:]])axum(-core|-extra|-macros|-csrf)? v' "$logs/$backend-server-tree.log"; then
      echo "Pure Flow production graph contains Axum" >&2
      exit 1
    fi
    run "$backend-server-e2e" cargo test --release --locked --no-default-features \
      --features "$backend,core,executor_tokio,ws,sse,cors,compression,tls,csrf" \
      --test "${backend}_e2e" --test flow_security_regression --test security_policy_contract
    run "$backend-sqlite-integrations" cargo test --release --locked --no-default-features \
      --features "$backend,core,executor_tokio,oidc,service_handler,sqlite_store" \
      --test diagnostic_oidc --test diagnostic_service_handler
    run "$backend-content" cargo test --release --locked --no-default-features \
      --features "$backend,core,executor_tokio,content,sqlite_store" --test diagnostic_content
    # The HTTP/3 test client needs its own opt-in client features.
    run "$backend-http3" cargo test --release --locked --no-default-features \
      --features "$backend,core,executor_tokio,http3,ws,dual_server,product-os-request/http3,product-os-request/classical_tls" \
      --test http3 -- --test-threads=1
    run "$backend-serverless" cargo test --release --locked --no-default-features \
      --features "$backend,core,executor_tokio,serverless-vercel,csrf" --lib serverless::tests
  )
  (
    cd "$router_dir"
    run "$backend-router-contract" cargo test --release --locked --no-default-features \
      --features "$backend,sse" --test shared_backend_contract
    run "$backend-csrf-contract" cargo test --release --locked --no-default-features \
      --features "$backend,csrf" --test csrf_contract
  )
  (
    cd "$auth_dir"
    run "$backend-authentication" env CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$server_dir/target}" \
      cargo test --release --locked --no-default-features \
      --features "$backend,capabilities_integration,sqlite_relational_store" --test public_route_tests
  )
done
(
  cd "$server_dir"
  run default-server-tree cargo tree --locked --edges normal,build
  if grep -Eq '(^|[[:space:]])axum(-core|-extra|-macros|-csrf)? v' "$logs/default-server-tree.log"; then
    echo "Default server graph contains Axum" >&2
    exit 1
  fi
  if cargo check --release --locked --no-default-features --features framework_flow,framework_axum >"$logs/conflict.log" 2>&1; then
    echo "Conflicting backends unexpectedly compiled" >&2
    exit 1
  fi
  grep -q "Both 'framework_axum' and 'framework_flow'" "$logs/conflict.log"
)
echo "Backend checks passed. External integration, interoperability and performance qualification remain separate."
