//! Encryption Example
//!
//! Demonstrates XChaCha20-Poly1305 symmetric encryption.
//!
//! Note: This example requires the `jwt_encrypt_decrypt_std` feature
//! for simplified RNG handling.

#[cfg(feature = "jwt_encrypt_decrypt_std")]
use product_os_security::{symmetric_decrypt, symmetric_encrypt};

#[cfg(feature = "jwt_encrypt_decrypt_std")]
fn main() {
    println!("=== XChaCha20-Poly1305 Encryption Example ===\n");

    // Example 1: Basic encryption and decryption
    println!("1. Basic Encryption:");
    let plaintext = b"Secret message that needs protection!";
    let key = b"32-byte-encryption-key-needed!!"; // Must be exactly 32 bytes

    println!("   Plaintext: {:?}", String::from_utf8_lossy(plaintext));
    println!("   Key length: {} bytes", key.len());

    match symmetric_encrypt(key, plaintext) {
        Ok((ciphertext, nonce)) => {
            println!("   ✓ Encryption successful");
            println!("   Ciphertext length: {} bytes", ciphertext.len());
            println!("   Nonce length: {} bytes\n", nonce.len());

            // Example 2: Decrypt the message
            println!("2. Decryption:");
            match symmetric_decrypt(key, &nonce, &ciphertext) {
                Ok(decrypted) => {
                    println!("   ✓ Decryption successful");
                    println!("   Decrypted: {:?}", String::from_utf8_lossy(&decrypted));
                    println!("   Match original: {}\n", decrypted == plaintext);
                }
                Err(e) => println!("   ✗ Decryption failed: {:?}\n", e),
            }

            // Example 3: Decrypt with wrong key
            println!("3. Decryption with wrong key:");
            let wrong_key = b"wrong-key-32-bytes-long-wrong!!!";
            match symmetric_decrypt(wrong_key, &nonce, &ciphertext) {
                Ok(_) => println!("   ✗ Should have failed!\n"),
                Err(e) => println!("   ✓ Correctly failed: {:?}\n", e),
            }

            // Example 4: Decrypt with tampered ciphertext
            println!("4. Decryption with tampered ciphertext:");
            let mut tampered = ciphertext.clone();
            if !tampered.is_empty() {
                tampered[0] ^= 0xFF; // Flip some bits
            }
            match symmetric_decrypt(key, &nonce, &tampered) {
                Ok(_) => println!("   ✗ Should have failed!\n"),
                Err(e) => println!("   ✓ Correctly failed (auth tag mismatch): {:?}\n", e),
            }
        }
        Err(e) => println!("   ✗ Encryption failed: {:?}\n", e),
    }

    // Example 5: Encrypt multiple messages
    println!("5. Encrypt multiple messages:");
    let messages = vec![
        b"Message 1: Confidential data".as_slice(),
        b"Message 2: Personal information".as_slice(),
        b"Message 3: Financial records".as_slice(),
    ];

    for (i, msg) in messages.iter().enumerate() {
        match symmetric_encrypt(key, msg) {
            Ok((ct, n)) => match symmetric_decrypt(key, &n, &ct) {
                Ok(pt) => {
                    let success = pt == *msg;
                    println!(
                        "   Message {}: Encrypted and decrypted ✓ ({})",
                        i + 1,
                        success
                    );
                }
                Err(e) => println!("   Message {}: Decryption failed {:?}", i + 1, e),
            },
            Err(e) => println!("   Message {}: Encryption failed {:?}", i + 1, e),
        }
    }

    println!("\n=== Example Complete ===");
}

#[cfg(not(feature = "jwt_encrypt_decrypt_std"))]
fn main() {
    println!("This example requires the 'jwt_encrypt_decrypt_std' feature.");
    println!("Run with: cargo run --example encryption_example --features jwt_encrypt_decrypt_std,symmetric_encrypt_decrypt");
}
