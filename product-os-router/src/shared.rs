//! Backend-independent handlers and HTTP types.
//!
//! Bodies are consumed once. Use `Body::try_clone` only when replay is optional.
pub use product_os_http::{header::HeaderMap, request::Parts as RequestParts, StatusCode};
pub use product_os_http_body::Bytes;
use product_os_http_body::{Body as HttpBody, BodyBytes, BodyExt, Frame, Limited};
pub use product_os_request::Method;
use std::borrow::ToOwned;
use std::ops::{Deref, DerefMut};
#[cfg(feature = "ws")]
use std::string::ToString;
use std::{boxed::Box, string::String, vec::Vec};
use std::{convert::Infallible, future::Future, pin::Pin};

#[cfg(feature = "tower-compat")]
pub use tower::util::MapRequestLayer;

#[cfg(feature = "std")]
use crate::_real_std::{
    format,
    net::SocketAddr,
    sync::atomic::{AtomicU64, Ordering},
};

pub use product_os_http::request::Builder as RequestBuilder;
pub use product_os_http::response::Builder as ResponseBuilder;
pub use product_os_http::{HeaderName, HeaderValue, Uri};

pub type Body = BodyBytes;
pub type Request = product_os_http::Request<Body>;
pub type Response = product_os_http::Response<Body>;

/// Insert a clone of a value into every request's extensions.
#[cfg(feature = "tower-compat")]
pub fn extension_layer<T>(
    value: T,
) -> tower::util::MapRequestLayer<impl Fn(Request) -> Request + Clone>
where
    T: Clone + Send + Sync + 'static,
{
    tower::util::MapRequestLayer::new(move |mut request: Request| {
        request.extensions_mut().insert(value.clone());
        request
    })
}

/// Backend-neutral Prometheus middleware and endpoint.
#[cfg(feature = "prometheus")]
pub mod observability;

/// Backend-neutral Server-Sent Events types.
#[cfg(feature = "sse")]
mod sse;
#[cfg(feature = "sse")]
pub use sse::{Event, KeepAlive, Sse};

/// Convert an application value into a response with a one-shot body.
pub trait IntoResponse {
    fn into_response(self) -> Response;
}

/// A portable redirect response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redirect {
    status: StatusCode,
    location: String,
}

impl Redirect {
    /// Create a 303 See Other redirect.
    pub fn to(location: impl Into<String>) -> Self {
        Self {
            status: StatusCode::SEE_OTHER,
            location: location.into(),
        }
    }

    /// Create a 307 Temporary Redirect.
    pub fn temporary(location: impl Into<String>) -> Self {
        Self {
            status: StatusCode::TEMPORARY_REDIRECT,
            location: location.into(),
        }
    }

    /// Create a 308 Permanent Redirect.
    pub fn permanent(location: impl Into<String>) -> Self {
        Self {
            status: StatusCode::PERMANENT_REDIRECT,
            location: location.into(),
        }
    }
}

impl IntoResponse for Redirect {
    fn into_response(self) -> Response {
        let Ok(location) = self.location.parse() else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        let mut response = Response::new(Body::empty());
        *response.status_mut() = self.status;
        response.headers_mut().insert("location", location);
        response
    }
}
impl IntoResponse for Infallible {
    fn into_response(self) -> Response {
        match self {}
    }
}
impl IntoResponse for Response {
    fn into_response(self) -> Response {
        self
    }
}
impl IntoResponse for Body {
    fn into_response(self) -> Response {
        Response::new(self)
    }
}
impl IntoResponse for () {
    fn into_response(self) -> Response {
        Response::new(Body::empty())
    }
}
impl IntoResponse for StatusCode {
    fn into_response(self) -> Response {
        let mut response = ().into_response();
        *response.status_mut() = self;
        response
    }
}
impl IntoResponse for String {
    fn into_response(self) -> Response {
        let mut response = Response::new(Body::from(self));
        response
            .headers_mut()
            .insert("content-type", "text/plain; charset=utf-8".parse().unwrap());
        response
    }
}
impl IntoResponse for &'static str {
    fn into_response(self) -> Response {
        self.to_owned().into_response()
    }
}
impl IntoResponse for Bytes {
    fn into_response(self) -> Response {
        Response::new(Body::from(self))
    }
}
impl IntoResponse for Vec<u8> {
    fn into_response(self) -> Response {
        Response::new(Body::from(self))
    }
}
impl<R: IntoResponse, E: IntoResponse> IntoResponse for Result<R, E> {
    fn into_response(self) -> Response {
        match self {
            Ok(response) => response.into_response(),
            Err(error) => error.into_response(),
        }
    }
}
impl<R: IntoResponse> IntoResponse for (StatusCode, R) {
    fn into_response(self) -> Response {
        let mut response = self.1.into_response();
        *response.status_mut() = self.0;
        response
    }
}
impl<R: IntoResponse> IntoResponse for (HeaderMap, R) {
    fn into_response(self) -> Response {
        let mut response = self.1.into_response();
        response.headers_mut().extend(self.0);
        response
    }
}
impl<R: IntoResponse> IntoResponse for (StatusCode, HeaderMap, R) {
    fn into_response(self) -> Response {
        let mut response = self.2.into_response();
        *response.status_mut() = self.0;
        response.headers_mut().extend(self.1);
        response
    }
}
impl<R: IntoResponse> IntoResponse for Option<R> {
    fn into_response(self) -> Response {
        match self {
            Some(response) => response.into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        }
    }
}

/// Extract from request metadata without consuming the body.
pub trait FromRequestParts<S>: Sized {
    type Rejection: IntoResponse;
    fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send;
}

/// Extract the request method as a Product OS method value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestMethod(pub Method);

impl<S: Sync> FromRequestParts<S> for RequestMethod {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(Method::from_http_method(&parts.method)))
    }
}

/// Extract from the request, taking ownership of its body.
pub trait FromRequest<S>: Sized {
    type Rejection: IntoResponse;
    fn from_request(
        request: Request,
        state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send;
}
impl<S: Sync> FromRequest<S> for Request {
    type Rejection = Infallible;
    async fn from_request(request: Request, _: &S) -> Result<Self, Self::Rejection> {
        Ok(request)
    }
}
impl<S: Sync> FromRequest<S> for Body {
    type Rejection = Infallible;
    async fn from_request(request: Request, _: &S) -> Result<Self, Self::Rejection> {
        Ok(request.into_body())
    }
}
impl<S: Sync> FromRequest<S> for Bytes {
    type Rejection = StatusCode;
    async fn from_request(request: Request, _: &S) -> Result<Self, Self::Rejection> {
        let body = Limited::new(request.into_body(), 2 * 1024 * 1024);
        let collected = body.collect().await.map_err(|error| {
            if error.is::<product_os_http_body::LengthLimitError>() {
                StatusCode::PAYLOAD_TOO_LARGE
            } else {
                StatusCode::BAD_REQUEST
            }
        })?;
        Ok(collected.to_bytes())
    }
}
impl<S: Sync> FromRequest<S> for String {
    type Rejection = StatusCode;
    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let bytes = <Bytes as FromRequest<S>>::from_request(request, state).await?;
        String::from_utf8(bytes.to_vec()).map_err(|_| StatusCode::BAD_REQUEST)
    }
}

