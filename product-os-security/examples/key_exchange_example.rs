//! ML-KEM-768 key encapsulation example.

#[cfg(feature = "ml_kem_key_store")]
use product_os_security::MlKemKeyStore;

#[cfg(feature = "ml_kem_key_store")]
fn main() {
    let mut initiator = MlKemKeyStore::new();
    let mut responder = MlKemKeyStore::new();

    let (session, encapsulation_key) = initiator.create_session().expect("create session");
    let ciphertext = responder
        .encapsulate_key(&encapsulation_key, "initiator".to_string())
        .expect("encapsulate");
    initiator
        .decapsulate_key(&session, &ciphertext, "responder".to_string())
        .expect("decapsulate");

    println!("ML-KEM-768 encapsulation and decapsulation completed.");
    println!("Ciphertext size: {} bytes", ciphertext.len());
}

#[cfg(not(feature = "ml_kem_key_store"))]
fn main() {
    println!("Run with: cargo run --example key_exchange_example --features ml_kem_key_store");
}
