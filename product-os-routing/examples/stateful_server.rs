//! Stateful server example
//!
//! Run with: `cargo run --example stateful_server --features all`

use product_os_routing::{shared::State, ProductOSRouter};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct AppState {
    counter: Arc<Mutex<u32>>,
}

async fn get_counter(State(state): State<AppState>) -> String {
    let count = state.counter.lock().unwrap();
    format!("Counter: {}", *count)
}

async fn increment_counter(State(state): State<AppState>) -> String {
    let mut count = state.counter.lock().unwrap();
    *count += 1;
    format!("Counter incremented to: {}", *count)
}

async fn reset_counter(State(state): State<AppState>) -> String {
    let mut count = state.counter.lock().unwrap();
    *count = 0;
    "Counter reset to 0".to_string()
}

#[tokio::main]
async fn main() {
    // Create shared state
    let state = AppState {
        counter: Arc::new(Mutex::new(0)),
    };

    // Create router with state
    let mut router = ProductOSRouter::new_with_state(state);

    // Add stateful routes
    router.add_get("/", get_counter);
    router.add_post("/increment", increment_counter);
    router.add_post("/reset", reset_counter);

    // Get the selected backend router
    let _app = router.get_router();

    println!("Stateful router created with routes:");
    println!("  GET  / - Get counter value");
    println!("  POST /increment - Increment counter");
    println!("  POST /reset - Reset counter");
}
