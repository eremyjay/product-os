//! Named secret storage using an encrypted file, macOS Keychain, or systemd credentials.
//! The encrypted-file backend requires an independently provisioned root-key file.
use fs2::FileExt;
use product_os_key_management::{Envelope, FileKeyManager, KeyManager, RequestContext};
use serde::Deserialize;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};
use thiserror::Error;
use zeroize::Zeroizing;

mod lifecycle;
mod providers;
pub use lifecycle::{LifecycleConfig, SecretMetadata, SecretPolicy, SecretVersion};

/// Errors deliberately omit secret values and provider diagnostics.
#[derive(Debug, Error)]
pub enum StoreError {
    #[error("invalid secret-store configuration or name")]
    Invalid,
    #[error("secret not found")]
    NotFound,
    #[error("secret provider unavailable")]
    Unavailable,
    #[error("secret provider is read-only")]
    ReadOnly,
    #[error("secret already exists")]
    Exists,
    #[error("secret has expired")]
    Expired,
    #[error("secret changed concurrently")]
    Conflict,
    #[error("operation is unsupported by this provider")]
    Unsupported,
}

/// Secret bytes are wiped when dropped and do not implement Debug.
pub struct Secret(Zeroizing<Vec<u8>>);
impl Secret {
    /// Wrap bytes obtained from a trusted caller.
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }
    /// Read an owner-only regular file without following a final symlink.
    pub fn from_private_file(path: &Path) -> Result<Self, StoreError> {
        read_secret_file(path).map(Self::new)
    }
    /// Read a named systemd credential from the current service's credential directory.
    pub fn from_systemd_credential(name: &str) -> Result<Self, StoreError> {
        if !valid_name(name) { return Err(StoreError::Invalid); }
        let directory = std::env::var_os("CREDENTIALS_DIRECTORY").map(PathBuf::from)
            .filter(|p| p.is_absolute()).ok_or(StoreError::Unavailable)?;
        read_systemd_file(&directory.join(name)).map(Self::new)
    }
    /// Explicitly access the secret for its intended consumer.
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

#[derive(Deserialize)]
#[serde(tag = "backend", rename_all = "snake_case", deny_unknown_fields)]
enum Config {
    EncryptedFile {
        namespace: String,
        directory: PathBuf,
        root_key_file: Option<PathBuf>,
        root_key_credential: Option<String>,
        keyring_file: PathBuf,
    },
    MacosKeychain {
        service: String,
    },
    SystemdCredentials {
        directory: Option<PathBuf>,
    },
    HardwareFile {
        namespace: String,
        directory: PathBuf,
        keyring_file: PathBuf,
        hardware: providers::HardwareConfig,
    },
    LinuxSecretService {
        service: providers::SecretServiceConfig,
    },
    #[serde(alias = "openbao")]
    HashicorpVault {
        vault: providers::VaultConfig,
    },
    AzureKeyVault {
        vault: providers::AzureConfig,
    },
}

enum Backend {
    File {
        namespace: String,
        directory: PathBuf,
        root: Root,
        keyring: PathBuf,
    },
    #[cfg(target_os = "macos")]
    Keychain {
        service: String,
    },
    Credentials {
        directory: PathBuf,
    },
    SecretService(providers::SecretServiceConfig),
    Vault(providers::VaultConfig),
    Azure(providers::AzureConfig),
}

enum Root {
    File(PathBuf),
    Credential(PathBuf),
    Hardware(providers::HardwareConfig),
}
impl Root {
    fn manager(&self, keyring: &Path) -> Result<FileKeyManager, StoreError> {
        match self {
            Self::File(root) => {
                FileKeyManager::open(root, keyring).map_err(|_| StoreError::Unavailable)
            }
            Self::Credential(root) => {
                let bytes = Zeroizing::new(read_systemd_file(root)?);
                let key: [u8; 32] = bytes.as_slice().try_into().map_err(|_| StoreError::Invalid)?;
                FileKeyManager::open_with_root(key, keyring).map_err(|_| StoreError::Unavailable)
            }
            Self::Hardware(hardware) => hardware.manager(keyring),
        }
    }
}

