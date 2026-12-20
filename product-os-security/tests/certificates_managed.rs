//! Tests for managed CA and development profile.

use product_os_security::certificates::{
    CaProfile, Certificates, ManagedCa, ManagedCaConfig, SERVER_LEAF_MAX_VALID_DAYS,
};
use rcgen::KeyUsagePurpose;
use tempfile::tempdir;
use x509_parser::prelude::*;

#[test]
fn development_profile_root_ca_has_max_path_len_zero() {
    let profile = CaProfile::development();
    let params = profile.root_ca_params().expect("root params");
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ML_DSA_65).expect("key");
    let cert = params.self_signed(&key).expect("self-sign");
    let der = cert.der();
    let (_, parsed) = X509Certificate::from_der(der).expect("parse der");
    let bc = parsed
        .basic_constraints()
        .expect("basic constraints extension")
        .expect("basic constraints present");
    assert!(bc.value.ca);
    assert_eq!(bc.value.path_len_constraint, Some(0));
}

#[test]
fn server_leaf_params_include_server_auth() {
    let params = CaProfile::server_leaf_params("example.com").expect("leaf params");
    assert!(params
        .key_usages
        .contains(&KeyUsagePurpose::DigitalSignature));
    assert!(params
        .extended_key_usages
        .iter()
        .any(|u| matches!(u, rcgen::ExtendedKeyUsagePurpose::ServerAuth)));
    let days = (params.not_after - params.not_before).whole_days();
    assert!(days <= SERVER_LEAF_MAX_VALID_DAYS);
}

#[test]
fn mkcert_style_file_import_loads_for_signing() {
    let dir = tempdir().unwrap();
    let config = ManagedCaConfig::with_storage_dir(dir.path().to_path_buf());
    let managed = ManagedCa::load_or_create(&config).expect("create managed ca");

    let loaded = Certificates::new_ca_from_file(
        managed.cert_path().display().to_string(),
        managed.key_path().display().to_string(),
        None,
    );
    assert!(!loaded.certificates.is_empty());
    assert!(!loaded.private.is_empty());
}

#[test]
fn reloaded_ml_dsa_ca_signs_a_verifiable_leaf() {
    use aws_lc_rs::signature::{UnparsedPublicKey, ML_DSA_65};
    use x509_parser::pem::parse_x509_pem;

    let dir = tempdir().unwrap();
    let config = ManagedCaConfig::with_storage_dir(dir.path());
    let created = ManagedCa::load_or_create(&config).unwrap();
    let reloaded = ManagedCa::load_or_create(&config).unwrap();
    assert_eq!(
        created.fingerprint_sha256().unwrap(),
        reloaded.fingerprint_sha256().unwrap()
    );
    let leaf = Certificates::new_signed_by_ca_from_file(
        reloaded.cert_path().display().to_string(),
        reloaded.key_path().display().to_string(),
        vec![],
        Some(vec!["example.com".into()]),
        None,
        None,
        None,
        None,
    );
    let (_, ca_pem) = parse_x509_pem(reloaded.cert_pem()).unwrap();
    let (_, ca) = X509Certificate::from_der(&ca_pem.contents).unwrap();
    let (_, leaf_pem) = parse_x509_pem(&leaf.certificates[0]).unwrap();
    let (_, leaf) = X509Certificate::from_der(&leaf_pem.contents).unwrap();
    assert_eq!(leaf.issuer(), ca.subject());
    UnparsedPublicKey::new(&ML_DSA_65, ca.public_key().subject_public_key.data.as_ref())
        .verify(
            leaf.tbs_certificate.as_ref(),
            leaf.signature_value.data.as_ref(),
        )
        .expect("leaf signature must verify with the persisted CA key");
}
