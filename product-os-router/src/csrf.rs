//! Backend-independent CSRF tokens. Applications must verify submitted tokens.
use base64::{engine::general_purpose::STANDARD, Engine};
pub use cookie::Key;
use cookie::{Cookie, CookieJar, SameSite};
use hmac::{Hmac, Mac};
use pin_project::pin_project;
use product_os_http::{
    header::{COOKIE, SET_COOKIE},
    HeaderMap, HeaderValue, Request, StatusCode,
};
use rand::{rngs::OsRng, RngCore};
use sha2::Sha256;
use std::{
    borrow::ToOwned,
    convert::Infallible,
    future::Future,
    pin::Pin,
    string::{String, ToString},
    sync::Arc,
    task::{Context, Poll},
};
use tower::{Layer, Service};

/// Cookie encryption and token signing settings. Keep the same keys across replicas.
#[derive(Clone)]
pub struct CsrfConfig(Arc<Settings>);

struct Settings {
    key: Key,
    salt: [u8; 32],
    secure: bool,
}

impl Default for CsrfConfig {
    fn default() -> Self {
        let mut salt = [0; 32];
        OsRng.fill_bytes(&mut salt);
        Self::from_keys(Key::generate(), salt)
    }
}

impl CsrfConfig {
    /// Create a configuration using shared cookie and signing keys.
    pub fn from_keys(key: Key, salt: [u8; 32]) -> Self {
        Self(Arc::new(Settings {
            key,
            salt,
            secure: false,
        }))
    }

    /// Require HTTPS for the CSRF cookie. Enable this in HTTPS deployments.
    pub fn with_secure(mut self, secure: bool) -> Self {
        Arc::make_mut(&mut self.0).secure = secure;
        self
    }

    /// Check the `x-csrf-token` header for unsafe request methods.
    pub fn request_is_valid<B>(&self, request: &Request<B>) -> bool {
        if matches!(
            *request.method(),
            product_os_http::Method::GET
                | product_os_http::Method::HEAD
                | product_os_http::Method::OPTIONS
                | product_os_http::Method::TRACE
        ) {
            return true;
        }
        let Some(submitted) = request
            .headers()
            .get("x-csrf-token")
            .and_then(|value| value.to_str().ok())
        else {
            return false;
        };
        CsrfToken::from_headers(self.clone(), request.headers())
            .verify(submitted)
            .is_ok()
    }

    /// Insert a token into the request for extraction by a handler.
    pub fn prepare_request<B>(&self, request: &mut Request<B>) {
        let token = CsrfToken::from_headers(self.clone(), request.headers());
        request.extensions_mut().insert(token);
    }
}

impl Clone for Settings {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            salt: self.salt,
            secure: self.secure,
        }
    }
}

/// An authenticated, encrypted cookie token and its corresponding form token.
#[derive(Clone)]
pub struct CsrfToken {
    value: String,
    config: CsrfConfig,
}

#[derive(Debug, Clone, Copy)]
pub struct CsrfError;

impl std::fmt::Display for CsrfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid CSRF token")
    }
}
impl core::error::Error for CsrfError {}

impl CsrfToken {
    fn from_headers(config: CsrfConfig, headers: &HeaderMap) -> Self {
        let mut jar = CookieJar::new();
        for value in headers.get_all(COOKIE) {
            if let Ok(value) = value.to_str() {
                for part in value.split(';') {
                    if let Ok(cookie) = Cookie::parse_encoded(part.trim().to_owned()) {
                        jar.add_original(cookie);
                    }
                }
            }
        }
        let value = jar
            .private(&config.0.key)
            .get("Csrf_Token")
            .map(|cookie| cookie.value().to_owned())
            .unwrap_or_else(|| {
                let mut bytes = [0; 32];
                OsRng.fill_bytes(&mut bytes);
                STANDARD.encode(bytes)
            });
        Self { value, config }
    }

    fn mac(&self) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.config.0.salt)
            .expect("HMAC accepts a 32-byte key");
        mac.update(self.value.as_bytes());
        mac
    }

    /// Obtain the value to include in a form or response to the client.
    pub fn authenticity_token(&self) -> Result<String, CsrfError> {
        Ok(STANDARD.encode(self.mac().finalize().into_bytes()))
    }

    /// Verify a submitted form token using constant-time MAC verification.
    pub fn verify(&self, submitted: &str) -> Result<(), CsrfError> {
        let bytes = STANDARD.decode(submitted).map_err(|_| CsrfError)?;
        self.mac().verify_slice(&bytes).map_err(|_| CsrfError)
    }

    pub fn append_cookie(&self, headers: &mut HeaderMap) {
        let cookie = Cookie::build(("Csrf_Token", self.value.clone()))
            .path("/")
            .http_only(true)
            .secure(self.config.0.secure)
            .same_site(SameSite::Lax)
            .max_age(cookie::time::Duration::hours(6))
            .build();
        let mut jar = CookieJar::new();
        jar.private_mut(&self.config.0.key).add(cookie);
        for cookie in jar.delta() {
            if let Ok(value) = HeaderValue::from_str(&cookie.encoded().to_string()) {
                headers.append(SET_COOKIE, value);
            }
        }
    }
}

