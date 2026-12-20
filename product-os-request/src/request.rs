//! HTTP request builder and types
//!
//! This module provides the `ProductOSRequest` type for building HTTP requests.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::string::ToString;
use alloc::vec::Vec;

use crate::method::Method;
#[cfg(feature = "request_std")]
use product_os_http::Request;
#[cfg(feature = "request_std")]
use product_os_http_body::BodyBytes;

/// HTTP request builder
///
/// Supports method, URL, query params, headers, and body.
#[cfg(any(feature = "request", feature = "request_std"))]
pub struct ProductOSRequest<DReq: product_os_http_body::Body> {
    /// Absolute request URL, optionally containing an already encoded query.
    pub url: String,
    /// HTTP method to execute.
    pub method: Method,
    /// Query parameters to append to the URL.
    pub query: BTreeMap<String, String>,
    // Additional pairs preserve insertion order and allow repeated keys.
    query_pairs: Vec<(String, String)>,
    header_pairs: Vec<(String, String, bool)>,
    /// Request headers keyed by header name.
    pub headers: BTreeMap<String, String>,
    /// Optional request body payload.
    pub body: Option<DReq>,
    /// Optional bearer token for the `Authorization: Bearer ...` header.
    pub bearer_auth: Option<String>,
    // Header names explicitly marked sensitive by the builder or HTTP request.
    pub(crate) sensitive_headers: BTreeSet<String>,
}

#[cfg(any(feature = "request", feature = "request_std"))]
impl<DReq: product_os_http_body::Body> ProductOSRequest<DReq> {
    /// Create a new request with method and URL
    pub fn new(method: Method, url: &str) -> Self {
        Self {
            url: url.to_string(),
            method,
            query: BTreeMap::new(),
            query_pairs: Vec::new(),
            header_pairs: Vec::new(),
            headers: BTreeMap::new(),
            body: None,
            bearer_auth: None,
            sensitive_headers: BTreeSet::new(),
        }
    }

    /// Replace a header, matching its name case-insensitively.
    pub fn add_header(&mut self, name: &str, value: &str, is_sensitive: bool) {
        self.headers
            .retain(|key, _| !key.eq_ignore_ascii_case(name));
        self.header_pairs
            .retain(|(key, _, _)| !key.eq_ignore_ascii_case(name));
        self.sensitive_headers.remove(&name.to_ascii_lowercase());
        if is_sensitive {
            self.sensitive_headers.insert(name.to_ascii_lowercase());
        }
        self.headers.insert(name.to_string(), value.to_string());
    }

    /// Append a header value, including when the name is already present.
    pub fn append_header(&mut self, name: &str, value: &str, is_sensitive: bool) {
        self.header_pairs
            .push((name.to_string(), value.to_string(), is_sensitive));
    }

    #[cfg(feature = "std_hyper")]
    pub(crate) fn header_pairs(&self) -> &[(String, String, bool)] {
        &self.header_pairs
    }

    /// Add multiple headers.
    ///
    pub fn add_headers(&mut self, headers: BTreeMap<String, String>, is_sensitive: bool) {
        for (name, value) in headers {
            self.add_header(name.as_str(), value.as_str(), is_sensitive);
        }
    }

    /// Add a query parameter
    pub fn add_param(&mut self, key: String, value: String) {
        self.query.insert(key, value);
    }

    /// Append a query pair, allowing multiple values for the same key.
    /// Pairs are appended after the existing URL query and map parameters.
    pub fn append_param(&mut self, key: String, value: String) {
        self.query_pairs.push((key, value));
    }

    #[cfg(feature = "std_hyper")]
    pub(crate) fn url_with_query(&self) -> String {
        crate::encode::append_query(
            &self.url,
            self.query
                .iter()
                .chain(self.query_pairs.iter().map(|(k, v)| (k, v)))
                .map(|(k, v)| (k.as_str(), v.as_str())),
        )
    }

