//! Build script: cmake check for `piper_embedded`; link Sherpa static libs for `sherpa_embedded`.

fn main() {
    if std::env::var_os("CARGO_FEATURE_PIPER_EMBEDDED").is_some() {
        check_cmake();
    }
    if std::env::var_os("CARGO_FEATURE_SHERPA_EMBEDDED").is_some() {
        link_sherpa_onnx();
    }
    if std::env::var_os("CARGO_FEATURE_QWEN_EMBEDDED").is_some() {
        link_qwen_tts();
    }
    if std::env::var_os("CARGO_FEATURE_VIBEVOICE_EMBEDDED").is_some() {
        link_vibevoice();
    }
    if std::env::var_os("CARGO_FEATURE_COSYVOICE_EMBEDDED").is_some() {
        link_cosyvoice();
    }
    if std::env::var_os("CARGO_FEATURE_CHATTERBOX_EMBEDDED").is_some() {
        link_chatterbox();
    }
}

fn link_cosyvoice() {
    println!("cargo:rerun-if-env-changed=COSYVOICE_LIB_DIR");
    let Some(dir) = std::env::var_os("COSYVOICE_LIB_DIR") else {
        panic!("cosyvoice_embedded requires COSYVOICE_LIB_DIR. Build the pinned static runner with scripts/build-cosyvoice-static.sh first.");
    };
    let dir = dir.to_string_lossy();
    println!("cargo:rustc-link-search=native={dir}");
    println!("cargo:rustc-link-lib=static=cosyvoice_mobile_merged");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "ios" || target_os == "macos" {
        println!("cargo:rustc-link-lib=c++");
        println!("cargo:rustc-link-lib=framework=Accelerate");
        println!("cargo:rustc-link-lib=framework=Foundation");
    }
    if target_os == "android" {
        println!("cargo:rustc-link-lib=c++_shared");
        println!("cargo:rustc-link-lib=log");
        println!("cargo:rustc-link-lib=android");
    }
}

fn link_chatterbox() {
    println!("cargo:rerun-if-env-changed=CHATTERBOX_LIB_DIR");
    let Some(dir) = std::env::var_os("CHATTERBOX_LIB_DIR") else {
        panic!("chatterbox_embedded requires CHATTERBOX_LIB_DIR pointing to the built static runner archive.");
    };
    let dir = dir.to_string_lossy();
    println!("cargo:rustc-link-search=native={dir}");
    println!("cargo:rustc-link-lib=static=chatterbox_mobile");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "ios" || target_os == "macos" {
        println!("cargo:rustc-link-lib=c++");
        println!("cargo:rustc-link-lib=framework=Accelerate");
        println!("cargo:rustc-link-lib=framework=Foundation");
    }
    if target_os == "android" {
        println!("cargo:rustc-link-lib=c++_shared");
        println!("cargo:rustc-link-lib=log");
        println!("cargo:rustc-link-lib=android");
    }
}

fn link_vibevoice() {
    println!("cargo:rerun-if-env-changed=VIBEVOICE_LIB_DIR");
    let Some(dir) = std::env::var_os("VIBEVOICE_LIB_DIR") else {
        panic!("vibevoice_embedded requires VIBEVOICE_LIB_DIR pointing to the built static runner archive.");
    };
    let dir = dir.to_string_lossy();
    println!("cargo:rustc-link-search=native={dir}");
    println!("cargo:rustc-link-lib=static=vibevoice_merged");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "ios" || target_os == "macos" {
        println!("cargo:rustc-link-lib=c++");
        println!("cargo:rustc-link-lib=framework=Accelerate");
        println!("cargo:rustc-link-lib=framework=Foundation");
    }
    if target_os == "android" {
        println!("cargo:rustc-link-lib=c++_shared");
        println!("cargo:rustc-link-lib=log");
        println!("cargo:rustc-link-lib=android");
    }
}

fn link_qwen_tts() {
    println!("cargo:rerun-if-env-changed=QWEN_TTS_LIB_DIR");
    let Some(dir) = std::env::var_os("QWEN_TTS_LIB_DIR") else {
        panic!("qwen_embedded requires QWEN_TTS_LIB_DIR pointing to the built static runtime archives.");
    };
    let dir = dir.to_string_lossy();
    println!("cargo:rustc-link-search=native={dir}");
    println!("cargo:rustc-link-lib=static=qwen_tts");
    println!("cargo:rustc-link-lib=static=ingot");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "ios" || target_os == "macos" {
        println!("cargo:rustc-link-lib=framework=Accelerate");
    }
    if target_os == "android" {
        println!("cargo:rustc-link-lib=c");
        println!("cargo:rustc-link-lib=m");
        println!("cargo:rustc-link-lib=log");
    }
}

fn link_sherpa_onnx() {
    println!("cargo:rerun-if-env-changed=SHERPA_ONNX_LIB_DIR");
    let Some(dir) = std::env::var_os("SHERPA_ONNX_LIB_DIR") else {
        println!(
            "cargo:warning=SHERPA_ONNX_LIB_DIR is not set: sherpa_embedded will fail at link time. Set it to the directory containing the merged Sherpa static archive."
        );
        return;
    };
    let dir = dir.to_string_lossy();
    println!("cargo:rustc-link-search=native={dir}");
    println!("cargo:rustc-link-lib=static=sherpa_onnx_merged");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "macos" || target_os == "ios" {
        println!("cargo:rustc-link-lib=c++");
    }
    if target_os == "android" {
        println!("cargo:rustc-link-lib=c++_shared");
    }
}

fn check_cmake() {
    let ok = std::process::Command::new("cmake")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        #[cfg(target_os = "macos")]
        let msg = "error: The piper_embedded feature requires cmake for the first build.\n\
             Install cmake with your package manager. If Homebrew reports a permissions error,\n\
             review its diagnostics and follow the official troubleshooting guidance; do not\n\
             recursively change ownership of the Homebrew installation. Example: brew install cmake";
        #[cfg(target_os = "linux")]
        let msg = "error: The piper_embedded feature requires cmake for the first build.\n\
             Installing cmake may require elevated privileges. Run with your permission:\n\
               sudo apt install cmake\n\
             (or the equivalent for your distribution)";
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let msg = "error: The piper_embedded feature requires cmake for the first build.\n\
             Install cmake for your platform; installation may require elevated privileges (e.g. sudo).";
        eprintln!("{}", msg);
        std::process::exit(1);
    }
}
