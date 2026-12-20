//! Handler trait and implementations
//!
//! Provides a handler trait that is structurally compatible with Axum's Handler
//! trait, with blanket implementations for:
//! - Single-extractor handlers: `|Path(id): Path<String>| async { ... }`
//! - Zero-argument handlers: `|| async { "hello" }`
//! - Multi-argument handlers via tuples up to 16 extractors

use std::future::Future;
use std::pin::Pin;
use std::prelude::v1::*;

use super::body::{Body, Response};
use super::{FromRequestParts, IntoResponse};
use crate::Request;

/// Handler trait - structurally identical to Axum's Handler.
///
/// The `T` parameter encodes the extractor tuple (with a leading marker `M`
/// for the `FromRequest` variant of the last extractor). This mirrors Axum's
/// design so that extractors implementing only `FromRequestParts` can still
/// be used as the last handler argument via the `ViaParts` marker.
pub trait Handler<T, S>: Clone + Send + Sync + Sized + 'static {
    type Future: Future<Output = Response> + Send + 'static;

    fn call(self, req: Request<Body>, state: S) -> Self::Future;

    /// Erase the future once when a handler is registered with the router.
    fn call_boxed(
        self,
        req: Request<Body>,
        state: S,
    ) -> Pin<Box<dyn Future<Output = Response> + Send>> {
        Box::pin(self.call(req, state))
    }
}

// The built-in implementations already return a boxed future.
macro_rules! boxed_handler_future {
    () => {
        type Future = Pin<Box<dyn Future<Output = Response> + Send>>;
        fn call_boxed(
            self,
            req: Request<Body>,
            state: S,
        ) -> Pin<Box<dyn Future<Output = Response> + Send>> {
            self.call(req, state)
        }
    };
}

// --- When flow_axum_compat is enabled, the single-extractor and multi-arg impls
//     use Axum's `FromRequest<S, M>` marker-based trait. ---

#[cfg(feature = "flow_axum_compat")]
impl<F, Fut, Res, S, M, T> Handler<(M, T), S> for F
where
    F: FnOnce(T) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Res> + Send,
    Res: IntoResponse,
    T: axum::extract::FromRequest<S, M> + Send + 'static,
    T::Rejection: Send + IntoResponse,
    S: Clone + Send + Sync + 'static,
{
    boxed_handler_future!();

    fn call(self, req: Request<Body>, state: S) -> Self::Future {
        Box::pin(async move {
            match T::from_request(req, &state).await {
                Ok(value) => self(value).await.into_response(),
                Err(rejection) => rejection.into_response(),
            }
        })
    }
}

// --- Flow-native marker types for disambiguating FromRequest vs FromRequestParts ---

#[cfg(not(feature = "flow_axum_compat"))]
pub enum ViaRequest {}

#[cfg(not(feature = "flow_axum_compat"))]
pub enum ViaParts {}

// Single-extractor impl for body-consuming extractors (FromRequest)
#[cfg(not(feature = "flow_axum_compat"))]
impl<F, Fut, Res, S, T> Handler<(ViaRequest, T), S> for F
where
    F: FnOnce(T) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Res> + Send,
    Res: IntoResponse,
    T: super::extract::FromRequest<S> + Send + 'static,
    T::Rejection: Send + IntoResponse,
    S: Clone + Send + Sync + 'static,
{
    boxed_handler_future!();

    fn call(self, req: Request<Body>, state: S) -> Self::Future {
        Box::pin(async move {
            match T::from_request(req, &state).await {
                Ok(value) => self(value).await.into_response(),
                Err(rejection) => rejection.into_response(),
            }
        })
    }
}

// Single-extractor impl for non-body extractors (FromRequestParts)
#[cfg(not(feature = "flow_axum_compat"))]
impl<F, Fut, Res, S, T> Handler<(ViaParts, T), S> for F
where
    F: FnOnce(T) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Res> + Send,
    Res: IntoResponse,
    T: FromRequestParts<S> + Send + 'static,
    T::Rejection: Send + IntoResponse,
    S: Clone + Send + Sync + 'static,
{
    boxed_handler_future!();

    fn call(self, req: Request<Body>, state: S) -> Self::Future {
        Box::pin(async move {
            let (mut parts, _body) = req.into_parts();
            match T::from_request_parts(&mut parts, &state).await {
                Ok(value) => self(value).await.into_response(),
                Err(rejection) => rejection.into_response(),
            }
        })
    }
}

/// Zero-argument handlers: `|| async { "hello" }`
impl<F, Fut, Res, S> Handler<(), S> for F
where
    F: FnOnce() -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Res> + Send,
    Res: IntoResponse,
    S: Clone + Send + Sync + 'static,
{
    boxed_handler_future!();

    fn call(self, _req: Request<Body>, _state: S) -> Self::Future {
        Box::pin(async move { self().await.into_response() })
    }
}