/// Extract a value from application state.
pub trait FromRef<S> {
    fn from_ref(state: &S) -> Self;
}
impl<S: Clone> FromRef<S> for S {
    fn from_ref(state: &S) -> Self {
        state.clone()
    }
}

/// A value inserted into request extensions by a middleware or transport.
#[derive(Debug, Clone)]
pub struct Extension<T>(pub T);

impl<T> Deref for Extension<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for Extension<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<T, S> FromRequestParts<S> for Extension<T>
where
    T: Clone + Send + Sync + 'static,
    S: Sync,
{
    type Rejection = StatusCode;
    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<T>()
            .cloned()
            .map(Self)
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

impl<T, S> FromRequestParts<S> for Option<Extension<T>>
where
    T: Clone + Send + Sync + 'static,
    S: Sync,
{
    type Rejection = Infallible;
    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(parts.extensions.get::<T>().cloned().map(Extension))
    }
}

/// Extract application state or a value derived from it.
pub struct State<S>(pub S);
impl<S: Sync, T: FromRef<S>> FromRequestParts<S> for State<T> {
    type Rejection = Infallible;
    async fn from_request_parts(
        _: &mut product_os_http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(T::from_ref(state)))
    }
}

impl<S: Sync> FromRequestParts<S> for HeaderMap {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(parts.headers.clone())
    }
}

/// A callable application handler with a backend independent request and response.
pub trait Handler<T, S>: Clone + Send + Sync + 'static {
    type Future: Future<Output = Response> + Send + 'static;
    fn call(self, request: Request, state: S) -> Self::Future;
}

pub enum ViaRequest {}
pub enum ViaParts {}

impl<F, Fut, R, S> Handler<(), S> for F
where
    F: FnOnce() -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = R> + Send + 'static,
    R: IntoResponse,
    S: Send + 'static,
{
    type Future = Pin<Box<dyn Future<Output = Response> + Send>>;
    fn call(self, _: Request, _: S) -> Self::Future {
        Box::pin(async move { self().await.into_response() })
    }
}

macro_rules! handler {
    ($($part:ident),* ; $last:ident) => {
        #[allow(non_snake_case)]
        impl<F, Fut, R, S, $($part,)* $last> Handler<(ViaRequest, $($part,)* $last), S> for F
        where
            F: FnOnce($($part,)* $last) -> Fut + Clone + Send + Sync + 'static,
            Fut: Future<Output = R> + Send + 'static,
            R: IntoResponse,
            S: Send + Sync + 'static,
            $($part: FromRequestParts<S> + Send + 'static,)*
            $last: FromRequest<S> + Send + 'static,
        {
            type Future = Pin<Box<dyn Future<Output = Response> + Send>>;
            fn call(self, request: Request, state: S) -> Self::Future {
                Box::pin(async move {
                    #[allow(unused_mut)]
                    let (mut parts, body) = request.into_parts();
                    $(let $part = match $part::from_request_parts(&mut parts, &state).await {
                        Ok(value) => value,
                        Err(error) => return error.into_response(),
                    };)*
                    let $last = match $last::from_request(Request::from_parts(parts, body), &state).await {
                        Ok(value) => value,
                        Err(error) => return error.into_response(),
                    };
                    self($($part,)* $last).await.into_response()
                })
            }
        }
        #[allow(non_snake_case)]
        impl<F, Fut, R, S, $($part,)* $last> Handler<(ViaParts, $($part,)* $last), S> for F
        where
            F: FnOnce($($part,)* $last) -> Fut + Clone + Send + Sync + 'static,
            Fut: Future<Output = R> + Send + 'static,
            R: IntoResponse,
            S: Send + Sync + 'static,
            $($part: FromRequestParts<S> + Send + 'static,)*
            $last: FromRequestParts<S> + Send + 'static,
        {
            type Future = Pin<Box<dyn Future<Output = Response> + Send>>;
            fn call(self, request: Request, state: S) -> Self::Future {
                Box::pin(async move {
                    let (mut parts, _) = request.into_parts();
                    $(let $part = match $part::from_request_parts(&mut parts, &state).await {
                        Ok(value) => value,
                        Err(error) => return error.into_response(),
                    };)*
                    let $last = match $last::from_request_parts(&mut parts, &state).await {
                        Ok(value) => value,
                        Err(error) => return error.into_response(),
                    };
                    self($($part,)* $last).await.into_response()
                })
            }
        }
    };
}
handler!( ; T1);
handler!(T1 ; T2);
handler!(T1, T2 ; T3);
handler!(T1, T2, T3 ; T4);
handler!(T1, T2, T3, T4 ; T5);
handler!(T1, T2, T3, T4, T5 ; T6);
handler!(T1, T2, T3, T4, T5, T6 ; T7);
handler!(T1, T2, T3, T4, T5, T6, T7 ; T8);
handler!(T1, T2, T3, T4, T5, T6, T7, T8 ; T9);
handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9 ; T10);
handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10 ; T11);
handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11 ; T12);
handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11, T12 ; T13);
handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11, T12, T13 ; T14);
handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11, T12, T13, T14 ; T15);
handler!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11, T12, T13, T14, T15 ; T16);

// Backend adapters keep the public middleware contract on the same HTTP types.
#[cfg(all(feature = "framework-axum", feature = "tower-compat"))]
type NativeBody = axum::body::Body;
#[cfg(all(
    feature = "framework-flow",
    feature = "tower-compat",
    not(feature = "framework-axum"),
))]
type NativeBody = Body;

#[cfg(all(feature = "framework-axum", feature = "tower-compat"))]
fn into_native_request(request: Request) -> product_os_http::Request<NativeBody> {
    request.map(NativeBody::new)
}
#[cfg(all(
    feature = "framework-flow",
    feature = "tower-compat",
    not(feature = "framework-axum"),
))]
fn into_native_request(request: Request) -> product_os_http::Request<NativeBody> {
    request
}

#[cfg(all(feature = "framework-axum", feature = "tower-compat"))]
fn from_native_request(request: product_os_http::Request<NativeBody>) -> Request {
    request.map(Body::from_send_body)
}
#[cfg(all(
    feature = "framework-flow",
    feature = "tower-compat",
    not(feature = "framework-axum"),
))]
fn from_native_request(request: product_os_http::Request<NativeBody>) -> Request {
    request
}

#[cfg(all(feature = "framework-axum", feature = "tower-compat"))]
fn into_native_response(response: Response) -> product_os_http::Response<NativeBody> {
    response.map(NativeBody::new)
}
#[cfg(all(
    feature = "framework-flow",
    feature = "tower-compat",
    not(feature = "framework-axum"),
))]
fn into_native_response(response: Response) -> product_os_http::Response<NativeBody> {
    response
}

#[cfg(all(feature = "framework-axum", feature = "tower-compat"))]
fn from_native_response(response: product_os_http::Response<NativeBody>) -> Response {
    response.map(Body::from_send_body)
}
#[cfg(all(
    feature = "framework-flow",
    feature = "tower-compat",
    not(feature = "framework-axum"),
))]
fn from_native_response(response: product_os_http::Response<NativeBody>) -> Response {
    response
}

