//! Default CPU device: host memory plus `wide` SIMD execution.

use wide::f32x4;

use crate::runtime::{
    BlasLevel1F32, BlasLevel2F32, BlasLevel3F32, BlasTranspose, Capabilities, ComputeDevice,
    ComputeError, DeviceInfo, DeviceVendor, ElementwiseBinaryF32, ElementwiseUnaryF32,
    MatrixLayoutF32, MatrixLayoutF32Mut, ReductionF32, VectorAddF32,
};

/// CPU device using portable SIMD (`wide`) for `f32` vector kernels.
#[derive(Debug)]
pub struct CpuSimdDevice {
    info: DeviceInfo,
}

impl Default for CpuSimdDevice {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuSimdDevice {
    /// Builds the default CPU SIMD device description and state.
    pub fn new() -> Self {
        Self {
            info: DeviceInfo {
                name: "CPU SIMD (wide)".into(),
                vendor: DeviceVendor::Cpu,
                capabilities: Capabilities::SIMD_F32
                    | Capabilities::ELEMENTWISE_F32
                    | Capabilities::REDUCTION_F32
                    | Capabilities::BLAS_F32
                    | Capabilities::DEVICE_BUFFER_F32,
            },
        }
    }
}

impl ComputeDevice for CpuSimdDevice {
    fn info(&self) -> DeviceInfo {
        self.info.clone()
    }

    fn synchronize(&self) -> Result<(), ComputeError> {
        Ok(())
    }
}

fn check_len3(a: &[f32], b: &[f32], out: &[f32]) -> Result<usize, ComputeError> {
    if a.len() != b.len() || a.len() != out.len() {
        return Err(ComputeError::InvalidArgument(
            "a, b, and out must have the same length",
        ));
    }
    Ok(a.len())
}

fn check_len2(a: &[f32], out: &[f32]) -> Result<usize, ComputeError> {
    if a.len() != out.len() {
        return Err(ComputeError::InvalidArgument(
            "a and out must have the same length",
        ));
    }
    Ok(a.len())
}

#[inline]
fn simd_zip4<F>(a: &[f32], b: &[f32], out: &mut [f32], f4: F) -> Result<(), ComputeError>
where
    F: Fn(f32x4, f32x4) -> f32x4,
{
    let n = check_len3(a, b, out)?;
    let mut i = 0;
    while i + 4 <= n {
        let va = f32x4::new([a[i], a[i + 1], a[i + 2], a[i + 3]]);
        let vb = f32x4::new([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let vr = f4(va, vb);
        out[i..i + 4].copy_from_slice(&vr.to_array());
        i += 4;
    }
    while i < n {
        out[i] = f4(f32x4::splat(a[i]), f32x4::splat(b[i])).to_array()[0];
        i += 1;
    }
    Ok(())
}

#[inline]
fn simd_map4<F>(a: &[f32], out: &mut [f32], f4: F) -> Result<(), ComputeError>
where
    F: Fn(f32x4) -> f32x4,
{
    let n = check_len2(a, out)?;
    let mut i = 0;
    while i + 4 <= n {
        let va = f32x4::new([a[i], a[i + 1], a[i + 2], a[i + 3]]);
        let vr = f4(va);
        out[i..i + 4].copy_from_slice(&vr.to_array());
        i += 4;
    }
    while i < n {
        out[i] = f4(f32x4::splat(a[i])).to_array()[0];
        i += 1;
    }
    Ok(())
}

impl VectorAddF32 for CpuSimdDevice {
    fn vector_add_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        simd_zip4(a, b, out, |va, vb| va + vb)
    }
}

impl ElementwiseBinaryF32 for CpuSimdDevice {
    fn vector_sub_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        simd_zip4(a, b, out, |va, vb| va - vb)
    }

    fn vector_mul_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        simd_zip4(a, b, out, |va, vb| va * vb)
    }

    fn vector_div_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        simd_zip4(a, b, out, |va, vb| va / vb)
    }

    fn vector_min_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        simd_zip4(a, b, out, |va, vb| va.min(vb))
    }

    fn vector_max_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        simd_zip4(a, b, out, |va, vb| va.max(vb))
    }
}

impl ElementwiseUnaryF32 for CpuSimdDevice {
    fn vector_neg_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        simd_map4(a, out, |va| f32x4::ZERO - va)
    }

    fn vector_abs_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        simd_map4(a, out, |va| va.abs())
    }

    fn vector_sqrt_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        simd_map4(a, out, |va| va.sqrt())
    }

    fn vector_exp_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        simd_map4(a, out, |va| va.exp())
    }

    fn vector_mul_scalar_f32(
        &self,
        s: f32,
        a: &[f32],
        out: &mut [f32],
    ) -> Result<(), ComputeError> {
        let ss = f32x4::splat(s);
        simd_map4(a, out, |va| va * ss)
    }
}

