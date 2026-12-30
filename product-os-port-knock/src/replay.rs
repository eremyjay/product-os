//! Durable anti-replay state for authorization messages.

use crate::{Error, Result};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// Durable store that atomically consumes authorization nonces.
pub struct ReplayStore {
    path: PathBuf,
    capacity: usize,
    entries: Mutex<HashMap<String, u64>>,
    _lock: InstanceLock,
}

/// Exclusive daemon-state lock shared by the server and maintenance commands.
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    /// Acquire an exclusive process lock at the given path.
    pub fn acquire(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let parent = path
            .parent()
            .ok_or_else(|| Error::InvalidConfig("lock file needs a parent directory".to_owned()))?;
        fs::create_dir_all(parent).map_err(|error| Error::io(parent, error))?;
        set_private_dir(parent)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(|error| Error::io(path, error))?;
        file.try_lock_exclusive().map_err(|error| {
            if error.kind() == std::io::ErrorKind::WouldBlock {
                Error::AlreadyRunning
            } else {
                Error::io(path, error)
            }
        })?;
        Ok(Self { _file: file })
    }
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    version: u8,
    entries: HashMap<String, u64>,
}

impl ReplayStore {
    /// Open the store, taking an exclusive process lock.
    pub fn open(path: impl AsRef<Path>, capacity: usize) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let parent = path.parent().ok_or_else(|| {
            Error::InvalidConfig("replay store needs a parent directory".to_owned())
        })?;
        fs::create_dir_all(parent).map_err(|error| Error::io(parent, error))?;
        set_private_dir(parent)?;
        let lock_path = parent.join("daemon.lock");
        let lock = InstanceLock::acquire(&lock_path)?;
        let entries = if path.exists() {
            let content = fs::read(&path).map_err(|error| Error::io(&path, error))?;
            let snapshot: Snapshot = serde_json::from_slice(&content)
                .map_err(|error| Error::CorruptState(error.to_string()))?;
            if snapshot.version != 1 || snapshot.entries.len() > capacity {
                return Err(Error::CorruptState(
                    "unsupported replay state version or capacity".to_owned(),
                ));
            }
            snapshot.entries
        } else {
            HashMap::new()
        };
        Ok(Self {
            path,
            capacity,
            entries: Mutex::new(entries),
            _lock: lock,
        })
    }

    /// Atomically consume a nonce until its expiration time.
    pub fn consume(&self, key: &str, expires_at: u64, now: u64) -> Result<()> {
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| Error::Unavailable("replay-store lock poisoned".to_owned()))?;
        entries.retain(|_, expiry| *expiry > now);
        if entries.contains_key(key) {
            return Err(Error::Authentication);
        }
        if entries.len() >= self.capacity {
            return Err(Error::ReplayStoreFull);
        }
        entries.insert(key.to_owned(), expires_at);
        // Keep the nonce consumed in memory if persistence reports an
        // ambiguous failure (for example, a successful rename followed by a
        // failed directory sync). Failing closed is safer than accepting a
        // possible replay in the current process.
        write_snapshot(&self.path, &entries)
    }
}

fn write_snapshot(path: &Path, entries: &HashMap<String, u64>) -> Result<()> {
    let snapshot = Snapshot {
        version: 1,
        entries: entries.clone(),
    };
    let data =
        serde_json::to_vec(&snapshot).map_err(|error| Error::CorruptState(error.to_string()))?;
    let tmp = path.with_extension("tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)
        .map_err(|error| Error::io(&tmp, error))?;
    set_private_file(&file)?;
    file.write_all(&data)
        .map_err(|error| Error::io(&tmp, error))?;
    file.sync_all().map_err(|error| Error::io(&tmp, error))?;
    fs::rename(&tmp, path).map_err(|error| Error::io(path, error))?;
    if let Some(parent) = path.parent() {
        File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| Error::io(parent, error))?;
    }
    Ok(())
}

#[cfg(unix)]
fn set_private_dir(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| Error::io(path, error))
}

#[cfg(not(unix))]
fn set_private_dir(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn set_private_file(file: &File) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|error| Error::io("replay temporary file", error))
}

#[cfg(not(unix))]
fn set_private_file(_file: &File) -> Result<()> {
    Ok(())
}