/// Generate Handler impls for multi-argument tuples.
///
/// Each extractor except the last must implement `FromRequestParts` (extracted
/// from headers/URI/extensions without consuming the body). The last extractor
/// may implement `FromRequest` allowing body-consuming extractors.
macro_rules! impl_handler {
    ( $($ty:ident),+ $(,)? ) => {
        // --- Axum compat version (with marker M) ---
        #[cfg(feature = "flow_axum_compat")]
        #[allow(non_snake_case)]
        impl<F, Fut, Res, S, M, $($ty,)* TLast> Handler<(M, $($ty,)* TLast,), S> for F
        where
            F: FnOnce($($ty,)* TLast) -> Fut + Clone + Send + Sync + 'static,
            Fut: Future<Output = Res> + Send,
            Res: IntoResponse,
            S: Clone + Send + Sync + 'static,
            $( $ty: FromRequestParts<S> + Send + 'static, )*
            $( <$ty as FromRequestParts<S>>::Rejection: Send + IntoResponse, )*
            TLast: axum::extract::FromRequest<S, M> + Send + 'static,
            TLast::Rejection: Send + IntoResponse,
        {
            boxed_handler_future!();

            fn call(self, req: Request<Body>, state: S) -> Self::Future {
                Box::pin(async move {
                    let (mut parts, body) = req.into_parts();
                    $(
                        let $ty = match $ty::from_request_parts(&mut parts, &state).await {
                            Ok(v) => v,
                            Err(e) => return e.into_response(),
                        };
                    )*
                    let req = Request::from_parts(parts, body);
                    let last = match TLast::from_request(req, &state).await {
                        Ok(v) => v,
                        Err(e) => return e.into_response(),
                    };
                    self($($ty,)* last).await.into_response()
                })
            }
        }

        // --- Flow-native: last arg is body-consuming (FromRequest) ---
        #[cfg(not(feature = "flow_axum_compat"))]
        #[allow(non_snake_case)]
        impl<F, Fut, Res, S, $($ty,)* TLast> Handler<(ViaRequest, $($ty,)* TLast,), S> for F
        where
            F: FnOnce($($ty,)* TLast) -> Fut + Clone + Send + Sync + 'static,
            Fut: Future<Output = Res> + Send,
            Res: IntoResponse,
            S: Clone + Send + Sync + 'static,
            $( $ty: FromRequestParts<S> + Send + 'static, )*
            $( <$ty as FromRequestParts<S>>::Rejection: Send + IntoResponse, )*
            TLast: super::extract::FromRequest<S> + Send + 'static,
            TLast::Rejection: Send + IntoResponse,
        {
            boxed_handler_future!();

            fn call(self, req: Request<Body>, state: S) -> Self::Future {
                Box::pin(async move {
                    let (mut parts, body) = req.into_parts();
                    $(
                        let $ty = match $ty::from_request_parts(&mut parts, &state).await {
                            Ok(v) => v,
                            Err(e) => return e.into_response(),
                        };
                    )*
                    let req = Request::from_parts(parts, body);
                    let last = match <TLast as super::extract::FromRequest<S>>::from_request(req, &state).await {
                        Ok(v) => v,
                        Err(e) => return IntoResponse::into_response(e),
                    };
                    self($($ty,)* last).await.into_response()
                })
            }
        }

        // --- Flow-native: last arg is also non-body (FromRequestParts) ---
        #[cfg(not(feature = "flow_axum_compat"))]
        #[allow(non_snake_case)]
        impl<F, Fut, Res, S, $($ty,)* TLast> Handler<(ViaParts, $($ty,)* TLast,), S> for F
        where
            F: FnOnce($($ty,)* TLast) -> Fut + Clone + Send + Sync + 'static,
            Fut: Future<Output = Res> + Send,
            Res: IntoResponse,
            S: Clone + Send + Sync + 'static,
            $( $ty: FromRequestParts<S> + Send + 'static, )*
            $( <$ty as FromRequestParts<S>>::Rejection: Send + IntoResponse, )*
            TLast: FromRequestParts<S> + Send + 'static,
            TLast::Rejection: Send + IntoResponse,
        {
            boxed_handler_future!();

            fn call(self, req: Request<Body>, state: S) -> Self::Future {
                Box::pin(async move {
                    let (mut parts, _body) = req.into_parts();
                    $(
                        let $ty = match $ty::from_request_parts(&mut parts, &state).await {
                            Ok(v) => v,
                            Err(e) => return e.into_response(),
                        };
                    )*
                    let last = match TLast::from_request_parts(&mut parts, &state).await {
                        Ok(v) => v,
                        Err(e) => return IntoResponse::into_response(e),
                    };
                    self($($ty,)* last).await.into_response()
                })
            }
        }
    };
}

impl_handler!(T1);
impl_handler!(T1, T2);
impl_handler!(T1, T2, T3);
impl_handler!(T1, T2, T3, T4);
impl_handler!(T1, T2, T3, T4, T5);
impl_handler!(T1, T2, T3, T4, T5, T6);
impl_handler!(T1, T2, T3, T4, T5, T6, T7);
impl_handler!(T1, T2, T3, T4, T5, T6, T7, T8);
impl_handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9);
impl_handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10);
impl_handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11);
impl_handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11, T12);
impl_handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11, T12, T13);
impl_handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11, T12, T13, T14);
impl_handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11, T12, T13, T14, T15);
