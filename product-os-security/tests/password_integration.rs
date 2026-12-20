//! Integration test for password hashing functionality
//!
//! Tests Argon2id password hashing and verification.

#[cfg(feature = "password_hash")]
use product_os_security::{password_hash, password_verify};

#[test]
#[cfg(feature = "password_hash")]
fn test_password_hash_and_verify() {
    let password = b"SecurePassword123!";

    // Hash the password
    let hash = password_hash(password).expect("Password hashing should succeed");

    // Hash should not be empty
    assert!(!hash.is_empty());

    // Verify with correct password
    assert!(password_verify(&hash, password));

    // Verify with wrong password
    let wrong_password = b"WrongPassword456!";
    assert!(!password_verify(&hash, wrong_password));
}

#[test]
#[cfg(feature = "password_hash")]
fn test_password_hash_produces_valid_hashes() {
    let password = b"SamePassword";

    // Hash the same password twice
    let hash1 = password_hash(password).expect("First hash should succeed");
    let hash2 = password_hash(password).expect("Second hash should succeed");

    // Both should be valid hashes (not empty)
    assert!(!hash1.is_empty());
    assert!(!hash2.is_empty());

    // Both should verify correctly
    assert!(password_verify(&hash1, password));
    assert!(password_verify(&hash2, password));
}

#[test]
#[cfg(feature = "password_hash")]
fn test_empty_password() {
    let empty_password = b"";

    // Should still hash successfully
    let hash = password_hash(empty_password).expect("Should hash empty password");
    assert!(!hash.is_empty());

    // Should verify correctly
    assert!(password_verify(&hash, empty_password));
}

#[test]
#[cfg(feature = "password_hash")]
fn test_long_password() {
    // Test with a 256-character password
    let long_password = b"a".repeat(256);

    let hash = password_hash(&long_password).expect("Should hash long password");
    assert!(password_verify(&hash, &long_password));
}

#[test]
#[cfg(feature = "password_hash")]
fn test_password_with_special_characters() {
    let password = b"P@ssw0rd!#$%^&*()_+-=[]{}|;':\"<>?,./`~";

    let hash = password_hash(password).expect("Should hash password with special chars");
    assert!(password_verify(&hash, password));

    // Verify fails with slightly different password
    let similar = b"P@ssw0rd!#$%^&*()_+-=[]{}|;':\"<>?,./`";
    assert!(!password_verify(&hash, similar));
}

#[test]
#[cfg(feature = "password_hash")]
fn test_multiple_users() {
    let users: Vec<(&str, &[u8])> = vec![
        ("alice", b"alice_password_2024"),
        ("bob", b"bob_secure_pwd_123"),
        ("charlie", b"charlie_strong_password!"),
    ];

    for (_username, password) in users {
        let hash = password_hash(password).expect("Should hash user password");
        assert!(password_verify(&hash, password));
    }
}
