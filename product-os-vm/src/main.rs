#![forbid(unsafe_code)]
#![deny(missing_docs)]

//! A small launcher for Product OS Relay isolated workloads.
//!
//! The launcher deliberately does not edit host routing. Docker (or another
//! OCI runtime) supplies an isolated Linux network namespace. The
//! `relay-workload` owns that namespace and routes its traffic through
//! the authenticated mobile relay. A workload is therefore the policy
//! boundary, rather than a host-process heuristic.

use product_os_vm::{
    VmAttachAction, VmAttachGrant as SignedVmAttachGrant, VmAttachGrantValidation,
};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{Error, ErrorKind};
use std::io::{Read, Write};
#[cfg(all(test, unix))]
use std::os::unix::fs::FileTypeExt;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Mutex;

/// Fixed-socket bridge for the opt-in loopback-only visual Chromium fixture.
#[cfg(all(feature = "visual-chrome", unix))]
mod visual_console;

/// Validated, non-secret VM relay configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Configuration {
    socks5_proxy: String,
    proxy_bypass: String,
    gateway_bypass: String,
}

impl Configuration {
    fn from_environment() -> Result<Self, Error> {
        let socks5_proxy = required("PRODUCT_OS_VM_SOCKS5_PROXY")?;
        let proxy_bypass = required("PRODUCT_OS_VM_PROXY_BYPASS")?;
        let gateway_bypass = required("PRODUCT_OS_VM_GATEWAY_BYPASS")?;

        if !valid_socks5_proxy(&socks5_proxy) {
            return Err(invalid(
                "PRODUCT_OS_VM_SOCKS5_PROXY must be an authenticated socks5:// URL",
            ));
        }
        if !valid_cidr_or_address(&proxy_bypass) {
            return Err(invalid(
                "PRODUCT_OS_VM_PROXY_BYPASS must be the SOCKS endpoint IP address or CIDR, not a hostname",
            ));
        }
        if !valid_cidr_or_address(&gateway_bypass) {
            return Err(invalid(
                "PRODUCT_OS_VM_GATEWAY_BYPASS must be an IP address or CIDR, not a hostname",
            ));
        }
        Ok(Self {
            socks5_proxy,
            proxy_bypass,
            gateway_bypass,
        })
    }

    fn plan(&self) -> String {
        format!(
            "Product OS VM plan\n  boundary: relay-workload Linux workload namespace\n  workload: configured command only\n  SOCKS transport: configured host-owned endpoint\n  SOCKS endpoint bypass: {}\n  gateway bypass: {}\n  transport: all workload TCP + UDP/DNS/QUIC via authenticated SOCKS5 and tun2proxy\n  OAuth, enrollment, CA, and participant identity: owned by the host relay agent\n  host routing: unchanged\n  non-workload containers: remain on their normal OCI runtime network\n",
            self.proxy_bypass, self.gateway_bypass
        )
    }
}

/// One runtime that Product OS VM can safely control through a registered
/// workload definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VmRuntime {
    Oci,
    Utm,
}

impl VmRuntime {
    fn parse(value: &str) -> Result<Self, Error> {
        match value {
            "oci" => Ok(Self::Oci),
            "utm" => Ok(Self::Utm),
            _ => Err(invalid("VM runtime must be `oci` or `utm`")),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Oci => "oci",
            Self::Utm => "utm",
        }
    }
}

/// The durable lifecycle state of a registered VM workload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VmLifecycle {
    Stopped,
    Running,
    Suspended,
}

/// Lifecycle state for one isolated, host-managed Mission workload.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum MissionWorkloadLifecycle {
    Running,
    Frozen,
    Saved,
    Removed,
}

/// A host-owned record for an isolated Mission workload. The record is not
/// agent-provided and contains no model, relay, or daemon credentials.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct MissionWorkloadRecord {
    id: String,
    template: String,
    workspace: String,
    runtime: String,
    container_name: String,
    lifecycle: MissionWorkloadLifecycle,
    #[serde(default)]
    saved_image: Option<String>,
}

/// A fixed host-approved workload image. Mission requests select an ID from
/// this file; they never submit an image, command, privilege, or environment.
#[derive(Debug, Clone, Deserialize)]
struct MissionWorkloadTemplate {
    image: String,
    #[serde(default)]
    entrypoint: Option<String>,
    #[serde(default)]
    command: Vec<String>,
    #[serde(default)]
    workdir: Option<String>,
    #[serde(default)]
    environment: std::collections::BTreeMap<String, String>,
}

/// One file containing the approved templates keyed by template ID.
#[derive(Debug, Deserialize)]
struct MissionWorkloadTemplates {
    templates: std::collections::BTreeMap<String, MissionWorkloadTemplate>,
}

impl VmLifecycle {
    fn parse(value: &str) -> Result<Self, Error> {
        match value {
            "stopped" => Ok(Self::Stopped),
            "running" => Ok(Self::Running),
            "suspended" => Ok(Self::Suspended),
            _ => Err(invalid("VM record has an unknown lifecycle state")),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Running => "running",
            Self::Suspended => "suspended",
        }
    }
}

/// A host-owned VM registration. The record intentionally contains neither a
/// workload command nor relay credentials; those remain fixed by the selected
/// runtime adapter and host environment.
#[derive(Debug, Clone, PartialEq, Eq)]
struct VmRecord {
    id: String,
    runtime: VmRuntime,
    lifecycle: VmLifecycle,
    utm_identifier: Option<String>,
}

impl VmRecord {
    fn encode(&self) -> String {
        let target = self.utm_identifier.as_deref().unwrap_or_default();
        format!(
            "version=1\nid={}\nruntime={}\nlifecycle={}\nutm_identifier={}\n",
            self.id,
            self.runtime.as_str(),
            self.lifecycle.as_str(),
            target
        )
    }

    fn decode(value: &str) -> Result<Self, Error> {
        let mut fields = std::collections::BTreeMap::new();
        for line in value.lines() {
            let Some((name, value)) = line.split_once('=') else {
                return Err(invalid("VM record is malformed"));
            };
            if fields.insert(name, value).is_some() {
                return Err(invalid("VM record contains duplicate fields"));
            }
        }
        if fields.get("version") != Some(&"1") {
            return Err(invalid("VM record has an unsupported version"));
        }
        let id = fields
            .get("id")
            .ok_or_else(|| invalid("VM record is missing an ID"))?
            .to_string();
        validate_vm_id(&id)?;
        let runtime = VmRuntime::parse(
            fields
                .get("runtime")
                .ok_or_else(|| invalid("VM record is missing a runtime"))?,
        )?;
        let lifecycle = VmLifecycle::parse(
            fields
                .get("lifecycle")
                .ok_or_else(|| invalid("VM record is missing a lifecycle"))?,
        )?;
        let utm_identifier = fields
            .get("utm_identifier")
            .filter(|value| !value.is_empty())
            .map(|value| value.to_string());
        if runtime == VmRuntime::Utm && utm_identifier.is_none() {
            return Err(invalid(
                "UTM VM record is missing its registered guest identifier",
            ));
        }
        if runtime == VmRuntime::Oci && utm_identifier.is_some() {
            return Err(invalid(
                "OCI VM record must not contain a UTM guest identifier",
            ));
        }
        Ok(Self {
            id,
            runtime,
            lifecycle,
            utm_identifier,
        })
    }
}

/// An owner-only store for registered VM definitions and their last confirmed
/// lifecycle state. Each record is written through a same-directory temporary
/// file so a process interruption cannot leave a partial record behind.
struct VmRegistry {
    directory: PathBuf,
}

impl VmRegistry {
    fn open() -> Result<Self, Error> {
        let directory = if let Some(directory) = env::var_os("PRODUCT_OS_VM_STATE_DIR") {
            PathBuf::from(directory)
        } else {
            let home = env::var_os("HOME").ok_or_else(|| invalid("HOME is not set"))?;
            PathBuf::from(home).join(".product-os-vm").join("vms")
        };
        fs::create_dir_all(&directory)?;
        #[cfg(unix)]
        fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))?;
        Ok(Self { directory })
    }

    fn path_for(&self, id: &str) -> Result<PathBuf, Error> {
        validate_vm_id(id)?;
        Ok(self.directory.join(format!("{id}.record")))
    }

    fn load(&self, id: &str) -> Result<VmRecord, Error> {
        let record = fs::read_to_string(self.path_for(id)?).map_err(|error| {
            if error.kind() == ErrorKind::NotFound {
                invalid(&format!("VM `{id}` is not registered"))
            } else {
                error
            }
        })?;
        let record = VmRecord::decode(&record)?;
        if record.id != id {
            return Err(invalid("VM record ID does not match its filename"));
        }
        Ok(record)
    }

    fn create(&self, record: &VmRecord) -> Result<(), Error> {
        let path = self.path_for(&record.id)?;
        if path.exists() {
            return Err(invalid(&format!(
                "VM `{}` is already registered",
                record.id
            )));
        }
        self.write(record)
    }

    fn save(&self, record: &VmRecord) -> Result<(), Error> {
        self.path_for(&record.id)?;
        self.write(record)
    }

    fn write(&self, record: &VmRecord) -> Result<(), Error> {
        let path = self.path_for(&record.id)?;
        let temporary = self.directory.join(format!(
            ".{}.{}-{}.tmp",
            record.id,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| Error::other("system clock is before the Unix epoch"))?
                .as_nanos()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&temporary)?;
        file.write_all(record.encode().as_bytes())?;
        file.sync_all()?;
        fs::rename(temporary, path)?;
        Ok(())
    }

    fn consume_attach_grant(&self, grant_id: &str) -> Result<bool, Error> {
        validate_grant_id(grant_id)?;
        // A per-grant marker is the admission primitive. `create_new` is
        // atomic across host processes, unlike read/append/rewrite of the
        // audit journal below. Keep the marker permanently: grants are short
        // lived and their IDs are deliberately single-use.
        let marker = self
            .directory
            .join(format!(".attach-grant-{grant_id}.used"));
        let mut marker_options = OpenOptions::new();
        marker_options.write(true).create_new(true);
        #[cfg(unix)]
        marker_options.mode(0o600);
        match marker_options.open(marker) {
            Ok(marker) => marker.sync_all()?,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => return Ok(false),
            Err(error) => return Err(error),
        }

        // This journal is for operator inspection only. The marker above is
        // authoritative even if a process is interrupted before this write.
        let path = self.directory.join("consumed-attach-grants");
        let existing = match fs::read_to_string(&path) {
            Ok(existing) => existing,
            Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        if existing.lines().any(|line| line == grant_id) {
            return Ok(false);
        }
        let temporary = self.directory.join(format!(
            ".consumed-attach-grants.{}-{}.tmp",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| Error::other("system clock is before the Unix epoch"))?
                .as_nanos()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&temporary)?;
        file.write_all(existing.as_bytes())?;
        writeln!(file, "{grant_id}")?;
        file.sync_all()?;
        fs::rename(temporary, path)?;
        Ok(true)
    }
}

/// Durable host-side journal for Mission-owned isolated workloads. Retaining a
/// removed/saved record is intentional: it is the operator receipt for a
/// teardown request and allows the daemon to show what happened after restart.
struct MissionWorkloadStore {
    directory: PathBuf,
}

impl MissionWorkloadStore {
    fn open() -> Result<Self, Error> {
        let directory = if let Some(directory) = env::var_os("PRODUCT_OS_VM_STATE_DIR") {
            PathBuf::from(directory).join("missions")
        } else {
            let home = env::var_os("HOME").ok_or_else(|| invalid("HOME is not set"))?;
            PathBuf::from(home).join(".product-os-vm").join("missions")
        };
        fs::create_dir_all(&directory)?;
        #[cfg(unix)]
        fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))?;
        Ok(Self { directory })
    }

    fn path_for(&self, id: &str) -> Result<PathBuf, Error> {
        validate_vm_id(id)?;
        Ok(self.directory.join(format!("{id}.json")))
    }

    fn load(&self, id: &str) -> Result<MissionWorkloadRecord, Error> {
        let bytes = fs::read(self.path_for(id)?).map_err(|error| {
            if error.kind() == ErrorKind::NotFound {
                invalid(&format!("Mission workload `{id}` is not registered"))
            } else {
                error
            }
        })?;
        let record = serde_json::from_slice::<MissionWorkloadRecord>(&bytes)
            .map_err(|_| invalid("Mission workload record is malformed"))?;
        validate_vm_id(&record.id)?;
        if record.id != id {
            return Err(invalid("Mission workload ID does not match its record"));
        }
        Ok(record)
    }

    fn create(&self, record: &MissionWorkloadRecord) -> Result<(), Error> {
        let path = self.path_for(&record.id)?;
        if path.exists() {
            return Err(invalid(&format!(
                "Mission workload `{}` is already registered",
                record.id
            )));
        }
        self.write(record)
    }

    fn save(&self, record: &MissionWorkloadRecord) -> Result<(), Error> {
        self.path_for(&record.id)?;
        self.write(record)
    }

    fn write(&self, record: &MissionWorkloadRecord) -> Result<(), Error> {
        let bytes = serde_json::to_vec(record)
            .map_err(|_| Error::other("could not encode Mission workload record"))?;
        let path = self.path_for(&record.id)?;
        let temporary = self.directory.join(format!(
            ".{}.{}-{}.tmp",
            record.id,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| Error::other("system clock is before the Unix epoch"))?
                .as_nanos()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(temporary, path)?;
        Ok(())
    }
}

fn validate_vm_id(id: &str) -> Result<(), Error> {
    let valid = !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    valid
        .then_some(())
        .ok_or_else(|| invalid("VM ID must be 1-64 ASCII letters, digits, hyphens, or underscores"))
}

/// Verified, short-lived authority to attach one enrolled device to one
/// pre-registered workload. The signature format is intentionally outside
/// this crate: gateway deployments provide an implementation of
/// [`VmAttachGrantVerifier`] backed by their existing signing key/JWKS.
#[derive(Debug, Clone, PartialEq, Eq)]
struct VmAttachGrant {
    id: String,
    vm_id: String,
    device_id: String,
    expires_at_unix_seconds: u64,
    actions: Vec<String>,
}