/// A backend service exposed to a portable Tower layer.
#[doc(hidden)]
#[derive(Clone)]
#[cfg(feature = "tower-compat")]
pub struct NativeService<N>(N);

#[cfg(feature = "tower-compat")]
impl<N> tower::Service<Request> for NativeService<N>
where
    N: tower::Service<
        product_os_http::Request<NativeBody>,
        Response = product_os_http::Response<NativeBody>,
        Error = Infallible,
    >,
    N::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(
        &mut self,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Result<(), Infallible>> {
        self.0.poll_ready(cx)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let future = self.0.call(into_native_request(request));
        Box::pin(async move { future.await.map(from_native_response) })
    }
}

/// Adapter for a Tower layer using portable requests and responses.
#[doc(hidden)]
#[derive(Clone)]
#[cfg(feature = "tower-compat")]
pub struct NativeLayer<L>(L);

#[cfg(feature = "tower-compat")]
impl<L> NativeLayer<L> {
    pub(crate) fn new(layer: L) -> Self {
        Self(layer)
    }
}

#[doc(hidden)]
#[derive(Clone)]
#[cfg(feature = "tower-compat")]
pub struct NativeMiddleware<S>(S);

#[cfg(feature = "tower-compat")]
impl<L, N> tower::Layer<N> for NativeLayer<L>
where
    L: tower::Layer<NativeService<N>>,
{
    type Service = NativeMiddleware<L::Service>;
    fn layer(&self, inner: N) -> Self::Service {
        NativeMiddleware(self.0.layer(NativeService(inner)))
    }
}

#[cfg(feature = "tower-compat")]
impl<S> tower::Service<product_os_http::Request<NativeBody>> for NativeMiddleware<S>
where
    S: tower::Service<Request, Response = Response, Error = Infallible>,
    S::Future: Send + 'static,
{
    type Response = product_os_http::Response<NativeBody>;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Infallible>> + Send>>;

    fn poll_ready(
        &mut self,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Result<(), Infallible>> {
        self.0.poll_ready(cx)
    }

    fn call(&mut self, request: product_os_http::Request<NativeBody>) -> Self::Future {
        let future = self.0.call(from_native_request(request));
        Box::pin(async move { future.await.map(into_native_response) })
    }
}

/// A decoded route parameter set, internal to the backend adapters.
#[derive(Clone)]
struct PathParameters {
    values: Vec<(String, String)>,
    percent_encoded: bool,
}

#[cfg(feature = "framework-axum")]
pub(crate) async fn with_axum_path<S: Send + Sync>(
    request: axum::extract::Request,
    state: &S,
) -> axum::extract::Request {
    use axum::extract::FromRequestParts as _;
    let (mut parts, body) = request.into_parts();
    if let Ok(params) = axum::extract::RawPathParams::from_request_parts(&mut parts, state).await {
        parts.extensions.insert(PathParameters {
            values: params
                .iter()
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect(),
            percent_encoded: false,
        });
    }
    axum::extract::Request::from_parts(parts, body)
}

/// Extract route parameters into a deserializable value.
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
impl<S: Sync, T: serde::de::DeserializeOwned> FromRequestParts<S> for Path<T> {
    type Rejection = StatusCode;
    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
        let fallback = if let Some(params) = parts
            .extensions
            .get::<crate::flow_impl::router::PathParams>()
        {
            if let Ok(value) = crate::flow_impl::extractors::path::deserialize_params(params) {
                return Ok(Self(value));
            }
            Some(PathParameters {
                values: params.to_vec(),
                percent_encoded: true,
            })
        } else {
            None
        };
        #[cfg(not(all(feature = "framework-flow", not(feature = "framework-axum"))))]
        let fallback: Option<PathParameters> = None;
        let params = parts
            .extensions
            .get::<PathParameters>()
            .or(fallback.as_ref())
            .ok_or(StatusCode::BAD_REQUEST)?;
        let values = if params.percent_encoded {
            params
                .values
                .iter()
                .map(|(key, value)| {
                    crate::route_path::percent_decode(value)
                        .map(|value| (key.clone(), value))
                        .map_err(|_| StatusCode::BAD_REQUEST)
                })
                .collect::<Result<Vec<_>, _>>()?
        } else {
            params.values.clone()
        };
        let encoded = serde_urlencoded::to_string(&values).map_err(|_| StatusCode::BAD_REQUEST)?;
        let value = match serde_urlencoded::from_str(&encoded) {
            Ok(value) => value,
            Err(_) if values.len() == 1 => {
                serde_json::from_value(serde_json::Value::String(values[0].1.clone()))
                    .or_else(|_| serde_json::from_str(&values[0].1))
                    .map_err(|_| StatusCode::BAD_REQUEST)?
            }
            Err(_) => {
                let sequence = serde::de::value::SeqDeserializer::new(
                    values
                        .iter()
                        .map(|(_, value)| PathSegmentDeserializer(value)),
                );
                T::deserialize(sequence).map_err(|_| StatusCode::BAD_REQUEST)?
            }
        };
        Ok(Self(value))
    }
}

struct PathSegmentDeserializer<'de>(&'de str);

macro_rules! path_segment_number {
    ($name:ident, $ty:ty, $visit:ident) => {
        fn $name<V>(self, visitor: V) -> Result<V::Value, Self::Error>
        where
            V: serde::de::Visitor<'de>,
        {
            visitor.$visit(self.0.parse::<$ty>().map_err(serde::de::Error::custom)?)
        }
    };
}

impl<'de> serde::de::IntoDeserializer<'de, serde::de::value::Error>
    for PathSegmentDeserializer<'de>
{
    type Deserializer = Self;
    fn into_deserializer(self) -> Self::Deserializer {
        self
    }
}

impl<'de> serde::de::Deserializer<'de> for PathSegmentDeserializer<'de> {
    type Error = serde::de::value::Error;

    fn deserialize_any<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        visitor.visit_borrowed_str(self.0)
    }

    fn deserialize_bool<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        visitor.visit_bool(self.0.parse().map_err(serde::de::Error::custom)?)
    }

    path_segment_number!(deserialize_i8, i8, visit_i8);
    path_segment_number!(deserialize_i16, i16, visit_i16);
    path_segment_number!(deserialize_i32, i32, visit_i32);
    path_segment_number!(deserialize_i64, i64, visit_i64);
    path_segment_number!(deserialize_i128, i128, visit_i128);
    path_segment_number!(deserialize_u8, u8, visit_u8);
    path_segment_number!(deserialize_u16, u16, visit_u16);
    path_segment_number!(deserialize_u32, u32, visit_u32);
    path_segment_number!(deserialize_u64, u64, visit_u64);
    path_segment_number!(deserialize_u128, u128, visit_u128);
    path_segment_number!(deserialize_f32, f32, visit_f32);
    path_segment_number!(deserialize_f64, f64, visit_f64);

    fn deserialize_char<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        let mut chars = self.0.chars();
        let character = chars
            .next()
            .ok_or_else(|| serde::de::Error::custom("empty path segment"))?;
        if chars.next().is_some() {
            return Err(serde::de::Error::custom(
                "path segment is not one character",
            ));
        }
        visitor.visit_char(character)
    }

    fn deserialize_str<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        visitor.visit_borrowed_str(self.0)
    }

    fn deserialize_string<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        visitor.visit_string(self.0.to_owned())
    }

    fn deserialize_bytes<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        visitor.visit_borrowed_bytes(self.0.as_bytes())
    }

    fn deserialize_byte_buf<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        visitor.visit_byte_buf(self.0.as_bytes().to_vec())
    }

    fn deserialize_option<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        visitor.visit_some(self)
    }

    fn deserialize_unit<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        if self.0.is_empty() {
            visitor.visit_unit()
        } else {
            Err(serde::de::Error::custom("expected an empty path segment"))
        }
    }

    fn deserialize_newtype_struct<V>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        visitor.visit_enum(serde::de::value::StrDeserializer::new(self.0))
    }

    fn deserialize_identifier<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        self.deserialize_str(visitor)
    }

    fn deserialize_ignored_any<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        visitor.visit_unit()
    }

    serde::forward_to_deserialize_any! {
        unit_struct seq tuple tuple_struct map struct
    }
}

