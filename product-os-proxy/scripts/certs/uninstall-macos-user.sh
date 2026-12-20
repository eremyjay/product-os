#!/usr/bin/env bash
# Remove Product OS MITM CA(s) from the macOS login keychain.
set -euo pipefail

CERT_PATH="${1:?certificate path required}"
LOGIN_KEYCHAIN="${HOME}/Library/Keychains/login.keychain-db"

if [[ ! -f "$CERT_PATH" ]]; then
  echo "certificate not found: $CERT_PATH" >&2
  exit 1
fi

delete_by_cn() {
  local cn="$1"
  security find-certificate -a -c "$cn" -Z "$LOGIN_KEYCHAIN" 2>/dev/null \
    | awk '/SHA-1 hash:/ {print $3}' \
    | while read -r hash; do
        [[ -n "$hash" ]] || continue
        security delete-certificate -Z "$hash" "$LOGIN_KEYCHAIN" 2>/dev/null || true
      done
}

# Current and legacy subject names.
delete_by_cn "Product OS development CA"
delete_by_cn "Product OS Proxy CA"

# Also remove the managed cert fingerprint if still present.
if command -v openssl >/dev/null 2>&1; then
  HASH=$(openssl x509 -in "$CERT_PATH" -noout -fingerprint -sha1 | cut -d= -f2 | tr -d ':')
  security delete-certificate -Z "$HASH" "$LOGIN_KEYCHAIN" 2>/dev/null || true
fi

echo "removed Product OS CA(s) from login keychain"
