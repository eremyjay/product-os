//! Workspace — per-run temporary directory for sandboxed file operations.
//!
//! Provides a scoped filesystem workspace where files can be written, read,
//! and listed. The workspace is backed by a temporary directory that is
//! automatically cleaned up on drop unless [`Workspace::persist`] is called.

pub mod runtime;
pub mod session;

use std::path::{Path, PathBuf};

use crate::error::{Result, SandboxError};

/// A scoped temporary directory for sandboxed file I/O.
///
/// All file paths are validated to prevent directory traversal attacks.
/// The temporary directory is deleted when the `Workspace` is dropped
/// unless [`persist`](Workspace::persist) is called first.
pub struct Workspace {
    dir: Option<tempfile::TempDir>,
    persisted_path: Option<PathBuf>,
}

impl Workspace {
    /// Create a new workspace with the default prefix `product-os-model-sandbox-workspace-`.
    pub fn new() -> Result<Self> {
        Self::new_with_prefix("product-os-model-sandbox-workspace-")
    }

    /// Create a new workspace with a custom prefix for the temp directory name.
    pub fn new_with_prefix(prefix: &str) -> Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix(prefix)
            .tempdir()
            .map_err(SandboxError::Io)?;
        Ok(Workspace {
            dir: Some(dir),
            persisted_path: None,
        })
    }

    /// Root path of the workspace directory.
    pub fn path(&self) -> &Path {
        if let Some(ref path) = self.persisted_path {
            path.as_path()
        } else {
            self.dir
                .as_ref()
                .expect("workspace not yet persisted")
                .path()
        }
    }

    /// Validate a relative filename and return its absolute path inside the workspace.
    ///
    /// Rejects absolute paths and paths containing `..` components.
    pub fn file_path(&self, name: &str) -> Result<PathBuf> {
        validate_filename(name)?;
        Ok(self.path().join(name))
    }

    /// Write a file into the workspace, creating subdirectories as needed.
    ///
    /// Returns the absolute path of the written file.
    pub fn write_file(&self, name: &str, contents: &str) -> Result<PathBuf> {
        let path = self.file_path(name)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(SandboxError::Io)?;
        }
        std::fs::write(&path, contents).map_err(SandboxError::Io)?;
        Ok(path)
    }

    /// Read a file from the workspace.
    pub fn read_file(&self, name: &str) -> Result<String> {
        let path = self.file_path(name)?;
        std::fs::read_to_string(&path).map_err(SandboxError::Io)
    }

    /// List all files in the workspace (relative paths).
    pub fn list_files(&self) -> Result<Vec<String>> {
        let root = self.path();
        let mut files = Vec::new();
        collect_files(root, root, &mut files)?;
        files.sort();
        Ok(files)
    }

    /// Consume the workspace, preventing automatic cleanup.
    ///
    /// Returns the path to the directory, which will no longer be deleted on drop.
    pub fn persist(mut self) -> PathBuf {
        if let Some(dir) = self.dir.take() {
            let path = dir.keep();
            self.persisted_path = Some(path.clone());
            path
        } else {
            self.persisted_path
                .clone()
                .expect("workspace already persisted")
        }
    }
}

fn validate_filename(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(SandboxError::Execution("filename must not be empty".into()));
    }
    if Path::new(name).is_absolute() {
        return Err(SandboxError::Execution(format!(
            "absolute paths are not allowed in workspace: {name}"
        )));
    }
    for component in Path::new(name).components() {
        if matches!(component, std::path::Component::ParentDir) {
            return Err(SandboxError::Execution(format!(
                "path traversal ('..') is not allowed in workspace: {name}"
            )));
        }
    }
    Ok(())
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<()> {
    let entries = std::fs::read_dir(dir).map_err(SandboxError::Io)?;
    for entry in entries {
        let entry = entry.map_err(SandboxError::Io)?;
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, out)?;
        } else {
            let relative = path
                .strip_prefix(root)
                .map_err(|e| SandboxError::Execution(e.to_string()))?;
            out.push(relative.to_string_lossy().to_string());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_and_read_roundtrip() {
        let ws = Workspace::new().unwrap();
        ws.write_file("hello.txt", "Hello, world!").unwrap();
        let contents = ws.read_file("hello.txt").unwrap();
        assert_eq!(contents, "Hello, world!");
    }

    #[test]
    fn rejects_path_traversal() {
        let ws = Workspace::new().unwrap();
        let result = ws.write_file("../etc/passwd", "evil");
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("path traversal"), "error was: {err}");
    }

    #[test]
    fn rejects_absolute_path() {
        let ws = Workspace::new().unwrap();
        let result = ws.write_file("/tmp/evil.txt", "evil");
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("absolute"), "error was: {err}");
    }

    #[test]
    fn rejects_empty_filename() {
        let ws = Workspace::new().unwrap();
        let result = ws.write_file("", "contents");
        assert!(result.is_err());
    }

    #[test]
    fn creates_subdirectories_automatically() {
        let ws = Workspace::new().unwrap();
        ws.write_file("subdir/nested/file.py", "print('hi')")
            .unwrap();
        let contents = ws.read_file("subdir/nested/file.py").unwrap();
        assert_eq!(contents, "print('hi')");
    }

    #[test]
    fn list_files_returns_sorted_relative_paths() {
        let ws = Workspace::new().unwrap();
        ws.write_file("b.txt", "b").unwrap();
        ws.write_file("a.txt", "a").unwrap();
        ws.write_file("sub/c.txt", "c").unwrap();
        let files = ws.list_files().unwrap();
        assert_eq!(files, vec!["a.txt", "b.txt", "sub/c.txt"]);
    }

    #[test]
    fn list_files_empty_workspace() {
        let ws = Workspace::new().unwrap();
        let files = ws.list_files().unwrap();
        assert!(files.is_empty());
    }

    #[test]
    fn file_path_returns_absolute_within_workspace() {
        let ws = Workspace::new().unwrap();
        let path = ws.file_path("test.py").unwrap();
        assert!(path.is_absolute());
        assert!(path.starts_with(ws.path()));
    }

    #[test]
    fn persist_prevents_cleanup() {
        let dir_path;
        {
            let ws = Workspace::new().unwrap();
            ws.write_file("keep.txt", "keep me").unwrap();
            dir_path = ws.persist();
        }
        assert!(dir_path.exists());
        assert!(dir_path.join("keep.txt").exists());
        // Clean up manually
        std::fs::remove_dir_all(&dir_path).ok();
    }

    #[test]
    fn read_nonexistent_file_fails() {
        let ws = Workspace::new().unwrap();
        let result = ws.read_file("nonexistent.txt");
        assert!(result.is_err());
    }
}
