use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Component, Path, PathBuf},
    pin::Pin,
    sync::Mutex,
};

use bytes::Bytes;
use futures_core::Stream;
use uuid::Uuid;

use super::MailboxError;

/// Interface for message and attachment payloads stored outside SQLite.
pub type BlobStream = Pin<Box<dyn Stream<Item = Result<Bytes, std::io::Error>> + Send>>;

pub trait BlobStore: Send + Sync {
    fn put(&self, relative_path: &str, bytes: &[u8]) -> Result<(), MailboxError>;
    fn put_many(&self, blobs: &[(&str, &[u8])]) -> Result<(), MailboxError> {
        let mut written = Vec::with_capacity(blobs.len());
        for (path, bytes) in blobs {
            if let Err(error) = self.put(path, bytes) {
                for path in written {
                    let _ = self.remove(path);
                }
                return Err(error);
            }
            written.push(*path);
        }
        Ok(())
    }
    fn read(&self, relative_path: &str) -> Result<Vec<u8>, MailboxError>;
    fn stream(&self, relative_path: &str) -> Result<BlobStream, MailboxError>;
    fn remove(&self, relative_path: &str) -> Result<(), MailboxError>;
    fn total_bytes(&self) -> Result<u64, MailboxError>;
}

/// Filesystem blob storage rooted in the persistent mailbox data directory.
pub struct FileBlobStore {
    root: PathBuf,
    maximum_bytes: u64,
    capacity_lock: Mutex<()>,
}

impl FileBlobStore {
    pub fn new(root: PathBuf, maximum_bytes: u64) -> Result<Self, MailboxError> {
        fs::create_dir_all(root.join("raw")).map_err(|_| MailboxError::StorageUnavailable)?;
        fs::create_dir_all(root.join("attachments"))
            .map_err(|_| MailboxError::StorageUnavailable)?;
        Ok(Self {
            root,
            maximum_bytes,
            capacity_lock: Mutex::new(()),
        })
    }

    fn resolve(&self, relative_path: &str) -> Result<PathBuf, MailboxError> {
        let path = Path::new(relative_path);
        if path.as_os_str().is_empty()
            || path.components().any(|part| {
                matches!(
                    part,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(MailboxError::InvalidRequest);
        }
        Ok(self.root.join(path))
    }

    fn directory_size(path: &Path) -> Result<u64, MailboxError> {
        let mut entries = fs::read_dir(path).map_err(|_| MailboxError::StorageUnavailable)?;
        entries.try_fold(0_u64, |total, entry| {
            let entry = entry.map_err(|_| MailboxError::StorageUnavailable)?;
            let metadata = entry
                .metadata()
                .map_err(|_| MailboxError::StorageUnavailable)?;
            let size = if metadata.is_dir() {
                Self::directory_size(&entry.path())?
            } else {
                metadata.len()
            };
            total
                .checked_add(size)
                .ok_or(MailboxError::CapacityExceeded)
        })
    }
}

impl BlobStore for FileBlobStore {
    fn put(&self, relative_path: &str, bytes: &[u8]) -> Result<(), MailboxError> {
        self.put_many(&[(relative_path, bytes)])
    }

    fn put_many(&self, blobs: &[(&str, &[u8])]) -> Result<(), MailboxError> {
        let _guard = self
            .capacity_lock
            .lock()
            .map_err(|_| MailboxError::StorageUnavailable)?;
        let additional_bytes = blobs.iter().try_fold(0_u64, |total, (_, bytes)| {
            total
                .checked_add(bytes.len() as u64)
                .ok_or(MailboxError::CapacityExceeded)
        })?;
        let current = self.total_bytes()?;
        let updated = current
            .checked_add(additional_bytes)
            .ok_or(MailboxError::CapacityExceeded)?;
        if updated > self.maximum_bytes {
            return Err(MailboxError::CapacityExceeded);
        }

        let mut written = Vec::with_capacity(blobs.len());
        for (relative_path, bytes) in blobs {
            if let Err(error) = self.write_blob(relative_path, bytes) {
                for path in written {
                    let _ = self.remove(path);
                }
                return Err(error);
            }
            written.push(*relative_path);
        }
        Ok(())
    }

    fn read(&self, relative_path: &str) -> Result<Vec<u8>, MailboxError> {
        fs::read(self.resolve(relative_path)?).map_err(|_| MailboxError::StorageUnavailable)
    }

    fn stream(&self, relative_path: &str) -> Result<BlobStream, MailboxError> {
        let file = File::open(self.resolve(relative_path)?)
            .map_err(|_| MailboxError::StorageUnavailable)?;
        let file = tokio::fs::File::from_std(file);
        Ok(Box::pin(tokio_util::io::ReaderStream::new(file)))
    }

    fn remove(&self, relative_path: &str) -> Result<(), MailboxError> {
        let path = self.resolve(relative_path)?;
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(MailboxError::StorageUnavailable),
        }
    }

    fn total_bytes(&self) -> Result<u64, MailboxError> {
        Self::directory_size(&self.root)
    }
}

impl FileBlobStore {
    fn write_blob(&self, relative_path: &str, bytes: &[u8]) -> Result<(), MailboxError> {
        let path = self.resolve(relative_path)?;
        let parent = path.parent().ok_or(MailboxError::InvalidRequest)?;
        fs::create_dir_all(parent).map_err(|_| MailboxError::StorageUnavailable)?;
        let temporary = parent.join(format!(".{}.tmp", Uuid::new_v4()));
        let write_result = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .map_err(|_| MailboxError::StorageUnavailable)?;
            file.write_all(bytes)
                .map_err(|_| MailboxError::StorageUnavailable)?;
            file.sync_all()
                .map_err(|_| MailboxError::StorageUnavailable)?;
            fs::rename(&temporary, &path).map_err(|_| MailboxError::StorageUnavailable)?;
            File::open(parent)
                .and_then(|directory| directory.sync_all())
                .map_err(|_| MailboxError::StorageUnavailable)
        })();
        if write_result.is_err() {
            let _ = fs::remove_file(temporary);
            let _ = fs::remove_file(path);
        }
        write_result
    }
}