/// Extract URL query parameters.
#[derive(Debug, Clone, Copy, Default)]
pub struct Query<T>(pub T);
impl<T> Deref for Query<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl<T> DerefMut for Query<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl<S: Sync, T: serde::de::DeserializeOwned> FromRequestParts<S> for Query<T> {
    type Rejection = StatusCode;
    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        serde_urlencoded::from_str(parts.uri.query().unwrap_or(""))
            .map(Self)
            .map_err(|_| StatusCode::BAD_REQUEST)
    }
}

/// Extract a URL-encoded request body with the shared 2 MiB body limit.
#[cfg(feature = "form")]
#[derive(Debug, Clone, Copy, Default)]
pub struct Form<T>(pub T);
#[cfg(feature = "form")]
impl<T> Deref for Form<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
#[cfg(feature = "form")]
impl<T> DerefMut for Form<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
#[cfg(feature = "form")]
impl<S: Sync, T: serde::de::DeserializeOwned> FromRequest<S> for Form<T> {
    type Rejection = StatusCode;
    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let content_type = request
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(str::trim)
            .unwrap_or("");
        if !content_type.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }
        let bytes = <Bytes as FromRequest<S>>::from_request(request, state).await?;
        serde_urlencoded::from_bytes(&bytes)
            .map(Self)
            .map_err(|_| StatusCode::BAD_REQUEST)
    }
}

/// Extract a typed HTTP header when the `extract_headers` feature is enabled.
#[cfg(feature = "extract_headers")]
pub struct TypedHeader<T>(pub T);

#[cfg(feature = "extract_headers")]
impl<T> Deref for TypedHeader<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[cfg(feature = "extract_headers")]
impl<T> DerefMut for TypedHeader<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[cfg(feature = "extract_headers")]
impl<T, S> FromRequestParts<S> for TypedHeader<T>
where
    T: headers::Header,
    S: Sync,
{
    type Rejection = StatusCode;
    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        use headers::HeaderMapExt;
        parts
            .headers
            .typed_get::<T>()
            .map(Self)
            .ok_or(StatusCode::BAD_REQUEST)
    }
}

/// Extract or return JSON using the shared body limit of 2 MiB.
#[derive(Debug)]
pub struct Json<T>(pub T);
impl<T> Deref for Json<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl<T> DerefMut for Json<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl<S: Sync, T: serde::de::DeserializeOwned> FromRequest<S> for Json<T> {
    type Rejection = StatusCode;
    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let content_type = request
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase();
        if content_type != "application/json"
            && !(content_type.starts_with("application/") && content_type.ends_with("+json"))
        {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }
        let bytes = <Bytes as FromRequest<S>>::from_request(request, state).await?;
        serde_json::from_slice(&bytes).map(Self).map_err(|error| {
            if error.is_data() {
                StatusCode::UNPROCESSABLE_ENTITY
            } else {
                StatusCode::BAD_REQUEST
            }
        })
    }
}

/// Extract optional JSON, treating an empty request body as `None`.
///
/// A non-empty body follows the same content-type, size, and deserialization
/// rules as [`Json`].
impl<S: Sync, T: serde::de::DeserializeOwned> FromRequest<S> for Option<Json<T>> {
    type Rejection = StatusCode;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let (parts, body) = request.into_parts();
        let bytes = <Bytes as FromRequest<S>>::from_request(
            Request::from_parts(parts.clone(), body),
            state,
        )
        .await?;
        if bytes.is_empty() {
            return Ok(None);
        }

        let content_type = parts
            .headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase();
        if content_type != "application/json"
            && !(content_type.starts_with("application/") && content_type.ends_with("+json"))
        {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }

        serde_json::from_slice(&bytes)
            .map(Json)
            .map(Some)
            .map_err(|error| {
                if error.is_data() {
                    StatusCode::UNPROCESSABLE_ENTITY
                } else {
                    StatusCode::BAD_REQUEST
                }
            })
    }
}
impl<T: serde::Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        match serde_json::to_vec(&self.0) {
            Ok(bytes) => {
                let mut response = Response::new(Body::from(bytes));
                response
                    .headers_mut()
                    .insert("content-type", "application/json".parse().unwrap());
                response
            }
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }
}

/// Deserialize and validate a JSON request body.
#[cfg(feature = "validation")]
pub struct Validated<T>(pub T);

#[cfg(feature = "validation")]
impl<T> Deref for Validated<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[cfg(feature = "validation")]
impl<T> DerefMut for Validated<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[cfg(feature = "validation")]
impl<S, T> FromRequest<S> for Validated<T>
where
    S: Sync,
    T: serde::de::DeserializeOwned + validator::Validate,
{
    type Rejection = StatusCode;
    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let Json(value) = Json::<T>::from_request(request, state).await?;
        value.validate().map_err(|_| StatusCode::BAD_REQUEST)?;
        Ok(Self(value))
    }
}

