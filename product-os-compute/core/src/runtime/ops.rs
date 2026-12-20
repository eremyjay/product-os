//! Element-wise, reduction, and BLAS-style `f32` operation traits.

use crate::runtime::{ComputeDevice, ComputeError, MatrixLayoutF32, MatrixLayoutF32Mut, BlasTranspose};

/// Element-wise binary `f32` operations: `out[i] = f(a[i], b[i])`.
pub trait ElementwiseBinaryF32: ComputeDevice {
    /// `out[i] = a[i] - b[i]`.
    fn vector_sub_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError>;
    /// `out[i] = a[i] * b[i]`.
    fn vector_mul_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError>;
    /// `out[i] = a[i] / b[i]` (division by zero is undefined but follows IEEE for `f32`).
    fn vector_div_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError>;
    /// `out[i] = min(a[i], b[i])`.
    fn vector_min_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError>;
    /// `out[i] = max(a[i], b[i])`.
    fn vector_max_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError>;
}

/// Element-wise unary `f32` operations.
pub trait ElementwiseUnaryF32: ComputeDevice {
    /// `out[i] = -a[i]`.
    fn vector_neg_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError>;
    /// `out[i] = abs(a[i])`.
    fn vector_abs_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError>;
    /// `out[i] = sqrt(a[i])`.
    fn vector_sqrt_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError>;
    /// `out[i] = exp(a[i])`.
    fn vector_exp_f32(&self, a: &[f32], out: &mut [f32]) -> Result<(), ComputeError>;
    /// `out[i] = s * a[i]`.
    fn vector_mul_scalar_f32(
        &self,
        s: f32,
        a: &[f32],
        out: &mut [f32],
    ) -> Result<(), ComputeError>;
}

/// Vector reductions producing a scalar.
pub trait ReductionF32: ComputeDevice {
    /// Sum of elements; empty slice is [`ComputeError::InvalidArgument`].
    fn vector_sum_f32(&self, a: &[f32]) -> Result<f32, ComputeError>;
    /// Dot product `sum_i a[i]*b[i]`; length mismatch or empty is an error.
    fn vector_dot_f32(&self, a: &[f32], b: &[f32]) -> Result<f32, ComputeError>;
    /// Minimum element (`min_i a[i]`); empty slice is an error.
    fn reduce_min_f32(&self, a: &[f32]) -> Result<f32, ComputeError>;
    /// Maximum element (`max_i a[i]`); empty slice is an error.
    fn reduce_max_f32(&self, a: &[f32]) -> Result<f32, ComputeError>;
}

/// BLAS level-1: vector-vector.
pub trait BlasLevel1F32: ComputeDevice {
    /// `y <- alpha * x + y` (in-place on `y`).
    fn axpy_f32(&self, alpha: f32, x: &[f32], y: &mut [f32]) -> Result<(), ComputeError>;
}

/// BLAS level-2: matrix-vector.
pub trait BlasLevel2F32: ComputeDevice {
    /// `y <- alpha * op(A) * x + beta * y` with row-major [`MatrixLayoutF32`].
    ///
    /// If `trans_a` is [`BlasTranspose::NoTrans`], `A` is `m × n`, `x` has length `n`, `y` length `m`.
    /// If `trans_a` is [`BlasTranspose::Trans`], `op(A)` is `n × m`, `x` has length `m`, `y` length `n`.
    fn gemv_f32(
        &self,
        trans_a: BlasTranspose,
        alpha: f32,
        a: MatrixLayoutF32<'_>,
        x: &[f32],
        beta: f32,
        y: &mut [f32],
    ) -> Result<(), ComputeError>;
}

/// BLAS level-3: matrix-matrix.
pub trait BlasLevel3F32: ComputeDevice {
    /// `C <- alpha * op(A) * op(B) + beta * C` (row-major layouts).
    ///
    /// `op(A)` is `m × k`, `op(B)` is `k × n`, `C` is `m × n` (all logical sizes).
    fn gemm_f32(
        &self,
        trans_a: BlasTranspose,
        trans_b: BlasTranspose,
        alpha: f32,
        a: MatrixLayoutF32<'_>,
        b: MatrixLayoutF32<'_>,
        beta: f32,
        c: MatrixLayoutF32Mut<'_>,
    ) -> Result<(), ComputeError>;
}
