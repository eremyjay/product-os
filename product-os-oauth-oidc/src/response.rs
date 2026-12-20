use oxide_auth::frontends::dev::{OAuthError, Url, WebResponse};
use oxide_auth::frontends::simple::endpoint::Error;
use product_os_routing::shared::{
    Body, HeaderMap, HeaderName, HeaderValue, IntoResponse, Response, StatusCode,
};
use std::borrow::Cow;

const CONTENT_TYPE: HeaderName = HeaderName::from_static("content-type");
const LOCATION: HeaderName = HeaderName::from_static("location");
const WWW_AUTHENTICATE: HeaderName = HeaderName::from_static("www-authenticate");

/// OAuth response type implementing `WebResponse` using product-os-routing types directly.
#[derive(Clone, Debug)]
pub struct OAuthResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: Option<String>,
}

impl Default for OAuthResponse {
    fn default() -> Self {
        let mut headers = HeaderMap::new();
        headers.insert("cache-control", HeaderValue::from_static("no-store"));
        headers.insert("pragma", HeaderValue::from_static("no-cache"));
        Self {
            status: StatusCode::OK,
            headers,
            body: None,
        }
    }
}

impl OAuthResponse {
    /// Returns the response body without consuming the response.
    ///
    /// This is useful to host integrations which call the OAuth server
    /// directly instead of routing the response through HTTP first.
    pub fn body_str(&self) -> Option<&str> {
        self.body.as_deref()
    }

    /// Return the response status for host integrations that serialize OAuth
    /// outcomes instead of returning the raw redirect response.
    pub fn status(&self) -> StatusCode {
        self.status
    }

    /// Return a response header value as text when present.
    pub fn header_str(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }

    /// Set the `ContentType` header on a response.
    pub fn content_type(mut self, content_type: &str) -> Result<Self, WebError> {
        let val = HeaderValue::try_from(content_type).map_err(|_| WebError::Encoding)?;
        self.headers.insert(CONTENT_TYPE.clone(), val);
        Ok(self)
    }

    /// Set the body for the response.
    pub fn body(mut self, body: &str) -> Self {
        self.body = Some(body.to_owned());
        self
    }
}

impl WebResponse for OAuthResponse {
    type Error = WebError;

    fn ok(&mut self) -> Result<(), Self::Error> {
        self.status = StatusCode::OK;
        Ok(())
    }

    fn redirect(&mut self, url: Url) -> Result<(), Self::Error> {
        self.status = StatusCode::FOUND;
        let val = HeaderValue::try_from(url.as_str()).map_err(|_| WebError::Encoding)?;
        self.headers.insert(LOCATION.clone(), val);
        Ok(())
    }

    fn client_error(&mut self) -> Result<(), Self::Error> {
        self.status = StatusCode::BAD_REQUEST;
        Ok(())
    }

    fn unauthorized(&mut self, kind: &str) -> Result<(), Self::Error> {
        self.status = StatusCode::UNAUTHORIZED;
        let val = HeaderValue::try_from(kind).map_err(|_| WebError::Encoding)?;
        self.headers.insert(WWW_AUTHENTICATE.clone(), val);
        Ok(())
    }

    fn body_text(&mut self, text: &str) -> Result<(), Self::Error> {
        self.body = Some(text.to_owned());
        self.headers
            .insert(CONTENT_TYPE.clone(), HeaderValue::from_static("text/plain"));
        Ok(())
    }

    fn body_json(&mut self, json: &str) -> Result<(), Self::Error> {
        self.body = Some(json.to_owned());
        self.headers.insert(
            CONTENT_TYPE.clone(),
            HeaderValue::from_static("application/json"),
        );
        Ok(())
    }
}

impl IntoResponse for OAuthResponse {
    fn into_response(self) -> Response {
        let mut resp = Response::new(Body::from(self.body.unwrap_or_default()));
        *resp.status_mut() = self.status;
        *resp.headers_mut() = self.headers;
        resp
    }
}

/// Error type for OAuth/OIDC operations.
#[derive(Debug)]
pub enum WebError {
    /// Errors occurring in Endpoint operations
    Endpoint(OAuthError),
    /// Header conversion error
    Header(String),
    /// Request encoding error
    Encoding,
    /// Request body could not be parsed as a form
    Form,
    /// Request query was absent or could not be parsed
    Query,
    /// Request body was absent or could not be parsed
    Body,
    /// The Authorization header was invalid
    Authorization,
    /// General internal server error
    InternalError(Option<String>),
    /// A transient remote dependency failure prevented OAuth processing.
    TemporarilyUnavailable,
}

