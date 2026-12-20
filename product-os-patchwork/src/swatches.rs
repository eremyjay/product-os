use rusqlite::{params, Connection, OptionalExtension};
use sha2::Digest;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{SystemTime, UNIX_EPOCH},
};

static COMPRESSION_ATTEMPTED: AtomicU64 = AtomicU64::new(0);
static COMPRESSION_STORED: AtomicU64 = AtomicU64::new(0);
static COMPRESSION_RAW_BYTES: AtomicU64 = AtomicU64::new(0);
static COMPRESSION_OUTPUT_BYTES: AtomicU64 = AtomicU64::new(0);
static COMPRESSION_NS: AtomicU64 = AtomicU64::new(0);
static DECOMPRESSION_ATTEMPTED: AtomicU64 = AtomicU64::new(0);
static DECOMPRESSION_RAW_BYTES: AtomicU64 = AtomicU64::new(0);
static DECOMPRESSION_INPUT_BYTES: AtomicU64 = AtomicU64::new(0);
static DECOMPRESSION_NS: AtomicU64 = AtomicU64::new(0);

pub(super) fn record_compression(raw: usize, output: usize, stored: bool, elapsed_ns: u64) {
    COMPRESSION_ATTEMPTED.fetch_add(1, Ordering::Relaxed);
    COMPRESSION_RAW_BYTES.fetch_add(raw as u64, Ordering::Relaxed);
    COMPRESSION_OUTPUT_BYTES.fetch_add(output as u64, Ordering::Relaxed);
    COMPRESSION_NS.fetch_add(elapsed_ns, Ordering::Relaxed);
    if stored {
        COMPRESSION_STORED.fetch_add(1, Ordering::Relaxed);
    }
}

pub(super) fn record_decompression(raw: usize, input: usize, elapsed_ns: u64) {
    DECOMPRESSION_ATTEMPTED.fetch_add(1, Ordering::Relaxed);
    DECOMPRESSION_RAW_BYTES.fetch_add(raw as u64, Ordering::Relaxed);
    DECOMPRESSION_INPUT_BYTES.fetch_add(input as u64, Ordering::Relaxed);
    DECOMPRESSION_NS.fetch_add(elapsed_ns, Ordering::Relaxed);
}

pub(super) fn emit_compression_metrics() {
    eprintln!("patchwork_compression_metrics attempted={} stored={} raw_bytes={} compressed_bytes={} compress_ns={} decompressions={} decompressed_raw_bytes={} compressed_input_bytes={} decompress_ns={}",
        COMPRESSION_ATTEMPTED.load(Ordering::Relaxed), COMPRESSION_STORED.load(Ordering::Relaxed),
        COMPRESSION_RAW_BYTES.load(Ordering::Relaxed), COMPRESSION_OUTPUT_BYTES.load(Ordering::Relaxed),
        COMPRESSION_NS.load(Ordering::Relaxed), DECOMPRESSION_ATTEMPTED.load(Ordering::Relaxed),
        DECOMPRESSION_RAW_BYTES.load(Ordering::Relaxed), DECOMPRESSION_INPUT_BYTES.load(Ordering::Relaxed),
        DECOMPRESSION_NS.load(Ordering::Relaxed));
}

const PACK_MAGIC: &[u8; 8] = b"PWSWATCH";
const PACK_VERSION: u32 = 4;
const LEGACY_PACK_VERSION: u32 = 1;
const PREVIOUS_PACK_VERSION: u32 = 2;
const EARLIER_PACK_VERSION: u32 = 3;
const HEADER_SIZE: u64 = 28;
const LEGACY_MANIFEST_ENTRY_SIZE: usize = 49;
const MANIFEST_ENTRY_SIZE: usize = 58;
const ENCODING_RAW: u8 = 0;
const ENCODING_ZSTD: u8 = 1;
const FILE_FRAGMENT_LIST_KIND: &str = "file-fragment-list-v1";
const FILE_FRAGMENT_MAGIC: &[u8; 4] = b"PWF\x01";
const FRAGMENT_MIN_BYTES: usize = 16 * 1024;
const FRAGMENT_TARGET_BYTES: usize = 64 * 1024;
const FRAGMENT_MAX_BYTES: usize = 256 * 1024;
const SMALL_FRAGMENT_MIN_BYTES: usize = 1024;
const SMALL_FRAGMENT_TARGET_BYTES: usize = 2 * 1024;
const SMALL_FRAGMENT_MAX_BYTES: usize = 4 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
struct PackEntry {
    file_id: String,
    kind: String,
    encoding: u8,
    offset: u64,
    length: u64,
    raw_length: u64,
}

#[derive(Clone)]
pub(super) struct PackSummary {
    pub id: String,
    pub byte_length: u64,
    pub entries: Vec<String>,
}

pub(super) struct WorkloomSwatchReader {
    root: PathBuf,
    swatch_map: Arc<SwatchMap>,
    pack_files: HashMap<[u8; 32], File>,
    decompressor: zstd::bulk::Decompressor<'static>,
}

struct InjectedStorageFullWriter<'a> {
    output: &'a mut File,
    fail_on_next_write: bool,
}

impl Write for InjectedStorageFullWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.fail_on_next_write {
            self.fail_on_next_write = false;
            let partial_length = (bytes.len() / 2).max(1).min(bytes.len());
            self.output.write_all(&bytes[..partial_length])?;
            return Err(std::io::Error::other("injected storage-full failure"));
        }
        self.output.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.output.flush()
    }
}

impl WorkloomSwatchReader {
    pub(super) fn new(root: &Path) -> Result<Self, String> {
        Ok(Self {
            root: root.to_path_buf(),
            swatch_map: swatch_map_for_root(root)?,
            pack_files: HashMap::new(),
            decompressor: zstd::bulk::Decompressor::new().map_err(super::display)?,
        })
    }

