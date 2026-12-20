//! # Data Module
//!
//! Data type system for representing and manipulating various data formats.
//!
//! This module provides:
//!
//! - Rich enum-based type system for different data representations
//! - Cross-type equality comparisons
//! - Serialization/deserialization support
//! - Data format detection and validation
//! - Mapping and transformation utilities
//!
//! ## Core Types
//!
//! - [`Data`] - Enum representing different data types (Text, Number, JSON, etc.)
//! - [`DataFormat`] - Enum describing data format classifications
//! - [`Mapping`] - Structure for data mapping and transformations
//!
//! ## Examples
//!
//! ```rust
//! # #[cfg(feature = "data")]
//! # {
//! use product_os_utilities::data::{Data, DataFormat};
//! use chrono::Utc;
//!
//! // Create different data types
//! let text = Data::Text("Hello".to_string());
//! let number = Data::Number(42.5);
//! let integer = Data::Integer(42);
//!
//! // Cross-type equality
//! let text_num = Data::Text("42".to_string());
//! assert_eq!(text_num, integer);
//! # }
//! ```
//!
//! ## Feature Requirements
//!
//! This module requires the `data` feature, which in turn requires `std`.

#[cfg(feature = "data")]
#[allow(unused_imports, clippy::single_component_path_imports)]
use std::prelude::v1::*;

#[cfg(feature = "data")]
use serde::{Deserialize, Serialize};
#[cfg(feature = "data")]
#[allow(unused_imports)]
use std::collections::BTreeMap;
#[cfg(feature = "data")]
use std::ops::Add;
#[cfg(feature = "data")]
use std::str::FromStr;

#[cfg(feature = "data")]
use chrono::{DateTime, FixedOffset, NaiveDateTime, Utc};

#[cfg(feature = "data")]
use product_os_security::AsByteVector;

#[cfg(feature = "data")]
use base64::{engine::general_purpose as base64GP, Engine as _};

#[cfg(feature = "data")]
use crate::{ProductOSError, ProductOSUtilities};

/// Describes data with its format and sample value.
///
/// Used for data schema definition and validation.
#[cfg(feature = "data")]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub struct DataDescribed {
    /// Optional label/name for the data
    pub label: Option<String>,
    /// The format/type of the data
    pub kind: DataFormat,
    /// Sample value boxed to avoid infinite size
    pub sample: Box<Data>,
}

/// Method for transforming data values.
#[cfg(feature = "data")]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DataTransformMethod {
    /// Direct value transformation
    Value,
    /// List-based transformation with identifier
    List(String),
    /// Code-based transformation with direction
    Code(DataTransformDirection),
}

/// Direction of data transformation.
#[cfg(feature = "data")]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DataTransformDirection {
    /// Transform from source format
    From,
    /// Transform to target format
    To,
}

/// Mode for data mapping operations.
#[cfg(feature = "data")]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DataMappingMode {
    /// Input mapping mode
    Input,
    /// Output mapping mode
    Output,
    /// Direct value mapping
    Value,
    /// Sample data mapping
    Sample,
}

/// Classification of data formats.
///
/// Represents different data type categories for validation and processing.
///
/// # Examples
///
/// ```rust
/// use product_os_utilities::data::DataFormat;
///
/// let json_format = DataFormat::JSON;
/// let mime_format = DataFormat::Mime("image/png".to_string());
/// ```
#[cfg(feature = "data")]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DataFormat {
    /// Key-value map
    Map,
    /// Plain text
    Text,
    /// Numeric value (integer or float)
    Number,
    /// Boolean value
    Boolean,
    /// Date/time value
    Date,
    /// XML document
    XML,
    /// JSON document
    JSON,
    /// YAML document
    YAML,
    /// Array/list
    List,
    /// Base64 encoded data
    Base64,
    /// Binary data
    Binary,
    /// MIME type with identifier
    Mime(String),
    /// Optional value with identifier
    Option(String),
    /// Selection/enum type
    Selection,
    /// Unknown/unidentified format
    Unknown,
}

/// Data type enum supporting multiple formats.
///
/// Provides a unified type system for working with various data representations
/// including primitives, structured data (JSON/YAML/XML), and encoded data (Base64/Binary).
///
/// # Cross-Type Equality
///
/// The `Data` enum implements intelligent cross-type equality, allowing comparisons between
/// compatible types (e.g., `Text("42")` equals `Integer(42)`).
///
/// # Examples
///
/// ```rust
/// # #[cfg(feature = "data")]
/// # {
/// use product_os_utilities::data::Data;
///
/// let text = Data::Text("Hello".to_string());
/// let number = Data::Number(42.5);
/// let integer = Data::Integer(42);
///
/// // Cross-type equality
/// let text_num = Data::Text("42".to_string());
/// assert_eq!(text_num, integer);
/// # }
/// ```
#[cfg(feature = "data")]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Data {
    Text(String),
    Number(f64),
    Integer(i64),
    UnsignedInteger(u64),
    Boolean(bool),
    Date(DateTime<Utc>),
    Time(DateTime<Utc>),
    Binary(Vec<u8>),
    Base64(String),
    JSON(serde_json::Value),
    YAML(serde_yaml::Value),
    XML(String),
    List(Vec<serde_json::Value>),
    Enum(serde_json::Value),
    Map(BTreeMap<String, Mapping>),
    Sample(DataDescribed),
    Nothing,
    Invalid,
}

