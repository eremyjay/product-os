use std::prelude::v1::*;

use crate::connector::Connector;
use crate::definition::Definition;
use crate::interface::{Interface, InterfaceMap};
use crate::ConnectorKind;
use async_trait::async_trait;
use product_os_request::Method;
use product_os_routing::shared::{
    Bytes, Message, Path, Request, Response, WebSocket as RouterWebSocket, WebSocketUpgrade,
};
use product_os_routing::ProductOSRouter;
use product_os_utilities::data::{Data, Mapping};
use product_os_utilities::ProductOSError;
use std::collections::BTreeMap;
use std::sync::Arc;

pub struct WebSocket {
    connector: Connector,
}

impl WebSocket {
    pub fn new(definition: &Definition) -> Self {
        let definition_to_register = definition.to_owned();

        let connector = Connector::new(definition_to_register);

        Self { connector }
    }

    #[allow(clippy::unused_async)]
    pub async fn call(
        _path: String,
        _method: String,
        _definition: &Definition,
        _payload: &Mapping,
    ) -> Result<(Option<String>, Mapping), ProductOSError> {
        Self::call_with_log_trace(
            _path,
            _method,
            _definition,
            _payload,
            &product_os_log_trace::LogTrace::noop(),
        )
        .await
    }

    pub async fn call_with_log_trace(
        _path: String,
        _method: String,
        _definition: &Definition,
        _payload: &Mapping,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> Result<(Option<String>, Mapping), ProductOSError> {
        let mut operation = crate::events::OutboundCall::new(log_trace, "websocket");
        operation.stage("unsupported");
        operation.finish(false);
        Err(ProductOSError::GenericError(String::from(
            "Outbound WebSocket calls are not implemented",
        )))
    }
}

#[async_trait]
impl Interface for WebSocket {
    async fn register(&mut self, router: &mut ProductOSRouter) {
        let log_trace = self.connector.log_trace().clone();
        let definition = self.connector.get_mut_definition();
        Box::pin(definition.register_remote_definitions_with_log_trace(&log_trace)).await;
        definition
            .flows_inward
            .register_flows_with_log_trace(&log_trace);
        definition
            .flows_outward
            .register_flows_with_log_trace(&log_trace);

        if let ConnectorKind::WebSocket = self.connector.get_definition().kind {
            let mut path = "/".to_string();

            match self.connector.get_inward_root() {
                None => {}
                Some(root) => {
                    let root = match root.strip_prefix("/") {
                        None => root.as_str(),
                        Some(trim) => trim,
                    };

                    let root = match root.strip_suffix("/") {
                        None => root,
                        Some(trim) => trim,
                    };

                    path.push_str(root);
                    path.push('/');

                    path = path.replace("//", "/");

                    path.push_str("/*path");

                    // Create cloneable connector reference for handler
                    let connector_arc = Arc::new(self.connector.clone());

                    router.add_handler_no_state(
                        path.as_str(),
                        Method::GET,
                        move |ws, path, request| {
                            ws_handler(ws, path, connector_arc.clone(), request)
                        },
                    );
                }
            }
        }
    }

    fn register_interfaces(&mut self, interfaces: Option<InterfaceMap>) {
        self.connector.register_interfaces(interfaces);
    }

    fn set_log_trace(&mut self, log_trace: product_os_log_trace::LogTrace) {
        self.connector.set_log_trace(log_trace);
    }