    pub(super) fn copy_to_workloom_file(
        &mut self,
        file_id: &str,
        destination: &Path,
        sync_contents: bool,
    ) -> Result<bool, String> {
        let Some(location) = self.swatch_map.get(file_id)? else {
            return Ok(false);
        };
        if location.kind == FILE_FRAGMENT_LIST_KIND {
            let parent = destination.parent().ok_or("Workloom file has no parent")?;
            let temporary = parent.join(format!(
                ".patchwork-copy-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            let result = (|| {
                let mut output = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&temporary)
                    .map_err(super::display)?;
                let copied = if super::io_fault_matches(Some("loom-create-materialize"), "write") {
                    let mut faulting_output = InjectedStorageFullWriter {
                        output: &mut output,
                        fail_on_next_write: true,
                    };
                    read_fragmented_file_to(&self.root, file_id, &mut faulting_output)?
                } else {
                    read_fragmented_file_to(&self.root, file_id, &mut output)?
                };
                copied.ok_or_else(|| format!("fragmented file swatch is missing: {file_id}"))?;
                if sync_contents {
                    output.sync_all().map_err(super::display)?;
                }
                drop(output);
                fs::rename(&temporary, destination).map_err(super::display)
            })();
            if result.is_err() {
                let _ = fs::remove_file(&temporary);
            }
            return result.map(|()| true);
        }
        if !self.pack_files.contains_key(&location.pack_id) {
            let path = self
                .root
                .join("swatches")
                .join(format!("{}.pws", super::hex(&location.pack_id)));
            self.pack_files
                .insert(location.pack_id, File::open(path).map_err(super::display)?);
        }
        let input = self
            .pack_files
            .get_mut(&location.pack_id)
            .ok_or("opened swatch pack disappeared from Workloom reader")?;
        let pack_entry = PackEntry {
            file_id: file_id.to_owned(),
            kind: location.kind,
            encoding: location.encoding,
            offset: location.offset,
            length: location.length,
            raw_length: location.raw_length,
        };
        let parent = destination.parent().ok_or("Workloom file has no parent")?;
        let temporary = parent.join(format!(
            ".patchwork-copy-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let result = (|| {
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .map_err(super::display)?;
            if pack_entry.encoding == ENCODING_ZSTD
                && pack_entry.raw_length <= 1024 * 1024
                && pack_entry.length <= 2 * 1024 * 1024
            {
                input
                    .seek(SeekFrom::Start(pack_entry.offset))
                    .map_err(super::display)?;
                let mut compressed =
                    vec![0; usize::try_from(pack_entry.length).map_err(super::display)?];
                input.read_exact(&mut compressed).map_err(super::display)?;
                let mut decoded =
                    vec![0; usize::try_from(pack_entry.raw_length).map_err(super::display)?];
                let decompression_started = std::time::Instant::now();
                let decoded_length = self
                    .decompressor
                    .decompress_to_buffer(&compressed, &mut decoded)
                    .map_err(super::display)?;
                super::swatches::record_decompression(
                    pack_entry.raw_length as usize,
                    pack_entry.length as usize,
                    decompression_started
                        .elapsed()
                        .as_nanos()
                        .min(u64::MAX as u128) as u64,
                );
                if decoded_length != decoded.len()
                    || super::swatch_id(&pack_entry.kind, &decoded) != file_id
                {
                    return Err(format!("packed swatch hash mismatch: {file_id}"));
                }
                if super::io_fault_matches(Some("loom-create-materialize"), "write") {
                    let partial_length = decoded.len() / 2;
                    output
                        .write_all(&decoded[..partial_length])
                        .map_err(super::display)?;
                    output.flush().map_err(super::display)?;
                    return Err(super::injected_io_failure(
                        "loom-create-materialize",
                        "write",
                        "injected filesystem write failure",
                    ));
                }
                output.write_all(&decoded).map_err(super::display)?;
            } else {
                if super::io_fault_matches(Some("loom-create-materialize"), "write") {
                    let mut faulting_output = InjectedStorageFullWriter {
                        output: &mut output,
                        fail_on_next_write: true,
                    };
                    decode_entry_to(input, &pack_entry, &mut faulting_output)?;
                } else {
                    decode_entry_to(input, &pack_entry, &mut output)?;
                }
            }
            if sync_contents {
                output.sync_all().map_err(super::display)?;
            }
            drop(output);
            fs::rename(&temporary, destination).map_err(super::display)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result.map(|()| true)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PackLocation {
    pack_id: [u8; 32],
    offset: u64,
    length: u64,
    raw_length: u64,
    encoding: u8,
    kind: String,
}

struct SwatchMap {
    connection: Mutex<Connection>,
}

static SWATCH_MAP_CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<SwatchMap>>>> = OnceLock::new();

pub(super) struct Writer {
    root: PathBuf,
    swatches: PathBuf,
    swatch_map: Arc<SwatchMap>,
    temporary: PathBuf,
    file: Option<File>,
    entries: BTreeMap<String, PackEntry>,
    payload_offset: u64,
}

impl Writer {
    pub(super) fn new(root: &Path) -> Result<Self, String> {
        Self::new_with_temporary_prefix(root, ".swatch")
    }

    pub(super) fn new_prepared(root: &Path) -> Result<Self, String> {
        Self::new_with_temporary_prefix(root, ".swatch-preparing")
    }

    fn new_with_temporary_prefix(root: &Path, prefix: &str) -> Result<Self, String> {
        let swatches = root.join("swatches");
        fs::create_dir_all(&swatches).map_err(super::display)?;
        let swatch_map = swatch_map_for_root(root)?;
        let temporary = swatches.join(format!(
            "{prefix}-{}-{}.tmp",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let mut file = OpenOptions::new()
            .write(true)
            .read(true)
            .create_new(true)
            .open(&temporary)
            .map_err(super::display)?;
        file.write_all(&[0u8; HEADER_SIZE as usize])
            .map_err(super::display)?;
        Ok(Self {
            root: root.to_path_buf(),
            swatches,
            swatch_map,
            temporary,
            file: Some(file),
            entries: BTreeMap::new(),
            payload_offset: HEADER_SIZE,
        })
    }

    pub(super) fn put(&mut self, kind: &str, bytes: &[u8]) -> Result<String, String> {
        let id = super::swatch_id(kind, bytes);
        if kind == "file"
            && bytes.len() >= 2 * super::SWATCH_PACK_THRESHOLD
            && std::env::var("PATCHWORK_EXPERIMENTAL_FRAGMENT_STORAGE").as_deref() == Ok("1")
        {
            if !self.has_swatch(&id)? {
                if file_sample_compresses_well(bytes)? {
                    self.put_at("file", &id, bytes)?;
                } else {
                    self.put_fragmented_file(&id, bytes)?;
                }
            }
            return Ok(id);
        }
        self.put_at(kind, &id, bytes)?;
        Ok(id)
    }

    pub(super) fn put_fragmented_file(
        &mut self,
        file_id: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        if self.entries.contains_key(file_id)
            || self.swatch_map.get(file_id)?.is_some()
            || super::find_single_swatch_path(&self.root, file_id).is_some()
        {
            return Ok(());
        }
        let fragments = content_defined_fragments(bytes);
        let mut manifest = Vec::with_capacity(16 + fragments.len() * 40);
        manifest.extend_from_slice(FILE_FRAGMENT_MAGIC);
        manifest.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        manifest.extend_from_slice(&(fragments.len() as u32).to_le_bytes());
        for fragment in fragments {
            let fragment_id = super::swatch_id("fragment", fragment);
            self.put_entry("fragment", &fragment_id, fragment)?;
            manifest.extend_from_slice(&super::decode_hex_32(&fragment_id)?);
            manifest.extend_from_slice(&(fragment.len() as u64).to_le_bytes());
        }
        self.put_entry(FILE_FRAGMENT_LIST_KIND, file_id, &manifest)
    }

    pub(super) fn put_fragmented_reader(
        &mut self,
        reader: &mut (impl Read + Seek),
        expected_length: u64,
    ) -> Result<String, String> {
        self.put_fragmented_reader_with_limits(
            reader,
            expected_length,
            FRAGMENT_MIN_BYTES,
            FRAGMENT_TARGET_BYTES,
            FRAGMENT_MAX_BYTES,
        )
    }

    pub(super) fn put_small_fragmented_reader(
        &mut self,
        reader: &mut (impl Read + Seek),
        expected_length: u64,
    ) -> Result<String, String> {
        self.put_fragmented_reader_with_limits(
            reader,
            expected_length,
            SMALL_FRAGMENT_MIN_BYTES,
            SMALL_FRAGMENT_TARGET_BYTES,
            SMALL_FRAGMENT_MAX_BYTES,
        )
    }

    fn put_fragmented_reader_with_limits(
        &mut self,
        reader: &mut (impl Read + Seek),
        expected_length: u64,
        minimum: usize,
        target: usize,
        maximum: usize,
    ) -> Result<String, String> {
        reader.seek(SeekFrom::Start(0)).map_err(super::display)?;
        let payload_start = self.payload_offset;
        let mut file_hasher = super::new_swatch_hasher("file");
        let mut read_buffer = [0u8; 64 * 1024];
        let mut fragment = Vec::with_capacity(target);
        let mut fragment_hash = 0u64;
        let mut total_length = 0u64;
        let mut manifest = Vec::new();
        manifest.extend_from_slice(FILE_FRAGMENT_MAGIC);
        manifest.extend_from_slice(&expected_length.to_le_bytes());
        manifest.extend_from_slice(&0u32.to_le_bytes());
        let mut fragment_count = 0u32;

        loop {
            let count = match reader.read(&mut read_buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(super::display(error)),
            };
            file_hasher.update(&read_buffer[..count]);
            total_length = total_length
                .checked_add(count as u64)
                .ok_or("file length overflow while fragmenting")?;
            let mut fragment_start = 0;
            for (index, incoming) in read_buffer[..count].iter().enumerate() {
                fragment_hash = fragment_hash
                    .wrapping_shl(1)
                    .wrapping_add(FRAGMENT_GEAR[*incoming as usize]);
                let length = fragment.len() + index + 1 - fragment_start;
                if length >= minimum
                    && ((fragment_hash & (target as u64 - 1)) == 0 || length >= maximum)
                {
                    fragment.extend_from_slice(&read_buffer[fragment_start..=index]);
                    self.append_fragment(&mut manifest, &fragment, &mut fragment_count)?;
                    fragment.clear();
                    fragment_hash = 0;
                    fragment_start = index + 1;
                }
            }
            fragment.extend_from_slice(&read_buffer[fragment_start..count]);
        }
        if total_length != expected_length {
            return Err(format!(
                "file size changed while fragmenting: expected {expected_length}, read {total_length}"
            ));
        }
        if !fragment.is_empty() {
            self.append_fragment(&mut manifest, &fragment, &mut fragment_count)?;
        }

        let file_id = super::hex(&file_hasher.finalize());
        if self.has_swatch(&file_id)? {
            self.remove_entries_after(payload_start)?;
            return Ok(file_id);
        }
        manifest[12..16].copy_from_slice(&fragment_count.to_le_bytes());
        self.put_entry(FILE_FRAGMENT_LIST_KIND, &file_id, &manifest)?;
        Ok(file_id)
    }

    fn append_fragment(
        &mut self,
        manifest: &mut Vec<u8>,
        fragment: &[u8],
        fragment_count: &mut u32,
    ) -> Result<(), String> {
        *fragment_count = fragment_count
            .checked_add(1)
            .ok_or("file-fragment list has too many fragments")?;
        let fragment_id = super::swatch_id("fragment", fragment);
        self.put_entry("fragment", &fragment_id, fragment)?;
        manifest.extend_from_slice(&super::decode_hex_32(&fragment_id)?);
        manifest.extend_from_slice(&(fragment.len() as u64).to_le_bytes());
        Ok(())
    }

    fn remove_entries_after(&mut self, payload_offset: u64) -> Result<(), String> {
        let file = self
            .file
            .as_mut()
            .ok_or("swatch writer is already finished")?;
        file.set_len(payload_offset).map_err(super::display)?;
        file.seek(SeekFrom::Start(payload_offset))
            .map_err(super::display)?;
        self.entries
            .retain(|_, entry| entry.offset < payload_offset);
        self.payload_offset = payload_offset;
        Ok(())
    }

    /// Copy an already-verified packed swatch using bounded I/O.
    pub(super) fn copy_existing(&mut self, id: &str) -> Result<(), String> {
        if self.entries.contains_key(id) {
            return Ok(());
        }
        let location = self
            .swatch_map
            .get(id)?
            .ok_or_else(|| format!("packed swatch disappeared during consolidation: {id}"))?;
        let source_path = self
            .swatches
            .join(format!("{}.pws", super::hex(&location.pack_id)));
        let mut source = File::open(source_path).map_err(super::display)?;
        source
            .seek(SeekFrom::Start(location.offset))
            .map_err(super::display)?;
        let output = self
            .file
            .as_mut()
            .ok_or("swatch writer is already finished")?;
        let stored_length =
            std::io::copy(&mut source.take(location.length), output).map_err(super::display)?;
        if stored_length != location.length {
            return Err(format!(
                "packed swatch ended early during consolidation: {id}"
            ));
        }
        self.entries.insert(
            id.to_owned(),
            PackEntry {
                file_id: id.to_owned(),
                kind: location.kind,
                encoding: location.encoding,
                offset: self.payload_offset,
                length: location.length,
                raw_length: location.raw_length,
            },
        );
        self.payload_offset = self
            .payload_offset
            .checked_add(stored_length)
            .ok_or("swatch pack is too large")?;
        Ok(())
    }

    pub(super) fn put_at(&mut self, kind: &str, id: &str, bytes: &[u8]) -> Result<(), String> {
        self.put_entry(kind, id, bytes)
    }

    fn has_swatch(&self, id: &str) -> Result<bool, String> {
        Ok(self.entries.contains_key(id)
            || self.swatch_map.get(id)?.is_some()
            || super::find_single_swatch_path(&self.root, id).is_some()
            || self
                .root
                .join("objects")
                .join(&id[..2])
                .join(&id[2..])
                .exists())
    }

    fn put_entry(&mut self, kind: &str, id: &str, bytes: &[u8]) -> Result<(), String> {
        if !matches!(
            kind,
            "file" | "symlink" | "pattern" | "revision" | "fragment" | FILE_FRAGMENT_LIST_KIND
        ) {
            return Err(format!("swatch packs do not store swatch kind '{kind}'"));
        }
        if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("invalid swatch ID for packed publication".into());
        }
        if self.has_swatch(id)? {
            return Ok(());
        }
        let file = self
            .file
            .as_mut()
            .ok_or("swatch writer is already finished")?;
        let started = std::time::Instant::now();
        let compressed = zstd::bulk::compress(bytes, 1).map_err(super::display)?;
        let (stored, encoding) = if compression_saves_enough(&compressed, bytes.len()) {
            (compressed.as_slice(), ENCODING_ZSTD)
        } else {
            (bytes, ENCODING_RAW)
        };
        super::swatches::record_compression(
            bytes.len(),
            compressed.len(),
            encoding == ENCODING_ZSTD,
            started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
        );
        file.write_all(stored).map_err(super::display)?;
        crashpoint("include-swatch-written");
        let entry = PackEntry {
            file_id: id.to_owned(),
            kind: kind.to_owned(),
            encoding,
            offset: self.payload_offset,
            length: stored.len() as u64,
            raw_length: bytes.len() as u64,
        };
        self.payload_offset = self
            .payload_offset
            .checked_add(stored.len() as u64)
            .ok_or("swatch pack is too large")?;
        self.entries.insert(id.to_owned(), entry);
        Ok(())
    }

    pub(super) fn finish(mut self) -> Result<(), String> {
        if self.entries.is_empty() {
            self.file.take();
            fs::remove_file(&self.temporary).map_err(super::display)?;
            return Ok(());
        }
        let entries: Vec<_> = self.entries.values().cloned().collect();
        let manifest = encode_manifest(&entries)?;
        let pack_id = super::swatch_id("swatch", &manifest);
        let manifest_offset = self.payload_offset;
        let file = self
            .file
            .as_mut()
            .ok_or("swatch writer is already finished")?;
        file.seek(SeekFrom::Start(manifest_offset))
            .map_err(super::display)?;
        file.write_all(&manifest).map_err(super::display)?;
        file.seek(SeekFrom::Start(0)).map_err(super::display)?;
        file.write_all(PACK_MAGIC).map_err(super::display)?;
        file.write_all(&pack_version_for_entries(&entries).to_le_bytes())
            .map_err(super::display)?;
        file.write_all(&manifest_offset.to_le_bytes())
            .map_err(super::display)?;
        file.write_all(&(entries.len() as u64).to_le_bytes())
            .map_err(super::display)?;
        let sync_started = std::time::Instant::now();
        let sync_result = file.sync_all();
        super::trace_durability_sync("packed-swatch-file", sync_started.elapsed());
        sync_result.map_err(super::display)?;
        self.file.take();

        let destination = self.swatches.join(format!("{pack_id}.pws"));
        if destination.exists() {
            let existing = read_manifest(&destination, Some(&pack_id))?;
            if existing != entries {
                return Err(format!("swatch identity collision: {pack_id}"));
            }
            fs::remove_file(&self.temporary).map_err(super::display)?;
        } else {
            fs::rename(&self.temporary, &destination).map_err(super::display)?;
        }
        super::sync_directory(&self.swatches)?;
        crashpoint("swatch-pack-published");
        let _swatch_store_lock = super::acquire_thread_lock(&self.root, "swatch-store")?;
        self.swatch_map.publish(&pack_id, &entries)?;
        crashpoint("swatch-map-published");
        Ok(())
    }

    pub(super) fn finish_prepared(mut self) -> Result<String, String> {
        if self.entries.is_empty() {
            self.file.take();
            fs::remove_file(&self.temporary).map_err(super::display)?;
            return Err("cannot prepare an empty swatch pack".into());
        }
        let entries: Vec<_> = self.entries.values().cloned().collect();
        let manifest = encode_manifest(&entries)?;
        let pack_id = super::swatch_id("swatch", &manifest);
        let manifest_offset = self.payload_offset;
        let file = self
            .file
            .as_mut()
            .ok_or("swatch writer is already finished")?;
        file.seek(SeekFrom::Start(manifest_offset))
            .map_err(super::display)?;
        file.write_all(&manifest).map_err(super::display)?;
        file.seek(SeekFrom::Start(0)).map_err(super::display)?;
        file.write_all(PACK_MAGIC).map_err(super::display)?;
        file.write_all(&pack_version_for_entries(&entries).to_le_bytes())
            .map_err(super::display)?;
        file.write_all(&manifest_offset.to_le_bytes())
            .map_err(super::display)?;
        file.write_all(&(entries.len() as u64).to_le_bytes())
            .map_err(super::display)?;
        file.sync_all().map_err(super::display)?;
        self.file.take();

        let destination = self.swatches.join(format!("{pack_id}.pws"));
        let prepared = self
            .swatches
            .join(format!(".swatch-prepared-{pack_id}.tmp"));
        if destination.exists() {
            let existing = read_manifest(&destination, Some(&pack_id))?;
            if existing != entries {
                return Err(format!("swatch identity collision: {pack_id}"));
            }
            verify_pack_entries(&destination, &existing)?;
            fs::remove_file(&self.temporary).map_err(super::display)?;
        } else if prepared.exists() {
            let existing = read_manifest(&prepared, Some(&pack_id))?;
            if existing != entries {
                return Err(format!("prepared swatch identity collision: {pack_id}"));
            }
            verify_pack_entries(&prepared, &existing)?;
            fs::remove_file(&self.temporary).map_err(super::display)?;
        } else {
            fs::rename(&self.temporary, &prepared).map_err(super::display)?;
        }
        self.temporary = PathBuf::new();
        super::sync_directory(&self.swatches)?;
        Ok(pack_id)
    }
}

pub(super) fn publish_prepared_pack(root: &Path, pack_id: &str) -> Result<(), String> {
    let swatches = root.join("swatches");
    let destination = swatches.join(format!("{pack_id}.pws"));
    let prepared = swatches.join(format!(".swatch-prepared-{pack_id}.tmp"));
    if !destination.exists() {
        if !prepared.exists() {
            return Err(format!("prepared swatch pack is missing: {pack_id}"));
        }
        let entries = read_manifest(&prepared, Some(pack_id))?;
        verify_pack_entries(&prepared, &entries)?;
        fs::rename(&prepared, &destination).map_err(super::display)?;
        super::sync_directory(&swatches)?;
    }
    let entries = read_manifest(&destination, Some(pack_id))?;
    verify_pack_entries(&destination, &entries)?;
    super::crashpoint("swatch-pack-published");
    let map = swatch_map_for_root(root)?;
    let _swatch_store_lock = super::acquire_thread_lock(root, "swatch-store")?;
    map.publish(pack_id, &entries)?;
    super::crashpoint("swatch-map-published");
    Ok(())
}

pub(super) fn inspect_pack(
    path: &Path,
    expected_id: &str,
) -> Result<Vec<(String, String)>, String> {
    let entries = read_manifest(path, Some(expected_id))?;
    verify_pack_entries(path, &entries)?;
    Ok(entries
        .into_iter()
        .map(|entry| (entry.file_id, entry.kind))
        .collect())
}

pub(super) fn forget_swatch_map(root: &Path) -> Result<(), String> {
    let root = fs::canonicalize(root).map_err(super::display)?;
    if let Some(cache) = SWATCH_MAP_CACHE.get() {
        cache
            .lock()
            .map_err(|_| "swatch map cache is poisoned")?
            .remove(&root);
    }
    Ok(())
}

#[cfg(debug_assertions)]
fn crashpoint(name: &str) {
    if std::env::var("PATCHWORK_CRASH_AT").ok().as_deref() == Some(name) {
        std::process::exit(86);
    }
}

#[cfg(not(debug_assertions))]
fn crashpoint(_: &str) {}

impl Drop for Writer {
    fn drop(&mut self) {
        self.file.take();
        let _ = fs::remove_file(&self.temporary);
    }
}

impl SwatchMap {
    fn open(root: &Path) -> Result<Self, String> {
        let path = root.join("swatches");
        fs::create_dir_all(&path).map_err(super::display)?;
        let native_path = path.join("swatch-map.sqlite");
        let legacy_path = path.join("index.sqlite");
        if !native_path.exists() && legacy_path.exists() {
            fs::rename(&legacy_path, &native_path).map_err(super::display)?;
            for suffix in ["-wal", "-shm"] {
                let legacy_sidecar = PathBuf::from(format!("{}{suffix}", legacy_path.display()));
                if legacy_sidecar.exists() {
                    let native_sidecar =
                        PathBuf::from(format!("{}{suffix}", native_path.display()));
                    fs::rename(legacy_sidecar, native_sidecar).map_err(super::display)?;
                }
            }
        }
        let connection = match open_swatch_map(&native_path) {
            Ok(connection) => connection,
            Err(error) if swatch_map_corrupt(&error) => {
                discard_corrupt_swatch_map(&native_path)?;
                open_swatch_map(&native_path).map_err(super::display)?
            }
            Err(error) => return Err(super::display(error)),
        };
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    fn get(&self, file_id: &str) -> Result<Option<PackLocation>, String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "swatch map connection is poisoned")?;
        let row = connection
            .query_row(
                "SELECT swatch_id, byte_offset, byte_length, kind, encoding, raw_length
                 FROM file_swatches WHERE file_id = ?1",
                [file_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, u8>(4)?,
                        row.get::<_, i64>(5)?,
                    ))
                },
            )
            .optional()
            .map_err(super::display)?;
        row.map(|(swatch_id, offset, length, kind, encoding, raw_length)| {
            let length = u64::try_from(length).map_err(super::display)?;
            let raw_length = u64::try_from(raw_length).map_err(super::display)?;
            if encoding == ENCODING_ZSTD && raw_length == 0 {
                return Err("compressed swatch map entry has no original size".into());
            }
            Ok(PackLocation {
                pack_id: super::decode_hex_32(&swatch_id)?,
                offset: u64::try_from(offset).map_err(super::display)?,
                length,
                raw_length: if encoding == ENCODING_RAW && raw_length == 0 {
                    length
                } else {
                    raw_length
                },
                encoding,
                kind,
            })
        })
        .transpose()
    }

    fn has_pack(&self, pack_id: &[u8; 32]) -> Result<bool, String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "swatch map connection is poisoned")?;
        connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM swatch_packs WHERE swatch_id = ?1)",
                [super::hex(pack_id)],
                |row| row.get::<_, bool>(0),
            )
            .map_err(super::display)
    }

    fn mapped_pack_ids(&self) -> Result<BTreeSet<String>, String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "swatch map connection is poisoned")?;
        let mut statement = connection
            .prepare("SELECT swatch_id FROM swatch_packs UNION SELECT DISTINCT swatch_id FROM file_swatches")
            .map_err(super::display)?;
        let pack_ids = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(super::display)?
            .collect::<Result<BTreeSet<_>, _>>()
            .map_err(super::display)?;
        Ok(pack_ids)
    }

    fn mapped_entry_count(&self, pack_id: &str) -> Result<usize, String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "swatch map connection is poisoned")?;
        connection
            .query_row(
                "SELECT count(*) FROM file_swatches WHERE swatch_id = ?1",
                [pack_id],
                |row| row.get::<_, i64>(0),
            )
            .map_err(super::display)
            .and_then(|count| usize::try_from(count).map_err(super::display))
    }

    fn replace_from_pack_manifests(&self, root: &Path) -> Result<(), String> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| "swatch map connection is poisoned")?;
        let transaction = connection.transaction().map_err(super::display)?;
        transaction
            .execute("DELETE FROM file_swatches", [])
            .map_err(super::display)?;
        transaction
            .execute("DELETE FROM swatch_packs", [])
            .map_err(super::display)?;
        let mut pack_paths = Vec::new();
        for item in fs::read_dir(root.join("swatches")).map_err(super::display)? {
            let item = item.map_err(super::display)?;
            if item.file_type().map_err(super::display)?.is_file()
                && item.path().extension().is_some_and(|ext| ext == "pws")
            {
                pack_paths.push(item.path());
            }
        }
        pack_paths.sort();
        for pack_path in pack_paths {
            let filename = pack_path
                .file_name()
                .ok_or("invalid swatch pack filename")?;
            let pack_id = filename
                .to_str()
                .and_then(|name| name.strip_suffix(".pws"))
                .ok_or("invalid swatch pack filename")?
                .to_owned();
            let entries = read_manifest(&pack_path, Some(&pack_id))?;
            transaction
                .execute(
                    "INSERT INTO swatch_packs (swatch_id, entry_count) VALUES (?1, ?2)",
                    params![
                        pack_id,
                        i64::try_from(entries.len()).map_err(super::display)?
                    ],
                )
                .map_err(super::display)?;
            for entry in entries {
                transaction
                    .execute(
                        "INSERT INTO file_swatches
                           (file_id, swatch_id, byte_offset, byte_length, kind, encoding, raw_length)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                         ON CONFLICT(file_id) DO UPDATE SET
                            swatch_id = excluded.swatch_id,
                            byte_offset = excluded.byte_offset,
                            byte_length = excluded.byte_length,
                            kind = excluded.kind,
                            encoding = excluded.encoding,
                            raw_length = excluded.raw_length",
                        params![
                            entry.file_id,
                            pack_id,
                            i64::try_from(entry.offset).map_err(super::display)?,
                            i64::try_from(entry.length).map_err(super::display)?,
                            entry.kind,
                            entry.encoding,
                            i64::try_from(entry.raw_length).map_err(super::display)?,
                        ],
                    )
                    .map_err(super::display)?;
            }
        }
        transaction.commit().map_err(super::display)
    }

    fn remove_pack(&self, pack_id: &str) -> Result<(), String> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| "swatch map connection is poisoned")?;
        let transaction = connection.transaction().map_err(super::display)?;
        transaction
            .execute("DELETE FROM file_swatches WHERE swatch_id = ?1", [pack_id])
            .map_err(super::display)?;
        transaction
            .execute("DELETE FROM swatch_packs WHERE swatch_id = ?1", [pack_id])
            .map_err(super::display)?;
        transaction.commit().map_err(super::display)
    }

    fn publish(&self, pack_id: &str, entries: &[PackEntry]) -> Result<(), String> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| "swatch map connection is poisoned")?;
        let transaction = connection.transaction().map_err(super::display)?;
        transaction
            .execute(
                "INSERT INTO swatch_packs (swatch_id, entry_count) VALUES (?1, ?2)
                 ON CONFLICT(swatch_id) DO UPDATE SET entry_count = excluded.entry_count",
                params![
                    pack_id,
                    i64::try_from(entries.len()).map_err(super::display)?
                ],
            )
            .map_err(super::display)?;
        for entry in entries {
            transaction
                .execute(
                    "INSERT INTO file_swatches
                       (file_id, swatch_id, byte_offset, byte_length, kind, encoding, raw_length)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(file_id) DO UPDATE SET
                        swatch_id = excluded.swatch_id,
                        byte_offset = excluded.byte_offset,
                        byte_length = excluded.byte_length,
                        kind = excluded.kind,
                        encoding = excluded.encoding,
                        raw_length = excluded.raw_length",
                    params![
                        entry.file_id,
                        pack_id,
                        i64::try_from(entry.offset).map_err(super::display)?,
                        i64::try_from(entry.length).map_err(super::display)?,
                        entry.kind,
                        entry.encoding,
                        i64::try_from(entry.raw_length).map_err(super::display)?,
                    ],
                )
                .map_err(super::display)?;
        }
        transaction.commit().map_err(super::display)
    }
}

