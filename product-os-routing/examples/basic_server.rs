//! Basic HTTP server example
//!
//! Run with: `cargo run --release --example basic_server`

use product_os_routing::{shared::Json, ProductOSRouter};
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

    // Finalize the router as a Tower service.
    let _app = router.into_service();

    println!("Router created with routes:");
    println!("  GET  /");
    println!("  GET  /json");
    println!("  POST /echo");
}
