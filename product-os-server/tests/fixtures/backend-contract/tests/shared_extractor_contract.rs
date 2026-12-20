use product_os_http_body::BodyExt;
use product_os_routing::{shared, ProductOSRouter};
use serde::Deserialize;
use std::net::SocketAddr;
use tower::ServiceExt;

fn request(method: &str, uri: &str, body: shared::Body) -> shared::Request {
    shared::RequestBuilder::new()
        .method(method)
        .uri(uri)
        .body(body)
        .unwrap()
}

async fn body(response: shared::Response) -> String {
    String::from_utf8(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap()
}

#[derive(Deserialize)]
struct FormFields {
    value: String,
}

async fn form(shared::Form(fields): shared::Form<FormFields>) -> String {
    fields.value
}

#[derive(Deserialize)]
struct PathFields {
    left: u32,
    right: u32,
}

async fn structured_path(shared::Path(fields): shared::Path<PathFields>) -> String {
    format!("{}:{}", fields.left, fields.right)
}

async fn tuple_path(shared::Path((left, right)): shared::Path<(u32, u32)>) -> String {
    format!("{left}:{right}")
}

async fn repeated_query(shared::Query(values): shared::Query<Vec<(String, String)>>) -> String {
    values
        .iter()
        .filter(|(key, _)| key == "tag")
        .map(|(_, value)| value.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

#[tokio::test]
async fn form_path_and_query_extractors_have_shared_shapes_and_limits() {
    let mut router = ProductOSRouter::new();
    router.add_post("/form", form);
    router.add_get("/path/:left/:right", structured_path);
    router.add_get("/tuple/:left/:right", tuple_path);
    router.add_get("/query", repeated_query);
    let app = router.into_shared_service();

    let response = app
        .clone()
        .oneshot(request(
            "POST",
            "/form",
            shared::Body::from("value=hello+world"),
        ))
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        shared::StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    let response = app
        .clone()
        .oneshot(
            shared::RequestBuilder::new()
                .method("POST")
                .uri("/form")
                .header(
                    "content-type",
                    "application/x-www-form-urlencoded; charset=utf-8",
                )
                .body(shared::Body::from("value=hello+world"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), shared::StatusCode::OK);
    assert_eq!(body(response).await, "hello world");

    for (content_type, form_body, expected) in [
        (
            "text/plain",
            "value=hello",
            shared::StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
        (
            "application/x-www-form-urlencoded",
            "other=bad",
            shared::StatusCode::BAD_REQUEST,
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                shared::RequestBuilder::new()
                    .method("POST")
                    .uri("/form")
                    .header("content-type", content_type)
                    .body(shared::Body::from(form_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{content_type} {form_body}");
    }

    let response = app
        .clone()
        .oneshot(
            shared::RequestBuilder::new()
                .method("POST")
                .uri("/form")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(shared::Body::from(format!(
                    "value={}",
                    "x".repeat(2 * 1024 * 1024 + 1)
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), shared::StatusCode::PAYLOAD_TOO_LARGE);

    for (path, expected) in [
        ("/path/12/34", "12:34"),
        ("/tuple/56/78", "56:78"),
        ("/query?tag=red&tag=blue", "red,blue"),
    ] {
        let response = app
            .clone()
            .oneshot(request("GET", path, shared::Body::empty()))
            .await
            .unwrap();
        assert_eq!(response.status(), shared::StatusCode::OK, "{path}");
        assert_eq!(body(response).await, expected, "{path}");
    }
}

#[derive(Clone)]
struct RequestNote(&'static str);
#[derive(Clone)]
struct MissingNote;

async fn request_metadata(
    shared::Extension(note): shared::Extension<RequestNote>,
    optional: Option<shared::Extension<MissingNote>>,
    shared::ConnectInfo(peer): shared::ConnectInfo<SocketAddr>,
    shared::ClientAddr(client): shared::ClientAddr,
    shared::RequestId(request_id): shared::RequestId,
    trace: shared::TraceContext,
) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}",
        note.0,
        optional.is_none(),
        peer,
        client,
        request_id,
        trace.trace_id
    )
}

#[tokio::test]
async fn shared_extensions_connection_metadata_and_trace_extractors_work() {
    let peer: SocketAddr = "127.0.0.1:12345".parse().unwrap();
    let mut router = ProductOSRouter::new();
    router.add_middleware(tower::util::MapRequestLayer::new(
        move |mut request: shared::Request| {
            request.extensions_mut().insert(RequestNote("portable"));
            request.extensions_mut().insert(shared::ConnectInfo(peer));
            request
        },
    ));
    router.add_get("/metadata", request_metadata);
    let app = router.into_shared_service();
    let response = app
        .oneshot(
            shared::RequestBuilder::new()
                .uri("/metadata")
                .header("x-request-id", "request-123")
                .header(
                    "traceparent",
                    "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01",
                )
                .body(shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), shared::StatusCode::OK);
    assert_eq!(
        body(response).await,
        "portable:true:127.0.0.1:12345:127.0.0.1:12345:request-123:0af7651916cd43dd8448eb211c80319c"
    );
}

#[tokio::test]
async fn shared_redirects_and_optional_responses_match_common_http_semantics() {
    let mut router = ProductOSRouter::new();
    router.add_get("/redirect", || async { shared::Redirect::to("/target") });
    router.add_get("/absent", || async { Option::<&'static str>::None });
    let app = router.into_shared_service();

    let response = app
        .clone()
        .oneshot(request("GET", "/redirect", shared::Body::empty()))
        .await
        .unwrap();
    assert_eq!(response.status(), shared::StatusCode::SEE_OTHER);
    assert_eq!(response.headers()["location"], "/target");

    let response = app
        .oneshot(request("GET", "/absent", shared::Body::empty()))
        .await
        .unwrap();
    assert_eq!(response.status(), shared::StatusCode::NOT_FOUND);
}

#[cfg(feature = "portable_extractors")]
#[tokio::test]
async fn shared_typed_header_and_validated_json_use_portable_rejections() {
    #[derive(Deserialize)]
    struct Input {
        value: u32,
    }
    impl validator::Validate for Input {
        fn validate(&self) -> Result<(), validator::ValidationErrors> {
            if self.value > 0 {
                Ok(())
            } else {
                Err(validator::ValidationErrors::new())
            }
        }
    }

    let mut router = ProductOSRouter::new();
    router.add_get(
        "/agent",
        |_: shared::TypedHeader<headers::UserAgent>| async { "typed" },
    );
    router.add_post(
        "/validated",
        |shared::Validated(value): shared::Validated<Input>| async move { value.value.to_string() },
    );
    let app = router.into_shared_service();

    let response = app
        .clone()
        .oneshot(
            shared::RequestBuilder::new()
                .uri("/agent")
                .header("user-agent", "product-os-test")
                .body(shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(body(response).await, "typed");

    for (payload, expected) in [
        (r#"{"value":7}"#, shared::StatusCode::OK),
        (r#"{"value":0}"#, shared::StatusCode::BAD_REQUEST),
        ("{", shared::StatusCode::BAD_REQUEST),
    ] {
        let response = app
            .clone()
            .oneshot(
                shared::RequestBuilder::new()
                    .method("POST")
                    .uri("/validated")
                    .header("content-type", "application/json")
                    .body(shared::Body::from(payload))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{payload}");
    }
}

#[cfg(feature = "portable_extractors")]
#[tokio::test]
async fn shared_multipart_preserves_field_metadata_limits_and_cancellation() {
    async fn upload(mut multipart: shared::Multipart) -> Result<String, shared::MultipartError> {
        let Some(field) = multipart.next_field().await.transpose()? else {
            return Ok("empty".to_owned());
        };
        let name = field.name().unwrap_or_default().to_owned();
        let file_name = field.file_name().unwrap_or_default().to_owned();
        let content_type = field.content_type().unwrap_or_default().to_owned();
        let bytes = field.bytes().await?;
        Ok(format!(
            "{name}:{file_name}:{content_type}:{}",
            String::from_utf8_lossy(&bytes)
        ))
    }

    let mut router = ProductOSRouter::new();
    router.add_post("/upload", upload);
    let app = router.into_shared_service();
    let valid = "--boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"note.txt\"\r\nContent-Type: text/plain\r\n\r\nhello\r\n--boundary--\r\n";
    let response = app
        .clone()
        .oneshot(
            shared::RequestBuilder::new()
                .method("POST")
                .uri("/upload")
                .header("content-type", "multipart/form-data; boundary=boundary")
                .body(shared::Body::from(valid))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(body(response).await, "file:note.txt:text/plain:hello");

    for content_type in ["text/plain", "multipart/form-data"] {
        let response = app
            .clone()
            .oneshot(
                shared::RequestBuilder::new()
                    .method("POST")
                    .uri("/upload")
                    .header("content-type", content_type)
                    .body(shared::Body::from(valid))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            shared::StatusCode::BAD_REQUEST,
            "{content_type}"
        );
    }

    let oversized = format!(
        "--boundary\r\nContent-Disposition: form-data; name=\"file\"\r\n\r\n{}\r\n--boundary--\r\n",
        "x".repeat(2 * 1024 * 1024 + 1)
    );
    let response = app
        .clone()
        .oneshot(
            shared::RequestBuilder::new()
                .method("POST")
                .uri("/upload")
                .header("content-type", "multipart/form-data; boundary=boundary")
                .body(shared::Body::from(oversized))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), shared::StatusCode::PAYLOAD_TOO_LARGE);

    use futures_util::StreamExt;
    let initial = shared::Bytes::from_static(
        b"--cancel\r\nContent-Disposition: form-data; name=\"field\"\r\n\r\n",
    );
    let stream = futures_util::stream::once(async move { Ok::<_, std::io::Error>(initial) })
        .chain(futures_util::stream::pending());
    let request = shared::RequestBuilder::new()
        .header("content-type", "multipart/form-data; boundary=cancel")
        .body(shared::Body::from_stream(stream))
        .unwrap();
    let mut multipart = <shared::Multipart as shared::FromRequest<()>>::from_request(request, &())
        .await
        .unwrap();
    let mut field = multipart.next_field().await.unwrap().unwrap();
    let cancelled = tokio::time::timeout(std::time::Duration::from_millis(10), field.chunk()).await;
    assert!(
        cancelled.is_err(),
        "field read should remain pending until more body data arrives"
    );
}
