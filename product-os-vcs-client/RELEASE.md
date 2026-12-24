# Git and Patchwork release guide

## Build a bundle

From the public repository root, run

```sh
python3 product-os-vcs-client/scripts/package-release.py \
  --patchwork-root /path/to/patchwork --output /path/to/output
```

Use `--offline` with a populated Cargo cache and `--target-dir` to reuse a
build directory. Cross builds require the target toolchain and linker.
The script uses locked release builds and produces a binary archive, a source
archive and SHA256SUMS. Archive metadata is normalized. Identical inputs
produce identical archives. Binary reproducibility also depends on the
compiler, linker, build paths and environment. The manifest records the
target, compiler and file hashes.

The source archive includes the three packages and the Patchwork workspace lockfile. Cargo
retrieves third-party dependencies from their configured sources. The binary
archive includes license and notice files discovered in the resolved dependency
graph and an inventory under `licenses/dependencies`. Review the inventory,
missing notices and corresponding-source obligations before distributing
binaries. This process does not publish packages or establish legal clearance.

## Publish Rust crates

The client and MCP manifests use versioned dependencies on the published
Patchwork crate. Publish `product-os-patchwork` first, then
`product-os-vcs-client`, then `product-os-patchwork-mcp`. Confirm each
version is available in the registry before validating the next package.
Run release-profile tests from the source checkout and review the packaged
file lists with `cargo package --list --locked`. Use
`cargo publish --dry-run --no-verify --locked` from each package directory
to inspect registry packaging without invoking Cargo's default build profile.
The release tests provide the build verification. Publishing requires an
authorized registry account and is a separate release-owner action.

For a registry consumer, use the published version of
`product-os-patchwork` with default features disabled. The MCP server
depends on the client library directly and retains the native tool surface.

## Install and roll back

Verify the archive with `shasum -a 256 -c SHA256SUMS` and extract it in a
user-controlled location. Keep that location intact while the shim is installed.
Run the bundled management binary using its full path

```sh
Bundle=/absolute/path/to/extracted/bundle
"$Bundle/libexec/product-os-vcs/vcs-client" install --directory "$HOME/.local/product-os-vcs/bin"
export PATH="$HOME/.local/product-os-vcs/bin:$Bundle/bin:$PATH"
```

Installation creates links in the selected directory. It refuses to replace
existing files. The bundle's `bin` contains native Patchwork and MCP tools.
The real Git remains installed. To bypass the shim, call its absolute path or
set `PRODUCT_OS_VCS_REAL_GIT` to that path.

```sh
"$Bundle/libexec/product-os-vcs/vcs-client" uninstall --directory "$HOME/.local/product-os-vcs/bin"
```

Remove the two PATH entries from the current shell or startup configuration
you added. Uninstall verifies ownership of the links and leaves repositories
untouched. If a link has changed, inspect it before removing anything.

## Adopt a repository

Start in Git-only mode. Configure Patchwork or dual mode explicitly with
`.patchwork-client.toml`. The [client guide](README.md) describes directory
rules and supported commands. Before adopting an existing repository, take an
independent backup of Git history, the index and working files. Preview
`vcs-client bootstrap /path/to/repository`, review its output, then apply with
`vcs-client bootstrap --apply --expect <source_state_id> /path/to/repository`.
Configure the Git remote and Patchwork peer before enabling dual publication.

Use `vcs-client coordination-status /path/to/repository` and
`vcs-client reconcile --dry-run /path/to/repository` to inspect state.
Follow the recovery instructions in the client guide for pending operations.
External Git changes require reconciliation. Divergent histories require
explicit review. Preserve the backup until both stores are verified.

## Support boundary

Git-only mode delegates to the installed Git. Native and dual modes support
the forms listed in [COMPATIBILITY.md](COMPATIBILITY.md). Dual merge, rebase,
cherry-pick and branch switching remain disabled. The MCP coordinator requires
a conventional local Git directory and explicit write permissions.
See [VERIFICATION.md](VERIFICATION.md) for platform evidence and limitations.
