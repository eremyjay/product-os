//! CPU SIMD ops vs scalar reference implementations.

#![allow(clippy::needless_range_loop)]

use product_os_compute::CpuSimdDevice;
use product_os_compute::runtime::{
    BlasLevel1F32, BlasLevel2F32, BlasLevel3F32, BlasTranspose, ElementwiseBinaryF32,
    ElementwiseUnaryF32, MatrixLayoutF32, MatrixLayoutF32Mut, ReductionF32, VectorAddF32,
};

fn ref_add(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x + y).collect()
}

fn ref_sub(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x - y).collect()
}

fn ref_mul(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x * y).collect()
}

fn ref_div(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x / y).collect()
}

fn ref_min(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x.min(*y)).collect()
}

fn ref_max(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x.max(*y)).collect()
}

fn ref_neg(a: &[f32]) -> Vec<f32> {
    a.iter().map(|x| -x).collect()
}

fn ref_abs(a: &[f32]) -> Vec<f32> {
    a.iter().map(|x| x.abs()).collect()
}

fn ref_sqrt(a: &[f32]) -> Vec<f32> {
    a.iter().map(|x| x.sqrt()).collect()
}

fn ref_exp(a: &[f32]) -> Vec<f32> {
    a.iter().map(|x| x.exp()).collect()
}

fn ref_scale(s: f32, a: &[f32]) -> Vec<f32> {
    a.iter().map(|x| s * x).collect()
}

fn ref_sum(a: &[f32]) -> f32 {
    a.iter().sum()
}

fn ref_dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn ref_axpy(alpha: f32, x: &[f32], y: &[f32]) -> Vec<f32> {
    x.iter().zip(y).map(|(xi, yi)| alpha * xi + yi).collect()
}

#[test]
fn elementwise_binary_matches_reference() {
    let dev = CpuSimdDevice::new();
    let a: Vec<f32> = (0..37).map(|i| (i as f32) * 0.25 - 3.0).collect();
    let b: Vec<f32> = (0..37).map(|i| (i as f32) * 0.1 + 0.5).collect();
    let mut out = vec![0f32; 37];

    dev.vector_add_f32(&a, &b, &mut out).unwrap();
    assert_eq!(out, ref_add(&a, &b));

    dev.vector_sub_f32(&a, &b, &mut out).unwrap();
    assert_eq!(out, ref_sub(&a, &b));

    dev.vector_mul_f32(&a, &b, &mut out).unwrap();
    assert_eq!(out, ref_mul(&a, &b));

    dev.vector_div_f32(&a, &b, &mut out).unwrap();
    for i in 0..37 {
        assert!((out[i] - ref_div(&a, &b)[i]).abs() < 1e-5, "i={i}");
    }

    dev.vector_min_f32(&a, &b, &mut out).unwrap();
    assert_eq!(out, ref_min(&a, &b));

    dev.vector_max_f32(&a, &b, &mut out).unwrap();
    assert_eq!(out, ref_max(&a, &b));
}

#[test]
fn elementwise_unary_matches_reference() {
    let dev = CpuSimdDevice::new();
    let a: Vec<f32> = vec![0.25, 1.0, 4.0, 9.0, -2.5, 0.0];
    let mut out = vec![0f32; a.len()];

    dev.vector_neg_f32(&a, &mut out).unwrap();
    assert_eq!(out, ref_neg(&a));

    dev.vector_abs_f32(&a, &mut out).unwrap();
    assert_eq!(out, ref_abs(&a));

    let a_sqrt: Vec<f32> = vec![0.25, 1.0, 4.0, 9.0, 0.0];
    let mut out_sqrt = vec![0f32; a_sqrt.len()];
    dev.vector_sqrt_f32(&a_sqrt, &mut out_sqrt).unwrap();
    for i in 0..a_sqrt.len() {
        assert!((out_sqrt[i] - ref_sqrt(&a_sqrt)[i]).abs() < 1e-5);
    }

    dev.vector_exp_f32(&a, &mut out).unwrap();
    for i in 0..a.len() {
        assert!((out[i] - ref_exp(&a)[i]).abs() < 1e-4);
    }

    dev.vector_mul_scalar_f32(2.5, &a, &mut out).unwrap();
    assert_eq!(out, ref_scale(2.5, &a));
}

#[test]
fn reductions_match_reference() {
    let dev = CpuSimdDevice::new();
    let a: Vec<f32> = (1..=64).map(|i| i as f32 * 0.1).collect();
    let b: Vec<f32> = (1..=64).map(|i| 1.0 / (i as f32)).collect();

    assert!((dev.vector_sum_f32(&a).unwrap() - ref_sum(&a)).abs() < 1e-4);
    assert!((dev.vector_dot_f32(&a, &b).unwrap() - ref_dot(&a, &b)).abs() < 1e-3);
    assert!((dev.reduce_min_f32(&a).unwrap() - a.iter().copied().fold(f32::INFINITY, f32::min)).abs() < 1e-5);
    assert!((dev.reduce_max_f32(&a).unwrap() - a.iter().copied().fold(f32::NEG_INFINITY, f32::max)).abs() < 1e-4);
}

#[test]
fn axpy_matches_reference() {
    let dev = CpuSimdDevice::new();
    let x: Vec<f32> = vec![1.0, 2.0, 3.0, 4.0, 5.0];
    let y0: Vec<f32> = vec![10.0, 20.0, 30.0, 40.0, 50.0];
    let mut y = y0.clone();
    dev.axpy_f32(2.0, &x, &mut y).unwrap();
    assert_eq!(y, ref_axpy(2.0, &x, &y0));
}

#[test]
fn gemv_gemm_contiguous_matches_reference() {
    let dev = CpuSimdDevice::new();
    // A 3x2 row-major: [[1,2],[3,4],[5,6]]
    let a_flat = vec![1f32, 2.0, 3.0, 4.0, 5.0, 6.0];
    let a = MatrixLayoutF32::contiguous(&a_flat, 3, 2).unwrap();
    let x = vec![1f32, 0.0];
    let mut y = vec![0f32, 0.0, 0.0];
    dev.gemv_f32(BlasTranspose::NoTrans, 1.0, a, &x, 0.0, &mut y).unwrap();
    assert!((y[0] - 1.0).abs() < 1e-5);
    assert!((y[1] - 3.0).abs() < 1e-5);
    assert!((y[2] - 5.0).abs() < 1e-5);

    // GEMM: C = A * B, A 2x3, B 3x2 -> C 2x2
    let af = vec![1f32, 2.0, 3.0, 4.0, 5.0, 6.0];
    let bf = vec![1f32, 0.0, 0.0, 1.0, 1.0, 1.0];
    let aa = MatrixLayoutF32::contiguous(&af, 2, 3).unwrap();
    let bb = MatrixLayoutF32::contiguous(&bf, 3, 2).unwrap();
    let mut cdata = vec![0f32; 4];
    let c = MatrixLayoutF32Mut::contiguous(&mut cdata, 2, 2).unwrap();
    dev.gemm_f32(
        BlasTranspose::NoTrans,
        BlasTranspose::NoTrans,
        1.0,
        aa,
        bb,
        0.0,
        c,
    )
    .unwrap();
    assert!((cdata[0] - 4.0).abs() < 1e-4);
    assert!((cdata[1] - 5.0).abs() < 1e-4);
    assert!((cdata[2] - 10.0).abs() < 1e-4);
    assert!((cdata[3] - 11.0).abs() < 1e-4);
}
