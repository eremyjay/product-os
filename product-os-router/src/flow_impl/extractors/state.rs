//! State extractor for the Flow framework
//!
//! Provides access to the application state passed to the router.

use std::prelude::v1::*;

#[cfg(not(feature = "flow_axum_compat"))]
use super::super::core::FromRequestParts;
#[cfg(not(feature = "flow_axum_compat"))]
use product_os_http::request::Parts;

/// Extractor that provides the application state.
///
/// The state is passed to the handler via the router and is available to all
/// extractors that implement `FromRequestParts<S>` or `FromRequest<S>`.
#[derive(Debug, Clone, Copy)]
pub struct State<S>(pub S);

/// Convert application state into a substate for an extractor.
#[cfg(not(feature = "flow_axum_compat"))]
pub trait FromRef<T> {
    fn from_ref(input: &T) -> Self;
}

#[cfg(not(feature = "flow_axum_compat"))]
impl<T: Clone> FromRef<T> for T {
    fn from_ref(input: &T) -> Self {
        input.clone()
    }
}

#[cfg(not(feature = "flow_axum_compat"))]
impl<Inner, Outer> FromRequestParts<Outer> for State<Inner>
where
    Inner: FromRef<Outer> + Send + Sync,
    Outer: Send + Sync,
{
    type Rejection = core::convert::Infallible;
    async fn from_request_parts(
        _parts: &mut Parts,
        state: &Outer,
    ) -> Result<Self, Self::Rejection> {
        Ok(State(Inner::from_ref(state)))
    }
}
