//! Platform-specific behavior for voice backends (macOS, iOS, Android).
//!
//! Handles subprocess environment setup (e.g. DYLD_LIBRARY_PATH on macOS so the Piper
//! binary finds libespeak-ng with matching architecture). No-op on iOS/Android and
//! non-macOS platforms.

use std::ffi::OsString;
use std::path::Path;
#[cfg(all(feature = "piper", target_os = "macos"))]
use std::path::PathBuf;

/// Name of the espeak-ng dylib Piper may depend on (macOS).
#[cfg(all(feature = "piper", target_os = "macos"))]
const ESPEAK_DYLIB: &str = "libespeak-ng.1.dylib";

/// Candidate library directories to search for libespeak-ng on macOS (Homebrew, etc.).
#[cfg(all(feature = "piper", target_os = "macos"))]
const LIB_DIRS: &[&str] = &["/opt/homebrew/lib", "/usr/local/lib"];

/// Returns environment variable overrides to apply when spawning the Piper subprocess.
/// On macOS, prefer [piper_dyld_lib_dir] and spawn via `env DYLD_LIBRARY_PATH=... piper`
/// because the system may strip DYLD_* set with `.env()`.
#[cfg(feature = "piper")]
pub fn piper_subprocess_env(binary_path: &Path) -> Vec<(OsString, OsString)> {
    #[cfg(target_os = "macos")]
    {
        macos_piper_env(binary_path)
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = binary_path;
        vec![]
    }
}

/// On macOS, returns the directory containing libespeak-ng to use for Piper (for spawning via `env DYLD_LIBRARY_PATH=... piper`).
/// Returns `None` on other platforms or when no matching lib is found.
#[cfg(feature = "piper")]
pub fn piper_dyld_lib_dir(binary_path: &Path) -> Option<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    {
        macos_piper_dyld_dir(binary_path)
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = binary_path;
        None
    }
}

/// Stub when piper feature is disabled: no DYLD directory to set.
#[cfg(not(feature = "piper"))]
pub fn piper_dyld_lib_dir(_binary_path: &Path) -> Option<std::path::PathBuf> {
    None
}

/// Stub when piper feature is disabled (platform module still compiles for other features).
#[cfg(not(feature = "piper"))]
pub fn piper_subprocess_env(_binary_path: &Path) -> Vec<(OsString, OsString)> {
    vec![]
}

#[cfg(all(feature = "piper", target_os = "macos"))]
fn macos_piper_env(binary_path: &Path) -> Vec<(OsString, OsString)> {
    if let Some(dir) = macos_piper_dyld_dir(binary_path) {
        let value = match std::env::var_os("DYLD_LIBRARY_PATH") {
            Some(existing) => {
                let mut out = OsString::from(&dir);
                out.push(":");
                out.push(existing);
                out
            }
            None => OsString::from(&dir),
        };
        return vec![(OsString::from("DYLD_LIBRARY_PATH"), value)];
    }
    vec![]
}

#[cfg(all(feature = "piper", target_os = "macos"))]
fn macos_piper_dyld_dir(binary_path: &Path) -> Option<std::path::PathBuf> {
    let resolved = resolve_piper_binary_path(binary_path);
    let binary_arch = macho_arch(&resolved).map(normalize_arch);

    let mut dirs: Vec<PathBuf> = LIB_DIRS.iter().map(|s| PathBuf::from(*s)).collect();
    if let Ok(prefix) = std::env::var("HOMEBREW_PREFIX") {
        dirs.push(PathBuf::from(prefix).join("lib"));
    }
    if let Ok(out) = std::process::Command::new("brew").arg("--prefix").output() {
        if out.status.success() {
            let prefix = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !prefix.is_empty() {
                let lib = PathBuf::from(prefix).join("lib");
                if !dirs.iter().any(|d| d == &lib) {
                    dirs.push(lib);
                }
            }
        }
    }

    for lib_dir in &dirs {
        let dylib_path = lib_dir.join(ESPEAK_DYLIB);
        if !dylib_path.exists() {
            continue;
        }
        let dylib_arch = macho_arch(&dylib_path).map(normalize_arch);
        if let (Some(b), Some(d)) = (binary_arch.as_ref(), dylib_arch.as_ref()) {
            if b != d {
                continue;
            }
        }
        return Some(lib_dir.clone());
    }

    // Fallback: use brew --prefix lib. Prefer arch match when we can read the dylib; otherwise use prefix lib so Piper can try (avoids .exists() being false in some run environments).
    if let Ok(out) = std::process::Command::new("brew").arg("--prefix").output() {
        if out.status.success() {
            let prefix = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !prefix.is_empty() {
                let lib_dir = PathBuf::from(prefix).join("lib");
                let dylib_path = lib_dir.join(ESPEAK_DYLIB);
                if dylib_path.exists() {
                    let dylib_arch = macho_arch(&dylib_path).map(normalize_arch);
                    if let (Some(b), Some(d)) = (binary_arch.as_ref(), dylib_arch.as_ref()) {
                        if b == d {
                            return Some(lib_dir);
                        }
                    } else {
                        return Some(lib_dir);
                    }
                } else if binary_arch.as_deref() == Some("arm64") || binary_arch.is_none() {
                    // Dylib not visible from this process (e.g. sandbox); use brew prefix anyway when binary is arm64 or unknown (Apple Silicon default).
                    return Some(lib_dir);
                }
            }
        }
    }
    None
}

#[cfg(all(feature = "piper", target_os = "macos"))]
fn normalize_arch(arch: String) -> String {
    match arch.as_str() {
        "aarch64" | "arm64" => "arm64".to_string(),
        other => other.to_string(),
    }
}

/// Resolve to an absolute path so lipo can read the binary. If path is just "piper" or relative,
/// look it up in PATH.
#[cfg(all(feature = "piper", target_os = "macos"))]
fn resolve_piper_binary_path(binary_path: &Path) -> std::path::PathBuf {
    if binary_path.is_absolute() && binary_path.exists() {
        return binary_path.to_path_buf();
    }
    let name = binary_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("piper");
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                if let Ok(canon) = std::fs::canonicalize(&candidate) {
                    return canon;
                }
                return candidate;
            }
        }
    }
    binary_path.to_path_buf()
}

/// Returns the first architecture of a Mach-O file (e.g. "arm64", "x86_64") via `lipo -archs`.
#[cfg(all(feature = "piper", target_os = "macos"))]
fn macho_arch(path: &Path) -> Option<String> {
    let output = std::process::Command::new("lipo")
        .arg("-archs")
        .arg(path)
        .output()
        .ok()?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piper_subprocess_env_returns_vec() {
        let env = piper_subprocess_env(Path::new("/nonexistent"));
        assert!(env.len() <= 1);
        if let Some((k, _)) = env.first() {
            assert_eq!(k.to_str(), Some("DYLD_LIBRARY_PATH"));
        }
    }
}
