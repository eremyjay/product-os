//! Vendored ONNX Runtime binaries under `vendor/onnxruntime/` (Android `.so`, iOS `.a`).
//! Used by tests and as the canonical copy for mobile link paths (see `vendor/onnxruntime/README.txt`).

use std::path::{Path, PathBuf};
use std::process::Command;

fn vendor_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/onnxruntime")
}

fn assert_min_size(path: &Path, min: u64) {
    let meta = std::fs::metadata(path).unwrap_or_else(|e| panic!("stat {}: {}", path.display(), e));
    assert!(
        meta.len() >= min,
        "{} too small ({} bytes)",
        path.display(),
        meta.len()
    );
}

#[test]
fn android_arm64_ort_so_present() {
    let p = vendor_root().join("android/arm64-v8a/libonnxruntime.so");
    assert!(p.is_file(), "missing {}", p.display());
    assert_min_size(&p, 5_000_000);
}

#[test]
fn android_x86_64_ort_so_present() {
    let p = vendor_root().join("android/x86_64/libonnxruntime.so");
    assert!(p.is_file(), "missing {}", p.display());
    assert_min_size(&p, 5_000_000);
}

#[cfg(unix)]
#[test]
fn android_arm64_elf_magic() {
    let so = vendor_root().join("android/arm64-v8a/libonnxruntime.so");
    let out = Command::new("file")
        .arg(&so)
        .output()
        .expect("run file(1)");
    assert!(out.status.success(), "file(1) failed");
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(
        s.contains("ELF") && (s.contains("ARM aarch64") || s.contains("aarch64")),
        "expected ELF aarch64, got: {s:?}"
    );
}

#[test]
fn ios_device_ort_archive_present() {
    let p = vendor_root().join("ios/aarch64-apple-ios/libonnxruntime.a");
    assert!(p.is_file(), "missing {}", p.display());
    assert_min_size(&p, 10_000_000);
}

#[test]
fn ios_sim_archives_present() {
    let sim_arm = vendor_root().join("ios/aarch64-apple-ios-sim/libonnxruntime.a");
    let sim_x86 = vendor_root().join("ios/x86_64-apple-ios/libonnxruntime.a");
    assert!(sim_arm.is_file(), "missing {}", sim_arm.display());
    assert!(sim_x86.is_file(), "missing {}", sim_x86.display());
    assert_min_size(&sim_arm, 10_000_000);
    assert_min_size(&sim_x86, 10_000_000);
}
