//! Integration checks for the ML-KEM-768 session API.

#[cfg(feature = "ml_kem_key_store")]
use product_os_security::MlKemKeyStore;

#[test]
#[cfg(feature = "ml_kem_key_store")]
fn ml_kem_session_derives_same_channel_key() {
    let mut initiator = MlKemKeyStore::new();
    let mut responder = MlKemKeyStore::new();

    let (session, public_key) = initiator.create_session().expect("create session");
    assert_eq!(public_key.len(), 1184);

    let ciphertext = responder
        .encapsulate_key(&public_key, "initiator".to_string())
        .expect("encapsulate");
    assert_eq!(ciphertext.len(), 1088);

    initiator
        .decapsulate_key(&session, &ciphertext, "responder".to_string())
        .expect("decapsulate");
    assert_eq!(
        initiator.get_key("responder"),
        responder.get_key("initiator")
    );
}

#[test]
#[cfg(feature = "ml_kem_key_store")]
fn malformed_ciphertext_is_rejected() {
    let mut initiator = MlKemKeyStore::new();
    let (session, _) = initiator.create_session().expect("create session");
    assert!(initiator
        .decapsulate_key(&session, &[0; 8], "peer".to_string())
        .is_err());
}