/// Multipart request fields with a 2 MiB total-stream limit.
#[cfg(feature = "multipart")]
pub struct Multipart(multer::Multipart<'static>);

#[cfg(feature = "multipart")]
pub struct MultipartField(multer::Field<'static>);

#[cfg(feature = "multipart")]
#[derive(Debug)]
pub struct MultipartError(multer::Error);

#[cfg(feature = "multipart")]
impl MultipartError {
    pub fn status(&self) -> StatusCode {
        match &self.0 {
            multer::Error::FieldSizeExceeded { .. } | multer::Error::StreamSizeExceeded { .. } => {
                StatusCode::PAYLOAD_TOO_LARGE
            }
            _ => StatusCode::BAD_REQUEST,
        }
    }
}

#[cfg(feature = "multipart")]
impl IntoResponse for MultipartError {
    fn into_response(self) -> Response {
        self.status().into_response()
    }
}

#[cfg(feature = "multipart")]
impl MultipartField {
    pub fn name(&self) -> Option<&str> {
        self.0.name()
    }
    pub fn file_name(&self) -> Option<&str> {
        self.0.file_name()
    }
    pub fn content_type(&self) -> Option<&str> {
        self.0.content_type().map(|mime| mime.as_ref())
    }
    pub fn headers(&self) -> &HeaderMap {
        self.0.headers()
    }
    pub async fn chunk(&mut self) -> Result<Option<Bytes>, MultipartError> {
        self.0.chunk().await.map_err(MultipartError)
    }
    pub async fn bytes(self) -> Result<Bytes, MultipartError> {
        self.0.bytes().await.map_err(MultipartError)
    }
    pub async fn text(self) -> Result<String, MultipartError> {
        self.0.text().await.map_err(MultipartError)
    }
}

#[cfg(feature = "multipart")]
impl Multipart {
    pub async fn next_field(&mut self) -> Option<Result<MultipartField, MultipartError>> {
        self.0
            .next_field()
            .await
            .transpose()
            .map(|result| result.map(MultipartField).map_err(MultipartError))
    }
}

#[cfg(feature = "multipart")]
impl<S: Sync> FromRequest<S> for Multipart {
    type Rejection = StatusCode;
    async fn from_request(request: Request, _: &S) -> Result<Self, Self::Rejection> {
        use product_os_http_body::BodyExt;
        let content_type = request
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .ok_or(StatusCode::BAD_REQUEST)?;
        if !content_type
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case("multipart/form-data")
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        let boundary = multer::parse_boundary(content_type).map_err(|_| StatusCode::BAD_REQUEST)?;
        let constraints = multer::Constraints::new().size_limit(
            multer::SizeLimit::new()
                .per_field(2 * 1024 * 1024)
                .whole_stream(2 * 1024 * 1024),
        );
        Ok(Self(multer::Multipart::with_constraints(
            request.into_body().into_data_stream(),
            boundary,
            constraints,
        )))
    }
}

#[cfg(all(
    feature = "framework-flow",
    not(feature = "framework-axum"),
    not(any())
))]
pub use crate::flow_impl::extractors::context::ConnectInfo;
/// Connection metadata inserted by the selected server transport.
#[cfg(any(feature = "framework-axum", any()))]
pub use axum::extract::ConnectInfo;
#[cfg(not(any(feature = "framework-axum", feature = "framework-flow")))]
#[derive(Debug, Clone)]
pub struct ConnectInfo<T>(pub T);

impl<T, S> FromRequestParts<S> for ConnectInfo<T>
where
    T: Clone + Send + Sync + 'static,
    S: Sync,
{
    type Rejection = StatusCode;
    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

#[cfg(feature = "std")]
static REQUEST_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Request ID from `x-request-id`, or a generated ID when the header is absent.
#[derive(Debug, Clone)]
pub struct RequestId(pub String);

impl<S: Sync> FromRequestParts<S> for RequestId {
    type Rejection = Infallible;
    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        let id = parts
            .headers
            .get("x-request-id")
            .and_then(|value| value.to_str().ok())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                #[cfg(feature = "std")]
                {
                    let value = REQUEST_COUNTER.fetch_add(1, Ordering::Relaxed);
                    format!("flow-{value:016x}")
                }
                #[cfg(not(feature = "std"))]
                {
                    "product-os-request".to_owned()
                }
            });
        Ok(Self(id))
    }
}

/// W3C trace context parsed from the `traceparent` and `tracestate` headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceContext {
    pub version: u8,
    pub trace_id: String,
    pub parent_id: String,
    pub trace_flags: u8,
    pub trace_state: Option<String>,
}

impl<S: Sync> FromRequestParts<S> for TraceContext {
    type Rejection = StatusCode;
    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        let header = parts
            .headers
            .get("traceparent")
            .and_then(|value| value.to_str().ok())
            .ok_or(StatusCode::BAD_REQUEST)?;
        let segments = header.split('-').collect::<Vec<_>>();
        if segments.len() != 4 || segments[1].len() != 32 || segments[2].len() != 16 {
            return Err(StatusCode::BAD_REQUEST);
        }
        let version = u8::from_str_radix(segments[0], 16).map_err(|_| StatusCode::BAD_REQUEST)?;
        let trace_flags =
            u8::from_str_radix(segments[3], 16).map_err(|_| StatusCode::BAD_REQUEST)?;
        Ok(Self {
            version,
            trace_id: segments[1].to_owned(),
            parent_id: segments[2].to_owned(),
            trace_flags,
            trace_state: parts
                .headers
                .get("tracestate")
                .and_then(|value| value.to_str().ok())
                .map(ToOwned::to_owned),
        })
    }
}

/// Extract the accepted peer socket address from shared connection metadata.
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy)]
pub struct ClientAddr(pub SocketAddr);

#[cfg(feature = "std")]
impl<S: Sync> FromRequestParts<S> for ClientAddr {
    type Rejection = StatusCode;
    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|info| Self(info.0))
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

/// A Tower layer over portable HTTP types that can be installed on a router.
/// Errors must be converted to HTTP responses by the layer. Readiness is
/// forwarded to the wrapped service.
#[cfg(feature = "tower-compat")]
pub trait PortableLayer<S>: Clone + Send + Sync + 'static {
    fn install(self, router: &mut crate::ProductOSRouter<S>);
}

#[cfg(feature = "framework-axum")]
impl<S, L> PortableLayer<S> for L
where
    S: Clone + Send + Sync + 'static,
    L: tower::Layer<NativeService<axum::routing::Route>> + Clone + Send + Sync + 'static,
    L::Service: tower::Service<Request, Response = Response, Error = Infallible>
        + Clone
        + Send
        + Sync
        + 'static,
    <L::Service as tower::Service<Request>>::Future: Send + 'static,
{
    fn install(self, router: &mut crate::ProductOSRouter<S>) {
        router.native_middleware(NativeLayer::new(self));
    }
}

#[cfg(all(
    feature = "framework-flow",
    not(feature = "framework-axum"),
    feature = "tower-compat"
))]
impl<S, L> PortableLayer<S> for L
where
    S: Clone + Send + Sync + 'static,
    L: tower::Layer<NativeService<crate::flow_impl::router::NextService<S>>>
        + Clone
        + Send
        + Sync
        + 'static,
    L::Service: tower::Service<Request, Response = Response, Error = Infallible>
        + Clone
        + Send
        + Sync
        + 'static,
    <L::Service as tower::Service<Request>>::Future: Send + 'static,
{
    fn install(self, router: &mut crate::ProductOSRouter<S>) {
        router.native_middleware(NativeLayer::new(self));
    }
}

/// A WebSocket message shared by both backends.
#[cfg(feature = "ws")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Text(String),
    Binary(Bytes),
    Ping(Bytes),
    Pong(Bytes),
    Close(Option<CloseFrame>),
}

#[cfg(feature = "ws")]
impl Message {
    /// Return the text payload, or the original non-text message.
    pub fn into_text(self) -> Result<String, Self> {
        match self {
            Self::Text(text) => Ok(text),
            other => Err(other),
        }
    }
}

#[cfg(feature = "ws")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseFrame {
    pub code: u16,
    pub reason: String,
}

/// A WebSocket transport error.
#[cfg(feature = "ws")]
#[derive(Debug)]
pub struct WebSocketError(String);

#[cfg(feature = "ws")]
impl core::fmt::Display for WebSocketError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}
#[cfg(feature = "ws")]
impl crate::_real_std::error::Error for WebSocketError {}

/// A WebSocket connection with portable message types.
#[cfg(feature = "ws")]
pub struct WebSocket(Socket);

