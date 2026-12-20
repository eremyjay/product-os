//! NVIDIA CUDA via CUDA Driver API + NVRTC (bindgen `sys` module).

use std::collections::HashMap;
use std::ffi::{c_void, CStr, CString};
use std::sync::{Arc, Once};

use super::sys;
use crate::runtime::{
    BlasLevel1F32, BlasLevel2F32, BlasLevel3F32, BlasTranspose, Capabilities, ComputeDevice,
    ComputeError, DeviceInfo, DeviceVendor, ElementwiseBinaryF32, ElementwiseUnaryF32,
    MatrixLayoutF32, MatrixLayoutF32Mut, ReductionF32, VectorAddF32,
};

const CUDA_SRC: &str = r#"
extern "C" __global__ void vec_binary(const float* a, const float* b, float* out, int n, int op) {
    int i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= n) return;
    float av = a[i], bv = b[i], r = 0.f;
    switch (op) {
        case 0: r = av + bv; break;
        case 1: r = av - bv; break;
        case 2: r = av * bv; break;
        case 3: r = av / bv; break;
        case 4: r = fminf(av, bv); break;
        case 5: r = fmaxf(av, bv); break;
        default: r = av + bv; break;
    }
    out[i] = r;
}

extern "C" __global__ void vec_unary(const float* a, float* out, int n, int op, float scalar) {
    int i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= n) return;
    float v = a[i], r = 0.f;
    switch (op) {
        case 0: r = -v; break;
        case 1: r = fabsf(v); break;
        case 2: r = sqrtf(v); break;
        case 3: r = expf(v); break;
        case 4: r = scalar * v; break;
        default: r = v; break;
    }
    out[i] = r;
}

extern "C" __global__ void axpy(const float* x, float* y, int n, float alpha) {
    int i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= n) return;
    y[i] = alpha * x[i] + y[i];
}

extern "C" __global__ void reduce_sum_block(const float* in, float* partial, int n) {
    __shared__ float smem[256];
    int tid = threadIdx.x;
    int bid = blockIdx.x;
    int tpg = blockDim.x;
    int base = bid * tpg;
    float v = (base + tid < n) ? in[base + tid] : 0.f;
    smem[tid] = v;
    __syncthreads();
    for (int s = tpg / 2; s > 0; s >>= 1) {
        if (tid < s) smem[tid] += smem[tid + s];
        __syncthreads();
    }
    if (tid == 0) partial[bid] = smem[0];
}

extern "C" __global__ void reduce_min_block(const float* in, float* partial, int n) {
    __shared__ float smem[256];
    int tid = threadIdx.x;
    int bid = blockIdx.x;
    int tpg = blockDim.x;
    int base = bid * tpg;
    float v = (base + tid < n) ? in[base + tid] : 1e38f;
    smem[tid] = v;
    __syncthreads();
    for (int s = tpg / 2; s > 0; s >>= 1) {
        if (tid < s) smem[tid] = fminf(smem[tid], smem[tid + s]);
        __syncthreads();
    }
    if (tid == 0) partial[bid] = smem[0];
}

extern "C" __global__ void reduce_max_block(const float* in, float* partial, int n) {
    __shared__ float smem[256];
    int tid = threadIdx.x;
    int bid = blockIdx.x;
    int tpg = blockDim.x;
    int base = bid * tpg;
    float v = (base + tid < n) ? in[base + tid] : -1e38f;
    smem[tid] = v;
    __syncthreads();
    for (int s = tpg / 2; s > 0; s >>= 1) {
        if (tid < s) smem[tid] = fmaxf(smem[tid], smem[tid + s]);
        __syncthreads();
    }
    if (tid == 0) partial[bid] = smem[0];
}

__device__ float Aat(const float* A, int lda, int trans, int i, int j) {
    return trans ? A[j * lda + i] : A[i * lda + j];
}

__device__ float Bat(const float* B, int ldb, int trans, int i, int j) {
    return trans ? B[j * ldb + i] : B[i * ldb + j];
}

extern "C" __global__ void gemv_naive(const float* A, const float* x, float* y, int trans_a, float alpha, float beta, int lda, int m, int n) {
    int row = blockIdx.x * blockDim.x + threadIdx.x;
    if (row >= m) return;
    float acc = 0.f;
    for (int j = 0; j < n; j++) acc += Aat(A, lda, trans_a, row, j) * x[j];
    y[row] = alpha * acc + beta * y[row];
}

