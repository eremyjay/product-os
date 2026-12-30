//! CORS configuration for Pathway and Tower service profiles.

#[cfg(feature = "tower-cors")]
use tower_http::cors::{Any, CorsLayer};

/// Return Tower's permissive CORS policy for compatibility routes.
#[cfg(feature = "tower-cors")]
pub(crate) fn permissive_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any)
}

#[cfg(feature = "cors")]
use pin_project::pin_project;
#[cfg(feature = "cors")]
use product_os_http::{header::VARY, HeaderValue, Method, Request, Response, StatusCode};
#[cfg(feature = "cors")]
use product_os_http_body::BodyBytes;
#[cfg(feature = "cors")]
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

/// Allowed origins, methods, headers, and credentials for a [`CorsWrapper`].
#[cfg(feature = "cors")]
#[derive(Clone, Debug)]
pub struct CorsConfig {
    allow_any_origin: bool,
    allowed_origins: Vec<String>,
    allowed_methods: Option<Vec<String>>,
    allowed_headers: Option<Vec<String>>,
    exposed_headers: Vec<String>,
    credentials: bool,
    max_age_seconds: Option<u32>,
}

#[cfg(feature = "cors")]
impl Default for CorsConfig {
    fn default() -> Self {
        Self {
            allow_any_origin: true,
            allowed_origins: Vec::new(),
            allowed_methods: None,
            allowed_headers: None,
            exposed_headers: Vec::new(),
            credentials: false,
            max_age_seconds: Some(600),
        }
    }
}

#[cfg(feature = "cors")]
impl CorsConfig {
    /// Create the permissive default policy: any origin, method, and header,
    /// without credentials.
    pub fn new() -> Self {
        Self::default()
    }

    /// Allow any origin. Credentials remain disabled for wildcard origins.
    pub fn allow_any_origin(mut self) -> Self {
        self.allow_any_origin = true;
        self.allowed_origins.clear();
        self
    }

    /// Allow one specific origin. Calling this disables wildcard origins.
    pub fn allow_origin(mut self, origin: impl Into<String>) -> Self {
        self.allow_any_origin = false;
        self.allowed_origins.push(origin.into());
        self
    }

    /// Replace the allowed origin list. An empty list denies all origins.
    pub fn allow_origins<I, T>(mut self, origins: I) -> Self
    where
        I: IntoIterator<Item = T>,
        T: Into<String>,
    {
        self.allow_any_origin = false;
        self.allowed_origins = origins.into_iter().map(Into::into).collect();
        self
    }

    /// Restrict preflight requests to the supplied methods.
    pub fn allow_methods<I, T>(mut self, methods: I) -> Self
    where
        I: IntoIterator<Item = T>,
        T: Into<String>,
    {
        self.allowed_methods = Some(methods.into_iter().map(Into::into).collect());
        self
    }

    /// Restrict preflight requests to the supplied request headers.
    pub fn allow_headers<I, T>(mut self, headers: I) -> Self
    where
        I: IntoIterator<Item = T>,
        T: Into<String>,
    {
        self.allowed_headers = Some(headers.into_iter().map(Into::into).collect());
        self
    }

    /// Expose response headers to browser scripts.
    pub fn expose_headers<I, T>(mut self, headers: I) -> Self
    where
        I: IntoIterator<Item = T>,
        T: Into<String>,
    {
        self.exposed_headers = headers.into_iter().map(Into::into).collect();
        self
    }

    /// Allow browser credentials for explicitly allowed origins.
    pub fn allow_credentials(mut self, allow: bool) -> Self {
        self.credentials = allow;
        self
    }

    /// Set the preflight response cache duration in seconds.
    pub fn max_age_seconds(mut self, seconds: Option<u32>) -> Self {
        self.max_age_seconds = seconds;
        self
    }

    fn response_origin(&self, request_origin: &str) -> Option<String> {
        if self.allow_any_origin && !self.credentials {
            Some("*".to_owned())
        } else if self
            .allowed_origins
            .iter()
            .any(|origin| origin == request_origin)
        {
            Some(request_origin.to_owned())
        } else {
            None
        }
    }
}