fn open_swatch_map(path: &Path) -> rusqlite::Result<Connection> {
    let connection = Connection::open(path)?;
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    connection.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=FULL;
         CREATE TABLE IF NOT EXISTS file_swatches (
            file_id TEXT PRIMARY KEY,
            swatch_id TEXT NOT NULL,
            byte_offset INTEGER NOT NULL,
            byte_length INTEGER NOT NULL,
            kind TEXT NOT NULL,
            encoding INTEGER NOT NULL DEFAULT 0,
            raw_length INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS swatch_packs (
            swatch_id TEXT PRIMARY KEY,
            entry_count INTEGER NOT NULL
         );",
    )?;
    ensure_swatch_map_column(&connection, "encoding", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_swatch_map_column(&connection, "raw_length", "INTEGER NOT NULL DEFAULT 0")?;
    Ok(connection)
}

fn swatch_map_corrupt(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(failure, _)
            if matches!(
                failure.code,
                rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
            )
    )
}

fn discard_corrupt_swatch_map(path: &Path) -> Result<(), String> {
    for candidate in [
        path.to_path_buf(),
        PathBuf::from(format!("{}-wal", path.display())),
        PathBuf::from(format!("{}-shm", path.display())),
    ] {
        match fs::remove_file(&candidate) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(super::display(error)),
        }
    }
    if let Some(parent) = path.parent() {
        super::sync_directory(parent)?;
    }
    Ok(())
}