extern "C" __global__ void gemm_naive(const float* A, const float* B, float* C, int trans_a, int trans_b, float alpha, float beta, int lda, int ldb, int ldc, int M, int N, int K) {
    int tid = blockIdx.x * blockDim.x + threadIdx.x;
    int total = M * N;
    if (tid >= total) return;
    int row = tid / N;
    int col = tid % N;
    float acc = 0.f;
    for (int kk = 0; kk < K; kk++)
        acc += Aat(A, lda, trans_a, row, kk) * Bat(B, ldb, trans_b, kk, col);
    int ix = row * ldc + col;
    C[ix] = alpha * acc + beta * C[ix];
}
"#;

static CUDA_DRIVER_INIT: Once = Once::new();

unsafe fn cu_err(r: sys::CUresult, ctx: &'static str) -> Result<(), ComputeError> {
    if r == sys::CUDA_SUCCESS {
        return Ok(());
    }
    let mut msg: *const i8 = std::ptr::null();
    let g = sys::cuGetErrorString(r, &mut msg);
    if g == sys::CUDA_SUCCESS && !msg.is_null() {
        let s = CStr::from_ptr(msg).to_string_lossy();
        return Err(ComputeError::Cuda(format!("{ctx}: {s}")));
    }
    Err(ComputeError::Cuda(format!("{ctx}: CUresult({r:?})")))
}

unsafe fn nvrtc_err(r: sys::nvrtcResult, ctx: &'static str) -> Result<(), ComputeError> {
    if r == sys::NVRTC_SUCCESS {
        return Ok(());
    }
    Err(ComputeError::Cuda(format!("{ctx}: nvrtcResult({r:?})")))
}

fn nvrtc_arch_cstring() -> CString {
    let v = std::env::var("PRODUCT_OS_COMPUTE_CUDA_ARCH").unwrap_or_else(|_| "compute_75".into());
    CString::new(format!("--gpu-architecture={v}")).unwrap_or_else(|_| CString::new("--gpu-architecture=compute_75").unwrap())
}

#[derive(Debug)]
pub(crate) struct CudaInner {
    device: sys::CUdevice,
    context: sys::CUcontext,
    module: sys::CUmodule,
    kernels: HashMap<&'static str, sys::CUfunction>,
}

unsafe impl Send for CudaInner {}
unsafe impl Sync for CudaInner {}

impl Drop for CudaInner {
    fn drop(&mut self) {
        unsafe {
            let _ = sys::cuCtxSetCurrent(self.context);
            let _ = sys::cuModuleUnload(self.module);
            let _ = sys::cuDevicePrimaryCtxRelease(self.device);
        }
    }
}

impl CudaInner {
    unsafe fn new(ordinal: usize) -> Result<Self, ComputeError> {
        CUDA_DRIVER_INIT.call_once(|| {
            let _ = sys::cuInit(0);
        });

        let mut dev: sys::CUdevice = 0;
        cu_err(
            sys::cuDeviceGet(&mut dev, ordinal as i32),
            "cuDeviceGet",
        )?;

        let mut ctx: sys::CUcontext = std::ptr::null_mut();
        cu_err(
            sys::cuDevicePrimaryCtxRetain(&mut ctx, dev),
            "cuDevicePrimaryCtxRetain",
        )?;
        cu_err(sys::cuCtxSetCurrent(ctx), "cuCtxSetCurrent")?;

        let name = CString::new("kernels.cu").map_err(|e| ComputeError::Cuda(e.to_string()))?;
        let src = CString::new(CUDA_SRC).map_err(|e| ComputeError::Cuda(e.to_string()))?;

        let mut prog: sys::nvrtcProgram = std::ptr::null_mut();
        nvrtc_err(
            sys::nvrtcCreateProgram(
                &mut prog,
                src.as_ptr(),
                name.as_ptr(),
                0,
                std::ptr::null(),
                std::ptr::null(),
            ),
            "nvrtcCreateProgram",
        )?;

        let arch = nvrtc_arch_cstring();
        let opts: [*const i8; 2] = [arch.as_ptr(), std::ptr::null()];
        let compile = sys::nvrtcCompileProgram(prog, 1, opts.as_ptr());
        if compile != sys::NVRTC_SUCCESS {
            let mut log_size: usize = 0;
            let _ = sys::nvrtcGetProgramLogSize(prog, &mut log_size);
            let mut log = vec![0u8; log_size.max(1)];
            let _ = sys::nvrtcGetProgramLog(prog, log.as_mut_ptr() as *mut i8);
            let _ = sys::nvrtcDestroyProgram(&mut prog);
            let log_s = String::from_utf8_lossy(&log);
            return Err(ComputeError::Cuda(format!(
                "nvrtcCompileProgram: {compile:?} log: {log_s}"
            )));
        }

        let mut ptx_size: usize = 0;
        nvrtc_err(
            sys::nvrtcGetPTXSize(prog, &mut ptx_size),
            "nvrtcGetPTXSize",
        )?;
        let mut ptx = vec![0u8; ptx_size];
        nvrtc_err(
            sys::nvrtcGetPTX(prog, ptx.as_mut_ptr() as *mut i8),
            "nvrtcGetPTX",
        )?;
        nvrtc_err(sys::nvrtcDestroyProgram(&mut prog), "nvrtcDestroyProgram")?;

        let mut module: sys::CUmodule = std::ptr::null_mut();
        cu_err(
            sys::cuModuleLoadData(&mut module, ptx.as_ptr().cast::<c_void>()),
            "cuModuleLoadData",
        )?;

        let names: &[&str] = &[
            "vec_binary",
            "vec_unary",
            "axpy",
            "reduce_sum_block",
            "reduce_min_block",
            "reduce_max_block",
            "gemv_naive",
            "gemm_naive",
        ];
        let mut kernels = HashMap::new();
        for &nm in names {
            let sym = CString::new(nm).map_err(|e| ComputeError::Cuda(e.to_string()))?;
            let mut f: sys::CUfunction = std::ptr::null_mut();
            cu_err(
                sys::cuModuleGetFunction(&mut f, module, sym.as_ptr()),
                "cuModuleGetFunction",
            )?;
            kernels.insert(nm, f);
        }

        Ok(Self {
            device: dev,
            context: ctx,
            module,
            kernels,
        })
    }

