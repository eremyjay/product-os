#!/usr/bin/env bash
# Remove Product OS MITM CA from macOS System keychain (GUI admin prompt).
set -euo pipefail

CERT_PATH="${1:?certificate path required}"
SYSTEM_KEYCHAIN="/Library/Keychains/System.keychain"

if [[ ! -f "$CERT_PATH" ]]; then
  echo "certificate not found: $CERT_PATH" >&2
  exit 1
fi

delete_by_hash() {
  local hash="$1"
  [[ -n "$hash" ]] || return 0
  sudo security delete-certificate -Z "$hash" "$SYSTEM_KEYCHAIN" 2>/dev/null || true
}

delete_by_cn() {
  local cn="$1"
  security find-certificate -a -c "$cn" -Z "$SYSTEM_KEYCHAIN" 2>/dev/null \
    | awk '/SHA-1 hash:/ {print $3}' \
    | while read -r hash; do
        delete_by_hash "$hash"
      done
}

delete_by_cn "Product OS development CA"
delete_by_cn "Product OS Proxy CA"

if command -v openssl >/dev/null 2>&1; then
  HASH=$(openssl x509 -in "$CERT_PATH" -noout -fingerprint -sha1 | cut -d= -f2 | tr -d ':')
  delete_by_hash "$HASH"
fi

echo "removed Product OS CA(s) from System.keychain"