/// Implements equality comparison for Data types.
///
/// This implementation supports cross-type equality, allowing comparisons between
/// compatible types (e.g., `Text("42")` equals `Integer(42)`).
///
/// # Performance Note
///
/// Some comparisons require creating owned instances for type conversion.
/// This is intentional to support the cross-type equality feature.
///
/// # Clippy Suppressions
///
/// Many clippy lints are suppressed here because:
/// - Cross-type equality inherently requires complex matching and conversions
/// - Code clarity and correctness take precedence over micro-optimizations
/// - Changing these patterns would break the cross-type equality feature
#[cfg(feature = "data")]
#[allow(clippy::cmp_owned)]
#[allow(clippy::match_same_arms)]
#[allow(clippy::cognitive_complexity)]
#[allow(clippy::match_bool)]
#[allow(clippy::useless_conversion)]
#[allow(clippy::needless_return)]
#[allow(clippy::implicit_clone)]
#[allow(clippy::inefficient_to_string)]
#[allow(clippy::unnecessary_to_owned)]
#[allow(clippy::uninlined_format_args)]
#[allow(clippy::manual_unwrap_or)]
#[allow(clippy::needless_bool)]
#[allow(clippy::bool_comparison)]
#[allow(clippy::single_match_else)]
#[allow(clippy::collapsible_else_if)]
#[allow(clippy::match_like_matches_macro)]
#[allow(clippy::redundant_pattern_matching)]
#[allow(clippy::if_then_some_else_none)]
#[allow(clippy::needless_late_init)]
#[allow(clippy::manual_let_else)]
#[allow(clippy::comparison_chain)]
#[allow(clippy::cast_lossless)]
#[allow(clippy::cast_possible_truncation)]
#[allow(clippy::cast_sign_loss)]
#[allow(clippy::cast_precision_loss)]
#[allow(clippy::float_cmp)]
#[allow(clippy::semicolon_if_nothing_returned)]
#[allow(clippy::to_string_in_format_args)]
#[allow(clippy::manual_unwrap_or_default)]
#[allow(clippy::wildcard_enum_match_arm)]
impl PartialEq for Data {
    fn eq(&self, other: &Self) -> bool {
        match self {
            Data::Map(s) => match other {
                Data::Map(o) => {
                    if s.len() != o.len() {
                        return false;
                    }
                    for (sk, sv) in s {
                        match o.get(sk) {
                            None => return false,
                            Some(ov) => {
                                if sv != ov {
                                    return false;
                                }
                            }
                        }
                    }
                    true
                }
                _ => false,
            },
            Data::Text(s) => match other {
                Data::Map(_) => false,
                Data::Text(o) => s == o,
                Data::Number(o) => *s == o.to_string(),
                Data::Integer(o) => *s == o.to_string(),
                Data::UnsignedInteger(o) => *s == o.to_string(),
                Data::Boolean(o) => *s == o.to_string(),
                Data::Date(o) => *s == o.to_string(),
                Data::Time(o) => *s == o.to_string(),
                Data::Binary(o) => *s == String::from_utf8_lossy(o.as_slice()).to_string(),
                Data::Base64(o) => match base64GP::STANDARD_NO_PAD.decode(o) {
                    Ok(o) => s.as_bytes().to_vec() == o,
                    Err(_) => false,
                },
                Data::List(_) => false,
                Data::Enum(o) => *s == o.to_string(),
                Data::JSON(o) => *s == o.to_string(),
                Data::YAML(o) => match o.as_str() {
                    None => false,
                    Some(o) => s == o,
                },
                Data::XML(o) => *s == o.to_string(),
                Data::Sample(_) => false,
                Data::Nothing => s.to_lowercase() == "nothing",
                Data::Invalid => s.to_lowercase() == "invalid",
            },
            Data::Number(s) => match other {
                Data::Map(_) => false,
                Data::Text(o) => {
                    *s == match f64::from_str(o.as_str()) {
                        Ok(o) => o,
                        Err(_) => 0.0,
                    }
                }
                Data::Number(o) => s == o,
                Data::Integer(o) => *s == (*o as f64),
                Data::UnsignedInteger(o) => *s == (*o as f64),
                Data::Boolean(o) => match o {
                    true => *s == 1.0,
                    false => *s == 0.0,
                },
                Data::Date(o) => *s == (o.timestamp() as f64),
                Data::Time(o) => *s == (o.timestamp() as f64),
                Data::Binary(o) => {
                    if o.len() < 8 {
                        return false;
                    }
                    let mut dst = [0u8; 8];
                    dst.clone_from_slice(&o.as_slice()[0..8]);
                    *s == f64::from_be_bytes(dst)
                }
                Data::Base64(o) => match base64GP::STANDARD_NO_PAD.decode(o) {
                    Ok(o) => {
                        if o.len() < 8 {
                            return false;
                        }
                        let mut dst = [0u8; 8];
                        dst.clone_from_slice(&o.as_slice()[0..8]);
                        *s == f64::from_be_bytes(dst)
                    }
                    Err(_) => false,
                },
                Data::List(_) => false,
                Data::Enum(_) => false,
                Data::JSON(o) => match o {
                    serde_json::Value::Null => *s == 0.0,
                    serde_json::Value::Bool(o) => match o {
                        true => *s == 1.0,
                        false => *s == 0.0,
                    },
                    serde_json::Value::Number(n) => match n.as_f64() {
                        None => false,
                        Some(o) => *s == o,
                    },
                    serde_json::Value::String(o) => {
                        *s == match f64::from_str(o.as_str()) {
                            Ok(o) => o,
                            Err(_) => 0.0,
                        }
                    }
                    _ => false,
                },
                Data::YAML(o) => match o.as_f64() {
                    None => false,
                    Some(o) => *s == o,
                },
                Data::XML(_) => false,
                Data::Sample(_) => false,
                Data::Nothing => *s == 0.0,
                Data::Invalid => *s == 0.0,
            },
            Data::Integer(s) => match other {
                Data::Map(_) => false,
                Data::Text(o) => {
                    *s == match i64::from_str(o.as_str()) {
                        Ok(o) => o,
                        Err(_) => 0,
                    }
                }
                Data::Number(o) => *s == (*o as i64),
                Data::Integer(o) => s == o,
                Data::UnsignedInteger(o) => i64::try_from(*o) == Ok(*s),
                Data::Boolean(o) => match o {
                    true => *s == 1,
                    false => *s == 0,
                },
                Data::Date(o) => *s == o.timestamp(),
                Data::Time(o) => *s == o.timestamp(),
                Data::Binary(o) => {
                    if o.len() < 8 {
                        return false;
                    }
                    let mut dst = [0u8; 8];
                    dst.clone_from_slice(&o.as_slice()[0..8]);
                    *s == i64::from_be_bytes(dst)
                }
                Data::Base64(o) => match base64GP::STANDARD_NO_PAD.decode(o) {
                    Ok(o) => {
                        if o.len() < 8 {
                            return false;
                        }
                        let mut dst = [0u8; 8];
                        dst.clone_from_slice(&o.as_slice()[0..8]);
                        *s == i64::from_be_bytes(dst)
                    }
                    Err(_) => false,
                },
                Data::List(_) => false,
                Data::Enum(_) => false,
                Data::JSON(o) => match o {
                    serde_json::Value::Null => *s == 0,
                    serde_json::Value::Bool(o) => match o {
                        true => *s == 1,
                        false => *s == 0,
                    },
                    serde_json::Value::Number(n) => match n.as_i64() {
                        None => false,
                        Some(o) => *s == o,
                    },
                    serde_json::Value::String(o) => {
                        *s == match i64::from_str(o.as_str()) {
                            Ok(o) => o,
                            Err(_) => 0,
                        }
                    }
                    _ => false,
                },
                Data::YAML(o) => match o.as_i64() {
                    None => false,
                    Some(o) => *s == o,
                },
                Data::XML(_) => false,
                Data::Sample(_) => false,
                Data::Nothing => *s == 0,
                Data::Invalid => *s == 0,
            },
            Data::UnsignedInteger(s) => match other {
                Data::Map(_) => false,
                Data::Text(o) => {
                    *s == match u64::from_str(o.as_str()) {
                        Ok(o) => o,
                        Err(_) => 0,
                    }
                }
                Data::Number(o) => *s == (*o as u64),
                Data::Integer(o) => *s == (*o as u64),
                Data::UnsignedInteger(o) => s == o,
                Data::Boolean(o) => match o {
                    true => *s == 1,
                    false => *s == 0,
                },
                Data::Date(o) => *s == (o.timestamp() as u64),
                Data::Time(o) => *s == (o.timestamp() as u64),
                Data::Binary(o) => {
                    if o.len() < 8 {
                        return false;
                    }
                    let mut dst = [0u8; 8];
                    dst.clone_from_slice(&o.as_slice()[0..8]);
                    *s == u64::from_be_bytes(dst)
                }
                Data::Base64(o) => match base64GP::STANDARD_NO_PAD.decode(o) {
                    Ok(o) => {
                        if o.len() < 8 {
                            return false;
                        }
                        let mut dst = [0u8; 8];
                        dst.clone_from_slice(&o.as_slice()[0..8]);
                        *s == u64::from_be_bytes(dst)
                    }
                    Err(_) => false,
                },
                Data::List(_) => false,
                Data::Enum(_) => false,
                Data::JSON(o) => match o {
                    serde_json::Value::Null => *s == 0,
                    serde_json::Value::Bool(o) => match o {
                        true => *s == 1,
                        false => *s == 0,
                    },
                    serde_json::Value::Number(n) => match n.as_u64() {
                        None => false,
                        Some(o) => *s == o,
                    },
                    serde_json::Value::String(o) => {
                        *s == match u64::from_str(o.as_str()) {
                            Ok(o) => o,
                            Err(_) => 0,
                        }
                    }
                    _ => false,
                },
                Data::YAML(o) => match o.as_i64() {
                    None => false,
                    Some(o) => *s == (o as u64),
                },
                Data::XML(_) => false,
                Data::Sample(_) => false,
                Data::Nothing => *s == 0,
                Data::Invalid => *s == 0,
            },
            Data::Boolean(s) => match other {
                Data::Map(_) => false,
                Data::Text(o) => {
                    let other_bool = !matches!(o.to_lowercase().as_str(), "false" | "0" | "0.0");
                    *s == other_bool
                }
                Data::Number(o) => *s == (*o != 0.0),
                Data::Integer(o) => *s == (*o != 0),
                Data::UnsignedInteger(o) => *s == (*o != 0),
                Data::Boolean(o) => s == o,
                Data::Date(o) => *s == (o.timestamp() != 0),
                Data::Time(o) => *s == (o.timestamp() != 0),
                Data::Binary(o) => match o.first() {
                    None => false,
                    Some(o) => *s == (*o != 0),
                },
                Data::Base64(o) => match base64GP::STANDARD_NO_PAD.decode(o) {
                    Ok(o) => match o.first() {
                        None => false,
                        Some(o) => *s == (*o != 0),
                    },
                    Err(_) => false,
                },
                Data::List(_) => false,
                Data::Enum(_) => false,
                Data::JSON(o) => match o {
                    serde_json::Value::Null => !s,
                    serde_json::Value::Bool(o) => s == o,
                    serde_json::Value::Number(n) => match n.as_i64() {
                        None => false,
                        Some(o) => *s == (o != 0),
                    },
                    serde_json::Value::String(o) => {
                        let other_bool =
                            !matches!(o.to_lowercase().as_str(), "false" | "0" | "0.0");
                        *s == other_bool
                    }
                    _ => false,
                },
                Data::YAML(o) => match o.as_bool() {
                    None => false,
                    Some(o) => *s == o,
                },
                Data::XML(_) => false,
                Data::Sample(_) => false,
                Data::Nothing => !s,
                Data::Invalid => !s,
            },
            Data::Date(s) => {
                let s = s.timestamp();

                match other {
                    Data::Map(_) => false,
                    Data::Text(o) => {
                        s == match i64::from_str(o.as_str()) {
                            Ok(o) => o,
                            Err(_) => 0,
                        }
                    }
                    Data::Number(o) => s == (*o as i64),
                    Data::Integer(o) => s == *o,
                    Data::UnsignedInteger(o) => i64::try_from(*o) == Ok(s),
                    Data::Boolean(o) => match o {
                        true => s == 1,
                        false => s == 0,
                    },
                    Data::Date(o) => s == o.timestamp(),
                    Data::Time(o) => s == o.timestamp(),
                    Data::Binary(o) => {
                        if o.len() < 8 {
                            return false;
                        }
                        let mut dst = [0u8; 8];
                        dst.clone_from_slice(&o.as_slice()[0..8]);
                        s == i64::from_be_bytes(dst)
                    }
                    Data::Base64(o) => match base64GP::STANDARD_NO_PAD.decode(o) {
                        Ok(o) => {
                            if o.len() < 8 {
                                return false;
                            }
                            let mut dst = [0u8; 8];
                            dst.clone_from_slice(&o.as_slice()[0..8]);
                            s == i64::from_be_bytes(dst)
                        }
                        Err(_) => false,
                    },
                    Data::List(_) => false,
                    Data::Enum(_) => false,
                    Data::JSON(o) => match o {
                        serde_json::Value::Null => s == 0,
                        serde_json::Value::Bool(o) => match o {
                            true => s == 1,
                            false => s == 0,
                        },
                        serde_json::Value::Number(n) => match n.as_i64() {
                            None => false,
                            Some(o) => s == o,
                        },
                        serde_json::Value::String(o) => {
                            s == match i64::from_str(o.as_str()) {
                                Ok(o) => o,
                                Err(_) => 0,
                            }
                        }
                        _ => false,
                    },
                    Data::YAML(o) => match o.as_i64() {
                        None => false,
                        Some(o) => s == o,
                    },
                    Data::XML(_) => false,
                    Data::Sample(_) => false,
                    Data::Nothing => s == 0,
                    Data::Invalid => s == 0,
                }
            }
            Data::Time(s) => {
                let s = s.timestamp();

                match other {
                    Data::Map(_) => false,
                    Data::Text(o) => {
                        s == match i64::from_str(o.as_str()) {
                            Ok(o) => o,
                            Err(_) => 0,
                        }
                    }
                    Data::Number(o) => s == (*o as i64),
                    Data::Integer(o) => s == *o,
                    Data::UnsignedInteger(o) => i64::try_from(*o) == Ok(s),
                    Data::Boolean(o) => match o {
                        true => s == 1,
                        false => s == 0,
                    },
                    Data::Date(o) => s == o.timestamp(),
                    Data::Time(o) => s == o.timestamp(),
                    Data::Binary(o) => {
                        if o.len() < 8 {
                            return false;
                        }
                        let mut dst = [0u8; 8];
                        dst.clone_from_slice(&o.as_slice()[0..8]);
                        s == i64::from_be_bytes(dst)
                    }
                    Data::Base64(o) => match base64GP::STANDARD_NO_PAD.decode(o) {
                        Ok(o) => {
                            if o.len() < 8 {
                                return false;
                            }
                            let mut dst = [0u8; 8];
                            dst.clone_from_slice(&o.as_slice()[0..8]);
                            s == i64::from_be_bytes(dst)
                        }
                        Err(_) => false,
                    },
                    Data::List(_) => false,
                    Data::Enum(_) => false,
                    Data::JSON(o) => match o {
                        serde_json::Value::Null => s == 0,
                        serde_json::Value::Bool(o) => match o {
                            true => s == 1,
                            false => s == 0,
                        },
                        serde_json::Value::Number(n) => match n.as_i64() {
                            None => false,
                            Some(o) => s == o,
                        },
                        serde_json::Value::String(o) => {
                            s == match i64::from_str(o.as_str()) {
                                Ok(o) => o,
                                Err(_) => 0,
                            }
                        }
                        _ => false,
                    },
                    Data::YAML(o) => match o.as_i64() {
                        None => false,
                        Some(o) => s == o,
                    },
                    Data::XML(_) => false,
                    Data::Sample(_) => false,
                    Data::Nothing => s == 0,
                    Data::Invalid => s == 0,
                }
            }
            Data::Binary(s) => match other {
                Data::Map(_) => false,
                Data::Text(o) => s.as_slice() == o.as_bytes(),
                Data::Number(o) => s.as_slice() == o.to_be_bytes(),
                Data::Integer(o) => s.as_slice() == o.to_be_bytes(),
                Data::UnsignedInteger(o) => s.as_slice() == o.to_be_bytes(),
                Data::Boolean(o) => match o {
                    false => s.as_slice() == [0u8],
                    true => s.as_slice() == [1u8],
                },
                Data::Date(o) => s.as_slice() == o.timestamp().to_be_bytes(),
                Data::Time(o) => s.as_slice() == o.timestamp().to_be_bytes(),
                Data::Binary(o) => s == o,
                Data::Base64(o) => match base64GP::STANDARD_NO_PAD.decode(o) {
                    Ok(o) => s.as_slice() == o.as_slice(),
                    Err(_) => false,
                },
                Data::List(o) => {
                    let mut dst: Vec<u8> = vec![];

                    for v in o {
                        match v {
                            serde_json::Value::Null => dst.push(0),
                            serde_json::Value::Bool(b) => match b {
                                false => dst.push(0),
                                true => dst.push(1),
                            },
                            serde_json::Value::Number(n) => match n.as_u64() {
                                None => return false,
                                Some(u) => dst.extend_from_slice(&u.to_be_bytes()),
                            },
                            serde_json::Value::String(o) => dst.extend_from_slice(o.as_bytes()),
                            _ => return false,
                        }
                    }

                    s.as_slice() == dst.as_slice()
                }
                Data::Enum(o) => match o {
                    serde_json::Value::Null => s.as_slice() == [0u8],
                    serde_json::Value::Bool(b) => match b {
                        false => s.as_slice() == [0u8],
                        true => s.as_slice() == [1u8],
                    },
                    serde_json::Value::Number(n) => match n.as_u64() {
                        None => false,
                        Some(u) => s.as_slice() == u.to_be_bytes(),
                    },
                    serde_json::Value::String(o) => s.as_slice() == o.as_bytes(),
                    _ => false,
                },
                Data::JSON(o) => match o {
                    serde_json::Value::Null => s.as_slice() == [0u8],
                    serde_json::Value::Bool(b) => match b {
                        false => s.as_slice() == [0u8],
                        true => s.as_slice() == [1u8],
                    },
                    serde_json::Value::Number(n) => match n.as_u64() {
                        None => false,
                        Some(u) => s.as_slice() == u.to_be_bytes(),
                    },
                    serde_json::Value::String(o) => s.as_slice() == o.as_bytes(),
                    _ => false,
                },
                Data::YAML(o) => match o.as_str() {
                    None => false,
                    Some(o) => s.as_slice() == o.as_bytes(),
                },
                Data::XML(_) => false,
                Data::Sample(_) => false,
                Data::Nothing => s.as_slice() == b"nothing",
                Data::Invalid => s.as_slice() == b"invalid",
            },
            Data::Base64(s) => {
                let s = match base64GP::STANDARD_NO_PAD.decode(s) {
                    Ok(o) => o,
                    Err(_) => return false,
                };

                match other {
                    Data::Map(_) => false,
                    Data::Text(o) => s.as_slice() == o.as_bytes(),
                    Data::Number(o) => s.as_slice() == o.to_be_bytes(),
                    Data::Integer(o) => s.as_slice() == o.to_be_bytes(),
                    Data::UnsignedInteger(o) => s.as_slice() == o.to_be_bytes(),
                    Data::Boolean(o) => match o {
                        false => s.as_slice() == [0u8],
                        true => s.as_slice() == [1u8],
                    },
                    Data::Date(o) => s.as_slice() == o.timestamp().to_be_bytes(),
                    Data::Time(o) => s.as_slice() == o.timestamp().to_be_bytes(),
                    Data::Binary(o) => s.as_slice() == o.as_slice(),
                    Data::Base64(o) => match base64GP::STANDARD_NO_PAD.decode(o) {
                        Ok(o) => s == o,
                        Err(_) => false,
                    },
                    Data::List(o) => {
                        let mut dst: Vec<u8> = vec![];

                        for v in o {
                            match v {
                                serde_json::Value::Null => dst.push(0),
                                serde_json::Value::Bool(b) => match b {
                                    false => dst.push(0),
                                    true => dst.push(1),
                                },
                                serde_json::Value::Number(n) => match n.as_u64() {
                                    None => return false,
                                    Some(u) => dst.extend_from_slice(&u.to_be_bytes()),
                                },
                                serde_json::Value::String(o) => dst.extend_from_slice(o.as_bytes()),
                                _ => return false,
                            }
                        }

                        s == dst
                    }
                    Data::Enum(o) => match o {
                        serde_json::Value::Null => s.as_slice() == [0u8],
                        serde_json::Value::Bool(b) => match b {
                            false => s.as_slice() == [0u8],
                            true => s.as_slice() == [1u8],
                        },
                        serde_json::Value::Number(n) => match n.as_u64() {
                            None => false,
                            Some(u) => s.as_slice() == u.to_be_bytes(),
                        },
                        serde_json::Value::String(o) => s.as_slice() == o.as_bytes(),
                        _ => false,
                    },
                    Data::JSON(o) => match o {
                        serde_json::Value::Null => s.as_slice() == [0u8],
                        serde_json::Value::Bool(b) => match b {
                            false => s.as_slice() == [0u8],
                            true => s.as_slice() == [1u8],
                        },
                        serde_json::Value::Number(n) => match n.as_u64() {
                            None => false,
                            Some(u) => s.as_slice() == u.to_be_bytes(),
                        },
                        serde_json::Value::String(o) => s.as_slice() == o.as_bytes(),
                        _ => false,
                    },
                    Data::YAML(o) => match o.as_str() {
                        None => false,
                        Some(o) => s.as_slice() == o.as_bytes(),
                    },
                    Data::XML(_) => false,
                    Data::Sample(_) => false,
                    Data::Nothing => s.as_slice() == b"nothing",
                    Data::Invalid => s.as_slice() == b"invalid",
                }
            }
            Data::List(s) => {
                let mut dst: Vec<u8> = vec![];

                for v in s {
                    match v {
                        serde_json::Value::Null => dst.push(0),
                        serde_json::Value::Bool(b) => match b {
                            false => dst.push(0),
                            true => dst.push(1),
                        },
                        serde_json::Value::Number(n) => match n.as_u64() {
                            None => return false,
                            Some(u) => dst.extend_from_slice(&u.to_be_bytes()),
                        },
                        serde_json::Value::String(o) => dst.extend_from_slice(o.as_bytes()),
                        _ => return false,
                    }
                }

                let s = dst;

                match other {
                    Data::Map(_) => false,
                    Data::Text(o) => s.as_slice() == o.as_bytes(),
                    Data::Number(o) => s.as_slice() == o.to_be_bytes(),
                    Data::Integer(o) => s.as_slice() == o.to_be_bytes(),
                    Data::UnsignedInteger(o) => s.as_slice() == o.to_be_bytes(),
                    Data::Boolean(o) => match o {
                        false => s.as_slice() == [0u8],
                        true => s.as_slice() == [1u8],
                    },
                    Data::Date(o) => s.as_slice() == o.timestamp().to_be_bytes(),
                    Data::Time(o) => s.as_slice() == o.timestamp().to_be_bytes(),
                    Data::Binary(o) => s.as_slice() == o.as_slice(),
                    Data::Base64(o) => match base64GP::STANDARD_NO_PAD.decode(o) {
                        Ok(o) => s == o,
                        Err(_) => false,
                    },
                    Data::List(o) => {
                        let mut dst: Vec<u8> = vec![];

                        for v in o {
                            match v {
                                serde_json::Value::Null => dst.push(0),
                                serde_json::Value::Bool(b) => match b {
                                    false => dst.push(0),
                                    true => dst.push(1),
                                },
                                serde_json::Value::Number(n) => match n.as_u64() {
                                    None => return false,
                                    Some(u) => dst.extend_from_slice(&u.to_be_bytes()),
                                },
                                serde_json::Value::String(o) => dst.extend_from_slice(o.as_bytes()),
                                _ => return false,
                            }
                        }

                        s == dst
                    }
                    Data::Enum(o) => match o {
                        serde_json::Value::Null => s.as_slice() == [0u8],
                        serde_json::Value::Bool(b) => match b {
                            false => s.as_slice() == [0u8],
                            true => s.as_slice() == [1u8],
                        },
                        serde_json::Value::Number(n) => match n.as_u64() {
                            None => false,
                            Some(u) => s.as_slice() == u.to_be_bytes(),
                        },
                        serde_json::Value::String(o) => s.as_slice() == o.as_bytes(),
                        _ => false,
                    },
                    Data::JSON(o) => match o {
                        serde_json::Value::Null => s.as_slice() == [0u8],
                        serde_json::Value::Bool(b) => match b {
                            false => s.as_slice() == [0u8],
                            true => s.as_slice() == [1u8],
                        },
                        serde_json::Value::Number(n) => match n.as_u64() {
                            None => false,
                            Some(u) => s.as_slice() == u.to_be_bytes(),
                        },
                        serde_json::Value::String(o) => s.as_slice() == o.as_bytes(),
                        _ => false,
                    },
                    Data::YAML(o) => match o.as_str() {
                        None => false,
                        Some(o) => s.as_slice() == o.as_bytes(),
                    },
                    Data::XML(_) => false,
                    Data::Sample(_) => false,
                    Data::Nothing => s.as_slice() == b"nothing",
                    Data::Invalid => s.as_slice() == b"invalid",
                }
            }
            Data::Enum(s) => match s {
                serde_json::Value::Null => Data::Nothing.eq(other),
                serde_json::Value::Bool(b) => Data::Boolean(b.to_owned()).eq(other),
                serde_json::Value::Number(n) => match n.as_f64() {
                    None => return false,
                    Some(f) => Data::Number(f).eq(other),
                },
                serde_json::Value::String(s) => Data::Text(s.to_owned()).eq(other),
                serde_json::Value::Array(a) => Data::List(a.to_owned()).eq(other),
                serde_json::Value::Object(_) => Data::Binary(s.as_byte_vector()).eq(other),
            },
            Data::JSON(s) => match s {
                serde_json::Value::Null => Data::Nothing.eq(other),
                serde_json::Value::Bool(b) => Data::Boolean(b.to_owned()).eq(other),
                serde_json::Value::Number(n) => match n.as_f64() {
                    None => return false,
                    Some(f) => Data::Number(f).eq(other),
                },
                serde_json::Value::String(s) => Data::Text(s.to_owned()).eq(other),
                serde_json::Value::Array(a) => Data::List(a.to_owned()).eq(other),
                serde_json::Value::Object(_) => Data::Binary(s.as_byte_vector()).eq(other),
            },
            Data::YAML(s) => {
                let yaml = s;

                match yaml.as_str() {
                    None => match yaml.as_f64() {
                        None => match yaml.as_bool() {
                            None => false,
                            Some(o) => Data::Boolean(o).eq(other),
                        },
                        Some(o) => Data::Number(o).eq(other),
                    },
                    Some(o) => Data::Text(o.to_string()).eq(other),
                }
            }
            Data::XML(_) => false,
            Data::Sample(_) => false,
            Data::Nothing => Data::Boolean(false).eq(other),
            Data::Invalid => Data::Boolean(false).eq(other),
        }
    }
}