    unsafe fn k(&self, name: &'static str) -> Result<sys::CUfunction, ComputeError> {
        self.kernels
            .get(name)
            .copied()
            .ok_or_else(|| ComputeError::Cuda(format!("missing kernel {name}")))
    }

    unsafe fn set_ctx(&self) -> Result<(), ComputeError> {
        cu_err(
            sys::cuCtxSetCurrent(self.context),
            "cuCtxSetCurrent",
        )
    }

    unsafe fn launch_1d(
        &self,
        kernel: sys::CUfunction,
        threads: u32,
        n: usize,
        args: &mut [*mut c_void],
    ) -> Result<(), ComputeError> {
        self.set_ctx()?;
        let grid = ((n as u32) + threads - 1) / threads;
        cu_err(
            sys::cuLaunchKernel(
                kernel,
                grid.max(1),
                1,
                1,
                threads,
                1,
                1,
                0,
                std::ptr::null_mut(),
                args.as_mut_ptr(),
                std::ptr::null_mut(),
            ),
            "cuLaunchKernel",
        )?;
        cu_err(sys::cuCtxSynchronize(), "cuCtxSynchronize")
    }

    unsafe fn reduce_loop(
        &self,
        kernel: sys::CUfunction,
        host_in: &[f32],
    ) -> Result<f32, ComputeError> {
        self.set_ctx()?;
        const TPG: u32 = 256;
        let mut cur_n = host_in.len();
        if cur_n == 0 {
            return Err(ComputeError::InvalidArgument("empty reduction"));
        }
        let bytes = cur_n * core::mem::size_of::<f32>();
        let mut d_in: sys::CUdeviceptr = 0;
        cu_err(sys::cuMemAlloc_v2(&mut d_in, bytes), "cuMemAlloc reduce")?;
        cu_err(
            sys::cuMemcpyHtoD_v2(d_in, host_in.as_ptr().cast(), bytes),
            "cuMemcpyHtoD reduce",
        )?;

        let max_blocks = (cur_n + TPG as usize - 1) / (TPG as usize) + 4;
        let mut d_out: sys::CUdeviceptr = 0;
        cu_err(
            sys::cuMemAlloc_v2(&mut d_out, max_blocks * core::mem::size_of::<f32>()),
            "cuMemAlloc partial",
        )?;

        loop {
            let blocks = ((cur_n as u32) + TPG - 1) / TPG;
            let mut ni = cur_n as i32;
            let mut args: [*mut c_void; 3] = [
                (&mut d_in as *mut sys::CUdeviceptr).cast(),
                (&mut d_out as *mut sys::CUdeviceptr).cast(),
                (&mut ni as *mut i32).cast(),
            ];
            cu_err(
                sys::cuLaunchKernel(
                    kernel,
                    blocks.max(1),
                    1,
                    1,
                    TPG,
                    1,
                    1,
                    0,
                    std::ptr::null_mut(),
                    args.as_mut_ptr(),
                    std::ptr::null_mut(),
                ),
                "cuLaunchKernel reduce",
            )?;
            cu_err(sys::cuCtxSynchronize(), "cuCtxSynchronize reduce")?;
            if blocks == 1 {
                let mut out = 0f32;
                cu_err(
                    sys::cuMemcpyDtoH_v2(
                        (&mut out as *mut f32).cast(),
                        d_out,
                        core::mem::size_of::<f32>(),
                    ),
                    "cuMemcpyDtoH scalar",
                )?;
                let _ = sys::cuMemFree_v2(d_in);
                let _ = sys::cuMemFree_v2(d_out);
                return Ok(out);
            }
            let old_in = d_in;
            d_in = d_out;
            let next_out_blocks = ((blocks as usize) + TPG as usize - 1) / (TPG as usize) + 4;
            d_out = 0;
            cu_err(
                sys::cuMemAlloc_v2(
                    &mut d_out,
                    next_out_blocks * core::mem::size_of::<f32>(),
                ),
                "cuMemAlloc partial2",
            )?;
            let _ = sys::cuMemFree_v2(old_in);
            cur_n = blocks as usize;
        }
    }

