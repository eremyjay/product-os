use product_os_http_body::{BodyExt, Bytes, Frame, SizeHint};
use product_os_routing::{shared, Method, ProductOSRouter, StatusCode};
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    convert::Infallible,
    future::Future,
    pin::Pin,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll},
};
use tower::{Layer, Service, ServiceExt};

#[derive(Clone, Default)]
struct AppState(Arc<AtomicUsize>);

struct CounterState(Arc<AtomicUsize>);
impl shared::FromRef<AppState> for CounterState {
    fn from_ref(state: &AppState) -> Self {
        Self(state.0.clone())
    }
}

struct Header(String);
impl<S: Sync> shared::FromRequestParts<S> for Header {
    type Rejection = StatusCode;
    async fn from_request_parts(
        parts: &mut product_os_routing::RequestParts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        parts
            .headers
            .get("x-test")
            .and_then(|value| value.to_str().ok())
            .map(|value| Self(value.to_owned()))
            .ok_or(StatusCode::BAD_REQUEST)
    }
}

#[derive(Deserialize)]
struct Search {
    page: u32,
}
#[derive(Deserialize, Serialize)]
struct Item {
    id: u32,
    page: u32,
    label: String,
}

async fn item(
    shared::State(state): shared::State<CounterState>,
    shared::Path(id): shared::Path<u32>,
    shared::Query(search): shared::Query<Search>,
    Header(label): Header,
) -> (StatusCode, shared::Json<Item>) {
    state.0.fetch_add(1, Ordering::SeqCst);
    (
        StatusCode::CREATED,
        shared::Json(Item {
            id,
            page: search.page,
            label,
        }),
    )
}

struct Text(String);
impl<S: Sync> shared::FromRequest<S> for Text {
    type Rejection = StatusCode;
    async fn from_request(request: shared::Request, state: &S) -> Result<Self, Self::Rejection> {
        <String as shared::FromRequest<S>>::from_request(request, state)
            .await
            .map(Self)
    }
}
struct Reply(String);
impl shared::IntoResponse for Reply {
    fn into_response(self) -> shared::Response {
        shared::IntoResponse::into_response((StatusCode::ACCEPTED, self.0))
    }
}
async fn echo(_: shared::State<AppState>, Text(value): Text) -> Reply {
    Reply(value)
}

async fn header_map(headers: shared::HeaderMap) -> String {
    headers
        .get("x-test")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("missing")
        .to_owned()
}

#[derive(Clone)]
struct Stamp(Arc<AtomicUsize>);
#[derive(Clone)]
struct StampService<S> {
    inner: S,
    calls: Arc<AtomicUsize>,
    ready: bool,
    pending: bool,
}
impl<S> Layer<S> for Stamp {
    type Service = StampService<S>;
    fn layer(&self, inner: S) -> Self::Service {
        StampService {
            inner,
            calls: self.0.clone(),
            ready: false,
            pending: false,
        }
    }
}
impl<S> Service<shared::Request> for StampService<S>
where
    S: Service<shared::Request, Response = shared::Response, Error = Infallible>,
    S::Future: Send + 'static,
{
    type Response = shared::Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        if !self.pending {
            self.pending = true;
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        let result = self.inner.poll_ready(cx);
        self.ready = matches!(result, Poll::Ready(Ok(())));
        result
    }
    fn call(&mut self, request: shared::Request) -> Self::Future {
        assert!(self.ready);
        self.ready = false;
        self.pending = false;
        self.calls.fetch_add(1, Ordering::SeqCst);
        let future = self.inner.call(request);
        Box::pin(async move {
            let mut response = future.await?;
            response
                .headers_mut()
                .insert("x-shared", "yes".parse().unwrap());
            Ok(response)
        })
    }
}

