#!/usr/bin/env bash
# Split or assemble product-os-browser socket BrowserClient impl chunks.
#
#   ./scripts/sync-browser-client.sh extract   # browser_client.rs -> browser_client_src/*.rs
#   ./scripts/sync-browser-client.sh assemble  # browser_client_src/*.rs -> browser_client.rs
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SOCKET="$ROOT/src/client/socket"
SRC="$SOCKET/browser_client.rs"
CHUNK_DIR="$SOCKET/browser_client_src"

usage() {
  echo "Usage: $(basename "$0") extract|assemble" >&2
  exit 2
}

assemble() {
  if [[ ! -d "$CHUNK_DIR" ]] || ! compgen -G "$CHUNK_DIR"/*.rs >/dev/null; then
    echo "error: no chunks in $CHUNK_DIR (run extract first)" >&2
    exit 1
  fi
  {
    echo "#[async_trait]"
    echo "impl BrowserClient for SocketClient {"
    for file in "$CHUNK_DIR"/*.rs; do
      [[ -f "$file" ]] || continue
      cat "$file"
    done
    echo "}"
  } >"$SRC"
  echo "assembled $SRC from $CHUNK_DIR"
}

extract() {
  [[ -f "$SRC" ]] || { echo "error: missing $SRC" >&2; exit 1; }
  mkdir -p "$CHUNK_DIR"
  awk -v dir="$CHUNK_DIR" '
    BEGIN { chunk = 0; name = "00_preamble.rs"; out = dir "/" name }
    /^impl BrowserClient for SocketClient \{/ { next }
    /^\}$/ && NR > 1 && chunk == 0 { exit }
    /^    \/\/ --- / {
      close(out)
      chunk++
      gsub(/^    \/\/ --- /, "", $0)
      gsub(/ ---$/, "", $0)
      slug = tolower($0)
      gsub(/[^a-z0-9]+/, "_", slug)
      sub(/^_+/, "", slug)
      sub(/_+$/, "", slug)
      name = sprintf("%02d_%s.rs", chunk, slug)
      out = dir "/" name
      next
    }
    { print >> out }
  ' "$SRC"
  echo "extracted chunks into $CHUNK_DIR"
}

case "${1:-}" in
  extract) extract ;;
  assemble) assemble ;;
  *) usage ;;
esac
