//! Piper installation and setup from the Rust library (no shell scripts required).
//!
//! Downloads the default voice and Piper binary for the current platform if missing,
//! and on macOS removes quarantine and ad-hoc signs the binary so it can run.

use crate::error::VoiceError;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const VOICE_FILE: &str = "en_US-lessac-medium.onnx";
const VOICE_URL: &str = "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/lessac/medium/en_US-lessac-medium.onnx";
const PIPER_RELEASE: &str = "2023.11.14-2";
/// macOS arm64: rhasspy/piper#284 ships x86_64 in aarch64 tarball; use dharmab/piper fork with fixed build (PR #678).
const PIPER_MACOS_ARM64_RELEASE: &str = "2024.12.14.1-alpha2";
const PIPER_MACOS_ARM64_REPO: &str = "dharmab/piper";
const BIN_SUBDIR: &str = "bin/piper";
const PIPER_BIN_NAME: &str = "piper";

/// Ensures Piper voice and binary are installed under `base_dir`. Downloads and extracts if missing.
/// On macOS, clears quarantine and ad-hoc signs the binary. Returns (model_path, binary_path).
#[cfg(feature = "piper")]
pub fn ensure_piper_ready(base_dir: Option<PathBuf>) -> Result<(PathBuf, PathBuf), VoiceError> {
    eprintln!("[piper] Setup: resolving voice data directory...");
    let _ = std::io::stderr().flush();
    let base = base_dir.unwrap_or_else(crate::config::voice_data_dir);
    std::fs::create_dir_all(&base)
        .map_err(|e| VoiceError::BackendError(format!("create dir {:?}: {}", base, e)))?;
    let bin_dir = base.join("bin");
    std::fs::create_dir_all(&bin_dir)
        .map_err(|e| VoiceError::BackendError(format!("create bin dir: {}", e)))?;
    eprintln!("[piper] Setup: voice data dir is {}", base.display());
    let _ = std::io::stderr().flush();

    let model_path = base.join(VOICE_FILE);
    eprintln!(
        "[piper] Checking for voice model at {}...",
        model_path.display()
    );
    let _ = std::io::stderr().flush();
    let voice_exists = model_path.exists();
    if voice_exists {
        eprintln!("[piper] Voice model found.");
    } else {
        eprintln!("[piper] Voice model missing, downloading...");
        let _ = std::io::stderr().flush();
        download_voice(&model_path)?;
    }
    let _ = std::io::stderr().flush();

    let binary_path = base.join(BIN_SUBDIR).join(PIPER_BIN_NAME);
    eprintln!(
        "[piper] Checking for Piper binary at {}...",
        binary_path.display()
    );
    let _ = std::io::stderr().flush();
    #[cfg(target_os = "macos")]
    {
        if binary_path.is_file() {
            eprintln!("[piper] Binary file exists, checking architecture (lipo)...");
            let _ = std::io::stderr().flush();
            let bin_arch = macho_arch(&binary_path);
            let host_arch = match std::env::consts::ARCH {
                "aarch64" | "arm64" => Some("arm64"),
                "x86_64" => Some("x86_64"),
                _ => None,
            };
            let remove_binary = match (bin_arch.as_deref(), host_arch) {
                (Some(b), Some(h)) if b != h => {
                    eprintln!("[piper] Piper binary is {} but this Mac is {}; re-downloading correct architecture.", b, h);
                    let _ = std::io::stderr().flush();
                    true
                }
                (None, _) => {
                    eprintln!("[piper] Could not determine binary architecture (lipo timed out or failed); re-downloading for {} to avoid DYLD/lib mismatch.", std::env::consts::ARCH);
                    let _ = std::io::stderr().flush();
                    true
                }
                _ => false,
            };
            if remove_binary {
                let _ = std::fs::remove_dir_all(base.join("bin/piper"));
                let _ = std::fs::remove_dir_all(base.join("bin"));
                std::fs::create_dir_all(&base.join("bin"))
                    .map_err(|e| VoiceError::BackendError(format!("create bin dir: {}", e)))?;
            }
        }
        let _ = std::io::stderr().flush();
    }
    let binary_exists = binary_path.is_file();
    if binary_exists {
        eprintln!("[piper] Piper binary found.");
    } else {
        eprintln!("[piper] Piper binary missing, downloading...");
        let _ = std::io::stderr().flush();
        download_and_extract_piper(&base)?;
    }
    let _ = std::io::stderr().flush();

    #[cfg(target_os = "macos")]
    check_piper_dylibs_required(binary_path.parent().unwrap())?;

    #[cfg(target_os = "macos")]
    {
        eprintln!("[piper] Preparing Piper binary (permissions, code sign)...");
        grant_macos_permission(&binary_path)?;
        eprintln!("[piper] Ensuring espeak-ng library (brew install if needed)...");
        ensure_espeak_ng_for_piper(&binary_path)?;
    }

    if !binary_path.is_file() {
        return Err(VoiceError::BackendError(format!(
            "Piper binary missing at {:?}; download failed",
            binary_path
        )));
    }
    eprintln!("[piper] Setup complete.");
    let _ = std::io::stderr().flush();
    Ok((model_path, binary_path))
}

