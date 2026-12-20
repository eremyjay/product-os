use std::io::Cursor;

use product_os_jsonrpc::{
    dispatch, read_message, write_message, HandlerOutcome, JsonRpcHandler, JsonRpcMessage, Result,
    StdioFraming,
};
use serde_json::{json, Value};

struct EchoHandler;

impl JsonRpcHandler for EchoHandler {
    fn handle(
        &self,
        method: &str,
        params: Option<Value>,
        _id: Option<&product_os_jsonrpc::JsonRpcId>,
    ) -> Result<HandlerOutcome> {
        Ok(HandlerOutcome::Result(
            json!({"method": method, "params": params}),
        ))
    }
}

#[test]
fn newline_roundtrip() {
    let req = json!({"jsonrpc":"2.0","id":1,"method":"ping","params":{}});
    let mut buf = Vec::new();
    write_message(&mut buf, &req, StdioFraming::NewlineDelimited).unwrap();
    let mut cursor = Cursor::new(buf);
    let (msg, framing) = read_message(&mut cursor).unwrap().unwrap();
    assert_eq!(framing, StdioFraming::NewlineDelimited);
    let parsed = JsonRpcMessage::from_value(serde_json::from_str(&msg).unwrap()).unwrap();
    let resp = dispatch(&EchoHandler, parsed).unwrap().unwrap();
    assert!(resp.get("result").is_some());
}

#[test]
fn content_length_roundtrip() {
    let req = json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}});
    let mut buf = Vec::new();
    write_message(&mut buf, &req, StdioFraming::ContentLength).unwrap();
    let mut cursor = Cursor::new(buf);
    let (msg, framing) = read_message(&mut cursor).unwrap().unwrap();
    assert_eq!(framing, StdioFraming::ContentLength);
    let parsed = JsonRpcMessage::from_value(serde_json::from_str(&msg).unwrap()).unwrap();
    let resp = dispatch(&EchoHandler, parsed).unwrap().unwrap();
    assert_eq!(resp["id"], 2);
}

#[test]
fn notification_produces_no_response() {
    let msg = JsonRpcMessage::Notification {
        method: "notifications/initialized".into(),
        params: Some(json!({})),
    };
    let resp = dispatch(&EchoHandler, msg).unwrap();
    assert!(resp.is_none());
}

#[test]
fn content_length_over_limit_is_rejected_before_body_allocation() {
    let frame = format!("Content-Length: {}\r\n\r\n", 8 * 1024 * 1024 + 1);
    let mut cursor = Cursor::new(frame.into_bytes());
    let error = read_message(&mut cursor).expect_err("oversized frames must be rejected");
    assert_eq!(error.diagnostic_detail().0, "message_limit_exceeded");
}

#[test]
fn oversized_newline_frame_is_rejected() {
    let frame = vec![b'x'; 8 * 1024 * 1024 + 1];
    let mut cursor = Cursor::new(frame);
    let error = read_message(&mut cursor).expect_err("oversized frames must be rejected");
    assert_eq!(error.diagnostic_detail().0, "line_limit_exceeded");
}
