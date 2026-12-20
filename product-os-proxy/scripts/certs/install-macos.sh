#!/usr/bin/env bash
# Install and trust Product OS Proxy MITM CA on macOS (system keychain, mkcert parity).
set -euo pipefail

CERT_PATH="${1:?certificate path required}"
TRUST="${2:-}"
SYSTEM_KEYCHAIN="/Library/Keychains/System.keychain"

if [[ ! -f "$CERT_PATH" ]]; then
  echo "certificate not found: $CERT_PATH" >&2
  exit 1
fi

if [[ "$TRUST" == "--trust" ]]; then
  sudo security add-trusted-cert -d -r trustRoot -p ssl -k "$SYSTEM_KEYCHAIN" "$CERT_PATH"
  echo "installed and trusted CA in System.keychain: $CERT_PATH"
else
  sudo security add-certificates -k "$SYSTEM_KEYCHAIN" "$CERT_PATH"
  echo "installed CA in System.keychain: $CERT_PATH"
fi
