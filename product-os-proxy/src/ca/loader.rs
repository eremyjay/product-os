//! Resolve MITM root CA material from proxy configuration.

use std::path::PathBuf;

use product_os_security::certificates::{
    default_storage_dir, CaProfile, Certificates, CertificatesFormat, ManagedCa, ManagedCaConfig,
};
use product_os_utilities::ProductOSError;
use rcgen::KeyPair;
use tokio_rustls::rustls::pki_types::{pem::PemObject, CertificateDer};

use crate::config::NetworkProxyCertificateAuthority;
use crate::error::ProxyError;

/// Loaded root CA material and optional managed metadata.
pub struct LoadedCa {
    /// Certificate key material for MITM signing.
    pub certificates: Certificates,
    /// PEM bytes for serving or trust installation.
    pub cert_pem: Vec<u8>,
    /// Paths when loaded from managed or file storage.
    pub cert_path: Option<PathBuf>,
    /// Path to the CA private key when loaded from disk.
    pub key_path: Option<PathBuf>,
}

impl LoadedCa {
    /// Build a [`ManagedCaConfig`] from on-disk cert/key paths when both are known.
    pub fn to_managed_config(&self) -> Option<ManagedCaConfig> {
        let cert_path = self.cert_path.as_ref()?;
        let key_path = self.key_path.as_ref()?;
        Some(ManagedCaConfig {
            storage_dir: cert_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .to_path_buf(),
            cert_file: cert_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("ca.pem")
                .to_string(),
            key_file: key_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("ca.key")
                .to_string(),
            profile: CaProfile::development(),
        })
    }

    /// Load CA from explicit file paths.
    pub fn from_files(cert_file: String, key_file: String) -> Self {
        let certificates =
            Certificates::new_ca_from_file(cert_file.clone(), key_file.clone(), None);
        let cert_pem = certificates
            .certificates
            .first()
            .cloned()
            .unwrap_or_default();
        Self {
            certificates,
            cert_pem,
            cert_path: Some(PathBuf::from(cert_file)),
            key_path: Some(PathBuf::from(key_file)),
        }
    }

    fn from_files_observed(
        cert_file: &str,
        key_file: &str,
        trace: Option<&product_os_log_trace::LogTrace>,
    ) -> Result<Self, ProductOSError> {
        let read = |path: &str, is_key: bool| {
            std::fs::read(path).map_err(|error| {
                if let Some(trace) = trace {
                    let (cause, hint) = match (is_key, error.kind()) {
                        (true, std::io::ErrorKind::NotFound) => ("ca_key_missing", "The configured CA key file was missing. Check its availability."),
                        (false, std::io::ErrorKind::NotFound) => ("ca_cert_missing", "The configured CA certificate file was missing. Check its availability."),
                        (true, std::io::ErrorKind::PermissionDenied) => ("ca_key_permission", "Access to the configured CA key was denied. Review its ownership and permissions."),
                        (false, std::io::ErrorKind::PermissionDenied) => ("ca_cert_permission", "Access to the configured CA certificate was denied. Review file permissions."),
                        (true, _) => ("ca_key_read", "The configured CA key could not be read. Check file type and storage health."),
                        (false, _) => ("ca_cert_read", "The configured CA certificate could not be read. Check file type and storage health."),
                    };
                    crate::events::lifecycle_cause_failed(trace, crate::events::LifecycleStage::CaLoad, cause, hint);
                }
                ProductOSError::Io(error.to_string())
            })
        };
        let cert = read(cert_file, false)?;
        let key = read(key_file, true)?;
        Ok(Self {
            certificates: Certificates {
                certificates: vec![cert.clone()],
                private: key,
                format: CertificatesFormat::Pem,
            },
            cert_pem: cert,
            cert_path: Some(PathBuf::from(cert_file)),
            key_path: Some(PathBuf::from(key_file)),
        })
    }

    /// Load or create a managed CA using proxy configuration.
    pub fn from_managed(
        managed: &crate::config::NetworkProxyCertificateAuthorityManaged,
    ) -> Result<Self, ProductOSError> {
        Self::from_managed_observed(managed, None)
    }

    fn from_managed_observed(
        managed: &crate::config::NetworkProxyCertificateAuthorityManaged,
        trace: Option<&product_os_log_trace::LogTrace>,
    ) -> Result<Self, ProductOSError> {
        let storage_dir = managed
            .storage_path
            .as_ref()
            .map(|p| expand_tilde(p))
            .transpose()
            .map_err(|e| {
                if let Some(trace) = trace {
                    crate::events::lifecycle_cause_failed(trace, crate::events::LifecycleStage::CaLoad,
                        "ca_path_resolution", "The managed CA storage path could not be resolved. Check the configured location.");
                }
                ProductOSError::from(ProxyError::CertLoadFailed(e))
            })?
            .unwrap_or_else(|| {
                default_storage_dir().unwrap_or_else(|_| PathBuf::from(".product-os/proxy"))
            });

        let mut profile = CaProfile::development();
        if let Some(cn) = &managed.common_name {
            profile.common_name = cn.clone();
        }

        let config = ManagedCaConfig {
            storage_dir,
            cert_file: "ca.pem".to_string(),
            key_file: "ca.key".to_string(),
            profile,
        };

        let managed_ca = ManagedCa::load_or_create(&config).map_err(|error| {
            if let Some(trace) = trace {
                crate::events::certificate_failed(trace, crate::events::LifecycleStage::CaLoad, &error);
            }
            ProductOSError::from(ProxyError::CertLoadFailed(error.to_string()))
        })?;

        Ok(Self {
            certificates: managed_ca.certificates().clone(),
            cert_pem: managed_ca.cert_pem().to_vec(),
            cert_path: Some(managed_ca.cert_path().to_path_buf()),
            key_path: Some(managed_ca.key_path().to_path_buf()),
        })
    }
}

