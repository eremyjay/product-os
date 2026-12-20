#!/usr/bin/env bash
# Install or probe Product OS Proxy MITM CA in Chromium NSS profile databases.
set -euo pipefail

if [[ "${1:-}" == "probe" ]]; then
  MODE="probe"
  CERT_PATH="${2:?certificate path required for probe}"
  # Keep the common flag calculation below safe under `set -u`; probing has no
  # install trust flag by design.
  TRUST=""
  PROFILE_OVERRIDE="${3:-}"
else
  MODE="install"
  CERT_PATH="${1:?certificate path required}"
  TRUST="${2:-}"
  PROFILE_OVERRIDE="${3:-}"
fi

if [[ ! -f "$CERT_PATH" ]]; then
  echo "certificate not found: $CERT_PATH" >&2
  exit 1
fi

resolve_certutil() {
  local candidate
  if [[ -n "${CERTUTIL:-}" ]]; then
    candidate="$(command -v "$CERTUTIL" 2>/dev/null || true)"
    if [[ -n "$candidate" && -x "$candidate" ]]; then
      printf '%s\n' "$candidate"
      return 0
    fi
    echo "CERTUTIL is set but not executable or found on PATH: $CERTUTIL" >&2
    return 1
  fi

  candidate="$(command -v certutil 2>/dev/null || true)"
  if [[ -n "$candidate" && -x "$candidate" ]]; then
    printf '%s\n' "$candidate"
    return 0
  fi

  # GUI-launched daemons often have a minimal PATH that omits Homebrew's NSS tools.
  # Check the standard Apple Silicon and Intel Homebrew prefixes explicitly.
  for candidate in \
    /opt/homebrew/opt/nss/bin/certutil \
    /usr/local/opt/nss/bin/certutil \
    /opt/homebrew/bin/certutil \
    /usr/local/bin/certutil; do
    if [[ -x "$candidate" ]]; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done
  return 1
}

CERTUTIL_BIN="$(resolve_certutil)" || {
  echo "certutil not found; install nss tools (e.g. brew install nss)" >&2
  exit 1
}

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
  "$CERTUTIL_BIN" -L -d "sql:${profile}" -n "Product OS Proxy CA" -a 2>/dev/null \
    | openssl x509 -noout -fingerprint -sha256 2>/dev/null \
    | sed 's/.*=//' | tr -d ':' | tr '[:lower:]' '[:upper:]'
}

is_trusted_in_profile() {
  local profile="$1"
  "$CERTUTIL_BIN" -L -d "sql:${profile}" 2>/dev/null \
    | grep -F "Product OS Proxy CA" \
    | grep -qE ' C[, ]'
}

find_chromium_profiles() {
  if [[ -n "$PROFILE_OVERRIDE" ]]; then
    printf '%s\n' "$PROFILE_OVERRIDE"
    return
  fi
  case "$(uname -s)" in
    Darwin)
      ls -d "$HOME/Library/Application Support/Google/Chrome/"* 2>/dev/null || true
      ls -d "$HOME/Library/Application Support/Chromium/"* 2>/dev/null || true
      ;;
    Linux)
      # Linux Chromium reads a shared NSS database, not the per-user-data-dir
      # certificate database. M146 moved the default from ~/.pki/nssdb to
      # ${XDG_DATA_HOME:-~/.local/share}/pki/nssdb, while preserving an existing
      # ~/.pki/nssdb as the preferred location. Keep this aligned with Chromium's
      # linux/cert_management.md path selection.
      local legacy="$HOME/.pki/nssdb"
      local data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
      local major=""
      local browser=""
      local version=""

      if [[ -d "$legacy" ]]; then
        printf '%s\n' "$legacy"
        return
      fi
      if [[ "$data_home" != /* ]]; then
        data_home="$HOME/.local/share"
      fi
      for browser in "${CHROMIUM_BINARY:-}" chromium chromium-browser google-chrome google-chrome-stable; do
        [[ -n "$browser" ]] || continue
        if [[ "$browser" == */* ]]; then
          [[ -x "$browser" ]] || continue
        else
          browser="$(command -v "$browser" 2>/dev/null || true)"
          [[ -n "$browser" ]] || continue
        fi
        version="$("$browser" --version 2>/dev/null || true)"
        major="$(printf '%s\n' "$version" | grep -oE '[0-9]+(\.[0-9]+)+' | head -n 1 | cut -d. -f1)"
        [[ "$major" =~ ^[0-9]+$ ]] && break
      done
      if [[ "$major" =~ ^[0-9]+$ ]] && (( major >= 146 )); then
        printf '%s\n' "$data_home/pki/nssdb"
      else
        printf '%s\n' "$legacy"
      fi
      ;;
    MINGW*|MSYS*|CYGWIN*)
      ls -d "$LOCALAPPDATA/Google/Chrome/User Data/"* 2>/dev/null || true
      ls -d "$LOCALAPPDATA/Chromium/User Data/"* 2>/dev/null || true
      ;;
  esac
}

EXPECTED="$(expected_fingerprint)"
FOUND=0
MISMATCH=0
UNTRUSTED=0

# An automation-specific user-data directory can be brand new at preflight time.
# Initialise its NSS database during an explicitly consented install so the same exact directory
# can be verified before Chromium is launched. Probes never create state.
if [[ "$MODE" == "install" && -n "$PROFILE_OVERRIDE" ]]; then
  mkdir -p "$PROFILE_OVERRIDE"
  if ! "$CERTUTIL_BIN" -L -d "sql:${PROFILE_OVERRIDE}" >/dev/null 2>&1; then
    "$CERTUTIL_BIN" -N -d "sql:${PROFILE_OVERRIDE}" --empty-password >/dev/null 2>&1
  fi
fi

profiles=()
while IFS= read -r profile; do
  [[ -n "$profile" ]] && profiles+=("$profile")
done < <(find_chromium_profiles)

for profile in "${profiles[@]}"; do
  [[ -d "$profile" ]] || continue
  if ! "$CERTUTIL_BIN" -L -d "sql:${profile}" 2>/dev/null | grep -q "Product OS Proxy CA"; then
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

for profile in "${profiles[@]}"; do
  [[ -d "$profile" ]] || continue
  "$CERTUTIL_BIN" -D -n "Product OS Proxy CA" -d "sql:${profile}" 2>/dev/null || true
  if ! "$CERTUTIL_BIN" -A -n "Product OS Proxy CA" -t "$NSS_FLAGS" -i "$CERT_PATH" -d "sql:${profile}"; then
    echo "failed to import Product OS Proxy CA into NSS database: $profile" >&2
    exit 1
  fi
done

echo "installed CA in Chromium NSS profiles (trust=${TRUST:-none}, flags=${NSS_FLAGS})"
