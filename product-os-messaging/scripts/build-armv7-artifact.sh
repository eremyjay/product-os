#!/usr/bin/env bash
# Build and package the Pi runtime artifact on this workstation with Zig.
set -euo pipefail
umask 077

crate_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo_root="$(git -C "$crate_root" rev-parse --show-toplevel)"
preflight="${PRODUCT_OS_MAILBOX_PREFLIGHT:?set PRODUCT_OS_MAILBOX_PREFLIGHT to the preflight executable}"
[[ -x "$preflight" ]] || { echo "preflight executable is missing" >&2; exit 1; }
output_root="${1:?usage: build-armv7-artifact.sh OUTPUT_DIRECTORY}"
target="armv7-unknown-linux-gnueabihf"
platform="linux-armv7-gnueabihf"
commit="${ARTIFACT_COMMIT:-$(git -C "$repo_root" rev-parse HEAD)}"

if [[ ! "$commit" =~ ^[0-9a-fA-F]{40}$ ]]; then
  echo "ARTIFACT_COMMIT must be a 40-character Git revision" >&2
  exit 1
fi
for tool in cargo zig rustup file jq tar; do
  command -v "$tool" >/dev/null 2>&1 || {
    echo "missing local ARMv7 packaging tool: $tool" >&2
    exit 1
  }
done
if ! rustup target list --installed | grep -Fxq "$target"; then
  echo "install the Rust target $target before packaging" >&2
  exit 1
fi
cargo zigbuild --locked --release --target "$target" --features mailbox-public-acme \
  --manifest-path "$crate_root/Cargo.toml" \
  --bin mailboxd --bin mailbox-ingest

runtime_root="$(mktemp -d "${TMPDIR:-/tmp}/api-mailbox-runtime.XXXXXX")"
trap 'rm -rf "$runtime_root"' EXIT
release_root="$runtime_root/runtime"
mkdir -p "$release_root"
for binary in mailboxd mailbox-ingest; do
  source_binary="$crate_root/target/$target/release/$binary"
  [[ -x "$source_binary" ]] || {
    echo "release binary is missing: $binary" >&2
    exit 1
  }
  elf_header="$(file -b "$source_binary")"
  [[ "$elf_header" == *"ELF 32-bit"* && "$elf_header" == *"ARM"* ]] || {
    echo "$binary is not compiled for ARM" >&2
    exit 1
  }
  install -m 0755 "$source_binary" "$release_root/$binary"
done
install -m 0755 \
  "$preflight" \
  "$release_root/product-os-mailbox-preflight"
# The archive's root directory becomes the immutable release directory on the
# Pi. Keep it traversable by the separate mailbox service account.
chmod 0755 "$release_root"

crate_version="$(cargo metadata --no-deps --format-version 1 \
  --manifest-path "$crate_root/Cargo.toml" |
  jq -er '.packages[] | select(.name == "product-os-messaging") | .version')"
jq -n \
  --arg service "product-os-messaging" \
  --arg version "$crate_version" \
  --arg architecture "$target" \
  --arg commit "$commit" \
  '{service: $service, service_version: $version, architecture: $architecture, commit: $commit}' \
  > "$release_root/product-os-mailbox-release.json"

mkdir -p "$output_root"
tar -cf "$output_root/artifact.tar" -C "$release_root" .
if command -v sha256sum >/dev/null 2>&1; then
  archive_sha256="$(sha256sum "$output_root/artifact.tar" | cut -d ' ' -f 1)"
else
  archive_sha256="$(shasum -a 256 "$output_root/artifact.tar" | cut -d ' ' -f 1)"
fi
jq -n \
  --arg commit "$commit" \
  --arg platform "$platform" \
  --arg sha256 "$archive_sha256" \
  '{format_version: 1, target: "api-mailbox", commit: $commit, platform: $platform, archive: {sha256: $sha256, path: "artifact.tar"}}' \
  > "$output_root/manifest.json"
printf 'built %s for %s\n' "$commit" "$platform"
