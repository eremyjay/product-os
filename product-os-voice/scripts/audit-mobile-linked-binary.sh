#!/usr/bin/env bash
# Audit a final mobile Mach-O/ELF executable or framework binary.
#
# Unlike a Rust staticlib, a final linked binary has dead-stripped generic Rust
# runtime members. This is the authoritative gate for process, listener, and
# runtime-loading APIs that could actually ship in a mobile app.
set -euo pipefail

BINARY="${1:?usage: $0 <linked-binary> [name]}"
NAME="${2:-mobile binary}"

if [[ ! -f "$BINARY" ]]; then
  echo "$NAME audit failed: binary does not exist: $BINARY" >&2
  exit 2
fi

# `nm -u` is supported by Apple nm and LLVM/GNU nm for the target binaries
# produced by the host mobile builds. Match whole final fields so symbol-name
# substrings cannot produce false failures.
FORBIDDEN="$(nm -u "$BINARY" 2>/dev/null | awk '$NF ~ /^_?(dlopen|dlsym|socket|listen|accept|bind|fork|popen|system|__kmpc_[[:alnum:]_]+|omp_(get|set|in)_[[:alnum:]_]+)$/ {print}' || true)"
if [[ -n "$FORBIDDEN" ]]; then
  echo "$NAME audit failed: linked binary references prohibited loader, listener, process, or OpenMP runtime symbols:" >&2
  echo "$FORBIDDEN" >&2
  exit 1
fi

echo "$NAME linked-binary audit passed: $BINARY"
