//! Optional, locally coordinated version history and lifecycle policy.
use crate::{private_directory, valid_name, Secret, SecretStore, StoreError};
use fs2::FileExt;
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

/// Configuration for a private lifecycle metadata directory.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleConfig {
    /// Existing owner-only directory shared by all writers of this store.
    pub directory: PathBuf,
}

/// Expiry and optional automatic generation policy for a named secret.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretPolicy {
    /// Lifetime of each new version in seconds.
    pub ttl_seconds: Option<u64>,
    /// Interval for generating a replacement token. Requires generate_token.
    pub rotation_seconds: Option<u64>,
    /// Explicitly allow the scheduler to generate a random hexadecimal token.
    #[serde(default)]
    pub generate_token: bool,
    /// Absolute path to a trusted external issuer executable.
    #[serde(default)]
    pub issuer: Option<PathBuf>,
}

/// Non-secret metadata for one retained version.
#[derive(Clone, Serialize, Deserialize)]
pub struct SecretVersion {
    /// Monotonically increasing version number.
    pub version: u64,
    /// Unix timestamp in seconds.
    pub created_at: u64,
    /// Optional Unix expiry timestamp.
    pub expires_at: Option<u64>,
    #[serde(rename = "reference")]
    reference: String,
}

/// Non-secret metadata for a named secret.
#[derive(Clone, Serialize, Deserialize)]
pub struct SecretMetadata {
    /// Logical secret name.
    pub name: String,
    /// Current version number.
    pub current_version: u64,
    /// Retained versions, oldest first.
    pub versions: Vec<SecretVersion>,
    /// Rotation and expiration policy.
    pub policy: SecretPolicy,
    #[serde(default)]
    deleted: bool,
}

pub(crate) struct Lifecycle {
    directory: PathBuf,
}