/// A configured named-secret provider. Writes may replace existing entries.
pub struct SecretStore {
    backend: Backend,
    lifecycle: Option<lifecycle::Lifecycle>,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
}
fn private_directory(path: &Path) -> Result<(), StoreError> {
    if !path.is_absolute() {
        return Err(StoreError::Invalid);
    }
    let metadata = fs::symlink_metadata(path).map_err(|_| StoreError::Unavailable)?;
    if !metadata.is_dir() {
        return Err(StoreError::Invalid);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(StoreError::Invalid);
        }
    }
    Ok(())
}
fn read_secret_file(path: &Path) -> Result<Vec<u8>, StoreError> {
    use std::io::Read;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    if fs::symlink_metadata(path)
        .map_err(|_| StoreError::Unavailable)?
        .file_type()
        .is_symlink()
    {
        return Err(StoreError::Invalid);
    }
    let file = options.open(path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            StoreError::NotFound
        } else {
            StoreError::Unavailable
        }
    })?;
    let metadata = file.metadata().map_err(|_| StoreError::Unavailable)?;
    if !metadata.is_file() || metadata.len() > 2 * 1024 * 1024 {
        return Err(StoreError::Invalid);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(StoreError::Invalid);
        }
    }
    let mut bytes = Vec::new();
    file.take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| StoreError::Unavailable)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(StoreError::Invalid);
    }
    Ok(bytes)
}

// Systemd may expose credentials as root:root 0440 with a service UID ACL.
// Accept that form as well as owner-only files; ordinary private files remain strict.
fn read_systemd_file(path: &Path) -> Result<Vec<u8>, StoreError> {
    use std::io::Read;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let file = OpenOptions::new().read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path).map_err(|_| StoreError::Unavailable)?;
        let metadata = file.metadata().map_err(|_| StoreError::Unavailable)?;
        let private = metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o077 == 0;
        let systemd = metadata.uid() == 0 && metadata.gid() == 0 && metadata.mode() & 0o777 == 0o440;
        if !metadata.is_file() || !(private || systemd) || metadata.len() > 2 * 1024 * 1024 {
            return Err(StoreError::Invalid);
        }
        let mut bytes = Vec::new();
        file.take(2 * 1024 * 1024 + 1).read_to_end(&mut bytes).map_err(|_| StoreError::Unavailable)?;
        if bytes.len() > 2 * 1024 * 1024 { return Err(StoreError::Invalid); }
        Ok(bytes)
    }
    #[cfg(not(unix))]
    { read_secret_file(path) }
}
fn keyring_exists(path: &Path) -> Result<bool, StoreError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err(StoreError::Unavailable),
    };
    if !metadata.is_file() {
        return Err(StoreError::Invalid);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(StoreError::Invalid);
        }
    }
    Ok(true)
}
fn context(namespace: &str, name: &str) -> RequestContext {
    RequestContext {
        operation_id: "secret-store".into(),
        workload_id: namespace.into(),
        tenant_id: namespace.into(),
        test_run_id: None,
        purpose: format!("named-secret-v1:{name}"),
        deadline_ms: u64::MAX,
        idempotency_key: name.into(),
    }
}

