//! Signed authorization contracts for a constrained Product OS VM attachment.
//!
//! These grants authorize an enrolled device to attach to one pre-registered
//! VM. They are distinct from direct-tunnel grants: they do not identify a
//! target authority, create an Internet socket, or authorize arbitrary host
//! control.

use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

use crate::{RelayError, RelayErrorCode};

pub use product_os_vm::{VmAttachAction, VmAttachGrant, VmAttachGrantValidation};

/// Issues a compact, signed VM attachment grant.
pub trait VmAttachGrantIssuer: Send + Sync {
    /// Signs the validated grant claims.
    fn issue(&self, grant: &VmAttachGrant) -> Result<String, RelayError>;
}

/// Verifies a compact, signed VM attachment grant.
pub trait VmAttachGrantVerifier: Send + Sync {
    /// Verifies signature/key selection and returns the claims.
    fn verify(&self, encoded_grant: &str) -> Result<VmAttachGrant, RelayError>;
}

/// A constrained human-input event for a host-approved VM console.
///
/// This deliberately represents HID semantics; it has no shell command,
/// arbitrary byte payload, destination address, or host-control field.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VmConsoleInputEvent {
    /// Presses or releases one USB HID keyboard usage ID.
    Key {
        /// USB HID usage ID. Zero is reserved and rejected.
        usage_id: u16,
        /// Whether the key is pressed.
        pressed: bool,
    },
    /// Moves a pointer inside the host-negotiated console dimensions.
    PointerMove {
        /// Horizontal coordinate.
        x: u16,
        /// Vertical coordinate.
        y: u16,
    },
    /// Presses or releases a pointer button from one through eight.
    PointerButton {
        /// Pointer button number.
        button: u8,
        /// Whether the button is pressed.
        pressed: bool,
    },
}

impl VmConsoleInputEvent {
    fn validate(&self) -> Result<(), RelayError> {
        match self {
            Self::Key { usage_id: 0, .. } => Err(invalid("VM keyboard usage is invalid")),
            Self::PointerButton { button, .. } if !(1..=8).contains(button) => {
                Err(invalid("VM pointer button is invalid"))
            }
            _ => Ok(()),
        }
    }
}

/// An ordered HID input frame bound to one attached VM session.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VmConsoleInputFrame {
    /// One-time host-issued attachment session identifier.
    pub session_id: String,
    /// Strictly increasing input sequence beginning at one.
    pub sequence: u64,
    /// Constrained HID event.
    pub event: VmConsoleInputEvent,
}

/// One bounded encoded display frame from a host-approved VM console.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VmConsoleDisplayFrame {
    /// One-time host-issued attachment session identifier.
    pub session_id: String,
    /// Strictly increasing display sequence supplied by the host.
    pub sequence: u64,
    /// Host-negotiated codec: `jpeg` or `h264-avcc`.
    pub encoding: String,
    /// Whether the frame is independently decodable.
    pub key_frame: bool,
    /// Encoded image/video bytes, bounded by [`VmConsoleFrameLimits`].
    pub bytes: Vec<u8>,
}

/// A typed VM-console transport frame.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", deny_unknown_fields)]
pub enum VmConsoleFrame {
    /// Ordered mobile-to-host constrained input.
    Input(VmConsoleInputFrame),
    /// Bounded host-to-mobile encoded display frame.
    Display(VmConsoleDisplayFrame),
    /// Liveness frame that carries no authority or payload.
    Heartbeat {
        /// Session identifier bound to the open attachment.
        session_id: String,
        /// Monotonically increasing liveness counter.
        sequence: u64,
    },
    /// Terminal session closure without a sensitive host error payload.
    Close {
        /// Session identifier bound to the open attachment.
        session_id: String,
    },
}