impl std::fmt::Display for WebError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match *self {
            WebError::Endpoint(ref e) => write!(f, "Endpoint, {}", e),
            WebError::Header(ref e) => write!(f, "Couldn't set header, {}", e),
            WebError::Encoding => write!(f, "Error decoding request"),
            WebError::Form => write!(f, "Request is not a form"),
            WebError::Query => write!(f, "No query present"),
            WebError::Body => write!(f, "No body present"),
            WebError::Authorization => write!(f, "Request has invalid Authorization headers"),
            WebError::InternalError(None) => write!(f, "An internal server error occurred"),
            WebError::InternalError(Some(ref e)) => {
                write!(f, "An internal server error occurred: {}", e)
            }
            WebError::TemporarilyUnavailable => write!(f, "temporarily_unavailable"),
        }
    }
}

impl std::error::Error for WebError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match *self {
            WebError::Endpoint(ref e) => e.source(),
            _ => None,
        }
    }
}

pub(crate) fn oauth_error_status(error: &str) -> Option<StatusCode> {
    match error {
        "invalid_request"
        | "invalid_client"
        | "invalid_grant"
        | "unauthorized_client"
        | "unsupported_grant_type"
        | "invalid_scope"
        | "unsupported_response_type"
        | "access_denied"
        | "invalid_target" => Some(StatusCode::BAD_REQUEST),
        "temporarily_unavailable" => Some(StatusCode::SERVICE_UNAVAILABLE),
        "server_error" => Some(StatusCode::INTERNAL_SERVER_ERROR),
        _ => None,
    }
}

impl IntoResponse for WebError {
    fn into_response(self) -> Response {
        let body = self.to_string();
        let mut resp = Response::new(Body::from(body));
        *resp.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
        resp
    }
}

impl From<Error<OAuthRequest>> for WebError {
    fn from(e: Error<OAuthRequest>) -> Self {
        match e {
            Error::Web(e) => e,
            Error::OAuth(e) => e.into(),
        }
    }
}

impl From<OAuthError> for WebError {
    fn from(e: OAuthError) -> Self {
        WebError::Endpoint(e)
    }
}

/// OAuth request type.
///
/// Kept for API compatibility; not actively used in the current request flow.
#[derive(Clone, Debug, Default)]
pub struct OAuthRequest {
    auth: Option<String>,
    query: Option<oxide_auth::endpoint::NormalizedParameter>,
    body: Option<oxide_auth::endpoint::NormalizedParameter>,
}

impl OAuthRequest {
    /// Get the authorization header value.
    pub fn authorization_header(&self) -> Option<&str> {
        self.auth.as_deref()
    }

    /// Get the query parameters.
    pub fn query(&self) -> Option<&oxide_auth::endpoint::NormalizedParameter> {
        self.query.as_ref()
    }

    /// Get the body parameters.
    pub fn body(&self) -> Option<&oxide_auth::endpoint::NormalizedParameter> {
        self.body.as_ref()
    }
}

impl oxide_auth::endpoint::WebRequest for OAuthRequest {
    type Error = WebError;
    type Response = OAuthResponse;

    fn query(
        &mut self,
    ) -> Result<Cow<'_, dyn oxide_auth::endpoint::QueryParameter + 'static>, Self::Error> {
        match self.query {
            Some(ref params) => Ok(Cow::Borrowed(
                params as &dyn oxide_auth::endpoint::QueryParameter,
            )),
            None => Err(WebError::Query),
        }
    }

    fn urlbody(
        &mut self,
    ) -> Result<Cow<'_, dyn oxide_auth::endpoint::QueryParameter + 'static>, Self::Error> {
        match self.body {
            Some(ref params) => Ok(Cow::Borrowed(
                params as &dyn oxide_auth::endpoint::QueryParameter,
            )),
            None => Err(WebError::Body),
        }
    }

    fn authheader(&mut self) -> Result<Option<Cow<'_, str>>, Self::Error> {
        Ok(self.auth.as_deref().map(Cow::Borrowed))
    }
}

/// OAuth resource guard type.
///
/// Kept for API compatibility.
pub struct OAuthResource {
    auth: Option<String>,
}

impl OAuthResource {
    /// Get the authorization header value.
    pub fn authorization_header(&self) -> Option<&str> {
        self.auth.as_deref()
    }
}
