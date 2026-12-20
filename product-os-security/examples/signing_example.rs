//! Signing Example
//!
//! Demonstrates ML-DSA-65 digital signatures.

#[cfg(feature = "public_private_sign_verify")]
use product_os_security::{generate_public_private_keys, private_key_sign, public_key_verify};

#[cfg(feature = "public_private_sign_verify")]
fn main() {
    println!("=== ML-DSA-65 Digital Signatures Example ===\n");

    // Example 1: Generate keys
    println!("1. Generate ML-DSA-65 key pair:");
    let private_key = generate_public_private_keys().expect("generate key pair");
    let public_key = product_os_security::get_public_key(&private_key).expect("extract public key");
    println!("   Private key length: {} bytes", private_key.len());
    println!("   Public key length: {} bytes\n", public_key.len());

    // Example 2: Sign a message
    println!("2. Sign a message:");
    let message = b"This is an important message that needs to be signed.";
    println!("   Message: {:?}", String::from_utf8_lossy(message));

    match private_key_sign(&private_key, message) {
        Ok(signature) => {
            println!("   Signature length: {} bytes", signature.len());
            println!("   Signature (first 16 bytes): {:02x?}\n", &signature[..16]);

            // Example 3: Verify signature with correct public key
            println!("3. Verify signature with correct key:");
            println!(
                "   ✓ Signature is valid: {}\n",
                public_key_verify(&public_key, &signature, message)
            );

            // Example 4: Verify with wrong message
            println!("4. Verify signature with tampered message:");
            let tampered_message = b"This message has been tampered with!";
            println!(
                "   Signature valid for tampered message: {}\n",
                public_key_verify(&public_key, &signature, tampered_message)
            );

            // Example 5: Verify with wrong public key
            println!("5. Verify signature with wrong public key:");
            let wrong_private = generate_public_private_keys().expect("generate other key");
            let wrong_public_key = product_os_security::get_public_key(&wrong_private)
                .expect("extract other public key");
            println!(
                "   Signature valid with wrong key: {}\n",
                public_key_verify(&wrong_public_key, &signature, message)
            );
        }
        Err(e) => println!("   Failed to sign message: {:?}\n", e),
    }

    // Example 6: Multiple signatures
    println!("6. Sign multiple messages:");
    let messages = vec![
        b"Message 1: Financial transaction".as_slice(),
        b"Message 2: Contract agreement".as_slice(),
        b"Message 3: Authentication token".as_slice(),
    ];

    for (i, msg) in messages.iter().enumerate() {
        match private_key_sign(&private_key, msg) {
            Ok(sig) => println!(
                "   Message {}: Signed and verified ✓ ({})",
                i + 1,
                public_key_verify(&public_key, &sig, msg)
            ),
            Err(e) => println!("   Message {}: Signing failed {:?}", i + 1, e),
        }
    }

    println!("\n=== Example Complete ===");
}

#[cfg(not(feature = "public_private_sign_verify"))]
fn main() {
    println!("Run with: cargo run --example signing_example --features public_private_sign_verify");
}
