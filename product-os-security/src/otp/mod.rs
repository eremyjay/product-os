//! RFC 6238 time-based one-time passwords.
//!
//! The default algorithm is HMAC-SHA-1 for authenticator compatibility.
//! Applications must rate-limit verification attempts and prevent code reuse
//! within an accepted time step.

use std::prelude::v1::*;

use hmac::{Hmac, Mac};

/// HMAC algorithm used by TOTP.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TotpAlgorithm {
    /// HMAC-SHA-1, the interoperable default.
    #[default]
    Sha1,
    /// HMAC-SHA-256.
    Sha256,
    /// HMAC-SHA-512.
    Sha512,
}

/// Invalid TOTP parameters or secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TotpError {
    /// The time step must be positive and digits must be 6 through 8.
    InvalidParameters,
    /// The secret must contain at least 16 bytes of random key material.
    InvalidSecret,
    /// The timestamp or HMAC operation was invalid.
    InvalidTimeOrMac,
}

/// Time-based one-time password generator.
pub struct TimeOTP {
    step: u64,
    digits: u32,
    algorithm: TotpAlgorithm,
    time_generator: product_os_async_executor::moment::Moment,
}

impl TimeOTP {
    /// Create a generator with a 30-second step and 6 digits by default.
    /// Invalid parameters cause generation to return an empty string and
    /// verification to fail. Use `try_new` to validate them immediately.
    pub fn new(
        step: Option<u16>,
        digits: Option<u8>,
        func: Option<fn() -> chrono::DateTime<chrono::Utc>>,
    ) -> Self {
        Self {
            step: step.map(u64::from).unwrap_or(30),
            digits: digits.map(u32::from).unwrap_or(6),
            algorithm: TotpAlgorithm::Sha1,
            time_generator: product_os_async_executor::moment::Moment::new(Some(
                func.unwrap_or(chrono::Utc::now),
            )),
        }
    }

    /// Create a generator after validating its parameters.
    pub fn try_new(
        step: Option<u16>,
        digits: Option<u8>,
        func: Option<fn() -> chrono::DateTime<chrono::Utc>>,
    ) -> Result<Self, TotpError> {
        let generator = Self::new(step, digits, func);
        Self::validate_params(generator.step, generator.digits)?;
        Ok(generator)
    }

    /// Select the HMAC algorithm. Both authenticator and server must agree.
    pub fn with_algorithm(mut self, algorithm: TotpAlgorithm) -> Self {
        self.algorithm = algorithm;
        self
    }

    fn validate_params(step: u64, digits: u32) -> Result<(), TotpError> {
        if step == 0 || !(6..=8).contains(&digits) {
            Err(TotpError::InvalidParameters)
        } else {
            Ok(())
        }
    }

    /// Generate a code for the current time, or an empty string on invalid input.
    pub fn generate_time_otp(&self, secret: &[u8]) -> String {
        let Ok(seconds) = u64::try_from(self.time_generator.now().timestamp()) else {
            return String::new();
        };
        Self::try_totp_custom(self.step, self.digits, secret, seconds, self.algorithm)
            .unwrap_or_default()
    }

    /// Verify a code for the current time step.
    pub fn verify_time_otp(&self, secret: &[u8], code: &str) -> bool {
        let expected = self.generate_time_otp(secret);
        !expected.is_empty() && crate::constant_time_eq(code.as_bytes(), expected.as_bytes())
    }

    /// Default time step in seconds.
    pub const DEFAULT_STEP: u64 = 30;
    /// Default digits for the static `totp` helper.
    pub const DEFAULT_DIGITS: u32 = 8;

    /// Generate an eight-digit HMAC-SHA-1 code with a 30-second step.
    pub fn totp(secret: &[u8], time: u64) -> String {
        Self::totp_custom(Self::DEFAULT_STEP, Self::DEFAULT_DIGITS, secret, time)
    }

    /// Generate a HMAC-SHA-1 code, returning an empty string for invalid input.
    /// Prefer `try_totp_custom` when handling untrusted parameters.
    pub fn totp_custom(step: u64, digits: u32, secret: &[u8], time: u64) -> String {
        Self::try_totp_custom(step, digits, secret, time, TotpAlgorithm::Sha1).unwrap_or_default()
    }

    /// Generate a code using the selected RFC 6238 HMAC algorithm.
    pub fn try_totp_custom(
        step: u64,
        digits: u32,
        secret: &[u8],
        time: u64,
        algorithm: TotpAlgorithm,
    ) -> Result<String, TotpError> {
        Self::validate_params(step, digits)?;
        if secret.len() < 16 {
            return Err(TotpError::InvalidSecret);
        }
        let counter = (time / step).to_be_bytes();
        macro_rules! digest {
            ($hash:ty) => {{
                let mut mac = <Hmac<$hash> as Mac>::new_from_slice(secret)
                    .map_err(|_| TotpError::InvalidTimeOrMac)?;
                mac.update(&counter);
                mac.finalize().into_bytes().to_vec()
            }};
        }
        let hash = match algorithm {
            TotpAlgorithm::Sha1 => digest!(sha1::Sha1),
            TotpAlgorithm::Sha256 => digest!(sha2::Sha256),
            TotpAlgorithm::Sha512 => digest!(sha2::Sha512),
        };
        let offset = usize::from(hash[hash.len() - 1] & 0x0f);
        let binary = u32::from_be_bytes([
            hash[offset] & 0x7f,
            hash[offset + 1],
            hash[offset + 2],
            hash[offset + 3],
        ]);
        Ok(format!(
            "{:0width$}",
            binary % 10u32.pow(digits),
            width = digits as usize
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_6238_vectors() {
        let times = [
            59,
            1111111109,
            1111111111,
            1234567890,
            2000000000,
            20000000000,
        ];
        let cases: [(TotpAlgorithm, &[u8], [&str; 6]); 3] = [
            (
                TotpAlgorithm::Sha1,
                b"12345678901234567890",
                [
                    "94287082", "07081804", "14050471", "89005924", "69279037", "65353130",
                ],
            ),
            (
                TotpAlgorithm::Sha256,
                b"12345678901234567890123456789012",
                [
                    "46119246", "68084774", "67062674", "91819424", "90698825", "77737706",
                ],
            ),
            (
                TotpAlgorithm::Sha512,
                b"1234567890123456789012345678901234567890123456789012345678901234",
                [
                    "90693936", "25091201", "99943326", "93441116", "38618901", "47863826",
                ],
            ),
        ];
        for (algorithm, secret, expected) in cases {
            for (time, code) in times.into_iter().zip(expected) {
                assert_eq!(
                    TimeOTP::try_totp_custom(30, 8, secret, time, algorithm).unwrap(),
                    code
                );
            }
        }
    }

    #[test]
    fn invalid_parameters_fail_closed() {
        assert!(TimeOTP::try_new(Some(0), None, None).is_err());
        assert!(TimeOTP::try_new(None, Some(0), None).is_err());
        assert!(TimeOTP::totp_custom(0, 6, b"1234567890123456", 0).is_empty());
        assert!(TimeOTP::totp_custom(30, 64, b"1234567890123456", 0).is_empty());
        assert!(!TimeOTP::new(None, None, None).verify_time_otp(b"", ""));
    }
}
