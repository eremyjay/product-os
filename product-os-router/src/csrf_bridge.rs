//! Adapt Pathway service CSRF tokens to the portable registration contracts.
use crate::{shared, CsrfToken};
use product_os_http::StatusCode;

impl<S: Sync> shared::FromRequestParts<S> for CsrfToken {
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

impl shared::IntoResponse for CsrfToken {
    fn into_response(self) -> shared::Response {
        let mut response = shared::Response::new(shared::Body::empty());
        self.append_cookie(response.headers_mut());
        response
    }
}

impl<R: shared::IntoResponse> shared::IntoResponse for (CsrfToken, R) {
    fn into_response(self) -> shared::Response {
        let mut response = self.1.into_response();
        self.0.append_cookie(response.headers_mut());
        response
    }
}

impl<R: shared::IntoResponse> shared::IntoResponse for (StatusCode, CsrfToken, R) {
    fn into_response(self) -> shared::Response {
        let mut response = shared::IntoResponse::into_response((self.1, self.2));
        *response.status_mut() = self.0;
        response
    }
}