fn ensure_swatch_map_column(
    connection: &Connection,
    name: &str,
    declaration: &str,
) -> rusqlite::Result<()> {
    let mut statement = connection.prepare("PRAGMA table_info(file_swatches)")?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(statement);
    if !columns.iter().any(|column| column == name) {
        if let Err(error) = connection.execute_batch(&format!(
            "ALTER TABLE file_swatches ADD COLUMN {name} {declaration};"
        )) {
            let mut statement = connection.prepare("PRAGMA table_info(file_swatches)")?;
            let now_present = statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?
                .iter()
                .any(|column| column == name);
            if !now_present {
                return Err(error);
            }
        }
    }
    Ok(())
}

fn swatch_map_for_root(root: &Path) -> Result<Arc<SwatchMap>, String> {
    let root = fs::canonicalize(root).map_err(super::display)?;
    let cache = SWATCH_MAP_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache.lock().map_err(|_| "swatch map cache is poisoned")?;
    cache.retain(|path, _| path.exists());
    if let Some(swatch_map) = cache.get(&root) {
        return Ok(swatch_map.clone());
    }
    let _swatch_store_lock = super::acquire_thread_lock(&root, "swatch-store")?;
    let swatch_map = Arc::new(SwatchMap::open(&root)?);
    repair_swatch_map(&root, &swatch_map)?;
    cache.insert(root, swatch_map.clone());
    Ok(swatch_map)
}

fn repair_swatch_map(root: &Path, swatch_map: &SwatchMap) -> Result<(), String> {
    let swatches = root.join("swatches");
    for item in fs::read_dir(&swatches).map_err(super::display)? {
        let item = item.map_err(super::display)?;
        if !item.file_type().map_err(super::display)?.is_file()
            || item
                .path()
                .extension()
                .map_or(true, |extension| extension != "pws")
        {
            continue;
        }
        let name = item
            .file_name()
            .to_string_lossy()
            .trim_end_matches(".pws")
            .to_owned();
        let pack_bytes = super::decode_hex_32(&name)?;
        if swatch_map.has_pack(&pack_bytes)? {
            continue;
        }
        let entries = read_manifest(&item.path(), Some(&name))?;
        verify_pack_entries(&item.path(), &entries)?;
        swatch_map.publish(&name, &entries)?;
    }
    Ok(())
}

pub(super) fn read_swatch(root: &Path, file_id: &str) -> Result<Option<Vec<u8>>, String> {
    let swatch_map = swatch_map_for_root(root)?;
    let Some(location) = swatch_map.get(file_id)? else {
        return Ok(None);
    };
    if location.kind == FILE_FRAGMENT_LIST_KIND {
        let mut bytes = Vec::new();
        read_fragmented_file_to(root, file_id, &mut bytes)?;
        return Ok(Some(bytes));
    }
    let mut bytes =
        Vec::with_capacity(usize::try_from(location.raw_length).map_err(super::display)?);
    decode_location_to(root, file_id, &location, &mut bytes)?;
    Ok(Some(bytes))
}

fn decode_location_to(
    root: &Path,
    file_id: &str,
    location: &PackLocation,
    output: &mut impl Write,
) -> Result<(), String> {
    let path = root
        .join("swatches")
        .join(format!("{}.pws", super::hex(&location.pack_id)));
    let mut file = File::open(path).map_err(super::display)?;
    decode_entry_to(
        &mut file,
        &PackEntry {
            file_id: file_id.to_owned(),
            kind: location.kind.clone(),
            encoding: location.encoding,
            offset: location.offset,
            length: location.length,
            raw_length: location.raw_length,
        },
        output,
    )
}

fn decode_location_with_cache(
    root: &Path,
    file_id: &str,
    location: &PackLocation,
    pack_files: &mut HashMap<[u8; 32], File>,
    output: &mut impl Write,
) -> Result<(), String> {
    let input = match pack_files.entry(location.pack_id) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(entry) => {
            let path = root
                .join("swatches")
                .join(format!("{}.pws", super::hex(&location.pack_id)));
            entry.insert(File::open(path).map_err(super::display)?)
        }
    };
    decode_entry_to(
        input,
        &PackEntry {
            file_id: file_id.to_owned(),
            kind: location.kind.clone(),
            encoding: location.encoding,
            offset: location.offset,
            length: location.length,
            raw_length: location.raw_length,
        },
        output,
    )
}

fn read_fragmented_file_to(
    root: &Path,
    file_id: &str,
    output: &mut impl Write,
) -> Result<Option<u64>, String> {
    let swatch_map = swatch_map_for_root(root)?;
    let Some(location) = swatch_map.get(file_id)? else {
        return Ok(None);
    };
    read_fragmented_file_at_location(root, file_id, &location, output)
}

fn read_fragmented_file_at_location(
    root: &Path,
    file_id: &str,
    location: &PackLocation,
    output: &mut impl Write,
) -> Result<Option<u64>, String> {
    if location.kind != FILE_FRAGMENT_LIST_KIND {
        return Ok(None);
    }
    let swatch_map = swatch_map_for_root(root)?;
    let mut list_bytes =
        Vec::with_capacity(usize::try_from(location.raw_length).map_err(super::display)?);
    decode_location_to(root, file_id, location, &mut list_bytes)?;
    let (expected_length, fragments) = decode_file_fragment_list(&list_bytes)?;
    let mut hasher = super::new_swatch_hasher("file");
    let mut written = 0u64;
    let mut pack_files = HashMap::new();
    for (fragment_id, fragment_length) in fragments {
        let Some(fragment_location) = swatch_map.get(&fragment_id)? else {
            return Err(format!("file fragment is missing: {fragment_id}"));
        };
        if fragment_location.kind != "fragment" {
            return Err(format!("file fragment has wrong kind: {fragment_id}"));
        }
        let mut fragment = Vec::with_capacity(
            usize::try_from(fragment_location.raw_length).map_err(super::display)?,
        );
        decode_location_with_cache(
            root,
            &fragment_id,
            &fragment_location,
            &mut pack_files,
            &mut fragment,
        )?;
        if fragment.len() as u64 != fragment_length {
            return Err(format!("file fragment metadata mismatch: {fragment_id}"));
        }
        output.write_all(&fragment).map_err(super::display)?;
        hasher.update(&fragment);
        written = written
            .checked_add(fragment.len() as u64)
            .ok_or("reconstructed file is too large")?;
    }
    if written != expected_length || super::hex(&hasher.finalize()) != file_id {
        return Err(format!(
            "reconstructed file swatch hash mismatch: {file_id}"
        ));
    }
    Ok(Some(written))
}

