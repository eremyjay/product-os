//! WebSocket echo server. Enable `ws` and select either framework in Cargo.

use product_os_async_executor::TokioExecutor;
#[cfg(not(feature = "ws"))]
use product_os_server::backend::{Body, Response, StatusCode};
#[cfg(feature = "ws")]
use product_os_server::backend::{IntoResponse, Message, WebSocket, WebSocketUpgrade};
use product_os_server::backend::{ProductOSServer, ServerConfig};

#[cfg(feature = "ws")]
async fn websocket_handler(upgrade: WebSocketUpgrade) -> impl IntoResponse {
    upgrade.on_upgrade(echo_socket)
}

#[cfg(feature = "ws")]
async fn echo_socket(mut socket: WebSocket) {
    while let Some(Ok(message)) = socket.recv().await {
        if socket.send(message).await.is_err() {
            break;
        }
    }
}

#[cfg(feature = "ws")]
async fn greeting_handler(upgrade: WebSocketUpgrade) -> impl IntoResponse {
    upgrade.on_upgrade(|mut socket| async move {
        let _ = socket.send(Message::Text("Hello".into())).await;
        echo_socket(socket).await;
    })
}

#[cfg(not(feature = "ws"))]
async fn fallback_handler() -> Response<Body> {
    Response::builder()
        .status(StatusCode::NOT_IMPLEMENTED)
        .body(Body::from("WebSocket feature not enabled"))
        .unwrap()
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut config = ServerConfig::new();
    config.network.port = 3000;
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    #[cfg(feature = "ws")]
    {
        server
            .get_router()
            .add_backend_ws_handler("/ws", websocket_handler);
        server
            .get_router()
            .add_backend_ws_handler("/ws/greeting", greeting_handler);
        println!("Connect to ws://localhost:3000/ws or ws://localhost:3000/ws/greeting");
    }
    #[cfg(not(feature = "ws"))]
    server.get_router().add_backend_get("/", fallback_handler);

    server
        .start(false)
        .await
        .map_err(|error| format!("Server error: {error}"))?;
    tokio::signal::ctrl_c().await?;
    Ok(())
}
