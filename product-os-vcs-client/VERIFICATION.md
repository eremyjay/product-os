# Release verification

## Platform evidence

The following results apply to the 0.1.0 source checkout on 19 December 2026.

| Environment | Evidence |
| --- | --- |
| macOS ARM64, Apple filesystem | Native, client and MCP Cargo release tests passed, with 402 tests passed and 85 ignored. Authenticated loopback SSH and bundle installation and rollback passed. |
| Debian 12 ARM64, isolated VM | Cross-compiled release test executables for all three packages ran successfully, with 399 tests passed and 85 ignored. Authenticated loopback SSH covered dual push, fetch, pull, MCP operations, rejected keys and repository confinement. |

The Linux tests ran the release test executables directly. Cargo doctests
were not run in the VM. Ignored tests include debug-assertion crash injection
tests. Linux x86-64 and other filesystems have no runtime evidence from this
verification. The CI workflow configures macOS and Ubuntu runners and pins
Rust 1.89. Local verification used Rust 1.94.1. A configured workflow is not
evidence of a successful hosted run.
The native engine's broader support and filesystem limitations remain in
[Patchwork support](https://github.com/eremyjay/product-os-patchwork/blob/main/product-os-patchwork/SUPPORT.md).

Two macOS release builds using separate Cargo target directories produced
identical binary archives. Repeated packaging also produced identical hashes.
The source archive is reproducible for an unchanged source checkout.

## Performance observations

On the macOS ARM64 host, 21 warm samples on a disposable Git repository
with one file and an empty native repository gave the following elapsed times.
Measurements include process startup and were collected while release builds
were running.

| Command | Median | 95th percentile |
| --- | ---: | ---: |
| Real Git status | 13.96 ms | 14.81 ms |
| Git passthrough shim status | 17.38 ms | 18.28 ms |
| Dual shim status | 17.50 ms | 18.53 ms |
| Native Patchwork status | 5.00 ms | 5.59 ms |

Three concurrent Git/Patchwork loopback SSH pushes of a changing 1 MiB file
took 1.07 s, 1.05 s and 1.18 s on macOS. The Debian ARM64 VM took 1.35 s,
1.42 s and 1.50 s. These are end-to-end observations including coordination
and protocol overhead. They do not establish a production throughput target.

Reproduce status timings with `python3 scripts/benchmark-status.py <bundle>`.
For the SSH benchmark, run `PRODUCT_OS_VCS_BENCHMARK=1 sh
tests/real_sshd_dual.sh` from the client directory. The test requires the
OpenSSH prerequisites described in the client guide.

## Release gates and limitations

Run the release tests, authenticated SSH test, package checksum verification
and `sh scripts/release-smoke.sh <extracted-bundle>` before rollout. Review the
dependency license inventory and corresponding-source requirements before
distribution. Registry publication and hosted CI results require separate
release-owner verification. Power-loss durability and production server
capacity have not been established by these tests.
