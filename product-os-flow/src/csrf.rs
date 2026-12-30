//! CSRF tokens and request verification for Flow service profiles.
use base64::{engine::general_purpose::STANDARD, Engine};
pub use cookie::Key;
use cookie::{Cookie, CookieJar, SameSite};
use hmac::{Hmac, Mac};
use pin_project::pin_project;
use product_os_http::{
    header::{COOKIE, SET_COOKIE},
    HeaderMap, HeaderValue, Request, StatusCode,
};
use product_os_http_body::BodyBytes;
use rand::{rngs::OsRng, RngCore};
use sha2::Sha256;
#[cfg(feature = "tower-compat")]
use std::task::{Context, Poll};
use std::{
    borrow::ToOwned,
    string::{String, ToString},
    sync::Arc,
};
#[cfg(feature = "tower-compat")]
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

    /// Insert a token into request extensions for extraction by a handler.
    pub fn prepare_request<B>(&self, request: &mut Request<B>) {
        let token = CsrfToken::from_headers(self.clone(), request.headers());
        request.extensions_mut().insert(token);
    }

    /// Check the `x-csrf-token` header for unsafe request methods.
    ///
    /// GET, HEAD, OPTIONS, and TRACE are treated as safe. Mutating requests
    /// must carry a valid token paired with the encrypted `Csrf_Token` cookie.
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

    /// Append the encrypted CSRF cookie to response headers.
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

/// Verifies mutating requests and inserts a token into request extensions.
#[derive(Clone)]
pub struct CsrfWrapper(CsrfConfig);

impl CsrfWrapper {
    /// Build a wrapper from a shared cookie and signing configuration.
    pub fn new(config: CsrfConfig) -> Self {
        Self(config)
    }
}

#[cfg(feature = "pathway")]
impl<S> product_os_pathway::ServiceWrapper<S> for CsrfWrapper {
    type Service = CsrfService<S>;
    fn wrap(&self, inner: S) -> Self::Service {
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
/// Future returned by [`CsrfService`].
pub struct CsrfFuture<F> {
    #[pin]
    inner: Option<F>,
    rejected: Option<product_os_http::Response<BodyBytes>>,
    cookie: Option<CsrfToken>,
}

impl<F, E> std::future::Future for CsrfFuture<F>
where
    F: std::future::Future<Output = Result<product_os_http::Response<BodyBytes>, E>>,
{
    type Output = Result<product_os_http::Response<BodyBytes>, E>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let this = self.project();
        if let Some(mut response) = this.rejected.take() {
            if let Some(token) = this.cookie.as_ref() {
                append_cookie_if_missing(&mut response, token);
            }
            return std::task::Poll::Ready(Ok(response));
        }
        let Some(inner) = this.inner.as_pin_mut() else {
            panic!("CSRF future polled after completion");
        };
        match inner.poll(cx) {
            std::task::Poll::Ready(Ok(mut response)) => {
                if let Some(token) = this.cookie.as_ref() {
                    append_cookie_if_missing(&mut response, token);
                }
                std::task::Poll::Ready(Ok(response))
            }
            other => other,
        }
    }
}

fn append_cookie_if_missing(
    response: &mut product_os_http::Response<BodyBytes>,
    token: &CsrfToken,
) {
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

#[cfg(feature = "tower-compat")]
impl<S> Layer<S> for CsrfWrapper {
    type Service = CsrfService<S>;
    fn layer(&self, inner: S) -> Self::Service {
        CsrfService {
            inner,
            config: self.0.clone(),
        }
    }
}

#[cfg(feature = "tower-compat")]
impl<S> Service<Request<BodyBytes>> for CsrfService<S>
where
    S: Service<Request<BodyBytes>, Response = product_os_http::Response<BodyBytes>>,
{
    type Response = product_os_http::Response<BodyBytes>;
    type Error = S::Error;
    type Future = CsrfFuture<S::Future>;
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }
    fn call(&mut self, mut request: Request<BodyBytes>) -> Self::Future {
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
            let mut response = product_os_http::Response::new(BodyBytes::empty());
            *response.status_mut() = StatusCode::FORBIDDEN;
            CsrfFuture {
                inner: None,
                rejected: Some(response),
                cookie,
            }
        }
    }
}

#[cfg(feature = "pathway")]
impl<S> product_os_pathway::Service<Request<BodyBytes>> for CsrfService<S>
where
    S: product_os_pathway::Service<
        Request<BodyBytes>,
        Response = product_os_http::Response<BodyBytes>,
    >,
    for<'a> S::Future<'a>: Send,
{
    type Response = product_os_http::Response<BodyBytes>;
    type Error = S::Error;
    type Future<'a>
        = CsrfFuture<S::Future<'a>>
    where
        Self: 'a,
        Request<BodyBytes>: 'a;
    fn execute<'a>(
        &'a self,
        mut request: Request<BodyBytes>,
        context: &'a product_os_pathway::RequestContext,
    ) -> Self::Future<'a>
    where
        Request<BodyBytes>: 'a,
    {
        let valid = self.config.request_is_valid(&request);
        self.config.prepare_request(&mut request);
        let cookie = request.extensions().get::<CsrfToken>().cloned();
        if valid {
            CsrfFuture {
                inner: Some(self.inner.execute(request, context)),
                rejected: None,
                cookie,
            }
        } else {
            let mut response = product_os_http::Response::new(BodyBytes::empty());
            *response.status_mut() = StatusCode::FORBIDDEN;
            CsrfFuture {
                inner: None,
                rejected: Some(response),
                cookie,
            }
        }
    }
}

#[cfg(all(all(all(), not(any())), not(any())))]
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

#[cfg(all(all(all(), not(any())), not(any())))]
impl crate::flow_impl::core::IntoResponse for CsrfToken {
    fn into_response(self) -> crate::flow_impl::core::body::Response {
        crate::flow_impl::core::IntoResponse::into_response((self, ()))
    }
}

#[cfg(all(all(all(), not(any())), not(any())))]
impl<R: crate::flow_impl::core::IntoResponse> crate::flow_impl::core::IntoResponse
    for (CsrfToken, R)
{
    fn into_response(self) -> crate::flow_impl::core::body::Response {
        let mut response = self.1.into_response();
        self.0.append_cookie(response.headers_mut());
        response
    }
}

#[cfg(all(all(all(), not(any())), not(any())))]
impl<R: crate::flow_impl::core::IntoResponse> crate::flow_impl::core::IntoResponse
    for (StatusCode, CsrfToken, R)
{
    fn into_response(self) -> crate::flow_impl::core::body::Response {
        let mut response = crate::flow_impl::core::IntoResponse::into_response((self.1, self.2));
        *response.status_mut() = self.0;
        response
    }
}
