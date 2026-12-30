//! Basic HTTP server example
//!
//! Run with: `cargo run --release --example basic_server`

use product_os_router::{
    pathway::{RequestContext, Service},
    shared::{Body, Json, Request},
    ProductOSRouter,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Greeting {
    message: String,
}

async fn hello_world() -> &'static str {
    "Hello, World!"
}

async fn json_response() -> Json<Greeting> {
    Json(Greeting {
        message: "Hello from JSON!".to_string(),
    })
}

async fn echo(body: String) -> String {
    format!("You sent: {}", body)
}

#[tokio::main]
async fn main() {
    // Create a new router
    let mut router = ProductOSRouter::new();

    // Add routes
    router.add_get("/", hello_world);
    router.add_get("/json", json_response);
    router.add_post("/echo", echo);

    let mut request = Request::new(Body::empty());
    *request.uri_mut() = "/".parse().unwrap();
    let response = router
        .execute(request, &RequestContext::new())
        .await
        .unwrap();
    assert!(response.status().is_success());

    println!("Router created with routes:");
    println!("  GET  /");
    println!("  GET  /json");
    println!("  POST /echo");
}