pub(super) fn verify_packed_swatch(
    root: &Path,
    file_id: &str,
    expected_kind: &str,
) -> Result<bool, String> {
    let swatch_map = swatch_map_for_root(root)?;
    let Some(location) = swatch_map.get(file_id)? else {
        return Ok(false);
    };
    if location.kind == FILE_FRAGMENT_LIST_KIND && expected_kind == "file" {
        read_fragmented_file_to(root, file_id, &mut std::io::sink())?
            .ok_or_else(|| format!("fragmented file swatch is missing: {file_id}"))?;
        return Ok(true);
    }
    if location.kind != expected_kind {
        return Err(format!("swatch kind mismatch: {file_id}"));
    }
    decode_location_to(root, file_id, &location, &mut std::io::sink())?;
    Ok(true)
}

pub(super) fn ensure_pattern_swatches_present(
    root: &Path,
    swatches: &[(String, String)],
) -> Result<(), String> {
    let swatch_map = swatch_map_for_root(root)?;
    for (file_id, expected_kind) in swatches {
        if let Some(location) = swatch_map.get(file_id)? {
            if &location.kind != expected_kind
                && !(location.kind == FILE_FRAGMENT_LIST_KIND && expected_kind == "file")
            {
                return Err(format!("swatch kind mismatch: {file_id}"));
            }
            let pack = root
                .join("swatches")
                .join(format!("{}.pws", super::hex(&location.pack_id)));
            let metadata = fs::symlink_metadata(&pack).map_err(|error| {
                format!(
                    "packed swatch data is missing for {file_id}: {}",
                    super::display(error)
                )
            })?;
            if !metadata.file_type().is_file() {
                return Err(format!(
                    "packed swatch data is not a regular file for {file_id}"
                ));
            }
            continue;
        }
        let individual = super::find_single_swatch_path(root, file_id);
        let legacy = root.join("objects").join(&file_id[..2]).join(&file_id[2..]);
        let path = individual.or_else(|| legacy.exists().then_some(legacy));
        let Some(path) = path else {
            return Err(format!("file swatch not found: {file_id}"));
        };
        let metadata = fs::symlink_metadata(&path).map_err(super::display)?;
        if !metadata.file_type().is_file() {
            return Err(format!("swatch data is not a regular file: {file_id}"));
        }
    }
    Ok(())
}

pub(super) fn file_fragment_ids(root: &Path, file_id: &str) -> Result<Vec<String>, String> {
    let swatch_map = swatch_map_for_root(root)?;
    let Some(location) = swatch_map.get(file_id)? else {
        return Ok(Vec::new());
    };
    if location.kind != FILE_FRAGMENT_LIST_KIND {
        return Ok(Vec::new());
    }
    let path = root
        .join("swatches")
        .join(format!("{}.pws", super::hex(&location.pack_id)));
    let mut file = File::open(path).map_err(super::display)?;
    let entry = PackEntry {
        file_id: file_id.to_owned(),
        kind: location.kind,
        encoding: location.encoding,
        offset: location.offset,
        length: location.length,
        raw_length: location.raw_length,
    };
    let mut bytes = Vec::with_capacity(usize::try_from(entry.raw_length).map_err(super::display)?);
    decode_entry_to(&mut file, &entry, &mut bytes)?;
    Ok(decode_file_fragment_list(&bytes)?
        .1
        .into_iter()
        .map(|(id, _)| id)
        .collect())
}

/// Write a packed swatch into an unpublished Workloom; its caller syncs parent directories before publication.
#[cfg(test)]
pub(super) fn copy_to_workloom_file(
    root: &Path,
    file_id: &str,
    destination: &Path,
) -> Result<bool, String> {
    WorkloomSwatchReader::new(root)?.copy_to_workloom_file(file_id, destination, true)
}

pub(super) fn verify_packs(root: &Path) -> Result<usize, String> {
    let swatches = root.join("swatches");
    if !swatches.is_dir() {
        return Ok(0);
    }
    let swatch_map = swatch_map_for_root(root)?;
    let mut checked = 0;
    let mut map_needs_rebuild = false;
    let mut verified_pack_ids = BTreeSet::new();
    for item in fs::read_dir(&swatches).map_err(super::display)? {
        let item = item.map_err(super::display)?;
        if !item.file_type().map_err(super::display)?.is_file()
            || item
                .path()
                .extension()
                .map_or(true, |extension| extension != "pws")
        {
            continue;
        }
        let name = item
            .file_name()
            .to_string_lossy()
            .trim_end_matches(".pws")
            .to_owned();
        verified_pack_ids.insert(name.clone());
        let entries = read_manifest(&item.path(), Some(&name))?;
        verify_pack_entries(&item.path(), &entries)?;
        let pack_id = super::decode_hex_32(&name)?;
        if !swatch_map.has_pack(&pack_id)? {
            map_needs_rebuild = true;
        }
        if swatch_map.mapped_entry_count(&name)? != entries.len() {
            map_needs_rebuild = true;
        }
        for entry in &entries {
            match swatch_map.get(&entry.file_id)? {
                Some(mapped)
                    if mapped.pack_id == pack_id
                        && mapped.offset == entry.offset
                        && mapped.length == entry.length
                        && mapped.raw_length == entry.raw_length
                        && mapped.encoding == entry.encoding
                        && mapped.kind == entry.kind => {}
                _ => map_needs_rebuild = true,
            }
        }
        checked += entries.len();
    }
    if swatch_map.mapped_pack_ids()? != verified_pack_ids {
        map_needs_rebuild = true;
    }
    if map_needs_rebuild {
        swatch_map.replace_from_pack_manifests(root)?;
    }
    for item in fs::read_dir(&swatches).map_err(super::display)? {
        let item = item.map_err(super::display)?;
        if !item.file_type().map_err(super::display)?.is_file()
            || item
                .path()
                .extension()
                .map_or(true, |extension| extension != "pws")
        {
            continue;
        }
        let name = item
            .file_name()
            .to_string_lossy()
            .trim_end_matches(".pws")
            .to_owned();
        for entry in read_manifest(&item.path(), Some(&name))? {
            if entry.kind == FILE_FRAGMENT_LIST_KIND {
                let location = PackLocation {
                    pack_id: super::decode_hex_32(&name)?,
                    offset: entry.offset,
                    length: entry.length,
                    raw_length: entry.raw_length,
                    encoding: entry.encoding,
                    kind: entry.kind,
                };
                read_fragmented_file_at_location(
                    root,
                    &entry.file_id,
                    &location,
                    &mut std::io::sink(),
                )?
                .ok_or_else(|| format!("fragmented file swatch is missing: {}", entry.file_id))?;
            }
        }
    }
    Ok(checked)
}

pub(super) fn pack_inventory(root: &Path) -> Result<Vec<PackSummary>, String> {
    let swatches = root.join("swatches");
    let mut packs = Vec::new();
    for item in fs::read_dir(&swatches).map_err(super::display)? {
        let item = item.map_err(super::display)?;
        if !item.file_type().map_err(super::display)?.is_file()
            || item
                .path()
                .extension()
                .map_or(true, |extension| extension != "pws")
        {
            continue;
        }
        let id = item
            .file_name()
            .to_str()
            .and_then(|name| name.strip_suffix(".pws"))
            .ok_or("invalid swatch pack filename")?
            .to_owned();
        super::decode_hex_32(&id)?;
        let entries = read_manifest(&item.path(), Some(&id))?
            .into_iter()
            .map(|entry| entry.file_id)
            .collect();
        packs.push(PackSummary {
            id,
            byte_length: item.metadata().map_err(super::display)?.len(),
            entries,
        });
    }
    packs.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(packs)
}

pub(super) fn consolidated_pack_size(root: &Path, ids: &[String]) -> Result<(String, u64), String> {
    let swatch_map = swatch_map_for_root(root)?;
    let mut entries = Vec::with_capacity(ids.len());
    let mut offset = HEADER_SIZE;
    for id in ids {
        let location = swatch_map
            .get(id)?
            .ok_or_else(|| format!("cannot consolidate missing packed swatch: {id}"))?;
        entries.push(PackEntry {
            file_id: id.clone(),
            kind: location.kind,
            encoding: location.encoding,
            offset,
            length: location.length,
            raw_length: location.raw_length,
        });
        offset = offset
            .checked_add(location.length)
            .ok_or("swatch pack is too large")?;
    }
    let manifest = encode_manifest(&entries)?;
    let pack_id = super::swatch_id("swatch", &manifest);
    let length = offset
        .checked_add(manifest.len() as u64)
        .ok_or("swatch pack is too large")?;
    Ok((pack_id, length))
}

pub(super) fn remove_pack_from_map(root: &Path, pack_id: &str) -> Result<(), String> {
    let swatch_map = swatch_map_for_root(root)?;
    swatch_map.remove_pack(pack_id)
}

pub(super) fn packed_swatch_kind(root: &Path, file_id: &str) -> Result<Option<String>, String> {
    let swatch_map = swatch_map_for_root(root)?;
    Ok(swatch_map.get(file_id)?.map(|location| location.kind))
}

