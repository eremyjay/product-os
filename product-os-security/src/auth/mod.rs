//! Authentication tags for payloads, query parameters, headers and requests.
//!
//! Structured tags use a versioned, length-prefixed encoding. Tags from older
//! releases are intentionally incompatible. Request signing covers only the
//! supplied fields. Callers should bind the HTTP method, target and replay
//! protection in those fields when their protocol requires them.

#[cfg(feature = "auth_verify")]
use std::collections::BTreeMap;
use std::prelude::v1::*;

/// Converts a payload to the exact bytes to authenticate.
pub trait AsByteVector {
    /// Return the payload bytes.
    fn as_byte_vector(&self) -> Vec<u8>;
}

impl AsByteVector for serde_json::Value {
    fn as_byte_vector(&self) -> Vec<u8> {
        self.to_string().into_bytes()
    }
}

#[cfg(feature = "auth_verify")]
fn field(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
    out.extend_from_slice(bytes);
}

#[cfg(feature = "auth_verify")]
fn map_bytes(map: &BTreeMap<String, String>, encoded: bool, excluded: &[&str]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for (name, value) in map {
        if excluded.iter().any(|e| e.eq_ignore_ascii_case(name)) {
            continue;
        }
        if encoded {
            let name = product_os_urlencoding::decode(name).ok()?;
            let value = product_os_urlencoding::decode(value).ok()?;
            field(&mut out, name.to_string().as_bytes());
            field(&mut out, value.to_string().as_bytes());
        } else {
            field(&mut out, name.as_bytes());
            field(&mut out, value.as_bytes());
        }
    }
    Some(out)
}

#[cfg(feature = "auth_verify")]
fn structured_tag(domain: &[u8], data: Option<&[u8]>, key: Option<&[u8]>) -> String {
    let Some(data) = data else {
        return String::new();
    };
    let mut input = Vec::new();
    field(&mut input, domain);
    field(&mut input, data);
    crate::encoding::hex_encode_bytes(&create_auth(&input, key, None))
}

#[cfg(feature = "auth_verify")]
fn request_tag(
    query: Option<&BTreeMap<String, String>>,
    encoded: bool,
    payload: Option<&[u8]>,
    headers: Option<&BTreeMap<String, String>>,
    excluded: &[&str],
    key: Option<&[u8]>,
) -> String {
    let mut input = Vec::new();
    field(&mut input, b"product-os-request-v2");
    let query = match query {
        Some(q) => match map_bytes(q, encoded, &[]) {
            Some(bytes) => Some(bytes),
            None => return String::new(),
        },
        None => None,
    };
    let headers = headers.and_then(|h| map_bytes(h, false, excluded));
    for part in [query.as_deref(), headers.as_deref(), payload] {
        match part {
            Some(bytes) => {
                input.push(1);
                field(&mut input, bytes);
            }
            None => input.push(0),
        }
    }
    crate::encoding::hex_encode_bytes(&create_auth(&input, key, None))
}

#[cfg(feature = "auth_verify")]
fn matches_tag(expected: &str, supplied: &str) -> bool {
    !expected.is_empty() && crate::constant_time_eq(expected.as_bytes(), supplied.as_bytes())
}

/// Create a versioned request tag. An empty result indicates an invalid key or encoding.
#[cfg(feature = "auth_verify")]
pub fn create_auth_request<T: AsByteVector>(
    query: Option<&BTreeMap<String, String>>,
    encoded: bool,
    payload: Option<T>,
    headers: Option<&BTreeMap<String, String>>,
    exclude_headers: &[&str],
    key: Option<&[u8]>,
) -> String {
    let payload = payload.map(|p| p.as_byte_vector());
    request_tag(
        query,
        encoded,
        payload.as_deref(),
        headers,
        exclude_headers,
        key,
    )
}

/// Verify a versioned request tag.
#[cfg(feature = "auth_verify")]
pub fn verify_auth_request<T: AsByteVector>(
    query: Option<&BTreeMap<String, String>>,
    encoded: bool,
    payload: Option<T>,
    headers: Option<&BTreeMap<String, String>>,
    exclude_headers: &[&str],
    tag: &str,
    key: Option<&[u8]>,
) -> bool {
    matches_tag(
        &create_auth_request(query, encoded, payload, headers, exclude_headers, key),
        tag,
    )
}

/// Create a request tag with a JSON payload.
#[cfg(feature = "auth_verify")]
pub fn create_auth_request_json(
    query: Option<&BTreeMap<String, String>>,
    encoded: bool,
    json: Option<&serde_json::Value>,
    headers: Option<&BTreeMap<String, String>>,
    exclude_headers: &[&str],
    key: Option<&[u8]>,
) -> String {
    let payload = json.map(|v| v.to_string().into_bytes());
    request_tag(
        query,
        encoded,
        payload.as_deref(),
        headers,
        exclude_headers,
        key,
    )
}

