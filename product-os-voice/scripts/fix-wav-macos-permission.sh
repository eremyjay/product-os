#!/usr/bin/env bash
# Fix macOS permission/provenance on a WAV (or any file) so it can be opened/played without
# "Apple could not verify ... is free of malware" or similar Gatekeeper dialogs.
# Usage: ./scripts/fix-wav-macos-permission.sh [path-to-file]
# Default: models_tts_output.wav in the crate directory (next to scripts/).

set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CRATE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
FILE="${1:-$CRATE_DIR/models_tts_output.wav}"

if [ ! -f "$FILE" ]; then
    echo "File not found: $FILE"
    exit 1
fi

if [ "$(uname)" != "Darwin" ]; then
    echo "This script only runs on macOS (removes quarantine/provenance xattrs)."
    exit 0
fi

echo "Fixing macOS permission for: $FILE"
xattr -d com.apple.provenance "$FILE" 2>/dev/null || true
xattr -d com.apple.quarantine "$FILE" 2>/dev/null || true
echo "Done. You can open/play the file now."
