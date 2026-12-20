//! Certificate generation via **rcgen** (no OpenSSL).

#![allow(clippy::too_many_arguments)]

use std::prelude::v1::*;

#[cfg(feature = "file")]
use aws_lc_rs::signature::PqdsaKeyPair as QuantumDsaKeyPair;
use rcgen::{
    BasicConstraints, Certificate, CertificateParams, DistinguishedName, DnType,
    ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose, PKCS_ML_DSA_65,
};
use time::{Duration, OffsetDateTime};

use super::profile::CaProfile;
use super::{CertificateAlgorithms, Certificates, CertificatesFormat};

// rcgen can generate ML-DSA keys but its generic PEM importer does not
// recognize them. Use AWS-LC to import them and rcgen's SigningKey interface
// to issue certificates with the original key.
#[cfg(feature = "file")]
pub(super) enum ImportedSigningKey {
    MlDsa(QuantumDsaKeyPair),
    Classical(KeyPair),
}

#[cfg(feature = "file")]
impl ImportedSigningKey {
    pub(super) fn from_pem(pem: &str) -> Result<Self, rcgen::Error> {
        use aws_lc_rs::signature::ML_DSA_65_SIGNING;
        use rustls_pki_types::pem::PemObject;
        use rustls_pki_types::PrivatePkcs8KeyDer;

        if let Ok(der) = PrivatePkcs8KeyDer::from_pem_slice(pem.as_bytes()) {
            if let Ok(key) =
                QuantumDsaKeyPair::from_pkcs8(&ML_DSA_65_SIGNING, der.secret_pkcs8_der())
            {
                return Ok(Self::MlDsa(key));
            }
        }
        KeyPair::from_pem(pem).map(Self::Classical)
    }
}

#[cfg(feature = "file")]
impl rcgen::PublicKeyData for ImportedSigningKey {
    fn der_bytes(&self) -> &[u8] {
        use aws_lc_rs::signature::KeyPair as _;
        match self {
            Self::MlDsa(key) => key.public_key().as_ref(),
            Self::Classical(key) => rcgen::PublicKeyData::der_bytes(key),
        }
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        match self {
            Self::MlDsa(_) => &PKCS_ML_DSA_65,
            Self::Classical(key) => rcgen::PublicKeyData::algorithm(key),
        }
    }
}

#[cfg(feature = "file")]
impl rcgen::SigningKey for ImportedSigningKey {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        match self {
            Self::MlDsa(key) => {
                let mut signature = vec![0; 3309];
                let written = key
                    .sign(message, &mut signature)
                    .map_err(|_| rcgen::Error::RingUnspecified)?;
                signature.truncate(written);
                Ok(signature)
            }
            Self::Classical(key) => rcgen::SigningKey::sign(key, message),
        }
    }
}

fn subject_alt_hostnames(names: Option<Vec<String>>) -> Vec<String> {
    match names {
        Some(v) if !v.is_empty() => v,
        _ => vec!["localhost".to_string()],
    }
}

fn push_dn(dn: &mut DistinguishedName, entries: &[(String, String)]) {
    for (k, v) in entries {
        match k.as_str() {
            "CN" => {
                let _ = dn.push(DnType::CommonName, v.as_str());
            }
            "C" => {
                let _ = dn.push(DnType::CountryName, v.as_str());
            }
            "ST" | "S" => {
                let _ = dn.push(DnType::StateOrProvinceName, v.as_str());
            }
            "L" => {
                let _ = dn.push(DnType::LocalityName, v.as_str());
            }
            "O" => {
                let _ = dn.push(DnType::OrganizationName, v.as_str());
            }
            "OU" => {
                let _ = dn.push(DnType::OrganizationalUnitName, v.as_str());
            }
            _ => {}
        }
    }
}

fn validity_window(valid_for: Option<u32>) -> (OffsetDateTime, OffsetDateTime) {
    let days = valid_for.unwrap_or(365) as i64;
    let not_before = OffsetDateTime::now_utc();
    let not_after = not_before + Duration::days(days);
    (not_before, not_after)
}

