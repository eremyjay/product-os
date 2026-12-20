#![forbid(unsafe_code)]
#![deny(missing_docs)]

//! Transport-neutral claims for a signed, constrained VM attachment.
//!
//! A gateway may issue these claims over any transport, while a VM host can
//! verify and bind them without depending on a particular relay implementation.

use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt::{Display, Formatter};

/// One action a VM attachment grant can authorize.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VmAttachAction {
    /// Attach to the host-approved VM session.
    Attach,
    /// Observe host-approved VM output.
    Observe,
    /// Send constrained input through the host-approved VM protocol.
    Input,
}

/// Gateway-signed, short-lived authority to attach one device to one VM.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VmAttachGrant {
    /// Contract version.
    pub version: u16,
    /// One-time unique grant identifier.
    pub grant_id: String,
    /// Gateway signing issuer.
    pub issuer: String,
    /// VM attachment audience.
    pub audience: String,
    /// Pre-registered VM identity owned by the host.
    pub vm_id: String,
    /// Enrolled device identity bound to this grant.
    pub device_id: String,
    /// Permitted, host-constrained session actions.
    pub actions: Vec<VmAttachAction>,
    /// Issuance time in Unix seconds.
    pub issued_at_unix_seconds: u64,
    /// Earliest valid time in Unix seconds.
    pub not_before_unix_seconds: u64,
    /// Expiry time in Unix seconds.
    pub expires_at_unix_seconds: u64,
    /// One-time replay-prevention nonce.
    pub nonce: String,
}

/// Values a host must bind when validating a signed VM attachment grant.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VmAttachGrantValidation<'a> {
    /// Expected signing issuer.
    pub issuer: &'a str,
    /// Expected attachment audience.
    pub audience: &'a str,
    /// Expected registered VM identity.
    pub vm_id: &'a str,
    /// Expected enrolled device identity.
    pub device_id: &'a str,
    /// Current Unix time in seconds.
    pub now_unix_seconds: u64,
    /// Tolerance for a gateway clock ahead of the host.
    pub clock_skew_seconds: u64,
}

/// A structural or claim-binding error in a VM attachment grant.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VmAttachGrantValidationError {
    message: &'static str,
}

impl VmAttachGrantValidationError {
    fn new(message: &'static str) -> Self {
        Self { message }
    }
}

impl Display for VmAttachGrantValidationError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message)
    }
}

impl Error for VmAttachGrantValidationError {}

impl VmAttachGrant {
    /// Current VM attachment grant contract version.
    pub const VERSION: u16 = 1;

    /// Checks immutable, signed claim invariants after signature validation.
    pub fn validate(
        &self,
        expected: &VmAttachGrantValidation<'_>,
    ) -> Result<(), VmAttachGrantValidationError> {
        if self.version != Self::VERSION {
            return Err(invalid("VM attachment grant version is unsupported"));
        }
        if self.issuer != expected.issuer || self.audience != expected.audience {
            return Err(invalid(
                "VM attachment grant issuer or audience does not match",
            ));
        }
        if self.vm_id != expected.vm_id || self.device_id != expected.device_id {
            return Err(invalid(
                "VM attachment grant is not bound to this VM and device",
            ));
        }
        if self.expires_at_unix_seconds <= expected.now_unix_seconds {
            return Err(invalid("VM attachment grant has expired"));
        }
        if self.not_before_unix_seconds
            > expected
                .now_unix_seconds
                .saturating_add(expected.clock_skew_seconds)
        {
            return Err(invalid("VM attachment grant is not yet valid"));
        }
        if self.issued_at_unix_seconds > self.expires_at_unix_seconds
            || self.not_before_unix_seconds > self.expires_at_unix_seconds
        {
            return Err(invalid("VM attachment grant lifetime is invalid"));
        }
        valid_identifier(&self.grant_id, "VM attachment grant identifier")?;
        valid_identifier(&self.issuer, "VM attachment grant issuer")?;
        valid_identifier(&self.audience, "VM attachment grant audience")?;
        valid_identifier(&self.vm_id, "VM identifier")?;
        valid_identifier(&self.device_id, "device identifier")?;
        valid_identifier(&self.nonce, "VM attachment nonce")?;
        if !self.actions.contains(&VmAttachAction::Attach) {
            return Err(invalid("VM attachment grant does not permit attachment"));
        }
        Ok(())
    }
}

fn invalid(message: &'static str) -> VmAttachGrantValidationError {
    VmAttachGrantValidationError::new(message)
}

fn valid_identifier(value: &str, name: &'static str) -> Result<(), VmAttachGrantValidationError> {
    let valid = !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    valid.then_some(()).ok_or_else(|| invalid(name))
}