/// Validation context for one constrained VM console stream.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VmConsoleFrameLimits<'a> {
    /// Expected host-issued session identifier.
    pub session_id: &'a str,
    /// Whether the accepted grant allows HID input.
    pub input_enabled: bool,
    /// Maximum encoded display frame payload size, capped at one mebibyte.
    pub maximum_display_bytes: usize,
}

impl VmConsoleFrame {
    /// Validates session binding, HID restrictions, and bounded display shape.
    pub fn validate(&self, expected: &VmConsoleFrameLimits<'_>) -> Result<(), RelayError> {
        const MAXIMUM_DISPLAY_BYTES: usize = 1_048_576;
        valid_identifier(expected.session_id, "VM console session identifier")?;
        if expected.maximum_display_bytes == 0
            || expected.maximum_display_bytes > MAXIMUM_DISPLAY_BYTES
        {
            return Err(invalid("VM console display limit is invalid"));
        }
        match self {
            Self::Input(frame) => {
                valid_identifier(&frame.session_id, "VM console session identifier")?;
                if frame.session_id != expected.session_id || frame.sequence == 0 {
                    return Err(invalid("VM console input frame is invalid"));
                }
                if !expected.input_enabled {
                    return Err(RelayError::new(
                        RelayErrorCode::CapabilityDenied,
                        "VM attachment does not permit input",
                    ));
                }
                frame.event.validate()
            }
            Self::Display(frame) => {
                valid_identifier(&frame.session_id, "VM console session identifier")?;
                if frame.session_id != expected.session_id
                    || !matches!(frame.encoding.as_str(), "jpeg" | "h264-avcc")
                    || frame.bytes.is_empty()
                    || frame.bytes.len() > expected.maximum_display_bytes
                {
                    return Err(invalid("VM console display frame is invalid"));
                }
                Ok(())
            }
            Self::Heartbeat {
                session_id,
                sequence,
            } => {
                valid_identifier(session_id, "VM console session identifier")?;
                (session_id == expected.session_id && *sequence > 0)
                    .then_some(())
                    .ok_or_else(|| invalid("VM console heartbeat is invalid"))
            }
            Self::Close { session_id } => {
                valid_identifier(session_id, "VM console session identifier")?;
                (session_id == expected.session_id)
                    .then_some(())
                    .ok_or_else(|| invalid("VM console close frame is invalid"))
            }
        }
    }
}

/// Stateful flow-control verifier for one attached VM console stream.
///
/// A transport owns one instance after the host has accepted a signed attach
/// grant. It rejects client-supplied display frames, host-supplied input,
/// sequence gaps/replays, stale heartbeats, and all frames after close.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VmConsoleStreamState {
    limits: VmConsoleFrameLimitsOwned,
    next_input_sequence: u64,
    last_display_sequence: u64,
    last_mobile_heartbeat: u64,
    last_host_heartbeat: u64,
    closed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct VmConsoleFrameLimitsOwned {
    session_id: String,
    input_enabled: bool,
    maximum_display_bytes: usize,
}

impl VmConsoleStreamState {
    /// Creates flow-control state for one host-issued console session.
    pub fn new(limits: VmConsoleFrameLimits<'_>) -> Result<Self, RelayError> {
        valid_identifier(limits.session_id, "VM console session identifier")?;
        if limits.maximum_display_bytes == 0 || limits.maximum_display_bytes > 1_048_576 {
            return Err(invalid("VM console display limit is invalid"));
        }
        Ok(Self {
            limits: VmConsoleFrameLimitsOwned {
                session_id: limits.session_id.to_owned(),
                input_enabled: limits.input_enabled,
                maximum_display_bytes: limits.maximum_display_bytes,
            },
            next_input_sequence: 1,
            last_display_sequence: 0,
            last_mobile_heartbeat: 0,
            last_host_heartbeat: 0,
            closed: false,
        })
    }