fn generate_signing_key(
    algorithms: Option<CertificateAlgorithms>,
) -> Result<KeyPair, rcgen::Error> {
    match algorithms.unwrap_or_default() {
        CertificateAlgorithms::Default | CertificateAlgorithms::MlDsa65 => {
            KeyPair::generate_for(&PKCS_ML_DSA_65)
        }
        CertificateAlgorithms::EcdsaP256 => KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256),
    }
}

fn leaf_params(
    entries: &[(String, String)],
    names: Option<Vec<String>>,
    serial: Option<u32>,
    valid_for: Option<u32>,
) -> Result<CertificateParams, rcgen::Error> {
    let hosts = subject_alt_hostnames(names);
    let mut params = CertificateParams::new(hosts)?;
    push_dn(&mut params.distinguished_name, entries);
    if params.distinguished_name.get(&DnType::CommonName).is_none() {
        params
            .distinguished_name
            .push(DnType::CommonName, "localhost");
    }
    let (nb, na) = validity_window(valid_for);
    params.not_before = nb;
    params.not_after = na;
    if let Some(s) = serial {
        params.serial_number = Some((s as u64).into());
    }
    params.key_usages.push(KeyUsagePurpose::DigitalSignature);
    params
        .extended_key_usages
        .push(ExtendedKeyUsagePurpose::ServerAuth);
    Ok(params)
}

fn ca_params(
    entries: &[(String, String)],
    names: Option<Vec<String>>,
    serial: Option<u32>,
    valid_for: Option<u32>,
) -> Result<CertificateParams, rcgen::Error> {
    let hosts = subject_alt_hostnames(names);
    let mut params = CertificateParams::new(hosts)?;
    push_dn(&mut params.distinguished_name, entries);
    if params.distinguished_name.get(&DnType::CommonName).is_none() {
        params
            .distinguished_name
            .push(DnType::CommonName, "localhost");
    }
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let (nb, na) = validity_window(Some(valid_for.unwrap_or(365)));
    params.not_before = nb;
    params.not_after = na;
    if let Some(s) = serial {
        params.serial_number = Some((s as u64).into());
    }
    params.key_usages.push(KeyUsagePurpose::KeyCertSign);
    params.key_usages.push(KeyUsagePurpose::CrlSign);
    Ok(params)
}

fn encode_output(
    cert: &Certificate,
    key: &KeyPair,
    output_format: Option<CertificatesFormat>,
) -> (Vec<Vec<u8>>, Vec<u8>, CertificatesFormat) {
    let fmt = output_format.unwrap_or(CertificatesFormat::Pem);
    match fmt {
        CertificatesFormat::Pem => (
            vec![cert.pem().into_bytes()],
            key.serialize_pem().into_bytes(),
            CertificatesFormat::Pem,
        ),
        CertificatesFormat::Der | CertificatesFormat::Pkcs8 => (
            vec![cert.der().to_vec()],
            key.serialize_der(),
            CertificatesFormat::Pkcs8,
        ),
        CertificatesFormat::Raw => (
            vec![cert.der().to_vec()],
            key.serialize_der(),
            CertificatesFormat::Pkcs8,
        ),
    }
}

#[allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::missing_panics_doc
)]
impl Certificates {
    /// Create a new self-signed ML-DSA-65 certificate.
    pub fn new_self_signed(
        entries: Vec<(String, String)>,
        names: Option<Vec<String>>,
        algorithms: Option<CertificateAlgorithms>,
        serial: Option<u32>,
        valid_for: Option<u32>,
        output_format: Option<CertificatesFormat>,
    ) -> Self {
        let key_pair = generate_signing_key(algorithms).expect("generate ML-DSA-65 TLS key pair");
        let params = leaf_params(&entries, names, serial, valid_for).expect("leaf cert params");
        let cert = params
            .self_signed(&key_pair)
            .expect("self-signed certificate");
        let (certificates, private, format) = encode_output(&cert, &key_pair, output_format);
        Self {
            certificates,
            private,
            format,
        }
    }

