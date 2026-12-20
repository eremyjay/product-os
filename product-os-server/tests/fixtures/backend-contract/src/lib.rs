//! A downstream application using only Product OS web contracts.
use product_os_routing::backend::{
    from_fn, Body, FromRequestParts, Json, Next, Path, ProductOSRouter, Request, RequestParts,
    Response, State, StatusCode,
};
use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[derive(Clone, Default)]
pub struct AppState {
    pub calls: Arc<AtomicUsize>,
}

pub struct TestHeader(pub String);

impl<S: Send + Sync> FromRequestParts<S> for TestHeader {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut RequestParts, _: &S) -> Result<Self, Self::Rejection> {
        parts
            .headers
            .get("x-test")
            .and_then(|value| value.to_str().ok())
            .map(|value| Self(value.to_owned()))
            .ok_or(StatusCode::BAD_REQUEST)
    }
}

#[derive(Deserialize, Serialize)]
pub struct Item {
    pub id: u32,
    pub label: String,
}

pub async fn item(
    State(state): State<AppState>,
    Path(id): Path<u32>,
    TestHeader(label): TestHeader,
) -> (StatusCode, Json<Item>) {
    state.calls.fetch_add(1, Ordering::SeqCst);
    (StatusCode::CREATED, Json(Item { id, label }))
}

pub async fn stamp(request: Request<Body>, next: Next) -> Response<Body> {
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert("x-contract", "present".parse().unwrap());
    response
}

pub async fn socket(upgrade: product_os_routing::backend::WebSocketUpgrade) -> Response<Body> {
    upgrade.on_upgrade(|mut socket| async move {
        let _ = socket
            .send(product_os_routing::backend::Message::Text("hello".into()))
            .await;
    })
}

pub async fn events() -> impl product_os_routing::backend::IntoResponse {
    use std::convert::Infallible;
    let stream = futures_util::stream::iter([
        Ok::<_, Infallible>(product_os_routing::backend::Event::default().data("one")),
        Ok(product_os_routing::backend::Event::default().data("two")),
    ]);
    product_os_routing::backend::Sse::new(stream)
}

pub async fn stream() -> Response<Body> {
    let chunks = futures_util::stream::iter([
        Ok::<_, std::io::Error>(product_os_http_body::Bytes::from_static(b"one")),
        Ok(product_os_http_body::Bytes::from_static(b"two")),
    ]);
    Response::new(Body::from_stream(chunks))
}

pub fn app(state: AppState) -> ProductOSRouter<AppState> {
    let mut router = ProductOSRouter::new_with_state(state);
    router.add_backend_get("/items/:id", item);
    router.add_backend_get("/stream", stream);
    router.add_backend_ws_handler("/socket", socket);
    router.add_backend_sse_handler("/events", events);
    router.set_backend_fallback_handler(|| async { (StatusCode::NOT_FOUND, "missing") });
    router.add_backend_middleware(from_fn(stamp));
    router
}

pub async fn inspect_body(request: Request<Body>) -> String {
    use product_os_http_body::BodyExt;
    let collected = request
        .into_body()
        .collect()
        .await
        .expect("read request body");
    let trailer = collected
        .trailers()
        .and_then(|headers| headers.get("x-checksum"))
        .and_then(|value| value.to_str().ok())
        .unwrap_or("missing")
        .to_owned();
    format!(
        "{}:{}",
        String::from_utf8_lossy(&collected.to_bytes()),
        trailer
    )
}
