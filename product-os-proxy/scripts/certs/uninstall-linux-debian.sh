#!/usr/bin/env bash
# Remove Product OS Proxy MITM CA from Debian/Ubuntu-style systems.
set -euo pipefail

DEST="/usr/local/share/ca-certificates/product-os-proxy-ca.crt"
if [[ -f "$DEST" ]]; then
  sudo rm -f "$DEST"
  sudo update-ca-certificates --fresh || sudo update-ca-certificates
fi
echo "removed system CA if present"