impl ReductionF32 for CpuSimdDevice {
    fn vector_sum_f32(&self, a: &[f32]) -> Result<f32, ComputeError> {
        if a.is_empty() {
            return Err(ComputeError::InvalidArgument(
                "vector_sum_f32 requires non-empty slice",
            ));
        }
        let n = a.len();
        let mut i = 0;
        let mut acc = f32x4::ZERO;
        while i + 4 <= n {
            acc += f32x4::new([a[i], a[i + 1], a[i + 2], a[i + 3]]);
            i += 4;
        }
        let mut s = acc.reduce_add();
        while i < n {
            s += a[i];
            i += 1;
        }
        Ok(s)
    }

    fn vector_dot_f32(&self, a: &[f32], b: &[f32]) -> Result<f32, ComputeError> {
        if a.is_empty() || a.len() != b.len() {
            return Err(ComputeError::InvalidArgument(
                "vector_dot_f32 requires equal non-empty lengths",
            ));
        }
        let n = a.len();
        let mut i = 0;
        let mut acc = f32x4::ZERO;
        while i + 4 <= n {
            let va = f32x4::new([a[i], a[i + 1], a[i + 2], a[i + 3]]);
            let vb = f32x4::new([b[i], b[i + 1], b[i + 2], b[i + 3]]);
            acc += va * vb;
            i += 4;
        }
        let mut s = acc.reduce_add();
        while i < n {
            s += a[i] * b[i];
            i += 1;
        }
        Ok(s)
    }

    fn reduce_min_f32(&self, a: &[f32]) -> Result<f32, ComputeError> {
        if a.is_empty() {
            return Err(ComputeError::InvalidArgument(
                "reduce_min_f32 requires non-empty slice",
            ));
        }
        let mut m = a[0];
        for &x in &a[1..] {
            m = m.min(x);
        }
        Ok(m)
    }

    fn reduce_max_f32(&self, a: &[f32]) -> Result<f32, ComputeError> {
        if a.is_empty() {
            return Err(ComputeError::InvalidArgument(
                "reduce_max_f32 requires non-empty slice",
            ));
        }
        let mut m = a[0];
        for &x in &a[1..] {
            m = m.max(x);
        }
        Ok(m)
    }
}

impl BlasLevel1F32 for CpuSimdDevice {
    fn axpy_f32(&self, alpha: f32, x: &[f32], y: &mut [f32]) -> Result<(), ComputeError> {
        let n = check_len2(x, y)?;
        let sa = f32x4::splat(alpha);
        let mut i = 0;
        while i + 4 <= n {
            let vx = f32x4::new([x[i], x[i + 1], x[i + 2], x[i + 3]]);
            let vy = f32x4::new([y[i], y[i + 1], y[i + 2], y[i + 3]]);
            let vr = sa * vx + vy;
            y[i..i + 4].copy_from_slice(&vr.to_array());
            i += 4;
        }
        while i < n {
            y[i] += alpha * x[i];
            i += 1;
        }
        Ok(())
    }
}

impl BlasLevel2F32 for CpuSimdDevice {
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
        let x_len = x.len();
        let y_len = y.len();
        let expect_x = match trans_a {
            BlasTranspose::NoTrans => n,
            BlasTranspose::Trans => m,
        };
        let expect_y = match trans_a {
            BlasTranspose::NoTrans => m,
            BlasTranspose::Trans => n,
        };
        if x_len != expect_x || y_len != expect_y {
            return Err(ComputeError::InvalidArgument(
                "gemv_f32: incompatible matrix or vector lengths",
            ));
        }
        if m == 0 || n == 0 {
            return Ok(());
        }
        for (i, yi) in y.iter_mut().enumerate().take(expect_y) {
            let mut acc = 0.0f32;
            for (j, xj) in x.iter().enumerate().take(expect_x) {
                acc += a.logical_at(trans_a, i, j) * xj;
            }
            *yi = alpha * acc + beta * *yi;
        }
        Ok(())
    }
}

impl BlasLevel3F32 for CpuSimdDevice {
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
        if m == 0 || n == 0 {
            return Ok(());
        }
        for i in 0..m {
            for j in 0..n {
                let mut acc = 0.0f32;
                for l in 0..k {
                    acc += a.logical_at(trans_a, i, l) * b.logical_at(trans_b, l, j);
                }
                let cur = c.logical_at(BlasTranspose::NoTrans, i, j);
                c.logical_set(BlasTranspose::NoTrans, i, j, alpha * acc + beta * cur);
            }
        }
        Ok(())
    }
}