/// Verifies and decodes a gateway-signed VM attachment grant.
trait VmAttachGrantVerifier: Send + Sync {
    fn verify(&self, encoded_grant: &str) -> Result<VmAttachGrant, Error>;
}

/// Bridges the relay-wide signed VM grant contract into the host attachment
/// service. The service still validates the peer-authenticated device identity
/// before it accepts the resulting claims.
struct SignedVmAttachGrantVerifier<V> {
    verifier: V,
    issuer: String,
    audience: String,
}

impl<V> SignedVmAttachGrantVerifier<V> {
    fn new(verifier: V, issuer: String, audience: String) -> Result<Self, Error> {
        validate_grant_id(&issuer)?;
        validate_grant_id(&audience)?;
        Ok(Self {
            verifier,
            issuer,
            audience,
        })
    }
}

trait SignedVmAttachGrantDecoder: Send + Sync {
    fn verify(&self, encoded_grant: &str) -> Result<SignedVmAttachGrant, Error>;
}

impl<V: SignedVmAttachGrantDecoder> VmAttachGrantVerifier for SignedVmAttachGrantVerifier<V> {
    fn verify(&self, encoded_grant: &str) -> Result<VmAttachGrant, Error> {
        let grant = self
            .verifier
            .verify(encoded_grant)
            .map_err(|_| invalid("VM attach grant signature is invalid"))?;
        grant
            .validate(&VmAttachGrantValidation {
                issuer: &self.issuer,
                audience: &self.audience,
                vm_id: &grant.vm_id,
                device_id: &grant.device_id,
                now_unix_seconds: now_unix_seconds()?,
                clock_skew_seconds: 30,
            })
            .map_err(|_| invalid("VM attach grant claims are invalid"))?;
        Ok(VmAttachGrant {
            id: grant.grant_id,
            vm_id: grant.vm_id,
            device_id: grant.device_id,
            expires_at_unix_seconds: grant.expires_at_unix_seconds,
            actions: grant
                .actions
                .into_iter()
                .map(|action| match action {
                    VmAttachAction::Attach => "attach".to_owned(),
                    VmAttachAction::Observe => "observe".to_owned(),
                    VmAttachAction::Input => "input".to_owned(),
                })
                .collect(),
        })
    }
}

/// Pinned ML-DSA-65 verifier used by the local VM admission service.
///
/// The public key, expected `kid`, issuer, and audience are host-owned
/// deployment configuration. The signed claims are then bound to the local
/// registry and authenticated device by [`VmAttachService`].
struct MlDsa65VmAttachGrantVerifier {
    key_id: String,
    public_key: Vec<u8>,
}

impl MlDsa65VmAttachGrantVerifier {
    fn from_environment() -> Result<Self, Error> {
        let key_id = required("PRODUCT_OS_VM_ATTACH_KEY_ID")?;
        validate_grant_id(&key_id)?;
        let key_path = env::var_os("PRODUCT_OS_VM_ATTACH_PUBLIC_KEY_FILE")
            .map(PathBuf::from)
            .ok_or_else(|| invalid("set PRODUCT_OS_VM_ATTACH_PUBLIC_KEY_FILE"))?;
        let metadata = fs::metadata(&key_path)
            .map_err(|_| invalid("VM attachment verification key is unavailable"))?;
        if !metadata.is_file() {
            return Err(invalid("VM attachment verification key is invalid"));
        }
        #[cfg(unix)]
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(invalid("VM attachment verification key must be owner-only"));
        }
        let public_key = fs::read(&key_path)
            .map_err(|_| invalid("VM attachment verification key is unavailable"))?;
        if public_key.len() != 1952 {
            return Err(invalid(
                "VM attachment ML-DSA-65 verification key is invalid",
            ));
        }
        Ok(Self { key_id, public_key })
    }
}

impl SignedVmAttachGrantDecoder for MlDsa65VmAttachGrantVerifier {
    fn verify(&self, encoded_grant: &str) -> Result<SignedVmAttachGrant, Error> {
        let now = now_unix_seconds()? as i64;
        product_os_security::quantum_jwt::verify(
            encoded_grant,
            &self.public_key,
            Some(&self.key_id),
            now,
        )
        .map_err(|_| invalid("VM attachment grant signature is invalid"))
    }
}

/// Credential-free result of an accepted VM attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
struct VmAttachment {
    vm_id: String,
    device_id: String,
    session_id: String,
    input_enabled: bool,
}

/// A constrained human-input event accepted by a host VM console adapter.
///
/// This intentionally mirrors HID semantics rather than accepting a terminal
/// command line or opaque network payload. A runtime adapter maps it only to
/// the display/input endpoint fixed in the registered workload definition.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum VmConsoleInput {
    Key { usage_id: u16, pressed: bool },
    PointerMove { x: u16, y: u16 },
    PointerButton { button: u8, pressed: bool },
}

#[cfg(test)]
impl VmConsoleInput {
    fn validate(&self) -> Result<(), Error> {
        match self {
            Self::Key { usage_id: 0, .. } => Err(invalid("VM keyboard usage is invalid")),
            Self::PointerButton { button, .. } if !(1..=8).contains(button) => {
                Err(invalid("VM pointer button is invalid"))
            }
            _ => Ok(()),
        }
    }
}

/// One bounded encoded display frame produced by a fixed VM console adapter.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct VmConsoleDisplayFrame {
    sequence: u64,
    encoding: String,
    key_frame: bool,
    bytes: Vec<u8>,
}

#[cfg(test)]
impl VmConsoleDisplayFrame {
    fn validate(&self, maximum_bytes: usize) -> Result<(), Error> {
        if !matches!(self.encoding.as_str(), "jpeg" | "h264-avcc")
            || self.bytes.is_empty()
            || self.bytes.len() > maximum_bytes
        {
            return Err(invalid("VM display frame is invalid"));
        }
        Ok(())
    }
}

/// Runtime-specific, constrained console connection for one accepted VM
/// attachment. It must not create arbitrary host processes or socket targets.
#[cfg(test)]
trait VmConsoleSession {
    /// Delivers one ordered HID-style event to the fixed console endpoint.
    fn send_input(&mut self, sequence: u64, input: VmConsoleInput) -> Result<(), Error>;

    /// Returns at most one encoded display frame up to the requested bound.
    fn poll_display_frame(
        &mut self,
        maximum_bytes: usize,
    ) -> Result<Option<VmConsoleDisplayFrame>, Error>;

    /// Closes the fixed console connection.
    fn close(&mut self) -> Result<(), Error>;
}

/// Opens a console only for the already validated registered VM attachment.
/// The implementation selects its own runtime endpoint; it never receives a
/// hostname, port, command, image, or arbitrary guest path from mobile input.
#[cfg(test)]
trait VmConsoleSessionFactory {
    /// Concrete constrained console session type.
    type Session: VmConsoleSession;

    /// Opens the fixed console endpoint selected by the host runtime adapter.
    fn open(&self, attachment: &VmAttachment) -> Result<Self::Session, Error>;
}

/// Host-owned local socket factory for a VM console adapter.
///
/// The directory is deployment configuration, never a mobile-supplied value.
/// Each registered VM maps to exactly one `<vm-id>.sock` endpoint in that
/// directory. A local relay/console bridge is responsible for connecting that
/// endpoint to a runtime-specific UTM or OCI display service.
struct UnixVmConsoleSessionFactory {
    directory: PathBuf,
}

impl UnixVmConsoleSessionFactory {
    fn from_environment() -> Result<Self, Error> {
        let directory = env::var_os("PRODUCT_OS_VM_CONSOLE_SOCKET_DIR")
            .map(PathBuf::from)
            .ok_or_else(|| invalid("set PRODUCT_OS_VM_CONSOLE_SOCKET_DIR"))?;
        Self::new(directory)
    }

    fn new(directory: PathBuf) -> Result<Self, Error> {
        let metadata = fs::metadata(&directory).map_err(|error| {
            Error::new(
                error.kind(),
                format!("VM console socket directory is unavailable: {error}"),
            )
        })?;
        if !metadata.is_dir() {
            return Err(invalid("VM console socket directory is not a directory"));
        }
        #[cfg(unix)]
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(invalid("VM console socket directory must be owner-only"));
        }
        Ok(Self { directory })
    }

    #[cfg(test)]
    fn path_for(&self, vm_id: &str) -> Result<PathBuf, Error> {
        validate_vm_id(vm_id)?;
        Ok(self.directory.join(format!("{vm_id}.sock")))
    }
}

#[cfg(all(test, unix))]
impl VmConsoleSessionFactory for UnixVmConsoleSessionFactory {
    type Session = UnixVmConsoleSession;

    fn open(&self, attachment: &VmAttachment) -> Result<Self::Session, Error> {
        let path = self.path_for(&attachment.vm_id)?;
        let metadata = fs::symlink_metadata(&path).map_err(|error| {
            Error::new(
                error.kind(),
                format!("VM console socket is unavailable: {error}"),
            )
        })?;
        if !metadata.file_type().is_socket() {
            return Err(invalid("VM console endpoint is not a Unix socket"));
        }
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(invalid("VM console socket must be owner-only"));
        }
        let stream = UnixStream::connect(path)?;
        stream.set_nonblocking(true)?;
        Ok(UnixVmConsoleSession {
            stream,
            received: Vec::new(),
        })
    }
}

#[cfg(all(test, not(unix)))]
impl VmConsoleSessionFactory for UnixVmConsoleSessionFactory {
    type Session = UnsupportedVmConsoleSession;

    fn open(&self, _attachment: &VmAttachment) -> Result<Self::Session, Error> {
        Err(Error::new(
            ErrorKind::Unsupported,
            "Unix VM console sockets require a Unix host",
        ))
    }
}

/// Local fixed-endpoint VM console protocol over a host Unix socket.
///
/// Frames begin with a big-endian `u32` payload size followed by one type byte.
/// Types `1..=3` are HID input; type `16` is a host-to-phone encoded display
/// frame. The protocol has no command, destination, or credential field.
#[cfg(all(test, unix))]
struct UnixVmConsoleSession {
    stream: UnixStream,
    received: Vec<u8>,
}

#[cfg(all(test, unix))]
impl UnixVmConsoleSession {
    const MAXIMUM_FRAME_BYTES: usize = 1_048_576;

    fn write_frame(&mut self, kind: u8, payload: &[u8]) -> Result<(), Error> {
        let length = payload
            .len()
            .checked_add(1)
            .ok_or_else(|| invalid("VM console frame is too large"))?;
        if length > Self::MAXIMUM_FRAME_BYTES {
            return Err(invalid("VM console frame is too large"));
        }
        self.stream.write_all(&(length as u32).to_be_bytes())?;
        self.stream.write_all(&[kind])?;
        self.stream.write_all(payload)
    }

    fn fill_received(&mut self) -> Result<(), Error> {
        let mut buffer = [0_u8; 8192];
        loop {
            match self.stream.read(&mut buffer) {
                Ok(0) => return Ok(()),
                Ok(count) => self.received.extend_from_slice(&buffer[..count]),
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(()),
                Err(error) => return Err(error),
            }
        }
    }

    fn take_display_frame(
        &mut self,
        maximum_bytes: usize,
    ) -> Result<Option<VmConsoleDisplayFrame>, Error> {
        self.fill_received()?;
        if self.received.len() < 4 {
            return Ok(None);
        }
        let length =
            u32::from_be_bytes(self.received[..4].try_into().expect("four bytes")) as usize;
        if length == 0 || length > Self::MAXIMUM_FRAME_BYTES || self.received.len() < 4 + length {
            if length > Self::MAXIMUM_FRAME_BYTES {
                return Err(invalid("VM console received an oversized frame"));
            }
            return Ok(None);
        }
        let frame = self.received.drain(..4 + length).collect::<Vec<_>>();
        let kind = frame[4];
        if kind != 16 || length < 11 {
            return Err(invalid("VM console received an unexpected frame"));
        }
        let sequence = u64::from_be_bytes(frame[5..13].try_into().expect("display sequence"));
        let encoding = match frame[13] {
            1 => "jpeg",
            2 => "h264-avcc",
            _ => return Err(invalid("VM console display encoding is invalid")),
        };
        let key_frame = match frame[14] {
            0 => false,
            1 => true,
            _ => return Err(invalid("VM console key-frame flag is invalid")),
        };
        let display = VmConsoleDisplayFrame {
            sequence,
            encoding: encoding.to_owned(),
            key_frame,
            bytes: frame[15..].to_vec(),
        };
        display.validate(maximum_bytes)?;
        Ok(Some(display))
    }
}

#[cfg(all(test, unix))]
impl VmConsoleSession for UnixVmConsoleSession {
    fn send_input(&mut self, sequence: u64, input: VmConsoleInput) -> Result<(), Error> {
        input.validate()?;
        let mut payload = sequence.to_be_bytes().to_vec();
        match input {
            VmConsoleInput::Key { usage_id, pressed } => {
                payload.extend_from_slice(&usage_id.to_be_bytes());
                payload.push(u8::from(pressed));
                self.write_frame(1, &payload)
            }
            VmConsoleInput::PointerMove { x, y } => {
                payload.extend_from_slice(&x.to_be_bytes());
                payload.extend_from_slice(&y.to_be_bytes());
                self.write_frame(2, &payload)
            }
            VmConsoleInput::PointerButton { button, pressed } => {
                payload.push(button);
                payload.push(u8::from(pressed));
                self.write_frame(3, &payload)
            }
        }
    }

    fn poll_display_frame(
        &mut self,
        maximum_bytes: usize,
    ) -> Result<Option<VmConsoleDisplayFrame>, Error> {
        if maximum_bytes == 0 || maximum_bytes > Self::MAXIMUM_FRAME_BYTES {
            return Err(invalid("VM display frame limit is invalid"));
        }
        self.take_display_frame(maximum_bytes)
    }

    fn close(&mut self) -> Result<(), Error> {
        self.stream.shutdown(std::net::Shutdown::Both)
    }
}

#[cfg(all(test, not(unix)))]
struct UnsupportedVmConsoleSession;

#[cfg(all(test, not(unix)))]
impl VmConsoleSession for UnsupportedVmConsoleSession {
    fn send_input(&mut self, _sequence: u64, _input: VmConsoleInput) -> Result<(), Error> {
        Err(Error::new(
            ErrorKind::Unsupported,
            "Unix VM console unavailable",
        ))
    }

