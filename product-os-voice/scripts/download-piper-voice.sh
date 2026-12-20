#!/usr/bin/env bash
# Download a default Piper TTS voice and the Piper binary for the current platform.
# After running, use: PIPER_MODEL=... PATH=.../bin:\$PATH ./scripts/setup-and-run.sh
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CRATE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
VOICES_DIR="${PRODUCT_OS_VOICE_DATA:-$CRATE_DIR/.piper-voices}"
case "$VOICES_DIR" in
    /*) ;;
    *) VOICES_DIR="$CRATE_DIR/$VOICES_DIR" ;;
esac
BIN_DIR="${VOICES_DIR}/bin"
VOICE_NAME="en_US-lessac-medium"
VOICE_FILE="${VOICE_NAME}.onnx"
VOICE_URL="https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/lessac/medium/${VOICE_FILE}"
PIPER_RELEASE="2023.11.14-2"

mkdir -p "$VOICES_DIR" "$BIN_DIR"
cd "$VOICES_DIR"

# Download voice
if [ -f "$VOICE_FILE" ]; then
    echo "Voice already present: $VOICES_DIR/$VOICE_FILE"
else
    echo "Downloading Piper voice: $VOICE_NAME ..."
    if command -v curl &>/dev/null; then
        curl -L -o "$VOICE_FILE" "$VOICE_URL"
    elif command -v wget &>/dev/null; then
        wget -O "$VOICE_FILE" "$VOICE_URL"
    else
        echo "Need curl or wget to download."
        exit 1
    fi
    echo "Downloaded: $VOICES_DIR/$VOICE_FILE"
fi

# Download Piper binary for current platform
if [ -x "$BIN_DIR/piper" ]; then
    echo "Piper binary already present: $BIN_DIR/piper"
else
    case "$(uname -s)" in
        Darwin)
            case "$(uname -m)" in
                arm64|aarch64) ARCH="macos_aarch64";;
                *) ARCH="macos_x64";;
            esac
            ;;
        Linux)
            case "$(uname -m)" in
                x86_64) ARCH="linux_x86_64";;
                aarch64|arm64) ARCH="linux_aarch64";;
                armv7l) ARCH="linux_armv7l";;
                *) echo "Unsupported Linux arch: $(uname -m)"; exit 1;;
            esac
            ;;
        *) echo "Unsupported OS: $(uname -s)"; exit 1;;
    esac
    TARBALL="piper_${ARCH}.tar.gz"
    BINARY_URL="https://github.com/rhasspy/piper/releases/download/${PIPER_RELEASE}/${TARBALL}"
    echo "Downloading Piper binary: $TARBALL ..."
    if command -v curl &>/dev/null; then
        curl -L -o "$TARBALL" "$BINARY_URL"
    else
        wget -O "$TARBALL" "$BINARY_URL"
    fi
    tar -xzf "$TARBALL" -C "$BIN_DIR"
    rm -f "$TARBALL"
    # Tarball extracts to a "piper" subdir; executable is bin/piper/piper
    echo "Downloaded: $BIN_DIR/piper/piper"
fi

PIPER_DIR="${VOICES_DIR}/bin/piper"
echo ""
echo "Grant macOS permission (run once): ./scripts/grant-piper-permission.sh"
echo "Run with Piper:"
echo "  export PIPER_MODEL=\"$VOICES_DIR/$VOICE_FILE\""
echo "  export PATH=\"$PIPER_DIR:\$PATH\""
echo "  ./scripts/setup-and-run.sh"
echo "Or one line:"
echo "  PIPER_MODEL=\"$VOICES_DIR/$VOICE_FILE\" PATH=\"$PIPER_DIR:\$PATH\" ./scripts/setup-and-run.sh"
