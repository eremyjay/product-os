//! Apple Metal via C/Objective-C++ shim (`native/metal_shim.mm`) + bindgen.

use std::ffi::c_char;
use std::ptr::null_mut;
use std::sync::Arc;

use super::sys;
use crate::runtime::{
    BlasLevel1F32, BlasLevel2F32, BlasLevel3F32, BlasTranspose, Capabilities, ComputeDevice,
    ComputeError, DeviceInfo, DeviceVendor, ElementwiseBinaryF32, ElementwiseUnaryF32,
    MatrixLayoutF32, MatrixLayoutF32Mut, ReductionF32, VectorAddF32,
};

#[derive(Debug)]
pub(crate) struct MetalCtx(pub(crate) *mut sys::PoMetalCtx);

unsafe impl Send for MetalCtx {}
unsafe impl Sync for MetalCtx {}

impl Drop for MetalCtx {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                sys::po_metal_ctx_free(self.0);
                self.0 = null_mut();
            }
        }
    }
}

fn read_err(buf: &[u8]) -> String {
    let n = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

pub(crate) fn trans_i32(t: BlasTranspose) -> i32 {
    match t {
        BlasTranspose::NoTrans => 0,
        BlasTranspose::Trans => 1,
    }
}

fn metal_err(err: &[u8]) -> ComputeError {
    ComputeError::Metal(read_err(err))
}

/// Default Metal device using the native shim pipeline (`vec_add` kernel).
pub struct MetalDevice {
    pub(crate) ctx: Arc<MetalCtx>,
    info: DeviceInfo,
}

impl MetalDevice {
    /// Creates the system default Metal device and compiles the bundled compute kernels.
    pub fn new_system_default() -> Result<Arc<Self>, ComputeError> {
        let mut err = vec![0u8; 512];
        let p = unsafe {
            sys::po_metal_ctx_create(err.as_mut_ptr().cast::<c_char>(), err.len())
        };
        if p.is_null() {
            return Err(ComputeError::Metal(read_err(&err)));
        }
        let info = DeviceInfo {
            name: "Metal (native shim)".into(),
            vendor: DeviceVendor::Apple,
            capabilities: Capabilities::SIMD_F32
                | Capabilities::GPU_COMPUTE
                | Capabilities::ELEMENTWISE_F32
                | Capabilities::REDUCTION_F32
                | Capabilities::BLAS_F32
                | Capabilities::DEVICE_BUFFER_F32,
        };
        Ok(Arc::new(Self {
            ctx: Arc::new(MetalCtx(p)),
            info,
        }))
    }

    fn call_binary(
        &self,
        op: u32,
        a: &[f32],
        b: &[f32],
        out: &mut [f32],
    ) -> Result<(), ComputeError> {
        if a.len() != b.len() || a.len() != out.len() {
            return Err(ComputeError::InvalidArgument(
                "a, b, and out must have the same length",
            ));
        }
        let n = a.len();
        if n == 0 {
            return Ok(());
        }
        let mut err = vec![0u8; 512];
        let rc = unsafe {
            sys::po_metal_vec_binary_f32(
                self.ctx.0,
                op as sys::PoMetalBinaryOp,
                a.as_ptr(),
                b.as_ptr(),
                out.as_mut_ptr(),
                n,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        if rc != 0 {
            return Err(metal_err(&err));
        }
        Ok(())
    }

    fn call_unary(
        &self,
        op: u32,
        scalar: f32,
        a: &[f32],
        out: &mut [f32],
    ) -> Result<(), ComputeError> {
        if a.len() != out.len() {
            return Err(ComputeError::InvalidArgument(
                "a and out must have the same length",
            ));
        }
        let n = a.len();
        if n == 0 {
            return Ok(());
        }
        let mut err = vec![0u8; 512];
        let rc = unsafe {
            sys::po_metal_vec_unary_f32(
                self.ctx.0,
                op as sys::PoMetalUnaryOp,
                scalar,
                a.as_ptr(),
                out.as_mut_ptr(),
                n,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        if rc != 0 {
            return Err(metal_err(&err));
        }
        Ok(())
    }
}

impl ComputeDevice for MetalDevice {
    fn info(&self) -> DeviceInfo {
        self.info.clone()
    }

    fn synchronize(&self) -> Result<(), ComputeError> {
        Ok(())
    }
}

impl VectorAddF32 for MetalDevice {
    fn vector_add_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        self.call_binary(0, a, b, out)
    }
}

impl ElementwiseBinaryF32 for MetalDevice {
    fn vector_sub_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        self.call_binary(1, a, b, out)
    }

    fn vector_mul_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        self.call_binary(2, a, b, out)
    }

    fn vector_div_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        self.call_binary(3, a, b, out)
    }

    fn vector_min_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        self.call_binary(4, a, b, out)
    }

    fn vector_max_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        self.call_binary(5, a, b, out)
    }
}