    /// Validates a mobile-to-host input, heartbeat, or close frame.
    pub fn accept_mobile(&mut self, frame: &VmConsoleFrame) -> Result<(), RelayError> {
        self.ensure_open()?;
        frame.validate(&self.limits())?;
        match frame {
            VmConsoleFrame::Input(input) => {
                if input.sequence != self.next_input_sequence {
                    return Err(invalid("VM console input sequence is out of order"));
                }
                self.next_input_sequence = self.next_input_sequence.saturating_add(1);
                Ok(())
            }
            VmConsoleFrame::Heartbeat { sequence, .. } => {
                if *sequence <= self.last_mobile_heartbeat {
                    return Err(invalid("VM console heartbeat is out of order"));
                }
                self.last_mobile_heartbeat = *sequence;
                Ok(())
            }
            VmConsoleFrame::Close { .. } => {
                self.closed = true;
                Ok(())
            }
            VmConsoleFrame::Display(_) => Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "mobile VM console stream cannot send display frames",
            )),
        }
    }

    /// Validates a host-to-mobile display, heartbeat, or close frame.
    pub fn accept_host(&mut self, frame: &VmConsoleFrame) -> Result<(), RelayError> {
        self.ensure_open()?;
        frame.validate(&self.limits())?;
        match frame {
            VmConsoleFrame::Display(display) => {
                if display.sequence <= self.last_display_sequence {
                    return Err(invalid("VM console display sequence is out of order"));
                }
                self.last_display_sequence = display.sequence;
                Ok(())
            }
            VmConsoleFrame::Heartbeat { sequence, .. } => {
                if *sequence <= self.last_host_heartbeat {
                    return Err(invalid("VM console heartbeat is out of order"));
                }
                self.last_host_heartbeat = *sequence;
                Ok(())
            }
            VmConsoleFrame::Close { .. } => {
                self.closed = true;
                Ok(())
            }
            VmConsoleFrame::Input(_) => Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "host VM console stream cannot send input frames",
            )),
        }
    }

    /// Returns whether either peer has closed the stream.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    fn limits(&self) -> VmConsoleFrameLimits<'_> {
        VmConsoleFrameLimits {
            session_id: &self.limits.session_id,
            input_enabled: self.limits.input_enabled,
            maximum_display_bytes: self.limits.maximum_display_bytes,
        }
    }

    fn ensure_open(&self) -> Result<(), RelayError> {
        (!self.closed).then_some(()).ok_or_else(|| {
            RelayError::new(RelayErrorCode::StreamError, "VM console stream is closed")
        })
    }
}

/// Gateway-owned issuer for short-lived, constrained VM attachment grants.
///
/// The embedding gateway authenticates the device and checks VM ownership
/// before calling [`Self::issue`]. This authority deliberately has no host
/// command, target-address, or transport capability.
pub struct VmAttachGrantAuthority {
    issuer: String,
    audience: String,
    ttl_seconds: u64,
    signer: Arc<dyn VmAttachGrantIssuer>,
    sequence: AtomicU64,
}

