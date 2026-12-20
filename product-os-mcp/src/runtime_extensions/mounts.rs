//! Safe filesystem mount resolution and MIME detection.

use std::path::{Component, Path, PathBuf};

use crate::error::{ProductOSMcpError, Result};

/// Default mount root when `mountRoots` is empty: the manifest directory itself.
pub fn effective_mount_roots(manifest_dir: &Path, configured: &[PathBuf]) -> Vec<PathBuf> {
    if configured.is_empty() {
        vec![manifest_dir.to_path_buf()]
    } else {
        configured.iter().map(|r| manifest_dir.join(r)).collect()
    }
}

/// Resolve a relative path from a manifest, ensuring it stays within allowed mount roots.
pub fn resolve_mount_path(
    manifest_dir: &Path,
    mount_roots: &[PathBuf],
    rel_path: &Path,
) -> Result<PathBuf> {
    if rel_path.is_absolute() {
        return Err(ProductOSMcpError::Registry(format!(
            "absolute mount paths are not allowed: {}",
            rel_path.display()
        )));
    }
    if has_parent_traversal(rel_path) {
        return Err(ProductOSMcpError::Registry(format!(
            "path traversal rejected: {}",
            rel_path.display()
        )));
    }

    let candidate = manifest_dir.join(rel_path);
    let canonical = candidate.canonicalize().map_err(|e| {
        ProductOSMcpError::Registry(format!("mount path not found {}: {e}", candidate.display()))
    })?;

    let roots = effective_mount_roots(manifest_dir, mount_roots);
    for root in &roots {
        let root_canonical = root.canonicalize().unwrap_or_else(|_| root.clone());
        if canonical.starts_with(&root_canonical) {
            return Ok(canonical);
        }
    }

    Err(ProductOSMcpError::Registry(format!(
        "path '{}' escapes allowed mount roots",
        rel_path.display()
    )))
}

fn has_parent_traversal(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::ParentDir))
}

/// Guess MIME type from file extension.
pub fn guess_mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("md" | "markdown") => "text/markdown",
        Some("json") => "application/json",
        Some("txt") => "text/plain",
        Some("html" | "htm") => "text/html",
        Some("yaml" | "yml") => "application/yaml",
        Some("xml") => "application/xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// List files under a directory mount (non-recursive by default; one level for v1).
pub fn list_directory_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| {
        ProductOSMcpError::Registry(format!("read directory {}: {e}", dir.display()))
    })? {
        let entry = entry.map_err(|e| ProductOSMcpError::Registry(e.to_string()))?;
        let path = entry.path();
        if path.is_file() {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn rejects_parent_traversal() {
        assert!(has_parent_traversal(Path::new("../secret")));
        assert!(has_parent_traversal(Path::new("docs/../../etc/passwd")));
    }

    #[test]
    fn resolve_within_mount_root() {
        let tmp = TempDir::new().unwrap();
        let docs = tmp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let file = docs.join("readme.md");
        fs::write(&file, "# hi").unwrap();

        let resolved = resolve_mount_path(tmp.path(), &[], Path::new("docs/readme.md")).unwrap();
        assert_eq!(resolved, file.canonicalize().unwrap());
    }
}
