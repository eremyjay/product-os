//! Cache layer for checker outputs. Key = (checker_id, crate_path, source hash). Invalidate on config/tool change or --no-cache.

use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// Default cache directory (under env XDG_CACHE_HOME, or temp).
pub fn default_cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .map(|p| p.join("product-os-code-fixer"))
        .unwrap_or_else(|| std::env::temp_dir().join("product-os-code-fixer"))
}

/// Compute a hash of relevant inputs for a checker: crate path + Cargo.toml + all .rs mtimes (or content hash).
pub fn compute_checker_input_hash(
    checker_id: &str,
    crate_root: &Path,
    config: &Config,
) -> Result<u64, Box<dyn std::error::Error + Send + Sync>> {
    let mut hasher = DefaultHasher::new();
    checker_id.hash(&mut hasher);
    crate_root.to_string_lossy().hash(&mut hasher);
    // Include config exclude and checker-relevant options so cache invalidates when config changes.
    for e in &config.exclude {
        e.hash(&mut hasher);
    }
    // Hash Cargo.toml and .rs files under crate (respect exclude)
    let cargo_toml = crate_root.join("Cargo.toml");
    match fs::metadata(&cargo_toml) {
        Ok(meta) if meta.is_file() => {
            meta.modified()?.hash(&mut hasher);
            meta.len().hash(&mut hasher);
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    hash_rs_files(crate_root, config, &mut hasher)?;
    Ok(hasher.finish())
}

fn hash_rs_files(
    base: &Path,
    config: &Config,
    hasher: &mut DefaultHasher,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    base.hash(hasher);
    let mut entries = fs::read_dir(base)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();

        if path.is_dir() {
            if name_str == "target" || name_str == "out" || name_str.starts_with('.') {
                continue;
            }
            if config.is_excluded(&path) {
                continue;
            }
            hash_rs_files(&path, config, hasher)?;
            continue;
        }

        if !name_str.ends_with(".rs") {
            continue;
        }
        if config.is_excluded(&path) {
            continue;
        }

        let meta = fs::metadata(&path)?;
        path.strip_prefix(base).unwrap_or(&path).hash(hasher);
        meta.modified()?.hash(hasher);
        meta.len().hash(hasher);
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub struct CacheEntry {
    pub findings: Vec<crate::finding::Finding>,
}

/// Load cached findings if key matches. Returns None on miss or error.
pub fn load_cached(cache_dir: &Path, key: u64) -> Option<Vec<crate::finding::Finding>> {
    let path = cache_dir.join(format!("{:016x}.json", key));
    use crate::logging::{observe, Observation, CACHE_LOOKUP, OPERATION_FAILED};
    let miss = || {
        observe(
            &CACHE_LOOKUP,
            Observation {
                reason: "missing",
                explanation: "No cache entry was found. The checker will run.",
                stage: "cache_read",
                outcome: "miss",
                cause: None,
                checker: None,
                findings: None,
                duration_ms: None,
            },
        )
    };
    let data = match fs::read_to_string(&path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            miss();
            return None;
        }
        Err(error) => {
            observe(
                &OPERATION_FAILED,
                Observation {
                    reason: "cache_read_failed",
                    explanation: "The cache entry could not be read. The checker will run.",
                    stage: "cache_read",
                    outcome: "failed",
                    cause: Some(crate::logging::io_reason(&error)),
                    checker: None,
                    findings: None,
                    duration_ms: None,
                },
            );
            return None;
        }
    };
    let entry: CacheEntry = match serde_json::from_str(&data) {
        Ok(entry) => entry,
        Err(_) => {
            observe(
                &OPERATION_FAILED,
                Observation {
                    reason: "invalid_cache_entry",
                    explanation: "The cache entry could not be decoded. The checker will run.",
                    stage: "cache_decode",
                    outcome: "failed",
                    cause: Some("invalid_data"),
                    checker: None,
                    findings: None,
                    duration_ms: None,
                },
            );
            return None;
        }
    };
    observe(
        &CACHE_LOOKUP,
        Observation {
            reason: "found",
            explanation: "Cached findings were decoded successfully.",
            stage: "cache_read",
            outcome: "hit",
            cause: None,
            checker: None,
            findings: Some(entry.findings.len()),
            duration_ms: None,
        },
    );
    Some(entry.findings)
}

/// Store findings in cache.
pub fn store_cached(
    cache_dir: &Path,
    key: u64,
    findings: &[crate::finding::Finding],
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    fs::create_dir_all(cache_dir)?;
    let path = cache_dir.join(format!("{:016x}.json", key));
    let entry = CacheEntry {
        findings: findings.to_vec(),
    };
    fs::write(path, serde_json::to_string_pretty(&entry)?)?;
    Ok(())
}
