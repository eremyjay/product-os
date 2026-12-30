use std::{collections::BTreeMap, fmt, sync::Arc};

/// An immutable, bounded collection of UTF-8 metadata shared by contexts.
///
/// Values are deliberately omitted from debug output. Limits apply to the
/// number of entries and the total UTF-8 bytes in keys and values, not allocator
/// overhead. Metadata is not encrypted and should not contain secrets unless
/// the caller can protect the contexts that carry it.
#[derive(Clone)]
pub struct Metadata {
    entries: Arc<BTreeMap<String, String>>,
    bytes: usize,
}

impl Metadata {
    /// Look up a value without copying it.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Total UTF-8 bytes in keys and values.
    pub fn byte_len(&self) -> usize {
        self.bytes
    }
}

impl fmt::Debug for Metadata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Metadata")
            .field("entries", &self.len())
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

/// Builds immutable metadata under explicit entry and byte limits.
pub struct MetadataBuilder {
    entries: BTreeMap<String, String>,
    bytes: usize,
    max_entries: usize,
    max_bytes: usize,
}

impl MetadataBuilder {
    /// Set the maximum number of entries and total UTF-8 key/value bytes.
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: BTreeMap::new(),
            bytes: 0,
            max_entries,
            max_bytes,
        }
    }

    /// Insert or replace an entry, leaving the builder unchanged on error.
    pub fn insert(&mut self, key: &str, value: &str) -> Result<(), MetadataError> {
        if key.is_empty() {
            return Err(MetadataError::EmptyKey);
        }
        let old = self.entries.get(key);
        if old.is_none() && self.entries.len() >= self.max_entries {
            return Err(MetadataError::EntryLimit);
        }
        let old_bytes = old.map_or(0, |old_value| key.len() + old_value.len());
        let new_bytes = self
            .bytes
            .checked_sub(old_bytes)
            .and_then(|n| n.checked_add(key.len()))
            .and_then(|n| n.checked_add(value.len()))
            .filter(|n| *n <= self.max_bytes)
            .ok_or(MetadataError::ByteLimit)?;
        self.entries.insert(key.to_owned(), value.to_owned());
        self.bytes = new_bytes;
        Ok(())
    }

    /// Finish the builder and share the resulting metadata by reference count.
    pub fn build(self) -> Metadata {
        Metadata {
            entries: Arc::new(self.entries),
            bytes: self.bytes,
        }
    }
}

impl fmt::Debug for MetadataBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MetadataBuilder")
            .field("entries", &self.entries.len())
            .field("bytes", &self.bytes)
            .field("max_entries", &self.max_entries)
            .field("max_bytes", &self.max_bytes)
            .finish_non_exhaustive()
    }
}

/// Reason a metadata entry could not be added.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MetadataError {
    /// Keys must not be empty.
    EmptyKey,
    /// The entry count limit would be exceeded.
    EntryLimit,
    /// The byte limit would be exceeded, or the byte count overflowed.
    ByteLimit,
}

impl fmt::Display for MetadataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EmptyKey => "metadata key is empty",
            Self::EntryLimit => "metadata entry limit exceeded",
            Self::ByteLimit => "metadata byte limit exceeded",
        })
    }
}

impl std::error::Error for MetadataError {}
