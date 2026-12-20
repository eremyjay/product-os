//! CA and leaf certificate profiles aligned with mkcert-style development CAs.

use std::net::IpAddr;
use std::prelude::v1::*;

use rcgen::string::Ia5String;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyUsagePurpose, SanType,
};
use time::{Duration, OffsetDateTime};

/// Default root CA validity in days (10 years, mkcert-equivalent).
pub const DEVELOPMENT_CA_VALID_DAYS: u32 = 3650;

/// Maximum leaf certificate validity in days (Apple compatibility, <825 days).
pub const SERVER_LEAF_MAX_VALID_DAYS: i64 = 825;

/// Seconds to backdate leaf `not_before` for clock skew tolerance.
pub const SERVER_LEAF_NOT_BEFORE_OFFSET_SECS: i64 = 60;

/// Preset X.509 profiles for certificate generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaProfile {
    /// Common name for the root CA certificate.
    pub common_name: String,
    /// Organization name.
    pub organization: String,
    /// Organizational unit (typically user@hostname).
    pub organizational_unit: String,
    /// Root CA validity in days.
    pub valid_for_days: u32,
}

impl Default for CaProfile {
    fn default() -> Self {
        Self::development()
    }
}

impl CaProfile {
    /// mkcert-equivalent development root CA profile.
    #[must_use]
    pub fn development() -> Self {
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "user".to_string());
        let hostname = std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .unwrap_or_else(|_| "localhost".to_string());

        Self {
            common_name: format!("Product OS development CA"),
            organization: "Product OS".to_string(),
            organizational_unit: format!("{user}@{hostname}"),
            valid_for_days: DEVELOPMENT_CA_VALID_DAYS,
        }
    }

    /// Build rcgen parameters for a self-signed root CA.
    pub fn root_ca_params(&self) -> Result<CertificateParams, rcgen::Error> {
        let mut params = CertificateParams::new(vec![])?;
        params.distinguished_name = DistinguishedName::new();
        params
            .distinguished_name
            .push(DnType::CommonName, self.common_name.as_str());
        params
            .distinguished_name
            .push(DnType::OrganizationName, self.organization.as_str());
        params.distinguished_name.push(
            DnType::OrganizationalUnitName,
            self.organizational_unit.as_str(),
        );

        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        let not_before = OffsetDateTime::now_utc();
        params.not_before = not_before;
        params.not_after = not_before + Duration::days(i64::from(self.valid_for_days));
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
        Ok(params)
    }

    /// Build rcgen parameters for a MITM server leaf certificate for `host`.
    pub fn server_leaf_params(host: &str) -> Result<CertificateParams, rcgen::Error> {
        let mut params = CertificateParams::default();
        let not_before =
            OffsetDateTime::now_utc() - Duration::seconds(SERVER_LEAF_NOT_BEFORE_OFFSET_SECS);
        params.not_before = not_before;
        params.not_after = not_before + Duration::days(SERVER_LEAF_MAX_VALID_DAYS);

        let mut distinguished_name = DistinguishedName::new();
        distinguished_name.push(DnType::CommonName, host);
        params.distinguished_name = distinguished_name;

        if let Ok(ip) = host.parse::<IpAddr>() {
            params.subject_alt_names.push(SanType::IpAddress(ip));
        } else {
            params
                .subject_alt_names
                .push(SanType::DnsName(Ia5String::try_from(host)?));
        }

        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyEncipherment,
        ];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        Ok(params)
    }
}
