#!/usr/bin/env bash
# Remove macOS quarantine/provenance and ad-hoc sign the Piper binary so it can run.
# Run from crate root after download-piper-voice.sh.
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CRATE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
VOICES_DIR="${PRODUCT_OS_VOICE_DATA:-$CRATE_DIR/.piper-voices}"
case "$VOICES_DIR" in
    /*) ;;
    *) VOICES_DIR="$CRATE_DIR/$VOICES_DIR" ;;
esac
BIN_DIR="$VOICES_DIR/bin"
# Tarball extracts to bin/piper/ so executable is bin/piper/piper
PIPER_DIR="${BIN_DIR}/piper"
PIPER_BIN="${PIPER_DIR}/piper"

if [ ! -f "$PIPER_BIN" ]; then
    echo "Piper binary not found. Run ./scripts/download-piper-voice.sh first."
    exit 1
fi

echo "Granting permission to run Piper..."
xattr -d com.apple.provenance "$PIPER_BIN" 2>/dev/null || true
xattr -d com.apple.quarantine "$PIPER_BIN" 2>/dev/null || true
xattr -cr "$PIPER_DIR" 2>/dev/null || true
codesign -s - --force "$PIPER_BIN" 2>/dev/null || true
chmod +x "$PIPER_BIN"
echo "Done. Run with: PIPER_MODEL=\"$VOICES_DIR/en_US-lessac-medium.onnx\" PATH=\"$PIPER_DIR:\$PATH\" ./scripts/setup-and-run.sh"