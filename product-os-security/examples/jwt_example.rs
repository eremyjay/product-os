//! Demonstrate an ML-DSA-65 signed token with expiration and issuer checks.

#[cfg(feature = "quantum_jwt")]
fn main() {
    use product_os_security::{generate_public_private_keys, get_public_key, quantum_jwt};
    use serde::{Deserialize, Serialize};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[derive(Serialize, Deserialize)]
    struct Claims {
        sub: String,
        iss: String,
        aud: String,
    }

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock before Unix epoch")
        .as_secs() as i64;
    let private_key = generate_public_private_keys().expect("generate ML-DSA key");
    let public_key = get_public_key(&private_key).expect("extract public key");
    let claims = Claims {
        sub: "example-user".into(),
        iss: "example-issuer".into(),
        aud: "example-api".into(),
    };
    let token = quantum_jwt::sign_with_expiration(&claims, now + 3600, Some("example"), &private_key)
        .expect("sign token");
    let verified: Claims = quantum_jwt::verify(&token, &public_key, Some("example"), now)
        .expect("verify token and expiration");
    assert_eq!(verified.iss, "example-issuer");
    assert_eq!(verified.aud, "example-api");
    println!("Token verified successfully.");
}

#[cfg(not(feature = "quantum_jwt"))]
fn main() {
    println!("Run with: cargo run --release --example jwt_example --features quantum_jwt");
}