/// Resolve CA material from `certificateAuthority` configuration.
pub fn load_certificate_authority(
    ca_config: &NetworkProxyCertificateAuthority,
) -> Result<LoadedCa, ProductOSError> {
    load_certificate_authority_observed(ca_config, None)
}

pub(crate) fn load_certificate_authority_with_log_trace(
    ca_config: &NetworkProxyCertificateAuthority,
    trace: &product_os_log_trace::LogTrace,
) -> Result<LoadedCa, ProductOSError> {
    load_certificate_authority_observed(ca_config, Some(trace))
}

fn load_certificate_authority_observed(
    ca_config: &NetworkProxyCertificateAuthority,
    trace: Option<&product_os_log_trace::LogTrace>,
) -> Result<LoadedCa, ProductOSError> {
    let loaded = if let Some(files) = &ca_config.files {
        LoadedCa::from_files_observed(&files.cert_file, &files.key_file, trace)?
    } else if let Some(managed) = &ca_config.managed {
        if managed.enabled {
            LoadedCa::from_managed_observed(managed, trace)?
        } else {
            if let Some(trace) = trace {
                crate::events::lifecycle_cause_failed(trace, crate::events::LifecycleStage::CaLoad,
                    "managed_ca_disabled", "Managed CA storage is disabled and no explicit certificate files were configured.");
            }
            return Err(ProductOSError::from(ProxyError::NoCertsProvided));
        }
    } else {
        if let Some(trace) = trace {
            crate::events::lifecycle_cause_failed(trace, crate::events::LifecycleStage::CaLoad,
                "ca_configuration_empty", "No managed CA or certificate files were configured.");
        }
        return Err(ProductOSError::from(ProxyError::NoCertsProvided));
    };

    Ok(LoadedCa {
        certificates: normalize_pkcs8(loaded.certificates),
        ..loaded
    })
}

/// Ensure CA cert and private key are DER/PKCS#8 for the MITM builder.
fn normalize_pkcs8(mut certificates: Certificates) -> Certificates {
    if matches!(
        certificates.format,
        CertificatesFormat::Pkcs8 | CertificatesFormat::Der
    ) {
        return certificates;
    }

    let Some(cert_bytes) = certificates.certificates.first() else {
        return certificates;
    };

    let Ok(key_pem) = std::str::from_utf8(&certificates.private) else {
        return certificates;
    };

    if let (Some(Ok(cert_der)), Ok(key_pair)) = (
        CertificateDer::pem_slice_iter(cert_bytes).next(),
        KeyPair::from_pem(key_pem),
    ) {
        certificates.certificates[0] = cert_der.to_vec();
        certificates.private = key_pair.serialize_der();
        certificates.format = CertificatesFormat::Pkcs8;
    }

    certificates
}

fn expand_tilde(path: &str) -> Result<PathBuf, String> {
    if let Some(rest) = path.strip_prefix("~/") {
        let home = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .map_err(|_| "could not expand ~ in path".to_string())?;
        return Ok(PathBuf::from(home).join(rest));
    }
    if path == "~" {
        let home = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .map_err(|_| "could not expand ~".to_string())?;
        return Ok(PathBuf::from(home));
    }
    Ok(PathBuf::from(path))
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Capture(Mutex<Vec<String>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let mut values = self.0.lock().unwrap();
            values.push(event.descriptor.code.as_str().into());
            for field in event.fields {
                match field.value {
                    FieldValue::Code(value) => values.push(value.into()),
                    FieldValue::Explanation(value) => values.push(value.as_str().into()),
                    _ => panic!("unexpected CA diagnostic field"),
                }
            }
            Ok(())
        }
    }

    #[test]
    fn diagnostic_managed_ca_partial_files_preserve_cause_without_paths() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("ca.pem"), b"PRIVATE").unwrap();
        let config = NetworkProxyCertificateAuthority {
            managed: Some(crate::config::NetworkProxyCertificateAuthorityManaged {
                enabled: true,
                storage_path: Some(directory.path().display().to_string()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        assert!(load_certificate_authority_with_log_trace(&config, &trace).is_err());
        let values = capture.0.lock().unwrap();
        assert!(values.iter().any(|value| value == "ca_load"));
        assert!(values.iter().any(|value| value == "ca_files_partial"));
        assert!(!values.join(" ").contains(directory.path().to_str().unwrap()));
        assert!(!values.join(" ").contains("PRIVATE"));
    }

    #[test]
    fn diagnostic_explicit_ca_files_report_missing_certificate_and_key() {
        let directory = tempfile::tempdir().unwrap();
        let cert = directory.path().join("PRIVATE-cert.pem");
        let key = directory.path().join("PRIVATE-key.pem");
        let config = NetworkProxyCertificateAuthority {
            files: Some(crate::config::NetworkProxyCertificateAuthorityFiles {
                cert_file: cert.display().to_string(),
                key_file: key.display().to_string(),
            }),
            ..Default::default()
        };
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        assert!(load_certificate_authority_with_log_trace(&config, &trace).is_err());
        std::fs::write(&cert, b"PRIVATE").unwrap();
        assert!(load_certificate_authority_with_log_trace(&config, &trace).is_err());
        let values = capture.0.lock().unwrap();
        assert!(values.iter().any(|value| value == "ca_cert_missing"));
        assert!(values.iter().any(|value| value == "ca_key_missing"));
        assert!(!values.join(" ").contains("PRIVATE"));
        assert!(!values.join(" ").contains(directory.path().to_str().unwrap()));
    }
}