    /// Create a new ML-DSA-65 CA certificate using the development profile.
    pub fn new_ca(
        entries: Vec<(String, String)>,
        names: Option<Vec<String>>,
        algorithms: Option<CertificateAlgorithms>,
        serial: Option<u32>,
        valid_for: Option<u32>,
        output_format: Option<CertificatesFormat>,
    ) -> Self {
        if entries.is_empty() && names.as_ref().is_none_or(|n| n.is_empty()) {
            let mut profile = CaProfile::development();
            if let Some(days) = valid_for {
                profile.valid_for_days = days;
            }
            return Self::new_ca_with_profile(&profile, output_format);
        }

        let key_pair = generate_signing_key(algorithms).expect("generate ML-DSA-65 CA key pair");
        let params = ca_params(&entries, names, serial, valid_for).expect("CA cert params");
        let cert = params
            .self_signed(&key_pair)
            .expect("self-signed CA certificate");
        let (certificates, private, format) = encode_output(&cert, &key_pair, output_format);
        Self {
            certificates,
            private,
            format,
        }
    }

    /// Create a new root CA using a [`CaProfile`].
    pub fn new_ca_with_profile(
        profile: &CaProfile,
        output_format: Option<CertificatesFormat>,
    ) -> Self {
        let key_pair = generate_signing_key(None).expect("generate ML-DSA-65 CA key pair");
        let params = profile.root_ca_params().expect("CA profile params");
        let cert = params
            .self_signed(&key_pair)
            .expect("self-signed CA certificate");
        let (certificates, private, format) = encode_output(&cert, &key_pair, output_format);
        Self {
            certificates,
            private,
            format,
        }
    }

    /// Load cert + key from PEM files (bytes are re-read; format follows `output_format` or PEM).
    #[cfg(feature = "file")]
    pub fn new_self_signed_from_file(
        cert_file: String,
        key_file: String,
        output_format: Option<CertificatesFormat>,
    ) -> Self {
        let cert = std::fs::read(&cert_file).expect("read certificate file");
        let key = std::fs::read(&key_file).expect("read private key file");
        let format = output_format.unwrap_or(CertificatesFormat::Pem);
        Self {
            certificates: vec![cert],
            private: key,
            format,
        }
    }

    /// Load CA cert + key from PEM files.
    #[cfg(feature = "file")]
    pub fn new_ca_from_file(
        cert_file: String,
        key_file: String,
        output_format: Option<CertificatesFormat>,
    ) -> Self {
        Certificates::new_self_signed_from_file(cert_file, key_file, output_format)
    }

    /// Issue a leaf certificate using a CA PEM on disk (rcgen).
    #[cfg(feature = "file")]
    pub fn new_signed_by_ca_from_file(
        ca_cert_file: String,
        ca_key_file: String,
        entries: Vec<(String, String)>,
        names: Option<Vec<String>>,
        algorithms: Option<CertificateAlgorithms>,
        serial: Option<u32>,
        valid_for: Option<u32>,
        output_format: Option<CertificatesFormat>,
    ) -> Self {
        let ca_pem = std::fs::read_to_string(&ca_cert_file).expect("read CA certificate PEM");
        let ca_key_pem = std::fs::read_to_string(&ca_key_file).expect("read CA key PEM");
        let ca_key = ImportedSigningKey::from_pem(&ca_key_pem).expect("parse CA private key");
        let ca_issuer = rcgen::Issuer::from_ca_cert_pem(&ca_pem, ca_key)
            .expect("parse CA certificate and signing key");

        let leaf_key = generate_signing_key(algorithms).expect("generate ML-DSA-65 leaf key");
        let params = leaf_params(&entries, names, serial, valid_for).expect("leaf params");
        let cert = params
            .signed_by(&leaf_key, &ca_issuer)
            .expect("sign leaf with CA");
        let (certificates, private, format) = encode_output(&cert, &leaf_key, output_format);
        Self {
            certificates,
            private,
            format,
        }
    }
}