#[tokio::test]
async fn portable_handlers_services_and_layers() {
    let state = AppState::default();
    let calls = Arc::new(AtomicUsize::new(0));
    let mut router = ProductOSRouter::new_with_state(state.clone());
    router.add_handler("/items/:id", Method::GET, item);
    router.add_route("/echo", shared::MethodRouter::new().post(echo));
    router.add_get("/header-map", header_map);
    router.add_shared_service(
        "/service",
        Method::GET,
        tower::service_fn(|request: shared::Request| async move {
            assert_eq!(request.uri().path(), "/service");
            Ok::<_, Infallible>(shared::IntoResponse::into_response("service"))
        }),
    );
    router.set_fallback(
        shared::MethodRouter::new().any(|| async { (StatusCode::NOT_FOUND, "missing") }),
    );
    router.add_middleware(Stamp(calls.clone()));
    let app = router.into_shared_service();
    for (path, status) in [
        ("/items/42?page=2", StatusCode::CREATED),
        ("/items/no?page=2", StatusCode::BAD_REQUEST),
        ("/header-map", StatusCode::OK),
        ("/service", StatusCode::OK),
        ("/missing", StatusCode::NOT_FOUND),
    ] {
        let response = app
            .clone()
            .oneshot(
                shared::RequestBuilder::new()
                    .uri(path)
                    .header("x-test", "label")
                    .body(shared::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{path}");
        assert_eq!(response.headers()["x-shared"], "yes");
        if path == "/header-map" {
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(bytes.as_ref(), b"label");
        } else if status == StatusCode::CREATED {
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
                serde_json::json!({"id":42,"page":2,"label":"label"})
            );
        }
    }
    let response = app
        .oneshot(
            shared::RequestBuilder::new()
                .method("POST")
                .uri("/echo")
                .body(shared::Body::from("hello"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert_eq!(
        response.into_body().collect().await.unwrap().to_bytes(),
        "hello"
    );
    assert_eq!(state.0.load(Ordering::SeqCst), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 6);
}

struct Frames(Cell<u8>);
impl product_os_http_body::Body for Frames {
    type Data = Bytes;
    type Error = Infallible;
    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        let index = self.0.get();
        self.0.set(index + 1);
        Poll::Ready(match index {
            0 => Some(Ok(Frame::data(Bytes::from_static(b"data")))),
            1 => {
                let mut trailers = product_os_routing::HeaderMap::new();
                trailers.insert("x-checksum", "ok".parse().unwrap());
                Some(Ok(Frame::trailers(trailers)))
            }
            _ => None,
        })
    }
    fn size_hint(&self) -> SizeHint {
        SizeHint::default()
    }
}

#[tokio::test]
async fn one_shot_body_preserves_frames_and_fallible_replay() {
    let replayable = shared::Body::from("hello");
    assert!(replayable.try_clone().is_some());
    let streaming = shared::Body::from_send_body(Frames(Cell::new(0)));
    assert!(streaming.try_clone().is_none());
    let collected = streaming.collect().await.unwrap();
    assert_eq!(collected.trailers().unwrap()["x-checksum"], "ok");
    assert_eq!(collected.to_bytes(), "data");
}

#[tokio::test]
async fn portable_websocket_upgrade_over_tcp() {
    use product_os_async_executor::TokioExecutor;
    use product_os_server::{ProductOSServer, ServerConfig, ServerShutdown};
    use std::{net::TcpListener, time::Duration};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        time::{sleep, timeout},
    };

    let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    let shutdown = ServerShutdown::new(Duration::from_secs(2));
    let mut config = ServerConfig::new();
    config.network.host = "127.0.0.1".into();
    config.network.port = port;
    config.network.secure = false;
    let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
        ProductOSServer::new_with_config(config);
    server.set_listener_shutdown(Some(shutdown.clone()));
    server.add_ws_handler("/socket", |upgrade: shared::WebSocketUpgrade| async move {
        use shared::{CloseFrame, Message};
        upgrade
            .protocols(["chat"])
            .on_upgrade(|mut socket| async move {
                socket.send(Message::Text("hello".into())).await.unwrap();
                socket
                    .send(Message::Close(Some(CloseFrame {
                        code: 1000,
                        reason: "done".into(),
                    })))
                    .await
                    .unwrap();
            })
    });
    drop(reservation);
    let listener = tokio::spawn(async move {
        server
            .create_http_server(true, false, Some(port), None, false)
            .await
    });
    let mut stream = timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await {
                break stream;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    stream.write_all(b"GET /socket HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: superchat, chat\r\n\r\n").await.unwrap();
    timeout(Duration::from_secs(5), async {
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") {
            header.push(stream.read_u8().await.unwrap());
        }
        let header_text = String::from_utf8_lossy(&header).to_ascii_lowercase();
        assert!(header_text.starts_with("http/1.1 101"), "{header_text}");
        assert!(header_text.contains("sec-websocket-protocol: chat\r\n"));
        let first = stream.read_u8().await.unwrap();
        let length = stream.read_u8().await.unwrap();
        assert_eq!((first, length), (0x81, 5));
        let mut payload = [0; 5];
        stream.read_exact(&mut payload).await.unwrap();
        assert_eq!(&payload, b"hello");

        let close_opcode = stream.read_u8().await.unwrap();
        let close_length = stream.read_u8().await.unwrap();
        assert_eq!((close_opcode, close_length), (0x88, 6));
        let mut close_payload = [0; 6];
        stream.read_exact(&mut close_payload).await.unwrap();
        assert_eq!(&close_payload[..2], &1000u16.to_be_bytes());
        assert_eq!(&close_payload[2..], b"done");
    })
    .await
    .unwrap();
    drop(stream);
    shutdown.request();
    timeout(Duration::from_secs(5), listener)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn portable_body_frames_and_json_rejections() {
    async fn reflect(body: shared::Body) -> shared::Body {
        body
    }
    async fn json(shared::Json(item): shared::Json<Item>) -> shared::Json<Item> {
        shared::Json(item)
    }
    let mut router = ProductOSRouter::new();
    router.add_handler("/reflect", Method::POST, reflect);
    router.add_handler("/json", Method::POST, json);
    let app = router.into_shared_service();
    let response = app
        .clone()
        .oneshot(
            shared::RequestBuilder::new()
                .method("POST")
                .uri("/reflect")
                .body(shared::Body::from_send_body(Frames(Cell::new(0))))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap();
    assert_eq!(body.trailers().unwrap()["x-checksum"], "ok");
    assert_eq!(body.to_bytes(), "data");

    for (content_type, body, status) in [
        ("text/plain", "{}", StatusCode::UNSUPPORTED_MEDIA_TYPE),
        ("application/json", "{", StatusCode::BAD_REQUEST),
        ("application/json", "{}", StatusCode::UNPROCESSABLE_ENTITY),
        (
            "application/problem+json",
            r#"{"id":1,"page":2,"label":"ok"}"#,
            StatusCode::OK,
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                shared::RequestBuilder::new()
                    .method("POST")
                    .uri("/json")
                    .header("content-type", content_type)
                    .body(shared::Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{content_type} {body}");
    }
    let response = app
        .oneshot(
            shared::RequestBuilder::new()
                .method("POST")
                .uri("/json")
                .header("content-type", "application/json")
                .body(shared::Body::from("x".repeat(2 * 1024 * 1024 + 1)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}
