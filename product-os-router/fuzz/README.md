# Router fuzz targets

These libFuzzer targets exercise the shared public router contract with either
Cargo backend selected. They cover route registration and parameter decoding,
HTTP header and CSRF cookie parsing, streaming multipart parsing, and the shared
streaming request body limit. Inputs are bounded to keep each target useful in
CI and local qualification.

Install `cargo-fuzz`, then run `scripts/run-smoke.sh` from this directory. The
script uses an installed nightly toolchain and runs every target with both
`framework_flow` and `framework_axum`. Set `FUZZ_SECONDS` to change the time
budget per target and `FUZZ_TOOLCHAIN` to select a different nightly toolchain.
`FUZZ_CODEGEN_UNITS` controls compilation parallelism (default 16).
`FUZZ_SANITIZER` selects the sanitizer and defaults to `address`. Use
`FUZZ_SANITIZER=none` on hosts where the sanitizer runtime cannot start. The
libFuzzer coverage instrumentation remains enabled, but memory sanitizer
checks are then unavailable.
For a longer Flow route campaign, run `cargo +nightly fuzz run -O route_path
--no-default-features --features framework_flow -- -max_total_time=600
-max_len=65536`.

Fuzz findings must be minimized to a reproducer, added to the relevant shared
contract regression suite, and fixed before changing the fuzz corpus or
qualification status.
