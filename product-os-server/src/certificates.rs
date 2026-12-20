//! Certificate configuration and setup module
//!
//! This module provides functionality to configure TLS certificates for the server.
//! It supports both self-signed certificates and certificates signed by a Certificate Authority (CA).
//!
//! # Certificate Types
//!
//! - **Self-Signed**: Automatically generated certificates for development or testing
//! - **CA-Signed**: Certificates signed by a trusted Certificate Authority for production use
//!
//! # Configuration
//!
//! Certificates can be configured through the `product_os_configuration::Certificate` struct,
//! which allows specifying:
//! - File paths for existing certificate and key files
//! - Subject entries (organization, common name, etc.)
//! - Subject alternative names
//! - Serial number and validity period

use crate::config::{Certificate, CertificateFilesKind};
use alloc::{borrow::ToOwned, string::String, vec};
use product_os_log_trace::LogTrace;
use product_os_security::certificates::Certificates;
use serde_json::Value;

pub struct ProductOSServerCertificates {}

impl ProductOSServerCertificates {
    pub fn setup_certificates(certificate_config: &Option<Certificate>) -> Certificates {
        Self::setup_certificates_with_log_trace(certificate_config, LogTrace::noop())
    }

    /// Sets up TLS certificates and reports the selected certificate path through an explicit hook.
    pub fn setup_certificates_with_log_trace(
        certificate_config: &Option<Certificate>,
        log_trace: LogTrace,
    ) -> Certificates {
        Self::setup_certificates_with_mode(certificate_config, log_trace, crate::TlsMode::Quantum)
    }

    pub(crate) fn setup_certificates_with_mode(
        certificate_config: &Option<Certificate>,
        log_trace: LogTrace,
        mode: crate::TlsMode,
    ) -> Certificates {
        let algorithm = match mode {
            crate::TlsMode::Quantum => None,
            crate::TlsMode::Classical => {
                Some(product_os_security::certificates::CertificateAlgorithms::EcdsaP256)
            }
        };
        match &certificate_config {
            None => {
                crate::events::emit_operation_completed(
                    &log_trace,
                    "tls_certificate",
                    "self_signed_generated",
                );
                Certificates::new_self_signed(
                    vec![],
                    Some(vec![String::from("localhost"), String::from("127.0.0.1")]),
                    algorithm,
                    None,
                    None,
                    None,
                )
            }
            Some(cert_config) => {
                let file_kind = match &cert_config.file_kind {
                    None => &CertificateFilesKind::SelfSigned,
                    Some(file_kind) => file_kind,
                };

                let entries = {
                    let mut entries = vec![];
                    match &cert_config.entries {
                        None => {}
                        Some(config_entries) => {
                            for entry in config_entries {
                                for (key, value) in entry {
                                    if let Value::String(val) = value {
                                        entries.push((key.to_owned(), val.to_owned()))
                                    }
                                }
                            }
                        }
                    }
                    entries
                };

                let names = cert_config
                    .names
                    .as_ref()
                    .map(|config_names| config_names.to_owned());

                let serial = cert_config.serial.as_ref().map(|serial| serial.to_owned());

                let valid_for = cert_config
                    .valid_for
                    .as_ref()
                    .map(|valid_for| valid_for.to_owned());

                match file_kind {
                    CertificateFilesKind::SelfSigned => match &cert_config.files {
                        Some(files) => {
                            crate::events::emit_operation_completed(
                                &log_trace,
                                "tls_certificate",
                                "self_signed_loaded",
                            );
                            Certificates::new_self_signed_from_file(
                                files.cert_file.to_owned(),
                                files.key_file.to_owned(),
                                None,
                            )
                        }
                        None => {
                            crate::events::emit_operation_completed(
                                &log_trace,
                                "tls_certificate",
                                "self_signed_generated",
                            );
                            Certificates::new_self_signed(
                                entries, names, algorithm, serial, valid_for, None,
                            )
                        }
                    },
                    CertificateFilesKind::CA => {
                        match &cert_config.files {
                            Some(files) => {
                                crate::events::emit_operation_completed(
                                    &log_trace,
                                    "tls_certificate",
                                    "ca_signed_loaded",
                                );
                                Certificates::new_signed_by_ca_from_file(
                                    files.cert_file.to_owned(),
                                    files.key_file.to_owned(),
                                    entries,
                                    names,
                                    None,
                                    serial,
                                    valid_for,
                                    None,
                                )
                            }
                            None => {
                                // If CA is specified but no files provided, fall back to self-signed
                                crate::events::emit_configuration_warning(
                                    &log_trace,
                                    "tls_certificate",
                                    "ca_files_missing_using_self_signed",
                                );
                                Certificates::new_self_signed(
                                    entries, names, algorithm, serial, valid_for, None,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}
