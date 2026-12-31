#!/usr/bin/env bash
# Run from any directory. Set CARGO_NET_OFFLINE=true to use the local cache.
set -euo pipefail
server_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
router_dir="$server_dir/../product-os-router"
flow_dir="$server_dir/../product-os-flow"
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
  run standalone-flow-tree cargo tree --locked --edges normal,build --features ws,distributed-tracing
  if grep -Eq 'product-os-(router|routing|server) v' "$logs/standalone-flow-tree.log"; then
    echo "Standalone Flow depends on router or server" >&2; exit 1
  fi
  if grep -Eq '(^|[[:space:]])tower(-service|-layer|-http)? v' "$logs/standalone-flow-tree.log"; then
    echo "Default standalone Flow graph contains Tower" >&2; exit 1
  fi
  run standalone-flow-pathway-tests cargo test --release --locked --no-default-features \
    --features std,simd-json,pathway,ws,distributed-tracing,sse,cors,csrf,compression,extract_headers,multipart,validation --tests
  run standalone-flow-tower-tests cargo test --release --locked --no-default-features \
    --features std,simd-json,tower-compat,ws,distributed-tracing,sse,tower-cors,tower-csrf,tower-compression,extract_headers,multipart,validation --tests
)
features="core,executor_tokio,extract_headers,multipart,sse,ws,tls,http3,dual_server,cspolicy"
for backend in pathway tower axum; do
  if [[ "$backend" == pathway ]]; then
    selection="framework-flow,pathway-service"
    integration_selection="framework_flow,pathway-service"
    profile_features="controller_framework_flow,oidc,authentication,content,service_handler,cors,csrf,compression"
    e2e_test="pathway_service_e2e"
    e2e_features="ws,sse,tls,cors,csrf,compression"
  elif [[ "$backend" == tower ]]; then
    selection="framework-flow,tower-service"
    integration_selection="framework_flow,tower-service"
    profile_features="controller_framework_flow,oidc,authentication,content,service_handler,tower-cors,tower-csrf,tower-compression,tower-middleware"
    e2e_test="tower_service_e2e"
    e2e_features="ws,sse,tower-cors,tower-compression,tls,tower-csrf"
  else
    selection="framework-axum"
    integration_selection="framework_axum"
    e2e_test="framework_axum_e2e"
    profile_features="controller_framework_axum,oidc,authentication,content,service_handler,tower-cors,tower-csrf,tower-compression,tower-middleware,serverless-vercel"
    e2e_features="ws,sse,tower-cors,tower-compression,tls,tower-csrf"
  fi
  (
    cd "$server_dir"
    run "$backend-server-check" cargo check --release --locked --lib --no-default-features --features "$selection,$features,$profile_features"
    run "$backend-server-tree" cargo tree --locked --edges normal,build --no-default-features --features "$selection,$features,$profile_features"
    if [[ "$backend" != axum ]] && grep -Eq '(^|[[:space:]])axum(-core|-extra|-macros|-csrf)? v' "$logs/$backend-server-tree.log"; then
      echo "Pure Flow production graph contains Axum" >&2
      exit 1
    fi
    if [[ "$backend" == pathway ]]; then
      run "$backend-server-e2e" cargo test --release --locked --no-default-features \
        --features "$selection,core,executor_tokio,$e2e_features" --test "$e2e_test"
    else
      run "$backend-server-e2e" cargo test --release --locked --no-default-features \
        --features "$selection,core,executor_tokio,$e2e_features" \
        --test "$e2e_test" --test flow_security_regression --test security_policy_contract
    fi
    run "$backend-sqlite-integrations" cargo test --release --locked --no-default-features \
      --features "$selection,core,executor_tokio,oidc,service_handler,sqlite_store" \
      --test diagnostic_oidc --test diagnostic_service_handler
    run "$backend-content" cargo test --release --locked --no-default-features \
      --features "$selection,core,executor_tokio,content,sqlite_store" --test diagnostic_content
    # The HTTP/3 test client needs its own opt-in client features.
    run "$backend-http3" cargo test --release --locked --no-default-features \
      --features "$selection,core,executor_tokio,http3,ws,dual_server,product-os-request/http3,product-os-request/classical_tls" \
      --test http3 -- --test-threads=1
    if [[ "$backend" == axum ]]; then
      run "$backend-serverless" cargo test --release --locked --no-default-features \
        --features "$selection,core,executor_tokio,serverless-vercel,tower-csrf" --lib serverless::tests
    fi
  )
  (
    cd "$router_dir"
    if [[ "$backend" == pathway ]]; then
      run pathway-router-tree cargo tree --locked --edges normal,build --no-default-features \
        --features "$selection,sse"
      if grep -Eq '(^|[[:space:]])tower(-service|-layer|-http)? v' "$logs/pathway-router-tree.log"; then
        echo "Pathway router backend graph contains a Tower dependency" >&2
        exit 1
      fi
    fi
    run "$backend-router-contract" cargo test --release --locked --no-default-features \
      --features "$selection,sse" --test shared_backend_contract
    if [[ "$backend" == pathway ]]; then
      run flow-router-pathway-facade cargo test --release --locked --no-default-features \
        --features framework-flow,pathway-service --test pathway_facade
    fi
    if [[ "$backend" == pathway ]]; then
      run pathway-router-csrf cargo test --release --locked --no-default-features \
        --features "$selection,csrf" --test pathway_csrf_enforcement
    else
      run "$backend-csrf-contract" cargo test --release --locked --no-default-features \
        --features "$selection,tower-csrf" --test tower_csrf_contract
    fi
  )
  (
    cd "$auth_dir"
    run "$backend-authentication" env CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$server_dir/target}" \
      cargo test --release --locked --no-default-features \
      --features "$integration_selection,capabilities_integration,sqlite_relational_store" --test public_route_tests
  )
done
(
  cd "$router_dir"
  run tower-router-service cargo test --release --locked --no-default-features \
    --features framework-flow,tower-service --test tower_service_contract
)
(
  cd "$server_dir"
  run default-server-tree cargo tree --locked --edges normal,build
  if grep -Eq '(^|[[:space:]])axum(-core|-extra|-macros|-csrf)? v' "$logs/default-server-tree.log"; then
    echo "Default server graph contains Axum" >&2
    exit 1
  fi
  if cargo check --release --locked --no-default-features --features framework-flow,framework-axum >"$logs/conflict.log" 2>&1; then
    echo "Conflicting backends unexpectedly compiled" >&2
    exit 1
  fi
  grep -q "Choose either 'framework-flow' or 'framework-axum'" "$logs/conflict.log"
)
echo "Backend checks passed. External integration, interoperability and performance qualification remain separate."
