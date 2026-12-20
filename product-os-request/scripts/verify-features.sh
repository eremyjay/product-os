#!/usr/bin/env bash
# Verify the supported feature combinations on the current host.
set -euo pipefail
cd "$(dirname "$0")/.."

run_tests=false
if [[ "${1:-}" == "--tests" ]]; then
    run_tests=true
elif [[ $# -ne 0 ]]; then
    echo "Usage: $0 [--tests]" >&2
    exit 2
fi

features=(
    "" uri method response request "request,form" "request,json"
    method_std response_std request_std "request_std,form" std_base
    std_hyper std_hyper_full "std_hyper_full,json,form"
    "std_hyper_full,stream_hyper" "std_hyper_full,distributed-tracing"
    http_client blocking_client system_proxy classical_tls mailbox_public_acme_tls
    websocket sse "sse,websocket,std_hyper_full,distributed-tracing"
    "websocket,distributed-tracing,classical_tls,mailbox_public_acme_tls"
    "http_client,hyper_cookies,hyper_compression,distributed-tracing,classical_tls,system_proxy"
    http3 "http3,http_client" "http3,websocket,sse,std_hyper_full,blocking_client,system_proxy,classical_tls,mailbox_public_acme_tls,distributed-tracing"
)
for feature in "${features[@]}"; do
    echo "Checking release features: ${feature:-<none>}"
    args=(check --release --locked --no-default-features)
    if [[ -n "$feature" ]]; then args+=(--features "$feature"); fi
    cargo "${args[@]}"
done

cargo fmt --check
cargo clippy --release --locked --all-features --all-targets

tree_file=$(mktemp)
trap 'rm -f "$tree_file"' EXIT
cargo tree --locked --all-features --edges normal,build,dev --prefix none > "$tree_file"
if grep -q '^reqwest v' "$tree_file"; then
    echo "Unexpected reqwest dependency in the host feature graph" >&2
    exit 1
fi

if "$run_tests"; then
    cargo test --release --locked --no-default-features --features request,form --test alloc_feature_contract
    # Includes local loopback tests.
    cargo test --release --locked --all-features -- --include-ignored
fi
