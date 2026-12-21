#!/usr/bin/env bash
set -euo pipefail

fuzz_seconds="${FUZZ_SECONDS:-60}"
fuzz_toolchain="${FUZZ_TOOLCHAIN:-nightly}"
fuzz_sanitizer="${FUZZ_SANITIZER:-address}"
targets=(route_path headers multipart body_limit)
backends=(framework_flow framework_axum)

for backend in "${backends[@]}"; do
  for target in "${targets[@]}"; do
    printf 'Fuzzing %s with %s for %s seconds\n' "${target}" "${backend}" "${fuzz_seconds}"
    cargo "+${fuzz_toolchain}" fuzz run -O --sanitizer "${fuzz_sanitizer}" "${target}" \
      --fuzz-dir "$(cd "$(dirname "$0")/.." && pwd)" \
      --codegen-units "${FUZZ_CODEGEN_UNITS:-16}" \
      --no-default-features --features "${backend}" -- \
      "-max_total_time=${fuzz_seconds}" -max_len=65536 -print_final_stats=1
  done
done
