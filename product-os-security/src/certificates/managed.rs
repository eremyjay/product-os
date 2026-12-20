//! Persistent managed MITM root CA (load-or-create).

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::prelude::v1::*;
use std::time::{SystemTime, UNIX_EPOCH};

use x509_parser::pem::parse_x509_pem;

use super::error::CertificateError;
use super::native::ImportedSigningKey;
use super::profile::CaProfile;
use super::{Certificates, CertificatesFormat};

const DEFAULT_CERT_FILE: &str = "ca.pem";
const DEFAULT_KEY_FILE: &str = "ca.key";
const PRODUCT_OS_HOME_ENV: &str = "PRODUCT_OS_HOME";
const DEFAULT_STORAGE_SUBDIR: &str = "proxy";

/// Configuration for a managed on-disk root CA.
#[derive(Clone, Debug)]
pub struct ManagedCaConfig {
    /// Directory containing `cert_file` and `key_file`.
    pub storage_dir: PathBuf,
    /// CA certificate filename within `storage_dir`.
    pub cert_file: String,
    /// CA private key filename within `storage_dir`.
    pub key_file: String,
    /// X.509 profile used when generating a new CA.
    pub profile: CaProfile,
}

impl Default for ManagedCaConfig {
    fn default() -> Self {
        Self {
            storage_dir: default_storage_dir()
                .unwrap_or_else(|_| PathBuf::from(".product-os/proxy")),
            cert_file: DEFAULT_CERT_FILE.to_string(),
            key_file: DEFAULT_KEY_FILE.to_string(),
            profile: CaProfile::development(),
        }
    }
}

impl ManagedCaConfig {
    /// Resolve cert and key paths from `storage_dir` and file names.
    #[must_use]
    pub fn cert_path(&self) -> PathBuf {
        self.storage_dir.join(&self.cert_file)
    }

    /// Resolve private key path.
    #[must_use]
    pub fn key_path(&self) -> PathBuf {
        self.storage_dir.join(&self.key_file)
    }

    /// Build config from an optional storage directory override.
    pub fn with_storage_dir(storage_dir: impl Into<PathBuf>) -> Self {
        Self {
            storage_dir: storage_dir.into(),
            ..Self::default()
        }
    }
}

/// A root CA loaded from or persisted to disk.
#[derive(Clone)]
pub struct ManagedCa {
    certificates: Certificates,
    cert_path: PathBuf,
    key_path: PathBuf,
}

impl ManagedCa {
    /// Load an existing managed CA or create and persist a new one.
    pub fn load_or_create(config: &ManagedCaConfig) -> Result<Self, CertificateError> {
        let cert_path = config.cert_path();
        let key_path = config.key_path();

        if cert_path.exists() || key_path.exists() {
            if !cert_path.exists() || !key_path.exists() {
                return Err(CertificateError::PartialCaFiles {
                    cert_path: cert_path.display().to_string(),
                    key_path: key_path.display().to_string(),
                });
            }
            validate_managed_storage_dir(ca_file_directory(&cert_path))?;
            validate_managed_storage_dir(ca_file_directory(&key_path))?;
            validate_existing_ca_key_file(&key_path)?;
            let certificates = load_validated_ca(&cert_path, &key_path)?;
            return Ok(Self {
                certificates,
                cert_path,
                key_path,
            });
        }

        for ca_path in [&cert_path, &key_path] {
            let parent = ca_file_directory(ca_path);
            fs::create_dir_all(parent).map_err(|e| {
                CertificateError::Io(format!("failed to create {}: {e}", parent.display()))
            })?;
            validate_managed_storage_dir(parent)?;
        }

        let certificates =
            Certificates::new_ca_with_profile(&config.profile, Some(CertificatesFormat::Pem));
        let cert_pem = certificates.certificates.first().ok_or_else(|| {
            CertificateError::Parse("missing generated CA certificate".to_string())
        })?;
        let key_pem = &certificates.private;

        write_atomic_create_new(&key_path, key_pem, 0o600).map_err(|e| {
            CertificateError::Io(format!(
                "failed to persist CA key {}: {e}",
                key_path.display()
            ))
        })?;

        if let Err(err) = write_atomic_create_new(&cert_path, cert_pem, 0o644) {
            let _ = fs::remove_file(&key_path);
            return Err(CertificateError::Io(format!(
                "failed to persist CA cert {}: {err}",
                cert_path.display()
            )));
        }

        Ok(Self {
            certificates,
            cert_path,
            key_path,
        })
    }

    /// Certificate material for TLS / signing.
    #[must_use]
    pub fn certificates(&self) -> &Certificates {
        &self.certificates
    }

    /// Path to the CA certificate PEM file.
    #[must_use]
    pub fn cert_path(&self) -> &Path {
        &self.cert_path
    }

    /// Path to the CA private key PEM file.
    #[must_use]
    pub fn key_path(&self) -> &Path {
        &self.key_path
    }

