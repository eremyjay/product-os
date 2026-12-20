#![cfg(all(
    feature = "framework_flow",
    feature = "multipart",
    feature = "validation",
    not(feature = "flow_axum_compat")
))]

use product_os_router::flow_impl::{
    core::FromRequest,
    extractors::{multipart::StreamingMultipart, validation::Validated},
};
use product_os_router::{Body, Request};

#[tokio::test]
async fn reads_multipart_fields() {
    let request = Request::builder()
        .header("content-type", "multipart/form-data; boundary=test-boundary")
        .body(Body::from("--test-boundary\r\nContent-Disposition: form-data; name=\"field\"\r\n\r\nhello\r\n--test-boundary--\r\n"))
        .unwrap();
    let mut multipart = StreamingMultipart::from_request(request, &())
        .await
        .ok()
        .unwrap();
    let field = multipart.next_field().await.unwrap().unwrap();
    assert_eq!(field.name(), Some("field"));
    assert_eq!(field.bytes().await.unwrap().as_ref(), b"hello");
    assert!(multipart.next_field().await.is_none());
}

#[derive(serde::Deserialize)]
struct Input {}
impl validator::Validate for Input {
    fn validate(&self) -> Result<(), validator::ValidationErrors> {
        Ok(())
    }
}

#[tokio::test]
async fn validated_json_rejects_non_json_content_type() {
    let request = Request::builder()
        .header("content-type", "text/plain")
        .body(Body::from("{}"))
        .unwrap();
    let result = Validated::<Input>::from_request(request, &()).await;
    assert!(result.is_err());
}