    /// Allocate device memory for `len` floats (uninitialized).
    pub(crate) unsafe fn mem_alloc_f32(&self, len: usize) -> Result<sys::CUdeviceptr, ComputeError> {
        if len == 0 {
            return Err(ComputeError::InvalidArgument(
                "mem_alloc_f32: len must be > 0",
            ));
        }
        self.set_ctx()?;
        let bytes = len
            .checked_mul(core::mem::size_of::<f32>())
            .ok_or(ComputeError::InvalidArgument("mem_alloc_f32 overflow"))?;
        let mut p: sys::CUdeviceptr = 0;
        cu_err(sys::cuMemAlloc_v2(&mut p, bytes), "cuMemAlloc device buffer")?;
        Ok(p)
    }

    pub(crate) unsafe fn mem_free(&self, p: sys::CUdeviceptr) -> Result<(), ComputeError> {
        if p == 0 {
            return Ok(());
        }
        self.set_ctx()?;
        cu_err(sys::cuMemFree_v2(p), "cuMemFree device buffer")
    }

    pub(crate) unsafe fn memcpy_h2d_f32(
        &self,
        dst_base: sys::CUdeviceptr,
        dst_float_offset: usize,
        src: &[f32],
    ) -> Result<(), ComputeError> {
        if src.is_empty() {
            return Ok(());
        }
        self.set_ctx()?;
        let off = dst_float_offset
            .checked_mul(core::mem::size_of::<f32>())
            .ok_or(ComputeError::InvalidArgument("memcpy_h2d_f32 overflow"))?;
        let bytes = src
            .len()
            .checked_mul(core::mem::size_of::<f32>())
            .ok_or(ComputeError::InvalidArgument("memcpy_h2d_f32 overflow"))?;
        let dst = (dst_base as u64)
            .checked_add(off as u64)
            .ok_or(ComputeError::InvalidArgument("memcpy_h2d_f32 overflow"))?
            as sys::CUdeviceptr;
        cu_err(
            sys::cuMemcpyHtoD_v2(dst, src.as_ptr().cast(), bytes),
            "cuMemcpyHtoD device buffer",
        )
    }

    pub(crate) unsafe fn memcpy_d2h_f32(
        &self,
        src_base: sys::CUdeviceptr,
        src_float_offset: usize,
        dst: &mut [f32],
    ) -> Result<(), ComputeError> {
        if dst.is_empty() {
            return Ok(());
        }
        self.set_ctx()?;
        let off = src_float_offset
            .checked_mul(core::mem::size_of::<f32>())
            .ok_or(ComputeError::InvalidArgument("memcpy_d2h_f32 overflow"))?;
        let bytes = dst
            .len()
            .checked_mul(core::mem::size_of::<f32>())
            .ok_or(ComputeError::InvalidArgument("memcpy_d2h_f32 overflow"))?;
        let src = (src_base as u64)
            .checked_add(off as u64)
            .ok_or(ComputeError::InvalidArgument("memcpy_d2h_f32 overflow"))?
            as sys::CUdeviceptr;
        cu_err(
            sys::cuMemcpyDtoH_v2(dst.as_mut_ptr().cast(), src, bytes),
            "cuMemcpyDtoH device buffer",
        )
    }