    fn poll_display_frame(
        &mut self,
        _maximum_bytes: usize,
    ) -> Result<Option<VmConsoleDisplayFrame>, Error> {
        Err(Error::new(
            ErrorKind::Unsupported,
            "Unix VM console unavailable",
        ))
    }

    fn close(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

/// Couples signed-grant admission to creation of a constrained console. Relay
/// or mTLS adapters call this type after deriving the peer device identity;
/// they cannot obtain a console session from a grant that is invalid, expired,
/// cross-device, replayed, or bound to a stopped VM.
#[cfg(test)]
struct VmConsoleAttachmentGateway<V, F> {
    attach_service: VmAttachService<V>,
    session_factory: F,
}

#[cfg(test)]
impl<V: VmAttachGrantVerifier, F: VmConsoleSessionFactory> VmConsoleAttachmentGateway<V, F> {
    fn new(attach_service: VmAttachService<V>, session_factory: F) -> Self {
        Self {
            attach_service,
            session_factory,
        }
    }

    fn open(
        &self,
        encoded_grant: &str,
        authenticated_device_id: &str,
        now_unix_seconds: u64,
    ) -> Result<(VmAttachment, F::Session), Error> {
        let attachment =
            self.attach_service
                .attach(encoded_grant, authenticated_device_id, now_unix_seconds)?;
        let session = self.session_factory.open(&attachment)?;
        Ok((attachment, session))
    }
}

/// Enforces the host-side attachment policy before any interactive stream is
/// opened. It is deliberately independent of a transport: Relay/QUIC/WebSocket
/// adapters must call this service before they create a session.
struct VmAttachService<V> {
    registry: VmRegistry,
    verifier: V,
    consumed_in_process: Mutex<std::collections::HashSet<String>>,
}

impl<V: VmAttachGrantVerifier> VmAttachService<V> {
    fn new(registry: VmRegistry, verifier: V) -> Self {
        Self {
            registry,
            verifier,
            consumed_in_process: Mutex::new(std::collections::HashSet::new()),
        }
    }

    fn attach(
        &self,
        encoded_grant: &str,
        authenticated_device_id: &str,
        now_unix_seconds: u64,
    ) -> Result<VmAttachment, Error> {
        if encoded_grant.is_empty()
            || encoded_grant.len() > 16 * 1024
            || encoded_grant.contains(['\n', '\r', '\0'])
        {
            return Err(invalid("VM attach grant is malformed"));
        }
        let grant = self.verifier.verify(encoded_grant)?;
        validate_grant_id(&grant.id)?;
        validate_vm_id(&grant.vm_id)?;
        if grant.device_id.is_empty()
            || grant.device_id.len() > 255
            || grant.device_id.contains(['\n', '\r', '\0'])
        {
            return Err(invalid("VM attach grant has an invalid device identity"));
        }
        if grant.device_id != authenticated_device_id {
            return Err(invalid(
                "VM attach grant is not bound to the authenticated device",
            ));
        }
        if grant.expires_at_unix_seconds <= now_unix_seconds {
            return Err(invalid("VM attach grant has expired"));
        }
        if !grant.actions.iter().any(|action| action == "attach") {
            return Err(invalid("VM attach grant does not permit attachment"));
        }
        let record = self.registry.load(&grant.vm_id)?;
        if record.lifecycle != VmLifecycle::Running {
            return Err(invalid("VM is not running"));
        }
        let mut consumed = self
            .consumed_in_process
            .lock()
            .map_err(|_| Error::other("VM attach replay state is unavailable"))?;
        if consumed.contains(&grant.id) || !self.registry.consume_attach_grant(&grant.id)? {
            return Err(invalid("VM attach grant has already been consumed"));
        }
        consumed.insert(grant.id.clone());
        Ok(VmAttachment {
            vm_id: grant.vm_id,
            device_id: grant.device_id,
            session_id: grant.id,
            input_enabled: grant.actions.iter().any(|action| action == "input"),
        })
    }
}

fn validate_grant_id(id: &str) -> Result<(), Error> {
    let valid = !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    valid
        .then_some(())
        .ok_or_else(|| invalid("VM attach grant ID is invalid"))
}

fn now_unix_seconds() -> Result<u64, Error> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|_| Error::other("system clock is before the Unix epoch"))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("product-os-vm: {error}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<(), Error> {
    let mut arguments = env::args().skip(1);
    let command = arguments.next().unwrap_or_else(|| "plan".to_owned());
    match command.as_str() {
        "plan" => {
            let configuration = Configuration::from_environment()?;
            print!("{}", configuration.plan());
            Ok(())
        }
        "build" | "up" | "down" | "logs" | "status" => run_compose(&command, compose_path()),
        "utm-status" => utm_status(),
        "utm-doctor" => utm_doctor(),
        "utm-start" => utm_start(),
        "vm-register" => vm_register(&mut arguments),
        "vm-status" => vm_status(&mut arguments),
        "vm-start" => vm_start(&mut arguments),
        "vm-stop" => vm_stop(&mut arguments),
        "vm-suspend" => vm_suspend(&mut arguments),
        "vm-control-serve" => vm_control_serve(&mut arguments),
        "vm-attach-admission-serve" => vm_attach_admission_serve(&mut arguments),
        "vm-console-doctor" => vm_console_doctor(&mut arguments),
        "runtime-probe" => runtime_probe(&mut arguments),
        "mission-provision" => mission_provision(&mut arguments),
        "mission-status" => mission_status(&mut arguments),
        "mission-freeze" => mission_freeze(&mut arguments),
        "mission-resume" => mission_resume(&mut arguments),
        "mission-save" => mission_save(&mut arguments),
        "mission-teardown" => mission_teardown(&mut arguments),
        "mission-exec" => mission_exec(&mut arguments),
        #[cfg(all(feature = "visual-chrome", unix))]
        "visual-console-serve" => visual_console::serve(&mut arguments),
        #[cfg(feature = "visual-chrome")]
        "visual-build" => run_compose("build", visual_chrome_compose_path()),
        #[cfg(feature = "visual-chrome")]
        "visual-up" => run_visual_chrome("up"),
        #[cfg(feature = "visual-chrome")]
        "visual-down" => run_visual_chrome("down"),
        #[cfg(feature = "visual-chrome")]
        "visual-logs" => run_visual_chrome("logs"),
        #[cfg(feature = "visual-chrome")]
        "visual-status" => run_visual_chrome("status"),
        "doctor" => doctor(),
        "help" | "--help" | "-h" => {
            print_usage();
            Ok(())
        }
        _ => Err(invalid(
            "use one of: plan, up, down, logs, status, runtime-probe, mission-provision, mission-status, mission-freeze, mission-resume, mission-save, mission-teardown, mission-exec, utm-status, utm-doctor, utm-start, vm-register, vm-status, vm-start, vm-stop, vm-suspend, vm-control-serve, vm-attach-admission-serve, vm-console-doctor",
        )),
    }
}

/// Stable, credential-free host capability report used by an external mission
/// control plane. This probes only local OCI clients; it never starts a
/// workload or reads relay configuration.
fn runtime_probe(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
    let preference = arguments.next().unwrap_or_else(|| "auto".to_owned());
    no_extra_arguments(arguments)?;
    let preference = preference.trim().to_ascii_lowercase();
    if !matches!(
        preference.as_str(),
        "auto" | "containerd" | "docker" | "nerdctl" | "colima"
    ) {
        return Err(invalid(
            "runtime preference must be auto, containerd, docker, nerdctl, or colima",
        ));
    }
    let selected = ComposeRuntime::detect_with_preference(&preference)
        .ok()
        .map(|runtime| runtime.probe_name());
    let report = RuntimeProbe {
        preference,
        selected,
        containerd_available: ComposeRuntime::Nerdctl.available()
            || ComposeRuntime::Colima.available(),
        docker_available: ComposeRuntime::Docker.available(),
    };
    println!(
        "{}",
        serde_json::to_string(&report)
            .map_err(|_| Error::other("could not encode runtime report"))?
    );
    Ok(())
}

#[derive(Serialize)]
struct RuntimeProbe {
    preference: String,
    selected: Option<&'static str>,
    containerd_available: bool,
    docker_available: bool,
}

/// Provisions one isolated workload from a fixed host-approved template.
/// Arguments are a bounded Mission ID, template ID, canonical workspace, and
/// optional runtime preference. No argument can select an arbitrary image or
/// shell command.
fn mission_provision(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.vm.mission_provision", product_os_log_trace::spans::SpanKind::Internal, &[]);
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        #[allow(unused_mut)]
        let mut operation = || {
        let id = required_argument(arguments, "Mission workload ID")?;
        validate_vm_id(&id)?;
        let template_id = required_argument(arguments, "Mission workload template")?;
        validate_vm_id(&template_id)?;
        let workspace = PathBuf::from(required_argument(arguments, "Mission workspace")?);
        let preference = arguments.next().unwrap_or_else(|| "auto".to_owned());
        no_extra_arguments(arguments)?;
        let template = mission_template(&template_id)?;
        let runtime = ComposeRuntime::detect_with_preference(&preference.trim().to_ascii_lowercase())?;
        let store = MissionWorkloadStore::open()?;
        let container_name = format!("product-os-mission-{id}");
        let (workspace_text, workspace_mount, workspace_volume) =
            mission_workspace_mount(&runtime, &id, workspace)?;
        let mut command = runtime.oci_command();
        command
            .args(["run", "--detach", "--name", &container_name])
            .args(["--label", &format!("com.productos.mission.id={id}")])
            .args(["--mount", &workspace_mount]);
        if let Some(entrypoint) = &template.entrypoint {
            command.args(["--entrypoint", entrypoint]);
        }
        if let Some(workdir) = &template.workdir {
            command.args(["--workdir", workdir]);
        }
        for (name, value) in &template.environment {
            command.args(["--env", &format!("{name}={value}")]);
        }
        command.arg(&template.image).args(&template.command);
        let output = command.output().map_err(|error| {
            Error::new(
                error.kind(),
                format!("could not start isolated Mission workload: {error}"),
            )
        })?;
        if !output.status.success() {
            if let Some(volume) = workspace_volume.as_deref() {
                let _ = runtime
                    .oci_command()
                    .args(["volume", "rm", volume])
                    .status();
            }
            return Err(Error::other(format!(
                "could not provision isolated Mission workload ({})",
                output.status
            )));
        }
        let record = MissionWorkloadRecord {
            id: id.clone(),
            template: template_id,
            workspace: workspace_text,
            runtime: runtime.probe_name().into(),
            container_name,
            lifecycle: MissionWorkloadLifecycle::Running,
            saved_image: None,
        };
        if let Err(error) = store.create(&record) {
            let _ = runtime
                .oci_command()
                .args(["rm", "--force", &record.container_name])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if let Some(volume) = workspace_volume.as_deref() {
                let _ = runtime
                    .oci_command()
                    .args(["volume", "rm", volume])
                    .status();
            }
            return Err(error);
        }
        print_mission_workload_status(&record);
        Ok(())
        };
        #[cfg(feature = "distributed-tracing")]
        let result = span.in_scope(operation);
        #[cfg(not(feature = "distributed-tracing"))]
        let result = operation();
        #[cfg(feature = "distributed-tracing")]
        span.end(if result.is_ok() {
            product_os_log_trace::spans::SpanOutcome::Completed
        } else {
            product_os_log_trace::spans::SpanOutcome::Failed
        });
        result
    }

/// Selects a host bind mount by default. A controller co-located in a Docker
/// Desktop VM cannot bind a macOS path into a sibling container, so its
/// explicitly configured mode creates one isolated named volume per Mission.
fn mission_workspace_mount(
    runtime: &ComposeRuntime,
    id: &str,
    workspace: PathBuf,
) -> Result<(String, String, Option<String>), Error> {
    if let Ok(prefix) = env::var("PRODUCT_OS_VM_MISSION_WORKSPACE_VOLUME_PREFIX") {
        if prefix.is_empty()
            || !prefix.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
            })
        {
            return Err(invalid("Mission workspace volume prefix is invalid"));
        }
        let volume = format!("{prefix}{id}");
        command_success(
            runtime.oci_command().args(["volume", "create", &volume]),
            "could not create isolated Mission workspace volume",
        )?;
        return Ok((
            format!("volume://{volume}"),
            format!("type=volume,src={volume},dst=/workspace"),
            Some(volume),
        ));
    }
    let workspace =
        fs::canonicalize(workspace).map_err(|_| invalid("Mission workspace is unavailable"))?;
    if !workspace.is_dir() {
        return Err(invalid("Mission workspace must be a directory"));
    }
    let text = workspace.to_string_lossy().into_owned();
    Ok((
        text.clone(),
        format!("type=bind,src={text},dst=/workspace"),
        None,
    ))
}

/// Shows the durable redacted record for an isolated Mission workload.
fn mission_status(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
    let id = required_argument(arguments, "Mission workload ID")?;
    no_extra_arguments(arguments)?;
    let record = MissionWorkloadStore::open()?.load(&id)?;
    print_mission_workload_status(&record);
    Ok(())
}

/// Freezes a running workload without destroying its writable layer.
fn mission_freeze(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.vm.mission_freeze", product_os_log_trace::spans::SpanKind::Internal, &[]);
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        #[allow(unused_mut)]
        let mut operation = || {
        let id = required_argument(arguments, "Mission workload ID")?;
        no_extra_arguments(arguments)?;
        let store = MissionWorkloadStore::open()?;
        let mut record = store.load(&id)?;
        if record.lifecycle != MissionWorkloadLifecycle::Running {
            return Err(invalid("only a running Mission workload can be frozen"));
        }
        mission_runtime(&record)?
            .oci_command()
            .args(["pause", &record.container_name])
            .status()
            .map_err(|error| {
                Error::new(
                    error.kind(),
                    format!("could not freeze Mission workload: {error}"),
                )
            })
            .and_then(|status| {
                status
                    .success()
                    .then_some(())
                    .ok_or_else(|| Error::other("could not freeze Mission workload"))
            })?;
        record.lifecycle = MissionWorkloadLifecycle::Frozen;
        store.save(&record)?;
        print_mission_workload_status(&record);
        Ok(())
        };
        #[cfg(feature = "distributed-tracing")]
        let result = span.in_scope(operation);
        #[cfg(not(feature = "distributed-tracing"))]
        let result = operation();
        #[cfg(feature = "distributed-tracing")]
        span.end(if result.is_ok() {
            product_os_log_trace::spans::SpanOutcome::Completed
        } else {
            product_os_log_trace::spans::SpanOutcome::Failed
        });
        result
    }

