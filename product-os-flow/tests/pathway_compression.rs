#![cfg(feature = "compression")]

use flate2::read::GzDecoder;
use product_os_flow::{
    flow_impl::middleware::compression::{CompressionConfig, CompressionWrapper},
    Body, FlowResponse, Request,
};
use product_os_http_body::BodyExt;
use product_os_pathway::{service_fn, RequestContext, Service, ServiceWrapper};
use std::{convert::Infallible, io::Read};

#[tokio::test]
async fn gzip_compression_streams_and_removes_the_original_length() {
    let payload = vec![b'x'; 8192];
    let expected = payload.clone();
    let service = service_fn(move |_: Request<Body>| {
        let payload = payload.clone();
        async move { Ok::<_, Infallible>(FlowResponse::new(Body::from(payload))) }
    });
    let config = CompressionConfig {
        min_size: 0,
        gzip: true,
        brotli: false,
        zstd: false,
        deflate: false,
    };
    let service = CompressionWrapper::new(config).wrap(service);
    let request = Request::builder()
        .header("accept-encoding", "gzip")
        .body(Body::empty())
        .unwrap();
    let response = service
        .execute(request, &RequestContext::new())
        .await
        .unwrap();
    assert_eq!(response.headers()["content-encoding"], "gzip");
    assert!(!response.headers().contains_key("content-length"));
    assert!(response.headers()["vary"]
        .to_str()
        .unwrap()
        .contains("Accept-Encoding"));

    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let mut decoded = Vec::new();
    GzDecoder::new(bytes.as_ref())
        .read_to_end(&mut decoded)
        .unwrap();
    assert_eq!(decoded, expected);
}

#[tokio::test]
async fn quality_preferences_and_exclusions_are_respected() {
    let service = service_fn(|_: Request<Body>| async {
        Ok::<_, Infallible>(
            product_os_http::Response::builder()
                .header("content-type", "text/event-stream")
                .body(Body::from(vec![b'x'; 2048]))
                .unwrap(),
        )
    });
    let service = CompressionWrapper::default().wrap(service);
    let request = Request::builder()
        .header("accept-encoding", "br;q=1, gzip;q=0.5, zstd;q=0")
        .body(Body::empty())
        .unwrap();
    let response = service
        .execute(request, &RequestContext::new())
        .await
        .unwrap();
    assert!(!response.headers().contains_key("content-encoding"));
    assert!(response.headers().contains_key("vary"));
}