    pub(crate) unsafe fn launch_gemm_naive(
        &self,
        d_a: sys::CUdeviceptr,
        d_b: sys::CUdeviceptr,
        d_c: sys::CUdeviceptr,
        trans_a: i32,
        trans_b: i32,
        alpha: f32,
        beta: f32,
        lda: i32,
        ldb: i32,
        ldc: i32,
        m: i32,
        n: i32,
        k: i32,
    ) -> Result<(), ComputeError> {
        self.set_ctx()?;
        let mut d_aa = d_a;
        let mut d_bb = d_b;
        let mut d_cc = d_c;
        let mut ta = trans_a;
        let mut tb = trans_b;
        let mut al = alpha;
        let mut be = beta;
        let mut lda_m = lda;
        let mut ldb_m = ldb;
        let mut ldc_m = ldc;
        let mut mm = m;
        let mut nn = n;
        let mut kk = k;
        let mut args: [*mut c_void; 13] = [
            (&mut d_aa as *mut sys::CUdeviceptr).cast(),
            (&mut d_bb as *mut sys::CUdeviceptr).cast(),
            (&mut d_cc as *mut sys::CUdeviceptr).cast(),
            (&mut ta as *mut i32).cast(),
            (&mut tb as *mut i32).cast(),
            (&mut al as *mut f32).cast(),
            (&mut be as *mut f32).cast(),
            (&mut lda_m as *mut i32).cast(),
            (&mut ldb_m as *mut i32).cast(),
            (&mut ldc_m as *mut i32).cast(),
            (&mut mm as *mut i32).cast(),
            (&mut nn as *mut i32).cast(),
            (&mut kk as *mut i32).cast(),
        ];
        let kfn = self.k("gemm_naive")?;
        let total = (m as usize).saturating_mul(n as usize);
        self.launch_1d(kfn, 256, total, &mut args)
    }
}

/// CUDA device bound to a single GPU ordinal (CUDA Driver API + NVRTC).
pub struct CudaDevice {
    pub(crate) inner: Arc<CudaInner>,
    info: DeviceInfo,
}

impl CudaDevice {
    /// Open the GPU at `ordinal` (0 is the first CUDA device).
    pub fn new(ordinal: usize) -> Result<Arc<Self>, ComputeError> {
        let inner = unsafe { CudaInner::new(ordinal)? };

        let mut name_buf = vec![0i8; 256];
        let name = unsafe {
            let r = sys::cuDeviceGetName(
                name_buf.as_mut_ptr(),
                name_buf.len() as i32,
                inner.device,
            );
            if r != sys::CUDA_SUCCESS {
                format!("CUDA device {ordinal}")
            } else {
                CStr::from_ptr(name_buf.as_ptr())
                    .to_string_lossy()
                    .into_owned()
            }
        };

        let info = DeviceInfo {
            name,
            vendor: DeviceVendor::Nvidia,
            capabilities: Capabilities::SIMD_F32
                | Capabilities::GPU_COMPUTE
                | Capabilities::ELEMENTWISE_F32
                | Capabilities::REDUCTION_F32
                | Capabilities::BLAS_F32
                | Capabilities::DEVICE_BUFFER_F32,
        };

        Ok(Arc::new(Self {
            inner: Arc::new(inner),
            info,
        }))
    }

    unsafe fn launch_vec_binary(
        &self,
        op: i32,
        a: &[f32],
        b: &[f32],
        out: &mut [f32],
    ) -> Result<(), ComputeError> {
        let n = a.len();
        if n != b.len() || n != out.len() {
            return Err(ComputeError::InvalidArgument(
                "a, b, and out must have the same length",
            ));
        }
        if n == 0 {
            return Ok(());
        }
        self.inner.set_ctx()?;
        let bytes = n * core::mem::size_of::<f32>();
        let mut d_a: sys::CUdeviceptr = 0;
        let mut d_b: sys::CUdeviceptr = 0;
        let mut d_o: sys::CUdeviceptr = 0;
        cu_err(sys::cuMemAlloc_v2(&mut d_a, bytes), "cuMemAlloc a")?;
        cu_err(sys::cuMemAlloc_v2(&mut d_b, bytes), "cuMemAlloc b")?;
        cu_err(sys::cuMemAlloc_v2(&mut d_o, bytes), "cuMemAlloc out")?;
        cu_err(
            sys::cuMemcpyHtoD_v2(d_a, a.as_ptr().cast(), bytes),
            "cuMemcpyHtoD a",
        )?;
        cu_err(
            sys::cuMemcpyHtoD_v2(d_b, b.as_ptr().cast(), bytes),
            "cuMemcpyHtoD b",
        )?;
        let mut ni = n as i32;
        let mut opi = op;
        let mut args: [*mut c_void; 5] = [
            (&mut d_a as *mut sys::CUdeviceptr).cast(),
            (&mut d_b as *mut sys::CUdeviceptr).cast(),
            (&mut d_o as *mut sys::CUdeviceptr).cast(),
            (&mut ni as *mut i32).cast(),
            (&mut opi as *mut i32).cast(),
        ];
        let k = self.inner.k("vec_binary")?;
        const THREADS: u32 = 256;
        self.inner.launch_1d(k, THREADS, n, &mut args)?;
        cu_err(
            sys::cuMemcpyDtoH_v2(out.as_mut_ptr().cast(), d_o, bytes),
            "cuMemcpyDtoH",
        )?;
        let _ = sys::cuMemFree_v2(d_a);
        let _ = sys::cuMemFree_v2(d_b);
        let _ = sys::cuMemFree_v2(d_o);
        Ok(())
    }