/// Implementation block for Data type operations.
///
/// Contains methods for processing, converting, and manipulating Data values.
///
/// Note: Many clippy warnings are suppressed here because they would either:
/// - Break the public API (parameter passing changes)
/// - Reduce code clarity (complex match simplifications)
/// - Require breaking changes for minor style improvements
#[cfg(feature = "data")]
#[allow(clippy::match_bool)]
#[allow(clippy::useless_conversion)]
#[allow(clippy::unnecessary_wraps)]
#[allow(clippy::too_many_lines)]
#[allow(clippy::needless_pass_by_value)]
#[allow(clippy::uninlined_format_args)]
#[allow(clippy::manual_unwrap_or_default)]
#[allow(clippy::single_match_else)]
#[allow(clippy::match_single_binding)]
#[allow(clippy::needless_return)]
#[allow(clippy::redundant_pattern_matching)]
#[allow(clippy::manual_let_else)]
#[allow(clippy::collapsible_match)]
#[allow(clippy::unnecessary_to_owned)]
#[allow(clippy::implicit_clone)]
#[allow(clippy::needless_bool)]
#[allow(clippy::bool_comparison)]
#[allow(clippy::single_char_pattern)]
#[allow(clippy::manual_strip)]
#[allow(clippy::explicit_iter_loop)]
#[allow(clippy::needless_late_init)]
#[allow(clippy::needless_borrows_for_generic_args)]
#[allow(clippy::iter_nth_zero)]
#[allow(clippy::comparison_to_empty)]
#[allow(clippy::match_like_matches_macro)]
#[allow(clippy::redundant_closure)]
#[allow(clippy::map_unwrap_or)]
#[allow(clippy::unnecessary_unwrap)]
#[allow(clippy::manual_ok_or)]
#[allow(clippy::redundant_field_names)]
#[allow(clippy::useless_format)]
#[allow(clippy::unnecessary_operation)]
#[allow(clippy::assign_op_pattern)]
#[allow(clippy::inefficient_to_string)]
#[allow(clippy::question_mark)]
#[allow(clippy::single_char_add_str)]
#[allow(clippy::unnecessary_semicolon)]
#[allow(clippy::semicolon_if_nothing_returned)]
#[allow(clippy::to_string_in_format_args)]
#[allow(clippy::never_loop)]
#[allow(clippy::if_not_else)]
#[allow(clippy::cast_possible_truncation)]
#[allow(clippy::match_same_arms)]
#[allow(clippy::cmp_owned)]
#[allow(clippy::manual_map)]
#[allow(clippy::redundant_closure_for_method_calls)]
#[allow(clippy::wildcard_enum_match_arm)]
impl Data {
    pub fn process_binary(
        raw: &[u8],
        kind: DataFormat,
        options: BTreeMap<String, serde_json::Value>,
        throw_error: bool,
    ) -> Result<Data, ProductOSError> {
        match kind {
            DataFormat::Text => match String::from_utf8(raw.to_vec()) {
                Ok(s) => Ok(Data::Text(s)),
                Err(e) => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from(e.to_string()))),
                    false => Ok(Data::Text(String::new())),
                },
            },
            DataFormat::Number => {
                if raw.len() < 8 {
                    return match throw_error {
                        true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                        false => Ok(Data::Number(0.0)),
                    };
                }

                let big_endian = [
                    raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
                ];
                Ok(Data::Number(f64::from_be_bytes(big_endian)))
            }
            DataFormat::Boolean => {
                let mut result = false;

                for byte in raw {
                    if byte.to_owned() != 0 {
                        result = true
                    }
                }

                Ok(Data::Boolean(result))
            }
            DataFormat::Date => match String::from_utf8(raw.to_vec()) {
                Ok(s) => match NaiveDateTime::from_str(s.as_str()) {
                    Ok(ndt) => Ok(Data::Date(DateTime::<Utc>::from_naive_utc_and_offset(
                        ndt, Utc,
                    ))),
                    Err(_) => {
                        if raw.len() < 8 {
                            return match throw_error {
                                true => {
                                    Err(ProductOSError::GenericError(String::from("Invalid value")))
                                }
                                false => Ok(Data::Date(DateTime::default())),
                            };
                        }

                        let big_endian = [
                            raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
                        ];

                        let i = i64::from_be_bytes(big_endian);
                        match DateTime::from_timestamp(i, 0) {
                            None => match throw_error {
                                true => Err(ProductOSError::GenericError(String::from(
                                    "Invalid timestamp number",
                                ))),
                                false => Ok(Data::Date(DateTime::default())),
                            },
                            Some(dt) => Ok(Data::Date(dt)),
                        }
                    }
                },
                Err(e) => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from(e.to_string()))),
                    false => Ok(Data::Date(DateTime::default())),
                },
            },
            DataFormat::XML => match String::from_utf8(raw.to_vec()) {
                Ok(s) => {
                    let parser = xml::EventReader::from_str(s.as_str());

                    for first in parser {
                        return match first {
                            Ok(_) => Ok(Data::XML(s)),
                            Err(e) => match throw_error {
                                true => {
                                    Err(ProductOSError::GenericError(String::from(e.to_string())))
                                }
                                false => Ok(Data::XML(s)),
                            },
                        };
                    }

                    match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "Empty XML value found",
                        ))),
                        false => Ok(Data::XML(String::from("<empty></empty>"))),
                    }
                }
                Err(e) => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from(e.to_string()))),
                    false => Ok(Data::XML(String::from("<empty></empty>"))),
                },
            },
            DataFormat::JSON => match String::from_utf8(raw.to_vec()) {
                Ok(s) => match serde_json::Value::from_str(s.as_str()) {
                    Ok(v) => Ok(Data::JSON(v)),
                    Err(e) => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(e.to_string()))),
                        false => Ok(Data::JSON(serde_json::Value::Null)),
                    },
                },
                Err(e) => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from(e.to_string()))),
                    false => Ok(Data::JSON(serde_json::Value::Null)),
                },
            },
            DataFormat::List => match String::from_utf8(raw.to_vec()) {
                Ok(s) => {
                    let v: Vec<serde_json::Value> = s
                        .split(',')
                        .map(|part| serde_json::Value::String(part.trim().to_string()))
                        .collect();
                    Ok(Data::List(v))
                }
                Err(e) => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from(e.to_string()))),
                    false => Ok(Data::List(vec![])),
                },
            },
            DataFormat::Base64 => Ok(Data::Base64(base64GP::STANDARD_NO_PAD.encode(raw))),
            DataFormat::Binary => {
                let mut v: Vec<u8> = vec![];

                for a in raw {
                    v.push(a.to_owned())
                }

                Ok(Data::Binary(v))
            }
            DataFormat::Selection => match String::from_utf8(raw.to_vec()) {
                Ok(s) => match options.get(s.as_str()) {
                    None => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "No option match found",
                        ))),
                        false => Ok(Data::Enum(serde_json::Value::Null)),
                    },
                    Some(v) => Ok(Data::Enum(v.to_owned())),
                },
                Err(e) => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from(e.to_string()))),
                    false => Ok(Data::Enum(serde_json::Value::Null)),
                },
            },
            _ => match throw_error {
                true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                false => {
                    let mut v: Vec<u8> = vec![];

                    for a in raw {
                        v.push(a.to_owned())
                    }

                    Ok(Data::Binary(v))
                }
            },
        }
    }

    pub fn process_json(
        json: serde_json::Value,
        kind: DataFormat,
        options: BTreeMap<String, serde_json::Value>,
        throw_error: bool,
    ) -> Result<Data, ProductOSError> {
        match kind {
            DataFormat::Text => match json {
                serde_json::Value::String(s) => Ok(Data::Text(s)),
                serde_json::Value::Bool(b) => Ok(Data::Text(b.to_string())),
                serde_json::Value::Number(n) => Ok(Data::Text(n.to_string())),
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Text(String::new())),
                },
            },
            DataFormat::Number => match json {
                serde_json::Value::Bool(b) => match b {
                    true => Ok(Data::Number(1.0)),
                    false => Ok(Data::Number(0.0)),
                },
                serde_json::Value::Number(n) => match n.as_f64() {
                    None => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "Invalid number value",
                        ))),
                        false => Ok(Data::Number(0.0)),
                    },
                    Some(f) => Ok(Data::Number(f)),
                },
                serde_json::Value::String(s) => match f64::from_str(s.as_str()) {
                    Ok(f) => Ok(Data::Number(f)),
                    Err(e) => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(e.to_string()))),
                        false => Ok(Data::Number(0.0)),
                    },
                },
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Number(0.0)),
                },
            },
            DataFormat::Boolean => match json {
                serde_json::Value::Bool(b) => Ok(Data::Boolean(b)),
                serde_json::Value::Number(n) => match n.as_f64() {
                    None => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "Invalid number for boolean",
                        ))),
                        false => Ok(Data::Boolean(false)),
                    },
                    Some(f) => {
                        if f == 0.0 {
                            Ok(Data::Boolean(false))
                        } else {
                            Ok(Data::Boolean(true))
                        }
                    }
                },
                serde_json::Value::String(s) => match s.to_lowercase().as_str() {
                    "none" | "null" | "0" | "0.0" | "false" => Ok(Data::Boolean(false)),
                    _ => Ok(Data::Boolean(true)),
                },
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Boolean(false)),
                },
            },
            DataFormat::Date => match json {
                serde_json::Value::Number(n) => match n.as_f64() {
                    None => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "Invalid number for timestamp",
                        ))),
                        false => Ok(Data::Date(DateTime::default())),
                    },
                    Some(f) => {
                        let i = f as i64;

                        match DateTime::from_timestamp(i, 0) {
                            None => match throw_error {
                                true => Err(ProductOSError::GenericError(String::from(
                                    "Invalid timestamp number",
                                ))),
                                false => Ok(Data::Date(DateTime::default())),
                            },
                            Some(dt) => Ok(Data::Date(dt)),
                        }
                    }
                },
                serde_json::Value::String(s) => match NaiveDateTime::from_str(s.as_str()) {
                    Ok(ndt) => Ok(Data::Date(DateTime::<Utc>::from_naive_utc_and_offset(
                        ndt, Utc,
                    ))),
                    Err(_) => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "Invalid date string",
                        ))),
                        false => Ok(Data::Date(DateTime::default())),
                    },
                },
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Date(DateTime::default())),
                },
            },
            DataFormat::XML => {
                // xml::reader::EventReader<&'a[u8]>
                match json {
                    serde_json::Value::String(s) => {
                        let parser = xml::EventReader::from_str(s.as_str());

                        for first in parser {
                            return match first {
                                Ok(_) => Ok(Data::XML(s)),
                                Err(e) => match throw_error {
                                    true => Err(ProductOSError::GenericError(String::from(
                                        e.to_string(),
                                    ))),
                                    false => Ok(Data::XML(String::from("<empty></empty>"))),
                                },
                            };
                        }

                        match throw_error {
                            true => Err(ProductOSError::GenericError(String::from(
                                "Empty XML value found",
                            ))),
                            false => Ok(Data::XML(String::from("<empty></empty>"))),
                        }
                    }
                    _ => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                        false => Ok(Data::XML(String::from("<empty></empty>"))),
                    },
                }
            }
            DataFormat::JSON => Ok(Data::JSON(json)),
            DataFormat::List => match json {
                serde_json::Value::Array(a) => Ok(Data::List(a)),
                serde_json::Value::String(s) => {
                    let mut v = vec![];
                    for a in s.chars() {
                        v.push(serde_json::Value::String(a.to_string()))
                    }
                    Ok(Data::List(v))
                }
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::List(vec![])),
                },
            },
            DataFormat::Base64 => match json {
                serde_json::Value::Number(n) => match n.as_f64() {
                    None => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "Not a valid number",
                        ))),
                        false => Ok(Data::Base64(String::new())),
                    },
                    Some(f) => Ok(Data::Base64(
                        base64GP::STANDARD_NO_PAD.encode(f.to_string()),
                    )),
                },
                serde_json::Value::String(s) => {
                    Ok(Data::Base64(base64GP::STANDARD_NO_PAD.encode(s)))
                }
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Base64(String::new())),
                },
            },
            DataFormat::Binary => match json {
                serde_json::Value::String(s) => {
                    let mut v: Vec<u8> = vec![];

                    for a in s.chars() {
                        v.push(a.to_string().as_bytes().first().unwrap().to_owned())
                    }
                    Ok(Data::Binary(v))
                }
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Binary(vec![])),
                },
            },
            DataFormat::Selection => match json {
                serde_json::Value::String(s) => match options.get(s.as_str()) {
                    None => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "No option match found",
                        ))),
                        false => Ok(Data::Enum(serde_json::Value::Null)),
                    },
                    Some(v) => Ok(Data::Enum(v.to_owned())),
                },
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Enum(serde_json::Value::Null)),
                },
            },
            _ => match throw_error {
                true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                false => Ok(Data::JSON(json)),
            },
        }
    }

    pub fn process_yaml_raw(
        yaml_string: String,
        throw_error: bool,
    ) -> Result<Data, ProductOSError> {
        match ProductOSUtilities::string_to_yaml(yaml_string.as_str()) {
            Ok(yaml) => Ok(Data::YAML(yaml)),
            Err(e) => match throw_error {
                true => Err(ProductOSError::GenericError(format!("{}", e))),
                false => Ok(Data::Text(String::new())),
            },
        }
    }

    pub fn process_yaml(
        yaml: serde_yaml::Value,
        kind: DataFormat,
        options: BTreeMap<String, serde_json::Value>,
        throw_error: bool,
    ) -> Result<Data, ProductOSError> {
        match kind {
            DataFormat::Text => match yaml {
                serde_yaml::Value::String(s) => Ok(Data::Text(s)),
                serde_yaml::Value::Bool(b) => Ok(Data::Text(b.to_string())),
                serde_yaml::Value::Number(n) => Ok(Data::Text(n.to_string())),
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Text(String::new())),
                },
            },
            DataFormat::Number => match yaml {
                serde_yaml::Value::Bool(b) => match b {
                    true => Ok(Data::Number(1.0)),
                    false => Ok(Data::Number(0.0)),
                },
                serde_yaml::Value::Number(n) => match n.as_f64() {
                    None => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "Invalid number value",
                        ))),
                        false => Ok(Data::Number(0.0)),
                    },
                    Some(f) => Ok(Data::Number(f)),
                },
                serde_yaml::Value::String(s) => match f64::from_str(s.as_str()) {
                    Ok(f) => Ok(Data::Number(f)),
                    Err(e) => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(e.to_string()))),
                        false => Ok(Data::Number(0.0)),
                    },
                },
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Number(0.0)),
                },
            },
            DataFormat::Boolean => match yaml {
                serde_yaml::Value::Bool(b) => Ok(Data::Boolean(b)),
                serde_yaml::Value::Number(n) => match n.as_f64() {
                    None => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "Invalid number for boolean",
                        ))),
                        false => Ok(Data::Boolean(false)),
                    },
                    Some(f) => {
                        if f == 0.0 {
                            Ok(Data::Boolean(false))
                        } else {
                            Ok(Data::Boolean(true))
                        }
                    }
                },
                serde_yaml::Value::String(s) => match s.to_lowercase().as_str() {
                    "none" | "null" | "0" | "0.0" | "false" => Ok(Data::Boolean(false)),
                    _ => Ok(Data::Boolean(true)),
                },
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Boolean(false)),
                },
            },
            DataFormat::Date => match yaml {
                serde_yaml::Value::Number(n) => match n.as_f64() {
                    None => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "Invalid number for timestamp",
                        ))),
                        false => Ok(Data::Date(DateTime::default())),
                    },
                    Some(f) => {
                        let i = f as i64;

                        match DateTime::from_timestamp(i, 0) {
                            None => match throw_error {
                                true => Err(ProductOSError::GenericError(String::from(
                                    "Invalid timestamp number",
                                ))),
                                false => Ok(Data::Date(DateTime::default())),
                            },
                            Some(dt) => Ok(Data::Date(dt)),
                        }
                    }
                },
                serde_yaml::Value::String(s) => match NaiveDateTime::from_str(s.as_str()) {
                    Ok(ndt) => Ok(Data::Date(DateTime::<Utc>::from_naive_utc_and_offset(
                        ndt, Utc,
                    ))),
                    Err(_) => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "Invalid date string",
                        ))),
                        false => Ok(Data::Date(DateTime::default())),
                    },
                },
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Date(DateTime::default())),
                },
            },
            DataFormat::XML => {
                // xml::reader::EventReader<&'a[u8]>
                match yaml {
                    serde_yaml::Value::String(s) => {
                        let parser = xml::EventReader::from_str(s.as_str());

                        for first in parser {
                            return match first {
                                Ok(_) => Ok(Data::XML(s)),
                                Err(e) => match throw_error {
                                    true => Err(ProductOSError::GenericError(String::from(
                                        e.to_string(),
                                    ))),
                                    false => Ok(Data::XML(String::from("<empty></empty>"))),
                                },
                            };
                        }

                        match throw_error {
                            true => Err(ProductOSError::GenericError(String::from(
                                "Empty XML value found",
                            ))),
                            false => Ok(Data::XML(String::from("<empty></empty>"))),
                        }
                    }
                    _ => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                        false => Ok(Data::XML(String::from("<empty></empty>"))),
                    },
                }
            }
            DataFormat::JSON => match ProductOSUtilities::yaml_value_to_json_value(&yaml) {
                Ok(json) => Ok(Data::JSON(json)),
                Err(e) => Err(e),
            },
            DataFormat::List => match yaml {
                serde_yaml::Value::Sequence(a) => {
                    match ProductOSUtilities::yaml_value_to_json_value(
                        &serde_yaml::Value::Sequence(a),
                    ) {
                        Ok(v) => match v {
                            serde_json::Value::Array(a) => Ok(Data::List(a)),
                            _ => Err(ProductOSError::GenericError(String::from(
                                "Invalid type returned",
                            ))),
                        },
                        Err(e) => Err(e),
                    }
                }
                serde_yaml::Value::String(s) => {
                    let mut v = vec![];
                    for a in s.chars() {
                        v.push(serde_json::Value::String(a.to_string()))
                    }
                    Ok(Data::List(v))
                }
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::List(vec![])),
                },
            },
            DataFormat::Base64 => match yaml {
                serde_yaml::Value::Number(n) => match n.as_f64() {
                    None => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "Not a valid number",
                        ))),
                        false => Ok(Data::Base64(String::new())),
                    },
                    Some(f) => Ok(Data::Base64(
                        base64GP::STANDARD_NO_PAD.encode(f.to_string()),
                    )),
                },
                serde_yaml::Value::String(s) => {
                    Ok(Data::Base64(base64GP::STANDARD_NO_PAD.encode(s)))
                }
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Base64(String::new())),
                },
            },
            DataFormat::Binary => match yaml {
                serde_yaml::Value::String(s) => {
                    let mut v: Vec<u8> = vec![];

                    for a in s.chars() {
                        v.push(a.to_string().as_bytes().first().unwrap().to_owned())
                    }
                    Ok(Data::Binary(v))
                }
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Binary(vec![])),
                },
            },
            DataFormat::Selection => match yaml {
                serde_yaml::Value::String(s) => match options.get(s.as_str()) {
                    None => match throw_error {
                        true => Err(ProductOSError::GenericError(String::from(
                            "No option match found",
                        ))),
                        false => Ok(Data::Enum(serde_json::Value::Null)),
                    },
                    Some(v) => Ok(Data::Enum(v.to_owned())),
                },
                _ => match throw_error {
                    true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                    false => Ok(Data::Enum(serde_json::Value::Null)),
                },
            },
            _ => match throw_error {
                true => Err(ProductOSError::GenericError(String::from("Invalid value"))),
                false => match ProductOSUtilities::yaml_value_to_json_value(&yaml) {
                    Ok(json) => Ok(Data::JSON(json)),
                    Err(e) => Err(e),
                },
            },
        }
    }

    pub fn transform_from_mapping(&self, mapping: &Mapping) -> Result<Data, ProductOSError> {
        let mapping_format = match &mapping.transform_before_format {
            None => DataFormat::JSON,
            Some(f) => f.to_owned(),
        };

        let mapping_method = match &mapping.transform_before_method {
            None => DataTransformMethod::Value,
            Some(m) => m.to_owned(),
        };

        self.transform(mapping_format, mapping_method)
    }

    pub fn transform_and_remap_from_mapping(
        &self,
        mapping: &Mapping,
        value_map: Option<BTreeMap<String, String>>,
    ) -> Result<Data, ProductOSError> {
        self.transform_and_remap_from_mapping_with_log_trace(
            mapping,
            value_map,
            &product_os_log_trace::LogTrace::noop(),
        )
    }

    /// Transform and remap using the caller's diagnostic hook.
    pub fn transform_and_remap_from_mapping_with_log_trace(
        &self,
        mapping: &Mapping,
        value_map: Option<BTreeMap<String, String>>,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<Data, ProductOSError> {
        let mapping_format = match &mapping.transform_before_format {
            None => DataFormat::JSON,
            Some(f) => f.to_owned(),
        };

        let mapping_method = match &mapping.transform_before_method {
            None => DataTransformMethod::Value,
            Some(m) => m.to_owned(),
        };

        match self.transform(mapping_format, mapping_method) {
            Ok(result) => result.remap_with_log_trace(mapping, value_map, trace),
            Err(e) => {
                crate::events::emit_remap_failed(trace, "input_conversion_failed");
                Err(e)
            }
        }
    }

    pub fn augment(&self, augmenter: &Data) -> Result<Data, ProductOSError> {
        match self {
            Data::Text(s) => match augmenter {
                Data::Text(a) => Ok(Data::Text(s.to_owned() + a.as_str())),
                Data::Number(a) => Ok(Data::Text(s.to_owned() + a.to_string().as_str())),
                Data::Integer(a) => Ok(Data::Text(s.to_owned() + a.to_string().as_str())),
                Data::UnsignedInteger(a) => Ok(Data::Text(s.to_owned() + a.to_string().as_str())),
                Data::Boolean(a) => Ok(Data::Text(s.to_owned() + a.to_string().as_str())),
                Data::Date(a) => Ok(Data::Text(s.to_owned() + a.to_string().as_str())),
                Data::Time(a) => Ok(Data::Text(s.to_owned() + a.to_string().as_str())),
                _ => Err(ProductOSError::GenericError(String::from(format!(
                    "Unable to augment {:?} with {:?}",
                    self, augmenter
                )))),
            },
            Data::Number(s) => match augmenter {
                Data::Number(a) => Ok(Data::Number(s.to_owned() + a)),
                _ => Err(ProductOSError::GenericError(String::from(format!(
                    "Unable to augment {:?} with {:?}",
                    self, augmenter
                )))),
            },
            Data::Integer(s) => match augmenter {
                Data::Integer(a) => Ok(Data::Integer(s.to_owned() + a)),
                _ => Err(ProductOSError::GenericError(String::from(format!(
                    "Unable to augment {:?} with {:?}",
                    self, augmenter
                )))),
            },
            Data::UnsignedInteger(s) => match augmenter {
                Data::UnsignedInteger(a) => Ok(Data::UnsignedInteger(s.to_owned() + a)),
                _ => Err(ProductOSError::GenericError(String::from(format!(
                    "Unable to augment {:?} with {:?}",
                    self, augmenter
                )))),
            },
            Data::Boolean(s) => match augmenter {
                Data::Boolean(a) => Ok(Data::Boolean(s | a)),
                _ => Err(ProductOSError::GenericError(String::from(format!(
                    "Unable to augment {:?} with {:?}",
                    self, augmenter
                )))),
            },
            Data::Date(s) => match augmenter {
                Data::Number(a) => {
                    let t = match i32::from_str(a.to_string().as_str()) {
                        Ok(d) => d,
                        Err(_) => {
                            return Err(ProductOSError::GenericError(String::from(format!(
                                "Unable to augment {:?} with {:?}",
                                self, augmenter
                            ))))
                        }
                    };
                    match FixedOffset::east_opt(t) {
                        None => Err(ProductOSError::GenericError(String::from(format!(
                            "Unable to augment {:?} with {:?}",
                            self, augmenter
                        )))),
                        Some(o) => Ok(Data::Date(s.add(o))),
                    }
                }
                Data::Integer(a) => {
                    let t = match i32::from_str(a.to_string().as_str()) {
                        Ok(d) => d,
                        Err(_) => {
                            return Err(ProductOSError::GenericError(String::from(format!(
                                "Unable to augment {:?} with {:?}",
                                self, augmenter
                            ))))
                        }
                    };
                    match FixedOffset::east_opt(t) {
                        None => Err(ProductOSError::GenericError(String::from(format!(
                            "Unable to augment {:?} with {:?}",
                            self, augmenter
                        )))),
                        Some(o) => Ok(Data::Date(s.add(o))),
                    }
                }
                Data::UnsignedInteger(a) => {
                    let t = match i32::from_str(a.to_string().as_str()) {
                        Ok(d) => d,
                        Err(_) => {
                            return Err(ProductOSError::GenericError(String::from(format!(
                                "Unable to augment {:?} with {:?}",
                                self, augmenter
                            ))))
                        }
                    };
                    match FixedOffset::east_opt(t) {
                        None => Err(ProductOSError::GenericError(String::from(format!(
                            "Unable to augment {:?} with {:?}",
                            self, augmenter
                        )))),
                        Some(o) => Ok(Data::Date(s.add(o))),
                    }
                }
                _ => Err(ProductOSError::GenericError(String::from(format!(
                    "Unable to augment {:?} with {:?}",
                    self, augmenter
                )))),
            },
            Data::Time(s) => match augmenter {
                Data::Number(a) => {
                    let t = match i32::from_str(a.to_string().as_str()) {
                        Ok(d) => d,
                        Err(_) => {
                            return Err(ProductOSError::GenericError(String::from(format!(
                                "Unable to augment {:?} with {:?}",
                                self, augmenter
                            ))))
                        }
                    };
                    match FixedOffset::east_opt(t) {
                        None => Err(ProductOSError::GenericError(String::from(format!(
                            "Unable to augment {:?} with {:?}",
                            self, augmenter
                        )))),
                        Some(o) => Ok(Data::Date(s.add(o))),
                    }
                }
                Data::Integer(a) => {
                    let t = match i32::from_str(a.to_string().as_str()) {
                        Ok(d) => d,
                        Err(_) => {
                            return Err(ProductOSError::GenericError(String::from(format!(
                                "Unable to augment {:?} with {:?}",
                                self, augmenter
                            ))))
                        }
                    };
                    match FixedOffset::east_opt(t) {
                        None => Err(ProductOSError::GenericError(String::from(format!(
                            "Unable to augment {:?} with {:?}",
                            self, augmenter
                        )))),
                        Some(o) => Ok(Data::Date(s.add(o))),
                    }
                }
                Data::UnsignedInteger(a) => {
                    let t = match i32::from_str(a.to_string().as_str()) {
                        Ok(d) => d,
                        Err(_) => {
                            return Err(ProductOSError::GenericError(String::from(format!(
                                "Unable to augment {:?} with {:?}",
                                self, augmenter
                            ))))
                        }
                    };
                    match FixedOffset::east_opt(t) {
                        None => Err(ProductOSError::GenericError(String::from(format!(
                            "Unable to augment {:?} with {:?}",
                            self, augmenter
                        )))),
                        Some(o) => Ok(Data::Date(s.add(o))),
                    }
                }
                _ => Err(ProductOSError::GenericError(String::from(format!(
                    "Unable to augment {:?} with {:?}",
                    self, augmenter
                )))),
            },
            Data::Binary(s) => match augmenter {
                Data::Text(a) => Ok(Data::Binary([s.as_slice(), a.as_bytes()].concat())),
                Data::Binary(a) => Ok(Data::Binary([s.as_slice(), a.as_slice()].concat())),
                Data::Base64(a) => match base64GP::STANDARD_NO_PAD.decode(a) {
                    Ok(res) => Ok(Data::Binary([s.as_slice(), res.as_slice()].concat())),
                    Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                },
                _ => Err(ProductOSError::GenericError(String::from(format!(
                    "Unable to augment {:?} with {:?}",
                    self, augmenter
                )))),
            },
            Data::Base64(s) => match augmenter {
                Data::Text(a) => {
                    let res = base64GP::STANDARD_NO_PAD.encode(a);
                    Ok(Data::Base64(s.to_owned() + res.as_str()))
                }
                Data::Binary(a) => {
                    let res = base64GP::STANDARD_NO_PAD.encode(a);
                    Ok(Data::Base64(s.to_owned() + res.as_str()))
                }
                Data::Base64(a) => Ok(Data::Base64(s.to_owned() + a.as_str())),
                _ => Err(ProductOSError::GenericError(String::from(format!(
                    "Unable to augment {:?} with {:?}",
                    self, augmenter
                )))),
            },
            Data::JSON(s) => match &augmenter {
                Data::JSON(a) => match s {
                    serde_json::Value::String(s) => match a {
                        serde_json::Value::String(a) => Ok(Data::JSON(serde_json::Value::String(
                            s.to_owned() + a.as_str(),
                        ))),
                        _ => Err(ProductOSError::GenericError(String::from(format!(
                            "Unable to augment {:?} with {:?}",
                            self, augmenter
                        )))),
                    },
                    serde_json::Value::Array(s) => match a {
                        serde_json::Value::Array(a) => Ok(Data::JSON(serde_json::Value::Array(
                            [s.as_slice(), a.as_slice()].concat(),
                        ))),
                        _ => Err(ProductOSError::GenericError(String::from(format!(
                            "Unable to augment {:?} with {:?}",
                            self, augmenter
                        )))),
                    },
                    serde_json::Value::Object(s) => match a {
                        serde_json::Value::Object(a) => {
                            let mut out = s.to_owned();
                            for (i, v) in a {
                                out.insert(i.to_owned(), v.to_owned());
                            }
                            Ok(Data::JSON(serde_json::Value::Object(out)))
                        }
                        _ => Err(ProductOSError::GenericError(String::from(format!(
                            "Unable to augment {:?} with {:?}",
                            self, augmenter
                        )))),
                    },
                    _ => Err(ProductOSError::GenericError(String::from(format!(
                        "Unable to augment {:?} with {:?}",
                        self, augmenter
                    )))),
                },
                _ => Err(ProductOSError::GenericError(String::from(format!(
                    "Unable to augment {:?} with {:?}",
                    self, augmenter
                )))),
            },
            Data::YAML(s) => match &augmenter {
                Data::JSON(a) => match s {
                    serde_yaml::Value::String(s) => match a {
                        serde_json::Value::String(a) => Ok(Data::YAML(serde_yaml::Value::String(
                            s.to_owned() + a.as_str(),
                        ))),
                        _ => Err(ProductOSError::GenericError(String::from(format!(
                            "Unable to augment {:?} with {:?}",
                            self, augmenter
                        )))),
                    },
                    serde_yaml::Value::Sequence(s) => match a {
                        serde_json::Value::Array(_) => {
                            let val_vec = match ProductOSUtilities::json_value_to_yaml_value(a) {
                                Ok(v) => match v {
                                    serde_yaml::Value::Sequence(a) => a,
                                    _ => {
                                        return Err(ProductOSError::GenericError(String::from(
                                            format!(
                                                "Unable to augment {:?} with {:?} - invalid format",
                                                self, augmenter
                                            ),
                                        )))
                                    }
                                },
                                Err(e) => return Err(e),
                            };

                            Ok(Data::YAML(serde_yaml::Value::Sequence(
                                serde_yaml::value::Sequence::from(
                                    [s.as_slice(), val_vec.as_slice()].concat(),
                                ),
                            )))
                        }
                        _ => Err(ProductOSError::GenericError(String::from(format!(
                            "Unable to augment {:?} with {:?}",
                            self, augmenter
                        )))),
                    },
                    serde_yaml::Value::Mapping(s) => match a {
                        serde_json::Value::Object(a) => {
                            let mut out = s.to_owned();

                            for (i, v) in a {
                                let value = match ProductOSUtilities::json_value_to_yaml_value(v) {
                                    Ok(v) => v,
                                    Err(e) => return Err(e),
                                };
                                out.insert(serde_yaml::Value::String(i.to_owned()), value);
                            }
                            Ok(Data::YAML(serde_yaml::Value::Mapping(out)))
                        }
                        _ => Err(ProductOSError::GenericError(String::from(format!(
                            "Unable to augment {:?} with {:?}",
                            self, augmenter
                        )))),
                    },
                    _ => Err(ProductOSError::GenericError(String::from(format!(
                        "Unable to augment {:?} with {:?}",
                        self, augmenter
                    )))),
                },
                _ => Err(ProductOSError::GenericError(String::from(format!(
                    "Unable to augment {:?} with {:?}",
                    self, augmenter
                )))),
            },
            Data::List(s) => match augmenter {
                Data::List(a) => Ok(Data::List([s.as_slice(), a.as_slice()].concat())),
                _ => Err(ProductOSError::GenericError(String::from(format!(
                    "Unable to augment {:?} with {:?}",
                    self, augmenter
                )))),
            },
            Data::Map(s) => match augmenter {
                Data::Map(a) => {
                    let mut out = s.to_owned();
                    for (i, v) in a {
                        out.insert(i.to_owned(), v.to_owned());
                    }
                    Ok(Data::Map(out))
                }
                _ => Err(ProductOSError::GenericError(String::from(format!(
                    "Unable to augment {:?} with {:?}",
                    self, augmenter
                )))),
            },
            _ => Err(ProductOSError::GenericError(String::from(format!(
                "Unable to augment {:?} with {:?}",
                self, augmenter
            )))),
        }
    }

    pub fn remap(
        &self,
        mapping: &Mapping,
        value_map: Option<BTreeMap<String, String>>,
    ) -> Result<Data, ProductOSError> {
        self.remap_with_log_trace(mapping, value_map, &product_os_log_trace::LogTrace::noop())
    }

    fn has_remap_property(&self, path: &str) -> bool {
        match self {
            Data::JSON(value) => {
                let mut current = value;
                for part in path.split('.') {
                    let next = match current {
                        serde_json::Value::Object(map) => map.get(part),
                        serde_json::Value::Array(items) => {
                            part.parse::<usize>().ok().and_then(|i| items.get(i))
                        }
                        _ => None,
                    };
                    match next {
                        Some(value) => current = value,
                        None => return false,
                    }
                }
                true
            }
            Data::YAML(value) => {
                let mut current = value;
                for part in path.split('.') {
                    let next = match current {
                        serde_yaml::Value::Mapping(map) => {
                            map.get(serde_yaml::Value::String(part.to_owned()))
                        }
                        serde_yaml::Value::Sequence(items) => {
                            part.parse::<usize>().ok().and_then(|i| items.get(i))
                        }
                        _ => None,
                    };
                    match next {
                        Some(value) => current = value,
                        None => return false,
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// Remap values with bounded, payload-free reports for skipped directives.
    pub fn remap_with_log_trace(
        &self,
        mapping: &Mapping,
        value_map: Option<BTreeMap<String, String>>,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<Data, ProductOSError> {
        let format = match self {
            Data::JSON(serde_json::Value::Object(_)) => DataFormat::JSON,
            Data::YAML(serde_yaml::Value::Mapping(_)) => DataFormat::YAML,
            Data::JSON(_) => {
                crate::events::emit_remap_degraded(trace, "json", "source_not_object", 1);
                return Ok(self.to_owned());
            }
            Data::YAML(_) => {
                crate::events::emit_remap_degraded(trace, "yaml", "source_not_object", 1);
                return Ok(self.to_owned());
            }
            _ => {
                crate::events::emit_remap_degraded(trace, "other", "source_not_object", 1);
                return Ok(self.to_owned());
            }
        };
        let format_code = if matches!(format, DataFormat::JSON) {
            "json"
        } else {
            "yaml"
        };
        let pairs = match mapping.pairs() {
            Ok(pairs) => pairs,
            Err(_) => {
                crate::events::emit_remap_degraded(trace, format_code, "mapping_invalid", 1);
                return Ok(self.to_owned());
            }
        };
        let mut skipped = BTreeMap::<&'static str, u64>::new();
        let mut json = serde_json::Map::new();
        let mut yaml = serde_yaml::value::Mapping::new();
        for (key, directive) in pairs {
            let resolved = if !directive.as_bytes().first().map_or(false, |b| b.is_ascii()) {
                Err("invalid_directive")
            } else if let Some(property) = directive.strip_prefix('@') {
                // The legacy lookup substitutes null for missing JSON and YAML
                // properties. Preserve that output and record the substitution.
                if !self.has_remap_property(property) {
                    let count = skipped.entry("source_missing").or_default();
                    *count = count.saturating_add(1);
                }
                let value = self
                    .to_mapping()
                    .get_property(property.to_string(), Data::Invalid);
                if matches!(value, Data::Invalid) {
                    Err("source_missing")
                } else {
                    value
                        .transform(format.clone(), DataTransformMethod::Value)
                        .map_err(|_| "conversion_failed")
                }
            } else {
                match &value_map {
                    None => Err("value_map_missing"),
                    Some(values) => values
                        .get(&directive)
                        .cloned()
                        .map(Data::Text)
                        .ok_or("value_missing"),
                }
            };
            let value = match resolved {
                Ok(value) => value,
                Err(reason) => {
                    let count = skipped.entry(reason).or_default();
                    *count = count.saturating_add(1);
                    continue;
                }
            };
            match (&format, value) {
                (DataFormat::JSON, Data::JSON(value)) => {
                    json.insert(key, value);
                }
                (DataFormat::JSON, Data::Text(value)) => {
                    json.insert(key, serde_json::Value::String(value));
                }
                (DataFormat::YAML, Data::YAML(value)) => {
                    yaml.insert(serde_yaml::Value::String(key), value);
                }
                (DataFormat::YAML, Data::Text(value)) => {
                    yaml.insert(
                        serde_yaml::Value::String(key),
                        serde_yaml::Value::String(value),
                    );
                }
                _ => {
                    let count = skipped.entry("conversion_failed").or_default();
                    *count = count.saturating_add(1);
                }
            }
        }
        for (reason, count) in skipped {
            crate::events::emit_remap_degraded(trace, format_code, reason, count);
        }
        Ok(match format {
            DataFormat::JSON => Data::JSON(serde_json::Value::Object(json)),
            _ => Data::YAML(serde_yaml::Value::Mapping(yaml)),
        })
    }

    #[allow(clippy::float_cmp)]
    pub fn transform(
        &self,
        kind: DataFormat,
        method: DataTransformMethod,
    ) -> Result<Data, ProductOSError> {
        let result = match self {
            Data::Text(input) => match kind {
                DataFormat::Text => {
                    let output = input.to_owned();

                    Data::Text(output)
                }
                DataFormat::Number => {
                    let output = match f64::from_str(input.as_str()) {
                        Ok(o) => o,
                        Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                    };

                    Data::Number(output)
                }
                DataFormat::Boolean => {
                    let output = match input.to_lowercase().as_str() {
                        "false" | "0" | "0.0" => false,
                        _ => true,
                    };

                    Data::Boolean(output)
                }
                DataFormat::Date => {
                    let output = match NaiveDateTime::from_str(input.as_str()) {
                        Ok(o) => DateTime::<Utc>::from_naive_utc_and_offset(o, Utc),
                        Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                    };

                    Data::Date(output)
                }
                DataFormat::XML => {
                    let output = input.to_owned();

                    Data::XML(output)
                }
                DataFormat::JSON => {
                    let output = match serde_json::Value::from_str(input.as_str()) {
                        Ok(o) => o,
                        Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                    };

                    Data::JSON(output)
                }
                DataFormat::YAML => {
                    let output = match ProductOSUtilities::string_to_yaml(input.as_str()) {
                        Ok(o) => o,
                        Err(e) => return Err(e),
                    };

                    Data::YAML(output)
                }
                DataFormat::List => {
                    let separator = match method {
                        DataTransformMethod::List(s) => s,
                        _ => String::from(","),
                    };

                    let inter_output = input.split(&separator);
                    let mut output = vec![];
                    for el in inter_output {
                        output.push(serde_json::Value::String(el.to_string()));
                    }

                    Data::List(output)
                }
                DataFormat::Base64 => {
                    let direction = match method {
                        DataTransformMethod::Code(d) => d,
                        _ => DataTransformDirection::From,
                    };

                    let output = match direction {
                        DataTransformDirection::To => base64GP::STANDARD_NO_PAD.encode(input),
                        DataTransformDirection::From => {
                            match base64GP::STANDARD_NO_PAD.decode(input) {
                                Ok(res) => match String::from_utf8(res) {
                                    Ok(o) => o,
                                    Err(e) => {
                                        return Err(ProductOSError::GenericError(e.to_string()))
                                    }
                                },
                                Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                            }
                        }
                    };

                    Data::Base64(output)
                }
                DataFormat::Binary => {
                    let output = input.to_owned().into_bytes();

                    Data::Binary(output)
                }
                _ => Data::Invalid,
            },
            Data::Number(input) => match kind {
                DataFormat::Text => {
                    let output = input.to_string();

                    Data::Text(output)
                }
                DataFormat::Number => {
                    let output = input.to_owned();

                    Data::Number(output)
                }
                DataFormat::Boolean => {
                    let output = if input == &0.0 { false } else { true };

                    Data::Boolean(output)
                }
                DataFormat::Date => {
                    let inter_output = match i64::from_str(input.to_string().as_str()) {
                        Ok(o) => o,
                        Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                    };

                    let output = match DateTime::from_timestamp(inter_output, 0) {
                        Some(dt) => dt,
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Invalid datetime",
                            )))
                        }
                    };

                    Data::Date(output)
                }
                DataFormat::JSON => {
                    let inter_output = match serde_json::Number::from_f64(input.to_owned()) {
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Invalid number",
                            )))
                        }
                        Some(o) => o,
                    };

                    let output = serde_json::Value::Number(inter_output);

                    Data::JSON(output)
                }
                DataFormat::YAML => {
                    let inter_output = serde_yaml::Number::from(input.to_owned());

                    let output = serde_yaml::Value::Number(inter_output);

                    Data::YAML(output)
                }
                DataFormat::List => {
                    let inter_output = match serde_json::Number::from_f64(input.to_owned()) {
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Invalid number",
                            )))
                        }
                        Some(o) => o,
                    };

                    Data::List(vec![serde_json::Value::Number(serde_json::Number::from(
                        inter_output,
                    ))])
                }
                DataFormat::Base64 => {
                    let direction = match method {
                        DataTransformMethod::Code(d) => d,
                        _ => DataTransformDirection::From,
                    };

                    let output = match direction {
                        DataTransformDirection::To => {
                            base64GP::STANDARD_NO_PAD.encode(input.to_string())
                        }
                        DataTransformDirection::From => {
                            match base64GP::STANDARD_NO_PAD.decode(input.to_string()) {
                                Ok(res) => match String::from_utf8(res) {
                                    Ok(o) => o,
                                    Err(e) => {
                                        return Err(ProductOSError::GenericError(e.to_string()))
                                    }
                                },
                                Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                            }
                        }
                    };

                    Data::Base64(output)
                }
                DataFormat::Binary => {
                    let output = input.to_be_bytes().to_vec();

                    Data::Binary(output)
                }
                _ => Data::Invalid,
            },
            Data::Integer(input) => match kind {
                DataFormat::Text => {
                    let output = input.to_string();

                    Data::Text(output)
                }
                DataFormat::Number => {
                    let output = match f64::from_str(input.to_string().as_str()) {
                        Ok(o) => o,
                        Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                    };

                    Data::Number(output)
                }
                DataFormat::Boolean => {
                    let output = match input {
                        0 => false,
                        _ => true,
                    };

                    Data::Boolean(output)
                }
                DataFormat::Date => {
                    let output = match DateTime::from_timestamp(input.to_owned(), 0) {
                        Some(dt) => dt,
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Invalid datetime",
                            )))
                        }
                    };

                    Data::Date(output)
                }
                DataFormat::JSON => {
                    let output =
                        serde_json::Value::Number(serde_json::Number::from(input.to_owned()));

                    Data::JSON(output)
                }
                DataFormat::YAML => {
                    let output =
                        serde_yaml::Value::Number(serde_yaml::Number::from(input.to_owned()));

                    Data::YAML(output)
                }
                DataFormat::List => Data::List(vec![serde_json::Value::Number(
                    serde_json::Number::from(input.to_owned()),
                )]),
                DataFormat::Base64 => {
                    let direction = match method {
                        DataTransformMethod::Code(d) => d,
                        _ => DataTransformDirection::From,
                    };

                    let output = match direction {
                        DataTransformDirection::To => {
                            base64GP::STANDARD_NO_PAD.encode(input.to_string())
                        }
                        DataTransformDirection::From => {
                            match base64GP::STANDARD_NO_PAD.decode(input.to_string()) {
                                Ok(res) => match String::from_utf8(res) {
                                    Ok(o) => o,
                                    Err(e) => {
                                        return Err(ProductOSError::GenericError(e.to_string()))
                                    }
                                },
                                Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                            }
                        }
                    };

                    Data::Base64(output)
                }
                DataFormat::Binary => {
                    let output = input.to_be_bytes().to_vec();

                    Data::Binary(output)
                }
                _ => Data::Invalid,
            },
            Data::UnsignedInteger(input) => match kind {
                DataFormat::Text => {
                    let output = input.to_string();

                    Data::Text(output)
                }
                DataFormat::Number => {
                    let output = match f64::from_str(input.to_string().as_str()) {
                        Ok(o) => o,
                        Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                    };

                    Data::Number(output)
                }
                DataFormat::Boolean => {
                    let output = match input {
                        0 => false,
                        _ => true,
                    };

                    Data::Boolean(output)
                }
                DataFormat::Date => {
                    let inter_output = match i64::from_str(input.to_string().as_str()) {
                        Ok(o) => o,
                        Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                    };

                    let output = match DateTime::from_timestamp(inter_output, 0) {
                        Some(dt) => dt,
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Invalid datetime",
                            )))
                        }
                    };

                    Data::Date(output)
                }
                DataFormat::JSON => {
                    let output =
                        serde_json::Value::Number(serde_json::Number::from(input.to_owned()));

                    Data::JSON(output)
                }
                DataFormat::YAML => {
                    let output =
                        serde_yaml::Value::Number(serde_yaml::Number::from(input.to_owned()));

                    Data::YAML(output)
                }
                DataFormat::List => Data::List(vec![serde_json::Value::Number(
                    serde_json::Number::from(input.to_owned()),
                )]),
                DataFormat::Base64 => {
                    let direction = match method {
                        DataTransformMethod::Code(d) => d,
                        _ => DataTransformDirection::From,
                    };

                    let output = match direction {
                        DataTransformDirection::To => {
                            base64GP::STANDARD_NO_PAD.encode(input.to_string())
                        }
                        DataTransformDirection::From => {
                            match base64GP::STANDARD_NO_PAD.decode(input.to_string()) {
                                Ok(res) => match String::from_utf8(res) {
                                    Ok(o) => o,
                                    Err(e) => {
                                        return Err(ProductOSError::GenericError(e.to_string()))
                                    }
                                },
                                Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                            }
                        }
                    };

                    Data::Base64(output)
                }
                DataFormat::Binary => {
                    let output = input.to_be_bytes().to_vec();

                    Data::Binary(output)
                }
                _ => Data::Invalid,
            },
            Data::Boolean(input) => {
                match kind {
                    DataFormat::Text => {
                        let output = input.to_string();

                        Data::Text(output)
                    }
                    DataFormat::Number => {
                        let output = match input {
                            true => 1.0,
                            false => 0.0,
                        };

                        Data::Number(output)
                    }
                    DataFormat::Boolean => {
                        let output = input.to_owned();

                        Data::Boolean(output)
                    }
                    DataFormat::JSON => {
                        let output = serde_json::Value::Bool(input.to_owned());

                        Data::JSON(output)
                    }
                    DataFormat::YAML => {
                        let output = serde_yaml::Value::Bool(input.to_owned());

                        Data::YAML(output)
                        // Data::YAML(Yaml::Boolean(input.to_owned()))
                    }
                    DataFormat::List => Data::List(vec![serde_json::Value::Bool(input.to_owned())]),
                    DataFormat::Base64 => {
                        let direction = match method {
                            DataTransformMethod::Code(d) => d,
                            _ => DataTransformDirection::From,
                        };

                        let output = match direction {
                            DataTransformDirection::To => {
                                base64GP::STANDARD_NO_PAD.encode(input.to_string())
                            }
                            DataTransformDirection::From => {
                                match base64GP::STANDARD_NO_PAD.decode(input.to_string()) {
                                    Ok(res) => match String::from_utf8(res) {
                                        Ok(o) => o,
                                        Err(e) => {
                                            return Err(ProductOSError::GenericError(e.to_string()))
                                        }
                                    },
                                    Err(e) => {
                                        return Err(ProductOSError::GenericError(e.to_string()))
                                    }
                                }
                            }
                        };

                        Data::Base64(output)
                    }
                    DataFormat::Binary => {
                        let output = match input {
                            true => vec![1],
                            false => vec![0],
                        };

                        Data::Binary(output)
                    }
                    _ => Data::Invalid,
                }
            }
            Data::Date(input) => {
                match kind {
                    DataFormat::Text => {
                        let output = input.to_string();

                        Data::Text(output)
                    }
                    DataFormat::Number => {
                        let output = match f64::from_str(input.timestamp().to_string().as_str()) {
                            Ok(o) => o,
                            Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                        };

                        Data::Number(output)
                    }
                    DataFormat::Boolean => {
                        let output = match input.timestamp() {
                            0 => false,
                            _ => true,
                        };

                        Data::Boolean(output)
                    }
                    DataFormat::Date => {
                        let output = input.to_owned();

                        Data::Date(output)
                    }
                    DataFormat::JSON => {
                        let output = serde_json::Value::String(input.to_string());

                        Data::JSON(output)
                    }
                    DataFormat::YAML => {
                        let output = serde_yaml::Value::String(input.to_string());

                        Data::YAML(output)
                        // Data::YAML(Yaml::Integer(input.timestamp()))
                    }
                    DataFormat::List => Data::List(vec![serde_json::Value::Number(
                        serde_json::Number::from(input.timestamp()),
                    )]),
                    DataFormat::Base64 => {
                        let direction = match method {
                            DataTransformMethod::Code(d) => d,
                            _ => DataTransformDirection::From,
                        };

                        let output = match direction {
                            DataTransformDirection::To => {
                                base64GP::STANDARD_NO_PAD.encode(input.to_string())
                            }
                            DataTransformDirection::From => {
                                match base64GP::STANDARD_NO_PAD.decode(input.to_string()) {
                                    Ok(res) => match String::from_utf8(res) {
                                        Ok(o) => o,
                                        Err(e) => {
                                            return Err(ProductOSError::GenericError(e.to_string()))
                                        }
                                    },
                                    Err(e) => {
                                        return Err(ProductOSError::GenericError(e.to_string()))
                                    }
                                }
                            }
                        };

                        Data::Base64(output)
                    }
                    DataFormat::Binary => {
                        let output = input.timestamp().to_be_bytes().to_vec();

                        Data::Binary(output)
                    }
                    _ => Data::Invalid,
                }
            }
            Data::Time(input) => {
                match kind {
                    DataFormat::Text => {
                        let output = input.to_string();

                        Data::Text(output)
                    }
                    DataFormat::Number => {
                        let output = match f64::from_str(input.timestamp().to_string().as_str()) {
                            Ok(o) => o,
                            Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                        };

                        Data::Number(output)
                    }
                    DataFormat::Boolean => {
                        let output = match input.timestamp() {
                            0 => false,
                            _ => true,
                        };

                        Data::Boolean(output)
                    }
                    DataFormat::Date => {
                        let output = input.to_owned();

                        Data::Date(output)
                    }
                    DataFormat::JSON => {
                        let output = serde_json::Value::String(input.to_string());

                        Data::JSON(output)
                    }
                    DataFormat::YAML => {
                        let output = serde_yaml::Value::String(input.to_string());

                        Data::YAML(output)
                        // Data::YAML(Yaml::Integer(input.timestamp()))
                    }
                    DataFormat::List => Data::List(vec![serde_json::Value::Number(
                        serde_json::Number::from(input.timestamp()),
                    )]),
                    DataFormat::Base64 => {
                        let direction = match method {
                            DataTransformMethod::Code(d) => d,
                            _ => DataTransformDirection::From,
                        };

                        let output = match direction {
                            DataTransformDirection::To => {
                                base64GP::STANDARD_NO_PAD.encode(input.to_string())
                            }
                            DataTransformDirection::From => {
                                match base64GP::STANDARD_NO_PAD.decode(input.to_string()) {
                                    Ok(res) => match String::from_utf8(res) {
                                        Ok(o) => o,
                                        Err(e) => {
                                            return Err(ProductOSError::GenericError(e.to_string()))
                                        }
                                    },
                                    Err(e) => {
                                        return Err(ProductOSError::GenericError(e.to_string()))
                                    }
                                }
                            }
                        };

                        Data::Base64(output)
                    }
                    DataFormat::Binary => {
                        let output = input.timestamp().to_be_bytes().to_vec();

                        Data::Binary(output)
                    }
                    _ => Data::Invalid,
                }
            }
            Data::Binary(input) => match kind {
                DataFormat::Text => {
                    let output = match String::from_utf8(input.to_owned()) {
                        Ok(o) => o,
                        Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                    };

                    Data::Text(output)
                }
                DataFormat::Number => {
                    if input.len() < 8 {
                        return Err(ProductOSError::GenericError(String::from(
                            "Binary data too short for number conversion",
                        )));
                    }
                    let mut dst = [0u8; 8];
                    dst.clone_from_slice(&input.as_slice()[0..8]);
                    let output = f64::from_be_bytes(dst);

                    Data::Number(output)
                }
                DataFormat::Boolean => {
                    let output = match input.first() {
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Invalid length bytes",
                            )))
                        }
                        Some(o) => match o {
                            0 => false,
                            _ => true,
                        },
                    };

                    Data::Boolean(output)
                }
                DataFormat::Date => {
                    if input.len() < 8 {
                        return Err(ProductOSError::GenericError(String::from(
                            "Binary data too short for number conversion",
                        )));
                    }
                    let mut dst = [0u8; 8];
                    dst.clone_from_slice(&input.as_slice()[0..8]);
                    let inter_output = i64::from_be_bytes(dst);

                    let output = match DateTime::from_timestamp(inter_output, 0) {
                        Some(dt) => dt,
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Invalid datetime",
                            )))
                        }
                    };

                    Data::Date(output)
                }
                DataFormat::JSON => {
                    let mut inter_output = vec![];

                    for el in input {
                        inter_output.push(serde_json::Value::Number(serde_json::Number::from(
                            el.to_owned(),
                        )))
                    }

                    let output = serde_json::Value::Array(inter_output);

                    Data::JSON(output)
                }
                DataFormat::YAML => {
                    let mut inter_output = vec![];

                    for el in input {
                        inter_output.push(serde_yaml::Value::Number(serde_yaml::Number::from(
                            el.to_owned(),
                        )))
                    }

                    let output = serde_yaml::Value::Sequence(inter_output);

                    Data::YAML(output)
                }
                DataFormat::List => {
                    let mut output = vec![];

                    for el in input {
                        output.push(serde_json::Value::Number(serde_json::Number::from(
                            el.to_owned(),
                        )))
                    }

                    Data::List(output)
                }
                DataFormat::Base64 => {
                    let direction = match method {
                        DataTransformMethod::Code(d) => d,
                        _ => DataTransformDirection::From,
                    };

                    let output = match direction {
                        DataTransformDirection::To => base64GP::STANDARD_NO_PAD.encode(input),
                        DataTransformDirection::From => {
                            match base64GP::STANDARD_NO_PAD.decode(input) {
                                Ok(res) => match String::from_utf8(res) {
                                    Ok(o) => o,
                                    Err(e) => {
                                        return Err(ProductOSError::GenericError(e.to_string()))
                                    }
                                },
                                Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                            }
                        }
                    };

                    Data::Base64(output)
                }
                DataFormat::Binary => {
                    let output = input.to_owned();

                    Data::Binary(output)
                }
                _ => Data::Invalid,
            },
            Data::Base64(input) => match method {
                DataTransformMethod::Code(direction) => match direction {
                    DataTransformDirection::To => Data::Binary(
                        base64GP::STANDARD_NO_PAD
                            .encode(input.to_string())
                            .into_bytes(),
                    ),
                    DataTransformDirection::From => {
                        match base64GP::STANDARD_NO_PAD.decode(input.to_string()) {
                            Ok(output) => Data::Binary(output),
                            Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                        }
                    }
                },
                _ => match base64GP::STANDARD_NO_PAD.decode(input.to_string()) {
                    Ok(output) => Data::Binary(output),
                    Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                },
            },
            Data::JSON(input) => match kind {
                DataFormat::Text => {
                    let output = input.to_string();

                    Data::Text(output)
                }
                DataFormat::Number => {
                    let output = match input.as_f64() {
                        Some(o) => o,
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Not valid number",
                            )))
                        }
                    };

                    Data::Number(output)
                }
                DataFormat::Boolean => {
                    let output = match input.as_bool() {
                        Some(o) => o,
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Not valid boolean",
                            )))
                        }
                    };

                    Data::Boolean(output)
                }
                DataFormat::Date => {
                    let inter_output = match input.as_i64() {
                        Some(o) => o,
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Not valid timestamp",
                            )))
                        }
                    };

                    let output = match DateTime::from_timestamp(inter_output, 0) {
                        Some(dt) => dt,
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Invalid datetime",
                            )))
                        }
                    };

                    Data::Date(output)
                }
                DataFormat::JSON => {
                    let output = input.to_owned();

                    Data::JSON(output)
                }
                DataFormat::YAML => {
                    let output = match ProductOSUtilities::json_value_to_yaml_value(input) {
                        Ok(o) => o,
                        Err(e) => return Err(e),
                    };

                    Data::YAML(output)
                }
                DataFormat::List => match input {
                    serde_json::Value::Array(output) => Data::List(output.to_owned()),
                    _ => return Err(ProductOSError::GenericError(String::from("Invalid list"))),
                },
                DataFormat::Base64 => {
                    let direction = match method {
                        DataTransformMethod::Code(d) => d,
                        _ => DataTransformDirection::From,
                    };

                    let output = match direction {
                        DataTransformDirection::To => {
                            base64GP::STANDARD_NO_PAD.encode(input.to_string())
                        }
                        DataTransformDirection::From => {
                            match base64GP::STANDARD_NO_PAD.decode(input.to_string()) {
                                Ok(res) => match String::from_utf8(res) {
                                    Ok(o) => o,
                                    Err(e) => {
                                        return Err(ProductOSError::GenericError(e.to_string()))
                                    }
                                },
                                Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                            }
                        }
                    };

                    Data::Base64(output)
                }
                DataFormat::Binary => {
                    let output = input.to_string().into_bytes();

                    Data::Binary(output)
                }
                _ => Data::Invalid,
            },
            Data::YAML(input) => match kind {
                DataFormat::Text => {
                    let output = match ProductOSUtilities::yaml_to_string(input, false) {
                        Ok(o) => o,
                        Err(e) => return Err(e),
                    };

                    Data::Text(output)
                }
                DataFormat::Number => {
                    let output = match input.as_f64() {
                        Some(o) => o,
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Not valid number",
                            )))
                        }
                    };

                    Data::Number(output)
                }
                DataFormat::Boolean => {
                    let output = match input.as_bool() {
                        Some(o) => o,
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Not valid boolean",
                            )))
                        }
                    };

                    Data::Boolean(output)
                }
                DataFormat::Date => {
                    let inter_output = match input.as_i64() {
                        Some(o) => o,
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Not valid timestamp",
                            )))
                        }
                    };

                    let output = match DateTime::from_timestamp(inter_output, 0) {
                        Some(dt) => dt,
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Invalid datetime",
                            )))
                        }
                    };

                    Data::Date(output)
                }
                DataFormat::JSON => {
                    let output = match ProductOSUtilities::yaml_value_to_json_value(input) {
                        Ok(o) => o,
                        Err(e) => return Err(e),
                    };

                    Data::JSON(output)
                }
                DataFormat::YAML => Data::YAML(input.to_owned()),
                DataFormat::List => match input {
                    serde_yaml::Value::Sequence(_) => {
                        match ProductOSUtilities::yaml_value_to_json_value(input) {
                            Ok(output) => match output {
                                serde_json::Value::Array(a) => Data::List(a),
                                _ => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "Invalid list",
                                    )))
                                }
                            },
                            Err(e) => return Err(e),
                        }
                    }
                    _ => return Err(ProductOSError::GenericError(String::from("Invalid list"))),
                },
                DataFormat::Base64 => {
                    let input = match ProductOSUtilities::yaml_to_string(input, false) {
                        Ok(o) => o,
                        Err(e) => return Err(e),
                    };

                    let direction = match method {
                        DataTransformMethod::Code(d) => d,
                        _ => DataTransformDirection::From,
                    };

                    let output = match direction {
                        DataTransformDirection::To => base64GP::STANDARD_NO_PAD.encode(input),
                        DataTransformDirection::From => {
                            match base64GP::STANDARD_NO_PAD.decode(input.to_string()) {
                                Ok(res) => match String::from_utf8(res) {
                                    Ok(o) => o,
                                    Err(e) => {
                                        return Err(ProductOSError::GenericError(e.to_string()))
                                    }
                                },
                                Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                            }
                        }
                    };

                    Data::Base64(output)
                }
                DataFormat::Binary => {
                    let input = match ProductOSUtilities::yaml_to_string(input, false) {
                        Ok(o) => o,
                        Err(e) => return Err(e),
                    };

                    let output = input.into_bytes();

                    Data::Binary(output)
                }
                _ => Data::Invalid,
            },
            Data::List(input) => {
                return Data::JSON(serde_json::Value::Array(input.to_owned()))
                    .transform(kind, method)
            }
            Data::Enum(input) => return Data::JSON(input.to_owned()).transform(kind, method),
            Data::XML(input) => return Data::Text(input.to_owned()).transform(kind, method),
            _ => Data::Invalid,
        };

        Ok(result)
    }

    pub fn map_json_data(
        json: serde_json::Value,
        mapping: Mapping,
        mode: DataMappingMode,
        value_map: Option<BTreeMap<String, String>>,
    ) -> Result<Data, ProductOSError> {
        match mode {
            DataMappingMode::Sample => Ok(Data::JSON(serde_json::Value::Object(
                serde_json::Map::new(),
            ))),
            _ => match Data::JSON(json).remap(&mapping, value_map) {
                Ok(mapped) => Ok(mapped),
                Err(e) => Err(e),
            },
        }
    }

    pub fn map_data(
        &self,
        mapping: Mapping,
        mode: DataMappingMode,
    ) -> Result<Data, ProductOSError> {
        let before_transform_method = match &mapping.transform_before_method {
            None => DataTransformMethod::Value,
            Some(m) => m.to_owned(),
        };

        let before_transform_format = match &mapping.transform_before_format {
            None => DataFormat::JSON,
            Some(f) => f.to_owned(),
        };

        let mapping_type = match &mapping.kind {
            None => DataFormat::JSON,
            Some(dt) => dt.to_owned(),
        };

        let options = match &mapping.options {
            None => BTreeMap::new(),
            Some(o) => o.to_owned(),
        };

        match self.transform(before_transform_format, before_transform_method) {
            Ok(json_data) => match json_data {
                Data::JSON(json) => {
                    match Data::process_json(
                        json,
                        mapping_type.to_owned(),
                        options.to_owned(),
                        true,
                    ) {
                        Ok(result) => {
                            let output = match result {
                                Data::Text(_)
                                | Data::Number(_)
                                | Data::Integer(_)
                                | Data::UnsignedInteger(_)
                                | Data::Boolean(_)
                                | Data::Date(_)
                                | Data::Time(_)
                                | Data::Binary(_)
                                | Data::Base64(_)
                                | Data::List(_)
                                | Data::Enum(_) => result,
                                Data::JSON(value) => {
                                    match Data::process_json(
                                        value,
                                        mapping_type.to_owned(),
                                        options.to_owned(),
                                        true,
                                    ) {
                                        Ok(d) => d,
                                        Err(e) => return Err(e),
                                    }
                                }
                                Data::Map(map) => {
                                    let mut data_map = serde_json::Map::new();

                                    for (key, val) in map {
                                        match val.map {
                                            None => {}
                                            Some(v) => {
                                                if let Data::Text(new_key) =
                                                    &mapping.get_property(key, Data::Nothing)
                                                {
                                                    match v.transform(DataFormat::JSON, DataTransformMethod::Value) {
                                                            Ok(Data::JSON(v)) => data_map.insert(new_key.to_owned(), v),
                                                            _ => return Err(ProductOSError::GenericError(String::from("Problem with transform to json")))
                                                        };
                                                };
                                            }
                                        }
                                    }

                                    Data::JSON(serde_json::Value::Object(data_map))
                                }
                                Data::YAML(value) => {
                                    match Data::process_yaml(
                                        value,
                                        mapping_type.to_owned(),
                                        options.to_owned(),
                                        true,
                                    ) {
                                        Ok(d) => d,
                                        Err(e) => return Err(e),
                                    }
                                }
                                Data::XML(_) => Data::Nothing,
                                Data::Sample(_) | Data::Nothing => Data::Nothing,
                                Data::Invalid => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "Data is invalid",
                                    )))
                                }
                            };

                            let after_transform_method = match mapping.transform_after_method {
                                None => DataTransformMethod::Value,
                                Some(m) => m,
                            };

                            let after_transform_format = match mapping.transform_after_format {
                                None => DataFormat::JSON,
                                Some(f) => f,
                            };

                            match mode {
                                DataMappingMode::Input => {
                                    match output
                                        .transform(after_transform_format, after_transform_method)
                                    {
                                        Ok(data) => Ok(data),
                                        Err(e) => Err(e),
                                    }
                                }
                                DataMappingMode::Output => match output {
                                    Data::Nothing => match mapping.default {
                                        None => Ok(output),
                                        Some(default) => Ok(default),
                                    },
                                    _ => {
                                        match output.transform(
                                            after_transform_format,
                                            after_transform_method,
                                        ) {
                                            Ok(data) => Ok(data),
                                            Err(e) => Err(e),
                                        }
                                    }
                                },
                                DataMappingMode::Value => {
                                    match output
                                        .transform(after_transform_format, after_transform_method)
                                    {
                                        Ok(data) => Ok(data),
                                        Err(e) => Err(e),
                                    }
                                }
                                DataMappingMode::Sample => {
                                    let sample = match mapping.sample {
                                        None => Data::Nothing,
                                        Some(s) => s,
                                    };

                                    Ok(Data::Sample(DataDescribed {
                                        label: mapping.label,
                                        kind: mapping_type,
                                        sample: Box::new(sample),
                                    }))
                                }
                            }
                        }
                        Err(e) => match mapping.default {
                            None => Err(e),
                            Some(v) => Ok(v),
                        },
                    }
                }
                _ => Err(ProductOSError::GenericError(String::from("Invalid format"))),
            },
            Err(e) => Err(e),
        }
    }

    pub fn to_binary(&self) -> Vec<u8> {
        match &self {
            Data::Text(s) => s.to_owned().into_bytes(),
            Data::Number(f) => f.to_be_bytes().to_vec(),
            Data::Integer(i) => i.to_be_bytes().to_vec(),
            Data::UnsignedInteger(u) => u.to_be_bytes().to_vec(),
            Data::Boolean(b) => {
                if b.to_owned() == true {
                    vec![1]
                } else {
                    vec![0]
                }
            }
            Data::Date(d) => d.timestamp().to_be_bytes().to_vec(),
            Data::Time(t) => t.timestamp().to_be_bytes().to_vec(),
            Data::Binary(b) => b.to_owned(),
            Data::Base64(b) => b.to_owned().into_bytes(),
            Data::List(l) => {
                let mut vector: Vec<u8> = vec![];

                for e in l {
                    vector.append(&mut e.to_string().into_bytes())
                }

                vector
            }
            Data::Enum(e) => e.to_string().into_bytes(),
            Data::JSON(j) => j.to_string().into_bytes(),
            Data::Map(m) => {
                let mut map = serde_json::Map::new();

                for (k, v) in m {
                    let dv = match v.get() {
                        Ok(d) => match d.transform(DataFormat::JSON, DataTransformMethod::Value) {
                            Ok(Data::JSON(v)) => v,
                            _ => return vec![],
                        },
                        Err(_) => return vec![],
                    };

                    map.insert(k.to_owned(), dv);
                }

                serde_json::Value::Object(map).to_string().into_bytes()
            }
            Data::YAML(y) => match ProductOSUtilities::yaml_to_string(y, false) {
                Ok(y) => y.into_bytes(),
                Err(_) => vec![],
            },
            Data::XML(x) => x.to_owned().into_bytes(),
            Data::Sample(s) => s.sample.to_binary(),
            Data::Nothing => vec![],
            Data::Invalid => vec![],
        }
    }

    pub fn to_mapping(&self) -> Mapping {
        Mapping::new_value(self.to_owned())
    }
}