#[cfg(feature = "ws")]
enum Socket {
    Native(NativeWebSocket),
    Http3(tokio_tungstenite::WebSocketStream<tokio::io::DuplexStream>),
}

#[cfg(all(feature = "ws", any(feature = "framework-axum", any())))]
type NativeWebSocket = axum::extract::ws::WebSocket;
#[cfg(all(
    feature = "ws",
    feature = "framework-flow",
    not(feature = "framework-axum"),
    not(any())
))]
type NativeWebSocket = crate::flow_impl::ws::WebSocket;

#[cfg(all(feature = "ws", any(feature = "framework-axum", any())))]
fn into_native_message(message: Message) -> axum::extract::ws::Message {
    use axum::extract::ws::{CloseFrame as C, Message as M};
    match message {
        Message::Text(text) => M::Text(text.into()),
        Message::Binary(data) => M::Binary(data),
        Message::Ping(data) => M::Ping(data),
        Message::Pong(data) => M::Pong(data),
        Message::Close(frame) => M::Close(frame.map(|frame| C {
            code: frame.code,
            reason: frame.reason.into(),
        })),
    }
}
#[cfg(all(feature = "ws", any(feature = "framework-axum", any())))]
fn from_native_message(message: axum::extract::ws::Message) -> Message {
    use axum::extract::ws::Message as M;
    match message {
        M::Text(text) => Message::Text(text.to_string()),
        M::Binary(data) => Message::Binary(data),
        M::Ping(data) => Message::Ping(data),
        M::Pong(data) => Message::Pong(data),
        M::Close(frame) => Message::Close(frame.map(|frame| CloseFrame {
            code: frame.code,
            reason: frame.reason.to_string(),
        })),
    }
}
#[cfg(feature = "ws")]
fn into_tungstenite_message(message: Message) -> tokio_tungstenite::tungstenite::Message {
    use tokio_tungstenite::tungstenite::{protocol::CloseFrame as C, Message as M};
    match message {
        Message::Text(text) => M::Text(text),
        Message::Binary(data) => M::Binary(data.to_vec()),
        Message::Ping(data) => M::Ping(data.to_vec()),
        Message::Pong(data) => M::Pong(data.to_vec()),
        Message::Close(frame) => M::Close(frame.map(|frame| C {
            code: frame.code.into(),
            reason: frame.reason.into(),
        })),
    }
}

#[cfg(feature = "ws")]
fn from_tungstenite_message(message: tokio_tungstenite::tungstenite::Message) -> Option<Message> {
    use tokio_tungstenite::tungstenite::Message as M;
    Some(match message {
        M::Text(text) => Message::Text(text),
        M::Binary(data) => Message::Binary(data.into()),
        M::Ping(data) => Message::Ping(data.into()),
        M::Pong(data) => Message::Pong(data.into()),
        M::Close(frame) => Message::Close(frame.map(|frame| CloseFrame {
            code: frame.code.into(),
            reason: frame.reason.into_owned(),
        })),
        M::Frame(_) => return None,
    })
}

#[cfg(feature = "ws")]
impl WebSocket {
    /// Wrap a transport supplied by the server's HTTP/3 adapter.
    #[doc(hidden)]
    pub fn from_http3(socket: tokio_tungstenite::WebSocketStream<tokio::io::DuplexStream>) -> Self {
        Self(Socket::Http3(socket))
    }

    pub async fn send(&mut self, message: Message) -> Result<(), WebSocketError> {
        match &mut self.0 {
            Socket::Native(socket) => {
                #[cfg(any(feature = "framework-axum", any()))]
                let result = socket.send(into_native_message(message)).await;
                #[cfg(all(
                    feature = "framework-flow",
                    not(feature = "framework-axum"),
                    not(any())
                ))]
                let result = socket.send(into_tungstenite_message(message)).await;
                result.map_err(|error| WebSocketError(error.to_string()))
            }
            Socket::Http3(socket) => {
                use futures_util::SinkExt;
                socket
                    .send(into_tungstenite_message(message))
                    .await
                    .map_err(|error| WebSocketError(error.to_string()))
            }
        }
    }

    pub async fn recv(&mut self) -> Option<Result<Message, WebSocketError>> {
        loop {
            match &mut self.0 {
                Socket::Native(socket) => {
                    let message = socket.recv().await?;
                    #[cfg(any(feature = "framework-axum", any()))]
                    return Some(
                        message
                            .map(from_native_message)
                            .map_err(|error| WebSocketError(error.to_string())),
                    );
                    #[cfg(all(
                        feature = "framework-flow",
                        not(feature = "framework-axum"),
                        not(any())
                    ))]
                    match message {
                        Ok(message) => {
                            if let Some(message) = from_tungstenite_message(message) {
                                return Some(Ok(message));
                            }
                        }
                        Err(error) => return Some(Err(WebSocketError(error.to_string()))),
                    }
                }
                Socket::Http3(socket) => {
                    use futures_util::{SinkExt, StreamExt};
                    match socket.next().await? {
                        Ok(message) => {
                            if matches!(
                                &message,
                                tokio_tungstenite::tungstenite::Message::Ping(_)
                                    | tokio_tungstenite::tungstenite::Message::Close(_)
                            ) {
                                match socket.flush().await {
                                    Ok(())
                                    | Err(
                                        tokio_tungstenite::tungstenite::Error::ConnectionClosed,
                                    ) => {}
                                    Err(error) => {
                                        return Some(Err(WebSocketError(error.to_string())))
                                    }
                                }
                            }
                            if let Some(message) = from_tungstenite_message(message) {
                                return Some(Ok(message));
                            }
                        }
                        Err(error) => return Some(Err(WebSocketError(error.to_string()))),
                    }
                }
            }
        }
    }

    pub async fn close(mut self) -> Result<(), WebSocketError> {
        self.send(Message::Close(None)).await
    }
}

#[cfg(feature = "ws")]
impl futures_core::Stream for WebSocket {
    type Item = Result<Message, WebSocketError>;

    fn poll_next(
        self: Pin<&mut Self>,
        context: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Option<Self::Item>> {
        use core::task::Poll;
        use futures_sink::Sink as _;

        let this = self.get_mut();
        loop {
            let message = match &mut this.0 {
                Socket::Native(socket) => {
                    #[cfg(any(feature = "framework-axum", any()))]
                    let result = Pin::new(socket).poll_next(context).map(|item| {
                        item.map(|result| {
                            result
                                .map(|message| Some(from_native_message(message)))
                                .map_err(|error| WebSocketError(error.to_string()))
                        })
                    });
                    #[cfg(all(
                        feature = "framework-flow",
                        not(feature = "framework-axum"),
                        not(any())
                    ))]
                    let result = Pin::new(socket).poll_next(context).map(|item| {
                        item.map(|result| {
                            result
                                .map(from_tungstenite_message)
                                .map_err(|error| WebSocketError(error.to_string()))
                        })
                    });
                    result
                }
                Socket::Http3(socket) => Pin::new(socket).poll_next(context).map(|item| {
                    item.map(|result| {
                        result
                            .map(from_tungstenite_message)
                            .map_err(|error| WebSocketError(error.to_string()))
                    })
                }),
            };

