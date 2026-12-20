//! Validation for correlation identifiers used in operational events.
extern crate std as real_std;
#[allow(unused_imports)]
use self::real_std::{
    borrow::ToOwned,
    boxed::Box,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use product_os_log_trace::Identifier;

pub fn parse_request_identifier(value: &str) -> Option<Identifier> {
    Identifier::from_request_header(value)
}

pub fn parse_traceparent_identifier(value: &str) -> Option<Identifier> {
    Identifier::from_traceparent(value)
}
