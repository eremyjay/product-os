// API tests for BodyBytes.

use futures_util::task::noop_waker;
use product_os_http_body::{BodyBytes, Bytes};
use std::pin::Pin;
use std::task::{Context, Poll};

#[cfg(feature = "std")]
use http_body::Body;

#[cfg(feature = "std")]
use http_body_util::{Empty, Full};

#[cfg(feature = "stream")]
use futures_util::stream;

// Test constructors
#[test]
fn test_body_bytes_empty() {
    let body = BodyBytes::empty();
    assert!(body.is_end_stream());
}

#[test]
fn test_body_bytes_new() {
    let data = Bytes::from("test data");
    let body = BodyBytes::new(data.clone());
    assert!(!body.is_end_stream());
    assert_eq!(body.size_hint().exact(), Some(9));
}

#[cfg(feature = "stream")]
#[test]
fn test_body_bytes_new_stream() {
    let stream = stream::iter(vec![Ok::<_, std::io::Error>(Bytes::from("test"))]);
    let body = BodyBytes::new_stream(stream);
    assert!(!body.is_end_stream());
}

// Test From implementations
#[cfg(feature = "std")]
#[test]
fn test_from_empty() {
    let empty = Empty::<Bytes>::new();
    let body = BodyBytes::from(empty);
    assert!(body.is_end_stream());
}

#[cfg(feature = "std")]
#[test]
fn test_from_full() {
    let full = Full::new(Bytes::from("test"));
    let body = BodyBytes::from(full);
    assert!(!body.is_end_stream());
}

#[cfg(feature = "std")]
#[test]
fn test_from_collected() {
    let full = Full::new(Bytes::from("test"));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let collected = rt.block_on(async { http_body_util::BodyExt::collect(full).await.unwrap() });
    let body = BodyBytes::from(collected);
    assert!(!body.is_end_stream());
}

#[test]
fn test_from_string() {
    let body = BodyBytes::from(String::from("hello"));
    assert!(!body.is_end_stream());
}

#[test]
fn test_from_str() {
    let body = BodyBytes::from("hello");
    assert!(!body.is_end_stream());
}

#[test]
fn test_from_static_bytes() {
    let body = BodyBytes::from(&b"hello"[..]);
    assert!(!body.is_end_stream());
}

#[cfg(feature = "std")]
#[tokio::test]
async fn test_from_request() {
    use product_os_http::Request;

    let full = Full::new(Bytes::from("request body"));
    let request = Request::builder().body(full).unwrap();

    let body = BodyBytes::from(request);
    assert!(!body.is_end_stream());
}

#[cfg(feature = "std")]
#[tokio::test]
async fn test_from_response() {
    use product_os_http::Response;

    let full = Full::new(Bytes::from("response body"));
    let response = Response::builder().body(full).unwrap();

    let body = BodyBytes::from(response);
    assert!(!body.is_end_stream());
}

// Test Body trait implementation
#[cfg(feature = "std")]
#[tokio::test]
async fn test_body_trait_poll_frame() {
    use http_body::Body;

    let data = Bytes::from("test");
    let mut body = BodyBytes::new(data.clone());

    let waker = noop_waker();
    let mut cx = Context::from_waker(&waker);

    match Pin::new(&mut body).poll_frame(&mut cx) {
        Poll::Ready(Some(Ok(frame))) => {
            assert!(frame.is_data());
            let frame_data = frame.into_data().unwrap();
            assert_eq!(frame_data, data);
        }
        _ => panic!("Expected ready frame with data"),
    }

    // Second poll should return None
    match Pin::new(&mut body).poll_frame(&mut cx) {
        Poll::Ready(None) => {}
        _ => panic!("Expected None on second poll"),
    }
}

#[cfg(feature = "std")]
#[test]
fn test_body_trait_is_end_stream() {
    use http_body::Body;

    let empty = BodyBytes::empty();
    assert!(empty.is_end_stream());

    let full = BodyBytes::new(Bytes::from("data"));
    assert!(!full.is_end_stream());
}

#[cfg(feature = "std")]
#[test]
fn test_body_trait_size_hint() {
    use http_body::Body;

    let empty = BodyBytes::empty();
    let hint = empty.size_hint();
    assert_eq!(hint.exact(), Some(0));

    let data = Bytes::from("hello");
    let full = BodyBytes::new(data.clone());
    let hint = full.size_hint();
    assert_eq!(hint.exact(), Some(data.len() as u64));
}

// Test async conversion methods
#[tokio::test]
async fn test_convert_to_bytes_string() {
    let body = BodyBytes::from(String::from("test string"));
    let result = body.convert_to_bytes().await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), Bytes::from("test string"));
}

#[tokio::test]
async fn test_convert_to_bytes_empty() {
    let body = BodyBytes::empty();
    let result = body.convert_to_bytes().await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), Bytes::new());
}