fn now() -> Result<u64, StoreError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| StoreError::Unavailable)
}
fn name_ok(name: &str) -> bool {
    valid_name(name) && !name.starts_with("__posv_")
}
fn valid_reference(reference: &str) -> bool {
    reference.strip_prefix("__posv_").is_some_and(|suffix| {
        suffix.len() == 48
            && suffix
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
fn random_reference() -> String {
    let mut bytes = [0u8; 24];
    OsRng.fill_bytes(&mut bytes);
    format!(
        "__posv_{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}
fn validate_policy(policy: &SecretPolicy) -> Result<(), StoreError> {
    let has_issuer = policy.issuer.is_some();
    if policy.ttl_seconds == Some(0)
        || policy.rotation_seconds == Some(0)
        || (policy.generate_token && has_issuer)
        || policy.rotation_seconds.is_some() != (policy.generate_token || has_issuer)
        || policy
            .issuer
            .as_ref()
            .is_some_and(|path| !path.is_absolute())
        || matches!((policy.rotation_seconds, policy.ttl_seconds), (Some(r), Some(t)) if r >= t)
    {
        return Err(StoreError::Invalid);
    }
    Ok(())
}
fn issue_external(path: &PathBuf, current: &Secret) -> Result<Secret, StoreError> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use zeroize::Zeroizing;
    let input = Zeroizing::new(
        serde_json::json!({"current": STANDARD.encode(current.expose())}).to_string(),
    );
    let (success, output) =
        crate::providers::run(std::process::Command::new(path), input.as_bytes())?;
    let output = Zeroizing::new(output);
    if !success {
        return Err(StoreError::Unavailable);
    }
    let value: serde_json::Value =
        serde_json::from_slice(&output).map_err(|_| StoreError::Invalid)?;
    let encoded = value["value"].as_str().ok_or(StoreError::Invalid)?;
    let bytes = STANDARD.decode(encoded).map_err(|_| StoreError::Invalid)?;
    if bytes.is_empty() || bytes.len() > 1024 * 1024 {
        return Err(StoreError::Invalid);
    }
    Ok(Secret::new(bytes))
}

impl Lifecycle {
    pub(crate) fn open(config: LifecycleConfig) -> Result<Self, StoreError> {
        private_directory(&config.directory)?;
        Ok(Self {
            directory: config.directory,
        })
    }
    fn lock(&self) -> Result<File, StoreError> {
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let file = opts
            .open(self.directory.join(".lifecycle.lock"))
            .map_err(|_| StoreError::Unavailable)?;
        file.lock_exclusive().map_err(|_| StoreError::Unavailable)?;
        Ok(file)
    }
    fn path(&self, name: &str) -> Result<PathBuf, StoreError> {
        if !name_ok(name) {
            return Err(StoreError::Invalid);
        }
        Ok(self.directory.join(format!("meta-{name}.json")))
    }
    fn load(&self, name: &str) -> Result<SecretMetadata, StoreError> {
        let path = self.path(name)?;
        let bytes = fs::read(path).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                StoreError::NotFound
            } else {
                StoreError::Unavailable
            }
        })?;
        let meta: SecretMetadata =
            serde_json::from_slice(&bytes).map_err(|_| StoreError::Invalid)?;
        if meta.name != name
            || meta.versions.iter().any(|v| !valid_reference(&v.reference))
            || !meta
                .versions
                .iter()
                .any(|v| v.version == meta.current_version)
        {
            return Err(StoreError::Invalid);
        }
        validate_policy(&meta.policy)?;
        Ok(meta)
    }
    fn save(&self, meta: &SecretMetadata) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec(meta).map_err(|_| StoreError::Invalid)?;
        let mut temp = tempfile::NamedTempFile::new_in(&self.directory)
            .map_err(|_| StoreError::Unavailable)?;
        temp.write_all(&bytes)
            .and_then(|_| temp.as_file().sync_all())
            .map_err(|_| StoreError::Unavailable)?;
        temp.persist(self.path(&meta.name)?)
            .map_err(|_| StoreError::Unavailable)?;
        File::open(&self.directory)
            .and_then(|f| f.sync_all())
            .map_err(|_| StoreError::Unavailable)
    }
    fn pending_path(&self, reference: &str) -> PathBuf {
        self.directory.join(format!(".pending-{reference}.json"))
    }
    fn sync_directory(&self) -> Result<(), StoreError> {
        File::open(&self.directory)
            .and_then(|f| f.sync_all())
            .map_err(|_| StoreError::Unavailable)
    }
    fn journal(&self, name: &str, reference: &str) -> Result<(), StoreError> {
        let mut temp = tempfile::NamedTempFile::new_in(&self.directory)
            .map_err(|_| StoreError::Unavailable)?;
        let record = serde_json::json!({"name":name, "reference":reference});
        serde_json::to_writer(&mut temp, &record).map_err(|_| StoreError::Unavailable)?;
        temp.as_file()
            .sync_all()
            .map_err(|_| StoreError::Unavailable)?;
        temp.persist_noclobber(self.pending_path(reference))
            .map_err(|_| StoreError::Unavailable)?;
        self.sync_directory()
    }
    fn clear_journal(&self, reference: &str) -> Result<(), StoreError> {
        fs::remove_file(self.pending_path(reference)).map_err(|_| StoreError::Unavailable)?;
        self.sync_directory()
    }
    fn finish_delete(&self, store: &SecretStore, meta: &SecretMetadata) -> Result<(), StoreError> {
        for version in &meta.versions {
            match store.raw_delete(&version.reference) {
                Ok(()) | Err(StoreError::NotFound) => {}
                Err(error) => return Err(error),
            }
        }
        fs::remove_file(self.path(&meta.name)?).map_err(|_| StoreError::Unavailable)?;
        self.sync_directory()
    }
    fn audit(
        &self,
        operation: &str,
        name: &str,
        phase: &str,
        version: Option<u64>,
    ) -> Result<(), StoreError> {
        let mut opts = OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = opts
            .open(self.directory.join(".audit.jsonl"))
            .map_err(|_| StoreError::Unavailable)?;
        let event = serde_json::json!({"time": now()?, "operation": operation, "name": name, "phase": phase, "version": version});
        serde_json::to_writer(&mut file, &event).map_err(|_| StoreError::Unavailable)?;
        file.write_all(b"\n")
            .and_then(|_| file.sync_data())
            .map_err(|_| StoreError::Unavailable)
    }
    fn transact<T>(
        &self,
        op: &str,
        name: &str,
        f: impl FnOnce() -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let _lock = self.lock()?;
        self.audit(op, name, "begin", None)?;
        let result = f();
        self.audit(
            op,
            name,
            if result.is_ok() { "success" } else { "failure" },
            None,
        )?;
        result
    }
    fn append(
        &self,
        store: &SecretStore,
        name: &str,
        secret: &Secret,
        only_new: bool,
    ) -> Result<(), StoreError> {
        if matches!(store.backend, crate::Backend::Credentials { .. }) {
            return Err(StoreError::ReadOnly);
        }
        let mut meta = match self.load(name) {
            Ok(meta) if !meta.deleted && only_new => return Err(StoreError::Exists),
            Ok(meta) if !meta.deleted => meta,
            Ok(_) => return Err(StoreError::Unavailable),
            Err(StoreError::NotFound) => SecretMetadata {
                name: name.into(),
                current_version: 0,
                versions: vec![],
                policy: SecretPolicy::default(),
                deleted: false,
            },
            Err(error) => return Err(error),
        };
        let version = meta
            .current_version
            .checked_add(1)
            .ok_or(StoreError::Invalid)?;
        let created_at = now()?;
        let expires_at = meta
            .policy
            .ttl_seconds
            .map(|ttl| created_at.checked_add(ttl).ok_or(StoreError::Invalid))
            .transpose()?;
        let reference = random_reference();
        // Journal the reference before writing the provider so an interrupted
        // commit can be reconciled without retaining an untracked secret.
        self.journal(name, &reference)?;
        let result = if matches!(
            store.backend,
            crate::Backend::SecretService(_) | crate::Backend::Azure(_)
        ) {
            store.raw_put(&reference, secret)
        } else {
            store.raw_put_new(&reference, secret)
        };
        if let Err(error) = result {
            if matches!(error, StoreError::Exists) {
                self.clear_journal(&reference)?;
            }
            return Err(error);
        }
        meta.current_version = version;
        meta.versions.push(SecretVersion {
            version,
            created_at,
            expires_at,
            reference: reference.clone(),
        });
        self.save(&meta)?;
        self.clear_journal(&reference)
    }
}