/// Pathway wrapper that applies a configurable CORS policy.
#[cfg(feature = "cors")]
#[derive(Clone, Debug)]
pub struct CorsWrapper {
    config: CorsConfig,
}

#[cfg(feature = "cors")]
impl CorsWrapper {
    /// Build a wrapper with the supplied CORS policy.
    pub fn new(config: CorsConfig) -> Self {
        Self { config }
    }
}

#[cfg(feature = "cors")]
impl Default for CorsWrapper {
    fn default() -> Self {
        Self::new(CorsConfig::default())
    }
}

#[cfg(feature = "cors")]
impl<S> product_os_pathway::ServiceWrapper<S> for CorsWrapper {
    type Service = CorsService<S>;

    fn wrap(&self, inner: S) -> Self::Service {
        CorsService {
            inner,
            config: self.config.clone(),
        }
    }
}

/// Service produced by [`CorsWrapper`].
#[cfg(feature = "cors")]
#[derive(Clone, Debug)]
pub struct CorsService<S> {
    inner: S,
    config: CorsConfig,
}

#[cfg(feature = "cors")]
#[pin_project]
/// Future returned by [`CorsService`].
pub struct CorsFuture<F> {
    #[pin]
    inner: Option<F>,
    immediate: Option<Response<BodyBytes>>,
    origin: Option<String>,
    credentials: bool,
    exposed_headers: Vec<String>,
}

#[cfg(feature = "cors")]
impl<F, E> Future for CorsFuture<F>
where
    F: Future<Output = Result<Response<BodyBytes>, E>>,
{
    type Output = Result<Response<BodyBytes>, E>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        if let Some(response) = this.immediate.take() {
            return Poll::Ready(Ok(response));
        }
        let Some(inner) = this.inner.as_pin_mut() else {
            panic!("CORS future polled after completion");
        };
        match inner.poll(cx) {
            Poll::Ready(Ok(mut response)) => {
                if let Some(origin) = this.origin.as_deref() {
                    add_origin_headers(
                        &mut response,
                        origin,
                        *this.credentials,
                        this.exposed_headers,
                    );
                }
                Poll::Ready(Ok(response))
            }
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Pending => Poll::Pending,
        }
    }
}

#[cfg(feature = "cors")]
impl<S> product_os_pathway::Service<Request<BodyBytes>> for CorsService<S>
where
    S: product_os_pathway::Service<Request<BodyBytes>, Response = Response<BodyBytes>>,
    for<'a> S::Future<'a>: Send,
{
    type Response = Response<BodyBytes>;
    type Error = S::Error;
    type Future<'a>
        = CorsFuture<S::Future<'a>>
    where
        Self: 'a,
        Request<BodyBytes>: 'a;

    fn execute<'a>(
        &'a self,
        request: Request<BodyBytes>,
        context: &'a product_os_pathway::RequestContext,
    ) -> Self::Future<'a>
    where
        Request<BodyBytes>: 'a,
    {
        let origin = request
            .headers()
            .get("origin")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let allowed_origin = origin
            .as_deref()
            .and_then(|origin| self.config.response_origin(origin));
        let preflight_method = request
            .headers()
            .get("access-control-request-method")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);

        if request.method() == Method::OPTIONS && origin.is_some() && preflight_method.is_some() {
            let response = preflight_response(
                &self.config,
                allowed_origin.as_deref(),
                preflight_method.as_deref().unwrap_or_default(),
                request
                    .headers()
                    .get("access-control-request-headers")
                    .and_then(|value| value.to_str().ok()),
            );
            return CorsFuture {
                inner: None,
                immediate: Some(response),
                origin: None,
                credentials: self.config.credentials,
                exposed_headers: Vec::new(),
            };
        }

        CorsFuture {
            inner: Some(self.inner.execute(request, context)),
            immediate: None,
            origin: allowed_origin,
            credentials: self.config.credentials,
            exposed_headers: self.config.exposed_headers.clone(),
        }
    }
}