#[cfg(feature = "std")]
#[tokio::test]
async fn test_convert_to_bytes_full() {
    let data = Bytes::from("full body");
    let full = Full::new(data.clone());
    let body = BodyBytes::from(full);
    let result = body.convert_to_bytes().await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), data);
}

#[tokio::test]
async fn test_as_bytes_string() {
    let mut body = BodyBytes::from(String::from("test"));
    let result = body.as_bytes().await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), Bytes::from("test"));
}

#[tokio::test]
async fn test_as_bytes_empty() {
    let mut body = BodyBytes::empty();
    let result = body.as_bytes().await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), Bytes::new());
}

#[cfg(feature = "std")]
#[tokio::test]
async fn test_as_bytes_full() {
    let data = Bytes::from("full body");
    let full = Full::new(data.clone());
    let mut body = BodyBytes::from(full);
    let result = body.as_bytes().await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), data);
}

// Test Clone implementation
#[test]
fn test_clone_empty() {
    let body = BodyBytes::empty();
    let cloned = body.clone();
    assert!(cloned.is_end_stream());
}

#[test]
fn test_clone_full() {
    let data = Bytes::from("test");
    let body = BodyBytes::new(data.clone());
    let cloned = body.clone();
    assert!(!cloned.is_end_stream());
    assert_eq!(cloned.size_hint().exact(), Some(4));
}

#[test]
fn test_clone_string() {
    let body = BodyBytes::from(String::from("hello"));
    let cloned = body.clone();
    assert!(!cloned.is_end_stream());
}

// Test axum integration
#[cfg(feature = "axum")]
#[test]
fn test_axum_into_response() {
    use axum_core::response::IntoResponse;

    let body = BodyBytes::new(Bytes::from("response"));
    let response = body.into_response();
    // Just ensure it compiles and converts
    assert_eq!(response.status(), 200);
}

// Test error cases
#[tokio::test]
async fn test_as_bytes_box_body_error() {
    #[cfg(feature = "box_body")]
    {
        use http_body_util::BodyExt;
        use http_body_util::Full;

        let full = Full::new(Bytes::from("test"));
        // BoxBody converts error types automatically
        let boxed = full
            .map_err(|_: std::convert::Infallible| BodyError::Unknown)
            .boxed();
        let mut body = BodyBytes::from(boxed);

        let result = body.as_bytes().await;
        assert!(result.is_err());
        match result {
            Err(BodyError::DecodeToBytes(_)) => {}
            _ => panic!("Expected DecodeToBytes error"),
        }
    }
}

#[cfg(feature = "stream")]
#[tokio::test]
async fn test_stream_conversion() {
    use http_body::Body;

    let data = vec![
        Bytes::from("chunk1"),
        Bytes::from("chunk2"),
        Bytes::from("chunk3"),
    ];

    let stream = stream::iter(data.clone().into_iter().map(Ok::<_, std::io::Error>));
    let body = BodyBytes::new_stream(stream);

    // Should be able to poll frames
    assert!(!body.is_end_stream());
}

// Test size hints
#[cfg(feature = "std")]
#[test]
fn test_size_hint_empty() {
    use http_body::Body;

    let body = BodyBytes::empty();
    let hint = body.size_hint();
    assert_eq!(hint.lower(), 0);
    assert_eq!(hint.upper(), Some(0));
    assert_eq!(hint.exact(), Some(0));
}

#[cfg(feature = "std")]
#[test]
fn test_size_hint_known_size() {
    use http_body::Body;

    let data = Bytes::from("hello world");
    let body = BodyBytes::new(data.clone());
    let hint = body.size_hint();
    assert_eq!(hint.lower(), data.len() as u64);
    assert_eq!(hint.exact(), Some(data.len() as u64));
}

// Test multiple polls
#[cfg(feature = "std")]
#[tokio::test]
async fn test_multiple_poll_frames() {
    use http_body::Body;

    let data = Bytes::from("test data");
    let mut body = BodyBytes::new(data.clone());

    let waker = noop_waker();
    let mut cx = Context::from_waker(&waker);

    // First poll gets data
    let first = Pin::new(&mut body).poll_frame(&mut cx);
    assert!(matches!(first, Poll::Ready(Some(Ok(_)))));

    // Second poll should be None (end of stream)
    let second = Pin::new(&mut body).poll_frame(&mut cx);
    assert!(matches!(second, Poll::Ready(None)));

    // Subsequent polls should also be None
    let third = Pin::new(&mut body).poll_frame(&mut cx);
    assert!(matches!(third, Poll::Ready(None)));
}

#[cfg(feature = "std")]
#[tokio::test]
async fn test_body_stream_integration() {
    use http_body_util::BodyExt;

    let data = Bytes::from("integration test");
    let body = BodyBytes::new(data.clone());

    let collected = body.collect().await.unwrap();
    let bytes = collected.to_bytes();

    assert_eq!(bytes, data);
}
