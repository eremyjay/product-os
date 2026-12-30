//! Path parameter extractor
//!
//! Provides efficient path parameter extraction with minimal allocations

use std::ops::{Deref, DerefMut};
use std::prelude::v1::*;

use serde::de::{self, value::Error as ValueError, DeserializeOwned, IntoDeserializer};
use std::borrow::Cow;

use super::super::router::PathParams;
use product_os_http::request::Parts;

use super::super::core::body::Response;
use super::super::core::{FromRequestParts, IntoResponse};
use product_os_http::StatusCode;

/// Path parameter extractor
///
/// This extractor provides efficient path parameter extraction by working
/// directly with the request's extensions where parameters are stored by
/// the router. Percent-encoded values are decoded before deserialization.
#[derive(Debug, Clone, Copy, Default)]
pub struct Path<T>(pub T);

impl<T> Deref for Path<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for Path<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

// --- Flow-native implementation ---

#[derive(Debug)]
pub enum FlowPathRejection {
    Missing,
    Deserialize(String),
}

impl IntoResponse for FlowPathRejection {
    fn into_response(self) -> Response {
        let msg = match &self {
            Self::Missing => "No path parameters found".to_string(),
            Self::Deserialize(e) => format!("Invalid path parameters: {}", e),
        };
        product_os_http::Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .header("content-type", "text/plain; charset=utf-8")
            .body(super::super::core::body::Body::from(msg))
            .unwrap()
    }
}

pub fn deserialize_params<T: DeserializeOwned>(params: &PathParams) -> Result<T, String> {
    // Avoid allocating a temporary vector for the common single-capture route.
    if params.len() == 1 {
        let (key, raw) = params.get(0).expect("single path parameter");
        let value = if raw.contains('%') {
            Cow::Owned(crate::route_path::percent_decode(raw)?)
        } else {
            Cow::Borrowed(raw)
        };
        let pairs = std::iter::once((PathPart(key), PathPart(value.as_ref())));
        let single = (!value.chars().any(char::is_control)).then_some(value.as_ref());
        return T::deserialize(ParamsDeserializer {
            map: serde::de::value::MapDeserializer::new(pairs),
            single,
        })
        .or_else(|map_err| {
            let json = format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""));
            serde_json::from_str::<T>(&json)
                .or_else(|_| serde_json::from_str::<T>(&value))
                .map_err(|_| map_err.to_string())
        })
        .map_err(|e| e.to_string());
    }

    // Unescaped multi-capture routes can also borrow directly from the
    // request's stored parameters.
    if params.iter().all(|(_, value)| !value.contains('%')) {
        let pairs = params
            .iter()
            .map(|(key, value)| (PathPart(key), PathPart(value)));
        let map = serde::de::value::MapDeserializer::<_, ValueError>::new(pairs);
        return T::deserialize(ParamsDeserializer { map, single: None }).map_err(|e| e.to_string());
    }

    // Most routes have only a few captures; keep the decoded list inline.
    let decoded_params = params
        .iter()
        .map(|(key, value)| {
            let value = if value.contains('%') {
                Cow::Owned(crate::route_path::percent_decode(value)?)
            } else {
                Cow::Borrowed(value)
            };
            Ok((key, value))
        })
        .collect::<Result<smallvec::SmallVec<[_; 4]>, String>>()?;
    let pairs = decoded_params
        .iter()
        .map(|(key, value)| (PathPart(key), PathPart(value.as_ref())));
    let map = serde::de::value::MapDeserializer::<_, ValueError>::new(pairs);
    T::deserialize(ParamsDeserializer { map, single: None }).map_err(|e| e.to_string())
}

// Scalar extractors can read a single value directly. Maps and sequences retain
// the same pair-based deserialization used for structured path parameters.
struct ParamsDeserializer<'de, I>
where
    I: Iterator<Item = (PathPart<'de>, PathPart<'de>)>,
{
    map: serde::de::value::MapDeserializer<'de, I, ValueError>,
    single: Option<&'de str>,
}

macro_rules! scalar_params {
    ($($method:ident, $visit:ident, $ty:ty);* $(;)?) => {$ (
        fn $method<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
            match self.single {
                Some(value) => {
                    let parsed = serde_json::from_str::<$ty>(value).map_err(de::Error::custom)?;
                    visitor.$visit(parsed)
                }
                None => self.map.$method(visitor),
            }
        }
    )*};
}

// The integer parser checks the remaining digits and overflow. Reject JSON
// spellings it would otherwise accept, including leading zeros and -0.
fn has_integer_prefix(value: &str) -> bool {
    matches!(
        value.as_bytes(),
        [b'0'] | [b'1'..=b'9', ..] | [b'-', b'1'..=b'9', ..]
    )
}

