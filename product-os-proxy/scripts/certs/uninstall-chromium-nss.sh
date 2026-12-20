#!/usr/bin/env bash
# Remove Product OS Proxy MITM CA from Chromium NSS profile databases.
set -euo pipefail

find_chromium_profiles() {
  case "$(uname -s)" in
    Darwin)
      ls -d "$HOME/Library/Application Support/Google/Chrome/"* 2>/dev/null || true
      ls -d "$HOME/Library/Application Support/Chromium/"* 2>/dev/null || true
      ;;
    Linux)
      ls -d "$HOME/.config/google-chrome/"* 2>/dev/null || true
      ls -d "$HOME/.config/chromium/"* 2>/dev/null || true
      ;;
    MINGW*|MSYS*|CYGWIN*)
      ls -d "$LOCALAPPDATA/Google/Chrome/User Data/"* 2>/dev/null || true
      ls -d "$LOCALAPPDATA/Chromium/User Data/"* 2>/dev/null || true
      ;;
  esac
}

for profile in $(find_chromium_profiles); do
  [[ -d "$profile" ]] || continue
  certutil -D -n "Product OS Proxy CA" -d "sql:${profile}" 2>/dev/null || true
done

echo "removed CA from Chromium NSS profiles"
