//! Server with Shared State Example
//!
//! This example demonstrates how to use shared state across handlers.

use parking_lot::Mutex;
use product_os_async_executor::TokioExecutor;
use product_os_server::backend::ServerConfig;
use product_os_server::backend::{Extension, Json, ProductOSServer, StatusCode};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone)]
struct AppState {
    counter: Arc<Mutex<i32>>,
    message: Arc<Mutex<String>>,
}

#[derive(Serialize, Deserialize)]
struct CounterResponse {
    count: i32,
}

#[derive(Serialize, Deserialize)]
struct MessageRequest {
    message: String,
}

#[derive(Serialize, Deserialize)]
struct MessageResponse {
    message: String,
}

async fn get_counter(
    Extension(state): Extension<AppState>,
) -> Result<Json<CounterResponse>, StatusCode> {
    let count = *state.counter.lock();
    Ok(Json(CounterResponse { count }))
}

async fn increment_counter(
    Extension(state): Extension<AppState>,
) -> Result<Json<CounterResponse>, StatusCode> {
    let mut counter = state.counter.lock();
    *counter += 1;
    Ok(Json(CounterResponse { count: *counter }))
}

async fn set_message(
    Extension(state): Extension<AppState>,
    Json(req): Json<MessageRequest>,
) -> Result<StatusCode, StatusCode> {
    let mut message = state.message.lock();
    *message = req.message;
    Ok(StatusCode::OK)
}

async fn get_message(
    Extension(state): Extension<AppState>,
) -> Result<Json<MessageResponse>, StatusCode> {
    let message = state.message.lock().clone();
    Ok(Json(MessageResponse { message }))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize tracing
    tracing_subscriber::fmt::init();

    // Create shared state
    let state = AppState {
        counter: Arc::new(Mutex::new(0)),
        message: Arc::new(Mutex::new("Hello, World!".to_string())),
    };

    // Create configuration
    let mut config = ServerConfig::new();
    config.network.port = 3000;

    println!("Creating stateful server...");

    // Create server with state
    let mut server: ProductOSServer<AppState, TokioExecutor, _> =
        ProductOSServer::new_with_state_with_config(config, state);

    // Add routes
    server.get_router().add_backend_get("/counter", get_counter);
    server
        .get_router()
        .add_backend_post("/counter/increment", increment_counter);
    server.get_router().add_backend_get("/message", get_message);
    server
        .get_router()
        .add_backend_post("/message", set_message);

    println!("Server listening on http://localhost:3000");
    println!("Try:");
    println!("  curl http://localhost:3000/counter");
    println!("  curl -X POST http://localhost:3000/counter/increment");
    println!("  curl http://localhost:3000/message");
    println!("  curl -X POST -H 'Content-Type: application/json' -d '{{\"message\":\"New message\"}}' http://localhost:3000/message");

    // Start server
    server
        .start(false)
        .await
        .map_err(|e| format!("Server error: {}", e))?;

    // Keep the main thread alive
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
    }
}
