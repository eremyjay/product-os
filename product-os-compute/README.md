# Product OS : Compute

[![Crates.io](https://img.shields.io/crates/v/product-os-compute)](https://crates.io/crates/product-os-compute)
[![Documentation](https://docs.rs/product-os-compute/badge.svg)](https://docs.rs/product-os-compute)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-compute)

Product OS portable compute runtime: SIMD CPU, CUDA, and Metal backends with a unified device/buffer/kernel API.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `backend_amd` | no | Reserved Phase 2 AMD/HIP stub surface |
| `backend_cpu_simd` | yes | Enables: dep:wide, wide/std |
| `backend_cuda` | no | Enables the optional CUDA backend crate |
| `backend_metal` | no | Enables the optional Metal backend crate |
| `backend_nvptx` | no | Reserved Phase 2 NVPTX stub surface |
| `backend_tpu` | no | Reserved Phase 2 TPU/PJRT stub surface |
| `runtime` | yes | Shared runtime traits and types |

**`default` features:** `runtime`, `backend_cpu_simd`


## Installation

```toml
[dependencies]
product-os-compute = "0.0.2"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-compute](https://docs.rs/product-os-compute).

## Usage

Portable compute runtime: shared [`runtime`](https://github.com/eremyjay/product-os/tree/main/product-os-compute/core/src/runtime) traits with pluggable backends.

## Binding policy

| Backend | Implementation approach |
|--------|-------------------------|
| **CPU SIMD** (`backend_cpu_simd`) | **Rust only** — e.g. [`wide`](https://docs.rs/wide), [`std::arch`](https://doc.rust-lang.org/std/arch/index.html). CPU-only builds of `product-os-compute` do not compile GPU `bindgen` / shim dependencies. |
| **CUDA** (`backend_cuda`) | **Optional backend crate** — native / `bindgen` Driver API + NVRTC implementation, enabled only when the CUDA feature is selected. |
| **Metal** (`backend_metal`) | **Optional backend crate** — native / `bindgen` plus a small ObjC++ shim, enabled only when the Metal feature is selected. |

Phase 2 stub features (`backend_amd`, `backend_tpu`, `backend_nvptx`) reserve API surface for future backends; they do not expose usable compute devices in this release.

## Device buffers (`DeviceBufferF32`)

For repeated host↔device work (especially on CUDA/Metal), pre-allocate [`DeviceBufferF32`](https://github.com/eremyjay/product-os/blob/main/product-os-compute/core/src/device_buffer.rs) with [`DeviceMemF32::device_alloc_f32`](https://github.com/eremyjay/product-os/blob/main/product-os-compute/core/src/device_buffer.rs), upload slices via [`DeviceMemF32::copy_host_to_device`](https://github.com/eremyjay/product-os/blob/main/product-os-compute/core/src/device_buffer.rs), run [`BlasLevel3BuffersF32::gemm_f32_buffers`](https://github.com/eremyjay/product-os/blob/main/product-os-compute/core/src/device_buffer.rs) using [`MatrixLayoutDeviceF32`](https://github.com/eremyjay/product-os/blob/main/product-os-compute/core/src/device_buffer.rs) / [`MatrixLayoutDeviceF32Mut`](https://github.com/eremyjay/product-os/blob/main/product-os-compute/core/src/device_buffer.rs) (optionally [`MatrixLayoutDeviceF32::with_float_offset`](https://github.com/eremyjay/product-os/blob/main/product-os-compute/core/src/device_buffer.rs) when a matrix starts at a non-zero float index inside the buffer), then read back with [`DeviceMemF32::copy_device_to_host`](https://github.com/eremyjay/product-os/blob/main/product-os-compute/core/src/device_buffer.rs). That path reuses device memory across GEMM calls instead of allocating full matrices inside each `gemm_f32` invocation.

## Examples

From `product-os-compute`:

| Example | Command |
|--------|---------|
| CPU SIMD vector add | `cargo run --release --example cpu_vector_add` |
| Small GEMM (`f32`) | `cargo run --release --example gemm_f32` (CPU; optional Metal block when built with `backend_metal` on Apple) |
| GEMM with reused buffers (CPU SIMD) | `cargo run --release --example gemm_reuse --features backend_cpu_simd` |
| Metal vector add | `cargo run --release --example metal_vector_add --features backend_metal` |
| CUDA vector add | `cargo run --release --example cuda_vector_add --features backend_cuda` (Linux / Windows; needs driver + toolkit) |

## Testing

```bash
cd product-os-compute
cargo test --release                              # CPU SIMD + runtime integration tests
cargo test --release --all-features               # Compiles optional GPU backend crates and runs all available tests
```

The default CPU-only test path does not compile CUDA / Metal backend build dependencies. GPU backend build logic is only compiled when `backend_cuda` or `backend_metal` is enabled.

GPU roundtrips (optional), two patterns:

1. **Env-gated extra checks in non-ignored tests** (no `#[ignore]`, runs in normal `cargo test --release`):
   - **CUDA** (Linux / Windows): set `PRODUCT_OS_COMPUTE_RUN_CUDA=1` so `cuda_device_new_does_not_panic` also exercises `vector_add_f32` on a real device when one is available.
   - **Metal** (Apple): set `PRODUCT_OS_COMPUTE_RUN_METAL=1` so `metal_open_does_not_panic` runs the vec / mul / sum / slice-`gemm_f32` block.

2. **`#[ignore]` integration tests** (need real GPU + appropriate OS; no env var required):
   - **CUDA** (Linux / Windows, NVIDIA):  
     `cargo test --release -p product-os-compute --features backend_cuda --test cuda_smoke -- --ignored`  
     (Use the **`--test cuda_smoke`** form: a bare `cuda_smoke` argument is a *test name filter*, not the integration test binary name.)
   - **Metal** (Apple):  
     `cargo test --release -p product-os-compute --features backend_metal --test metal_smoke -- --ignored`  
   - These include slice-GEMM smoke (`cuda_gpu_ops_ignored`, `metal_gpu_ops_ignored`) and buffer-reuse GEMM (`cuda_buffer_gemm_ignored`, `metal_buffer_gemm_ignored`: alloc → H2D → `gemm_f32_buffers` → D2H). You can still set `PRODUCT_OS_COMPUTE_RUN_*=1` when also running the non-ignored tests in the same session; it is **not** required for the ignored tests to execute.

## CUDA / Metal build notes

- **CUDA** (`backend_cuda`): the optional CUDA backend crate generates Rust FFI from `cuda.h` / `nvrtc.h` via **bindgen** and links against the toolkit’s **`libcuda`** / **`libnvrtc`** on Linux and Windows. Set **`CUDA_PATH`** or **`CUDA_ROOT`** to the toolkit root if headers are not under `/usr/local/cuda`. At runtime, **`PRODUCT_OS_COMPUTE_CUDA_ARCH`** (default `compute_75`) is passed to NVRTC as `--gpu-architecture=…`. On non-CUDA host targets, the public CUDA type remains an unavailable placeholder that reports no executable compute capability.
- **Metal** (`backend_metal`): the optional Metal backend crate compiles `native/metal_shim.mm` with **`cc`** on Apple targets, and **bindgen** wraps the C ABI in `native/include/product_os_metal_shim.h`. On non-Apple host targets, the public Metal type remains an unavailable placeholder that reports no executable compute capability.

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```
