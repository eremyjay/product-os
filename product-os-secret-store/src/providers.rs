//! External providers. Provider errors never include response bodies or secret material.
use crate::{private_directory, read_secret_file, valid_name, Secret, StoreError};
use base64::{engine::general_purpose::STANDARD, Engine};
use product_os_key_management::FileKeyManager;
use rand::{rngs::OsRng, RngCore};
use rustls::pki_types::{pem::PemObject, CertificateDer};
use serde::Deserialize;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

type Reply = (u16, Zeroizing<Vec<u8>>);
type Transport = fn(
    &str,
    &str,
    &str,
    &str,
    Option<&serde_json::Value>,
    Option<&Path>,
) -> Result<Reply, StoreError>;

fn secure_scheme(url: &url::Url) -> bool {
    url.scheme() == "https"
}

fn send_http(
    method: &str,
    url: &str,
    header: &str,
    token: &str,
    body: Option<&serde_json::Value>,
    ca_file: Option<&Path>,
) -> Result<Reply, StoreError> {
    let mut builder = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(20));
    if let Some(path) = ca_file {
        if !path.is_absolute() {
            return Err(StoreError::Invalid);
        }
        let pem = std::fs::read(path).map_err(|_| StoreError::Unavailable)?;
        if pem.len() > 1024 * 1024 {
            return Err(StoreError::Invalid);
        }
        let mut roots = rustls::RootCertStore::empty();
        for cert in CertificateDer::pem_slice_iter(&pem) {
            roots
                .add(cert.map_err(|_| StoreError::Invalid)?)
                .map_err(|_| StoreError::Invalid)?;
        }
        if roots.is_empty() {
            return Err(StoreError::Invalid);
        }
        // Select the same provider as ureq's portable default explicitly.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let tls = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(provider))
            .with_safe_default_protocol_versions()
            .map_err(|_| StoreError::Invalid)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        builder = builder.tls_config(std::sync::Arc::new(tls));
    }
    let agent = builder.build();
    let request = agent.request(method, url).set(header, token);
    let response = match body {
        Some(body) => {
            let json =
                Zeroizing::new(serde_json::to_string(body).map_err(|_| StoreError::Invalid)?);
            request
                .set("Content-Type", "application/json")
                .send_string(&json)
        }
        None => request.call(),
    };
    let response = match response {
        Ok(response) | Err(ureq::Error::Status(_, response)) => response,
        Err(_) => return Err(StoreError::Unavailable),
    };
    let status = response.status();
    let mut bytes = Zeroizing::new(Vec::new());
    if method == "GET" && (200..300).contains(&status) {
        response
            .into_reader()
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| StoreError::Unavailable)?;
        if bytes.len() > 4 * 1024 * 1024 {
            return Err(StoreError::Invalid);
        }
    }
    Ok((status, bytes))
}

fn response_json(method: &str, status: u16, bytes: &[u8]) -> Result<serde_json::Value, StoreError> {
    match status {
        404 => Err(StoreError::NotFound),
        200..=299 if method == "GET" => {
            serde_json::from_slice(bytes).map_err(|_| StoreError::Invalid)
        }
        200..=299 => Ok(serde_json::Value::Null),
        _ => Err(StoreError::Unavailable),
    }
}

pub(crate) fn run(command: Command, input: &[u8]) -> Result<(bool, Vec<u8>), StoreError> {
    run_with_timeout(command, input, Duration::from_secs(60))
}

