use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Result, SandboxError};

fn merge_scalar<T>(a: Option<T>, b: Option<T>) -> Option<T> {
    b.or(a)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionDirConfig {
    pub root_path: Option<String>,
    pub temp_base: Option<String>,
    pub prefix: Option<String>,
    pub persist: Option<bool>,
    pub max_size_mb: Option<u64>,
}

impl SessionDirConfig {
    pub fn merge(self, other: SessionDirConfig) -> SessionDirConfig {
        SessionDirConfig {
            root_path: merge_scalar(self.root_path, other.root_path),
            temp_base: merge_scalar(self.temp_base, other.temp_base),
            prefix: merge_scalar(self.prefix, other.prefix),
            persist: merge_scalar(self.persist, other.persist),
            max_size_mb: merge_scalar(self.max_size_mb, other.max_size_mb),
        }
    }
}

pub struct SessionDir {
    root: PathBuf,
    is_temp: bool,
    temp_handle: Option<tempfile::TempDir>,
    persist: bool,
    max_size_bytes: Option<u64>,
}

impl SessionDir {
    pub fn new(config: &SessionDirConfig) -> Result<Self> {
        let persist = config.persist.unwrap_or(false);
        let max_size_bytes = config.max_size_mb.map(|mb| mb * 1024 * 1024);

        if let Some(ref root_path) = config.root_path {
            let root = PathBuf::from(root_path);
            std::fs::create_dir_all(&root).map_err(SandboxError::Io)?;
            Ok(SessionDir {
                root,
                is_temp: false,
                temp_handle: None,
                persist,
                max_size_bytes,
            })
        } else {
            let prefix = config.prefix.as_deref().unwrap_or("sandbox-session-");
            let temp_dir = if let Some(ref base) = config.temp_base {
                tempfile::Builder::new()
                    .prefix(prefix)
                    .tempdir_in(base)
                    .map_err(SandboxError::Io)?
            } else {
                tempfile::Builder::new()
                    .prefix(prefix)
                    .tempdir()
                    .map_err(SandboxError::Io)?
            };
            let root = temp_dir.path().to_path_buf();

            let (temp_handle, persist) = if persist {
                let _ = temp_dir.keep();
                (None, true)
            } else {
                (Some(temp_dir), false)
            };

            Ok(SessionDir {
                root,
                is_temp: true,
                temp_handle,
                persist,
                max_size_bytes,
            })
        }
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    pub fn write_file(&self, name: &str, contents: &str) -> Result<PathBuf> {
        validate_filename(name)?;
        if self.max_size_bytes.is_some() {
            self.check_size_limit(contents.len() as u64)?;
        }
        let path = self.root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(SandboxError::Io)?;
        }
        std::fs::write(&path, contents).map_err(SandboxError::Io)?;
        Ok(path)
    }

    pub fn read_file(&self, name: &str) -> Result<String> {
        let path = self.file_path(name)?;
        std::fs::read_to_string(&path).map_err(SandboxError::Io)
    }

    pub fn list_files(&self) -> Result<Vec<String>> {
        let mut files = Vec::new();
        collect_files(&self.root, &self.root, &mut files)?;
        files.sort();
        Ok(files)
    }

    pub fn file_path(&self, name: &str) -> Result<PathBuf> {
        validate_filename(name)?;
        Ok(self.root.join(name))
    }

    pub fn persist(&mut self) -> PathBuf {
        if let Some(temp) = self.temp_handle.take() {
            let _ = temp.keep();
            self.persist = true;
        }
        self.root.clone()
    }

    pub fn total_size(&self) -> Result<u64> {
        fn sum_dir(path: &Path) -> Result<u64> {
            let mut total = 0u64;
            for entry in std::fs::read_dir(path).map_err(SandboxError::Io)? {
                let entry = entry.map_err(SandboxError::Io)?;
                let path = entry.path();
                if path.is_dir() {
                    total += sum_dir(&path)?;
                } else {
                    total += path.metadata().map_err(SandboxError::Io)?.len();
                }
            }
            Ok(total)
        }
        sum_dir(&self.root)
    }

    pub fn check_size_limit(&self, additional_bytes: u64) -> Result<()> {
        if let Some(max) = self.max_size_bytes {
            let current = self.total_size()?;
            if current.saturating_add(additional_bytes) > max {
                return Err(SandboxError::ConfigValidation(format!(
                    "session size limit exceeded (max {} bytes, current {} + {} would exceed)",
                    max, current, additional_bytes
                )));
            }
        }
        Ok(())
    }
}

impl Drop for SessionDir {
    fn drop(&mut self) {
        if self.is_temp
            && !self.persist
            && let Some(temp) = self.temp_handle.take()
        {
            let _ = temp.close();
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