#[cfg(feature = "cors")]
fn preflight_response(
    config: &CorsConfig,
    origin: Option<&str>,
    method: &str,
    requested_headers: Option<&str>,
) -> Response<BodyBytes> {
    let mut response = Response::new(BodyBytes::empty());
    *response.status_mut() = if origin.is_some()
        && method_allowed(config, method)
        && requested_headers_allowed(config, requested_headers)
    {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::FORBIDDEN
    };
    append_vary(response.headers_mut(), "Origin");
    append_vary(response.headers_mut(), "Access-Control-Request-Method");
    append_vary(response.headers_mut(), "Access-Control-Request-Headers");

    if response.status() != StatusCode::NO_CONTENT {
        return response;
    }
    let origin = origin.expect("allowed preflight has an origin");
    let allow_origin = config
        .response_origin(origin)
        .unwrap_or_else(|| origin.to_owned());
    response.headers_mut().insert(
        "access-control-allow-origin",
        HeaderValue::from_str(&allow_origin).expect("validated request origin is a header value"),
    );
    let allow_method = if config.allowed_methods.is_some() {
        config
            .allowed_methods
            .as_ref()
            .expect("checked configured methods")
            .join(", ")
    } else {
        method.to_owned()
    };
    if let Ok(value) = HeaderValue::from_str(&allow_method) {
        response
            .headers_mut()
            .insert("access-control-allow-methods", value);
    }
    if let Some(requested_headers) = requested_headers {
        let allow_headers = if config.allowed_headers.is_some() {
            requested_headers
                .split(',')
                .map(str::trim)
                .filter(|requested| {
                    config.allowed_headers.as_ref().is_some_and(|allowed| {
                        allowed
                            .iter()
                            .any(|header| header.eq_ignore_ascii_case(requested))
                    })
                })
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            requested_headers.to_owned()
        };
        if let Ok(value) = HeaderValue::from_str(&allow_headers) {
            response
                .headers_mut()
                .insert("access-control-allow-headers", value);
        }
    }
    if config.credentials {
        response.headers_mut().insert(
            "access-control-allow-credentials",
            HeaderValue::from_static("true"),
        );
    }
    if let Some(seconds) = config.max_age_seconds {
        if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
            response
                .headers_mut()
                .insert("access-control-max-age", value);
        }
    }
    response
}

#[cfg(feature = "cors")]
fn method_allowed(config: &CorsConfig, method: &str) -> bool {
    config.allowed_methods.as_ref().map_or(true, |allowed| {
        allowed
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(method))
    })
}

#[cfg(feature = "cors")]
fn requested_headers_allowed(config: &CorsConfig, requested: Option<&str>) -> bool {
    let Some(allowed) = &config.allowed_headers else {
        return true;
    };
    requested.is_none_or(|requested| {
        requested.split(',').map(str::trim).all(|header| {
            allowed
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(header))
        })
    })
}

#[cfg(feature = "cors")]
fn add_origin_headers(
    response: &mut Response<BodyBytes>,
    origin: &str,
    credentials: bool,
    exposed_headers: &[String],
) {
    if let Ok(value) = HeaderValue::from_str(origin) {
        response
            .headers_mut()
            .insert("access-control-allow-origin", value);
        append_vary(response.headers_mut(), "Origin");
    }
    if credentials {
        response.headers_mut().insert(
            "access-control-allow-credentials",
            HeaderValue::from_static("true"),
        );
    }
    if !exposed_headers.is_empty() {
        let value = exposed_headers.join(", ");
        if let Ok(value) = HeaderValue::from_str(&value) {
            response
                .headers_mut()
                .insert("access-control-expose-headers", value);
        }
    }
}

#[cfg(feature = "cors")]
fn append_vary(headers: &mut product_os_http::HeaderMap, name: &str) {
    let has_name = headers.get_all(VARY).iter().any(|value| {
        value.to_str().ok().is_some_and(|value| {
            value
                .split(',')
                .any(|existing| existing.trim().eq_ignore_ascii_case(name))
        })
    });
    if !has_name {
        if let Ok(value) = HeaderValue::from_str(name) {
            headers.append(VARY, value);
        }
    }
}
