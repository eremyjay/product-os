//! Middleware and default headers example
//!
//! Run with: `cargo run --example middleware_demo --features all`

use product_os_routing::ProductOSRouter;

async fn hello() -> &'static str {
    "Hello with default headers!"
}

async fn json_response() -> &'static str {
    "This will have custom headers"
}

#[tokio::main]
async fn main() {
    let mut router = ProductOSRouter::new();

    // Add default headers to all responses
    router.add_default_header_no_state("X-Custom-Header", "MyValue");
    router.add_default_header_no_state("X-API-Version", "1.0");

    // Add routes
    router.add_get("/", hello);
    router.add_get("/json", json_response);

    let _app = router.get_router();

    println!("Router with default headers created:");
    println!("  All responses will include:");
    println!("    X-Custom-Header: MyValue");
    println!("    X-API-Version: 1.0");
}
