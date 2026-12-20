#!/usr/bin/env bash
# Setup and run product-os-voice: prefer Piper (better quality) when PIPER_MODEL is set;
# otherwise install eSpeak NG and use that.
# Run from the crate root (product-os-voice) or from anywhere; script finds the crate.
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CRATE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$CRATE_DIR"

# Ensure Rust is available
if ! command -v cargo &>/dev/null; then
    echo "cargo not found. Install Rust and run: rustup default stable"
    exit 1
fi

# Prefer Piper when model is set and piper binary is available.
# The Rust library sets DYLD_LIBRARY_PATH for the Piper subprocess (arch-matched libespeak-ng) on macOS.
VOICES_DIR="${PRODUCT_OS_VOICE_DATA:-$CRATE_DIR/.piper-voices}"
case "$VOICES_DIR" in
    /*) ;;
    *) VOICES_DIR="$CRATE_DIR/$VOICES_DIR" ;;
esac
export PRODUCT_OS_VOICE_DATA="$VOICES_DIR"
PIPER_DIR="$VOICES_DIR/bin/piper"
if [ -n "$PIPER_MODEL" ] && [ -f "$PIPER_MODEL" ] && [ -x "$PIPER_DIR/piper" ]; then
    echo "Using Piper (better quality). Model: $PIPER_MODEL"
    export PATH="$PIPER_DIR:$PATH"
    cargo run --release --no-default-features --example try_voice --features piper,espeak
    echo ""
    echo "To play the output: open try_voice_output.wav"
    exit 0
fi

# Fallback: eSpeak NG
install_espeak() {
    if command -v espeak-ng &>/dev/null; then
        return 0
    fi
    if ! command -v brew &>/dev/null; then
        echo "espeak-ng not found and Homebrew not installed."
        echo "Install eSpeak NG manually or install Homebrew: https://brew.sh"
        return 1
    fi
    echo "Installing espeak-ng via Homebrew..."
    if ! brew install espeak-ng; then
        echo "Homebrew could not install espeak-ng. Review its diagnostics and follow the official Homebrew troubleshooting guidance, then rerun this script."
        return 1
    fi
}

if [ -z "$PIPER_MODEL" ] || [ ! -f "$PIPER_MODEL" ]; then
    echo "For better quality, use Piper: run ./scripts/download-piper-voice.sh then re-run this script."
    echo ""
fi

install_espeak

echo "Building and running try_voice (eSpeak fallback)..."
cargo run --release --no-default-features --example try_voice --features espeak

echo ""
echo "To play the output: open try_voice_output.wav"
