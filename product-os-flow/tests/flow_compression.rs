#![cfg(feature = "compression")]

use product_os_flow::{
    flow_impl::middleware::{CompressionConfig, CompressionWrapper},
    Body, FlowResponse, Request,
};
use product_os_http_body::{BodyExt, Bytes};
use product_os_pathway::{service_fn, RequestContext, Service, ServiceWrapper};
use std::{convert::Infallible, io::Read};

#[tokio::test]
async fn compresses_large_body_without_truncation() {
    let data = vec![b'x'; 12 * 1024 * 1024];
    let expected = data.clone();
    let service = service_fn(move |_: Request<Body>| {
        let data = data.clone();
        async move { Ok::<_, Infallible>(FlowResponse::new(Body::from(data))) }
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
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let mut decoded = Vec::new();
    flate2::read::GzDecoder::new(bytes.as_ref())
        .read_to_end(&mut decoded)
        .unwrap();
    assert_eq!(decoded, expected);
}

#[tokio::test]
async fn honors_quality_preferences() {
    let data = vec![b'x'; 1024];
    let service = service_fn(move |_: Request<Body>| {
        let data = data.clone();
        async move { Ok::<_, Infallible>(FlowResponse::new(Body::from(data))) }
    });
    let service = CompressionWrapper::default().wrap(service);
    let request = Request::builder()
        .header("accept-encoding", "gzip;q=0.4, br;q=0.8, zstd;q=0")
        .body(Body::empty())
        .unwrap();
    let response = service
        .execute(request, &RequestContext::new())
        .await
        .unwrap();
    assert_eq!(response.headers()["content-encoding"], "br");
}

#[tokio::test]
async fn preserves_vary_and_skips_already_encoded_responses() {
    let service = service_fn(|_: Request<Body>| async {
        let response = product_os_http::Response::builder()
            .header("vary", "Origin")
            .header("content-encoding", "identity")
            .header("content-length", "5")
            .body(Body::from("hello"))
            .unwrap();
        Ok::<_, Infallible>(response)
    });
    let service = CompressionWrapper::default().wrap(service);
    let request = Request::builder()
        .header("accept-encoding", "gzip")
        .body(Body::empty())
        .unwrap();
    let response = service
        .execute(request, &RequestContext::new())
        .await
        .unwrap();
    assert_eq!(response.headers()["content-encoding"], "identity");
    assert_eq!(response.headers()["content-length"], "5");
    let vary = response
        .headers()
        .get_all("vary")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>()
        .join(",");
    assert!(vary.contains("Origin"));
    assert!(vary
        .split(',')
        .any(|value| value.trim().eq_ignore_ascii_case("accept-encoding")));
    assert_eq!(
        response.into_body().collect().await.unwrap().to_bytes(),
        Bytes::from_static(b"hello")
    );
}

#[tokio::test]
async fn removes_content_length_when_compressing() {
    let service = service_fn(|_: Request<Body>| async {
        let body = vec![b'x'; 1024];
        let response = product_os_http::Response::builder()
            .header("content-length", body.len().to_string())
            .body(Body::from(body))
            .unwrap();
        Ok::<_, Infallible>(response)
    });
    let service = CompressionWrapper::default().wrap(service);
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
}

#[tokio::test]
async fn surfaces_compressed_stream_errors_after_preserving_emitted_bytes() {
    let (sender, receiver) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(1);
    let receiver = std::sync::Arc::new(std::sync::Mutex::new(Some(receiver)));
    let service = service_fn(move |_: Request<Body>| {
        let receiver = receiver
            .lock()
            .expect("receiver mutex poisoned")
            .take()
            .expect("service called once");
        let stream = futures::stream::unfold(receiver, |mut receiver| async move {
            receiver.recv().await.map(|item| (item, receiver))
        });
        async move { Ok::<_, Infallible>(FlowResponse::new(Body::new_stream(stream))) }
    });
    let service = CompressionWrapper::default().wrap(service);
    let request = Request::builder()
        .header("accept-encoding", "gzip")
        .body(Body::empty())
        .unwrap();
    let response = service
        .execute(request, &RequestContext::new())
        .await
        .unwrap();
    assert_eq!(response.headers()["content-encoding"], "gzip");

    sender
        .send(Ok(Bytes::from(vec![b'a'; 64 * 1024])))
        .await
        .unwrap();
    let mut body = response.into_body();
    let mut emitted = Vec::new();
    while emitted.is_empty() {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(2), body.frame())
            .await
            .expect("compressed body should make progress")
            .expect("body should stay open while source is pending")
            .expect("initial source chunk should compress successfully");
        if let Ok(data) = frame.into_data() {
            emitted.extend_from_slice(&data);
        }
    }

    sender
        .send(Err(std::io::Error::other("stream failed")))
        .await
        .unwrap();
    let error = tokio::time::timeout(std::time::Duration::from_secs(2), body.frame())
        .await
        .expect("source error should make progress through compression")
        .expect("source error frame should be retained")
        .expect_err("source stream error should reach the response body");
    assert!(!error.to_string().is_empty());
}

#[tokio::test]
async fn respects_encoding_exclusions() {
    let service = service_fn(|_: Request<Body>| async {
        let stream = futures::stream::iter(vec![
            Ok::<_, std::io::Error>(Bytes::from_static(b"first")),
            Err(std::io::Error::other("stream failed")),
        ]);
        Ok::<_, Infallible>(FlowResponse::new(Body::new_stream(stream)))
    });
    let service = CompressionWrapper::default().wrap(service);
    let request = Request::builder()
        .header("accept-encoding", "gzip;q=0, br;q=0")
        .body(Body::empty())
        .unwrap();
    let response = service
        .execute(request, &RequestContext::new())
        .await
        .unwrap();
    assert!(!response.headers().contains_key("content-encoding"));
    assert!(response.into_body().collect().await.is_err());
}
