//! Validation for correlation identifiers used in operational events.
use product_os_log_trace::Identifier;

pub fn parse_request_identifier(value: &str) -> Option<Identifier> {
    Identifier::from_request_header(value)
}

pub fn parse_traceparent_identifier(value: &str) -> Option<Identifier> {
    Identifier::from_traceparent(value)
}