            match message {
                Poll::Ready(Some(Ok(Some(message)))) => {
                    if matches!(&message, Message::Ping(_) | Message::Close(_)) {
                        let flushed = match &mut this.0 {
                            Socket::Native(socket) => Pin::new(socket)
                                .poll_flush(context)
                                .map_err(|error| WebSocketError(error.to_string())),
                            Socket::Http3(socket) => Pin::new(socket)
                                .poll_flush(context)
                                .map_err(|error| WebSocketError(error.to_string())),
                        };
                        match flushed {
                            Poll::Ready(Ok(())) => {}
                            Poll::Ready(Err(error)) => return Poll::Ready(Some(Err(error))),
                            Poll::Pending => return Poll::Pending,
                        }
                    }
                    return Poll::Ready(Some(Ok(message)));
                }
                Poll::Ready(Some(Ok(None))) => continue,
                Poll::Ready(Some(Err(error))) => return Poll::Ready(Some(Err(error))),
                Poll::Ready(None) => return Poll::Ready(None),
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

#[cfg(feature = "ws")]
impl futures_sink::Sink<Message> for WebSocket {
    type Error = WebSocketError;

    fn poll_ready(
        self: Pin<&mut Self>,
        context: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Result<(), Self::Error>> {
        let this = self.get_mut();
        match &mut this.0 {
            Socket::Native(socket) => Pin::new(socket)
                .poll_ready(context)
                .map_err(|error| WebSocketError(error.to_string())),
            Socket::Http3(socket) => Pin::new(socket)
                .poll_ready(context)
                .map_err(|error| WebSocketError(error.to_string())),
        }
    }

    fn start_send(self: Pin<&mut Self>, message: Message) -> Result<(), Self::Error> {
        let this = self.get_mut();
        match &mut this.0 {
            Socket::Native(socket) => {
                #[cfg(any(feature = "framework-axum", any()))]
                let result = Pin::new(socket).start_send(into_native_message(message));
                #[cfg(all(
                    feature = "framework-flow",
                    not(feature = "framework-axum"),
                    not(any())
                ))]
                let result = Pin::new(socket).start_send(into_tungstenite_message(message));
                result.map_err(|error| WebSocketError(error.to_string()))
            }
            Socket::Http3(socket) => Pin::new(socket)
                .start_send(into_tungstenite_message(message))
                .map_err(|error| WebSocketError(error.to_string())),
        }
    }

    fn poll_flush(
        self: Pin<&mut Self>,
        context: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Result<(), Self::Error>> {
        let this = self.get_mut();
        match &mut this.0 {
            Socket::Native(socket) => Pin::new(socket)
                .poll_flush(context)
                .map_err(|error| WebSocketError(error.to_string())),
            Socket::Http3(socket) => Pin::new(socket)
                .poll_flush(context)
                .map_err(|error| WebSocketError(error.to_string())),
        }
    }

    fn poll_close(
        self: Pin<&mut Self>,
        context: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Result<(), Self::Error>> {
        let this = self.get_mut();
        match &mut this.0 {
            Socket::Native(socket) => Pin::new(socket)
                .poll_close(context)
                .map_err(|error| WebSocketError(error.to_string())),
            Socket::Http3(socket) => Pin::new(socket)
                .poll_close(context)
                .map_err(|error| WebSocketError(error.to_string())),
        }
    }
}

/// Extract a WebSocket upgrade from a request.
#[cfg(feature = "ws")]
pub struct WebSocketUpgrade {
    inner: UpgradeKind,
    protocols: Vec<String>,
}

#[cfg(feature = "ws")]
enum UpgradeKind {
    Native(NativeUpgrade),
    External(ExternalWebSocketUpgrade),
}

#[cfg(all(feature = "ws", any(feature = "framework-axum", any())))]
type NativeUpgrade = axum::extract::ws::WebSocketUpgrade;
#[cfg(all(
    feature = "ws",
    feature = "framework-flow",
    not(feature = "framework-axum"),
    not(any())
))]
type NativeUpgrade = crate::flow_impl::ws::WebSocketUpgrade;

/// Transport adapter for an externally supplied WebSocket handshake.
#[cfg(feature = "ws")]
#[doc(hidden)]
#[derive(Clone)]
pub struct ExternalWebSocketUpgrade(
    std::sync::Arc<dyn Fn(Vec<String>, WebSocketCallback) -> Response + Send + Sync>,
);

#[cfg(feature = "ws")]
pub type WebSocketCallback =
    Box<dyn FnOnce(WebSocket) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send>;

#[cfg(feature = "ws")]
impl ExternalWebSocketUpgrade {
    pub fn new<F>(upgrade: F) -> Self
    where
        F: Fn(Vec<String>, WebSocketCallback) -> Response + Send + Sync + 'static,
    {
        Self(std::sync::Arc::new(upgrade))
    }
}

#[cfg(feature = "ws")]
impl WebSocketUpgrade {
    pub fn protocols(mut self, protocols: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.protocols = protocols.into_iter().map(Into::into).collect();
        self
    }

    /// Run the callback after the transport accepts the upgrade.
    pub fn on_upgrade<F, Fut>(self, callback: F) -> Response
    where
        F: FnOnce(WebSocket) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        match self.inner {
            UpgradeKind::External(upgrade) => (upgrade.0)(
                self.protocols,
                Box::new(move |socket| Box::pin(callback(socket))),
            ),
            UpgradeKind::Native(upgrade) => {
                let response = upgrade
                    .protocols(self.protocols)
                    .on_upgrade(move |socket| callback(WebSocket(Socket::Native(socket))));
                #[cfg(any(feature = "framework-axum", any()))]
                return response.map(Body::from_send_body);
                #[cfg(all(
                    feature = "framework-flow",
                    not(feature = "framework-axum"),
                    not(any())
                ))]
                return response;
            }
        }
    }
}

#[cfg(feature = "ws")]
impl<S: Send + Sync> FromRequestParts<S> for WebSocketUpgrade {
    type Rejection = StatusCode;
    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        if let Some(upgrade) = parts.extensions.remove::<ExternalWebSocketUpgrade>() {
            return Ok(Self {
                inner: UpgradeKind::External(upgrade),
                protocols: Vec::new(),
            });
        }
        #[cfg(any(feature = "framework-axum", any()))]
        let upgrade = {
            use axum::extract::FromRequestParts as _;
            use axum::response::IntoResponse as _;
            NativeUpgrade::from_request_parts(parts, state)
                .await
                .map_err(|error| error.into_response().status())?
        };
        #[cfg(all(
            feature = "framework-flow",
            not(feature = "framework-axum"),
            not(any())
        ))]
        let upgrade = {
            use crate::flow_impl::core::FromRequestParts as _;
            NativeUpgrade::from_request_parts(parts, state).await?
        };
        Ok(Self {
            inner: UpgradeKind::Native(upgrade),
            protocols: Vec::new(),
        })
    }
}

/// A collection of method handlers using portable contracts.
type RouteFuture = Pin<Box<dyn Future<Output = Response> + Send>>;
type RouteHandler<S> = std::sync::Arc<dyn Fn(Request, S) -> RouteFuture + Send + Sync>;

pub struct MethodRouter<S = ()> {
    routes: Vec<(Method, RouteHandler<S>)>,
    body_limit: Option<usize>,
}

