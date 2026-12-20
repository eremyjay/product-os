//! Automation websocket envelope parsing helpers.

/// Compatibility shim for a retired websocket protocol-masking experiment.
///
/// Script/path masking is supported separately. Protocol field masking was never negotiated
/// with page clients, so treating it as enabled made a security claim without changing the
/// wire format. We deliberately retain this identity adapter for source compatibility while
/// the socket transport uses its explicit version/capability handshake instead.
#[derive(Clone)]
pub struct ProtocolMask;

impl ProtocolMask {
    pub fn for_origin(_origin: &str, _requested: bool) -> Self {
        Self
    }

    pub fn mask_payload_fields(
        &self,
        instruction_type: &str,
        instruction_kind: &str,
    ) -> (String, String) {
        (instruction_type.to_string(), instruction_kind.to_string())
    }

    pub fn normalize_payload_fields(
        &self,
        instruction_type: &mut String,
        instruction_kind: &mut String,
    ) {
        let _ = (instruction_type, instruction_kind);
    }
}