/// Resumes a workload previously frozen by [`mission_freeze`].
fn mission_resume(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.vm.mission_resume", product_os_log_trace::spans::SpanKind::Internal, &[]);
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        #[allow(unused_mut)]
        let mut operation = || {
        let id = required_argument(arguments, "Mission workload ID")?;
        no_extra_arguments(arguments)?;
        let store = MissionWorkloadStore::open()?;
        let mut record = store.load(&id)?;
        if record.lifecycle != MissionWorkloadLifecycle::Frozen {
            return Err(invalid("only a frozen Mission workload can be resumed"));
        }
        mission_runtime(&record)?
            .oci_command()
            .args(["unpause", &record.container_name])
            .status()
            .map_err(|error| {
                Error::new(
                    error.kind(),
                    format!("could not resume Mission workload: {error}"),
                )
            })
            .and_then(|status| {
                status
                    .success()
                    .then_some(())
                    .ok_or_else(|| Error::other("could not resume Mission workload"))
            })?;
        record.lifecycle = MissionWorkloadLifecycle::Running;
        store.save(&record)?;
        print_mission_workload_status(&record);
        Ok(())
        };
        #[cfg(feature = "distributed-tracing")]
        let result = span.in_scope(operation);
        #[cfg(not(feature = "distributed-tracing"))]
        let result = operation();
        #[cfg(feature = "distributed-tracing")]
        span.end(if result.is_ok() {
            product_os_log_trace::spans::SpanOutcome::Completed
        } else {
            product_os_log_trace::spans::SpanOutcome::Failed
        });
        result
    }

/// Commits the workload's writable layer to a local image and removes the
/// container. This provides the requested save/store-and-remove lifecycle.
fn mission_save(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.vm.mission_save", product_os_log_trace::spans::SpanKind::Internal, &[]);
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        #[allow(unused_mut)]
        let mut operation = || {
        let id = required_argument(arguments, "Mission workload ID")?;
        no_extra_arguments(arguments)?;
        let store = MissionWorkloadStore::open()?;
        let mut record = store.load(&id)?;
        if !matches!(
            record.lifecycle,
            MissionWorkloadLifecycle::Running | MissionWorkloadLifecycle::Frozen
        ) {
            return Err(invalid(
                "only a running or frozen Mission workload can be saved",
            ));
        }
        let runtime = mission_runtime(&record)?;
        let image = format!("product-os-mission-saved:{id}");
        command_success(
            runtime
                .oci_command()
                .args(["commit", &record.container_name, &image]),
            "could not save Mission workload image",
        )?;
        command_success(
            runtime
                .oci_command()
                .args(["rm", "--force", &record.container_name]),
            "could not remove saved Mission workload",
        )?;
        record.lifecycle = MissionWorkloadLifecycle::Saved;
        record.saved_image = Some(image);
        store.save(&record)?;
        print_mission_workload_status(&record);
        Ok(())
        };
        #[cfg(feature = "distributed-tracing")]
        let result = span.in_scope(operation);
        #[cfg(not(feature = "distributed-tracing"))]
        let result = operation();
        #[cfg(feature = "distributed-tracing")]
        span.end(if result.is_ok() {
            product_os_log_trace::spans::SpanOutcome::Completed
        } else {
            product_os_log_trace::spans::SpanOutcome::Failed
        });
        result
    }

/// Runs the fixed worker entrypoint in an already-provisioned Mission
/// workload. The only caller-controlled value is a bounded base64url dispatch
/// envelope; it is passed as data, never interpreted as a shell command.
fn mission_exec(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
    let id = required_argument(arguments, "Mission workload ID")?;
    let payload = required_argument(arguments, "Mission worker payload")?;
    no_extra_arguments(arguments)?;
    validate_vm_id(&id)?;
    if payload.len() > 4096
        || !payload
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'='))
    {
        return Err(invalid("Mission worker payload is invalid"));
    }
    let store = MissionWorkloadStore::open()?;
    let record = store.load(&id)?;
    if record.lifecycle != MissionWorkloadLifecycle::Running {
        return Err(invalid(
            "only a running Mission workload can execute a worker cycle",
        ));
    }
    let output = mission_runtime(&record)?
        .oci_command()
        .args([
            "exec",
            "--env",
            &format!("PRODUCT_OS_MISSION_WORK_PAYLOAD={payload}"),
            &record.container_name,
            "/usr/local/bin/product-os-agents-daemon",
            "--mission-worker",
        ])
        .output()
        .map_err(|error| {
            Error::new(
                error.kind(),
                format!("could not execute Mission worker: {error}"),
            )
        })?;
    if !output.status.success() {
        return Err(Error::other("isolated Mission worker failed"));
    }
    print!("{}", String::from_utf8_lossy(&output.stdout));
    Ok(())
}

/// Stops and removes an isolated workload, retaining only its lifecycle receipt.
fn mission_teardown(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.vm.mission_teardown", product_os_log_trace::spans::SpanKind::Internal, &[]);
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        #[allow(unused_mut)]
        let mut operation = || {
        let id = required_argument(arguments, "Mission workload ID")?;
        no_extra_arguments(arguments)?;
        let store = MissionWorkloadStore::open()?;
        let mut record = store.load(&id)?;
        if matches!(
            record.lifecycle,
            MissionWorkloadLifecycle::Removed | MissionWorkloadLifecycle::Saved
        ) {
            return Err(invalid("Mission workload is already removed"));
        }
        command_success(
            mission_runtime(&record)?
                .oci_command()
                .args(["rm", "--force", &record.container_name]),
            "could not remove Mission workload",
        )?;
        if let Some(volume) = record.workspace.strip_prefix("volume://") {
            command_success(
                mission_runtime(&record)?
                    .oci_command()
                    .args(["volume", "rm", volume]),
                "could not remove isolated Mission workspace volume",
            )?;
        }
        record.lifecycle = MissionWorkloadLifecycle::Removed;
        store.save(&record)?;
        print_mission_workload_status(&record);
        Ok(())
        };
        #[cfg(feature = "distributed-tracing")]
        let result = span.in_scope(operation);
        #[cfg(not(feature = "distributed-tracing"))]
        let result = operation();
        #[cfg(feature = "distributed-tracing")]
        span.end(if result.is_ok() {
            product_os_log_trace::spans::SpanOutcome::Completed
        } else {
            product_os_log_trace::spans::SpanOutcome::Failed
        });
        result
    }

fn mission_template(id: &str) -> Result<MissionWorkloadTemplate, Error> {
    let path = env::var_os("PRODUCT_OS_VM_MISSION_TEMPLATES")
        .map(PathBuf::from)
        .ok_or_else(|| invalid("set PRODUCT_OS_VM_MISSION_TEMPLATES"))?;
    let bytes =
        fs::read(path).map_err(|_| invalid("Mission workload templates are unavailable"))?;
    let templates = serde_json::from_slice::<MissionWorkloadTemplates>(&bytes)
        .map_err(|_| invalid("Mission workload templates are malformed"))?;
    let template = templates
        .templates
        .get(id)
        .cloned()
        .ok_or_else(|| invalid("Mission workload template is not approved"))?;
    validate_mission_template(&template)?;
    Ok(template)
}

fn validate_mission_template(template: &MissionWorkloadTemplate) -> Result<(), Error> {
    if template.image.is_empty()
        || template.image.len() > 255
        || template.image.contains(['\n', '\r', '\0'])
    {
        return Err(invalid("Mission workload template image is invalid"));
    }
    if template.entrypoint.as_ref().is_some_and(|entrypoint| {
        entrypoint.is_empty()
            || !entrypoint.starts_with('/')
            || entrypoint.contains(['\n', '\r', '\0'])
    }) {
        return Err(invalid("Mission workload template entrypoint is invalid"));
    }
    if template
        .command
        .iter()
        .any(|item| item.is_empty() || item.len() > 4096 || item.contains(['\n', '\r', '\0']))
    {
        return Err(invalid("Mission workload template command is invalid"));
    }
    if template
        .workdir
        .as_ref()
        .is_some_and(|path| !path.starts_with('/') || path.contains(['\n', '\r', '\0']))
    {
        return Err(invalid("Mission workload template workdir is invalid"));
    }
    if template.environment.iter().any(|(name, value)| {
        name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            || value.contains(['\n', '\r', '\0'])
    }) {
        return Err(invalid("Mission workload template environment is invalid"));
    }
    Ok(())
}

fn mission_runtime(record: &MissionWorkloadRecord) -> Result<ComposeRuntime, Error> {
    ComposeRuntime::detect_with_preference(&record.runtime)
}

fn print_mission_workload_status(record: &MissionWorkloadRecord) {
    println!(
        "Mission workload: {}\n  template: {}\n  runtime: {}\n  lifecycle: {}\n  image: {}",
        record.id,
        record.template,
        record.runtime,
        match record.lifecycle {
            MissionWorkloadLifecycle::Running => "running",
            MissionWorkloadLifecycle::Frozen => "frozen",
            MissionWorkloadLifecycle::Saved => "saved",
            MissionWorkloadLifecycle::Removed => "removed",
        },
        record.saved_image.as_deref().unwrap_or("none"),
    );
}

fn required_argument(
    arguments: &mut impl Iterator<Item = String>,
    name: &str,
) -> Result<String, Error> {
    arguments
        .next()
        .ok_or_else(|| invalid(&format!("{name} is required")))
}

fn no_extra_arguments(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
    arguments
        .next()
        .is_none()
        .then_some(())
        .ok_or_else(|| invalid("too many command arguments"))
}

/// Registers a host-local workload definition. This is an administrator-only
/// setup action; remote clients can later attach only to pre-registered IDs.
fn vm_register(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
    let id = required_argument(arguments, "VM ID")?;
    validate_vm_id(&id)?;
    let runtime = VmRuntime::parse(&required_argument(arguments, "VM runtime")?)?;
    let utm_identifier = match runtime {
        VmRuntime::Oci => {
            no_extra_arguments(arguments)?;
            None
        }
        VmRuntime::Utm => {
            let identifier = required_argument(arguments, "UTM guest identifier")?;
            if identifier.len() > 255 || identifier.contains(['\n', '\r', '\0']) {
                return Err(invalid(
                    "UTM guest identifier must be a single-line UUID or complete name",
                ));
            }
            no_extra_arguments(arguments)?;
            Some(identifier)
        }
    };
    let record = VmRecord {
        id: id.clone(),
        runtime,
        lifecycle: VmLifecycle::Stopped,
        utm_identifier,
    };
    VmRegistry::open()?.create(&record)?;
    println!("Registered VM `{id}` with {} runtime.", runtime.as_str());
    Ok(())
}

/// Shows one redacted, host-owned VM lifecycle record.
fn vm_status(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
    let id = required_argument(arguments, "VM ID")?;
    no_extra_arguments(arguments)?;
    let record = VmRegistry::open()?.load(&id)?;
    print_vm_status(&record);
    Ok(())
}

/// Prints the deliberately redacted lifecycle state shared by the CLI and the
/// owner-only local control service.
fn print_vm_status(record: &VmRecord) {
    println!(
        "VM: {}\n  runtime: {}\n  lifecycle: {}",
        record.id,
        record.runtime.as_str(),
        record.lifecycle.as_str()
    );
}

/// Starts a pre-registered workload and records `running` only after the
/// runtime confirms startup. OCI workloads remain the fixed Compose appliance.
fn vm_start(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
    let id = required_argument(arguments, "VM ID")?;
    no_extra_arguments(arguments)?;
    let registry = VmRegistry::open()?;
    start_registered_vm(&registry, &id)?;
    println!("VM `{id}` is running.");
    Ok(())
}

/// Starts one pre-registered runtime without accepting a runtime command or
/// configuration override from the caller.
fn start_registered_vm(registry: &VmRegistry, id: &str) -> Result<VmRecord, Error> {
    let mut record = registry.load(id)?;
    match record.runtime {
        VmRuntime::Oci => run_compose("up", compose_path())?,
        VmRuntime::Utm => utm_start_identifier(
            record
                .utm_identifier
                .as_deref()
                .ok_or_else(|| invalid("UTM VM record is missing its guest identifier"))?,
        )?,
    }
    record.lifecycle = VmLifecycle::Running;
    registry.save(&record)?;
    Ok(record)
}

/// Stops a pre-registered workload. It accepts no runtime path, command, or
/// environment override from the caller.
fn vm_stop(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
    let id = required_argument(arguments, "VM ID")?;
    no_extra_arguments(arguments)?;
    let registry = VmRegistry::open()?;
    stop_registered_vm(&registry, &id)?;
    println!("VM `{id}` is stopped.");
    Ok(())
}

/// Stops one pre-registered runtime without accepting a runtime command or
/// configuration override from the caller.
fn stop_registered_vm(registry: &VmRegistry, id: &str) -> Result<VmRecord, Error> {
    let mut record = registry.load(id)?;
    match record.runtime {
        VmRuntime::Oci => run_compose("down", compose_path())?,
        VmRuntime::Utm => {
            let identifier = record
                .utm_identifier
                .as_deref()
                .ok_or_else(|| invalid("UTM VM record is missing its guest identifier"))?;
            command_success(
                Command::new(utmctl_binary()).args(["stop", "--hide", identifier]),
                "could not stop the UTM guest",
            )?;
        }
    }
    record.lifecycle = VmLifecycle::Stopped;
    registry.save(&record)?;
    Ok(record)
}

/// Suspends one registered UTM guest and asks UTM to save its execution state
/// to disk. OCI workloads are deliberately rejected: Product OS VM does not
/// pretend a Compose stop is a process-consistent checkpoint.
fn vm_suspend(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
    let id = required_argument(arguments, "VM ID")?;
    no_extra_arguments(arguments)?;
    let registry = VmRegistry::open()?;
    suspend_registered_vm(&registry, &id)?;
    println!("VM `{id}` is suspended with saved state.");
    Ok(())
}