impl<S> Clone for MethodRouter<S> {
    fn clone(&self) -> Self {
        Self {
            routes: self.routes.clone(),
            body_limit: self.body_limit,
        }
    }
}

impl<S: Clone + Send + Sync + 'static> Default for MethodRouter<S> {
    fn default() -> Self {
        Self::new()
    }
}

macro_rules! method_routes {
    ($($name:ident => $method:ident),* $(,)?) => {
        $(pub fn $name<H, T>(self, handler: H) -> Self
        where H: Handler<T, S>, T: 'static {
            self.method(Method::$method, handler)
        })*
    };
}

impl<S: Clone + Send + Sync + 'static> MethodRouter<S> {
    pub fn new() -> Self {
        Self {
            routes: Vec::new(),
            body_limit: None,
        }
    }

    /// Limit the request body size for every method in this portable route.
    /// Oversized requests receive `413 Payload Too Large`; body stream errors
    /// receive `400 Bad Request`. Accepted body frames and trailers are
    /// preserved for the handler.
    pub fn limit_body(mut self, max_bytes: usize) -> Self {
        self.body_limit = Some(max_bytes);
        self
    }

    /// Bind per-route state and return a router that can be registered on a
    /// stateless Product OS router.
    pub fn with_state(self, state: S) -> MethodRouter<()> {
        let routes = self
            .routes
            .into_iter()
            .map(|(method, handler)| {
                let state = state.clone();
                let handler = handler.clone();
                let bound: RouteHandler<()> =
                    std::sync::Arc::new(move |request, ()| handler(request, state.clone()));
                (method, bound)
            })
            .collect();
        MethodRouter {
            routes,
            body_limit: self.body_limit,
        }
    }

    pub fn method<H, T>(mut self, method: Method, handler: H) -> Self
    where
        H: Handler<T, S>,
        T: 'static,
    {
        self.routes.push((
            method,
            std::sync::Arc::new(move |request, state| {
                Box::pin(Handler::<T, S>::call(handler.clone(), request, state))
            }),
        ));
        self
    }

    method_routes! {
        get => GET, post => POST, put => PUT, delete => DELETE, patch => PATCH,
        head => HEAD, options => OPTIONS, trace => TRACE, connect => CONNECT, any => ANY
    }

    pub(crate) fn install(self, router: &mut crate::ProductOSRouter<S>, path: &str) {
        let body_limit = self.body_limit;
        for (method, handler) in self.routes {
            let handler = handler.clone();
            router.add_shared_handler(
                path,
                method,
                move |State(state): State<S>, request: Request| {
                    let handler = handler.clone();
                    async move {
                        let request = match body_limit {
                            Some(max_bytes) => match apply_body_limit(request, max_bytes).await {
                                Ok(request) => request,
                                Err(status) => return status.into_response(),
                            },
                            None => request,
                        };
                        handler(request, state).await
                    }
                },
            );
        }
    }

    pub(crate) async fn dispatch(self, request: Request, state: S) -> Response {
        let method = Method::from_http_method(request.method());
        let handler = self
            .routes
            .iter()
            .find(|(m, _)| *m == method)
            .or_else(|| {
                if method == Method::HEAD {
                    self.routes.iter().find(|(m, _)| *m == Method::GET)
                } else {
                    None
                }
            })
            .or_else(|| self.routes.iter().find(|(m, _)| *m == Method::ANY));
        match handler {
            Some((_, handler)) => {
                let request = match self.body_limit {
                    Some(max_bytes) => match apply_body_limit(request, max_bytes).await {
                        Ok(request) => request,
                        Err(status) => return status.into_response(),
                    },
                    None => request,
                };
                handler(request, state).await
            }
            None => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        }
    }
}

/// Buffer one request body up to `max_bytes`, preserving its frames and
/// trailers for a downstream service.
pub async fn apply_body_limit(request: Request, max_bytes: usize) -> Result<Request, StatusCode> {
    let (parts, mut body) = request.into_parts();
    let mut frames = Vec::new();
    let mut total_bytes = 0usize;

    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|_| StatusCode::BAD_REQUEST)?;
        if let Some(data) = frame.data_ref() {
            total_bytes = total_bytes.saturating_add(data.len());
            if total_bytes > max_bytes {
                return Err(StatusCode::PAYLOAD_TOO_LARGE);
            }
        }
        frames.push(frame);
    }

    let body = BodyBytes::from_body(ReplayBody {
        frames: frames.into_iter(),
    });
    Ok(Request::from_parts(parts, body))
}

struct ReplayBody {
    frames: std::vec::IntoIter<Frame<Bytes>>,
}

impl HttpBody for ReplayBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        core::task::Poll::Ready(self.get_mut().frames.next().map(Ok))
    }
}

#[cfg(test)]
mod portable_request_tests {
    use super::*;

    #[test]
    fn optional_json_accepts_empty_body_and_parses_json() {
        futures::executor::block_on(async {
            let empty = product_os_http::Request::builder()
                .uri("/")
                .body(Body::empty())
                .unwrap();
            let empty =
                <Option<Json<serde_json::Value>> as FromRequest<()>>::from_request(empty, &())
                    .await
                    .unwrap();
            assert!(empty.is_none());

            let json = product_os_http::Request::builder()
                .uri("/")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"decision":"accept"}"#))
                .unwrap();
            let json =
                <Option<Json<serde_json::Value>> as FromRequest<()>>::from_request(json, &())
                    .await
                    .unwrap();
            assert_eq!(
                json.map(|value| value.0["decision"].clone()),
                Some("accept".into())
            );
        });
    }

    #[test]
    fn method_route_enforces_its_body_limit() {
        futures::executor::block_on(async {
            let router = MethodRouter::new()
                .post(|_: Bytes| async { StatusCode::ACCEPTED })
                .limit_body(3);

            let accepted = product_os_http::Request::builder()
                .method("POST")
                .uri("/")
                .body(Body::from("123"))
                .unwrap();
            let response = router.clone().dispatch(accepted, ()).await;
            assert_eq!(response.status(), StatusCode::ACCEPTED);

            let oversized = product_os_http::Request::builder()
                .method("POST")
                .uri("/")
                .body(Body::from("1234"))
                .unwrap();
            let response = router.dispatch(oversized, ()).await;
            assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        });
    }

    #[test]
    #[cfg(feature = "tower-compat")]
    fn installed_method_route_enforces_its_body_limit_before_the_handler() {
        futures::executor::block_on(async {
            use std::sync::{
                atomic::{AtomicUsize, Ordering},
                Arc,
            };
            use tower::ServiceExt;

            let calls = Arc::new(AtomicUsize::new(0));
            let route = MethodRouter::new()
                .post({
                    let calls = calls.clone();
                    move |_: Bytes| {
                        calls.fetch_add(1, Ordering::SeqCst);
                        async { StatusCode::ACCEPTED }
                    }
                })
                .limit_body(3);
            let router = crate::ProductOSRouter::new().route("/limited", route);
            let request = product_os_http::Request::builder()
                .method("POST")
                .uri("/limited")
                .body(Body::from("1234"))
                .unwrap();
            let response = router.into_service().oneshot(request).await.unwrap();

            assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
            assert_eq!(calls.load(Ordering::SeqCst), 0);
        });
    }
}
