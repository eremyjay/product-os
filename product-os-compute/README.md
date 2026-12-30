# Product OS Compute

[![Crates.io](https://img.shields.io/crates/v/product-os-compute)](https://crates.io/crates/product-os-compute)
[![Documentation](https://docs.rs/product-os-compute/badge.svg)](https://docs.rs/product-os-compute)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-compute)

A portable compute runtime with a common API for devices, buffers, and kernels. It supports SIMD CPU, CUDA, and Metal backends.

## Feature flags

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
product-os-compute = "0.0.5"
```

## Documentation

Full API documentation is available at [docs.rs/product-os-compute](https://docs.rs/product-os-compute).

## Usage

The shared [`runtime`](https://github.com/eremyjay/product-os/tree/main/product-os-compute/core/src/runtime) traits support multiple backends.

## Binding policy

| Backend | Implementation approach |
|--------|-------------------------|
| **CPU SIMD** (`backend_cpu_simd`) | **Rust only**. E.g. [`wide`](https://docs.rs/wide), [`std::arch`](https://doc.rust-lang.org/std/arch/index.html). CPU-only builds of `product-os-compute` do not compile GPU `bindgen` / shim dependencies. |
| **CUDA** (`backend_cuda`) | **Optional backend crate**. Native / `bindgen` Driver API + NVRTC implementation, enabled only when the CUDA feature is selected. |
| **Metal** (`backend_metal`) | **Optional backend crate**. Native / `bindgen` plus a small ObjC++ shim, enabled only when the Metal feature is selected. |

The `backend_amd`, `backend_tpu`, and `backend_nvptx` features reserve APIs for future backends. They do not provide usable compute devices in this release.

## Device buffers (`DeviceBufferF32`)

For repeated matrix operations, allocate a `DeviceBufferF32` once and reuse
it across calls. Upload data with `DeviceMemF32::copy_host_to_device`, then
call `BlasLevel3BuffersF32::gemm_f32_buffers` with a device matrix layout.

Use `MatrixLayoutDeviceF32::with_float_offset` for a matrix that starts
inside the buffer. Read results with `DeviceMemF32::copy_device_to_host`.

## Examples

From `product-os-compute`:

| Example | Command |
|--------|---------|
| CPU SIMD vector add | `cargo run --release --example cpu_vector_add` |
| Small GEMM (`f32`) | `cargo run --release --example gemm_f32` (CPU. Optional Metal block when built with `backend_metal` on Apple) |
| GEMM with reused buffers (CPU SIMD) | `cargo run --release --example gemm_reuse --features backend_cpu_simd` |
| Metal vector add | `cargo run --release --example metal_vector_add --features backend_metal` |
| CUDA vector add | `cargo run --release --example cuda_vector_add --features backend_cuda` (Linux / Windows. Needs driver + toolkit) |

## CUDA / Metal build notes

### CUDA

The optional `backend_cuda` crate uses bindgen to generate Rust bindings from
`cuda.h` and `nvrtc.h`. On Linux and Windows, it links against `libcuda` and
`libnvrtc`. Set `CUDA_PATH` or `CUDA_ROOT` if the toolkit headers are outside
`/usr/local/cuda`.

At runtime, `PRODUCT_OS_COMPUTE_CUDA_ARCH` defaults to `compute_75` and supplies
the NVRTC `--gpu-architecture` value. On hosts without CUDA support, the public
type reports that the backend is unavailable.

### Metal

On Apple targets, the optional `backend_metal` crate compiles
`native/metal_shim.mm` with `cc`. Bindgen wraps the C interface in
`native/include/product_os_metal_shim.h`. On other hosts, the public type reports
that the backend is unavailable.

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Compute observability

Enable `observability` to use `observability::ObservedDevice` for synchronization, vector addition and matrix multiplication. Use `observability::measure` around other host-selected initialization, transfer or dispatch boundaries. A host call returning does not establish completion of asynchronous device work.
