//! Compare SIMD `vector_add_f32` against a scalar reference implementation.

use product_os_compute::backend::cpu_simd::CpuSimdDevice;
use product_os_compute::runtime::VectorAddF32;

fn scalar_add_f32(a: &[f32], b: &[f32], out: &mut [f32]) {
    assert_eq!(a.len(), b.len());
    assert_eq!(a.len(), out.len());
    for i in 0..a.len() {
        out[i] = a[i] + b[i];
    }
}

#[test]
fn simd_matches_scalar_various_lengths() {
    let dev = CpuSimdDevice::new();
    for n in [0usize, 1, 2, 3, 4, 5, 7, 8, 15, 16, 17, 31, 32, 33, 100] {
        let a: Vec<f32> = (0..n).map(|i| i as f32 * 0.25 - 12.0).collect();
        let b: Vec<f32> = (0..n).map(|i| (n - i) as f32 * 0.125 + 3.5).collect();
        let mut simd_out = vec![0.0f32; n];
        let mut ref_out = vec![0.0f32; n];
        dev.vector_add_f32(&a, &b, &mut simd_out)
            .unwrap_or_else(|e| panic!("vector_add_f32 n={n}: {e:?}"));
        scalar_add_f32(&a, &b, &mut ref_out);
        assert_eq!(simd_out, ref_out, "length {n}");
    }
}
