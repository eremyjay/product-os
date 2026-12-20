//! X.509 certificate material for TLS (`Certificates`, [`CertificatesFormat`]).
//! Generation uses **rcgen** and AWS-LC, with ML-DSA-65 signing.

use std::prelude::v1::*;

mod native;

#[cfg(feature = "certificates-managed")]
mod error;

#[cfg(feature = "certificates-managed")]
mod managed;

#[cfg(feature = "certificates")]
mod profile;

pub use rustls_pki_types::{
    CertificateDer, PrivateKeyDer, PrivatePkcs1KeyDer, PrivatePkcs8KeyDer, PrivateSec1KeyDer,
};

#[cfg(feature = "certificates")]
pub use profile::{
    CaProfile, DEVELOPMENT_CA_VALID_DAYS, SERVER_LEAF_MAX_VALID_DAYS,
    SERVER_LEAF_NOT_BEFORE_OFFSET_SECS,
};

#[cfg(feature = "certificates-managed")]
pub use error::CertificateError;

#[cfg(feature = "certificates-managed")]
pub use managed::{default_storage_dir, ManagedCa, ManagedCaConfig};

/// Portable algorithm selection for certificate generation.
///
/// Certificate signature algorithm selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CertificateAlgorithms {
    /// ML-DSA-65, standardized in FIPS 204.
    #[default]
    Default,
    /// Explicit ML-DSA-65 certificate signatures.
    MlDsa65,
    /// Classical ECDSA P-256 signatures for explicitly selected TLS deployments.
    EcdsaP256,
}

/// Certificate collection with multiple formats support
#[derive(Clone)]
pub struct Certificates {
    /// Vector of certificates (may contain a certificate chain)
    pub certificates: Vec<Vec<u8>>,
    /// The private key data
    pub private: Vec<u8>,
    /// The format of the certificates and private key
    pub format: CertificatesFormat,
}

/// Supported certificate and key formats
#[derive(Clone)]
pub enum CertificatesFormat {
    /// DER format (Distinguished Encoding Rules) - binary encoding
    Der,
    /// PEM format (Privacy-Enhanced Mail) - Base64 with headers
    Pem,
    /// PKCS#8 format for private keys
    Pkcs8,
    /// Raw format without any encoding
    Raw,
}
