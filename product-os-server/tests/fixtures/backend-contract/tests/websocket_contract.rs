use futures_util::SinkExt;
use product_os_routing::shared::{self, WebSocket};
use std::time::Duration;
use tokio::io::duplex;
use tokio_tungstenite::{
    tungstenite::{
        protocol::{frame::coding::CloseCode, WebSocketConfig},
        Message,
    },
    WebSocketStream,
};

#[test]
fn websocket_transport_defaults_match_message_and_frame_limits() {
    let config = WebSocketConfig::default();
    assert_eq!(config.max_message_size, Some(64 << 20));
    assert_eq!(config.max_frame_size, Some(16 << 20));
}

#[tokio::test]
async fn websocket_message_size_limit_is_enforced() {
    use tokio_tungstenite::tungstenite::protocol::Role;

    let (client_io, server_io) = duplex(1024);
    let mut client = WebSocketStream::from_raw_socket(client_io, Role::Client, None).await;
    let server = WebSocketStream::from_raw_socket(
        server_io,
        Role::Server,
        Some(WebSocketConfig {
            max_message_size: Some(8),
            max_frame_size: Some(1024),
            ..Default::default()
        }),
    )
    .await;
    let mut socket = WebSocket::from_http3(server);

    client
        .send(Message::Text("message exceeds eight bytes".into()))
        .await
        .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(2), socket.recv())
        .await
        .expect("oversized message should be rejected promptly")
        .expect("oversized message should produce a protocol error");
    assert!(result.is_err());
}

#[tokio::test]
async fn websocket_close_code_and_reason_survive_the_shared_adapter() {
    use tokio_tungstenite::tungstenite::protocol::Role;

    let (client_io, server_io) = duplex(1024);
    let mut client = WebSocketStream::from_raw_socket(client_io, Role::Client, None).await;
    let server = WebSocketStream::from_raw_socket(server_io, Role::Server, None).await;
    let mut socket = WebSocket::from_http3(server);

    client
        .send(Message::Close(Some(
            tokio_tungstenite::tungstenite::protocol::CloseFrame {
                code: CloseCode::Away,
                reason: "maintenance".into(),
            },
        )))
        .await
        .unwrap();
    let message = tokio::time::timeout(Duration::from_secs(2), socket.recv())
        .await
        .expect("close message should arrive promptly")
        .expect("close frame should be retained")
        .unwrap();
    assert_eq!(
        message,
        shared::Message::Close(Some(shared::CloseFrame {
            code: 1001,
            reason: "maintenance".into(),
        }))
    );
}