    fn connector(&self) -> &Connector {
        &self.connector
    }
}

#[allow(clippy::unused_async)]
async fn ws_handler(
    ws: WebSocketUpgrade,
    Path(params): Path<BTreeMap<String, String>>,
    connector: Arc<Connector>,
    request: Request,
) -> Response {
    ws.on_upgrade(move |socket| handle_socket(socket, params, request, connector))
}

async fn handle_socket(
    mut socket: RouterWebSocket,
    params: BTreeMap<String, String>,
    request: Request,
    connector: Arc<Connector>,
) {
    let mut observation = crate::events::SocketObservation::new(connector.log_trace());
    while let Some(msg) = socket.recv().await {
        let Ok(message) = msg else {
            observation.failure("receive_failed", "The socket receive operation failed. The handler stopped; message content and transport details are excluded.", true);
            return;
        };
        observation.received();

        let path = match params.get("path") {
            None => "unknown",
            Some(p) => p,
        }
        .to_string();

        let _semver = match params.get("semver") {
            None => "unknown",
            Some(v) => v,
        }
        .to_string();

        let query_string = request.uri().query().unwrap_or("");
        let query: BTreeMap<_, _> = Connector::parse_query_string(query_string);

        let mut meta = BTreeMap::new();
        for (key, value) in request.headers() {
            if let Ok(val) = value.to_str() {
                meta.insert(key.to_string(), val.to_string());
            }
        }

        let response = match connector
            .handle_inward(
                path,
                String::from("ws"),
                Data::Binary(match message {
                    Message::Text(text) => text.into_bytes(),
                    Message::Binary(bytes) => bytes.to_vec(),
                    Message::Ping(_) | Message::Pong(_) | Message::Close(_) => continue,
                }),
                query,
                meta,
            )
            .await
        {
            Ok((_status, Data::Binary(msg))) => Message::Binary(Bytes::from(msg)),
            Ok(_) => {
                observation.failure("response_type_unsupported", "The connector returned a nonbinary result. An error response will be sent without exposing its contents.", false);
                Message::Text("Error: unknown data type".into())
            }
            Err(_) => {
                observation.failure("processing_failed", "Inbound connector processing failed. An error response will be sent; payload and error details are excluded.", false);
                Message::Text("Error: data processing error".into())
            }
        };
        observation.sending();
        if socket.send(response).await.is_err() {
            observation.failure("send_failed", "The socket send failed and the handler stopped. Peer receipt of earlier messages is unconfirmed.", true);
            return;
        }
        observation.sent();
    }
    observation.closed();
}

#[cfg(all(test, feature = "framework_axum"))]
mod diagnostic_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, LogTrace};
    use std::sync::Mutex;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, String)>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), format!("{event:?}")));
            Ok(())
        }
    }

    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn socket_host_reports_processing_failure_and_closure() {
        let capture: &'static Capture = Box::leak(Box::new(Capture::default()));
        let definition: Definition = serde_json::from_value(serde_json::json!({
            "info":{"identifier":"fixture", "version":"1"}, "kind":"websocket",
            "protocol":"https", "addresses":["PRIVATE_HOST"], "scopes":[],
            "configuration":{}, "authentication":{"methods":{}}, "errors":{},
            "flowsInward":{"flows":{}}, "flowsOutward":{"flows":{}}
        }))
        .unwrap();
        let mut connector = Connector::new(definition);
        connector.set_log_trace(LogTrace::from_static(capture));
        let connector = Arc::new(connector);
        let mut router = ProductOSRouter::new();
        router.add_route(
            "/",
            product_os_routing::shared::MethodRouter::new().get(
                move |ws: WebSocketUpgrade, request: Request| {
                    let connector = connector.clone();
                    async move {
                        ws.on_upgrade(move |socket| {
                            handle_socket(socket, BTreeMap::new(), request, connector)
                        })
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, router.into_axum_router())
                .await
                .unwrap();
        });
        let result = tokio::time::timeout(Duration::from_secs(5), async {
            let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
            socket.write_all(b"GET /?token=PRIVATE_QUERY HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").await.unwrap();
            let mut headers = Vec::new();
            while !headers.ends_with(b"\r\n\r\n") {
                headers.push(socket.read_u8().await.unwrap());
                assert!(headers.len() < 4096);
            }
            assert!(headers.starts_with(b"HTTP/1.1 101"));
            let mask = [1u8, 2, 3, 4];
            let payload = b"PRIVATE_PAYLOAD";
            let mut frame = vec![0x82, 0x80 | payload.len() as u8];
            frame.extend_from_slice(&mask);
            frame.extend(payload.iter().enumerate().map(|(i, byte)| byte ^ mask[i % 4]));
            socket.write_all(&frame).await.unwrap();
            assert_eq!(socket.read_u8().await.unwrap(), 0x81);
            let length = socket.read_u8().await.unwrap() as usize;
            let mut response = vec![0; length];
            socket.read_exact(&mut response).await.unwrap();
            assert_eq!(response, b"Error: data processing error");
            drop(socket);
            loop {
                if capture.0.lock().unwrap().iter().any(|(code, _)|
                    code == "product_os.connector.socket.closed" || code == "product_os.connector.socket.failed") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await;
        server.abort();
        result.unwrap();
        let records = capture.0.lock().unwrap();
        assert!(records.iter().any(|(code, detail)| code
            == "product_os.connector.socket.message_failed"
            && detail.contains("processing_failed")));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
}
