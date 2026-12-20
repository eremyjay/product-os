#!/usr/bin/env bash
# Install or probe Product OS Proxy MITM CA in Firefox NSS databases.
set -euo pipefail

if [[ "${1:-}" == "probe" ]]; then
  CERT_PATH="${2:?certificate path required for probe}"
  MODE="probe"
else
  CERT_PATH="${1:?certificate path required}"
  TRUST="${2:-}"
  MODE="install"
fi

if [[ ! -f "$CERT_PATH" ]]; then
  echo "certificate not found: $CERT_PATH" >&2
  exit 1
fi

if ! command -v certutil >/dev/null 2>&1; then
  echo "certutil not found; install nss tools (e.g. brew install nss)" >&2
  exit 1
fi

if [[ "$TRUST" == "--trust" ]]; then
  NSS_FLAGS="C,,"
else
  NSS_FLAGS="c,,"
fi

expected_fingerprint() {
  openssl x509 -in "$CERT_PATH" -noout -fingerprint -sha256 2>/dev/null \
    | sed 's/.*=//' | tr -d ':' | tr '[:lower:]' '[:upper:]'
}

installed_fingerprint() {
  local profile="$1"
  certutil -L -d "sql:${profile}" -n "Product OS Proxy CA" -a 2>/dev/null \
    | openssl x509 -noout -fingerprint -sha256 2>/dev/null \
    | sed 's/.*=//' | tr -d ':' | tr '[:lower:]' '[:upper:]'
}

is_trusted_in_profile() {
  local profile="$1"
  certutil -L -d "sql:${profile}" 2>/dev/null \
    | grep -F "Product OS Proxy CA" \
    | grep -qE ' C[, ]'
}

find_firefox_profiles() {
  if [[ "$(uname -s)" == "Darwin" ]]; then
    ls -d "$HOME/Library/Application Support/Firefox/Profiles/"* 2>/dev/null || true
  else
    ls -d "$HOME/.mozilla/firefox/"* 2>/dev/null || true
  fi
}

profile_targets() {
  if [[ -n "${PROFILE_PATH:-}" ]]; then
    echo "$PROFILE_PATH"
    return
  fi
  if [[ $# -gt 0 && -d "${1:-}" ]]; then
    echo "$1"
    return
  fi
  find_firefox_profiles
}

EXPECTED="$(expected_fingerprint)"
FOUND=0
MISMATCH=0
UNTRUSTED=0

for profile in $(profile_targets "${2:-}"); do
  [[ -d "$profile" ]] || continue
  if ! certutil -L -d "sql:${profile}" 2>/dev/null | grep -q "Product OS Proxy CA"; then
    continue
  fi
  FOUND=1
  INSTALLED="$(installed_fingerprint "$profile" || true)"
  if [[ -n "$INSTALLED" && "$INSTALLED" != "$EXPECTED" ]]; then
    MISMATCH=1
    continue
  fi
  if ! is_trusted_in_profile "$profile"; then
    UNTRUSTED=1
  fi
done

if [[ "$MODE" == "probe" ]]; then
  if [[ "$MISMATCH" -eq 1 ]]; then
    exit 3
  fi
  if [[ "$FOUND" -eq 0 ]]; then
    exit 2
  fi
  if [[ "$UNTRUSTED" -eq 1 ]]; then
    exit 4
  fi
  exit 0
fi

for profile in $(profile_targets "${2:-}"); do
  certutil -D -n "Product OS Proxy CA" -d "sql:${profile}" 2>/dev/null || true
  certutil -A -n "Product OS Proxy CA" -t "$NSS_FLAGS" -i "$CERT_PATH" -d "sql:${profile}" 2>/dev/null || true
done

echo "installed CA in Firefox NSS profiles (trust=${TRUST:-none}, flags=${NSS_FLAGS})"