impl VmAttachGrantAuthority {
    /// Creates an authority with a positive bounded TTL.
    pub fn new(
        issuer: impl Into<String>,
        audience: impl Into<String>,
        ttl_seconds: u64,
        signer: Arc<dyn VmAttachGrantIssuer>,
    ) -> Result<Self, RelayError> {
        let issuer = issuer.into();
        let audience = audience.into();
        valid_identifier(&issuer, "VM attachment grant issuer")?;
        valid_identifier(&audience, "VM attachment grant audience")?;
        if ttl_seconds == 0 {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "VM attachment grant TTL must be positive",
            ));
        }
        Ok(Self {
            issuer,
            audience,
            ttl_seconds,
            signer,
            sequence: AtomicU64::new(1),
        })
    }

    /// Issues a signed grant for an already authenticated, authorized device.
    pub fn issue(
        &self,
        vm_id: &str,
        device_id: &str,
        actions: Vec<VmAttachAction>,
        now_unix_seconds: u64,
    ) -> Result<String, RelayError> {
        valid_identifier(vm_id, "VM identifier")?;
        valid_identifier(device_id, "device identifier")?;
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed);
        let grant = VmAttachGrant {
            version: VmAttachGrant::VERSION,
            grant_id: format!("vm-grant-{sequence}"),
            issuer: self.issuer.clone(),
            audience: self.audience.clone(),
            vm_id: vm_id.to_owned(),
            device_id: device_id.to_owned(),
            actions,
            issued_at_unix_seconds: now_unix_seconds,
            not_before_unix_seconds: now_unix_seconds,
            expires_at_unix_seconds: now_unix_seconds.saturating_add(self.ttl_seconds),
            nonce: format!("vm-nonce-{sequence}"),
        };
        grant
            .validate(&VmAttachGrantValidation {
                issuer: &self.issuer,
                audience: &self.audience,
                vm_id,
                device_id,
                now_unix_seconds,
                clock_skew_seconds: 0,
            })
            .map_err(|error| RelayError::new(RelayErrorCode::InvalidToken, error.to_string()))?;
        self.signer.issue(&grant)
    }
}

fn invalid(message: &'static str) -> RelayError {
    RelayError::new(RelayErrorCode::InvalidToken, message)
}