/// Performs the UTM saved-state operation selected solely by a registered VM
/// record. The AppleScript receives the identifier as an argv value rather
/// than generated source, so spaces and punctuation cannot alter the script.
fn suspend_registered_vm(registry: &VmRegistry, id: &str) -> Result<VmRecord, Error> {
    let mut record = registry.load(id)?;
    if record.runtime != VmRuntime::Utm {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "saved-state suspension is currently supported only for registered UTM guests",
        ));
    }
    if record.lifecycle != VmLifecycle::Running {
        return Err(invalid("only a running VM can be suspended"));
    }
    let identifier = record
        .utm_identifier
        .as_deref()
        .ok_or_else(|| invalid("UTM VM record is missing its guest identifier"))?;
    utm_suspend_with_saving(identifier)?;
    record.lifecycle = VmLifecycle::Suspended;
    registry.save(&record)?;
    Ok(record)
}

/// Serves a small owner-only local control protocol for a host relay adapter.
///
/// The socket location is host configuration and requests contain only a
/// registered VM ID plus one of status/start/stop. This is intentionally not
/// an HTTP API and cannot carry a shell command, path, image, environment, or
/// relay credential. A remote relay still has to validate an attach/control
/// grant before it forwards a request to this local service.
fn vm_control_serve(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
    no_extra_arguments(arguments)?;
    #[cfg(unix)]
    {
        let path = env::var_os("PRODUCT_OS_VM_CONTROL_SOCKET")
            .map(PathBuf::from)
            .ok_or_else(|| invalid("set PRODUCT_OS_VM_CONTROL_SOCKET"))?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .ok_or_else(|| invalid("VM control socket must have a parent directory"))?;
        let parent_metadata = fs::metadata(parent).map_err(|error| {
            Error::new(
                error.kind(),
                format!("VM control socket directory is unavailable: {error}"),
            )
        })?;
        if !parent_metadata.is_dir() || parent_metadata.permissions().mode() & 0o077 != 0 {
            return Err(invalid("VM control socket directory must be owner-only"));
        }
        if path.exists() {
            return Err(invalid(
                "VM control socket already exists; refuse to replace it",
            ));
        }
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        let registry = VmRegistry::open()?;
        for connection in listener.incoming() {
            match connection {
                Ok(mut stream) => {
                    if let Err(error) = handle_vm_control_connection(&registry, &mut stream) {
                        let _ =
                            write_vm_control_response(&mut stream, 1, error.to_string().as_bytes());
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        Err(Error::new(
            ErrorKind::Unsupported,
            "VM control sockets require a Unix host",
        ))
    }
}

/// Serves signed VM attach-grant admission on one owner-only local socket.
///
/// The protocol accepts only an already-authenticated device ID plus an opaque
/// signed grant. It has no target, command, path, guest configuration, or
/// relay credential field. A colocated gateway adapter opens the separately
/// fixed console socket only after this service has atomically consumed the
/// grant and returned the registered VM attachment descriptor.
fn vm_attach_admission_serve(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
    no_extra_arguments(arguments)?;
    #[cfg(unix)]
    {
        let path = env::var_os("PRODUCT_OS_VM_ATTACH_ADMISSION_SOCKET")
            .map(PathBuf::from)
            .ok_or_else(|| invalid("set PRODUCT_OS_VM_ATTACH_ADMISSION_SOCKET"))?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .ok_or_else(|| {
                invalid("VM attachment admission socket must have a parent directory")
            })?;
        let parent_metadata = fs::metadata(parent)
            .map_err(|_| invalid("VM attachment admission socket directory is unavailable"))?;
        if !parent_metadata.is_dir() || parent_metadata.permissions().mode() & 0o077 != 0 {
            return Err(invalid(
                "VM attachment admission socket directory must be owner-only",
            ));
        }
        if path.exists() {
            return Err(invalid(
                "VM attachment admission socket already exists; refuse to replace it",
            ));
        }
        let issuer = required("PRODUCT_OS_VM_ATTACH_ISSUER")?;
        let audience = required("PRODUCT_OS_VM_ATTACH_AUDIENCE")?;
        validate_grant_id(&issuer)?;
        validate_grant_id(&audience)?;
        let verifier = SignedVmAttachGrantVerifier::new(
            MlDsa65VmAttachGrantVerifier::from_environment()?,
            issuer,
            audience,
        )?;
        let service = VmAttachService::new(VmRegistry::open()?, verifier);
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        for connection in listener.incoming() {
            match connection {
                Ok(mut stream) => {
                    if let Err(error) = handle_vm_attach_admission_connection(&service, &mut stream)
                    {
                        let _ = write_vm_attach_admission_response(
                            &mut stream,
                            1,
                            error.to_string().as_bytes(),
                        );
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        Err(Error::new(
            ErrorKind::Unsupported,
            "VM attachment admission sockets require a Unix host",
        ))
    }
}

/// Handles one bounded grant-admission exchange.
///
/// Request payload: one byte device-ID length, device-ID UTF-8 bytes, then
/// the compact signed grant. Success payload: VM ID, device ID, session ID,
/// and input-enabled flag, each as fixed bounded fields. The outer framing is
/// a big-endian `u32` length followed by a one-byte status.
#[cfg(unix)]
fn handle_vm_attach_admission_connection<V: VmAttachGrantVerifier>(
    service: &VmAttachService<V>,
    stream: &mut UnixStream,
) -> Result<(), Error> {
    const MAXIMUM_REQUEST_BYTES: usize = 16_641;
    let mut length = [0_u8; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    if !(3..=MAXIMUM_REQUEST_BYTES).contains(&length) {
        return Err(invalid("VM attachment admission request size is invalid"));
    }
    let mut request = vec![0_u8; length];
    stream.read_exact(&mut request)?;
    let device_length = request[0] as usize;
    if device_length == 0 || device_length > 255 || length <= device_length + 1 {
        return Err(invalid("VM attachment admission request is invalid"));
    }
    let device_id = std::str::from_utf8(&request[1..=device_length])
        .map_err(|_| invalid("VM attachment device identity is not UTF-8"))?;
    let grant = std::str::from_utf8(&request[device_length + 1..])
        .map_err(|_| invalid("VM attachment grant is not UTF-8"))?;
    let attachment = service.attach(grant, device_id, now_unix_seconds()?)?;
    let payload = encode_vm_attachment(&attachment)?;
    write_vm_attach_admission_response(stream, 0, &payload)
}

/// Encodes a credential-free local attachment result.
#[cfg(unix)]
fn encode_vm_attachment(attachment: &VmAttachment) -> Result<Vec<u8>, Error> {
    let fields = [
        &attachment.vm_id,
        &attachment.device_id,
        &attachment.session_id,
    ];
    let mut encoded = Vec::new();
    for field in fields {
        if field.is_empty() || field.len() > u8::MAX as usize {
            return Err(invalid("VM attachment response is invalid"));
        }
        encoded.push(field.len() as u8);
        encoded.extend_from_slice(field.as_bytes());
    }
    encoded.push(u8::from(attachment.input_enabled));
    Ok(encoded)
}

/// Writes one bounded local admission response.
#[cfg(unix)]
fn write_vm_attach_admission_response(
    stream: &mut UnixStream,
    status: u8,
    payload: &[u8],
) -> Result<(), Error> {
    const MAXIMUM_RESPONSE_BYTES: usize = 1_024;
    let length = payload
        .len()
        .checked_add(1)
        .ok_or_else(|| invalid("VM attachment admission response is too large"))?;
    if length > MAXIMUM_RESPONSE_BYTES {
        return Err(invalid("VM attachment admission response is too large"));
    }
    stream.write_all(&(length as u32).to_be_bytes())?;
    stream.write_all(&[status])?;
    stream.write_all(payload)?;
    stream.flush()
}

/// Handles one framed local VM control request. The operation byte is fixed:
/// `1` status, `2` start, `3` stop, and `4` saved-state suspend; the remaining payload is a bounded VM
/// ID. The response never contains relay configuration or runtime internals.
#[cfg(unix)]
fn handle_vm_control_connection(
    registry: &VmRegistry,
    stream: &mut UnixStream,
) -> Result<(), Error> {
    const MAXIMUM_REQUEST_BYTES: usize = 65;
    let mut length = [0_u8; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    if !(2..=MAXIMUM_REQUEST_BYTES).contains(&length) {
        return Err(invalid("VM control request size is invalid"));
    }
    let mut request = vec![0_u8; length];
    stream.read_exact(&mut request)?;
    let (operation, id) = decode_vm_control_request(&request)?;
    let record = match operation {
        VmControlOperation::Status => registry.load(id)?,
        VmControlOperation::Start => start_registered_vm(registry, id)?,
        VmControlOperation::Stop => stop_registered_vm(registry, id)?,
        VmControlOperation::Suspend => suspend_registered_vm(registry, id)?,
    };
    write_vm_control_response(stream, 0, record.encode().as_bytes())
}

/// One fixed operation accepted by the local control protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VmControlOperation {
    /// Reads the redacted record for a registered VM.
    Status,
    /// Starts the pre-registered runtime for a VM.
    Start,
    /// Stops the pre-registered runtime for a VM.
    Stop,
    /// Saves and suspends one pre-registered UTM VM.
    Suspend,
}

/// Decodes a bounded control-operation payload without interpreting any part
/// as a command line, network destination, or runtime configuration.
fn decode_vm_control_request(request: &[u8]) -> Result<(VmControlOperation, &str), Error> {
    let (operation, id) = request
        .split_first()
        .ok_or_else(|| invalid("VM control request is empty"))?;
    let operation = match operation {
        1 => VmControlOperation::Status,
        2 => VmControlOperation::Start,
        3 => VmControlOperation::Stop,
        4 => VmControlOperation::Suspend,
        _ => return Err(invalid("VM control operation is invalid")),
    };
    let id = std::str::from_utf8(id).map_err(|_| invalid("VM control VM ID is not UTF-8"))?;
    validate_vm_id(id)?;
    Ok((operation, id))
}

/// Writes a bounded response for the local control protocol.
#[cfg(unix)]
fn write_vm_control_response(
    stream: &mut UnixStream,
    status: u8,
    payload: &[u8],
) -> Result<(), Error> {
    const MAXIMUM_RESPONSE_BYTES: usize = 1024;
    let length = payload
        .len()
        .checked_add(1)
        .ok_or_else(|| invalid("VM control response is too large"))?;
    if length > MAXIMUM_RESPONSE_BYTES {
        return Err(invalid("VM control response is too large"));
    }
    stream.write_all(&(length as u32).to_be_bytes())?;
    stream.write_all(&[status])?;
    stream.write_all(payload)?;
    stream.flush()
}

/// Verifies the owner-only local console socket directory configured for a
/// deployment-specific OCI or UTM console bridge. It intentionally does not
/// start a console or accept a remote VM identifier.
fn vm_console_doctor(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
    no_extra_arguments(arguments)?;
    let factory = UnixVmConsoleSessionFactory::from_environment()?;
    println!(
        "VM console socket directory: {}\n  policy: owner-only fixed per-VM Unix sockets",
        factory.directory.display()
    );
    Ok(())
}

/// Reports the selected UTM guest's state and guest-agent supplied addresses.
///
/// UTM is intentionally a separate VM boundary from the OCI runtime. Its
/// guest must already have the QEMU guest agent enabled; without it, neither
/// status nor guest execution can establish that a relay workload is safe.
fn utm_status() -> Result<(), Error> {
    let identifier = utm_identifier()?;
    utm_status_identifier(&identifier)
}

fn utm_status_identifier(identifier: &str) -> Result<(), Error> {
    let utmctl = utmctl_binary();
    command_success(
        Command::new(&utmctl).args(["status", "--hide", identifier]),
        "could not query the UTM guest status",
    )?;
    let addresses = command_output(
        Command::new(&utmctl).args(["ip-address", "--hide", identifier]),
        "could not query UTM guest addresses; enable the QEMU guest agent",
    )?;
    let addresses = guest_ip_addresses(&addresses);
    if addresses.is_empty() {
        return Err(Error::other(
            "could not query UTM guest addresses; enable and start the QEMU guest agent",
        ));
    }
    println!(
        "UTM guest: {identifier}\n  addresses: {}",
        addresses
            .iter()
            .map(std::string::ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(())
}

/// Validates that the named UTM guest can host the isolated relay container.
fn utm_doctor() -> Result<(), Error> {
    let configuration = Configuration::from_environment()?;
    let identifier = utm_identifier()?;
    utm_doctor_identifier(&identifier, &configuration)
}

fn utm_doctor_identifier(identifier: &str, configuration: &Configuration) -> Result<(), Error> {
    let utmctl = utmctl_binary();
    utm_status_identifier(identifier)?;
    // Run only non-secret prerequisite checks in the guest. The workload
    // credentials are deliberately not passed through `utmctl exec`, where a
    // host process listing could disclose them.
    command_success(
        Command::new(&utmctl).args([
            "exec",
            "--hide",
            identifier,
            "--cmd",
            "sh -lc 'test -c /dev/net/tun && (command -v docker || command -v nerdctl)'",
        ]),
        "UTM guest lacks /dev/net/tun or an OCI runtime; install the guest relay prerequisites",
    )?;
    println!(
        "UTM relay guest: ready\n  guest: {identifier}\n  host SOCKS endpoint: configured\n  gateway bypass: {}\n  next: provision the guest-only Compose environment, then run its visual Chrome fixture",
        configuration.gateway_bypass
    );
    Ok(())
}

/// Starts the selected UTM guest, then verifies its relay-host prerequisites.
fn utm_start() -> Result<(), Error> {
    let identifier = utm_identifier()?;
    utm_start_identifier(&identifier)
}

/// Starts a registered UTM guest, then verifies the guest-side prerequisites.
fn utm_start_identifier(identifier: &str) -> Result<(), Error> {
    let utmctl = utmctl_binary();
    command_success(
        Command::new(&utmctl).args(["start", "--hide", identifier]),
        "could not start the UTM guest",
    )?;
    let configuration = Configuration::from_environment()?;
    utm_doctor_identifier(identifier, &configuration)
}

/// Asks UTM's documented AppleScript interface to suspend a VM and save state.
/// UTM supports lookup by either its stable UUID or complete display name; the
/// registered identifier is passed as an AppleScript argv value, never spliced
/// into script text.
fn utm_suspend_with_saving(identifier: &str) -> Result<(), Error> {
    #[cfg(target_os = "macos")]
    {
        const SCRIPT: &str = r#"
on run argv
    tell application "UTM"
        try
            set selectedVM to virtual machine id (item 1 of argv)
        on error
            set selectedVM to virtual machine named (item 1 of argv)
        end try
        suspend selectedVM with saving
    end tell
end run
"#;
        command_success(
            Command::new("osascript")
                .arg("-e")
                .arg(SCRIPT)
                .arg("--")
                .arg(identifier),
            "could not suspend and save the UTM guest; ensure the guest supports saved state",
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = identifier;
        Err(Error::new(
            ErrorKind::Unsupported,
            "UTM saved-state suspension requires macOS",
        ))
    }
}

fn utm_identifier() -> Result<String, Error> {
    let identifier = required("PRODUCT_OS_VM_UTM_IDENTIFIER")?;
    if identifier.len() > 255 || identifier.contains(['\n', '\r', '\0']) {
        return Err(invalid(
            "PRODUCT_OS_VM_UTM_IDENTIFIER must be a single-line UTM UUID or complete name",
        ));
    }
    Ok(identifier)
}

fn utmctl_binary() -> String {
    if let Ok(binary) = env::var("PRODUCT_OS_VM_UTMCTL_BINARY") {
        return binary;
    }

    // Gatekeeper can run an otherwise installed UTM application from an App
    // Translocation path. `utmctl` talks to its sibling application over
    // Apple Events, so mixing the fixed /Applications binary with that live
    // process produces a misleading "VM not found" error. Prefer the sibling
    // CLI of the active UTM process, then fall back to the conventional path.
    if let Some(binary) = active_utmctl_binary() {
        return binary;
    }

    let bundled = "/Applications/UTM.app/Contents/MacOS/utmctl";
    if Path::new(bundled).is_file() {
        bundled.to_owned()
    } else {
        "utmctl".to_owned()
    }
}

fn active_utmctl_binary() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let output = Command::new("ps")
            .args(["-ax", "-o", "command="])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let binary = utmctl_from_process_listing(&String::from_utf8_lossy(&output.stdout))?;
        if Path::new(&binary).is_file() {
            return Some(binary);
        }
    }
    None
}

fn utmctl_from_process_listing(listing: &str) -> Option<String> {
    let marker = ".app/Contents/MacOS/UTM";
    listing.lines().find_map(|command| {
        let prefix = command.split_once(marker)?.0;
        let prefix = prefix.trim_start();
        let app = &prefix[prefix.find('/').unwrap_or(0)..];
        Some(format!("{app}.app/Contents/MacOS/utmctl"))
    })
}

fn command_success(command: &mut Command, description: &str) -> Result<(), Error> {
    let status = command
        .status()
        .map_err(|error| Error::new(error.kind(), format!("{description}: {error}")))?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| Error::other(format!("{description} (exit {status})")))
}

fn command_output(command: &mut Command, description: &str) -> Result<String, Error> {
    let output = command
        .output()
        .map_err(|error| Error::new(error.kind(), format!("{description}: {error}")))?;
    if !output.status.success() {
        return Err(Error::other(format!(
            "{description} (exit {})",
            output.status
        )));
    }
    Ok(format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn guest_ip_addresses(output: &str) -> Vec<std::net::IpAddr> {
    output
        .split_whitespace()
        .filter_map(|token| token.parse::<std::net::IpAddr>().ok())
        .collect()
}

/// Checks the local VM runtime and reports only configuration presence, never secrets.
fn doctor() -> Result<(), Error> {
    let mut problems = Vec::new();
    let runtime = match ComposeRuntime::detect() {
        Ok(runtime) => {
            println!("OCI runtime: {}", runtime.display_name());
            Some(runtime)
        }
        Err(error) => {
            println!("OCI runtime: unavailable ({error})");
            problems.push("a supported OCI Compose runtime is unavailable");
            None
        }
    };

    for name in [
        "PRODUCT_OS_VM_SOCKS5_PROXY",
        "PRODUCT_OS_VM_PROXY_BYPASS",
        "PRODUCT_OS_VM_GATEWAY_BYPASS",
    ] {
        let present = env::var_os(name).is_some_and(|value| !value.is_empty());
        println!("{name}: {}", if present { "set" } else { "missing" });
        if !present {
            problems.push(name);
        }
    }

    if problems.is_empty() {
        match Configuration::from_environment() {
            Ok(_) => println!("Relay policy: valid"),
            Err(error) => {
                println!("Relay policy: invalid ({error})");
                problems.push("relay policy is invalid");
            }
        }
    }

    if let Some(runtime) = runtime {
        if runtime == ComposeRuntime::Colima {
            if colima_tun_available() {
                println!("Colima TUN device: available");
            } else {
                println!("Colima TUN device: unavailable");
                problems.push("Colima guest lacks /dev/net/tun");
            }
        } else {
            println!("TUN device: checked by the workload at startup");
        }
    }

    if problems.is_empty() {
        println!("Result: ready to run `product-os-vm build` then `product-os-vm up`.");
        Ok(())
    } else {
        Err(invalid(&format!("doctor found {}", problems.join(", "))))
    }
}

fn colima_tun_available() -> bool {
    Command::new(colima_binary())
        .args(["ssh", "--", "sudo", "test", "-c", "/dev/net/tun"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Starts or stops the opt-in visual Chromium sidecar.
///
/// Docker Compose supports `network_mode: service:...`, but nerdctl Compose
/// does not. Start the generic workload through Compose first, then attach
/// Chromium with the OCI-level `container:<id>` network namespace mode. This
/// preserves the one-namespace routing boundary on both runtimes.
#[cfg(feature = "visual-chrome")]
fn run_visual_chrome(command: &str) -> Result<(), Error> {
    const SIDECAR: &str = "product-os-vm-visual-chrome";
    // `chromedp/headless-shell` is intentionally lightweight and exposes a
    // standard DevTools bridge at 9222. It is a real Chromium process, while
    // keeping the generic VM runtime application-neutral.
    const IMAGE: &str = "chromedp/headless-shell:stable";

    let configuration = Configuration::from_environment()?;
    let compose_environment = ComposeEnvironmentFile::create(&configuration)?;
    let runtime = ComposeRuntime::detect()?;
    let compose_file = visual_chrome_compose_path();

    if command == "logs" {
        let mut process = runtime.oci_command();
        let status = process.args(["logs", "--follow", SIDECAR]).status()?;
        return status
            .success()
            .then_some(())
            .ok_or_else(|| Error::other("visual Chromium log stream exited unsuccessfully"));
    }

    if command == "status" {
        let mut process = runtime.compose_command();
        let output = process
            .arg("--env-file")
            .arg(compose_environment.path())
            .arg("-f")
            .arg(&compose_file)
            .arg("ps")
            .output()?;
        print!("{}", String::from_utf8_lossy(&output.stdout));
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        return output.status.success().then_some(()).ok_or_else(|| {
            Error::other(format!(
                "could not query visual relay workload ({})",
                output.status
            ))
        });
    }

    if command == "down" {
        // `rm -f` is intentionally idempotent: a previous failed startup may
        // have created either the workload or sidecar, but never both.
        let _ = runtime.oci_command().args(["rm", "-f", SIDECAR]).status();
        return run_compose_with_environment("down", &compose_file, &compose_environment, runtime);
    }

    let mut compose = runtime.compose_command();
    compose
        .arg("--env-file")
        .arg(compose_environment.path())
        .arg("-f")
        .arg(&compose_file)
        .args(["up", "--detach", "--force-recreate", "relay-workload"]);
    let output = compose.output()?;
    if !output.status.success() {
        return Err(compose_failure(
            output.status,
            &String::from_utf8_lossy(&output.stderr),
            [],
        ));
    }

    let mut workload_id = runtime.compose_command();
    workload_id
        .arg("--env-file")
        .arg(compose_environment.path())
        .arg("-f")
        .arg(&compose_file)
        .args(["ps", "-q", "relay-workload"]);
    let output = workload_id.output()?;
    let workload_id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || workload_id.is_empty() {
        return Err(Error::other(
            "could not identify the visual relay workload container",
        ));
    }

    // Compose reports a container as running while its entrypoint is still
    // setting up the TUN route. Starting Chromium in that interval lets its
    // first sockets select eth0 and remain direct for their lifetime. Wait for
    // the same route invariant that the entrypoint enforces before attaching
    // the network-namespace sidecar.
    wait_for_visual_tun_route(runtime, &workload_id)?;

    let _ = runtime.oci_command().args(["rm", "-f", SIDECAR]).status();
    let mut sidecar = runtime.oci_command();
    let status = sidecar
        .args([
            "run",
            "--detach",
            "--name",
            SIDECAR,
            "--restart",
            "unless-stopped",
            "--network",
            &format!("container:{workload_id}"),
            "--shm-size",
            "1gb",
            // nerdctl's flag parser otherwise treats Chromium's leading
            // command-line switches as `nerdctl run` switches.
            "--",
            IMAGE,
            "--enable-quic",
            "--origin-to-force-quic-on=cloudflare-quic.com:443",
        ])
        .status()?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| Error::other("could not start visual Chromium sidecar"))
}

/// Waits until the visual workload has installed its IPv4 TUN default route.
///
/// This intentionally uses a container exec rather than a fixed sleep: Docker,
/// nerdctl, and Colima report container startup at different points in the
/// entrypoint lifecycle. No relay credential is included in this command.
#[cfg(feature = "visual-chrome")]
fn wait_for_visual_tun_route(runtime: ComposeRuntime, workload_id: &str) -> Result<(), Error> {
    const ROUTE_CHECK: &str = "ip link show tun0 >/dev/null 2>&1 && (ip route show default | grep -q 'dev tun0' || (ip route show 0.0.0.0/1 | grep -q 'dev tun0' && ip route show 128.0.0.0/1 | grep -q 'dev tun0'))";
    for _ in 0..50 {
        let status = runtime
            .oci_command()
            .args(["exec", workload_id, "sh", "-ec", ROUTE_CHECK])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if status.is_ok_and(|status| status.success()) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err(Error::other(
        "visual relay workload did not install its TUN route before Chromium startup",
    ))
}

fn run_compose(command: &str, compose_file: String) -> Result<(), Error> {
    // Validate non-secret policy before asking the runtime to create privileged
    // TUN resources. The enrollment and local SOCKS credential are deliberately
    // read only by Compose at runtime and are never echoed by this executable.
    let configuration = Configuration::from_environment()?;
    let compose_environment = ComposeEnvironmentFile::create(&configuration)?;

    let runtime = ComposeRuntime::detect()?;
    let mut process = runtime.compose_command();
    process
        .arg("--env-file")
        .arg(compose_environment.path())
        .arg("-f")
        .arg(compose_file);
    match command {
        "build" => {
            // Keep the network-dependent image build explicit. A registry
            // outage must not prevent a known-good, already-built workload
            // from being recreated with `up`.
            process.arg("build");
        }
        "up" => {
            // This is a sealed workload appliance. Recreate it so a stopped
            // container cannot retain a stale route or agent session, while
            // deliberately using the locally available image.
            process.args(["up", "--detach", "--force-recreate"]);
        }
        "down" => {
            process.arg("down");
        }
        "logs" => {
            process.args(["logs", "--follow", "relay-workload"]);
        }
        "status" => {
            process.arg("ps");
        }
        _ => unreachable!("validated command"),
    }
    let mut captured_diagnostics = None;
    let status = if command == "logs" {
        process.status().map_err(|error| {
            Error::new(error.kind(), format!("could not run OCI Compose: {error}"))
        })?
    } else {
        // nerdctl Compose logs the fully resolved `nerdctl run` command, which
        // includes environment values. Capture it for `up` and `down` so a
        // valid local credential can never be echoed to a terminal. `status`
        // remains intentionally observable and contains no configured secrets.
        let output = process.output().map_err(|error| {
            Error::new(error.kind(), format!("could not run OCI Compose: {error}"))
        })?;
        if command == "status" {
            print!("{}", String::from_utf8_lossy(&output.stdout));
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
        }
        captured_diagnostics = Some(String::from_utf8_lossy(&output.stderr).into_owned());
        output.status
    };
    if status.success() {
        Ok(())
    } else {
        let detail = captured_diagnostics
            .as_deref()
            .map(|value| redacted_compose_tail(value, []))
            .filter(|value| !value.is_empty())
            .map(|value| format!(": {value}"))
            .unwrap_or_default();
        Err(Error::other(format!(
            "OCI Compose exited with {status}{detail}"
        )))
    }
}

#[cfg(feature = "visual-chrome")]
fn run_compose_with_environment(
    command: &str,
    compose_file: &str,
    compose_environment: &ComposeEnvironmentFile,
    runtime: ComposeRuntime,
) -> Result<(), Error> {
    let mut process = runtime.compose_command();
    process
        .arg("--env-file")
        .arg(compose_environment.path())
        .arg("-f")
        .arg(compose_file)
        .arg(command);
    let output = process.output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(Error::other(format!(
            "OCI Compose exited with {}",
            output.status
        )))
    }
}

#[cfg(feature = "visual-chrome")]
fn compose_failure<const N: usize>(
    status: std::process::ExitStatus,
    diagnostics: &str,
    secrets: [&str; N],
) -> Error {
    let detail = redacted_compose_tail(diagnostics, secrets);
    let detail = if detail.is_empty() {
        String::new()
    } else {
        format!(": {detail}")
    };
    Error::other(format!("OCI Compose exited with {status}{detail}"))
}

fn redacted_compose_tail<const N: usize>(diagnostics: &str, secrets: [&str; N]) -> String {
    let mut safe = diagnostics.to_owned();
    for secret in secrets {
        if !secret.is_empty() {
            safe = safe.replace(secret, "[REDACTED]");
        }
    }
    let mut lines = safe.lines().rev().take(16).collect::<Vec<_>>();
    lines.reverse();
    lines.join("\n")
}

/// An owner-only Compose environment file shared with Colima's mounted home.
///
/// Passing variables through an SSH command line would disclose credentials to
/// process inspection. Colima deliberately does not forward the host's
/// environment, so its guest Compose client reads this short-lived file
/// instead. It is removed when this launcher command exits.
struct ComposeEnvironmentFile {
    path: PathBuf,
}

impl ComposeEnvironmentFile {
    fn create(configuration: &Configuration) -> Result<Self, Error> {
        let home = env::var_os("HOME").ok_or_else(|| invalid("HOME is not set"))?;
        let directory = PathBuf::from(home).join(".product-os-vm").join("runtime");
        fs::create_dir_all(&directory)?;
        #[cfg(unix)]
        fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))?;

        let unique = format!(
            "compose-{}-{}.env",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| Error::other("system clock is before the Unix epoch"))?
                .as_nanos()
        );
        let path = directory.join(unique);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&path)?;

        for (name, value) in [
            (
                "PRODUCT_OS_VM_SOCKS5_PROXY",
                configuration.socks5_proxy.as_str(),
            ),
            (
                "PRODUCT_OS_VM_PROXY_BYPASS",
                configuration.proxy_bypass.as_str(),
            ),
            (
                "PRODUCT_OS_VM_GATEWAY_BYPASS",
                configuration.gateway_bypass.as_str(),
            ),
        ] {
            writeln!(file, "{name}={}", compose_env_value(value)?)?;
        }
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ComposeEnvironmentFile {
    fn drop(&mut self) {
        // Deliberately opt-in only: this is useful when diagnosing a guest
        // Compose implementation, but the file contains relay credentials and
        // otherwise must disappear as soon as the launcher exits.
        if env::var("PRODUCT_OS_VM_KEEP_COMPOSE_ENV").ok().as_deref() == Some("true") {
            eprintln!(
                "product-os-vm: diagnostic Compose environment retained at {} (delete it after inspection)",
                self.path.display()
            );
            return;
        }
        let _ = fs::remove_file(&self.path);
    }
}

fn compose_env_value(value: &str) -> Result<String, Error> {
    if value.contains(['\n', '\r', '\0']) {
        return Err(invalid("relay environment values must be single-line text"));
    }
    // Compose processes `$$` as a literal dollar; quoting protects spaces,
    // comments, and shell-like punctuation without putting values on argv.
    Ok(format!(
        "'{}'",
        value
            .replace('$', "$$")
            .replace('\\', "\\\\")
            .replace('\'', "\\'")
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComposeRuntime {
    Docker,
    Nerdctl,
    Colima,
}

impl ComposeRuntime {
    fn display_name(self) -> &'static str {
        match self {
            Self::Docker => "Docker Compose",
            Self::Nerdctl => "nerdctl Compose",
            Self::Colima => "Colima VZ + guest nerdctl Compose",
        }
    }

    /// Canonical value returned to a mission control plane. Colima is a
    /// containerd-backed runtime, so it deliberately reports as containerd.
    fn probe_name(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Nerdctl | Self::Colima => "containerd",
        }
    }

    fn compose_command(self) -> Command {
        match self {
            Self::Docker => {
                let mut command = Command::new("docker");
                command.arg("compose");
                command
            }
            Self::Nerdctl => {
                let mut command = Command::new("nerdctl");
                command.arg("compose");
                command
            }
            // Colima's Linux guest includes the rootful `nerdctl` client even
            // when Homebrew cannot supply a host `nerdctl` binary. Its default
            // home-directory mount makes the absolute Compose, build-context,
            // and CA paths visible at the same locations in the guest.
            Self::Colima => {
                let mut command = Command::new(colima_binary());
                command.args(["ssh", "--", "sudo", "nerdctl", "compose"]);
                command
            }
        }
    }

    /// Creates an OCI command for one isolated container rather than a Compose project.
    fn oci_command(self) -> Command {
        match self {
            Self::Docker => Command::new("docker"),
            Self::Nerdctl => Command::new("nerdctl"),
            Self::Colima => {
                let mut command = Command::new(colima_binary());
                command.args(["ssh", "--", "sudo", "nerdctl"]);
                command
            }
        }
    }

    fn detect() -> Result<Self, Error> {
        let preference = env::var("PRODUCT_OS_VM_RUNTIME").unwrap_or_else(|_| "auto".to_owned());
        Self::detect_with_preference(preference.trim())
    }

    /// Resolve an operator preference against tools available on this host.
    /// `containerd` is the mission-facing spelling and selects either a host
    /// nerdctl installation or Colima's guest nerdctl.
    fn detect_with_preference(preference: &str) -> Result<Self, Error> {
        match preference {
            "auto" => [Self::Nerdctl, Self::Colima, Self::Docker]
                .into_iter()
                .find(|runtime| runtime.available())
                .ok_or_else(runtime_not_found),
            "containerd" => [Self::Nerdctl, Self::Colima]
                .into_iter()
                .find(|runtime| runtime.available())
                .ok_or_else(|| Error::new(
                    ErrorKind::NotFound,
                    "PRODUCT_OS_VM_RUNTIME=containerd was selected, but neither host nerdctl nor Colima's guest nerdctl Compose is available",
                )),
            "nerdctl" => Self::Nerdctl.available().then_some(Self::Nerdctl).ok_or_else(|| {
                Error::new(
                    ErrorKind::NotFound,
                    "PRODUCT_OS_VM_RUNTIME=nerdctl was selected, but `nerdctl compose` is unavailable. Install/start Colima with its containerd runtime, then install nerdctl and its Compose support",
                )
            }),
            "docker" => Self::Docker.available().then_some(Self::Docker).ok_or_else(|| {
                Error::new(
                    ErrorKind::NotFound,
                    "PRODUCT_OS_VM_RUNTIME=docker was selected, but `docker compose` is unavailable",
                )
            }),
            "colima" => Self::Colima.available().then_some(Self::Colima).ok_or_else(|| {
                Error::new(
                    ErrorKind::NotFound,
                    "PRODUCT_OS_VM_RUNTIME=colima was selected, but Colima's rootful `nerdctl compose` is unavailable. Start Colima with `colima start --runtime containerd`",
                )
            }),
            _ => Err(invalid(
                "PRODUCT_OS_VM_RUNTIME must be auto, containerd, colima, nerdctl, or docker",
            )),
        }
    }

    fn available(self) -> bool {
        // Dedicated Mission workloads use the direct OCI client, not Compose.
        // Debian's `docker.io` package intentionally ships that client without
        // the optional Compose plugin, so probing `docker compose version`
        // would incorrectly hide an otherwise usable Docker runtime.
        let mut command = match self {
            Self::Docker => Command::new("docker"),
            Self::Nerdctl | Self::Colima => self.compose_command(),
        };
        command
            .arg("version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
}

fn colima_binary() -> String {
    if let Ok(path) = env::var("PRODUCT_OS_VM_COLIMA_BINARY") {
        return path;
    }
    for path in [
        "/opt/homebrew/opt/colima/bin/colima",
        "/usr/local/opt/colima/bin/colima",
    ] {
        if std::path::Path::new(path).is_file() {
            return path.to_owned();
        }
    }
    "colima".to_owned()
}

fn runtime_not_found() -> Error {
    Error::new(
        ErrorKind::NotFound,
        "no supported OCI Compose runtime found. On macOS, start Colima with `colima start --runtime containerd`; its built-in guest nerdctl is supported. Host nerdctl and Docker Compose are also supported",
    )
}

fn compose_path() -> String {
    format!("{}/container/compose.yaml", env!("CARGO_MANIFEST_DIR"))
}

#[cfg(feature = "visual-chrome")]
fn visual_chrome_compose_path() -> String {
    format!(
        "{}/examples/visual-chrome/compose.yaml",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn required(name: &str) -> Result<String, Error> {
    env::var(name).map_err(|_| invalid(&format!("set {name}")))
}

fn invalid(message: &str) -> Error {
    Error::new(ErrorKind::InvalidInput, message)
}

fn valid_socks5_proxy(value: &str) -> bool {
    let Some(authority) = value.strip_prefix("socks5://") else {
        return false;
    };
    // A host-visible endpoint must be authenticated. We deliberately avoid
    // parsing or logging the credential; the TUN layer passes the opaque URL
    // to tun2proxy only.
    let Some((credential, host)) = authority.rsplit_once('@') else {
        return false;
    };
    !credential.is_empty() && !host.is_empty() && !value.contains(['\n', '\r', '\0', ' '])
}

fn valid_cidr_or_address(value: &str) -> bool {
    let mut parts = value.split('/');
    let Ok(address) = parts.next().unwrap_or_default().parse::<std::net::IpAddr>() else {
        return false;
    };
    let prefix = parts.next();
    if parts.next().is_some() {
        return false;
    }
    match prefix {
        None => true,
        Some(prefix) => prefix.parse::<u8>().is_ok_and(|prefix| match address {
            std::net::IpAddr::V4(_) => prefix <= 32,
            std::net::IpAddr::V6(_) => prefix <= 128,
        }),
    }
}

fn print_usage() {
    println!(
            "Usage: product-os-vm [plan|doctor|build|up|down|logs|status|runtime-probe|mission-provision|mission-status|mission-freeze|mission-resume|mission-save|mission-teardown|vm-register|vm-status|vm-start|vm-stop|vm-suspend|vm-control-serve|vm-attach-admission-serve|vm-console-doctor]"
    );
    #[cfg(feature = "visual-chrome")]
    println!("Visual-browser fixture: visual-build | visual-up | visual-down | visual-logs | visual-status | visual-console-serve");
    println!("Required: PRODUCT_OS_VM_SOCKS5_PROXY, PRODUCT_OS_VM_PROXY_BYPASS, PRODUCT_OS_VM_GATEWAY_BYPASS");
    println!("VM registry: vm-register <id> oci | vm-register <id> utm <guest>; vm-status|vm-start|vm-stop|vm-suspend <id>");
    println!("Mission workloads: PRODUCT_OS_VM_MISSION_TEMPLATES=<host-owned JSON> mission-provision <id> <template> <workspace> [auto|containerd|docker]; mission-status|mission-freeze|mission-resume|mission-save|mission-teardown <id>");
    println!(
        "Local relay adapter: PRODUCT_OS_VM_CONTROL_SOCKET=<owner-only path> vm-control-serve"
    );
    println!(
        "VM console admission: PRODUCT_OS_VM_ATTACH_ADMISSION_SOCKET=<owner-only path> PRODUCT_OS_VM_ATTACH_PUBLIC_KEY_FILE=<owner-only PEM> PRODUCT_OS_VM_ATTACH_KEY_ID=<kid> PRODUCT_OS_VM_ATTACH_ISSUER=<issuer> PRODUCT_OS_VM_ATTACH_AUDIENCE=<audience> vm-attach-admission-serve"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FixedAttachGrantVerifier(VmAttachGrant);

    impl VmAttachGrantVerifier for FixedAttachGrantVerifier {
        fn verify(&self, encoded_grant: &str) -> Result<VmAttachGrant, Error> {
            (encoded_grant == "signed-attach-grant")
                .then_some(self.0.clone())
                .ok_or_else(|| invalid("VM attach grant signature is invalid"))
        }
    }

    struct FixedSignedAttachGrantVerifier(SignedVmAttachGrant);

    impl SignedVmAttachGrantDecoder for FixedSignedAttachGrantVerifier {
        fn verify(&self, encoded_grant: &str) -> Result<SignedVmAttachGrant, Error> {
            (encoded_grant == "relay-signed-attach-grant")
                .then_some(self.0.clone())
                .ok_or_else(|| invalid("signature is invalid"))
        }
    }

    struct RecordingConsoleSession;

    impl VmConsoleSession for RecordingConsoleSession {
        fn send_input(&mut self, _sequence: u64, input: VmConsoleInput) -> Result<(), Error> {
            input.validate()
        }

        fn poll_display_frame(
            &mut self,
            _maximum_bytes: usize,
        ) -> Result<Option<VmConsoleDisplayFrame>, Error> {
            Ok(None)
        }

        fn close(&mut self) -> Result<(), Error> {
            Ok(())
        }
    }

    struct RecordingConsoleFactory(std::sync::Arc<std::sync::atomic::AtomicUsize>);

    impl VmConsoleSessionFactory for RecordingConsoleFactory {
        type Session = RecordingConsoleSession;

        fn open(&self, attachment: &VmAttachment) -> Result<Self::Session, Error> {
            if attachment.vm_id != "owner_vm-console" || attachment.device_id != "device-console" {
                return Err(invalid("unexpected console attachment"));
            }
            self.0.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            Ok(RecordingConsoleSession)
        }
    }

    fn test_registry() -> VmRegistry {
        let directory = std::env::temp_dir().join(format!(
            "product-os-vm-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos()
        ));
        fs::create_dir_all(&directory).expect("create test registry");
        VmRegistry { directory }
    }

    #[test]
    fn accepts_an_ip_or_cidr_bypass_only() {
        assert!(valid_cidr_or_address("192.168.100.222"));
        assert!(valid_cidr_or_address("2001:db8::1/128"));
        assert!(!valid_cidr_or_address("gateway.example"));
        assert!(!valid_cidr_or_address("192.168.100.222/nope"));
        assert!(!valid_cidr_or_address("192.168.100.222/33"));
    }

    #[test]
    fn recognizes_actual_guest_addresses_not_utm_cli_exit_status() {
        assert_eq!(
            guest_ip_addresses("192.168.64.2\nfd00::2\n"),
            vec![
                "192.168.64.2".parse::<std::net::IpAddr>().unwrap(),
                "fd00::2".parse::<std::net::IpAddr>().unwrap()
            ]
        );
        assert!(guest_ip_addresses(
            "Error: The QEMU guest agent is not running or not installed on the guest."
        )
        .is_empty());
    }

    #[test]
    fn discovers_utmctl_beside_a_translocated_utm_process() {
        let listing = concat!(
            "  123 /private/var/folders/example/AppTranslocation/ABC/d/UTM.app/Contents/MacOS/UTM\n",
            "  456 /Applications/Other.app/Contents/MacOS/Other\n"
        );
        assert_eq!(
            utmctl_from_process_listing(listing).as_deref(),
            Some(
                "/private/var/folders/example/AppTranslocation/ABC/d/UTM.app/Contents/MacOS/utmctl"
            )
        );
        assert_eq!(utmctl_from_process_listing("no UTM here"), None);
    }

    #[test]
    fn requires_an_authenticated_socks5_endpoint() {
        assert!(valid_socks5_proxy(
            "socks5://relay:local-token@host.containers.internal:1081"
        ));
        assert!(!valid_socks5_proxy(
            "socks5://host.containers.internal:1081"
        ));
        assert!(!valid_socks5_proxy("https://relay:token@example.test"));
    }

    #[test]
    fn vm_records_round_trip_without_workload_or_credential_fields() {
        let record = VmRecord {
            id: "owner_vm-1".into(),
            runtime: VmRuntime::Utm,
            lifecycle: VmLifecycle::Stopped,
            utm_identifier: Some("Product OS Relay VM".into()),
        };
        let encoded = record.encode();
        assert!(!encoded.contains("SOCKS"));
        assert!(!encoded.contains("command="));
        assert_eq!(VmRecord::decode(&encoded).unwrap(), record);
    }

    #[test]
    fn saved_utm_state_is_a_durable_lifecycle_value() {
        let record = VmRecord {
            id: "saved_guest".into(),
            runtime: VmRuntime::Utm,
            lifecycle: VmLifecycle::Suspended,
            utm_identifier: Some("Saved guest".into()),
        };
        assert_eq!(VmRecord::decode(&record.encode()).unwrap(), record);
        assert_eq!(
            VmLifecycle::parse("suspended").unwrap(),
            VmLifecycle::Suspended
        );
    }

    #[test]
    fn rejects_unsafe_vm_ids_and_inconsistent_records() {
        assert!(validate_vm_id("valid_vm-01").is_ok());
        assert!(validate_vm_id("../escape").is_err());
        assert!(validate_vm_id("contains space").is_err());
        assert!(VmRecord::decode(
            "version=1\nid=vm\nruntime=oci\nlifecycle=stopped\nutm_identifier=unexpected\n"
        )
        .is_err());
    }

    #[test]
    fn attachment_requires_a_running_registered_vm_and_consumes_the_grant() {
        let registry = test_registry();
        registry
            .create(&VmRecord {
                id: "owner_vm-1".into(),
                runtime: VmRuntime::Oci,
                lifecycle: VmLifecycle::Running,
                utm_identifier: None,
            })
            .expect("register VM");
        let service = VmAttachService::new(
            registry,
            FixedAttachGrantVerifier(VmAttachGrant {
                id: "grant-1".into(),
                vm_id: "owner_vm-1".into(),
                device_id: "device-1".into(),
                expires_at_unix_seconds: 101,
                actions: vec!["attach".into(), "input".into()],
            }),
        );
        assert_eq!(
            service
                .attach("signed-attach-grant", "device-1", 100)
                .expect("attach"),
            VmAttachment {
                vm_id: "owner_vm-1".into(),
                device_id: "device-1".into(),
                session_id: "grant-1".into(),
                input_enabled: true,
            }
        );
        assert!(service
            .attach("signed-attach-grant", "device-1", 100)
            .is_err());
    }

    #[test]
    fn attachment_grant_marker_is_shared_across_host_service_instances() {
        let registry = test_registry();
        registry
            .create(&VmRecord {
                id: "owner_vm-shared".into(),
                runtime: VmRuntime::Oci,
                lifecycle: VmLifecycle::Running,
                utm_identifier: None,
            })
            .expect("register VM");
        let second_registry = VmRegistry {
            directory: registry.directory.clone(),
        };
        let grant = VmAttachGrant {
            id: "grant-shared".into(),
            vm_id: "owner_vm-shared".into(),
            device_id: "device-shared".into(),
            expires_at_unix_seconds: 101,
            actions: vec!["attach".into()],
        };
        let first = VmAttachService::new(registry, FixedAttachGrantVerifier(grant.clone()));
        let second = VmAttachService::new(second_registry, FixedAttachGrantVerifier(grant));

        assert!(first
            .attach("signed-attach-grant", "device-shared", 100)
            .is_ok());
        assert!(second
            .attach("signed-attach-grant", "device-shared", 100)
            .is_err());
    }

    #[test]
    fn console_opens_only_after_grant_admission_and_accepts_hid_events() {
        let registry = test_registry();
        registry
            .create(&VmRecord {
                id: "owner_vm-console".into(),
                runtime: VmRuntime::Oci,
                lifecycle: VmLifecycle::Running,
                utm_identifier: None,
            })
            .expect("register VM");
        let service = VmAttachService::new(
            registry,
            FixedAttachGrantVerifier(VmAttachGrant {
                id: "grant-console".into(),
                vm_id: "owner_vm-console".into(),
                device_id: "device-console".into(),
                expires_at_unix_seconds: 101,
                actions: vec!["attach".into(), "input".into()],
            }),
        );
        let opens = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let gateway =
            VmConsoleAttachmentGateway::new(service, RecordingConsoleFactory(opens.clone()));
        assert!(gateway
            .open("signed-attach-grant", "wrong-device", 100)
            .is_err());
        assert_eq!(opens.load(std::sync::atomic::Ordering::Acquire), 0);
        let (attachment, mut session) = gateway
            .open("signed-attach-grant", "device-console", 100)
            .expect("open constrained console");
        assert!(attachment.input_enabled);
        assert_eq!(opens.load(std::sync::atomic::Ordering::Acquire), 1);
        assert!(session
            .send_input(
                1,
                VmConsoleInput::Key {
                    usage_id: 4,
                    pressed: true,
                },
            )
            .is_ok());
        assert!(session
            .send_input(2, VmConsoleInput::PointerMove { x: 320, y: 240 })
            .is_ok());
        assert!(session
            .send_input(
                3,
                VmConsoleInput::PointerButton {
                    button: 0,
                    pressed: true,
                },
            )
            .is_err());
        assert!(VmConsoleDisplayFrame {
            sequence: 1,
            encoding: "jpeg".into(),
            key_frame: true,
            bytes: vec![1, 2, 3],
        }
        .validate(1_024)
        .is_ok());
        assert!(session.poll_display_frame(1_024).expect("poll").is_none());
        session.close().expect("close console");
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "requires a host that permits Unix-domain socket listeners"]
    fn unix_console_adapter_uses_fixed_socket_and_typed_frames() {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;

        let directory = std::env::temp_dir().join(format!(
            "pvm-c-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        fs::create_dir_all(&directory).expect("console directory");
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .expect("protect console directory");
        let socket = directory.join("owner_vm-unix.sock");
        let listener = UnixListener::bind(&socket).expect("console listener");
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))
            .expect("protect console socket");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept console client");
            let mut header = [0_u8; 4];
            stream.read_exact(&mut header).expect("input header");
            let mut input = vec![0_u8; u32::from_be_bytes(header) as usize];
            stream.read_exact(&mut input).expect("input frame");
            assert_eq!(input[0], 1);
            assert_eq!(u64::from_be_bytes(input[1..9].try_into().unwrap()), 1);
            assert_eq!(u16::from_be_bytes(input[9..11].try_into().unwrap()), 4);
            assert_eq!(input[11], 1);
            let mut display = Vec::new();
            display.push(16);
            display.extend_from_slice(&7_u64.to_be_bytes());
            display.push(1);
            display.push(1);
            display.extend_from_slice(&[9, 8, 7]);
            stream
                .write_all(&(display.len() as u32).to_be_bytes())
                .expect("display header");
            stream.write_all(&display).expect("display frame");
        });
        let factory = UnixVmConsoleSessionFactory::new(directory).expect("factory");
        let attachment = VmAttachment {
            vm_id: "owner_vm-unix".into(),
            device_id: "device".into(),
            session_id: "session".into(),
            input_enabled: true,
        };
        let mut session = factory.open(&attachment).expect("open fixed socket");
        session
            .send_input(
                1,
                VmConsoleInput::Key {
                    usage_id: 4,
                    pressed: true,
                },
            )
            .expect("send HID input");
        let mut display = None;
        for _ in 0..50 {
            display = session.poll_display_frame(1_024).expect("poll display");
            if display.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let display = display.expect("display frame received");
        assert_eq!(display.sequence, 7);
        assert_eq!(display.encoding, "jpeg");
        assert!(display.key_frame);
        assert_eq!(display.bytes, vec![9, 8, 7]);
        server.join().expect("console server");
    }

    #[test]
    fn attachment_rejects_expired_or_non_attach_grants() {
        let registry = test_registry();
        registry
            .create(&VmRecord {
                id: "owner_vm-2".into(),
                runtime: VmRuntime::Oci,
                lifecycle: VmLifecycle::Running,
                utm_identifier: None,
            })
            .expect("register VM");
        let expired = VmAttachService::new(
            registry,
            FixedAttachGrantVerifier(VmAttachGrant {
                id: "grant-2".into(),
                vm_id: "owner_vm-2".into(),
                device_id: "device-1".into(),
                expires_at_unix_seconds: 100,
                actions: vec!["attach".into()],
            }),
        );
        assert!(expired
            .attach("signed-attach-grant", "device-1", 100)
            .is_err());

        let registry = test_registry();
        registry
            .create(&VmRecord {
                id: "owner_vm-3".into(),
                runtime: VmRuntime::Oci,
                lifecycle: VmLifecycle::Running,
                utm_identifier: None,
            })
            .expect("register VM");
        let no_attach = VmAttachService::new(
            registry,
            FixedAttachGrantVerifier(VmAttachGrant {
                id: "grant-3".into(),
                vm_id: "owner_vm-3".into(),
                device_id: "device-1".into(),
                expires_at_unix_seconds: 101,
                actions: vec!["observe".into()],
            }),
        );
        assert!(no_attach
            .attach("signed-attach-grant", "device-1", 100)
            .is_err());
    }

    #[test]
    fn relay_signed_grants_bind_the_peer_authenticated_device() {
        let registry = test_registry();
        registry
            .create(&VmRecord {
                id: "owner_vm-4".into(),
                runtime: VmRuntime::Oci,
                lifecycle: VmLifecycle::Running,
                utm_identifier: None,
            })
            .expect("register VM");
        let signed_grant = SignedVmAttachGrant {
            version: SignedVmAttachGrant::VERSION,
            grant_id: "grant-4".into(),
            issuer: "gateway".into(),
            audience: "product-os-vm".into(),
            vm_id: "owner_vm-4".into(),
            device_id: "device-4".into(),
            actions: vec![VmAttachAction::Attach],
            issued_at_unix_seconds: 1,
            not_before_unix_seconds: 1,
            expires_at_unix_seconds: u64::MAX,
            nonce: "nonce-4".into(),
        };
        let verifier = SignedVmAttachGrantVerifier::new(
            FixedSignedAttachGrantVerifier(signed_grant),
            "gateway".into(),
            "product-os-vm".into(),
        )
        .expect("relay verifier adapter");
        let service = VmAttachService::new(registry, verifier);
        assert!(service
            .attach("relay-signed-attach-grant", "device-4", 1)
            .is_ok());

        let registry = test_registry();
        registry
            .create(&VmRecord {
                id: "owner_vm-5".into(),
                runtime: VmRuntime::Oci,
                lifecycle: VmLifecycle::Running,
                utm_identifier: None,
            })
            .expect("register VM");
        let signed_grant = SignedVmAttachGrant {
            version: SignedVmAttachGrant::VERSION,
            grant_id: "grant-5".into(),
            issuer: "gateway".into(),
            audience: "product-os-vm".into(),
            vm_id: "owner_vm-5".into(),
            device_id: "device-5".into(),
            actions: vec![VmAttachAction::Attach],
            issued_at_unix_seconds: 1,
            not_before_unix_seconds: 1,
            expires_at_unix_seconds: u64::MAX,
            nonce: "nonce-5".into(),
        };
        let verifier = SignedVmAttachGrantVerifier::new(
            FixedSignedAttachGrantVerifier(signed_grant),
            "gateway".into(),
            "product-os-vm".into(),
        )
        .expect("relay verifier adapter");
        let service = VmAttachService::new(registry, verifier);
        assert!(service
            .attach("relay-signed-attach-grant", "other-device", 1)
            .is_err());
    }

    #[test]
    fn local_control_protocol_accepts_only_fixed_operations_and_vm_ids() {
        assert_eq!(
            decode_vm_control_request(&[1, b'o', b'w', b'n', b'e', b'r', b'_', b'v', b'm'])
                .expect("status request"),
            (VmControlOperation::Status, "owner_vm")
        );
        assert_eq!(
            decode_vm_control_request(&[2, b'o', b'w', b'n', b'e', b'r', b'-', b'v', b'm'])
                .expect("start request"),
            (VmControlOperation::Start, "owner-vm")
        );
        assert_eq!(
            decode_vm_control_request(&[4, b'o', b'w', b'n', b'e', b'r', b'-', b'v', b'm'])
                .expect("suspend request"),
            (VmControlOperation::Suspend, "owner-vm")
        );
        assert!(decode_vm_control_request(&[5, b'o']).is_err());
        assert!(decode_vm_control_request(&[1, b'.', b'.']).is_err());
        assert!(decode_vm_control_request(&[]).is_err());
    }

    #[test]
    fn mission_runtime_names_preserve_containerd_as_one_operator_choice() {
        assert_eq!(ComposeRuntime::Nerdctl.probe_name(), "containerd");
        assert_eq!(ComposeRuntime::Colima.probe_name(), "containerd");
        assert_eq!(ComposeRuntime::Docker.probe_name(), "docker");
    }

    #[cfg(unix)]
    #[test]
    fn attachment_admission_response_is_bounded_and_credential_free() {
        let encoded = encode_vm_attachment(&VmAttachment {
            vm_id: "owner-vm".into(),
            device_id: "device-1".into(),
            session_id: "grant-1".into(),
            input_enabled: true,
        })
        .expect("encode attachment");
        assert_eq!(
            encoded,
            vec![
                8, b'o', b'w', b'n', b'e', b'r', b'-', b'v', b'm', 8, b'd', b'e', b'v', b'i', b'c',
                b'e', b'-', b'1', 7, b'g', b'r', b'a', b'n', b't', b'-', b'1', 1,
            ]
        );
    }
}
