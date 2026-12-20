//! Install the MITM proxy root CA into an ephemeral Gecko profile NSS database.
//!
//! Firefox keeps its own NSS certificate store (`cert9.db` / `key4.db`) per profile.
//! macOS System/login keychain trust does **not** apply to fresh `--profile` directories
//! before the first navigation, so automation must seed the profile NSS store directly.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use base64::Engine as _;
use serde_json::{json, Value};

use crate::config::NetworkProxy;

const CA_NICKNAME: &str = "Product OS Proxy CA";
const CA_PEM_FILENAME: &str = "product-os-proxy-ca.pem";
/// NSS trust flags for a root CA (SSL server, email, object signing).
const NSS_TRUST_FLAGS: &str = "C,C,C";
const CERTUTIL_TRUST_FLAGS: &str = "C,,";

/// Ensure the MITM root CA is trusted in `profile_path` before Firefox starts.
pub fn install_mitm_ca_in_profile(profile_path: &str, proxy_config: &Option<NetworkProxy>) {
    let Some(cert_pem) = load_mitm_ca_pem(proxy_config) else {
        return;
    };

    let mut methods = Vec::new();

    if install_via_distribution_certs(profile_path, &cert_pem) {
        methods.push("distribution/certs");
    }
    if install_via_policies(profile_path, &cert_pem) {
        methods.push("policies.Certificates.Install");
    }
    if install_via_certutil(profile_path, &cert_pem) {
        methods.push("certutil");
    }

    if methods.is_empty() {
    } else {
    }
}

fn load_mitm_ca_pem(proxy_config: &Option<NetworkProxy>) -> Option<Vec<u8>> {
    let proxy = proxy_config.as_ref().filter(|p| p.enable)?;
    let ca_config = proxy.certificate_authority.as_ref()?;
    let loaded = product_os_proxy::load_certificate_authority(ca_config).ok()?;
    let cert_path = loaded.cert_path?;
    if !cert_path.is_file() {
        return None;
    }
    match fs::read(&cert_path) {
        Ok(pem) => Some(pem),
        Err(_e) => None,
    }
}

/// Firefox imports PEM files from `{profile}/distribution/certs/` into the profile NSS DB on launch.
fn install_via_distribution_certs(profile_path: &str, cert_pem: &[u8]) -> bool {
    let dir = Path::new(profile_path).join("distribution/certs");
    if fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let dest = dir.join(CA_PEM_FILENAME);
    match fs::write(&dest, cert_pem) {
        Ok(()) => true,
        Err(_e) => false,
    }
}

/// Enterprise policy hook — imports the CA into the profile NSS store without certutil.
fn install_via_policies(profile_path: &str, cert_pem: &[u8]) -> bool {
    let distribution = Path::new(profile_path).join("distribution");
    if fs::create_dir_all(&distribution).is_err() {
        return false;
    }

    let policies_path = distribution.join("policies.json");
    let mut root: Value = if policies_path.is_file() {
        match fs::read_to_string(&policies_path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_| json!({ "policies": {} })),
            Err(_) => json!({ "policies": {} }),
        }
    } else {
        json!({ "policies": {} })
    };

    let policies = root
        .as_object_mut()
        .and_then(|r| r.get_mut("policies"))
        .and_then(|p| p.as_object_mut());
    let Some(policies) = policies else {
        return false;
    };

    let encoded = base64::engine::general_purpose::STANDARD.encode(cert_pem);
    policies.insert(
        "Certificates".to_string(),
        json!({
            "ImportEnterpriseRoots": true,
            "Install": [{
                "Base64": encoded,
                "Trust": NSS_TRUST_FLAGS
            }]
        }),
    );

    match fs::write(
        &policies_path,
        serde_json::to_string_pretty(&root).unwrap_or_default(),
    ) {
        Ok(()) => true,
        Err(_e) => false,
    }
}

/// Optional fallback when `certutil` is available (brew `nss`, Linux distro packages, etc.).
fn install_via_certutil(profile_path: &str, cert_pem: &[u8]) -> bool {
    let Some(certutil) = resolve_certutil() else {
        return false;
    };

    let tmp_pem = Path::new(profile_path).join(format!(".{CA_PEM_FILENAME}"));
    if fs::write(&tmp_pem, cert_pem).is_err() {
        return false;
    }

    let nss_dir = format!("sql:{profile_path}");
    let ok = if !nss_db_exists(profile_path) {
        run_certutil(&certutil, &["-N", "--empty-password", "-d", &nss_dir]).is_ok()
    } else {
        true
    } && {
        let _ = run_certutil(&certutil, &["-D", "-n", CA_NICKNAME, "-d", &nss_dir]);
        run_certutil(
            &certutil,
            &[
                "-A",
                "-n",
                CA_NICKNAME,
                "-t",
                CERTUTIL_TRUST_FLAGS,
                "-i",
                &tmp_pem.to_string_lossy(),
                "-d",
                &nss_dir,
            ],
        )
        .is_ok()
    };

    let _ = fs::remove_file(&tmp_pem);
    ok
}

fn run_certutil(certutil: &Path, args: &[&str]) -> Result<(), String> {
    match Command::new(certutil).args(args).output() {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(String::from_utf8_lossy(&out.stderr).into_owned()),
        Err(e) => Err(e.to_string()),
    }
}

fn resolve_certutil() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(path) = std::env::var("CERTUTIL") {
        candidates.push(PathBuf::from(path));
    }
    candidates.push(PathBuf::from("certutil"));
    candidates.push(PathBuf::from("/opt/homebrew/opt/nss/bin/certutil"));
    candidates.push(PathBuf::from("/usr/local/opt/nss/bin/certutil"));

    for candidate in candidates {
        if Command::new(&candidate).arg("-h").output().is_ok() {
            return Some(candidate);
        }
    }
    None
}

fn nss_db_exists(profile_path: &str) -> bool {
    let path = Path::new(profile_path);
    path.join("cert9.db").is_file()
        || path.join("cert8.db").is_file()
        || path.join("key4.db").is_file()
        || path.join("key3.db").is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_profile() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("gecko-nss-test-{nanos}"))
    }

    const SAMPLE_PEM: &str =
        "-----BEGIN CERTIFICATE-----\nMIIBkTCB+wIJAKHBfp\n-----END CERTIFICATE-----\n";

    #[test]
    fn distribution_certs_writes_pem() {
        let profile = temp_profile();
        fs::create_dir_all(&profile).unwrap();
        assert!(install_via_distribution_certs(
            &profile.to_string_lossy(),
            SAMPLE_PEM.as_bytes()
        ));
        let pem = profile.join("distribution/certs").join(CA_PEM_FILENAME);
        assert!(pem.is_file());
        let _ = fs::remove_dir_all(profile);
    }

    #[test]
    fn policies_install_merges_certificates_block() {
        let profile = temp_profile();
        fs::create_dir_all(&profile).unwrap();
        assert!(install_via_policies(
            &profile.to_string_lossy(),
            SAMPLE_PEM.as_bytes()
        ));
        let text = fs::read_to_string(profile.join("distribution/policies.json")).unwrap();
        let json: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            json["policies"]["Certificates"]["Install"][0]["Trust"],
            NSS_TRUST_FLAGS
        );
        assert!(json["policies"]["Certificates"]["Install"][0]["Base64"]
            .as_str()
            .is_some_and(|s| !s.is_empty()));
        let _ = fs::remove_dir_all(profile);
    }
}
