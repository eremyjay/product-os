//! Path parameters and query parameters example
//!
//! Run with: `cargo run --example parameters --features all`

use product_os_routing::{
    shared::{Path, Query},
    ProductOSRouter,
};
use serde::Deserialize;
use std::collections::HashMap;

// Path parameter example
async fn get_user(Path(id): Path<u32>) -> String {
    format!("User ID: {}", id)
}

// Multiple path parameters
async fn get_user_post(Path((user_id, post_id)): Path<(u32, u32)>) -> String {
    format!("User {} - Post {}", user_id, post_id)
}

// Query parameters
#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    limit: Option<u32>,
}

async fn search(Query(params): Query<SearchQuery>) -> String {
    let limit = params.limit.unwrap_or(10);
    format!("Searching for '{}' with limit {}", params.q, limit)
}

// Dynamic query parameters
async fn flexible_query(Query(params): Query<HashMap<String, String>>) -> String {
    format!("Query parameters: {:?}", params)
}

#[tokio::main]
async fn main() {
    let mut router = ProductOSRouter::new();

    // Routes with path parameters (Express-style syntax)
    router.add_get("/users/:id", get_user);
    router.add_get("/users/:user_id/posts/:post_id", get_user_post);

    // Routes with query parameters
    router.add_get("/search", search);
    router.add_get("/query", flexible_query);

    let _app = router.get_router();

    println!("Router with parameters created:");
    println!("  GET /users/:id");
    println!("  GET /users/:user_id/posts/:post_id");
    println!("  GET /search?q=<term>&limit=<n>");
    println!("  GET /query?<any>=<params>");
}