    unsafe fn launch_vec_unary(
        &self,
        op: i32,
        scalar: f32,
        a: &[f32],
        out: &mut [f32],
    ) -> Result<(), ComputeError> {
        let n = a.len();
        if n != out.len() {
            return Err(ComputeError::InvalidArgument(
                "a and out must have the same length",
            ));
        }
        if n == 0 {
            return Ok(());
        }
        self.inner.set_ctx()?;
        let bytes = n * core::mem::size_of::<f32>();
        let mut d_a: sys::CUdeviceptr = 0;
        let mut d_o: sys::CUdeviceptr = 0;
        cu_err(sys::cuMemAlloc_v2(&mut d_a, bytes), "cuMemAlloc a")?;
        cu_err(sys::cuMemAlloc_v2(&mut d_o, bytes), "cuMemAlloc out")?;
        cu_err(
            sys::cuMemcpyHtoD_v2(d_a, a.as_ptr().cast(), bytes),
            "cuMemcpyHtoD a",
        )?;
        let mut ni = n as i32;
        let mut opi = op;
        let mut sc = scalar;
        let mut args: [*mut c_void; 5] = [
            (&mut d_a as *mut sys::CUdeviceptr).cast(),
            (&mut d_o as *mut sys::CUdeviceptr).cast(),
            (&mut ni as *mut i32).cast(),
            (&mut opi as *mut i32).cast(),
            (&mut sc as *mut f32).cast(),
        ];
        let k = self.inner.k("vec_unary")?;
        const THREADS: u32 = 256;
        self.inner.launch_1d(k, THREADS, n, &mut args)?;
        cu_err(
            sys::cuMemcpyDtoH_v2(out.as_mut_ptr().cast(), d_o, bytes),
            "cuMemcpyDtoH",
        )?;
        let _ = sys::cuMemFree_v2(d_a);
        let _ = sys::cuMemFree_v2(d_o);
        Ok(())
    }
}

impl ComputeDevice for CudaDevice {
    fn info(&self) -> DeviceInfo {
        self.info.clone()
    }

    fn synchronize(&self) -> Result<(), ComputeError> {
        unsafe {
            cu_err(
                sys::cuCtxSetCurrent(self.inner.context),
                "cuCtxSetCurrent(synchronize)",
            )?;
            cu_err(sys::cuCtxSynchronize(), "cuCtxSynchronize")
        }
    }
}

impl VectorAddF32 for CudaDevice {
    fn vector_add_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        unsafe { self.launch_vec_binary(0, a, b, out) }
    }
}

impl ElementwiseBinaryF32 for CudaDevice {
    fn vector_sub_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        unsafe { self.launch_vec_binary(1, a, b, out) }
    }
    fn vector_mul_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        unsafe { self.launch_vec_binary(2, a, b, out) }
    }
    fn vector_div_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        unsafe { self.launch_vec_binary(3, a, b, out) }
    }
    fn vector_min_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        unsafe { self.launch_vec_binary(4, a, b, out) }
    }
    fn vector_max_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        unsafe { self.launch_vec_binary(5, a, b, out) }
    }
}

impl ElementwiseUnaryF32 for CudaDevice {
    fn vector_neg_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        unsafe { self.launch_vec_unary(0, 0.0, a, out) }
    }
    fn vector_abs_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        unsafe { self.launch_vec_unary(1, 0.0, a, out) }
    }
    fn vector_sqrt_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        unsafe { self.launch_vec_unary(2, 0.0, a, out) }
    }
    fn vector_exp_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        unsafe { self.launch_vec_unary(3, 0.0, a, out) }
    }
    fn vector_mul_scalar_f32(
        &self,
        s: f32,
        a: &[f32],
        out: &mut [f32],
    ) -> Result<(), ComputeError> {
        unsafe { self.launch_vec_unary(4, s, a, out) }
    }
}

impl ReductionF32 for CudaDevice {
    fn vector_sum_f32(&self, a: &[f32]) -> Result<f32, ComputeError> {
        if a.is_empty() {
            return Err(ComputeError::InvalidArgument(
                "vector_sum_f32 requires non-empty slice",
            ));
        }
        unsafe {
            let k = self.inner.k("reduce_sum_block")?;
            self.inner.reduce_loop(k, a)
        }
    }

    fn vector_dot_f32(&self, a: &[f32], b: &[f32]) -> Result<f32, ComputeError> {
        if a.is_empty() || a.len() != b.len() {
            return Err(ComputeError::InvalidArgument(
                "vector_dot_f32 requires equal non-empty lengths",
            ));
        }
        let mut tmp = vec![0f32; a.len()];
        unsafe {
            self.launch_vec_binary(2, a, b, &mut tmp)?;
            self.vector_sum_f32(&tmp)
        }
    }

