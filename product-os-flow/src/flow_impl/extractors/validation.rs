//! Validated extractor with automatic validation

use std::ops::{Deref, DerefMut};
use std::prelude::v1::*;

use serde::de::DeserializeOwned;
#[cfg(feature = "validation")]
use validator::Validate;

use super::super::core::body::{Body, Response};
use super::super::core::{FromRequest, IntoResponse};
use super::json::{StreamingJson, StreamingJsonRejection};
use product_os_http::StatusCode;

/// Auto-validation extractor
///
/// Automatically validates the extracted data using the `validator` crate.
/// Requires types to implement the `Validate` trait.
pub struct Validated<T>(pub T);

impl<T> Deref for Validated<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for Validated<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

// ---- Flow-native rejection and impls ----

pub enum ValidationRejection {
    JsonError(String),
    JsonRejection(StreamingJsonRejection),
    #[cfg(feature = "validation")]
    ValidationError(validator::ValidationErrors),
}

impl IntoResponse for ValidationRejection {
    fn into_response(self) -> Response {
        let (status, msg) = match &self {
            Self::JsonError(e) => (StatusCode::BAD_REQUEST, format!("JSON error: {}", e)),
            Self::JsonRejection(_) => {
                return match self {
                    Self::JsonRejection(rejection) => rejection.into_response(),
                    _ => unreachable!(),
                }
            }
            #[cfg(feature = "validation")]
            Self::ValidationError(e) => {
                (StatusCode::BAD_REQUEST, format!("Validation error: {}", e))
            }
        };
        product_os_http::Response::builder()
            .status(status)
            .header("content-type", "text/plain; charset=utf-8")
            .body(Body::from(msg))
            .unwrap()
    }
}

#[cfg(all(feature = "validation", not(any())))]
impl<T, S> FromRequest<S> for Validated<T>
where
    T: DeserializeOwned + Validate,
    S: Send + Sync,
{
    type Rejection = ValidationRejection;

    async fn from_request(
        req: product_os_http::Request<Body>,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        let StreamingJson(value) = StreamingJson::<T>::from_request(req, state)
            .await
            .map_err(ValidationRejection::JsonRejection)?;

        value
            .validate()
            .map_err(ValidationRejection::ValidationError)?;

        Ok(Validated(value))
    }
}

#[cfg(all(not(feature = "validation"), not(any())))]
impl<T, S> FromRequest<S> for Validated<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ValidationRejection;

    async fn from_request(
        req: product_os_http::Request<Body>,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        let StreamingJson(value) = StreamingJson::<T>::from_request(req, state)
            .await
            .map_err(ValidationRejection::JsonRejection)?;

        Ok(Validated(value))
    }
}

// ---- Axum compat rejection and impls ----
