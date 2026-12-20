#!/usr/bin/env bash
# Install Product OS Proxy MITM CA to login keychain (no sudo).
set -euo pipefail

CERT_PATH="${1:?certificate path required}"
TRUST="${2:-}"
LOGIN_KEYCHAIN="${HOME}/Library/Keychains/login.keychain-db"

if [[ ! -f "$CERT_PATH" ]]; then
  echo "certificate not found: $CERT_PATH" >&2
  exit 1
fi

if [[ "$TRUST" == "--trust" ]]; then
  security add-trusted-cert -d -r trustRoot -p ssl -k "$LOGIN_KEYCHAIN" "$CERT_PATH"
  echo "installed and trusted in login keychain: $CERT_PATH"
else
  security import "$CERT_PATH" -k "$LOGIN_KEYCHAIN"
  echo "imported to login keychain: $CERT_PATH"
  echo "Run with --trust or set Trust to Always Trust in Keychain Access."
fi