impl SecretStore {
    /// Retrieve the current version, enforcing expiration when lifecycle is enabled.
    pub fn get(&self, name: &str) -> Result<Secret, StoreError> {
        if let Some(lc) = &self.lifecycle {
            lc.transact("get", name, || {
                let meta = lc.load(name)?;
                if meta.deleted {
                    return Err(StoreError::NotFound);
                }
                let v = meta
                    .versions
                    .iter()
                    .find(|v| v.version == meta.current_version)
                    .ok_or(StoreError::Invalid)?;
                if v.expires_at
                    .is_some_and(|expiry| now().map_or(true, |time| time >= expiry))
                {
                    return Err(StoreError::Expired);
                }
                self.raw_get(&v.reference)
            })
        } else {
            self.raw_get(name)
        }
    }
    /// Store a new current version.
    pub fn put(&self, name: &str, secret: &Secret) -> Result<(), StoreError> {
        if let Some(lc) = &self.lifecycle {
            lc.transact("put", name, || lc.append(self, name, secret, false))
        } else {
            self.raw_put(name, secret)
        }
    }
    /// Create a secret only when the name is absent.
    pub fn put_new(&self, name: &str, secret: &Secret) -> Result<(), StoreError> {
        if let Some(lc) = &self.lifecycle {
            lc.transact("create", name, || lc.append(self, name, secret, true))
        } else {
            self.raw_put_new(name, secret)
        }
    }
    /// Delete the name and all versions from the configured provider.
    pub fn delete(&self, name: &str) -> Result<(), StoreError> {
        if matches!(self.backend, crate::Backend::Credentials { .. }) {
            return Err(StoreError::ReadOnly);
        }
        if let Some(lc) = &self.lifecycle {
            lc.transact("delete", name, || {
                let mut meta = lc.load(name)?;
                meta.deleted = true;
                lc.save(&meta)?;
                lc.finish_delete(self, &meta)
            })
        } else {
            self.raw_delete(name)
        }
    }
    /// Copy an existing unmanaged provider entry into versioned storage.
    /// The original entry is retained for recovery.
    pub fn adopt(&self, name: &str) -> Result<(), StoreError> {
        let lc = self.lifecycle.as_ref().ok_or(StoreError::Unsupported)?;
        lc.transact("adopt", name, || {
            let secret = self.raw_get(name)?;
            lc.append(self, name, &secret, true)
        })
    }
    /// Rotate using an application-supplied issuer. The callback runs under the store lock.
    /// It must not call back into this store.
    pub fn rotate_with(
        &self,
        name: &str,
        issue: impl FnOnce(&Secret) -> Result<Secret, StoreError>,
    ) -> Result<(), StoreError> {
        if matches!(self.backend, crate::Backend::Credentials { .. }) {
            return Err(StoreError::ReadOnly);
        }
        let lc = self.lifecycle.as_ref().ok_or(StoreError::Unsupported)?;
        lc.transact("rotate", name, || {
            let meta = lc.load(name)?;
            if meta.deleted {
                return Err(StoreError::NotFound);
            }
            let current = meta
                .versions
                .iter()
                .find(|v| v.version == meta.current_version)
                .ok_or(StoreError::Invalid)?;
            let previous = self.raw_get(&current.reference)?;
            let replacement = issue(&previous)?;
            lc.append(self, name, &replacement, false)
        })
    }
    /// Reconcile interrupted writes and deletions.
    /// Returns the number of journal entries and deletions reconciled.
    pub fn recover(&self) -> Result<usize, StoreError> {
        let lc = self.lifecycle.as_ref().ok_or(StoreError::Unsupported)?;
        lc.transact("recover", "", || {
            let mut count = 0;
            for entry in fs::read_dir(&lc.directory).map_err(|_| StoreError::Unavailable)? {
                let entry = entry.map_err(|_| StoreError::Unavailable)?;
                let filename = entry.file_name();
                let Some(reference) = filename
                    .to_str()
                    .and_then(|s| s.strip_prefix(".pending-"))
                    .and_then(|s| s.strip_suffix(".json"))
                else {
                    continue;
                };
                if !valid_reference(reference) {
                    return Err(StoreError::Invalid);
                }
                let record: serde_json::Value = serde_json::from_slice(
                    &fs::read(entry.path()).map_err(|_| StoreError::Unavailable)?,
                )
                .map_err(|_| StoreError::Invalid)?;
                let name = record["name"].as_str().ok_or(StoreError::Invalid)?;
                if record["reference"] != reference || !name_ok(name) {
                    return Err(StoreError::Invalid);
                }
                let referenced = match lc.load(name) {
                    Ok(meta) => meta.versions.iter().any(|v| v.reference == reference),
                    Err(StoreError::NotFound) => false,
                    Err(error) => return Err(error),
                };
                if !referenced {
                    match self.raw_delete(reference) {
                        Ok(()) | Err(StoreError::NotFound) => {}
                        Err(error) => return Err(error),
                    }
                }
                lc.clear_journal(reference)?;
                count += 1;
            }
            let mut deleted = Vec::new();
            for entry in fs::read_dir(&lc.directory).map_err(|_| StoreError::Unavailable)? {
                let filename = entry.map_err(|_| StoreError::Unavailable)?.file_name();
                if let Some(name) = filename
                    .to_str()
                    .and_then(|s| s.strip_prefix("meta-"))
                    .and_then(|s| s.strip_suffix(".json"))
                {
                    let meta = lc.load(name)?;
                    if meta.deleted {
                        deleted.push(meta);
                    }
                }
            }
            for meta in deleted {
                lc.finish_delete(self, &meta)?;
                count += 1;
            }
            Ok(count)
        })
    }
    /// List lifecycle-managed names and non-secret metadata.
    pub fn list(&self) -> Result<Vec<SecretMetadata>, StoreError> {
        let lc = self.lifecycle.as_ref().ok_or(StoreError::Unsupported)?;
        lc.transact("list", "", || {
            let mut result = Vec::new();
            for entry in fs::read_dir(&lc.directory).map_err(|_| StoreError::Unavailable)? {
                let entry = entry.map_err(|_| StoreError::Unavailable)?;
                let filename = entry.file_name();
                if let Some(name) = filename
                    .to_str()
                    .and_then(|s| s.strip_prefix("meta-"))
                    .and_then(|s| s.strip_suffix(".json"))
                {
                    let meta = lc.load(name)?;
                    if !meta.deleted {
                        result.push(meta);
                    }
                }
            }
            result.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(result)
        })
    }
    /// Read a retained historical version for explicit recovery.
    pub fn get_version(&self, name: &str, version: u64) -> Result<Secret, StoreError> {
        let lc = self.lifecycle.as_ref().ok_or(StoreError::Unsupported)?;
        lc.transact("read-version", name, || {
            let meta = lc.load(name)?;
            if meta.deleted {
                return Err(StoreError::NotFound);
            }
            let v = meta
                .versions
                .iter()
                .find(|v| v.version == version)
                .ok_or(StoreError::NotFound)?;
            self.raw_get(&v.reference)
        })
    }
    /// Copy a historical value into a new current version.
    pub fn rollback(&self, name: &str, version: u64) -> Result<(), StoreError> {
        let lc = self.lifecycle.as_ref().ok_or(StoreError::Unsupported)?;
        lc.transact("rollback", name, || {
            let meta = lc.load(name)?;
            if meta.deleted {
                return Err(StoreError::NotFound);
            }
            let v = meta
                .versions
                .iter()
                .find(|v| v.version == version)
                .ok_or(StoreError::NotFound)?;
            let secret = self.raw_get(&v.reference)?;
            lc.append(self, name, &secret, false)
        })
    }
    /// Update expiry and rotation policy for the current secret.
    pub fn set_policy(&self, name: &str, policy: SecretPolicy) -> Result<(), StoreError> {
        validate_policy(&policy)?;
        if policy.rotation_seconds.is_some()
            && matches!(self.backend, crate::Backend::Credentials { .. })
        {
            return Err(StoreError::ReadOnly);
        }
        let lc = self.lifecycle.as_ref().ok_or(StoreError::Unsupported)?;
        lc.transact("policy", name, || {
            let mut meta = lc.load(name)?;
            if meta.deleted {
                return Err(StoreError::NotFound);
            }
            let v = meta
                .versions
                .iter_mut()
                .find(|v| v.version == meta.current_version)
                .ok_or(StoreError::Invalid)?;
            v.expires_at = policy
                .ttl_seconds
                .map(|ttl| v.created_at.checked_add(ttl).ok_or(StoreError::Invalid))
                .transpose()?;
            meta.policy = policy;
            lc.save(&meta)
        })
    }
    /// Rotate due secrets using an explicitly configured token or issuer policy.
    pub fn rotate_due(&self) -> Result<Vec<String>, StoreError> {
        if matches!(self.backend, crate::Backend::Credentials { .. }) {
            return Err(StoreError::ReadOnly);
        }
        let lc = self.lifecycle.as_ref().ok_or(StoreError::Unsupported)?;
        let names = self.list()?.into_iter().map(|m| m.name).collect::<Vec<_>>();
        let mut rotated = Vec::new();
        let mut failure = None;
        for name in names {
            let changed = lc.transact("rotate-due", &name, || {
                let meta = lc.load(&name)?;
                if meta.deleted || !(meta.policy.generate_token || meta.policy.issuer.is_some()) {
                    return Ok(false);
                }
                let interval = meta.policy.rotation_seconds.ok_or(StoreError::Invalid)?;
                let v = meta
                    .versions
                    .iter()
                    .find(|v| v.version == meta.current_version)
                    .ok_or(StoreError::Invalid)?;
                if now()?.saturating_sub(v.created_at) < interval {
                    return Ok(false);
                }
                let replacement = if let Some(issuer) = &meta.policy.issuer {
                    let current = self.raw_get(&v.reference)?;
                    issue_external(issuer, &current)?
                } else {
                    let mut bytes = zeroize::Zeroizing::new([0u8; 32]);
                    OsRng.fill_bytes(bytes.as_mut());
                    let token = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
                    Secret::new(token.into_bytes())
                };
                lc.append(self, &name, &replacement, false)?;
                Ok(true)
            });
            match changed {
                Ok(true) => rotated.push(name),
                Ok(false) => {}
                Err(error) => {
                    if failure.is_none() {
                        failure = Some(error);
                    }
                }
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        Ok(rotated)
    }
}