#[cfg(not(feature = "piper"))]
pub fn ensure_piper_ready(_base_dir: Option<PathBuf>) -> Result<(PathBuf, PathBuf), VoiceError> {
    Err(VoiceError::BackendError("piper feature not enabled".into()))
}

fn download_voice(dest: &Path) -> Result<(), VoiceError> {
    let parent = dest
        .parent()
        .ok_or_else(|| VoiceError::BackendError("no parent for voice path".into()))?;
    eprintln!("[piper] Downloading voice model (~45 MB); progress below:");
    let _ = std::io::stderr().flush();
    run_curl_with_progress(VOICE_FILE, VOICE_URL, parent)?;
    eprintln!("[piper] Voice model downloaded.");
    Ok(())
}

/// Run curl -L --progress-bar -o <out> <url> in parent dir, forwarding stderr so we don't deadlock when parent stderr is a pipe.
fn run_curl_with_progress(out_file: &str, url: &str, parent: &Path) -> Result<(), VoiceError> {
    eprintln!("[piper] Starting download (curl) to {}...", out_file);
    let _ = std::io::stderr().flush();
    let mut cmd = Command::new("curl");
    cmd.args(["-L", "--progress-bar", "-o", out_file, url])
        .current_dir(parent)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| VoiceError::BackendError(format!("curl not available or failed: {}", e)))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| VoiceError::BackendError("curl stderr".into()))?;
    thread::spawn(move || {
        let _ = std::io::copy(&mut stderr, &mut std::io::stderr());
        let _ = std::io::stderr().flush();
    });
    eprintln!("[piper] Download in progress (progress bar may appear below)...");
    let _ = std::io::stderr().flush();
    let status = child
        .wait()
        .map_err(|e| VoiceError::BackendError(format!("curl wait: {}", e)))?;
    if !status.success() {
        return Err(VoiceError::BackendError(format!(
            "curl download failed with {}",
            status
        )));
    }
    Ok(())
}

fn piper_arch_suffix() -> Result<&'static str, VoiceError> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    match (os, arch) {
        ("macos", "aarch64") | ("macos", "arm64") => Ok("macos_aarch64"),
        ("macos", "x86_64") => Ok("macos_x64"),
        ("linux", "x86_64") => Ok("linux_x86_64"),
        ("linux", "aarch64") => Ok("linux_aarch64"),
        ("linux", "arm") => Ok("linux_armv7l"),
        _ => Err(VoiceError::BackendError(format!(
            "Piper binary not provided for {}/{}; set PIPER_BIN and PIPER_MODEL or run on supported platform",
            os, arch
        ))),
    }
}

fn download_and_extract_piper(base: &Path) -> Result<(), VoiceError> {
    let arch = piper_arch_suffix()?;
    let tarball_name = format!("piper_{}.tar.gz", arch);
    let (repo, release) = if arch == "macos_aarch64" {
        eprintln!(
            "[piper] Using native Apple Silicon (arm64) build from {}.",
            PIPER_MACOS_ARM64_REPO
        );
        let _ = std::io::stderr().flush();
        (PIPER_MACOS_ARM64_REPO, PIPER_MACOS_ARM64_RELEASE)
    } else {
        ("rhasspy/piper", PIPER_RELEASE)
    };
    let url = format!(
        "https://github.com/{}/releases/download/{}/{}",
        repo, release, tarball_name
    );
    let bin_dir = base.join("bin");
    let tarball_path = bin_dir.join(&tarball_name);

    eprintln!("[piper] Downloading Piper binary; progress below:");
    let _ = std::io::stderr().flush();
    run_curl_with_progress(
        tarball_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("piper.tar.gz"),
        &url,
        bin_dir.as_path(),
    )?;

    eprintln!("[piper] Extracting Piper binary...");
    let _ = std::io::stderr().flush();
    let status = Command::new("tar")
        .args(["-xzf"])
        .arg(&tarball_path)
        .arg("-C")
        .arg(&bin_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| VoiceError::BackendError(format!("tar failed: {}", e)))?
        .wait()
        .map_err(|e| VoiceError::BackendError(format!("tar wait: {}", e)))?;
    let _ = std::fs::remove_file(&tarball_path);
    if !status.success() {
        return Err(VoiceError::BackendError(
            "Piper binary extract failed".into(),
        ));
    }
    eprintln!("[piper] Piper binary ready.");
    Ok(())
}

