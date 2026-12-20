#!/usr/bin/env bash
# Common mobile-native archive audit for Product OS voice runners.
#
# Usage: audit-mobile-static-archive.sh /absolute/or/relative/libfoo.a [runner-name]
#
# A runner may link documented OS libraries, but must not dynamically load
# executable code, start a process, or expose server/listener behavior. This
# makes the check reusable by any Product OS app before it packages an archive.
set -euo pipefail

ARCHIVE="${1:?usage: $0 <static-archive> [runner-name]}"
RUNNER_NAME="${2:-native voice runner}"

if [[ ! -f "$ARCHIVE" ]]; then
  echo "$RUNNER_NAME audit failed: archive does not exist: $ARCHIVE" >&2
  exit 2
fi

# Match symbols as complete tokens rather than prefixing an alternative with
# an underscore: the previous expression accidentally required three leading
# underscores for `__kmpc_*`, allowing an Android OpenMP dependency through.
FORBIDDEN="$(nm -u "$ARCHIVE" 2>/dev/null | rg '(_?(dlopen|dlsym|socket|listen|accept|bind|fork|popen|system)|__kmpc_[[:alnum:]_]+|omp_(get|set|in)_[[:alnum:]_]+)$' || true)"
if [[ -n "$FORBIDDEN" ]]; then
  echo "$RUNNER_NAME audit failed: archive contains forbidden dynamic loading, listener, process, or OpenMP runtime symbols:" >&2
  echo "$FORBIDDEN" >&2
  exit 1
fi

echo "$RUNNER_NAME archive audit passed: $ARCHIVE"