    fn reduce_min_f32(&self, a: &[f32]) -> Result<f32, ComputeError> {
        if a.is_empty() {
            return Err(ComputeError::InvalidArgument(
                "reduce_min_f32 requires non-empty slice",
            ));
        }
        unsafe {
            let k = self.inner.k("reduce_min_block")?;
            self.inner.reduce_loop(k, a)
        }
    }

    fn reduce_max_f32(&self, a: &[f32]) -> Result<f32, ComputeError> {
        if a.is_empty() {
            return Err(ComputeError::InvalidArgument(
                "reduce_max_f32 requires non-empty slice",
            ));
        }
        unsafe {
            let k = self.inner.k("reduce_max_block")?;
            self.inner.reduce_loop(k, a)
        }
    }
}

impl BlasLevel1F32 for CudaDevice {
    fn axpy_f32(&self, alpha: f32, x: &[f32], y: &mut [f32]) -> Result<(), ComputeError> {
        let n = x.len();
        if n != y.len() {
            return Err(ComputeError::InvalidArgument(
                "x and y must have the same length",
            ));
        }
        if n == 0 {
            return Ok(());
        }
        unsafe {
            self.inner.set_ctx()?;
            let bytes = n * core::mem::size_of::<f32>();
            let mut d_x: sys::CUdeviceptr = 0;
            let mut d_y: sys::CUdeviceptr = 0;
            cu_err(sys::cuMemAlloc_v2(&mut d_x, bytes), "cuMemAlloc x")?;
            cu_err(sys::cuMemAlloc_v2(&mut d_y, bytes), "cuMemAlloc y")?;
            cu_err(
                sys::cuMemcpyHtoD_v2(d_x, x.as_ptr().cast(), bytes),
                "cuMemcpyHtoD x",
            )?;
            cu_err(
                sys::cuMemcpyHtoD_v2(d_y, y.as_ptr().cast(), bytes),
                "cuMemcpyHtoD y",
            )?;
            let mut ni = n as i32;
            let mut al = alpha;
            let mut args: [*mut c_void; 4] = [
                (&mut d_x as *mut sys::CUdeviceptr).cast(),
                (&mut d_y as *mut sys::CUdeviceptr).cast(),
                (&mut ni as *mut i32).cast(),
                (&mut al as *mut f32).cast(),
            ];
            let k = self.inner.k("axpy")?;
            self.inner.launch_1d(k, 256, n, &mut args)?;
            cu_err(
                sys::cuMemcpyDtoH_v2(y.as_mut_ptr().cast(), d_y, bytes),
                "cuMemcpyDtoH y",
            )?;
            let _ = sys::cuMemFree_v2(d_x);
            let _ = sys::cuMemFree_v2(d_y);
            Ok(())
        }
    }
}

pub(crate) fn trans_i32(t: BlasTranspose) -> i32 {
    match t {
        BlasTranspose::NoTrans => 0,
        BlasTranspose::Trans => 1,
    }
}

impl BlasLevel2F32 for CudaDevice {
    fn gemv_f32(
        &self,
        trans_a: BlasTranspose,
        alpha: f32,
        a: MatrixLayoutF32<'_>,
        x: &[f32],
        beta: f32,
        y: &mut [f32],
    ) -> Result<(), ComputeError> {
        let (m, n) = a.logical_dims(trans_a);
        let expect_x = match trans_a {
            BlasTranspose::NoTrans => n,
            BlasTranspose::Trans => m,
        };
        let expect_y = match trans_a {
            BlasTranspose::NoTrans => m,
            BlasTranspose::Trans => n,
        };
        if x.len() < expect_x || y.len() < expect_y {
            return Err(ComputeError::InvalidArgument(
                "gemv_f32: incompatible matrix or vector lengths",
            ));
        }
        unsafe {
            self.inner.set_ctx()?;
            let a_elems = a.rows * a.ld;
            let a_bytes = a_elems * core::mem::size_of::<f32>();
            let mut d_a: sys::CUdeviceptr = 0;
            let mut d_x: sys::CUdeviceptr = 0;
            let mut d_y: sys::CUdeviceptr = 0;
            cu_err(sys::cuMemAlloc_v2(&mut d_a, a_bytes), "cuMemAlloc A")?;
            cu_err(
                sys::cuMemcpyHtoD_v2(d_a, a.data.as_ptr().cast(), a_bytes),
                "cuMemcpyHtoD A",
            )?;
            let xb = expect_x * core::mem::size_of::<f32>();
            let yb = expect_y * core::mem::size_of::<f32>();
            cu_err(sys::cuMemAlloc_v2(&mut d_x, xb), "cuMemAlloc x")?;
            cu_err(sys::cuMemAlloc_v2(&mut d_y, yb), "cuMemAlloc y")?;
            cu_err(
                sys::cuMemcpyHtoD_v2(d_x, x.as_ptr().cast(), xb),
                "cuMemcpyHtoD x",
            )?;
            cu_err(
                sys::cuMemcpyHtoD_v2(d_y, y.as_ptr().cast(), yb),
                "cuMemcpyHtoD y",
            )?;
            let mut ta = trans_i32(trans_a);
            let mut al = alpha;
            let mut be = beta;
            let mut lda = a.ld as i32;
            let mut mm = m as i32;
            let mut nn = n as i32;
            let mut args: [*mut c_void; 9] = [
                (&mut d_a as *mut sys::CUdeviceptr).cast(),
                (&mut d_x as *mut sys::CUdeviceptr).cast(),
                (&mut d_y as *mut sys::CUdeviceptr).cast(),
                (&mut ta as *mut i32).cast(),
                (&mut al as *mut f32).cast(),
                (&mut be as *mut f32).cast(),
                (&mut lda as *mut i32).cast(),
                (&mut mm as *mut i32).cast(),
                (&mut nn as *mut i32).cast(),
            ];
            let k = self.inner.k("gemv_naive")?;
            self.inner.launch_1d(k, 256, m, &mut args)?;
            cu_err(
                sys::cuMemcpyDtoH_v2(y.as_mut_ptr().cast(), d_y, yb),
                "cuMemcpyDtoH y",
            )?;
            let _ = sys::cuMemFree_v2(d_a);
            let _ = sys::cuMemFree_v2(d_x);
            let _ = sys::cuMemFree_v2(d_y);
            Ok(())
        }
    }
}

