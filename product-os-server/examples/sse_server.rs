//! Server-Sent Events (SSE) Example
//!
//! This example demonstrates how to implement Server-Sent Events for real-time updates.

use product_os_server::backend::ProductOSServer;

use product_os_async_executor::TokioExecutor;
use product_os_server::backend::ServerConfig;
#[cfg(not(feature = "sse"))]
use product_os_server::backend::{Body, Response, StatusCode};

#[cfg(feature = "sse")]
use futures::stream::{self, Stream};
#[cfg(feature = "sse")]
use futures::StreamExt as _;
#[cfg(feature = "sse")]
use product_os_server::backend::{Event, KeepAlive, Sse};
#[cfg(feature = "sse")]
use std::convert::Infallible;

#[cfg(feature = "sse")]
async fn sse_handler() -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    // A `Stream` that repeats an event every second
    let stream = stream::repeat_with(|| Event::default().data("Server time update"))
        .map(Ok)
        .take(100); // Limit to 100 events

    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[cfg(feature = "sse")]
async fn sse_counter_handler() -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    // Stream that sends incrementing counter values
    let stream = futures::stream::iter(0..100).map(|count| {
        Ok(Event::default()
            .event("counter")
            .data(format!("Count: {}", count)))
    });

    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[cfg(feature = "sse")]
async fn sse_json_handler() -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    use serde_json::json;

    // Stream that sends JSON data
    let stream = futures::stream::iter(0..50).map(|i| {
        let data = json!({
            "value": i,
            "status": "active"
        });
        Ok(Event::default().event("update").data(data.to_string()))
    });

    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[cfg(not(feature = "sse"))]
async fn fallback_handler() -> Result<Response<Body>, StatusCode> {
    Ok(Response::builder()
        .status(StatusCode::NOT_IMPLEMENTED)
        .body(Body::from("SSE feature not enabled"))
        .unwrap())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize tracing
    tracing_subscriber::fmt::init();

    // Create configuration
    let mut config = ServerConfig::new();
    config.network.port = 3000;

    println!("Creating SSE server...");

    // Create server
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    #[cfg(feature = "sse")]
    {
        // Add SSE routes
        server
            .get_router()
            .add_backend_sse_handler("/sse", sse_handler);
        server
            .get_router()
            .add_backend_sse_handler("/sse/counter", sse_counter_handler);
        server
            .get_router()
            .add_backend_sse_handler("/sse/json", sse_json_handler);

        println!("SSE Server listening on http://localhost:3000");
        println!("Try:");
        println!("  curl http://localhost:3000/sse");
        println!("  curl http://localhost:3000/sse/counter");
        println!("  curl http://localhost:3000/sse/json");
        println!("");
        println!("Or open in browser and check Network tab for EventStream");
    }

    #[cfg(not(feature = "sse"))]
    {
        server.get_router().add_backend_get("/", fallback_handler);
        println!("SSE feature not enabled. Rebuild with --features sse");
    }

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