#[cfg(feature = "data")]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub struct Mapping {
    pub kind: Option<DataFormat>,
    pub name: Option<String>,
    pub map: Option<Data>,
    pub label: Option<String>,
    pub default: Option<Data>,
    pub sample: Option<Data>,
    pub options: Option<BTreeMap<String, serde_json::Value>>,
    pub transform_before_method: Option<DataTransformMethod>,
    pub transform_before_format: Option<DataFormat>,
    pub transform_after_method: Option<DataTransformMethod>,
    pub transform_after_format: Option<DataFormat>,
}

#[cfg(feature = "data")]
#[allow(clippy::needless_bool)]
impl PartialEq for Mapping {
    fn eq(&self, other: &Self) -> bool {
        if self.map == other.map {
            true
        } else {
            false
        }
    }
}

#[cfg(feature = "data")]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MappingKind {
    Map,
    Value,
}

#[cfg(feature = "data")]
#[allow(clippy::too_many_lines)]
#[allow(clippy::needless_pass_by_value)]
#[allow(clippy::unnecessary_wraps)]
#[allow(clippy::match_bool)]
#[allow(clippy::uninlined_format_args)]
#[allow(clippy::manual_unwrap_or_default)]
#[allow(clippy::single_match_else)]
#[allow(clippy::unnecessary_to_owned)]
#[allow(clippy::collapsible_match)]
#[allow(clippy::question_mark)]
#[allow(clippy::semicolon_if_nothing_returned)]
#[allow(clippy::to_string_in_format_args)]
#[allow(clippy::manual_let_else)]
impl Mapping {
    pub fn new_value(data: Data) -> Self {
        Self {
            kind: None,
            name: None,
            map: Some(data),
            label: None,
            default: None,
            sample: None,
            options: None,
            transform_before_method: None,
            transform_before_format: None,
            transform_after_method: None,
            transform_after_format: None,
        }
    }

