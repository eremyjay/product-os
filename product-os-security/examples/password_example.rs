//! Password Hashing Example
//!
//! Demonstrates Argon2id password hashing and verification.

#[cfg(feature = "password_hash")]
use product_os_security::{password_hash, password_verify};

#[cfg(feature = "password_hash")]
fn main() {
    println!("=== Argon2id Password Hashing Example ===\n");

    // Example 1: Hash a password
    println!("1. Hashing a password:");
    let password = b"SecurePassword123!";

    let hash = password_hash(password).expect("Password hashing failed");
    println!("   Hash length: {} bytes\n", hash.len());

    // Example 2: Verify correct password
    println!("2. Verifying correct password:");
    let is_valid = password_verify(&hash, password);
    println!("   Verification result: {}\n", is_valid);

    // Example 3: Verify wrong password
    println!("3. Verifying wrong password:");
    let wrong_password = b"WrongPassword456!";
    let is_invalid = password_verify(&hash, wrong_password);
    println!("   Verification result: {}\n", is_invalid);

    // Example 4: Multiple users
    println!("4. Multiple user passwords:");
    let users = vec![
        ("alice", b"alice_pass_2024".as_slice()),
        ("bob", b"bob_secure_pwd".as_slice()),
        ("charlie", b"charlie_strong_123".as_slice()),
    ];

    for (username, pwd) in users {
        let user_hash = password_hash(pwd).expect("Hashing failed");
        let verified = password_verify(&user_hash, pwd);
        println!("   User: {}, Hash valid: {}", username, verified);
    }

    println!("\n=== Example Complete ===");
}

#[cfg(not(feature = "password_hash"))]
fn main() {
    println!("Run with: cargo run --example password_example --features password_hash");
}
