use std::env;
use std::path::PathBuf;

fn cuda_include_dir() -> Option<PathBuf> {
    for key in ["CUDA_PATH", "CUDA_ROOT"] {
        if let Ok(path) = env::var(key) {
            let include = PathBuf::from(path).join("include");
            if include.join("cuda.h").is_file() {
                return Some(include);
            }
        }
    }
    let include = PathBuf::from("/usr/local/cuda/include");
    include.join("cuda.h").is_file().then_some(include)
}

fn macos_sdk_path() -> Option<PathBuf> {
    let output = std::process::Command::new("xcrun")
        .args(["--sdk", "macosx", "--show-sdk-path"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let path = String::from_utf8(output.stdout).ok()?;
    Some(PathBuf::from(path.trim()))
}

fn build_cuda(target: &str, out_dir: &PathBuf) {
    if !(target.contains("linux") || target.contains("windows")) {
        return;
    }
    let include = cuda_include_dir().expect(
        "product-os-compute: CUDA toolkit headers required; set CUDA_PATH or CUDA_ROOT",
    );
    bindgen::Builder::default()
        .header("native/include/cuda_shim.h")
        .clang_arg(format!("-I{}", include.display()))
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()))
        .allowlist_function("cu.*|nvrtc.*")
        .allowlist_type("CU.*|nvrtc.*")
        .derive_default(false)
        .layout_tests(false)
        .generate()
        .expect("bindgen failed for CUDA")
        .write_to_file(out_dir.join("cuda_bindings.rs"))
        .expect("write CUDA bindings");

    let root = include.parent().expect("CUDA include parent");
    let library_dir = if target.contains("windows") { root.join("lib/x64") } else { root.join("lib64") };
    let library_dir = if library_dir.is_dir() { library_dir } else { root.join("lib") };
    if library_dir.is_dir() {
        println!("cargo:rustc-link-search=native={}", library_dir.display());
    }
    println!("cargo:rustc-link-lib=cuda");
    println!("cargo:rustc-link-lib=nvrtc");
}

fn build_metal(target: &str, out_dir: &PathBuf) {
    if !target.contains("apple") {
        return;
    }
    let mut native = cc::Build::new();
    native.file("native/metal_shim.mm");
    native.include("native/include");
    native.cpp(true);
    native.flag_if_supported("-std=c++17");
    native.flag_if_supported("-fobjc-arc");
    if target.contains("darwin") {
        if let Some(sdk) = macos_sdk_path() {
            native.flag(format!("-isysroot{}", sdk.display()));
        }
    }
    native.compile("product_os_metal_shim");

    let mut bindings = bindgen::Builder::default()
        .header("native/include/product_os_metal_shim.h")
        .clang_arg("-Inative/include")
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()))
        .allowlist_type("PoMetal.*")
        .allowlist_function("po_metal_.*")
        .layout_tests(false);
    if target.contains("darwin") {
        if let Some(sdk) = macos_sdk_path() {
            bindings = bindings.clang_arg(format!("-isysroot{}", sdk.display()));
        }
    }
    bindings.generate().expect("bindgen failed for Metal")
        .write_to_file(out_dir.join("metal_bindings.rs")).expect("write Metal bindings");
    println!("cargo:rustc-link-lib=framework=Metal");
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=framework=CoreGraphics");
}

fn main() {
    println!("cargo:rerun-if-changed=native/include/cuda_shim.h");
    println!("cargo:rerun-if-changed=native/include/product_os_metal_shim.h");
    println!("cargo:rerun-if-changed=native/metal_shim.mm");
    println!("cargo:rerun-if-env-changed=CUDA_PATH");
    println!("cargo:rerun-if-env-changed=CUDA_ROOT");
    let target = env::var("TARGET").expect("TARGET");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    if env::var_os("CARGO_FEATURE_BACKEND_CUDA").is_some() {
        build_cuda(&target, &out_dir);
    }
    if env::var_os("CARGO_FEATURE_BACKEND_METAL").is_some() {
        build_metal(&target, &out_dir);
    }
}