fn read_manifest(path: &Path, expected_id: Option<&str>) -> Result<Vec<PackEntry>, String> {
    let mut file = File::open(path).map_err(super::display)?;
    let length = file.metadata().map_err(super::display)?.len();
    let mut header = [0u8; HEADER_SIZE as usize];
    file.read_exact(&mut header).map_err(super::display)?;
    if &header[..8] != PACK_MAGIC {
        return Err(format!("invalid swatch pack header: {}", path.display()));
    }
    let version = u32::from_le_bytes(header[8..12].try_into().map_err(super::display)?);
    let entry_size = match version {
        LEGACY_PACK_VERSION => LEGACY_MANIFEST_ENTRY_SIZE,
        PREVIOUS_PACK_VERSION | EARLIER_PACK_VERSION | PACK_VERSION => MANIFEST_ENTRY_SIZE,
        _ => {
            return Err(format!("unsupported swatch pack version {version}"));
        }
    };
    let offset = u64::from_le_bytes(header[12..20].try_into().map_err(super::display)?);
    let count = u64::from_le_bytes(header[20..28].try_into().map_err(super::display)?);
    let manifest_len = 8u64
        .checked_add(
            count
                .checked_mul(entry_size as u64)
                .ok_or("swatch manifest is too large")?,
        )
        .ok_or("swatch manifest is too large")?;
    if offset < HEADER_SIZE || offset.checked_add(manifest_len) != Some(length) {
        return Err(format!(
            "invalid swatch manifest bounds: {}",
            path.display()
        ));
    }
    let count_usize = usize::try_from(count).map_err(super::display)?;
    let mut manifest = vec![0; usize::try_from(manifest_len).map_err(super::display)?];
    file.seek(SeekFrom::Start(offset)).map_err(super::display)?;
    file.read_exact(&mut manifest).map_err(super::display)?;
    if u64::from_le_bytes(manifest[..8].try_into().map_err(super::display)?) != count {
        return Err(format!(
            "swatch manifest count mismatch: {}",
            path.display()
        ));
    }
    if let Some(expected) = expected_id {
        if super::swatch_id("swatch", &manifest) != expected {
            return Err(format!("swatch manifest identity mismatch: {expected}"));
        }
    }
    let mut entries = Vec::with_capacity(count_usize);
    let mut cursor = 8;
    for _ in 0..count_usize {
        let id = super::hex(&manifest[cursor..cursor + 32]);
        cursor += 32;
        let kind = match (version, manifest[cursor]) {
            (_, 1) => "file",
            (_, 2) => "symlink",
            (version, 3) if version >= EARLIER_PACK_VERSION => "pattern",
            (version, 4) if version >= EARLIER_PACK_VERSION => "revision",
            (version, 5) if version >= PACK_VERSION => "fragment",
            (version, 6) if version >= PACK_VERSION => FILE_FRAGMENT_LIST_KIND,
            (_, other) => return Err(format!("unknown swatch kind {other}")),
        }
        .to_owned();
        cursor += 1;
        let encoding = if version == LEGACY_PACK_VERSION {
            ENCODING_RAW
        } else {
            let encoding = manifest[cursor];
            cursor += 1;
            if !matches!(encoding, ENCODING_RAW | ENCODING_ZSTD) {
                return Err(format!("unknown swatch encoding {encoding}"));
            }
            encoding
        };
        let data_offset = u64::from_le_bytes(
            manifest[cursor..cursor + 8]
                .try_into()
                .map_err(super::display)?,
        );
        cursor += 8;
        let data_len = u64::from_le_bytes(
            manifest[cursor..cursor + 8]
                .try_into()
                .map_err(super::display)?,
        );
        cursor += 8;
        let raw_length = if version == LEGACY_PACK_VERSION {
            data_len
        } else {
            let raw_length = u64::from_le_bytes(
                manifest[cursor..cursor + 8]
                    .try_into()
                    .map_err(super::display)?,
            );
            cursor += 8;
            raw_length
        };
        if data_offset < HEADER_SIZE
            || data_offset
                .checked_add(data_len)
                .map_or(true, |end| end > offset)
            || (encoding == ENCODING_RAW && data_len != raw_length)
            || (encoding == ENCODING_ZSTD && raw_length == 0)
        {
            return Err(format!("swatch entry has invalid data bounds: {id}"));
        }
        entries.push(PackEntry {
            file_id: id,
            kind,
            encoding,
            offset: data_offset,
            length: data_len,
            raw_length,
        });
    }
    Ok(entries)
}

fn encode_manifest(entries: &[PackEntry]) -> Result<Vec<u8>, String> {
    let mut manifest = Vec::with_capacity(8 + entries.len() * MANIFEST_ENTRY_SIZE);
    manifest.extend_from_slice(&(entries.len() as u64).to_le_bytes());
    for entry in entries {
        manifest.extend_from_slice(&super::decode_hex_32(&entry.file_id)?);
        manifest.push(match entry.kind.as_str() {
            "file" => 1,
            "symlink" => 2,
            "pattern" => 3,
            "revision" => 4,
            "fragment" => 5,
            FILE_FRAGMENT_LIST_KIND => 6,
            other => return Err(format!("unsupported swatch kind '{other}'")),
        });
        manifest.push(entry.encoding);
        manifest.extend_from_slice(&entry.offset.to_le_bytes());
        manifest.extend_from_slice(&entry.length.to_le_bytes());
        manifest.extend_from_slice(&entry.raw_length.to_le_bytes());
    }
    Ok(manifest)
}

fn pack_version_for_entries(entries: &[PackEntry]) -> u32 {
    if entries
        .iter()
        .any(|entry| matches!(entry.kind.as_str(), "fragment" | FILE_FRAGMENT_LIST_KIND))
    {
        PACK_VERSION
    } else {
        EARLIER_PACK_VERSION
    }
}

fn verify_pack_entries(path: &Path, entries: &[PackEntry]) -> Result<(), String> {
    let mut file = File::open(path).map_err(super::display)?;
    for entry in entries {
        decode_entry_to(&mut file, entry, &mut std::io::sink())?;
    }
    Ok(())
}

fn decode_file_fragment_list(bytes: &[u8]) -> Result<(u64, Vec<(String, u64)>), String> {
    if bytes.len() < 16 || &bytes[..4] != FILE_FRAGMENT_MAGIC {
        return Err("invalid Patchwork file-fragment list".into());
    }
    let total_length = u64::from_le_bytes(bytes[4..12].try_into().map_err(super::display)?);
    let count = u32::from_le_bytes(bytes[12..16].try_into().map_err(super::display)?) as usize;
    let expected_length = 16usize
        .checked_add(
            count
                .checked_mul(40)
                .ok_or("file-fragment list is too large")?,
        )
        .ok_or("file-fragment list is too large")?;
    if count == 0 || expected_length != bytes.len() {
        return Err("invalid Patchwork file-fragment list length".into());
    }
    let mut fragments = Vec::with_capacity(count);
    let mut sum = 0u64;
    let mut cursor = 16;
    for _ in 0..count {
        let id = super::hex(&bytes[cursor..cursor + 32]);
        cursor += 32;
        let length = u64::from_le_bytes(
            bytes[cursor..cursor + 8]
                .try_into()
                .map_err(super::display)?,
        );
        cursor += 8;
        if length == 0 {
            return Err("empty Patchwork file fragment".into());
        }
        sum = sum
            .checked_add(length)
            .ok_or("file-fragment length overflow")?;
        fragments.push((id, length));
    }
    if sum != total_length {
        return Err("Patchwork file-fragment lengths do not match total".into());
    }
    Ok((total_length, fragments))
}

const fn make_fragment_gear_table() -> [u64; 256] {
    let mut table = [0u64; 256];
    let mut index = 0;
    while index < table.len() {
        let mut value = (index as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        table[index] = value ^ (value >> 31);
        index += 1;
    }
    table
}

const FRAGMENT_GEAR: [u64; 256] = make_fragment_gear_table();

fn content_defined_fragments(bytes: &[u8]) -> Vec<&[u8]> {
    let mut fragments = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        let mut end = start;
        let mut hash = 0u64;
        while end < bytes.len() {
            let incoming = bytes[end];
            hash = hash
                .wrapping_shl(1)
                .wrapping_add(FRAGMENT_GEAR[incoming as usize]);
            end += 1;
            let length = end - start;
            if length >= FRAGMENT_MIN_BYTES
                && ((hash & (FRAGMENT_TARGET_BYTES as u64 - 1)) == 0
                    || length >= FRAGMENT_MAX_BYTES)
            {
                break;
            }
        }
        fragments.push(&bytes[start..end]);
        start = end;
    }
    fragments
}

fn compression_saves_enough(compressed: &[u8], original_length: usize) -> bool {
    if std::env::var("PATCHWORK_BENCHMARK_FULL_SWATCH_COMPRESSION").is_ok_and(|value| value == "on")
    {
        return compressed.len() < original_length;
    }
    compressed.len().saturating_add(1024) < original_length
        && compressed.len().saturating_mul(8) <= original_length.saturating_mul(7)
}

fn file_sample_compresses_well(bytes: &[u8]) -> Result<bool, String> {
    const SAMPLE_BYTES: usize = 32 * 1024;
    const SAMPLE_BLOCK: usize = 1024;
    if bytes.len() <= SAMPLE_BYTES {
        let compressed = zstd::bulk::compress(bytes, 1).map_err(super::display)?;
        return Ok(compression_saves_enough(&compressed, bytes.len()));
    }
    let sample_count = SAMPLE_BYTES / SAMPLE_BLOCK;
    let mut sample = Vec::with_capacity(SAMPLE_BYTES);
    for index in 0..sample_count {
        let start = index * (bytes.len() - SAMPLE_BLOCK) / (sample_count - 1);
        sample.extend_from_slice(&bytes[start..start + SAMPLE_BLOCK]);
    }
    let compressed = zstd::bulk::compress(&sample, 1).map_err(super::display)?;
    Ok(compression_saves_enough(&compressed, sample.len()))
}

pub(super) fn file_reader_sample_compresses_well(
    reader: &mut (impl Read + Seek),
    file_length: u64,
) -> Result<bool, String> {
    const SAMPLE_BYTES: usize = 32 * 1024;
    const SAMPLE_BLOCK: usize = 1024;
    let length = usize::try_from(file_length).map_err(super::display)?;
    if length <= SAMPLE_BYTES {
        reader.seek(SeekFrom::Start(0)).map_err(super::display)?;
        let mut bytes = Vec::with_capacity(length);
        reader.read_to_end(&mut bytes).map_err(super::display)?;
        if bytes.len() != length {
            return Err("file size changed while sampling swatch compression".into());
        }
        reader.seek(SeekFrom::Start(0)).map_err(super::display)?;
        return file_sample_compresses_well(&bytes);
    }

    let sample_count = SAMPLE_BYTES / SAMPLE_BLOCK;
    let mut sample = Vec::with_capacity(SAMPLE_BYTES);
    for index in 0..sample_count {
        let start = index * (length - SAMPLE_BLOCK) / (sample_count - 1);
        reader
            .seek(SeekFrom::Start(start as u64))
            .map_err(super::display)?;
        let mut block = [0u8; SAMPLE_BLOCK];
        reader.read_exact(&mut block).map_err(super::display)?;
        sample.extend_from_slice(&block);
    }
    reader.seek(SeekFrom::Start(0)).map_err(super::display)?;
    let compressed = zstd::bulk::compress(&sample, 1).map_err(super::display)?;
    Ok(compression_saves_enough(&compressed, sample.len()))
}