    pub fn new(name: Option<String>, data: Data) -> Self {
        Self::new_with_log_trace(name, data, &product_os_log_trace::LogTrace::noop())
    }

    /// Constructs a mapping and reports skipped metadata without exposing its values.
    pub fn new_with_log_trace(
        name: Option<String>,
        data: Data,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> Self {
        let empty = Self {
            kind: None,
            name: name.clone(),
            map: None,
            label: name.clone(),
            default: None,
            sample: None,
            options: None,
            transform_before_method: None,
            transform_before_format: None,
            transform_after_method: None,
            transform_after_format: None,
        };

        match data {
            Data::JSON(object) => match object {
                serde_json::Value::String(s) => Self {
                    kind: None,
                    name: Some(s.clone()),
                    map: None,
                    label: Some(s.clone()),
                    default: None,
                    sample: None,
                    options: None,
                    transform_before_method: None,
                    transform_before_format: None,
                    transform_after_method: None,
                    transform_after_format: None,
                },
                serde_json::Value::Array(_) => Self {
                    kind: None,
                    name: name.clone(),
                    map: None,
                    label: name.clone(),
                    default: None,
                    sample: None,
                    options: None,
                    transform_before_method: None,
                    transform_before_format: None,
                    transform_after_method: None,
                    transform_after_format: None,
                },
                serde_json::Value::Object(o) => {
                    let mut mapping = empty.clone();
                    let mut map = BTreeMap::new();

                    let mut default_value = None;
                    let mut sample_value = None;

                    for (key, value) in o {
                        if key.starts_with('_') {
                            match key.strip_prefix("_") {
                                None => {}
                                Some(map_key) => match map_key {
                                    "_type" => {
                                        mapping.kind = match value {
                                            serde_json::Value::String(s) => {
                                                match serde_json::from_str::<DataFormat>(s.as_str())
                                                {
                                                    Ok(data_type) => Some(data_type),
                                                    Err(_) => Some(DataFormat::Unknown),
                                                }
                                            }
                                            _ => None,
                                        };
                                    }
                                    "_name" | "_label" => {
                                        mapping.name = match value {
                                            serde_json::Value::String(s) => Some(s),
                                            _ => None,
                                        };
                                    }
                                    "_map" => {
                                        crate::events::emit_mapping_value_skipped(log_trace, "reserved_key");
                                    }
                                    "_default" => {
                                        default_value = Some(value.clone());
                                    }
                                    "_sample" => {
                                        sample_value = Some(value.clone());
                                    }
                                    "_options" => {
                                        mapping.options = match value {
                                            serde_json::Value::Object(m) => {
                                                let mut hash_map = BTreeMap::new();
                                                for (k, v) in m {
                                                    hash_map.insert(k, v);
                                                }

                                                Some(hash_map)
                                            }
                                            _ => {
                                                crate::events::emit_mapping_value_skipped(log_trace, "invalid_options");
                                                None
                                            }
                                        };
                                    }
                                    "_transform_before_method" => {
                                        mapping.transform_before_method = match value {
                                            serde_json::Value::String(s) => {
                                                match serde_json::from_str::<DataTransformMethod>(
                                                    s.as_str(),
                                                ) {
                                                    Ok(method) => Some(method),
                                                    Err(_) => Some(DataTransformMethod::Value),
                                                }
                                            }
                                            _ => None,
                                        };
                                    }
                                    "_transform_before_type" => {
                                        mapping.transform_before_format = match value {
                                            serde_json::Value::String(s) => {
                                                match serde_json::from_str::<DataFormat>(s.as_str())
                                                {
                                                    Ok(method) => Some(method),
                                                    Err(_) => Some(DataFormat::JSON),
                                                }
                                            }
                                            _ => None,
                                        };
                                    }
                                    "_transform_after_method" => {
                                        mapping.transform_after_method = match value {
                                            serde_json::Value::String(s) => {
                                                match serde_json::from_str::<DataTransformMethod>(
                                                    s.as_str(),
                                                ) {
                                                    Ok(format) => Some(format),
                                                    Err(_) => Some(DataTransformMethod::Value),
                                                }
                                            }
                                            _ => None,
                                        };
                                    }
                                    "_transform_after_type" => {
                                        mapping.transform_after_format = match value {
                                            serde_json::Value::String(s) => {
                                                match serde_json::from_str::<DataFormat>(s.as_str())
                                                {
                                                    Ok(format) => Some(format),
                                                    Err(_) => Some(DataFormat::JSON),
                                                }
                                            }
                                            _ => None,
                                        };
                                    }
                                    _ => {
                                        crate::events::emit_mapping_value_skipped(log_trace, "unknown_key");
                                    }
                                },
                            }
                        } else {
                            let sub_mapping = match &value {
                                serde_json::Value::String(s) => {
                                    Mapping::new_value(Data::Text(s.to_owned()))
                                }
                                _ => Mapping::new_with_log_trace(Some(key.clone()), Data::JSON(value), log_trace),
                            };

                            map.insert(key.clone(), sub_mapping);
                        }
                    }

                    let mapping_type = match &mapping.kind {
                        None => DataFormat::JSON,
                        Some(pt) => pt.to_owned(),
                    };

                    match default_value {
                        None => mapping.default = None,
                        Some(dv) => {
                            mapping.default = {
                                match Data::process_json(
                                    dv,
                                    mapping_type.clone(),
                                    BTreeMap::new(),
                                    false,
                                ) {
                                    Ok(ddv) => Some(ddv),
                                    Err(_) => {
                                        crate::events::emit_mapping_value_skipped(log_trace, "invalid_default");
                                        None
                                    }
                                }
                            }
                        }
                    }

                    match sample_value {
                        None => mapping.sample = None,
                        Some(sv) => {
                            mapping.sample = {
                                match Data::process_json(
                                    sv,
                                    mapping_type.clone(),
                                    BTreeMap::new(),
                                    false,
                                ) {
                                    Ok(ddv) => Some(ddv),
                                    Err(_) => {
                                        crate::events::emit_mapping_value_skipped(log_trace, "invalid_sample");
                                        None
                                    }
                                }
                            }
                        }
                    }

                    mapping
                }
                _ => empty,
            },
            _ => empty,
        }
    }

    pub fn has_property(&self, property: &str) -> bool {
        let property_parts = property.split('.').collect::<Vec<&str>>();
        let property_parts_length = property_parts.len();

        !matches!(
            Mapping::get_property_internal(
                self,
                property_parts,
                Data::Invalid,
                0,
                property_parts_length
            ),
            Data::Invalid
        )
    }

    pub fn set_property(&self, property: &str, value: Data) -> Result<Mapping, ProductOSError> {
        let property_parts = property.split('.').collect::<Vec<&str>>();
        let property_parts_length = property_parts.len();

        let depth = 0;
        let mapping = self.clone();
        match mapping.map {
            None => Err(ProductOSError::GenericError(String::from("No map found"))),
            Some(map) => {
                match Mapping::set_property_internal(
                    &map,
                    property_parts,
                    value,
                    depth,
                    property_parts_length,
                ) {
                    Ok(value) => Ok(Mapping::new_value(value)),
                    Err(e) => Err(e),
                }
            }
        }
    }

    fn set_property_internal(
        mapping_value: &Data,
        property_parts: Vec<&str>,
        value: Data,
        depth: usize,
        property_parts_length: usize,
    ) -> Result<Data, ProductOSError> {
        match mapping_value {
            Data::List(list) => {
                let mut list_copy = list.clone();

                match usize::from_str(property_parts.get(depth).unwrap()) {
                    Ok(prop) => match list.get(prop) {
                        None => Err(ProductOSError::GenericError(String::from(
                            "Property does not exist",
                        ))),
                        Some(_) => {
                            if depth == property_parts_length - 1 {
                                let value_json = match value
                                    .transform(DataFormat::JSON, DataTransformMethod::Value)
                                {
                                    Ok(Data::JSON(v)) => v,
                                    Err(e) => return Err(e),
                                    _ => {
                                        return Err(ProductOSError::GenericError(String::from(
                                            "Data type invalid",
                                        )))
                                    }
                                };

                                list_copy.insert(prop, value_json);
                                Ok(Data::List(list_copy))
                            } else {
                                let value_json = match value
                                    .transform(DataFormat::JSON, DataTransformMethod::Value)
                                {
                                    Ok(Data::JSON(v)) => v,
                                    Err(e) => return Err(e),
                                    _ => {
                                        return Err(ProductOSError::GenericError(String::from(
                                            "Data type invalid",
                                        )))
                                    }
                                };

                                list_copy.insert(
                                    prop,
                                    ProductOSUtilities::find_json_property_internal(
                                        &value_json,
                                        &property_parts,
                                        &value_json,
                                        depth + 1,
                                        property_parts_length,
                                    ),
                                );
                                Ok(Data::List(list_copy))
                            }
                        }
                    },
                    Err(e) => Err(ProductOSError::GenericError(e.to_string())),
                }
            }
            Data::JSON(o) => match o {
                serde_json::Value::Array(list) => {
                    let mut list_copy = list.clone();

                    match usize::from_str(property_parts.get(depth).unwrap()) {
                        Ok(prop) => match list.get(prop) {
                            None => Err(ProductOSError::GenericError(String::from(
                                "Property does not exist",
                            ))),
                            Some(_) => {
                                if depth == property_parts_length - 1 {
                                    let value_json = match value
                                        .transform(DataFormat::JSON, DataTransformMethod::Value)
                                    {
                                        Ok(Data::JSON(v)) => v,
                                        Err(e) => return Err(e),
                                        _ => {
                                            return Err(ProductOSError::GenericError(String::from(
                                                "Data type invalid",
                                            )))
                                        }
                                    };

                                    list_copy.insert(prop, value_json);
                                    Ok(Data::JSON(serde_json::Value::Array(list_copy)))
                                } else {
                                    let value_json = match value
                                        .transform(DataFormat::JSON, DataTransformMethod::Value)
                                    {
                                        Ok(Data::JSON(v)) => v,
                                        Err(e) => return Err(e),
                                        _ => {
                                            return Err(ProductOSError::GenericError(String::from(
                                                "Data type invalid",
                                            )))
                                        }
                                    };

                                    list_copy.insert(
                                        prop,
                                        ProductOSUtilities::find_json_property_internal(
                                            &value_json,
                                            &property_parts,
                                            &value_json,
                                            depth + 1,
                                            property_parts_length,
                                        ),
                                    );
                                    Ok(Data::JSON(serde_json::Value::Array(list_copy)))
                                }
                            }
                        },
                        Err(e) => Err(ProductOSError::GenericError(e.to_string())),
                    }
                }
                serde_json::Value::Object(object) => {
                    let prop = property_parts.get(depth).unwrap();
                    let mut object_copy = object.clone();

                    match object.get((*prop).to_string().as_str()) {
                        None => Err(ProductOSError::GenericError(String::from(
                            "Property does not exist",
                        ))),
                        Some(_) => {
                            if depth == property_parts_length - 1 {
                                let value_json = match value
                                    .transform(DataFormat::JSON, DataTransformMethod::Value)
                                {
                                    Ok(Data::JSON(v)) => v,
                                    Err(e) => return Err(e),
                                    _ => {
                                        return Err(ProductOSError::GenericError(String::from(
                                            "Data type invalid",
                                        )))
                                    }
                                };

                                object_copy.insert((*prop).to_string(), value_json);
                                Ok(Data::JSON(serde_json::Value::Object(object_copy)))
                            } else {
                                let value_json = match value
                                    .transform(DataFormat::JSON, DataTransformMethod::Value)
                                {
                                    Ok(Data::JSON(v)) => v,
                                    Err(e) => return Err(e),
                                    _ => {
                                        return Err(ProductOSError::GenericError(String::from(
                                            "Data type invalid",
                                        )))
                                    }
                                };

                                object_copy.insert(
                                    (*prop).to_string(),
                                    ProductOSUtilities::find_json_property_internal(
                                        &value_json,
                                        &property_parts,
                                        &value_json,
                                        depth + 1,
                                        property_parts_length,
                                    ),
                                );
                                Ok(Data::JSON(serde_json::Value::Object(object_copy)))
                            }
                        }
                    }
                }
                _ => Err(ProductOSError::GenericError(String::from(
                    "Not a json object or array",
                ))),
            },
            Data::YAML(o) => match o {
                serde_yaml::Value::Sequence(list) => {
                    let mut list_copy = list.clone();

                    match usize::from_str(property_parts.get(depth).unwrap()) {
                        Ok(prop) => match list.get(prop) {
                            None => Err(ProductOSError::GenericError(String::from(
                                "Property does not exist",
                            ))),
                            Some(_) => {
                                if depth == property_parts_length - 1 {
                                    let value_yaml = match value
                                        .transform(DataFormat::YAML, DataTransformMethod::Value)
                                    {
                                        Ok(Data::YAML(v)) => v,
                                        Err(e) => return Err(e),
                                        _ => {
                                            return Err(ProductOSError::GenericError(String::from(
                                                "Data type invalid",
                                            )))
                                        }
                                    };

                                    list_copy.insert(prop, value_yaml);
                                    Ok(Data::YAML(serde_yaml::Value::Sequence(list_copy)))
                                } else {
                                    let value_yaml = match value
                                        .transform(DataFormat::YAML, DataTransformMethod::Value)
                                    {
                                        Ok(Data::YAML(v)) => v,
                                        Err(e) => return Err(e),
                                        _ => {
                                            return Err(ProductOSError::GenericError(String::from(
                                                "Data type invalid",
                                            )))
                                        }
                                    };

                                    list_copy.insert(
                                        prop,
                                        ProductOSUtilities::find_yaml_property_internal(
                                            &value_yaml,
                                            &property_parts,
                                            &value_yaml,
                                            depth + 1,
                                            property_parts_length,
                                        ),
                                    );
                                    Ok(Data::YAML(serde_yaml::Value::Sequence(list_copy)))
                                }
                            }
                        },
                        Err(e) => Err(ProductOSError::GenericError(e.to_string())),
                    }
                }
                serde_yaml::Value::Mapping(object) => {
                    let prop = property_parts.get(depth).unwrap();
                    let mut object_copy = object.clone();

                    match object.get((*prop).to_string().as_str()) {
                        None => Err(ProductOSError::GenericError(String::from(
                            "Property does not exist",
                        ))),
                        Some(_) => {
                            if depth == property_parts_length - 1 {
                                let value_yaml = match value
                                    .transform(DataFormat::YAML, DataTransformMethod::Value)
                                {
                                    Ok(Data::YAML(v)) => v,
                                    Err(e) => return Err(e),
                                    _ => {
                                        return Err(ProductOSError::GenericError(String::from(
                                            "Data type invalid",
                                        )))
                                    }
                                };

                                object_copy.insert(
                                    serde_yaml::Value::String((*prop).to_string()),
                                    value_yaml,
                                );
                                Ok(Data::YAML(serde_yaml::Value::Mapping(object_copy)))
                            } else {
                                let value_yaml = match value
                                    .transform(DataFormat::YAML, DataTransformMethod::Value)
                                {
                                    Ok(Data::YAML(v)) => v,
                                    Err(e) => return Err(e),
                                    _ => {
                                        return Err(ProductOSError::GenericError(String::from(
                                            "Data type invalid",
                                        )))
                                    }
                                };

                                object_copy.insert(
                                    serde_yaml::Value::String((*prop).to_string()),
                                    ProductOSUtilities::find_yaml_property_internal(
                                        &value_yaml,
                                        &property_parts,
                                        &value_yaml,
                                        depth + 1,
                                        property_parts_length,
                                    ),
                                );
                                Ok(Data::YAML(serde_yaml::Value::Mapping(object_copy)))
                            }
                        }
                    }
                }
                _ => Err(ProductOSError::GenericError(String::from(
                    "Not a yaml object or array",
                ))),
            },
            _ => Err(ProductOSError::GenericError(String::from(
                "Invalid data format",
            ))),
        }
    }

    pub fn get(&self) -> Result<Data, ProductOSError> {
        match &self.map {
            None => Err(ProductOSError::GenericError(String::from(
                "No valid data found",
            ))),
            Some(value) => Ok(value.to_owned()),
        }
    }

    pub fn keys(&self) -> Result<Vec<String>, ProductOSError> {
        match &self.map {
            None => Err(ProductOSError::GenericError(String::from(
                "No valid data found",
            ))),
            Some(value) => match value {
                Data::JSON(json) => match json {
                    serde_json::Value::Object(o) => {
                        let mut keys = vec![];
                        for key in o.keys() {
                            keys.push(key.to_owned());
                        }

                        Ok(keys)
                    }
                    _ => Err(ProductOSError::GenericError(String::from(
                        "Not valid to generate keys",
                    ))),
                },
                Data::YAML(yaml) => match yaml {
                    serde_yaml::Value::Mapping(m) => {
                        let mut keys = vec![];
                        for key in m.keys() {
                            match key {
                                serde_yaml::Value::String(key) => {
                                    keys.push(key.to_owned());
                                }
                                _ => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "Not valid to generate keys",
                                    )))
                                }
                            }
                        }

                        Ok(keys)
                    }
                    _ => Err(ProductOSError::GenericError(String::from(
                        "Not valid to generate keys",
                    ))),
                },
                Data::Map(map) => {
                    let mut keys = vec![];
                    for key in map.keys() {
                        keys.push(key.to_owned());
                    }

                    Ok(keys)
                }
                _ => Err(ProductOSError::GenericError(String::from(
                    "Not valid to generate keys",
                ))),
            },
        }
    }

    pub fn pairs(&self) -> Result<BTreeMap<String, String>, ProductOSError> {
        match &self.map {
            None => Err(ProductOSError::GenericError(String::from(
                "No valid data found",
            ))),
            Some(value) => match value {
                Data::JSON(json) => match json {
                    serde_json::Value::Object(o) => {
                        let mut pairs = BTreeMap::new();
                        for (key, value) in o {
                            match value {
                                serde_json::Value::Bool(b) => {
                                    pairs.insert(key.to_owned(), b.to_string());
                                }
                                serde_json::Value::Number(n) => {
                                    pairs.insert(key.to_owned(), n.to_string());
                                }
                                serde_json::Value::String(s) => {
                                    pairs.insert(key.to_owned(), s.to_owned());
                                }
                                _ => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "Not valid to generate pairs",
                                    )))
                                }
                            }
                        }

                        Ok(pairs)
                    }
                    _ => Err(ProductOSError::GenericError(String::from(
                        "Not valid to generate pairs",
                    ))),
                },
                Data::YAML(yaml) => match yaml {
                    serde_yaml::Value::Mapping(m) => {
                        let mut pairs = BTreeMap::new();
                        for (key, value) in m {
                            let key = match key {
                                serde_yaml::Value::String(key) => key,
                                _ => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "Not valid to generate keys",
                                    )))
                                }
                            };

                            match value {
                                serde_yaml::Value::Bool(b) => {
                                    pairs.insert(key.to_owned(), b.to_string());
                                }
                                serde_yaml::Value::Number(n) => {
                                    pairs.insert(key.to_owned(), n.to_string());
                                }
                                serde_yaml::Value::String(s) => {
                                    pairs.insert(key.to_owned(), s.to_owned());
                                }
                                _ => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "Not valid to generate pairs",
                                    )))
                                }
                            }
                        }

                        Ok(pairs)
                    }
                    _ => Err(ProductOSError::GenericError(String::from(
                        "Not valid to generate pairs",
                    ))),
                },
                Data::Map(map) => {
                    let mut pairs = BTreeMap::new();
                    for (key, value) in map {
                        match value.get() {
                            Ok(val) => match val {
                                Data::Text(value) => {
                                    pairs.insert(key.to_owned(), value);
                                }
                                _ => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "Not valid to generate pairs",
                                    )))
                                }
                            },
                            Err(e) => return Err(ProductOSError::GenericError(format!("{}", e))),
                        }
                    }

                    Ok(pairs)
                }
                _ => Err(ProductOSError::GenericError(String::from(
                    "Not valid to generate pairs",
                ))),
            },
        }
    }

    pub fn get_property(&self, property: String, default_value: Data) -> Data {
        let property_parts = property.split('.').collect::<Vec<&str>>();
        let property_parts_length = property_parts.len();

        Mapping::get_property_internal(
            self,
            property_parts,
            default_value,
            0,
            property_parts_length,
        )
    }

    fn get_property_internal(
        mapping_value: &Mapping,
        property_parts: Vec<&str>,
        default_value: Data,
        depth: usize,
        property_parts_length: usize,
    ) -> Data {
        match &mapping_value.map {
            None => default_value,
            Some(value) => match value {
                Data::List(l) => match usize::from_str(property_parts.get(depth).unwrap()) {
                    Ok(prop) => match l.get(prop) {
                        None => default_value,
                        Some(value) => {
                            let json_default_value = match default_value.clone() {
                                Data::JSON(v) => v,
                                _ => serde_json::Value::Null,
                            };

                            if depth == property_parts_length - 1 {
                                Data::JSON(value.to_owned())
                            } else {
                                Data::JSON(ProductOSUtilities::find_json_property_internal(
                                    value,
                                    &property_parts,
                                    &json_default_value,
                                    depth + 1,
                                    property_parts_length,
                                ))
                            }
                        }
                    },
                    Err(_) => default_value,
                },
                Data::JSON(o) => {
                    let json_default_value = match default_value.clone() {
                        Data::JSON(v) => v,
                        _ => serde_json::Value::Null,
                    };

                    Data::JSON(ProductOSUtilities::find_json_property_internal(
                        o,
                        &property_parts,
                        &json_default_value,
                        depth,
                        property_parts_length,
                    ))
                }
                Data::YAML(input_yaml) => {
                    let yaml_default_value = match default_value.clone() {
                        Data::YAML(y) => y,
                        _ => serde_yaml::Value::Null,
                    };

                    let output_yaml = ProductOSUtilities::find_yaml_property_internal(
                        input_yaml,
                        &property_parts,
                        &yaml_default_value,
                        depth,
                        property_parts_length,
                    );

                    Data::YAML(output_yaml)
                }
                _ => default_value,
            },
        }
    }

    pub fn transform(&self, transform_mapping: &Mapping) -> Result<Mapping, ProductOSError> {
        match &self.map {
            None => Err(ProductOSError::GenericError(String::from("No value to map"))),
            Some(value) => match value.transform_from_mapping(transform_mapping) {
                Ok(result) => Ok(result.to_mapping()),
                Err(e) => Err(e),
            },
        }
    }

    pub fn transform_and_remap(
        &self,
        transform_mapping: &Mapping,
        value_map: Option<BTreeMap<String, String>>,
    ) -> Result<Mapping, ProductOSError> {
        self.transform_and_remap_with_log_trace(
            transform_mapping,
            value_map,
            &product_os_log_trace::LogTrace::noop(),
        )
    }

    /// Transform and remap using the caller's diagnostic hook.
    pub fn transform_and_remap_with_log_trace(
        &self,
        transform_mapping: &Mapping,
        value_map: Option<BTreeMap<String, String>>,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<Mapping, ProductOSError> {
        match &self.map {
            None => {
                crate::events::emit_remap_failed(trace, "source_missing");
                Err(ProductOSError::GenericError(String::from(
                    "No value to map",
                )))
            }
            Some(value) => match value.transform_from_mapping(transform_mapping) {
                Ok(result) => {
                    match result.remap_with_log_trace(transform_mapping, value_map, trace) {
                        Ok(res) => Ok(res.to_mapping()),
                        Err(e) => Err(e),
                    }
                }
                Err(e) => {
                    crate::events::emit_remap_failed(trace, "input_conversion_failed");
                    Err(e)
                }
            },
        }
    }

    pub fn remap(
        &self,
        mapping: &Mapping,
        value_map: Option<BTreeMap<String, String>>,
    ) -> Result<Mapping, ProductOSError> {
        self.remap_with_log_trace(mapping, value_map, &product_os_log_trace::LogTrace::noop())
    }

    /// Remap using the caller's diagnostic hook.
    pub fn remap_with_log_trace(
        &self,
        mapping: &Mapping,
        value_map: Option<BTreeMap<String, String>>,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<Mapping, ProductOSError> {
        match &self.map {
            None => {
                crate::events::emit_remap_failed(trace, "source_missing");
                Err(ProductOSError::GenericError(String::from(
                    "No value to remap",
                )))
            }
            Some(value) => match value.remap_with_log_trace(mapping, value_map, trace) {
                Ok(res) => Ok(res.to_mapping()),
                Err(e) => Err(e),
            },
        }
    }

    pub fn transform_and_augment(
        &self,
        mapping: &Mapping,
        value_map: Option<BTreeMap<String, String>>,
    ) -> Result<Mapping, ProductOSError> {
        self.transform_and_augment_with_log_trace(mapping, value_map, &product_os_log_trace::LogTrace::noop())
    }

    /// Transform and augment using the caller's diagnostic hook.
    pub fn transform_and_augment_with_log_trace(
        &self,
        mapping: &Mapping,
        value_map: Option<BTreeMap<String, String>>,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<Mapping, ProductOSError> {
        match &self.map {
            None => {
                crate::events::emit_remap_failed(trace, "source_missing");
                Err(ProductOSError::GenericError(String::from("No value to augment")))
            }
            Some(value) => match value.transform_from_mapping(mapping) {
                Ok(value_transformed) => match value_transformed.remap_with_log_trace(mapping, value_map, trace) {
                    Ok(augmenter) => match value_transformed.augment(&augmenter) {
                        Ok(res) => Ok(res.to_mapping()),
                        Err(e) => {
                            crate::events::emit_remap_failed(trace, "augmentation_failed");
                            Err(e)
                        }
                    },
                    Err(e) => Err(e),
                },
                Err(e) => {
                    crate::events::emit_remap_failed(trace, "input_conversion_failed");
                    Err(e)
                }
            },
        }
    }

    pub fn value_or_transform_and_remap(
        &self,
        transform_mapping: &Mapping,
        value_map: Option<BTreeMap<String, String>>,
    ) -> Result<Mapping, ProductOSError> {
        match &self.map {
            None => Err(ProductOSError::GenericError(String::from(
                "No value to map",
            ))),
            Some(value) => match &transform_mapping.map {
                None => Ok(self.to_owned()),
                Some(map_data) => {
                    let map = map_data.to_mapping();

                    match value.transform_from_mapping(&map) {
                        Ok(result) => match result.remap(transform_mapping, value_map) {
                            Ok(res) => Ok(res.to_mapping()),
                            Err(e) => Err(e),
                        },
                        Err(e) => Err(e),
                    }
                }
            },
        }
    }
}