/// Verify a request tag with a JSON payload.
#[cfg(feature = "auth_verify")]
pub fn verify_auth_request_json(
    query: Option<&BTreeMap<String, String>>,
    encoded: bool,
    json: Option<&serde_json::Value>,
    headers: Option<&BTreeMap<String, String>>,
    exclude_headers: &[&str],
    tag: &str,
    key: Option<&[u8]>,
) -> bool {
    matches_tag(
        &create_auth_request_json(query, encoded, json, headers, exclude_headers, key),
        tag,
    )
}

/// Create a versioned query tag. An empty result indicates invalid input.
#[cfg(feature = "auth_verify")]
pub fn create_auth_query(
    query: &BTreeMap<String, String>,
    encoded: bool,
    key: Option<&[u8]>,
) -> String {
    let bytes = map_bytes(query, encoded, &[]);
    structured_tag(b"product-os-query-v2", bytes.as_deref(), key)
}

/// Verify a query tag.
#[cfg(feature = "auth_verify")]
pub fn verify_auth_query(
    query: &BTreeMap<String, String>,
    encoded: bool,
    tag: &str,
    key: Option<&[u8]>,
) -> bool {
    matches_tag(&create_auth_query(query, encoded, key), tag)
}

/// Create a versioned header tag. Exclusions are case insensitive.
#[cfg(feature = "auth_verify")]
pub fn create_auth_headers(
    headers: &BTreeMap<String, String>,
    exclude_headers: &[&str],
    key: Option<&[u8]>,
) -> String {
    let bytes = map_bytes(headers, false, exclude_headers);
    structured_tag(b"product-os-headers-v2", bytes.as_deref(), key)
}

/// Verify headers with no exclusions.
#[cfg(feature = "auth_verify")]
#[deprecated(
    since = "0.0.65",
    note = "Use verify_auth_headers_v2 with explicit exclusions"
)]
pub fn verify_auth_headers(
    headers: &BTreeMap<String, String>,
    _encoded: bool,
    tag: &str,
    key: Option<&[u8]>,
) -> bool {
    verify_auth_headers_v2(headers, &[], tag, key)
}

/// Verify a header tag with the same exclusions used for creation.
#[cfg(feature = "auth_verify")]
pub fn verify_auth_headers_v2(
    headers: &BTreeMap<String, String>,
    exclude_headers: &[&str],
    tag: &str,
    key: Option<&[u8]>,
) -> bool {
    matches_tag(&create_auth_headers(headers, exclude_headers, key), tag)
}

/// Create a raw payload tag.
#[cfg(feature = "auth_verify")]
pub fn create_auth_payload<T: AsByteVector>(payload: &T, key: Option<&[u8]>) -> Vec<u8> {
    create_auth(&payload.as_byte_vector(), key, None)
}

/// Verify a raw payload tag.
#[cfg(feature = "auth_verify")]
pub fn verify_auth_payload<T: AsByteVector>(payload: &T, tag: &[u8], key: Option<&[u8]>) -> bool {
    verify_auth(&payload.as_byte_vector(), tag, key, None)
}

/// Create a raw JSON tag.
#[cfg(feature = "auth_verify")]
pub fn create_auth_json(json: &serde_json::Value, key: Option<&[u8]>) -> Vec<u8> {
    create_auth(json.to_string().as_bytes(), key, None)
}

/// Verify a raw JSON tag.
#[cfg(feature = "auth_verify")]
pub fn verify_auth_json(json: &serde_json::Value, tag: &[u8], key: Option<&[u8]>) -> bool {
    verify_auth(json.to_string().as_bytes(), tag, key, None)
}

/// Create a Blake2b MAC with a key of 1–64 bytes, or an unkeyed hash for `None`.
/// An empty result indicates an invalid key. Unkeyed hashes provide no authenticity.
#[cfg(feature = "auth_verify")]
pub fn create_auth(data: &[u8], key: Option<&[u8]>, _algorithm: Option<&str>) -> Vec<u8> {
    match key {
        Some(k) if !k.is_empty() => crate::mac::blake2_mac(data, k).unwrap_or_default(),
        Some(_) => Vec::new(),
        None => crate::hash::blake2_hash(data),
    }
}

/// Verify a full-length tag. Invalid keys and tags always fail.
#[cfg(feature = "auth_verify")]
pub fn verify_auth(data: &[u8], tag: &[u8], key: Option<&[u8]>, _algorithm: Option<&str>) -> bool {
    if tag.len() != 64 {
        return false;
    }
    match key {
        Some(k) if !k.is_empty() => crate::mac::blake2_verify_mac(data, tag, k),
        Some(_) => false,
        None => crate::constant_time_eq(&crate::hash::blake2_hash(data), tag),
    }
}
