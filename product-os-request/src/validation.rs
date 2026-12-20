//! Shared request validation and header precedence.

use alloc::format;
use alloc::string::ToString;
use product_os_http::{header, HeaderMap, HeaderName, HeaderValue, Request, Uri};
use product_os_http_body::BodyBytes;

use crate::{InvalidRequestError, ProductOSRequest, ProductOSRequestError};

fn sensitive_name(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "authorization" | "proxy-authorization" | "cookie" | "set-cookie"
    )
}

pub(crate) fn mark_credentials(headers: &mut HeaderMap) {
    for (name, value) in headers.iter_mut() {
        if sensitive_name(name) {
            value.set_sensitive(true);
        }
    }
}

pub(crate) fn redirect_header_allowed(name: &HeaderName, value: &HeaderValue) -> bool {
    !value.is_sensitive()
        && matches!(
            name.as_str(),
            "accept"
                | "accept-encoding"
                | "accept-language"
                | "user-agent"
                | "content-type"
                | "content-length"
                | "content-encoding"
                | "content-language"
        )
}

fn append_header(
    headers: &mut HeaderMap,
    name: &str,
    value: &str,
    sensitive: bool,
) -> Result<(), ProductOSRequestError> {
    let name = HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| ProductOSRequestError::InvalidRequest(InvalidRequestError::HeaderName))?;
    let mut value = HeaderValue::from_bytes(value.as_bytes())
        .map_err(|_| ProductOSRequestError::InvalidRequest(InvalidRequestError::HeaderValue))?;
    value.set_sensitive(sensitive || sensitive_name(&name));
    headers.append(name, value);
    Ok(())
}

fn valid_bearer(token: &str) -> bool {
    let unpadded = token.trim_end_matches('=');
    !unpadded.is_empty()
        && unpadded
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b))
}

pub(crate) fn build(
    request: ProductOSRequest<BodyBytes>,
) -> Result<Request<BodyBytes>, ProductOSRequestError> {
    let uri: Uri = request
        .url_with_query()
        .parse()
        .map_err(|_| ProductOSRequestError::InvalidUri("invalid request URL".into()))?;
    if !matches!(uri.scheme_str(), Some("http") | Some("https"))
        || !uri
            .authority()
            .is_some_and(|a| !a.host().is_empty() && !a.as_str().contains('@'))
    {
        return Err(ProductOSRequestError::InvalidUri(
            "absolute HTTP(S) URL with a host and no user information required".into(),
        ));
    }
    let parsed = url::Url::parse(&uri.to_string())
        .map_err(|_| ProductOSRequestError::InvalidUri("invalid request URL".into()))?;
    if parsed.path() != uri.path() || parsed.query() != uri.query() {
        return Err(ProductOSRequestError::InvalidUri(
            "request URL path or query would be normalized".into(),
        ));
    }
    let mut headers = HeaderMap::new();
    for (name, value) in &request.headers {
        append_header(
            &mut headers,
            name,
            value,
            request
                .sensitive_headers
                .contains(&name.to_ascii_lowercase()),
        )?;
    }
    for (name, value, sensitive) in request.header_pairs() {
        append_header(&mut headers, name, value, *sensitive)?;
    }
    // Explicit bearer authentication overrides any Authorization header.
    if let Some(token) = &request.bearer_auth {
        if !valid_bearer(token) {
            return Err(ProductOSRequestError::InvalidRequest(
                InvalidRequestError::BearerCredential,
            ));
        }
        let mut value = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| {
            ProductOSRequestError::InvalidRequest(InvalidRequestError::BearerCredential)
        })?;
        value.set_sensitive(true);
        headers.insert(header::AUTHORIZATION, value);
    }
    let mut result = Request::new(request.body.unwrap_or_else(BodyBytes::empty));
    *result.method_mut() = request.method.to_http_method();
    *result.uri_mut() = uri;
    *result.headers_mut() = headers;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Method;

    #[test]
    fn sensitivity_survives_construction() {
        let mut request = ProductOSRequest::new(Method::GET, "https://example.test/");
        request.add_header("Authorization", "Bearer old", false);
        request.add_header("X-Private", "private", true);
        request.append_header("X-Private", "other", true);
        request.append_header("Cookie", "session=private", false);
        request.bearer_auth("new-token".into());
        let request = build(request).unwrap();
        let headers = request.headers();
        assert_eq!(headers[header::AUTHORIZATION], "Bearer new-token");
        assert!(headers[header::AUTHORIZATION].is_sensitive());
        assert!(headers[header::COOKIE].is_sensitive());
        assert_eq!(headers.get_all("x-private").iter().count(), 2);
        assert!(headers
            .get_all("x-private")
            .iter()
            .all(HeaderValue::is_sensitive));
        assert!(!redirect_header_allowed(
            &header::AUTHORIZATION,
            &headers[header::AUTHORIZATION]
        ));
    }
}