fn decode_entry_to(
    file: &mut File,
    entry: &PackEntry,
    output: &mut impl Write,
) -> Result<(), String> {
    file.seek(SeekFrom::Start(entry.offset))
        .map_err(super::display)?;
    let limited = (&mut *file).take(entry.length);
    let started = std::time::Instant::now();
    let mut reader: Box<dyn Read> = match entry.encoding {
        ENCODING_RAW => Box::new(limited),
        ENCODING_ZSTD => {
            Box::new(zstd::stream::read::Decoder::new(limited).map_err(super::display)?)
        }
        other => return Err(format!("unsupported swatch encoding {other}")),
    };
    if entry.kind == "revision" {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).map_err(super::display)?;
        if entry.encoding == ENCODING_ZSTD {
            super::swatches::record_decompression(
                entry.raw_length as usize,
                entry.length as usize,
                started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
            );
        }
        if bytes.len() as u64 != entry.raw_length {
            return Err(format!("packed swatch size mismatch: {}", entry.file_id));
        }
        let mut revision: super::Revision =
            serde_json::from_slice(&bytes).map_err(super::display)?;
        if revision.id != entry.file_id {
            return Err(format!(
                "packed revision identity mismatch: {}",
                entry.file_id
            ));
        }
        revision.id.clear();
        let canonical = super::revision_identity_bytes(&revision)?;
        if super::swatch_id("revision", &canonical) != entry.file_id {
            return Err(format!("packed swatch hash mismatch: {}", entry.file_id));
        }
        output.write_all(&bytes).map_err(super::display)?;
        return Ok(());
    }

    if entry.kind == FILE_FRAGMENT_LIST_KIND {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).map_err(super::display)?;
        if entry.encoding == ENCODING_ZSTD {
            super::swatches::record_decompression(
                entry.raw_length as usize,
                entry.length as usize,
                started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
            );
        }
        if bytes.len() as u64 != entry.raw_length {
            return Err(format!("packed swatch size mismatch: {}", entry.file_id));
        }
        decode_file_fragment_list(&bytes)?;
        output.write_all(&bytes).map_err(super::display)?;
        return Ok(());
    }

    let mut hasher = super::new_swatch_hasher(&entry.kind);
    let mut decoded_length = 0u64;
    let mut buffer = [0u8; 128 * 1024];
    loop {
        let count = reader.read(&mut buffer).map_err(super::display)?;
        if count == 0 {
            break;
        }
        decoded_length = decoded_length
            .checked_add(count as u64)
            .ok_or("decoded swatch is too large")?;
        if decoded_length > entry.raw_length {
            return Err(format!(
                "packed swatch exceeds its declared size: {}",
                entry.file_id
            ));
        }
        output.write_all(&buffer[..count]).map_err(super::display)?;
        hasher.update(&buffer[..count]);
    }
    if decoded_length != entry.raw_length {
        return Err(format!("packed swatch size mismatch: {}", entry.file_id));
    }
    if super::hex(&hasher.finalize()) != entry.file_id {
        return Err(format!("packed swatch hash mismatch: {}", entry.file_id));
    }
    if entry.encoding == ENCODING_ZSTD {
        super::swatches::record_decompression(
            entry.raw_length as usize,
            entry.length as usize,
            started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository(root: &Path) -> PathBuf {
        let repository = root.join(".patchwork");
        fs::create_dir_all(repository.join("locks")).unwrap();
        fs::create_dir_all(repository.join("swatches")).unwrap();
        repository
    }

    #[test]
    fn swatch_map_uses_patchwork_native_table_and_column_names() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository(directory.path());
        let map_path = repository.join("swatches/swatch-map.sqlite");
        let connection = open_swatch_map(&map_path).unwrap();
        let mut table_query = connection
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap();
        let tables = table_query
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(tables, ["file_swatches", "swatch_packs"]);

        for (table, expected) in [
            (
                "file_swatches",
                vec![
                    "file_id",
                    "swatch_id",
                    "byte_offset",
                    "byte_length",
                    "kind",
                    "encoding",
                    "raw_length",
                ],
            ),
            ("swatch_packs", vec!["swatch_id", "entry_count"]),
        ] {
            let mut column_query = connection
                .prepare(&format!("PRAGMA table_info({table})"))
                .unwrap();
            let columns = column_query
                .query_map([], |row| row.get::<_, String>(1))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(columns, expected);
        }
    }

    fn clear_cached_map(repository: &Path) {
        let root = fs::canonicalize(repository).unwrap();
        if let Some(cache) = SWATCH_MAP_CACHE.get() {
            cache.lock().unwrap().remove(&root);
        }
    }

    #[test]
    fn damaged_derived_swatch_map_rebuilds_from_verified_packs() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository(directory.path());
        let content = vec![b'm'; 192 * 1024];
        let file_id = super::super::swatch_id("file", &content);
        let mut writer = Writer::new(&repository).unwrap();
        assert_eq!(writer.put("file", &content).unwrap(), file_id);
        writer.finish().unwrap();
        clear_cached_map(&repository);

        let map_path = repository.join("swatches/swatch-map.sqlite");
        fs::write(&map_path, b"truncated derived swatch map").unwrap();
        assert_eq!(read_swatch(&repository, &file_id).unwrap(), Some(content));
        assert!(map_path.metadata().unwrap().len() > 0);
        assert_eq!(verify_packs(&repository).unwrap(), 1);
    }

    #[test]
    fn inconsistent_derived_swatch_map_rows_rebuild_from_verified_packs() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository(directory.path());
        let content = vec![b'r'; 192 * 1024];
        let file_id = super::super::swatch_id("file", &content);
        let mut writer = Writer::new(&repository).unwrap();
        writer.put("file", &content).unwrap();
        writer.finish().unwrap();

        let map = swatch_map_for_root(&repository).unwrap();
        map.connection
            .lock()
            .unwrap()
            .execute(
                "UPDATE file_swatches SET byte_offset = 0 WHERE file_id = ?1",
                [&file_id],
            )
            .unwrap();

        assert_eq!(verify_packs(&repository).unwrap(), 1);
        assert_eq!(read_swatch(&repository, &file_id).unwrap(), Some(content));
    }

    #[test]
    fn packed_revision_identity_uses_canonical_revision_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository(directory.path());
        let mut revision = super::super::Revision {
            format: super::super::FORMAT,
            id: String::new(),
            piece_id: "change-id".into(),
            parents: Vec::new(),
            pattern_id: "a".repeat(64),
            path_count: 0,
            message: "packed revision".into(),
            timestamp: 1,
            credit: None,
        };
        revision.id = super::super::swatch_id(
            "revision",
            &super::super::revision_identity_bytes(&revision).unwrap(),
        );
        let revision_id = revision.id.clone();
        let bytes = serde_json::to_vec(&revision).unwrap();
        let mut writer = Writer::new(&repository).unwrap();
        writer.put_at("revision", &revision_id, &bytes).unwrap();
        writer.finish().unwrap();

        assert_eq!(read_swatch(&repository, &revision_id).unwrap(), Some(bytes));
        assert_eq!(verify_packs(&repository).unwrap(), 1);
    }

    #[test]
    fn compressed_and_raw_pack_entries_round_trip_with_stable_file_ids() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository(directory.path());
        let compressible = b"fn stable_patchwork_swatch() { println!(\"loom\"); }\n".repeat(16_384);
        let mut state = 0x9e37_79b9_u32;
        let mut high_entropy = vec![0u8; 256 * 1024];
        for byte in &mut high_entropy {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *byte = (state >> 24) as u8;
        }
        let compressible_id = super::super::swatch_id("file", &compressible);
        let high_entropy_id = super::super::swatch_id("file", &high_entropy);

        let mut writer = Writer::new(&repository).unwrap();
        assert_eq!(writer.put("file", &compressible).unwrap(), compressible_id);
        assert_eq!(writer.put("file", &high_entropy).unwrap(), high_entropy_id);
        writer.finish().unwrap();

        let swatch_map = swatch_map_for_root(&repository).unwrap();
        assert_eq!(
            swatch_map.get(&compressible_id).unwrap().unwrap().encoding,
            ENCODING_ZSTD
        );
        assert_eq!(
            swatch_map.get(&high_entropy_id).unwrap().unwrap().encoding,
            ENCODING_RAW
        );
        assert_eq!(
            read_swatch(&repository, &compressible_id).unwrap(),
            Some(compressible.clone())
        );
        assert_eq!(
            read_swatch(&repository, &high_entropy_id).unwrap(),
            Some(high_entropy.clone())
        );

        let loom_file = directory.path().join("materialized.bin");
        assert!(copy_to_workloom_file(&repository, &compressible_id, &loom_file).unwrap());
        super::super::sync_directory(loom_file.parent().unwrap()).unwrap();
        assert_eq!(fs::read(loom_file).unwrap(), compressible);

        let workloom_pattern = BTreeMap::from([(
            "work/file.txt".to_owned(),
            super::super::Entry {
                file_id: compressible_id,
                kind: "file".to_owned(),
                executable: false,
            },
        )]);
        super::super::materialize_workloom_pattern(&repository, &workloom_pattern, None).unwrap();
        assert_eq!(
            fs::read(directory.path().join("work/file.txt")).unwrap(),
            compressible
        );
        assert_eq!(verify_packs(&repository).unwrap(), 2);
    }

    #[test]
    fn fragmented_files_reconstruct_verify_and_reuse_sparse_edit_fragments() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository(directory.path());
        let mut state = 0x1234_5678u32;
        let mut original = (0..1024 * 1024)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect::<Vec<_>>();
        let original_id;
        {
            let mut writer = Writer::new(&repository).unwrap();
            original_id = super::super::swatch_id("file", &original);
            writer.put_fragmented_file(&original_id, &original).unwrap();
            writer.finish().unwrap();
        }
        let original_fragments = file_fragment_ids(&repository, &original_id).unwrap();
        assert!(original_fragments.len() > 4);
        assert_eq!(
            read_swatch(&repository, &original_id).unwrap(),
            Some(original.clone())
        );

        original[512 * 1024 + 19] ^= 0x40;
        let edited_id = super::super::swatch_id("file", &original);
        {
            let mut writer = Writer::new(&repository).unwrap();
            writer.put_fragmented_file(&edited_id, &original).unwrap();
            writer.finish().unwrap();
        }
        let edited_fragments = file_fragment_ids(&repository, &edited_id).unwrap();
        let shared = original_fragments
            .iter()
            .filter(|id| edited_fragments.contains(id))
            .count();
        assert!(shared >= 2, "expected unchanged regions to reuse fragments");
        assert_eq!(
            read_swatch(&repository, &edited_id).unwrap(),
            Some(original.clone())
        );
        assert!(verify_packs(&repository).unwrap() >= original_fragments.len());

        let mut inserted = original.clone();
        inserted.splice(123_456..123_456, [0xa5, 0x5a]);
        let inserted_id = super::super::swatch_id("file", &inserted);
        {
            let mut writer = Writer::new(&repository).unwrap();
            writer.put_fragmented_file(&inserted_id, &inserted).unwrap();
            writer.finish().unwrap();
        }
        let inserted_fragments = file_fragment_ids(&repository, &inserted_id).unwrap();
        let resynchronized = original_fragments
            .iter()
            .filter(|id| inserted_fragments.contains(id))
            .count();
        assert!(
            resynchronized >= 2,
            "expected boundaries to resynchronize after inserted bytes"
        );
        assert_eq!(
            read_swatch(&repository, &inserted_id).unwrap(),
            Some(inserted)
        );

        let destination = directory.path().join("materialized.bin");
        assert!(WorkloomSwatchReader::new(&repository)
            .unwrap()
            .copy_to_workloom_file(&edited_id, &destination, true)
            .unwrap());
        assert_eq!(fs::read(destination).unwrap(), original);
    }

    #[test]
    fn small_file_fragments_reuse_unchanged_regions_after_sparse_edits() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository(directory.path());
        let mut state = 0x1234_5678u32;
        let mut original = (0..4 * 1024)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect::<Vec<_>>();
        let original_id = super::super::swatch_id("file", &original);
        {
            let mut writer = Writer::new(&repository).unwrap();
            writer
                .put_small_fragmented_reader(
                    &mut std::io::Cursor::new(&original),
                    original.len() as u64,
                )
                .unwrap();
            writer.finish().unwrap();
        }
        let original_fragments = file_fragment_ids(&repository, &original_id).unwrap();
        assert!(original_fragments.len() >= 2);

        original[1733] ^= 0x40;
        let edited_id = super::super::swatch_id("file", &original);
        {
            let mut writer = Writer::new(&repository).unwrap();
            writer
                .put_small_fragmented_reader(
                    &mut std::io::Cursor::new(&original),
                    original.len() as u64,
                )
                .unwrap();
            writer.finish().unwrap();
        }
        let edited_fragments = file_fragment_ids(&repository, &edited_id).unwrap();
        let shared = original_fragments
            .iter()
            .filter(|id| edited_fragments.contains(id))
            .count();
        assert!(
            shared >= 1,
            "expected unchanged small-file regions to be reused"
        );
        assert_eq!(
            read_swatch(&repository, &edited_id).unwrap(),
            Some(original)
        );
        assert!(verify_packs(&repository).unwrap() >= edited_fragments.len());
    }

    #[test]
    fn pack_verification_accepts_another_representation_of_a_fragmented_file() {
        let directory = tempfile::tempdir().unwrap();
        let target_repository = repository(directory.path().join("repository").as_path());
        let source = (0..16 * 1024)
            .map(|index| (index * 17) as u8)
            .collect::<Vec<_>>();
        let file_id = super::super::swatch_id("file", &source);
        {
            let mut writer = Writer::new(&target_repository).unwrap();
            writer
                .put_small_fragmented_reader(
                    &mut std::io::Cursor::new(&source),
                    source.len() as u64,
                )
                .unwrap();
            writer.finish().unwrap();
        }

        let incoming_directory = tempfile::tempdir().unwrap();
        let incoming_repository = repository(incoming_directory.path());
        let mut incoming = Writer::new_prepared(&incoming_repository).unwrap();
        incoming.put_at("file", &file_id, &source).unwrap();
        let incoming_pack_id = incoming.finish_prepared().unwrap();
        let prepared = incoming_repository
            .join("swatches")
            .join(format!(".swatch-prepared-{incoming_pack_id}.tmp"));
        let destination = target_repository
            .join("swatches")
            .join(format!(".swatch-prepared-{incoming_pack_id}.tmp"));
        fs::copy(prepared, destination).unwrap();
        publish_prepared_pack(&target_repository, &incoming_pack_id).unwrap();

        assert!(verify_packs(&target_repository).is_ok());
        assert_eq!(
            read_swatch(&target_repository, &file_id).unwrap(),
            Some(source)
        );
        super::super::verify_swatch(&target_repository, &file_id, "file").unwrap();
    }

    #[test]
    fn fragmented_file_reconstruction_rejects_corrupted_fragment_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository(directory.path());
        let mut state = 0x8765_4321u32;
        let content = (0..1024 * 1024)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect::<Vec<_>>();
        let file_id = super::super::swatch_id("file", &content);
        let mut writer = Writer::new(&repository).unwrap();
        writer.put_fragmented_file(&file_id, &content).unwrap();
        writer.finish().unwrap();
        let fragment_id = file_fragment_ids(&repository, &file_id).unwrap()[0].clone();
        let map = swatch_map_for_root(&repository).unwrap();
        let location = map.get(&fragment_id).unwrap().unwrap();
        assert_eq!(location.encoding, ENCODING_RAW);
        let path = repository
            .join("swatches")
            .join(format!("{}.pws", super::super::hex(&location.pack_id)));
        let mut pack = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap();
        pack.seek(SeekFrom::Start(location.offset)).unwrap();
        let mut changed = [0u8; 1];
        pack.read_exact(&mut changed).unwrap();
        changed[0] ^= 0x01;
        pack.seek(SeekFrom::Start(location.offset)).unwrap();
        pack.write_all(&changed).unwrap();

        assert!(read_swatch(&repository, &file_id).is_err());
        assert!(verify_packs(&repository).is_err());
    }

    #[test]
    fn sampled_compression_keeps_repetitive_files_whole_and_random_files_eligible() {
        let repetitive = vec![b'r'; 1024 * 1024];
        assert!(file_sample_compresses_well(&repetitive).unwrap());
        let mut state = 0x8765_4321u32;
        let random = (0..1024 * 1024)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect::<Vec<_>>();
        assert!(!file_sample_compresses_well(&random).unwrap());
    }

    #[test]
    fn streaming_fragment_writer_matches_slice_writer_and_reconstructs_content() {
        let mut state = 0x91ab_cdefu32;
        let content = (0..1024 * 1024)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect::<Vec<_>>();
        let expected_id = super::super::swatch_id("file", &content);

        let slice_directory = tempfile::tempdir().unwrap();
        let slice_repository = repository(slice_directory.path());
        let mut slice_writer = Writer::new(&slice_repository).unwrap();
        slice_writer
            .put_fragmented_file(&expected_id, &content)
            .unwrap();
        slice_writer.finish().unwrap();

        let stream_directory = tempfile::tempdir().unwrap();
        let stream_repository = repository(stream_directory.path());
        let mut stream_writer = Writer::new(&stream_repository).unwrap();
        let mut source = std::io::Cursor::new(&content);
        let streamed_id = stream_writer
            .put_fragmented_reader(&mut source, content.len() as u64)
            .unwrap();
        stream_writer.finish().unwrap();

        assert_eq!(streamed_id, expected_id);
        assert_eq!(
            read_swatch(&stream_repository, &streamed_id).unwrap(),
            Some(content)
        );
        assert_eq!(
            file_fragment_ids(&stream_repository, &streamed_id).unwrap(),
            file_fragment_ids(&slice_repository, &expected_id).unwrap(),
            "streaming and slice swatch writers must retain identical boundaries"
        );
        let slice_map = swatch_map_for_root(&slice_repository).unwrap();
        let stream_map = swatch_map_for_root(&stream_repository).unwrap();
        let slice_kind = slice_map.get(&expected_id).unwrap().unwrap().kind;
        let stream_kind = stream_map.get(&streamed_id).unwrap().unwrap().kind;
        assert_eq!(slice_kind, FILE_FRAGMENT_LIST_KIND);
        assert_eq!(stream_kind, slice_kind);
    }

    #[test]
    fn streaming_fragment_writer_does_not_add_chunks_for_an_existing_whole_file() {
        let mut state = 0x7362_5140u32;
        let content = (0..1024 * 1024)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect::<Vec<_>>();
        let file_id = super::super::swatch_id("file", &content);
        let directory = tempfile::tempdir().unwrap();
        let repository = repository(directory.path());
        let mut initial_writer = Writer::new(&repository).unwrap();
        initial_writer.put_at("file", &file_id, &content).unwrap();
        initial_writer.finish().unwrap();

        let mut streaming_writer = Writer::new(&repository).unwrap();
        let mut source = std::io::Cursor::new(&content);
        assert_eq!(
            streaming_writer
                .put_fragmented_reader(&mut source, content.len() as u64)
                .unwrap(),
            file_id
        );
        streaming_writer.finish().unwrap();

        assert_eq!(verify_packs(&repository).unwrap(), 1);
        let map = swatch_map_for_root(&repository).unwrap();
        assert_eq!(map.get(&file_id).unwrap().unwrap().kind, "file");
    }

    #[test]
    fn legacy_uncompressed_packs_and_swatch_maps_remain_readable() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository(directory.path());
        let content = vec![b'l'; 128 * 1024];
        let file_id = super::super::swatch_id("file", &content);
        let mut manifest = Vec::with_capacity(8 + LEGACY_MANIFEST_ENTRY_SIZE);
        manifest.extend_from_slice(&1u64.to_le_bytes());
        manifest.extend_from_slice(&super::super::decode_hex_32(&file_id).unwrap());
        manifest.push(1);
        manifest.extend_from_slice(&HEADER_SIZE.to_le_bytes());
        manifest.extend_from_slice(&(content.len() as u64).to_le_bytes());
        let pack_id = super::super::swatch_id("swatch", &manifest);
        let manifest_offset = HEADER_SIZE + content.len() as u64;
        let mut pack = Vec::new();
        pack.extend_from_slice(PACK_MAGIC);
        pack.extend_from_slice(&LEGACY_PACK_VERSION.to_le_bytes());
        pack.extend_from_slice(&manifest_offset.to_le_bytes());
        pack.extend_from_slice(&1u64.to_le_bytes());
        pack.extend_from_slice(&content);
        pack.extend_from_slice(&manifest);
        fs::write(
            repository.join("swatches").join(format!("{pack_id}.pws")),
            pack,
        )
        .unwrap();
        rusqlite::Connection::open(repository.join("swatches/index.sqlite"))
            .unwrap()
            .execute_batch(
                "CREATE TABLE file_swatches (
                    file_id TEXT PRIMARY KEY, swatch_id TEXT NOT NULL,
                    byte_offset INTEGER NOT NULL, byte_length INTEGER NOT NULL, kind TEXT NOT NULL
                 );
                 CREATE TABLE swatch_packs (swatch_id TEXT PRIMARY KEY, entry_count INTEGER NOT NULL);",
            )
            .unwrap();

        assert_eq!(read_swatch(&repository, &file_id).unwrap(), Some(content));
        assert_eq!(verify_packs(&repository).unwrap(), 1);
        let swatch_map = swatch_map_for_root(&repository).unwrap();
        assert_eq!(
            swatch_map.get(&file_id).unwrap().unwrap().encoding,
            ENCODING_RAW
        );
        assert!(repository.join("swatches/swatch-map.sqlite").exists());
    }

    #[test]
    fn pack_version_three_remains_readable_after_fragment_format_addition() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository(directory.path());
        let content = b"version three payload";
        let file_id = super::super::swatch_id("file", content);
        let mut manifest = Vec::new();
        manifest.extend_from_slice(&1u64.to_le_bytes());
        manifest.extend_from_slice(&super::super::decode_hex_32(&file_id).unwrap());
        manifest.push(1);
        manifest.push(ENCODING_RAW);
        manifest.extend_from_slice(&HEADER_SIZE.to_le_bytes());
        manifest.extend_from_slice(&(content.len() as u64).to_le_bytes());
        manifest.extend_from_slice(&(content.len() as u64).to_le_bytes());
        let pack_id = super::super::swatch_id("swatch", &manifest);
        let pack_path = repository.join("swatches").join(format!("{pack_id}.pws"));
        let manifest_offset = HEADER_SIZE + content.len() as u64;
        let mut pack = Vec::new();
        pack.extend_from_slice(PACK_MAGIC);
        pack.extend_from_slice(&EARLIER_PACK_VERSION.to_le_bytes());
        pack.extend_from_slice(&manifest_offset.to_le_bytes());
        pack.extend_from_slice(&1u64.to_le_bytes());
        pack.extend_from_slice(content);
        pack.extend_from_slice(&manifest);
        fs::write(&pack_path, pack).unwrap();

        assert_eq!(verify_packs(&repository).unwrap(), 1);
        assert_eq!(
            read_swatch(&repository, &file_id).unwrap(),
            Some(content.to_vec())
        );
    }
}