/// On macOS, Piper needs libonnxruntime and libpiper_phonemize next to the binary. The official
/// (rhasspy and dharmab) tarballs do *not* include these .dylib files, so Piper would fail at
/// runtime with no clear message (or hang). Fail fast here with instructions.
#[cfg(target_os = "macos")]
fn check_piper_dylibs_required(piper_dir: &Path) -> Result<(), VoiceError> {
    let onnx = piper_dir.join("libonnxruntime.1.14.1.dylib");
    let phonemize = piper_dir.join("libpiper_phonemize.1.dylib");
    if onnx.is_file() && phonemize.is_file() {
        return Ok(());
    }
    let mut missing = Vec::new();
    if !onnx.is_file() {
        missing.push("libonnxruntime.1.14.1.dylib");
    }
    if !phonemize.is_file() {
        missing.push("libpiper_phonemize.1.dylib");
    }
    let msg = format!(
        "Piper cannot run: missing {} in {:?}. The Piper release tarballs do not include these libraries. \
         On macOS x86_64 you can get them from: https://github.com/rhasspy/piper-phonemize/releases (download the macos x64 tarball, copy the .dylib files into the Piper directory, then use install_name_tool if needed). \
         On Apple Silicon (arm64) there is no official piper-phonemize arm64 release; use the x86_64 Piper under Rosetta and the x64 piper-phonemize libs, or build Piper from source.",
        missing.join(" and "),
        piper_dir
    );
    Err(VoiceError::BackendError(msg))
}

