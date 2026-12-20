//! Quantum key management built on AWS-LC.

use alloc::vec;
#[cfg(feature = "ml_kem_key_store")]
use std::collections::BTreeMap;
use std::string::{String, ToString};
use std::vec::Vec;

/// Error returned when a quantum key operation fails.
#[derive(Debug)]
pub enum KeyError {
    /// Key material was rejected or an operation failed.
    KeyRejected(String),
}

const ML_DSA_65_SIGNATURE_LEN: usize = 3309;

/// Generate an ML-DSA-65 PKCS#8 private key.
#[cfg(feature = "public_private_sign_verify")]
pub fn generate_public_private_keys() -> Result<Vec<u8>, KeyError> {
    use aws_lc_rs::signature::{PqdsaKeyPair as QuantumDsaKeyPair, ML_DSA_65_SIGNING};

    QuantumDsaKeyPair::generate(&ML_DSA_65_SIGNING)
        .and_then(|key| key.to_pkcs8v1())
        .map(|document| document.as_ref().to_vec())
        .map_err(|_| KeyError::KeyRejected("ML-DSA-65 key generation failed".to_string()))
}

/// Extract the raw ML-DSA-65 public key from a PKCS#8 private key.
#[cfg(feature = "public_private_sign_verify")]
pub fn get_public_key(private_key: &[u8]) -> Result<Vec<u8>, KeyError> {
    use aws_lc_rs::signature::{KeyPair, PqdsaKeyPair as QuantumDsaKeyPair, ML_DSA_65_SIGNING};

    QuantumDsaKeyPair::from_pkcs8(&ML_DSA_65_SIGNING, private_key)
        .map(|key| key.public_key().as_ref().to_vec())
        .map_err(|_| KeyError::KeyRejected("invalid ML-DSA-65 private key".to_string()))
}

/// Sign a message using ML-DSA-65.
#[cfg(feature = "public_private_sign_verify")]
pub fn private_key_sign(private_key: &[u8], message: &[u8]) -> Result<Vec<u8>, KeyError> {
    use aws_lc_rs::signature::{PqdsaKeyPair as QuantumDsaKeyPair, ML_DSA_65_SIGNING};

    let key = QuantumDsaKeyPair::from_pkcs8(&ML_DSA_65_SIGNING, private_key)
        .map_err(|_| KeyError::KeyRejected("invalid ML-DSA-65 private key".to_string()))?;
    let mut signature = vec![0; ML_DSA_65_SIGNATURE_LEN];
    let written = key
        .sign(message, &mut signature)
        .map_err(|_| KeyError::KeyRejected("ML-DSA-65 signing failed".to_string()))?;
    signature.truncate(written);
    Ok(signature)
}

/// Verify an ML-DSA-65 signature. Other signature algorithms are not accepted.
#[cfg(feature = "public_private_sign_verify")]
pub fn public_key_verify(public_key: &[u8], signature: &[u8], message: &[u8]) -> bool {
    use aws_lc_rs::signature::{UnparsedPublicKey, ML_DSA_65};

    UnparsedPublicKey::new(&ML_DSA_65, public_key)
        .verify(message, signature)
        .is_ok()
}

/// ML-KEM-768 key store. A session publishes an encapsulation key; the peer
/// returns an ML-KEM ciphertext, from which the session derives a 256-bit key.
#[cfg(feature = "ml_kem_key_store")]
pub struct MlKemKeyStore {
    keys: BTreeMap<String, [u8; 32]>,
    sessions: BTreeMap<String, aws_lc_rs::kem::DecapsulationKey>,
}

#[cfg(feature = "ml_kem_key_store")]
impl MlKemKeyStore {
    /// Create an empty key store.
    pub fn new() -> Self {
        Self {
            keys: BTreeMap::new(),
            sessions: BTreeMap::new(),
        }
    }

    /// Create a decapsulation session and return its identifier and public key.
    pub fn create_session(&mut self) -> Result<(String, Vec<u8>), KeyError> {
        use aws_lc_rs::kem::{DecapsulationKey, ML_KEM_768};

        let secret = DecapsulationKey::generate(&ML_KEM_768)
            .map_err(|_| KeyError::KeyRejected("ML-KEM-768 key generation failed".to_string()))?;
        let public_key = secret
            .encapsulation_key()
            .and_then(|key| key.key_bytes())
            .map_err(|_| KeyError::KeyRejected("ML-KEM-768 public key export failed".to_string()))?
            .as_ref()
            .to_vec();
        let id_bytes = product_os_random::RandomGenerator::get_simple_random_bytes_one_time(16);
        let identifier = crate::encoding::hex_encode_impl(&id_bytes);
        self.sessions.insert(identifier.clone(), secret);
        Ok((identifier, public_key))
    }

    /// Encapsulate to a peer key and store the resulting shared key.
    pub fn encapsulate_key(
        &mut self,
        peer_public_key: &[u8],
        association: String,
    ) -> Result<Vec<u8>, KeyError> {
        use aws_lc_rs::kem::{EncapsulationKey, ML_KEM_768};

        let key = EncapsulationKey::new(&ML_KEM_768, peer_public_key)
            .map_err(|_| KeyError::KeyRejected("invalid ML-KEM-768 public key".to_string()))?;
        let (ciphertext, shared_secret) = key
            .encapsulate()
            .map_err(|_| KeyError::KeyRejected("ML-KEM-768 encapsulation failed".to_string()))?;
        let derived_key = derive_channel_key(shared_secret.as_ref())?;
        self.keys.insert(association, derived_key);
        Ok(ciphertext.as_ref().to_vec())
    }

    /// Decapsulate the peer response and store the resulting shared key.
    pub fn decapsulate_key(
        &mut self,
        session_identifier: &str,
        ciphertext: &[u8],
        association: String,
    ) -> Result<(), KeyError> {
        use aws_lc_rs::kem::Ciphertext;

        let session = self.sessions.remove(session_identifier).ok_or_else(|| {
            KeyError::KeyRejected("unknown or consumed ML-KEM session".to_string())
        })?;
        let shared_secret = session
            .decapsulate(Ciphertext::from(ciphertext))
            .map_err(|_| KeyError::KeyRejected("ML-KEM-768 decapsulation failed".to_string()))?;
        let derived_key = derive_channel_key(shared_secret.as_ref())?;
        self.keys.insert(association, derived_key);
        Ok(())
    }

    /// Retrieve a derived key by its association name.
    pub fn get_key(&self, association: &str) -> Option<&[u8]> {
        self.keys.get(association).map(|key| key.as_slice())
    }
}

#[cfg(feature = "ml_kem_key_store")]
impl Default for MlKemKeyStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "ml_kem_key_store")]
fn derive_channel_key(shared_secret: &[u8]) -> Result<[u8; 32], KeyError> {
    use hkdf::Hkdf;
    use sha2::Sha512;

    let hkdf = Hkdf::<Sha512>::new(None, shared_secret);
    let mut key = [0_u8; 32];
    hkdf.expand(b"product-os-ml-kem-768-channel-v1", &mut key)
        .map_err(|_| KeyError::KeyRejected("ML-KEM channel-key derivation failed".to_string()))?;
    Ok(key)
}