impl SecretStore {
    /// Open a provider from a JSON configuration file. No fallback is performed.
    pub fn open(config: &Path) -> Result<Self, StoreError> {
        let bytes = fs::read(config).map_err(|_| StoreError::Unavailable)?;
        let mut value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| StoreError::Invalid)?;
        let lifecycle = value
            .as_object_mut()
            .ok_or(StoreError::Invalid)?
            .remove("lifecycle")
            .map(serde_json::from_value::<LifecycleConfig>)
            .transpose()
            .map_err(|_| StoreError::Invalid)?
            .map(lifecycle::Lifecycle::open)
            .transpose()?;
        let config: Config = serde_json::from_value(value).map_err(|_| StoreError::Invalid)?;
        let backend = match config {
            Config::EncryptedFile {
                namespace,
                directory,
                root_key_file,
                root_key_credential,
                keyring_file,
            } => {
                let (root_key_file, credential) = match (root_key_file, root_key_credential) {
                    (Some(path), None) => (path, false),
                    (None, Some(name)) if valid_name(&name) => {
                        let directory = std::env::var_os("CREDENTIALS_DIRECTORY")
                            .map(PathBuf::from).filter(|p| p.is_absolute())
                            .ok_or(StoreError::Unavailable)?;
                        (directory.join(name), true)
                    }
                    _ => return Err(StoreError::Invalid),
                };
                if !valid_name(&namespace)
                    || !root_key_file.is_absolute()
                    || !keyring_file.is_absolute()
                    || root_key_file == keyring_file
                    || root_key_file.starts_with(&directory)
                    || keyring_file.starts_with(&directory)
                {
                    return Err(StoreError::Invalid);
                }
                let root_bytes = if credential { read_systemd_file(&root_key_file)? }
                    else { read_secret_file(&root_key_file)? };
                if Zeroizing::new(root_bytes).len() != 32 {
                    return Err(StoreError::Invalid);
                }
                private_directory(&directory)?;
                private_directory(keyring_file.parent().ok_or(StoreError::Invalid)?)?;
                Backend::File {
                    namespace,
                    directory,
                    root: if credential { Root::Credential(root_key_file) } else { Root::File(root_key_file) },
                    keyring: keyring_file,
                }
            }
            Config::HardwareFile {
                namespace,
                directory,
                keyring_file,
                hardware,
            } => {
                if !valid_name(&namespace)
                    || !keyring_file.is_absolute()
                    || keyring_file.starts_with(&directory)
                    || hardware.wrapped_root_file == keyring_file
                    || hardware.wrapped_root_file.starts_with(&directory)
                {
                    return Err(StoreError::Invalid);
                }
                private_directory(&directory)?;
                private_directory(keyring_file.parent().ok_or(StoreError::Invalid)?)?;
                hardware.validate()?;
                Backend::File {
                    namespace,
                    directory,
                    root: Root::Hardware(hardware),
                    keyring: keyring_file,
                }
            }
            Config::LinuxSecretService { service } => {
                service.validate()?;
                Backend::SecretService(service)
            }
            Config::AzureKeyVault { vault } => {
                vault.validate()?;
                Backend::Azure(vault)
            }
            Config::HashicorpVault { vault } => {
                vault.validate()?;
                Backend::Vault(vault)
            }
            Config::MacosKeychain { service } => {
                if !valid_name(&service) {
                    return Err(StoreError::Invalid);
                }
                #[cfg(not(target_os = "macos"))]
                return Err(StoreError::Unavailable);
                #[cfg(target_os = "macos")]
                Backend::Keychain { service }
            }
            Config::SystemdCredentials { directory } => {
                let directory = directory
                    .or_else(|| std::env::var_os("CREDENTIALS_DIRECTORY").map(PathBuf::from))
                    .ok_or(StoreError::Invalid)?;
                if !directory.is_absolute() || !directory.is_dir() {
                    return Err(StoreError::Invalid);
                }
                Backend::Credentials { directory }
            }
        };
        Ok(Self { backend, lifecycle })
    }

    /// Provision a new hardware-wrapped root key without replacing an existing one.
    pub fn initialize_hardware(config: &Path) -> Result<(), StoreError> {
        Self::open(config)?;
        let bytes = std::fs::read(config).map_err(|_| StoreError::Unavailable)?;
        let mut value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| StoreError::Invalid)?;
        value
            .as_object_mut()
            .ok_or(StoreError::Invalid)?
            .remove("lifecycle");
        match serde_json::from_value::<Config>(value).map_err(|_| StoreError::Invalid)? {
            Config::HardwareFile {
                hardware,
                keyring_file,
                ..
            } => {
                if keyring_exists(&keyring_file)? {
                    return Err(StoreError::Exists);
                }
                hardware.initialize()
            }
            _ => Err(StoreError::Unsupported),
        }
    }

    /// Open the configuration named by PRODUCT_OS_SECRET_STORE_CONFIG if set.
    pub fn from_env() -> Result<Option<Self>, StoreError> {
        std::env::var_os("PRODUCT_OS_SECRET_STORE_CONFIG")
            .map(|path| Self::open(Path::new(&path)))
            .transpose()
    }

    fn file_lock(keyring: &Path) -> Result<File, StoreError> {
        let path = keyring.with_extension("secret-store.lock");
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path).map_err(|_| StoreError::Unavailable)?;
        file.lock_exclusive().map_err(|_| StoreError::Unavailable)?;
        Ok(file)
    }

    /// Retrieve a named secret.
    fn raw_get(&self, name: &str) -> Result<Secret, StoreError> {
        if !valid_name(name) {
            return Err(StoreError::Invalid);
        }
        match &self.backend {
            Backend::File {
                namespace,
                directory,
                root,
                keyring,
            } => {
                let _lock = Self::file_lock(keyring)?;
                let bytes = read_secret_file(&directory.join(format!("{name}.json")))?;
                if !keyring_exists(keyring)? {
                    return Err(StoreError::Unavailable);
                }
                let envelope: Envelope =
                    serde_json::from_slice(&bytes).map_err(|_| StoreError::Invalid)?;
                let manager = root.manager(keyring)?;
                let value =
                    futures_executor::block_on(manager.decrypt(context(namespace, name), envelope))
                        .map_err(|_| StoreError::Unavailable)?;
                Ok(Secret::new(value))
            }
            #[cfg(target_os = "macos")]
            Backend::Keychain { service } => {
                #[cfg(target_os = "macos")]
                {
                    security_framework::passwords::get_generic_password(service, name)
                        .map(Secret::new)
                        .map_err(|e| {
                            if e.code() == -25300 {
                                StoreError::NotFound
                            } else {
                                StoreError::Unavailable
                            }
                        })
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = service;
                    Err(StoreError::Unavailable)
                }
            }
            Backend::SecretService(service) => service.get(name),
            Backend::Vault(vault) => vault.get(name),
            Backend::Azure(vault) => vault.get(name),
            Backend::Credentials { directory } => {
                // systemd supplies read-only credential files.
                read_systemd_file(&directory.join(name)).map(Secret::new)
            }
        }
    }

    /// Store a secret, replacing an existing value.
    fn raw_put(&self, name: &str, secret: &Secret) -> Result<(), StoreError> {
        self.write_secret(name, secret, true)
    }

    /// Store a secret only if its name does not already exist.
    fn raw_put_new(&self, name: &str, secret: &Secret) -> Result<(), StoreError> {
        self.write_secret(name, secret, false)
    }

    fn write_secret(&self, name: &str, secret: &Secret, replace: bool) -> Result<(), StoreError> {
        if !valid_name(name) || secret.expose().len() > 1024 * 1024 {
            return Err(StoreError::Invalid);
        }
        match &self.backend {
            Backend::File {
                namespace,
                directory,
                root,
                keyring,
            } => {
                let _lock = Self::file_lock(keyring)?;
                if !replace {
                    match fs::symlink_metadata(directory.join(format!("{name}.json"))) {
                        Ok(_) => return Err(StoreError::Exists),
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                        Err(_) => return Err(StoreError::Unavailable),
                    }
                }
                if !keyring_exists(keyring)? {
                    for entry in fs::read_dir(directory).map_err(|_| StoreError::Unavailable)? {
                        let entry = entry.map_err(|_| StoreError::Unavailable)?;
                        if entry
                            .path()
                            .extension()
                            .is_some_and(|extension| extension == "json")
                        {
                            return Err(StoreError::Unavailable);
                        }
                    }
                }
                let manager = root.manager(keyring)?;
                let envelope = futures_executor::block_on(
                    manager.encrypt(context(namespace, name), secret.expose().to_vec()),
                )
                .map_err(|_| StoreError::Unavailable)?;
                if let Some(parent) = keyring.parent() {
                    File::open(parent)
                        .and_then(|f| f.sync_all())
                        .map_err(|_| StoreError::Unavailable)?;
                }
                let bytes = serde_json::to_vec(&envelope).map_err(|_| StoreError::Unavailable)?;
                let mut temp = tempfile::NamedTempFile::new_in(directory)
                    .map_err(|_| StoreError::Unavailable)?;
                temp.write_all(&bytes)
                    .and_then(|_| temp.as_file().sync_all())
                    .map_err(|_| StoreError::Unavailable)?;
                let destination = directory.join(format!("{name}.json"));
                if replace {
                    temp.persist(destination)
                        .map_err(|_| StoreError::Unavailable)?;
                } else {
                    temp.persist_noclobber(destination).map_err(|error| {
                        if error.error.kind() == io::ErrorKind::AlreadyExists {
                            StoreError::Exists
                        } else {
                            StoreError::Unavailable
                        }
                    })?;
                }
                File::open(directory)
                    .and_then(|f| f.sync_all())
                    .map_err(|_| StoreError::Unavailable)
            }
            #[cfg(target_os = "macos")]
            Backend::Keychain { service } => {
                #[cfg(target_os = "macos")]
                {
                    if replace {
                        security_framework::passwords::set_generic_password(
                            service,
                            name,
                            secret.expose(),
                        )
                        .map_err(|_| StoreError::Unavailable)
                    } else {
                        use core_foundation::data::CFData;
                        use security_framework::item::{ItemAddOptions, ItemAddValue, ItemClass};
                        let value = ItemAddValue::Data {
                            class: ItemClass::generic_password(),
                            data: CFData::from_buffer(secret.expose()),
                        };
                        ItemAddOptions::new(value)
                            .set_service(service)
                            .set_account_name(name)
                            .add()
                            .map_err(|error| {
                                if error.code() == -25299 {
                                    StoreError::Exists
                                } else {
                                    StoreError::Unavailable
                                }
                            })
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = service;
                    Err(StoreError::Unavailable)
                }
            }
            Backend::SecretService(service) => service.put(name, secret, replace),
            Backend::Vault(vault) => vault.put(name, secret, replace),
            Backend::Azure(vault) => vault.put(name, secret, replace),
            Backend::Credentials { .. } => Err(StoreError::ReadOnly),
        }
    }

    /// Remove a named secret. This is irreversible for providers without backups.
    fn raw_delete(&self, name: &str) -> Result<(), StoreError> {
        if !valid_name(name) {
            return Err(StoreError::Invalid);
        }
        match &self.backend {
            Backend::File {
                directory, keyring, ..
            } => {
                let _lock = Self::file_lock(keyring)?;
                fs::remove_file(directory.join(format!("{name}.json"))).map_err(|e| {
                    if e.kind() == io::ErrorKind::NotFound {
                        StoreError::NotFound
                    } else {
                        StoreError::Unavailable
                    }
                })?;
                File::open(directory)
                    .and_then(|f| f.sync_all())
                    .map_err(|_| StoreError::Unavailable)
            }
            #[cfg(target_os = "macos")]
            Backend::Keychain { service } => {
                #[cfg(target_os = "macos")]
                {
                    security_framework::passwords::delete_generic_password(service, name).map_err(
                        |e| {
                            if e.code() == -25300 {
                                StoreError::NotFound
                            } else {
                                StoreError::Unavailable
                            }
                        },
                    )
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = service;
                    Err(StoreError::Unavailable)
                }
            }
            Backend::SecretService(service) => service.delete(name),
            Backend::Vault(vault) => vault.delete(name),
            Backend::Azure(vault) => vault.delete(name),
            Backend::Credentials { .. } => Err(StoreError::ReadOnly),
        }
    }
}
