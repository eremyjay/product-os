//! Hash Example
//!
//! Demonstrates basic hashing functionality with Blake2b.

#[cfg(feature = "hash")]
use product_os_security::{create_hash, create_salted_hash, verify_hash, RandomGenerator};

#[cfg(feature = "hash")]
fn main() {
    println!("=== Blake2b Hash Example ===\n");

    // Example 1: Basic hashing
    println!("1. Basic Hash:");
    let data = b"Hello, World!";
    let hash = create_hash(data, None);
    println!("   Data: {:?}", String::from_utf8_lossy(data));
    println!("   Hash length: {} bytes", hash.len());
    println!("   Hash (first 16 bytes): {:02x?}\n", &hash[..16]);

    // Example 2: Salted hash for general-purpose data
    println!("2. Salted Hash for General Data:");
    let sample = b"Hello, World!";
    let mut rng = RandomGenerator::new(None);
    let (hash, salt) = create_salted_hash(sample, &mut rng, None);
    println!("   Salt length: {} bytes", salt.len());
    println!("   Hash length: {} bytes", hash.len());

    // Example 3: Hash verification
    println!("\n3. Hash Verification:");
    let is_valid = verify_hash(sample, &hash, Some(&salt), None);
    println!("   Verifying with correct data: {}", is_valid);

    let wrong_data = b"Wrong data";
    let is_invalid = verify_hash(wrong_data, &hash, Some(&salt), None);
    println!("   Verifying with wrong data: {}", is_invalid);

    println!("\n=== Example Complete ===");
}

#[cfg(not(feature = "hash"))]
fn main() {
    println!("Run with: cargo run --example hash_example --features hash");
}