macro_rules! integer_params {
    ($($method:ident, $visit:ident, $ty:ty);* $(;)?) => {$ (
        fn $method<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
            match self.single {
                Some(value) => {
                    let parsed = if has_integer_prefix(value) {
                        value.parse::<$ty>().ok()
                    } else {
                        None
                    };
                    let parsed = match parsed {
                        Some(parsed) => parsed,
                        None => serde_json::from_str::<$ty>(value).map_err(de::Error::custom)?,
                    };
                    visitor.$visit(parsed)
                }
                None => self.map.$method(visitor),
            }
        }
    )*};
}

impl<'de, I> de::Deserializer<'de> for ParamsDeserializer<'de, I>
where
    I: Iterator<Item = (PathPart<'de>, PathPart<'de>)>,
{
    type Error = ValueError;

    fn deserialize_any<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        self.map.deserialize_any(visitor)
    }

    fn deserialize_str<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        match self.single {
            Some(value) => visitor.visit_borrowed_str(value),
            None => self.map.deserialize_str(visitor),
        }
    }

    fn deserialize_string<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        self.deserialize_str(visitor)
    }

    fn deserialize_enum<V: de::Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        match self.single {
            Some(value) => PathPart(value).deserialize_enum(name, variants, visitor),
            None => self.map.deserialize_enum(name, variants, visitor),
        }
    }

    fn deserialize_newtype_struct<V: de::Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_map<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        self.map.deserialize_map(visitor)
    }

    fn deserialize_struct<V: de::Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        self.map.deserialize_struct(name, fields, visitor)
    }

    fn deserialize_seq<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        self.map.deserialize_seq(visitor)
    }

    fn deserialize_tuple<V: de::Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        self.map.deserialize_tuple(len, visitor)
    }

    fn deserialize_tuple_struct<V: de::Visitor<'de>>(
        self,
        name: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        self.map.deserialize_tuple_struct(name, len, visitor)
    }

    serde::forward_to_deserialize_any! { char bytes byte_buf unit unit_struct option identifier ignored_any }

    scalar_params! {
        deserialize_bool, visit_bool, bool;
        deserialize_f32, visit_f32, f32; deserialize_f64, visit_f64, f64;
    }
    integer_params! {
        deserialize_u8, visit_u8, u8; deserialize_u16, visit_u16, u16;
        deserialize_u32, visit_u32, u32; deserialize_u64, visit_u64, u64;
        deserialize_u128, visit_u128, u128;
        deserialize_i8, visit_i8, i8; deserialize_i16, visit_i16, i16;
        deserialize_i32, visit_i32, i32; deserialize_i64, visit_i64, i64;
        deserialize_i128, visit_i128, i128;
    }
}

// Deserialize decoded values with the scalar conversions used by form fields.
#[derive(Clone, Copy)]
struct PathPart<'a>(&'a str);

impl<'de> IntoDeserializer<'de, ValueError> for PathPart<'de> {
    type Deserializer = Self;
    fn into_deserializer(self) -> Self {
        self
    }
}

macro_rules! parse_path_part {
    ($($method:ident, $visit:ident, $ty:ty);* $(;)?) => {$(
        fn $method<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
            let value = self.0.parse::<$ty>().map_err(de::Error::custom)?;
            visitor.$visit(value)
        }
    )*};
}

impl<'de> de::Deserializer<'de> for PathPart<'de> {
    type Error = ValueError;

    fn deserialize_any<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        visitor.visit_borrowed_str(self.0)
    }

    fn deserialize_option<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V: de::Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: de::Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        visitor.visit_enum(serde::de::value::BorrowedStrDeserializer::<ValueError>::new(self.0))
    }

    serde::forward_to_deserialize_any! {
        char str string unit bytes byte_buf unit_struct tuple_struct struct identifier
        tuple ignored_any seq map i128 u128
    }

    parse_path_part! {
        deserialize_bool, visit_bool, bool;
        deserialize_u8, visit_u8, u8; deserialize_u16, visit_u16, u16;
        deserialize_u32, visit_u32, u32; deserialize_u64, visit_u64, u64;
        deserialize_i8, visit_i8, i8; deserialize_i16, visit_i16, i16;
        deserialize_i32, visit_i32, i32; deserialize_i64, visit_i64, i64;
        deserialize_f32, visit_f32, f32; deserialize_f64, visit_f64, f64;
    }
}

impl<T, S> FromRequestParts<S> for Path<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = FlowPathRejection;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let params = parts
            .extensions
            .get::<PathParams>()
            .ok_or(FlowPathRejection::Missing)?;

        let value = deserialize_params(params).map_err(FlowPathRejection::Deserialize)?;

        Ok(Path(value))
    }
}

// --- Axum compat implementation ---
// Still uses Flow's PathParams from extensions (not Axum's internal UrlParams)
// because Flow's router is what populates extensions.