    /// Merge map parameters into the existing query parameters.
    pub fn add_params(&mut self, params: BTreeMap<String, String>) {
        for (k, v) in params {
            self.query.insert(k, v);
        }
    }

    /// Replace map parameters and clear appended pairs.
    pub fn set_query(&mut self, params: BTreeMap<String, String>) {
        self.query = params;
        self.query_pairs.clear();
    }

    /// Set the request body
    pub fn set_body(&mut self, data: DReq) {
        self.body = Some(data);
    }

    /// Take the body from the request
    pub fn into_body(self) -> Option<DReq> {
        self.body
    }

    /// Set bearer token for Authorization header
    pub fn bearer_auth(&mut self, token: String) {
        self.bearer_auth = Some(token);
    }
}

#[cfg(feature = "request_std")]
impl ProductOSRequest<BodyBytes> {
    /// Serialize a JSON body atomically. Failure leaves the request unchanged.
    #[cfg(all(feature = "json", feature = "std_hyper"))]
    pub fn try_set_json<T: serde::Serialize + ?Sized>(
        &mut self,
        value: &T,
    ) -> Result<(), crate::ProductOSRequestError> {
        let encoded = serde_json::to_vec(value).map_err(|_| {
            crate::ProductOSRequestError::Serialization(crate::SerializationError::Json)
        })?;
        self.body = Some(BodyBytes::new(bytes::Bytes::from(encoded)));
        self.add_header("content-type", "application/json", false);
        Ok(())
    }

    /// Set an already URL-encoded form body verbatim and its content type.
    /// The caller is responsible for encoding the supplied text.
    #[cfg(feature = "form")]
    pub fn set_form_encoded(&mut self, form: &str) {
        self.body = Some(BodyBytes::from(form.to_string()));
        self.headers
            .retain(|name, _| !name.eq_ignore_ascii_case("content-type"));
        self.header_pairs
            .retain(|(name, _, _)| !name.eq_ignore_ascii_case("content-type"));
        self.sensitive_headers.remove("content-type");
        self.add_header("content-type", "application/x-www-form-urlencoded", false);
    }

    /// Serialize a map, struct or sequence of key/value pairs as a form body.
    /// Sequences support repeated keys. On error the request is unchanged.
    #[cfg(feature = "form")]
    pub fn try_set_form<T: serde::Serialize + ?Sized>(
        &mut self,
        form: &T,
    ) -> Result<(), crate::FormEncodingError> {
        let encoded = serde_urlencoded::to_string(form)?;
        self.set_form_encoded(&encoded);
        Ok(())
    }

    /// Convert an HTTP request to the high-level representation.
    /// This conversion can lose custom methods, repeated or non-text headers,
    /// versions and extensions. Use `request_raw` to preserve them.
    pub fn from_request(r: Request<BodyBytes>) -> Self {
        let (parts, body) = r.into_parts();
        let url = parts.uri.to_string();
        let method = crate::method::Method::from_http_method(&parts.method);
        // The URL already contains its original, encoded query.
        let query = BTreeMap::new();
        let mut headers = BTreeMap::new();
        #[allow(unused_mut)]
        let mut sensitive_headers = BTreeSet::new();
        for (name, value) in parts.headers.iter() {
            #[cfg(feature = "request_std")]
            if value.is_sensitive() {
                sensitive_headers.insert(name.to_string());
            }
            if let Ok(v) = value.to_str() {
                headers.insert(name.to_string(), v.to_string());
            }
        }
        let bearer_auth = parts
            .headers
            .get(product_os_http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .filter(|s| s.starts_with("Bearer "))
            .map(|s| s.trim_start_matches("Bearer ").to_string());
        let body = Some(body);
        Self {
            url,
            method,
            query,
            query_pairs: Vec::new(),
            header_pairs: Vec::new(),
            headers,
            body,
            bearer_auth,
            sensitive_headers,
        }
    }
}
