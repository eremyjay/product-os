//! Small host matrices for GPU smoke tests: A is 2×3, B is 3×2, C is 2×2, row-major;
//! reference `C[0,0] = 4` for the product used in `cuda_smoke` / `metal_smoke`.

/// Reference value for `C[0,0]` (host / naive kernel) for [`tiny_gemm_host_a`] × [`tiny_gemm_host_b`].
pub const TINY_GEMM_C00_REF: f32 = 4.0;

/// Absolute tolerance for `C[0,0]` vs [`TINY_GEMM_C00_REF`] in naive GPU GEMM checks.
pub const TINY_GEMM_C00_ABS_TOL: f32 = 0.15;

/// Tolerance for `vector_sum_f32` on `[1,2,3,4]` in smoke tests.
pub const TINY_VEC_SUM_TOL: f32 = 0.02;

#[inline]
pub fn tiny_gemm_host_a() -> [f32; 6] {
    [1f32, 2.0, 3.0, 4.0, 5.0, 6.0]
}

#[inline]
pub fn tiny_gemm_host_b() -> [f32; 6] {
    [1f32, 0.0, 0.0, 1.0, 1.0, 1.0]
}

/// Asserts `c00` is close to [`TINY_GEMM_C00_REF`].
pub fn assert_c00_close_to_ref(c00: f32) {
    let d = (c00 - TINY_GEMM_C00_REF).abs();
    assert!(
        d < TINY_GEMM_C00_ABS_TOL,
        "C[0,0] expected ~{TINY_GEMM_C00_REF} (tol {}), got {c00} (|Δ|={d})",
        TINY_GEMM_C00_ABS_TOL
    );
}
