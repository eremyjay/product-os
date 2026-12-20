//! Certificate operation errors.

use std::fmt;
use std::prelude::v1::*;

/// Errors from managed CA persistence, loading, and fingerprint computation.
#[derive(Debug)]
pub enum CertificateError {
    /// I/O failure reading or writing certificate files.
    Io(String),
    /// Failed to parse or generate certificate material.
    Parse(String),
    /// Both cert and key paths must exist together, or neither.
    PartialCaFiles {
        /// Path to the expected certificate file.
        cert_path: String,
        /// Path to the expected private key file.
        key_path: String,
    },
    /// Refusing to overwrite an existing CA key or certificate.
    RefuseOverwrite(String),
    /// CA key file has insecure permissions or is not a regular file.
    InsecureKeyFile(String),
    /// Managed CA storage directory has untrusted ownership or permissions.
    InsecureStoragePath(String),
    /// Home directory or storage path could not be resolved.
    PathResolution(String),
}

impl fmt::Display for CertificateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "certificate I/O error: {msg}"),
            Self::Parse(msg) => write!(f, "certificate parse error: {msg}"),
            Self::PartialCaFiles {
                cert_path,
                key_path,
            } => {
                write!(
                    f,
                    "both managed CA files must exist (cert={cert_path}, key={key_path})"
                )
            }
            Self::RefuseOverwrite(path) => write!(f, "refusing to overwrite existing file: {path}"),
            Self::InsecureKeyFile(msg) => write!(f, "insecure CA key file: {msg}"),
            Self::InsecureStoragePath(msg) => write!(f, "insecure managed CA storage path: {msg}"),
            Self::PathResolution(msg) => write!(f, "path resolution failed: {msg}"),
        }
    }
}

impl std::error::Error for CertificateError {}

impl From<std::io::Error> for CertificateError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}