impl ElementwiseUnaryF32 for MetalDevice {
    fn vector_neg_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        self.call_unary(0, 0.0, a, out)
    }

    fn vector_abs_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        self.call_unary(1, 0.0, a, out)
    }

    fn vector_sqrt_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        self.call_unary(2, 0.0, a, out)
    }

    fn vector_exp_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        self.call_unary(3, 0.0, a, out)
    }

    fn vector_mul_scalar_f32(
        &self,
        s: f32,
        a: &[f32],
        out: &mut [f32],
    ) -> Result<(), ComputeError> {
        self.call_unary(4, s, a, out)
    }
}

impl ReductionF32 for MetalDevice {
    fn vector_sum_f32(&self, a: &[f32]) -> Result<f32, ComputeError> {
        if a.is_empty() {
            return Err(ComputeError::InvalidArgument(
                "vector_sum_f32 requires non-empty slice",
            ));
        }
        let mut out = 0f32;
        let mut err = vec![0u8; 512];
        let rc = unsafe {
            sys::po_metal_reduce_sum_f32(
                self.ctx.0,
                a.as_ptr(),
                a.len(),
                &mut out,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        if rc != 0 {
            return Err(metal_err(&err));
        }
        Ok(out)
    }

    fn vector_dot_f32(&self, a: &[f32], b: &[f32]) -> Result<f32, ComputeError> {
        if a.is_empty() || a.len() != b.len() {
            return Err(ComputeError::InvalidArgument(
                "vector_dot_f32 requires equal non-empty lengths",
            ));
        }
        let mut out = 0f32;
        let mut err = vec![0u8; 512];
        let rc = unsafe {
            sys::po_metal_reduce_dot_f32(
                self.ctx.0,
                a.as_ptr(),
                b.as_ptr(),
                a.len(),
                &mut out,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        if rc != 0 {
            return Err(metal_err(&err));
        }
        Ok(out)
    }

    fn reduce_min_f32(&self, a: &[f32]) -> Result<f32, ComputeError> {
        if a.is_empty() {
            return Err(ComputeError::InvalidArgument(
                "reduce_min_f32 requires non-empty slice",
            ));
        }
        let mut out = 0f32;
        let mut err = vec![0u8; 512];
        let rc = unsafe {
            sys::po_metal_reduce_min_f32(
                self.ctx.0,
                a.as_ptr(),
                a.len(),
                &mut out,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        if rc != 0 {
            return Err(metal_err(&err));
        }
        Ok(out)
    }

    fn reduce_max_f32(&self, a: &[f32]) -> Result<f32, ComputeError> {
        if a.is_empty() {
            return Err(ComputeError::InvalidArgument(
                "reduce_max_f32 requires non-empty slice",
            ));
        }
        let mut out = 0f32;
        let mut err = vec![0u8; 512];
        let rc = unsafe {
            sys::po_metal_reduce_max_f32(
                self.ctx.0,
                a.as_ptr(),
                a.len(),
                &mut out,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        if rc != 0 {
            return Err(metal_err(&err));
        }
        Ok(out)
    }
}

impl BlasLevel1F32 for MetalDevice {
    fn axpy_f32(&self, alpha: f32, x: &[f32], y: &mut [f32]) -> Result<(), ComputeError> {
        if x.len() != y.len() {
            return Err(ComputeError::InvalidArgument(
                "x and y must have the same length",
            ));
        }
        let n = x.len();
        if n == 0 {
            return Ok(());
        }
        let mut err = vec![0u8; 512];
        let rc = unsafe {
            sys::po_metal_axpy_f32(
                self.ctx.0,
                alpha,
                x.as_ptr(),
                y.as_mut_ptr(),
                n,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        if rc != 0 {
            return Err(metal_err(&err));
        }
        Ok(())
    }
}

impl BlasLevel2F32 for MetalDevice {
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
        let mut err = vec![0u8; 512];
        let rc = unsafe {
            sys::po_metal_gemv_f32(
                self.ctx.0,
                trans_i32(trans_a),
                alpha,
                a.data.as_ptr(),
                a.ld as u32,
                a.rows as u32,
                a.cols as u32,
                x.as_ptr(),
                beta,
                y.as_mut_ptr(),
                expect_y as u32,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        if rc != 0 {
            return Err(metal_err(&err));
        }
        Ok(())
    }
}

impl BlasLevel3F32 for MetalDevice {
    fn gemm_f32(
        &self,
        trans_a: BlasTranspose,
        trans_b: BlasTranspose,
        alpha: f32,
        a: MatrixLayoutF32<'_>,
        b: MatrixLayoutF32<'_>,
        beta: f32,
        c: MatrixLayoutF32Mut<'_>,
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
        let mut err = vec![0u8; 512];
        let rc = unsafe {
            sys::po_metal_gemm_f32(
                self.ctx.0,
                trans_i32(trans_a),
                trans_i32(trans_b),
                alpha,
                a.data.as_ptr(),
                a.ld as u32,
                a.rows as u32,
                a.cols as u32,
                b.data.as_ptr(),
                b.ld as u32,
                b.rows as u32,
                b.cols as u32,
                beta,
                c.data.as_mut_ptr(),
                c.ld as u32,
                c.rows as u32,
                c.cols as u32,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        if rc != 0 {
            return Err(metal_err(&err));
        }
        Ok(())
    }
}
