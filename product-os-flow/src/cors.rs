//! Shared permissive CORS policy used by both router backends.

use tower_http::cors::{Any, CorsLayer};

/// Returns the fixed wildcard policy exposed by Product OS's CORS helpers.
/// Credentials are deliberately disabled: wildcard origins cannot be combined
/// safely with credentialed browser requests.
pub(crate) fn permissive_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any)
}