fn valid_identifier(value: &str, name: &'static str) -> Result<(), RelayError> {
    let valid = !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    valid.then_some(()).ok_or_else(|| invalid(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct RecordingIssuer(Mutex<Option<VmAttachGrant>>);

    impl VmAttachGrantIssuer for RecordingIssuer {
        fn issue(&self, grant: &VmAttachGrant) -> Result<String, RelayError> {
            *self.0.lock().expect("issuer mutex") = Some(grant.clone());
            Ok("signed-vm-grant".into())
        }
    }

    fn grant() -> VmAttachGrant {
        VmAttachGrant {
            version: VmAttachGrant::VERSION,
            grant_id: "grant-1".into(),
            issuer: "gateway".into(),
            audience: "product-os-vm".into(),
            vm_id: "owner_vm-1".into(),
            device_id: "device-1".into(),
            actions: vec![VmAttachAction::Attach, VmAttachAction::Input],
            issued_at_unix_seconds: 10,
            not_before_unix_seconds: 10,
            expires_at_unix_seconds: 20,
            nonce: "nonce-1".into(),
        }
    }

    fn expected() -> VmAttachGrantValidation<'static> {
        VmAttachGrantValidation {
            issuer: "gateway",
            audience: "product-os-vm",
            vm_id: "owner_vm-1",
            device_id: "device-1",
            now_unix_seconds: 11,
            clock_skew_seconds: 0,
        }
    }

    #[test]
    fn accepts_a_bound_unexpired_attachment_grant() {
        assert!(grant().validate(&expected()).is_ok());
    }

    #[test]
    fn rejects_expired_unbound_or_non_attach_grants() {
        let mut expired = grant();
        expired.expires_at_unix_seconds = 11;
        assert!(expired.validate(&expected()).is_err());
        let mut unbound = grant();
        unbound.vm_id = "other_vm".into();
        assert!(unbound.validate(&expected()).is_err());
        let mut no_attach = grant();
        no_attach.actions = vec![VmAttachAction::Observe];
        assert!(no_attach.validate(&expected()).is_err());
    }

    #[test]
    fn authority_mints_only_bound_attach_grants() {
        let signer = Arc::new(RecordingIssuer(Mutex::new(None)));
        let authority = VmAttachGrantAuthority::new("gateway", "product-os-vm", 30, signer.clone())
            .expect("authority");
        assert_eq!(
            authority
                .issue("owner_vm-1", "device-1", vec![VmAttachAction::Attach], 100,)
                .expect("signed grant"),
            "signed-vm-grant"
        );
        let grant = signer
            .0
            .lock()
            .expect("issuer mutex")
            .clone()
            .expect("issued grant");
        assert_eq!(grant.vm_id, "owner_vm-1");
        assert_eq!(grant.device_id, "device-1");
        assert_eq!(grant.expires_at_unix_seconds, 130);
    }

    #[test]
    fn console_frames_bind_session_and_reject_unbounded_or_raw_input() {
        let limits = VmConsoleFrameLimits {
            session_id: "grant-1",
            input_enabled: true,
            maximum_display_bytes: 16,
        };
        assert!(VmConsoleFrame::Input(VmConsoleInputFrame {
            session_id: "grant-1".into(),
            sequence: 1,
            event: VmConsoleInputEvent::Key {
                usage_id: 4,
                pressed: true,
            },
        })
        .validate(&limits)
        .is_ok());
        assert!(VmConsoleFrame::Display(VmConsoleDisplayFrame {
            session_id: "grant-1".into(),
            sequence: 1,
            encoding: "jpeg".into(),
            key_frame: true,
            bytes: vec![1, 2, 3],
        })
        .validate(&limits)
        .is_ok());
        assert!(VmConsoleFrame::Input(VmConsoleInputFrame {
            session_id: "other-session".into(),
            sequence: 1,
            event: VmConsoleInputEvent::Key {
                usage_id: 4,
                pressed: true,
            },
        })
        .validate(&limits)
        .is_err());
        assert!(VmConsoleFrame::Input(VmConsoleInputFrame {
            session_id: "grant-1".into(),
            sequence: 1,
            event: VmConsoleInputEvent::Key {
                usage_id: 0,
                pressed: true,
            },
        })
        .validate(&limits)
        .is_err());
        assert!(VmConsoleFrame::Display(VmConsoleDisplayFrame {
            session_id: "grant-1".into(),
            sequence: 2,
            encoding: "raw-rgba".into(),
            key_frame: false,
            bytes: vec![0; 17],
        })
        .validate(&limits)
        .is_err());
        assert!(VmConsoleFrame::Input(VmConsoleInputFrame {
            session_id: "grant-1".into(),
            sequence: 1,
            event: VmConsoleInputEvent::PointerMove { x: 1, y: 1 },
        })
        .validate(&VmConsoleFrameLimits {
            input_enabled: false,
            ..limits
        })
        .is_err());
    }

    #[test]
    fn console_stream_enforces_direction_order_and_terminal_close() {
        let limits = VmConsoleFrameLimits {
            session_id: "grant-1",
            input_enabled: true,
            maximum_display_bytes: 16,
        };
        let mut stream = VmConsoleStreamState::new(limits).expect("stream state");
        let input = VmConsoleFrame::Input(VmConsoleInputFrame {
            session_id: "grant-1".into(),
            sequence: 1,
            event: VmConsoleInputEvent::Key {
                usage_id: 4,
                pressed: true,
            },
        });
        assert!(stream.accept_mobile(&input).is_ok());
        assert!(stream.accept_mobile(&input).is_err());
        assert!(stream.accept_host(&input).is_err());
        let display = VmConsoleFrame::Display(VmConsoleDisplayFrame {
            session_id: "grant-1".into(),
            sequence: 1,
            encoding: "jpeg".into(),
            key_frame: true,
            bytes: vec![1],
        });
        assert!(stream.accept_host(&display).is_ok());
        assert!(stream.accept_host(&display).is_err());
        let mobile_heartbeat = VmConsoleFrame::Heartbeat {
            session_id: "grant-1".into(),
            sequence: 1,
        };
        assert!(stream.accept_mobile(&mobile_heartbeat).is_ok());
        assert!(stream.accept_mobile(&mobile_heartbeat).is_err());
        let close = VmConsoleFrame::Close {
            session_id: "grant-1".into(),
        };
        assert!(stream.accept_host(&close).is_ok());
        assert!(stream.is_closed());
        assert!(stream.accept_mobile(&mobile_heartbeat).is_err());
    }
}
