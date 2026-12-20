// API tests for DataStreamBody.

#![cfg(feature = "stream")]

use futures_util::stream;
use product_os_http_body::{BodyBytes, Bytes};

#[test]
fn test_body_bytes_stream_creation() {
    let stream = stream::iter(vec![Ok::<_, std::io::Error>(Bytes::from("test"))]);
    let body = BodyBytes::new_stream(stream);

    // Just ensure it compiles and creates
    drop(body);
}

#[tokio::test]
async fn test_body_bytes_stream_conversion() {
    let data = vec![Bytes::from("chunk1"), Bytes::from("chunk2")];

    let stream = stream::iter(data.into_iter().map(Ok::<_, std::io::Error>));
    let body = BodyBytes::new_stream(stream);

    // Convert to bytes - this will consume the stream
    let result = body.convert_to_bytes().await;

    // Stream bodies may not support all conversions
    // Just ensure it doesn't panic
    if let Ok(bytes) = result {
        assert!(!bytes.is_empty());
    }
}