fn run_with_timeout(
    mut command: Command,
    input: &[u8],
    timeout: Duration,
) -> Result<(bool, Vec<u8>), StoreError> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().map_err(|_| StoreError::Unavailable)?;
    let mut stdin = child.stdin.take().ok_or(StoreError::Unavailable)?;
    let input = Zeroizing::new(input.to_vec());
    let (write_tx, write_rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let _ = write_tx.send(stdin.write_all(&input));
    });
    let stdout = child.stdout.take().ok_or(StoreError::Unavailable)?;
    let (read_tx, read_rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut output = Vec::new();
        let result = stdout
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut output)
            .map(|_| output);
        let _ = read_tx.send(result);
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|_| StoreError::Unavailable)? {
            Some(status) => break status,
            None if start.elapsed() < timeout => thread::sleep(Duration::from_millis(20)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(StoreError::Unavailable);
            }
        }
    };
    // A child can exit while a descendant still holds a pipe open. Bound the
    // pipe waits by the same deadline as the process itself.
    let written = write_rx
        .recv_timeout(timeout.saturating_sub(start.elapsed()))
        .map_err(|_| StoreError::Unavailable)?;
    let output = read_rx
        .recv_timeout(timeout.saturating_sub(start.elapsed()))
        .map_err(|_| StoreError::Unavailable)?
        .map_err(|_| StoreError::Unavailable)?;
    if output.len() > 4 * 1024 * 1024 || (status.success() && written.is_err()) {
        return Err(StoreError::Unavailable);
    }
    Ok((status.success(), output))
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HardwareConfig {
    pub wrapped_root_file: PathBuf,
    pub public_key_uri: String,
    pub private_key_uri: String,
    pub openssl: PathBuf,
    pub provider: String,
}
impl HardwareConfig {
    pub(crate) fn validate(&self) -> Result<(), StoreError> {
        let uri_ok = |s: &str| {
            s.starts_with("pkcs11:")
                && s.len() > 7
                && !s.contains(['?', '#', '\n', '\r'])
                && s.bytes().all(|b| b.is_ascii_graphic())
                && !s.to_ascii_lowercase().contains("pin-")
        };
        if !self.openssl.is_absolute()
            || !self.wrapped_root_file.is_absolute()
            || !uri_ok(&self.public_key_uri)
            || !uri_ok(&self.private_key_uri)
            || !valid_name(&self.provider)
        {
            return Err(StoreError::Invalid);
        }
        private_directory(self.wrapped_root_file.parent().ok_or(StoreError::Invalid)?)
    }
    fn crypt(&self, encrypt: bool, input: &[u8]) -> Result<Vec<u8>, StoreError> {
        self.validate()?;
        let mut cmd = Command::new(&self.openssl);
        cmd.args([
            "pkeyutl",
            if encrypt { "-encrypt" } else { "-decrypt" },
            "-provider",
            "default",
            "-provider",
            &self.provider,
        ]);
        if encrypt {
            cmd.arg("-pubin");
        }
        cmd.args([
            "-inkey",
            if encrypt {
                &self.public_key_uri
            } else {
                &self.private_key_uri
            },
            "-pkeyopt",
            "rsa_padding_mode:oaep",
            "-pkeyopt",
            "rsa_oaep_md:sha256",
            "-pkeyopt",
            "rsa_mgf1_md:sha256",
        ]);
        let (success, output) = run(cmd, input)?;
        if !success {
            return Err(StoreError::Unavailable);
        }
        Ok(output)
    }
    pub(crate) fn manager(&self, keyring: &Path) -> Result<FileKeyManager, StoreError> {
        let wrapped = read_secret_file(&self.wrapped_root_file)?;
        let root = Zeroizing::new(self.crypt(false, &wrapped)?);
        let bytes: [u8; 32] = root
            .as_slice()
            .try_into()
            .map_err(|_| StoreError::Invalid)?;
        FileKeyManager::open_with_root(bytes, keyring).map_err(|_| StoreError::Unavailable)
    }
    pub(crate) fn initialize(&self) -> Result<(), StoreError> {
        self.validate()?;
        let mut root = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(root.as_mut());
        let wrapped = self.crypt(true, root.as_ref())?;
        // Verify the hardware can unwrap before committing a new root.
        let check = Zeroizing::new(self.crypt(false, &wrapped)?);
        if check.as_slice() != root.as_ref() {
            return Err(StoreError::Unavailable);
        }
        let dir = self.wrapped_root_file.parent().ok_or(StoreError::Invalid)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|_| StoreError::Unavailable)?;
        temp.write_all(&wrapped)
            .and_then(|_| temp.as_file().sync_all())
            .map_err(|_| StoreError::Unavailable)?;
        temp.persist_noclobber(&self.wrapped_root_file)
            .map_err(|_| StoreError::Exists)?;
        std::fs::File::open(dir)
            .and_then(|f| f.sync_all())
            .map_err(|_| StoreError::Unavailable)
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SecretServiceConfig {
    pub executable: PathBuf,
    pub service: String,
    pub lock_directory: PathBuf,
}
impl SecretServiceConfig {
    pub(crate) fn validate(&self) -> Result<(), StoreError> {
        if !self.executable.is_absolute() || !valid_name(&self.service) {
            return Err(StoreError::Invalid);
        }
        private_directory(&self.lock_directory)
    }
    fn command(&self, operation: &str, name: &str) -> Result<Command, StoreError> {
        if !valid_name(name) {
            return Err(StoreError::Invalid);
        }
        let mut cmd = Command::new(&self.executable);
        cmd.arg(operation);
        if operation == "store" {
            cmd.arg(format!("--label=Product OS {}", self.service));
        }
        cmd.args(["product-os-service", &self.service, "product-os-name", name]);
        Ok(cmd)
    }
    fn lock(&self) -> Result<std::fs::File, StoreError> {
        use fs2::FileExt;
        self.validate()?;
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let file = options
            .open(self.lock_directory.join(".secret-service.lock"))
            .map_err(|_| StoreError::Unavailable)?;
        file.lock_exclusive().map_err(|_| StoreError::Unavailable)?;
        Ok(file)
    }
    pub(crate) fn get(&self, name: &str) -> Result<Secret, StoreError> {
        let (ok, bytes) = run(self.command("lookup", name)?, &[])?;
        let bytes = Zeroizing::new(bytes);
        if !ok {
            return Err(StoreError::Unavailable);
        }
        let encoded = std::str::from_utf8(&bytes)
            .map_err(|_| StoreError::Invalid)?
            .trim_end_matches('\n');
        STANDARD
            .decode(encoded)
            .map(Secret::new)
            .map_err(|_| StoreError::Invalid)
    }
    pub(crate) fn put(&self, name: &str, secret: &Secret, replace: bool) -> Result<(), StoreError> {
        let _lock = self.lock()?;
        if !replace {
            match self.get(name) {
                Ok(_) => return Err(StoreError::Exists),
                // secret-tool uses exit 1 for both missing items and service failures.
                Err(_) => return Err(StoreError::Unsupported),
            }
        }
        let encoded = Zeroizing::new(STANDARD.encode(secret.expose()));
        let (ok, _) = run(self.command("store", name)?, encoded.as_bytes())?;
        if ok {
            Ok(())
        } else {
            Err(StoreError::Unavailable)
        }
    }
    pub(crate) fn delete(&self, name: &str) -> Result<(), StoreError> {
        let _lock = self.lock()?;
        let (ok, _) = run(self.command("clear", name)?, &[])?;
        if ok {
            Ok(())
        } else {
            Err(StoreError::Unavailable)
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VaultConfig {
    pub address: String,
    pub mount: String,
    pub prefix: String,
    pub token_file: PathBuf,
    pub ca_file: Option<PathBuf>,
}
impl VaultConfig {
    pub(crate) fn validate(&self) -> Result<(), StoreError> {
        let url = url::Url::parse(&self.address).map_err(|_| StoreError::Invalid)?;
        if !secure_scheme(&url)
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
            || !valid_name(&self.mount)
            || !valid_name(&self.prefix)
            || !self.token_file.is_absolute()
            || self.ca_file.as_ref().is_some_and(|p| !p.is_absolute())
        {
            return Err(StoreError::Invalid);
        }
        Ok(())
    }
    fn request(
        &self,
        method: &str,
        section: &str,
        name: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, StoreError> {
        self.request_using(method, section, name, body, send_http)
    }
    fn request_using(
        &self,
        method: &str,
        section: &str,
        name: &str,
        body: Option<&serde_json::Value>,
        send: Transport,
    ) -> Result<serde_json::Value, StoreError> {
        self.validate()?;
        if !valid_name(name) {
            return Err(StoreError::Invalid);
        }
        let token =
            Secret::from_private_file(&self.token_file).map_err(|_| StoreError::Unavailable)?;
        let token = std::str::from_utf8(token.expose())
            .map_err(|_| StoreError::Invalid)?
            .trim();
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(StoreError::Invalid);
        }
        let url = format!(
            "{}/v1/{}/{}/{}/{}",
            self.address.trim_end_matches('/'),
            self.mount,
            section,
            self.prefix,
            name
        );
        let (status, bytes) = send(
            method,
            &url,
            "X-Vault-Token",
            token,
            body,
            self.ca_file.as_deref(),
        )?;
        if status == 400 && body.is_some_and(|v| v["options"]["cas"].is_number()) {
            return Err(if body.is_some_and(|v| v["options"]["cas"] == 0) {
                StoreError::Exists
            } else {
                StoreError::Conflict
            });
        }
        response_json(method, status, &bytes)
    }
    pub(crate) fn get(&self, name: &str) -> Result<Secret, StoreError> {
        let value = self.request("GET", "data", name, None)?;
        let encoded = value["data"]["data"]["value"]
            .as_str()
            .ok_or(StoreError::Invalid)?;
        STANDARD
            .decode(encoded)
            .map(Secret::new)
            .map_err(|_| StoreError::Invalid)
    }
    pub(crate) fn put(&self, name: &str, secret: &Secret, replace: bool) -> Result<(), StoreError> {
        let version = if replace {
            match self.request("GET", "metadata", name, None) {
                Ok(meta) => meta["data"]["current_version"]
                    .as_u64()
                    .ok_or(StoreError::Invalid)?,
                Err(StoreError::NotFound) => 0,
                Err(error) => return Err(error),
            }
        } else {
            0
        };
        let body = serde_json::json!({
            "data": {"value": STANDARD.encode(secret.expose())},
            "options": {"cas": version}
        });
        self.request("POST", "data", name, Some(&body)).map(|_| ())
    }
    pub(crate) fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.request("DELETE", "metadata", name, None).map(|_| ())
    }
}

/// Azure Key Vault uses an externally refreshed access-token file.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AzureConfig {
    pub address: String,
    pub namespace: String,
    pub token_file: PathBuf,
    pub ca_file: Option<PathBuf>,
}
impl AzureConfig {
    pub(crate) fn validate(&self) -> Result<(), StoreError> {
        let url = url::Url::parse(&self.address).map_err(|_| StoreError::Invalid)?;
        if !secure_scheme(&url)
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
            || !valid_name(&self.namespace)
            || !self.token_file.is_absolute()
            || self.ca_file.as_ref().is_some_and(|p| !p.is_absolute())
        {
            return Err(StoreError::Invalid);
        }
        Ok(())
    }
    fn request(
        &self,
        method: &str,
        name: &str,
        secret: Option<&Secret>,
    ) -> Result<serde_json::Value, StoreError> {
        self.request_using(method, name, secret, send_http)
    }
    fn request_using(
        &self,
        method: &str,
        name: &str,
        secret: Option<&Secret>,
        send: Transport,
    ) -> Result<serde_json::Value, StoreError> {
        self.validate()?;
        if !valid_name(name) {
            return Err(StoreError::Invalid);
        }
        let token =
            Secret::from_private_file(&self.token_file).map_err(|_| StoreError::Unavailable)?;
        let token = std::str::from_utf8(token.expose())
            .map_err(|_| StoreError::Invalid)?
            .trim();
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(StoreError::Invalid);
        }
        // Azure secret names have a restricted alphabet and are case-insensitive.
        let key = blake3::hash(format!("{}\0{}", self.namespace, name).as_bytes()).to_hex();
        let url = format!(
            "{}/secrets/pos-{key}?api-version=7.4",
            self.address.trim_end_matches('/')
        );
        let body =
            secret.map(|secret| serde_json::json!({"value": STANDARD.encode(secret.expose())}));
        let bearer = Zeroizing::new(format!("Bearer {token}"));
        let (status, bytes) = send(
            method,
            &url,
            "Authorization",
            &bearer,
            body.as_ref(),
            self.ca_file.as_deref(),
        )?;
        response_json(method, status, &bytes)
    }
    pub(crate) fn get(&self, name: &str) -> Result<Secret, StoreError> {
        let value = self.request("GET", name, None)?;
        let encoded = value["value"].as_str().ok_or(StoreError::Invalid)?;
        STANDARD
            .decode(encoded)
            .map(Secret::new)
            .map_err(|_| StoreError::Invalid)
    }
    pub(crate) fn put(&self, name: &str, secret: &Secret, replace: bool) -> Result<(), StoreError> {
        // The set API creates a new version and has no atomic create-only condition.
        if !replace {
            return Err(StoreError::Unsupported);
        }
        self.request("PUT", name, Some(secret)).map(|_| ())
    }
    pub(crate) fn delete(&self, name: &str) -> Result<(), StoreError> {
        // Azure applies its configured soft-delete and purge-protection policy.
        self.request("DELETE", name, None).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn command_timeout_includes_inherited_pipes() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "sleep 1 & exit 0"]);
        assert!(matches!(
            run_with_timeout(command, &[], Duration::from_millis(100)),
            Err(StoreError::Unavailable)
        ));
    }
    fn vault_transport(
        method: &str,
        url: &str,
        header: &str,
        token: &str,
        body: Option<&serde_json::Value>,
        _: Option<&Path>,
    ) -> Result<Reply, StoreError> {
        assert_eq!(header, "X-Vault-Token");
        assert_eq!(token, "synthetic");
        assert_eq!(url, "https://vault.example/v1/secret/data/test/name");
        if method == "POST" {
            assert_eq!(body.unwrap()["options"]["cas"], 0);
        }
        Ok((
            200,
            Zeroizing::new(br#"{"data":{"data":{"value":"AP8="}}}"#.to_vec()),
        ))
    }
    fn azure_transport(
        method: &str,
        url: &str,
        header: &str,
        token: &str,
        body: Option<&serde_json::Value>,
        _: Option<&Path>,
    ) -> Result<Reply, StoreError> {
        assert_eq!(header, "Authorization");
        assert_eq!(token, "Bearer synthetic");
        assert!(
            url.starts_with("https://vault.example/secrets/pos-")
                && url.ends_with("?api-version=7.4")
        );
        if method == "PUT" {
            assert_eq!(body.unwrap()["value"], "AP8=");
        }
        Ok((200, Zeroizing::new(br#"{"value":"AP8="}"#.to_vec())))
    }
    #[cfg(unix)]
    #[test]
    fn remote_request_construction_uses_scoped_paths_and_private_tokens() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let token = dir.path().join("token");
        fs::write(&token, b"synthetic").unwrap();
        fs::set_permissions(&token, fs::Permissions::from_mode(0o600)).unwrap();
        let vault = VaultConfig {
            address: "https://vault.example".into(),
            mount: "secret".into(),
            prefix: "test".into(),
            token_file: token.clone(),
            ca_file: None,
        };
        let body = serde_json::json!({"data":{"value":"AP8="},"options":{"cas":0}});
        assert!(vault
            .request_using("POST", "data", "name", Some(&body), vault_transport)
            .is_ok());
        assert_eq!(
            vault
                .request_using("GET", "data", "name", None, vault_transport)
                .unwrap()["data"]["data"]["value"],
            "AP8="
        );
        let azure = AzureConfig {
            address: "https://vault.example".into(),
            namespace: "test".into(),
            token_file: token,
            ca_file: None,
        };
        assert!(azure
            .request_using(
                "PUT",
                "name",
                Some(&Secret::new(vec![0, 255])),
                azure_transport
            )
            .is_ok());
        assert_eq!(
            azure
                .request_using("GET", "name", None, azure_transport)
                .unwrap()["value"],
            "AP8="
        );
    }
    #[test]
    fn responses_fail_closed() {
        assert!(matches!(
            response_json("GET", 404, b""),
            Err(StoreError::NotFound)
        ));
        assert!(matches!(
            response_json("GET", 403, b"secret"),
            Err(StoreError::Unavailable)
        ));
        assert!(matches!(
            response_json("GET", 302, b""),
            Err(StoreError::Unavailable)
        ));
        assert!(matches!(
            response_json("GET", 200, b"invalid"),
            Err(StoreError::Invalid)
        ));
        assert_eq!(
            response_json("GET", 200, br#"{"value":"test"}"#).unwrap()["value"],
            "test"
        );
        assert!(response_json("DELETE", 204, b"").is_ok());
    }
}