impl BlasLevel3F32 for CudaDevice {
    fn gemm_f32(
        &self,
        trans_a: BlasTranspose,
        trans_b: BlasTranspose,
        alpha: f32,
        a: MatrixLayoutF32<'_>,
        b: MatrixLayoutF32<'_>,
        beta: f32,
        mut c: MatrixLayoutF32Mut<'_>,
    ) -> Result<(), ComputeError> {
        let (m, k) = a.logical_dims(trans_a);
        let (k2, n) = b.logical_dims(trans_b);
        if k != k2 {
            return Err(ComputeError::InvalidArgument(
                "gemm_f32: inner dimensions of op(A) and op(B) must match",
            ));
        }
        let (cm, cn) = c.logical_dims(BlasTranspose::NoTrans);
        if cm != m || cn != n {
            return Err(ComputeError::InvalidArgument(
                "gemm_f32: C logical shape must be m x n",
            ));
        }
        unsafe {
            self.inner.set_ctx()?;
            let a_bytes = a.rows * a.ld * core::mem::size_of::<f32>();
            let b_bytes = b.rows * b.ld * core::mem::size_of::<f32>();
            let c_bytes = c.rows * c.ld * core::mem::size_of::<f32>();
            let mut d_a: sys::CUdeviceptr = 0;
            let mut d_b: sys::CUdeviceptr = 0;
            let mut d_c: sys::CUdeviceptr = 0;
            cu_err(sys::cuMemAlloc_v2(&mut d_a, a_bytes), "cuMemAlloc A")?;
            cu_err(sys::cuMemAlloc_v2(&mut d_b, b_bytes), "cuMemAlloc B")?;
            cu_err(sys::cuMemAlloc_v2(&mut d_c, c_bytes), "cuMemAlloc C")?;
            cu_err(
                sys::cuMemcpyHtoD_v2(d_a, a.data.as_ptr().cast(), a_bytes),
                "cuMemcpyHtoD A",
            )?;
            cu_err(
                sys::cuMemcpyHtoD_v2(d_b, b.data.as_ptr().cast(), b_bytes),
                "cuMemcpyHtoD B",
            )?;
            cu_err(
                sys::cuMemcpyHtoD_v2(d_c, c.data.as_ptr().cast(), c_bytes),
                "cuMemcpyHtoD C",
            )?;
            self.inner.launch_gemm_naive(
                d_a,
                d_b,
                d_c,
                trans_i32(trans_a),
                trans_i32(trans_b),
                alpha,
                beta,
                a.ld as i32,
                b.ld as i32,
                c.ld as i32,
                m as i32,
                n as i32,
                k as i32,
            )?;
            cu_err(
                sys::cuMemcpyDtoH_v2(c.data.as_mut_ptr().cast(), d_c, c_bytes),
                "cuMemcpyDtoH C",
            )?;
            let _ = sys::cuMemFree_v2(d_a);
            let _ = sys::cuMemFree_v2(d_b);
            let _ = sys::cuMemFree_v2(d_c);
            Ok(())
        }
    }
}