/// On macOS: copy libespeak-ng next to the Piper binary and add @loader_path to its rpath
/// so Piper loads the dylib with no DYLD_LIBRARY_PATH (avoids SIP stripping).
#[cfg(target_os = "macos")]
fn ensure_espeak_ng_for_piper(binary_path: &Path) -> Result<(), VoiceError> {
    let piper_dir = binary_path
        .parent()
        .ok_or_else(|| VoiceError::BackendError("no parent for piper binary".into()))?;
    let local_dylib = piper_dir.join("libespeak-ng.1.dylib");
    if local_dylib.exists() {
        return Ok(());
    }
    let binary_arch = macho_arch(binary_path);
    // x86_64 Piper (e.g. on Apple Silicon via macos_x64) needs x86_64 dylib from Intel Homebrew (/usr/local)
    let mut lib_dirs: Vec<PathBuf> = if binary_arch.as_deref() == Some("x86_64") {
        vec![
            PathBuf::from("/usr/local/lib"),
            PathBuf::from("/opt/homebrew/lib"),
        ]
    } else {
        vec![
            PathBuf::from("/opt/homebrew/lib"),
            PathBuf::from("/usr/local/lib"),
        ]
    };
    if let Ok(out) = Command::new("brew")
        .arg("--prefix")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                let lib = PathBuf::from(s).join("lib");
                if !lib_dirs.contains(&lib) {
                    lib_dirs.push(lib);
                }
            }
        }
    }
    let mut source_dylib: Option<PathBuf> = None;
    for lib_dir in &lib_dirs {
        let dylib = lib_dir.join("libespeak-ng.1.dylib");
        if dylib.exists() {
            let dylib_arch = macho_arch(&dylib);
            if let (Some(b), Some(d)) = (binary_arch.as_deref(), dylib_arch.as_deref()) {
                if b != d {
                    continue;
                }
            }
            source_dylib = Some(dylib);
            break;
        }
    }
    let source = match source_dylib {
        Some(s) => s,
        None => {
            if binary_arch.as_deref() == Some("x86_64") && std::env::consts::ARCH != "x86_64" {
                eprintln!("[piper] Piper is x86_64 (runs under Rosetta). Need x86_64 libespeak-ng from Intel Homebrew.");
                eprintln!("[piper] If you have Intel Homebrew at /usr/local, run: arch -x86_64 /usr/local/bin/brew install espeak-ng");
                let _ = std::io::stderr().flush();
                return Err(VoiceError::BackendError(
                    "x86_64 libespeak-ng not found. On Apple Silicon, install Intel Homebrew then: arch -x86_64 /usr/local/bin/brew install espeak-ng".into(),
                ));
            }
            eprintln!(
                "Piper needs libespeak-ng (matching architecture). Running: brew install espeak-ng"
            );
            let _ = std::io::stderr().flush();
            let status = Command::new("brew")
                .args(["install", "espeak-ng"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(|e| VoiceError::BackendError(format!("brew not available or failed: {}. Install Homebrew (https://brew.sh) and run: brew install espeak-ng", e)))?;
            if !status.success() {
                return Err(VoiceError::BackendError(
                    "brew install espeak-ng failed. Run: brew install espeak-ng".into(),
                ));
            }
            lib_dirs
                .into_iter()
                .map(|d| d.join("libespeak-ng.1.dylib"))
                .find(|p| p.exists())
                .ok_or_else(|| {
                    VoiceError::BackendError(
                        "brew install espeak-ng succeeded but lib not found".into(),
                    )
                })?
        }
    };
    std::fs::copy(&source, &local_dylib).map_err(|e| {
        VoiceError::BackendError(format!(
            "copy {} to {:?}: {}",
            source.display(),
            local_dylib,
            e
        ))
    })?;
    add_rpath_loader_path_if_needed(binary_path)?;
    Ok(())
}

/// Runs otool -l and only adds @loader_path rpath if not already present (idempotent).
#[cfg(target_os = "macos")]
fn add_rpath_loader_path_if_needed(binary_path: &Path) -> Result<(), VoiceError> {
    let has_loader_path = Command::new("otool")
        .args(["-l"])
        .arg(binary_path.as_os_str())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            s.contains("path @loader_path")
        })
        .unwrap_or(false);
    if has_loader_path {
        return Ok(());
    }
    let status = Command::new("install_name_tool")
        .args(["-add_rpath", "@loader_path"])
        .arg(binary_path.as_os_str())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| VoiceError::BackendError(format!("install_name_tool failed: {}. Piper binary may be in a read-only location; copy it to a writable directory or run: chmod +w <binary_dir>", e)))?;
    if !status.success() {
        return Err(VoiceError::BackendError(
            "install_name_tool -add_rpath @loader_path failed (Piper may not find libespeak-ng). \
             Piper binary may be in a read-only location; copy it to a writable directory or run: chmod +w <binary_dir>.".into(),
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn macho_arch(path: &Path) -> Option<String> {
    let path_str = path.to_string_lossy().into_owned();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let out = Command::new("lipo")
            .args(["-archs", &path_str])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output();
        let _ = tx.send(out);
    });
    let output = match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(out)) => out,
        Ok(Err(_)) => return None,
        Err(_) => {
            eprintln!("[piper] lipo -archs timed out after 10s; continuing with existing binary.");
            let _ = std::io::stderr().flush();
            return None;
        }
    };
    if !output.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&output.stdout);
    let arch = s.trim().split_whitespace().next()?.trim();
    if arch.is_empty() {
        return None;
    }
    Some(arch.to_string())
}

#[cfg(target_os = "macos")]
fn grant_macos_permission(binary_path: &Path) -> Result<(), VoiceError> {
    let dir = binary_path
        .parent()
        .ok_or_else(|| VoiceError::BackendError("no parent for piper binary".into()))?;
    let _ = Command::new("xattr")
        .args(["-cr"])
        .arg(dir.as_os_str())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let status = Command::new("codesign")
        .args(["-s", "-", "--force"])
        .arg(binary_path.as_os_str())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| VoiceError::BackendError(format!("codesign failed: {}. Piper binary may be in a read-only location; copy it to a writable directory or run: chmod +w {:?}", e, dir)))?;
    if !status.success() {
        return Err(VoiceError::BackendError(format!(
            "codesign failed; Piper may not run. Binary may be in a read-only location; copy to a writable directory or run: chmod +w {:?}",
            dir
        )));
    }
    let _ = std::fs::metadata(binary_path).and_then(|m| {
        use std::os::unix::fs::PermissionsExt;
        let mut p = m.permissions();
        p.set_mode(0o755);
        std::fs::set_permissions(binary_path, p)
    });
    Ok(())
}
