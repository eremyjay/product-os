use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=CUDA_HOME");
    println!("cargo:rerun-if-env-changed=CUDA_PATH");

    if cfg!(feature = "cuda") {
        let has_nvcc = Command::new("nvcc").arg("--version").output().is_ok();
        let has_cuda_env = std::env::var("CUDA_HOME").is_ok() || std::env::var("CUDA_PATH").is_ok();

        if !has_nvcc && !has_cuda_env {
            eprintln!();
            eprintln!("========================================================");
            eprintln!("  The 'cuda' feature is enabled but nvcc was not found.");
            eprintln!();
            eprintln!("  If you ran `cargo check --all-features`, use the");
            eprintln!("  'all' or 'ml-full' feature bundle instead:");
            eprintln!();
            eprintln!("    cargo check --features all");
            eprintln!("    cargo check --features ml-full");
            eprintln!();
            eprintln!("  To use CUDA, install the NVIDIA CUDA Toolkit or set");
            eprintln!("  CUDA_HOME / CUDA_PATH to your CUDA installation.");
            eprintln!("========================================================");
            eprintln!();
            std::process::exit(1);
        }
    }
}
