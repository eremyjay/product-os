use product_os_http_body::BodyExt;
use product_os_routing::backend::{
    Body, FromRequest, IntoResponse, ProductOSRouter, Request, Response, StatusCode,
};
use tower::ServiceExt;

struct Text(String);

impl<S: Send + Sync> FromRequest<S> for Text {
    type Rejection = StatusCode;

    async fn from_request(request: Request<Body>, _: &S) -> Result<Self, Self::Rejection> {
        let bytes = request
            .into_body()
            .collect()
            .await
            .map_err(|_| StatusCode::BAD_REQUEST)?
            .to_bytes();
        String::from_utf8(bytes.to_vec())
            .map(Self)
            .map_err(|_| StatusCode::BAD_REQUEST)
    }
}

struct Reply(String);

impl IntoResponse for Reply {
    fn into_response(self) -> Response<Body> {
        (StatusCode::ACCEPTED, self.0).into_response()
    }
}

async fn echo(Text(text): Text) -> Reply {
    Reply(text)
}

#[tokio::test]
async fn custom_body_extractor_and_response_conversion() {
    let mut router = ProductOSRouter::new();
    router.add_backend_post("/echo", echo);
    let app = router.into_service();
    for (input, status) in [
        (b"hello".as_slice(), StatusCode::ACCEPTED),
        (b"\xff".as_slice(), StatusCode::BAD_REQUEST),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/echo")
                    .body(product_os_routing::shared::Body::from(input.to_vec()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        if status == StatusCode::ACCEPTED {
            assert_eq!(
                response
                    .into_body()
                    .collect()
                    .await
                    .unwrap()
                    .to_bytes()
                    .as_ref(),
                input
            );
        }
    }
}