    /// PEM-encoded root CA certificate bytes.
    #[must_use]
    pub fn cert_pem(&self) -> &[u8] {
        self.certificates
            .certificates
            .first()
            .map_or(&[], Vec::as_slice)
    }

    /// SHA-256 fingerprint of the root CA certificate (hex, colon-separated).
    pub fn fingerprint_sha256(&self) -> Result<String, CertificateError> {
        let digest = parse_ca_sha256_digest(self.cert_pem())?;
        Ok(digest
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":"))
    }

    /// SHA-256 fingerprint without colon separators (for store matching).
    pub fn fingerprint_sha256_compact(&self) -> Result<String, CertificateError> {
        let digest = parse_ca_sha256_digest(self.cert_pem())?;
        Ok(digest.iter().map(|b| format!("{b:02X}")).collect())
    }
}

/// Default managed CA storage: `$PRODUCT_OS_HOME/proxy` or `~/.product-os/proxy`.
pub fn default_storage_dir() -> Result<PathBuf, CertificateError> {
    if let Ok(home) = std::env::var(PRODUCT_OS_HOME_ENV) {
        return Ok(PathBuf::from(home).join(DEFAULT_STORAGE_SUBDIR));
    }

    let home = dirs_home().ok_or_else(|| {
        CertificateError::PathResolution("could not resolve home directory".to_string())
    })?;
    Ok(home.join(".product-os").join(DEFAULT_STORAGE_SUBDIR))
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var("HOME")
        .ok()
        .map(PathBuf::from)
        .or_else(|| std::env::var("USERPROFILE").ok().map(PathBuf::from))
}

fn parse_ca_sha256_digest(pem: &[u8]) -> Result<[u8; 32], CertificateError> {
    use sha2::{Digest, Sha256};

    let (_, pem_obj) = parse_x509_pem(pem)
        .map_err(|e| CertificateError::Parse(format!("failed to parse CA PEM: {e}")))?;
    let digest = Sha256::digest(pem_obj.contents);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    Ok(out)
}

/// Ensure the on-disk CA private key matches the certificate public key.
fn load_validated_ca(cert_path: &Path, key_path: &Path) -> Result<Certificates, CertificateError> {
    use rcgen::PublicKeyData;
    use x509_parser::parse_x509_certificate;

    let cert_pem = fs::read_to_string(cert_path).map_err(|e| {
        CertificateError::Io(format!(
            "failed to read managed CA cert {}: {e}",
            cert_path.display()
        ))
    })?;
    let key_pem = fs::read_to_string(key_path).map_err(|e| {
        CertificateError::Io(format!(
            "failed to read managed CA key {}: {e}",
            key_path.display()
        ))
    })?;

    let (_, pem_obj) = parse_x509_pem(cert_pem.as_bytes())
        .map_err(|e| CertificateError::Parse(format!("failed to parse CA PEM: {e}")))?;
    let (_, cert) = parse_x509_certificate(&pem_obj.contents)
        .map_err(|e| CertificateError::Parse(format!("failed to parse CA certificate: {e}")))?;
    let cert_spki = cert.tbs_certificate.subject_pki.raw;

    let constraints = cert
        .basic_constraints()
        .map_err(|e| CertificateError::Parse(e.to_string()))?;
    if !constraints.is_some_and(|bc| bc.value.ca) {
        return Err(CertificateError::Parse(
            "managed certificate is not a CA".into(),
        ));
    }
    let key = ImportedSigningKey::from_pem(&key_pem).map_err(|e| {
        CertificateError::Parse(format!("failed to parse managed CA private key: {e}"))
    })?;
    let key_spki = key.subject_public_key_info();
    if cert_spki != key_spki.as_slice() {
        return Err(CertificateError::Parse(
            "managed CA certificate and private key do not match".into(),
        ));
    }

    Ok(Certificates {
        certificates: vec![cert_pem.into_bytes()],
        private: key_pem.into_bytes(),
        format: CertificatesFormat::Pem,
    })
}

fn write_atomic_create_new(
    path: &Path,
    contents: &[u8],
    mode: u32,
) -> Result<(), CertificateError> {
    let parent = path
        .parent()
        .ok_or_else(|| CertificateError::Io("missing parent directory".to_string()))?;

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = std::process::id();
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp_path = parent.join(format!(".{file_name}.tmp.{pid}.{nanos}"));

    let mut file = open_create_new_with_mode(&tmp_path, mode)?;
    file.write_all(contents).map_err(|e| {
        CertificateError::Io(format!("failed to write {}: {e}", tmp_path.display()))
    })?;
    file.sync_all().map_err(|e| {
        CertificateError::Io(format!("failed to fsync {}: {e}", tmp_path.display()))
    })?;
    drop(file);

    match fs::hard_link(&tmp_path, path) {
        Ok(()) => {
            fs::remove_file(&tmp_path).map_err(|e| {
                CertificateError::Io(format!("failed to remove {}: {e}", tmp_path.display()))
            })?;
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = fs::remove_file(&tmp_path);
            return Err(CertificateError::RefuseOverwrite(
                path.display().to_string(),
            ));
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(CertificateError::Io(format!(
                "failed to create {} without overwriting: {err}",
                path.display()
            )));
        }
    }

    let dir = File::open(parent)
        .map_err(|e| CertificateError::Io(format!("failed to open {}: {e}", parent.display())))?;
    dir.sync_all()
        .map_err(|e| CertificateError::Io(format!("failed to fsync {}: {e}", parent.display())))?;

    Ok(())
}

