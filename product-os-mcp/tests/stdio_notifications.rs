//! Stdio transport notification flush integration test.

use std::io::Cursor;

use product_os_jsonrpc::{
    dispatch_full, read_message, write_message, JsonRpcMessage, StdioFraming,
};
use product_os_mcp::{ProductOSMcpConfig, ProductOSMcpServer, ProductOSMcpServerBuilder};
use serde_json::{json, Value};

#[tokio::test(flavor = "multi_thread")]
async fn stdio_framing_emits_notifications_after_response() {
    let built = ProductOSMcpServerBuilder::new(ProductOSMcpConfig::new("stdio-notify-test"))
        .build()
        .await
        .unwrap();
    let server = ProductOSMcpServer::from_built(built);
    server.built().extensions.bump_revision();

    let router = server.router();
    let outcome = dispatch_full(
        &router,
        JsonRpcMessage::from_value(json!({
            "jsonrpc":"2.0","id":1,"method":"ping","params":{}
        }))
        .unwrap(),
    )
    .unwrap();

    let response = outcome.response.expect("ping response");
    let mut buf = Vec::new();
    write_message(&mut buf, &response, StdioFraming::NewlineDelimited).unwrap();
    for notification in &outcome.notifications {
        write_message(&mut buf, notification, StdioFraming::NewlineDelimited).unwrap();
    }

    let mut cursor = Cursor::new(buf);
    let (resp_msg, framing) = read_message(&mut cursor).unwrap().unwrap();
    assert_eq!(framing, StdioFraming::NewlineDelimited);
    let parsed: Value = serde_json::from_str(&resp_msg).unwrap();
    assert_eq!(parsed["id"], 1);

    let (notif_msg, notif_framing) = read_message(&mut cursor).unwrap().unwrap();
    assert_eq!(notif_framing, StdioFraming::NewlineDelimited);
    let notif: Value = serde_json::from_str(&notif_msg).unwrap();
    assert_eq!(notif["method"], "notifications/tools/list_changed");
    assert!(read_message(&mut cursor).unwrap().is_none());
}