impl<S: Send + Sync> crate::shared::FromRequestParts<S> for CsrfToken {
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

impl crate::shared::IntoResponse for CsrfToken {
    fn into_response(self) -> crate::shared::Response {
        let mut response = crate::shared::Response::new(crate::shared::Body::empty());
        self.append_cookie(response.headers_mut());
        response
    }
}

impl<R: crate::shared::IntoResponse> crate::shared::IntoResponse for (CsrfToken, R) {
    fn into_response(self) -> crate::shared::Response {
        let mut response = self.1.into_response();
        self.0.append_cookie(response.headers_mut());
        response
    }
}

impl<R: crate::shared::IntoResponse> crate::shared::IntoResponse for (StatusCode, CsrfToken, R) {
    fn into_response(self) -> crate::shared::Response {
        let mut response = crate::shared::IntoResponse::into_response((self.1, self.2));
        *response.status_mut() = self.0;
        response
    }
}

/// Inserts a token into request extensions. Returning the token sets its cookie.
#[derive(Clone)]
pub struct CsrfWrapper(CsrfConfig);

impl CsrfWrapper {
    pub fn new(config: CsrfConfig) -> Self {
        Self(config)
    }
}

impl<S> Layer<S> for CsrfWrapper {
    type Service = CsrfService<S>;
    fn layer(&self, inner: S) -> Self::Service {
        CsrfService {
            inner,
            config: self.0.clone(),
        }
    }
}

#[derive(Clone)]
pub struct CsrfService<S> {
    inner: S,
    config: CsrfConfig,
}

#[pin_project]
pub struct CsrfFuture<F> {
    #[pin]
    inner: Option<F>,
    rejected: Option<crate::shared::Response>,
    cookie: Option<CsrfToken>,
}

impl<F> Future for CsrfFuture<F>
where
    F: Future<Output = Result<crate::shared::Response, Infallible>>,
{
    type Output = Result<crate::shared::Response, Infallible>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        if let Some(mut response) = this.rejected.take() {
            if let Some(token) = this.cookie.as_ref() {
                append_cookie_if_missing(&mut response, token);
            }
            return Poll::Ready(Ok(response));
        }
        let Some(inner) = this.inner.as_pin_mut() else {
            panic!("CSRF future polled after completion");
        };
        match inner.poll(cx) {
            Poll::Ready(Ok(mut response)) => {
                if let Some(token) = this.cookie.as_ref() {
                    append_cookie_if_missing(&mut response, token);
                }
                Poll::Ready(Ok(response))
            }
            other => other,
        }
    }
}

fn append_cookie_if_missing(response: &mut crate::shared::Response, token: &CsrfToken) {
    let already_set = response.headers().get_all(SET_COOKIE).iter().any(|value| {
        value
            .to_str()
            .ok()
            .is_some_and(|value| value.starts_with("Csrf_Token="))
    });
    if !already_set {
        token.append_cookie(response.headers_mut());
    }
}

impl<S> Service<crate::shared::Request> for CsrfService<S>
where
    S: Service<crate::shared::Request, Response = crate::shared::Response, Error = Infallible>,
{
    type Response = crate::shared::Response;
    type Error = Infallible;
    type Future = CsrfFuture<S::Future>;
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }
    fn call(&mut self, mut request: crate::shared::Request) -> Self::Future {
        let valid = self.config.request_is_valid(&request);
        self.config.prepare_request(&mut request);
        let cookie = request.extensions().get::<CsrfToken>().cloned();
        if valid {
            CsrfFuture {
                inner: Some(self.inner.call(request)),
                rejected: None,
                cookie,
            }
        } else {
            let mut response = crate::shared::Response::new(crate::shared::Body::empty());
            *response.status_mut() = StatusCode::FORBIDDEN;
            CsrfFuture {
                inner: None,
                rejected: Some(response),
                cookie,
            }
        }
    }
}

#[cfg(any(feature = "framework-axum", any()))]
impl<S: Send + Sync> axum::extract::FromRequestParts<S> for CsrfToken {
    type Rejection = (StatusCode, &'static str);
    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or((StatusCode::INTERNAL_SERVER_ERROR, "CSRF layer is missing"))
    }
}

#[cfg(any(feature = "framework-axum", any()))]
impl axum::response::IntoResponseParts for CsrfToken {
    type Error = std::convert::Infallible;
    fn into_response_parts(
        self,
        mut parts: axum::response::ResponseParts,
    ) -> Result<axum::response::ResponseParts, Self::Error> {
        self.append_cookie(parts.headers_mut());
        Ok(parts)
    }
}

#[cfg(any(feature = "framework-axum", any()))]
impl axum::response::IntoResponse for CsrfToken {
    fn into_response(self) -> axum::response::Response {
        axum::response::IntoResponse::into_response((self, ()))
    }
}

#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(any())
))]
impl<S: Send + Sync> crate::flow_impl::core::FromRequestParts<S> for CsrfToken {
    type Rejection = (StatusCode, &'static str);
    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or((StatusCode::INTERNAL_SERVER_ERROR, "CSRF layer is missing"))
    }
}

#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(any())
))]
impl crate::flow_impl::core::IntoResponse for CsrfToken {
    fn into_response(self) -> crate::flow_impl::core::body::Response {
        crate::flow_impl::core::IntoResponse::into_response((self, ()))
    }
}

#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(any())
))]
impl<R: crate::flow_impl::core::IntoResponse> crate::flow_impl::core::IntoResponse
    for (CsrfToken, R)
{
    fn into_response(self) -> crate::flow_impl::core::body::Response {
        let mut response = self.1.into_response();
        self.0.append_cookie(response.headers_mut());
        response
    }
}

#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(any())
))]
impl<R: crate::flow_impl::core::IntoResponse> crate::flow_impl::core::IntoResponse
    for (StatusCode, CsrfToken, R)
{
    fn into_response(self) -> crate::flow_impl::core::body::Response {
        let mut response = crate::flow_impl::core::IntoResponse::into_response((self.1, self.2));
        *response.status_mut() = self.0;
        response
    }
}
