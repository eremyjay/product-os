//! Error handling example
//!
//! Run with: `cargo run --example error_handling --features all`

use product_os_routing::{ProductOSRouter, ProductOSRouterError, StatusCode};

async fn protected_route() -> Result<&'static str, (StatusCode, String)> {
    // Simulate authentication check
    let is_authenticated = false;

    if !is_authenticated {
        return Err((
            StatusCode::UNAUTHORIZED,
            "Authentication required".to_string(),
        ));
    }

    Ok("Protected content")
}

async fn admin_route() -> Result<&'static str, (StatusCode, String)> {
    // Simulate authorization check
    let is_admin = false;

    if !is_admin {
        return Err((StatusCode::FORBIDDEN, "Admin access required".to_string()));
    }

    Ok("Admin content")
}

async fn fallback_404() -> (StatusCode, &'static str) {
    (StatusCode::NOT_FOUND, "Page not found")
}

#[tokio::main]
async fn main() {
    let mut router = ProductOSRouter::new();

    // Add routes
    router.add_get("/protected", protected_route);
    router.add_get("/admin", admin_route);

    // Set fallback for 404s
    router.set_fallback_handler(fallback_404);

    let _app = router.get_router();

    println!("Router with error handling created:");
    println!("  GET /protected - Returns 401 if not authenticated");
    println!("  GET /admin - Returns 403 if not admin");
    println!("  * (fallback) - Returns 404 for unknown routes");

    // Example of using ProductOSRouterError
    let error = ProductOSRouterError::Authentication("Invalid token".to_string());
    let response = ProductOSRouterError::handle_error(&error);
    println!("\nExample error response status: {}", response.status());
}
