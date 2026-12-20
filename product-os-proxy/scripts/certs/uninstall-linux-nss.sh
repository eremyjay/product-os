#!/usr/bin/env bash
# Remove Product OS Proxy MITM CA from Firefox NSS databases.
set -euo pipefail

find_firefox_profiles() {
  if [[ "$(uname -s)" == "Darwin" ]]; then
    ls -d "$HOME/Library/Application Support/Firefox/Profiles/"* 2>/dev/null || true
  else
    ls -d "$HOME/.mozilla/firefox/"* 2>/dev/null || true
  fi
}

for profile in $(find_firefox_profiles); do
  certutil -D -n "Product OS Proxy CA" -d "sql:${profile}" 2>/dev/null || true
done

echo "removed CA from Firefox NSS profiles"