fn ca_file_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn effective_uid() -> libc::uid_t {
    // SAFETY: geteuid reads the process's effective user ID and does not access caller memory.
    unsafe { libc::geteuid() }
}

#[cfg(unix)]
fn validate_managed_storage_dir(path: &Path) -> Result<(), CertificateError> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let canonical_dir = fs::canonicalize(path).map_err(|e| {
        CertificateError::Io(format!(
            "failed to resolve managed CA directory {}: {e}",
            path.display()
        ))
    })?;
    let mut current = canonical_dir.as_path();
    loop {
        let metadata = fs::symlink_metadata(current).map_err(|e| {
            CertificateError::Io(format!(
                "failed to inspect managed CA directory {}: {e}",
                current.display()
            ))
        })?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(CertificateError::InsecureStoragePath(format!(
                "{} is not a trusted directory",
                current.display()
            )));
        }

        let owner = metadata.uid();
        if owner != 0 && owner != effective_uid() {
            return Err(CertificateError::InsecureStoragePath(format!(
                "{} is owned by untrusted user {owner}",
                current.display()
            )));
        }

        let mode = metadata.permissions().mode();
        let is_storage_dir = current == canonical_dir.as_path();
        let trusted_sticky_parent = !is_storage_dir && owner == 0 && mode & 0o1000 != 0;
        if mode & 0o022 != 0 && !trusted_sticky_parent {
            return Err(CertificateError::InsecureStoragePath(format!(
                "{} is writable by group or other users (mode={:o})",
                current.display(),
                mode & 0o7777
            )));
        }

        if current == Path::new("/") {
            break;
        }
        current = current.parent().ok_or_else(|| {
            CertificateError::InsecureStoragePath(format!(
                "{} has no trusted path to the filesystem root",
                canonical_dir.display()
            ))
        })?;
    }

    Ok(())
}

#[cfg(not(unix))]
fn validate_managed_storage_dir(_path: &Path) -> Result<(), CertificateError> {
    Ok(())
}

#[cfg(unix)]
fn validate_existing_ca_key_file(path: &Path) -> Result<(), CertificateError> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let metadata = fs::symlink_metadata(path).map_err(|e| {
        CertificateError::Io(format!("failed to stat CA key {}: {e}", path.display()))
    })?;
    if metadata.file_type().is_symlink() {
        return Err(CertificateError::InsecureKeyFile(format!(
            "refusing to use symlink for managed MITM CA key {}",
            path.display()
        )));
    }
    if !metadata.is_file() {
        return Err(CertificateError::InsecureKeyFile(format!(
            "managed MITM CA key is not a regular file: {}",
            path.display()
        )));
    }

    if metadata.uid() != effective_uid() && metadata.uid() != 0 {
        return Err(CertificateError::InsecureKeyFile(format!(
            "managed MITM CA key {} is owned by untrusted user {}",
            path.display(),
            metadata.uid()
        )));
    }

    let mode = metadata.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(CertificateError::InsecureKeyFile(format!(
            "managed MITM CA key {} must not be group/world accessible (mode={mode:o}; expected <= 600)",
            path.display()
        )));
    }

    Ok(())
}

#[cfg(not(unix))]
fn validate_existing_ca_key_file(_path: &Path) -> Result<(), CertificateError> {
    Ok(())
}

#[cfg(unix)]
fn open_create_new_with_mode(path: &Path, mode: u32) -> Result<File, CertificateError> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .map_err(|e| CertificateError::Io(format!("failed to create {}: {e}", path.display())))
}

#[cfg(not(unix))]
fn open_create_new_with_mode(path: &Path, _mode: u32) -> Result<File, CertificateError> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| CertificateError::Io(format!("failed to create {}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn load_or_create_is_idempotent() {
        let dir = tempdir().unwrap();
        let config = ManagedCaConfig::with_storage_dir(dir.path().to_path_buf());
        let first = ManagedCa::load_or_create(&config).unwrap();
        let second = ManagedCa::load_or_create(&config).unwrap();
        assert_eq!(first.cert_pem(), second.cert_pem());
    }

    #[test]
    fn fingerprint_is_stable() {
        let dir = tempdir().unwrap();
        let config = ManagedCaConfig::with_storage_dir(dir.path().to_path_buf());
        let ca = ManagedCa::load_or_create(&config).unwrap();
        let fp1 = ca.fingerprint_sha256().unwrap();
        let fp2 = ca.fingerprint_sha256().unwrap();
        assert_eq!(fp1, fp2);
        assert!(fp1.contains(':'));
    }
}
