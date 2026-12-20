// API tests for no_std module types.

#![cfg(not(feature = "std"))]

use bytes::Bytes;
use futures_util::task::noop_waker;
use product_os_http_body::{
    Body, BodyExt, Collected, Either, Empty, Frame, Full, Limited, SizeHint,
};
use std::pin::Pin;
use std::task::{Context, Poll};

// Frame tests
#[test]
fn test_frame_data() {
    let data = Bytes::from("test");
    let frame = Frame::data(data.clone());
    assert!(frame.is_data());
    assert!(!frame.is_trailers());
}

#[test]
fn test_frame_trailers() {
    use product_os_http::HeaderMap;

    let mut headers = HeaderMap::new();
    headers.insert("trailer-key", "trailer-value".parse().unwrap());

    let frame = Frame::trailers(headers.clone());
    assert!(frame.is_trailers());
    assert!(!frame.is_data());
}

#[test]
fn test_frame_map_data() {
    let data = Bytes::from("test");
    let frame = Frame::data(data);

    let mapped = frame.map_data(|b: Bytes| b.len());
    assert!(mapped.is_data());
}

#[test]
fn test_frame_into_data() {
    let data = Bytes::from("test");
    let frame = Frame::data(data.clone());

    let result = frame.into_data();
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), data);
}

#[test]
fn test_frame_into_data_error() {
    use product_os_http::HeaderMap;

    let headers = HeaderMap::new();
    let frame = Frame::trailers(headers);

    let result = frame.into_data();
    assert!(result.is_err());
}

#[test]
fn test_frame_data_ref() {
    let data = Bytes::from("test");
    let frame = Frame::data(data.clone());

    assert!(frame.data_ref().is_some());
    assert_eq!(frame.data_ref().unwrap(), &data);
}

#[test]
fn test_frame_data_mut() {
    let data = Bytes::from("test");
    let mut frame = Frame::data(data);

    assert!(frame.data_mut().is_some());
}

#[test]
fn test_frame_trailers_ref() {
    use product_os_http::HeaderMap;

    let headers = HeaderMap::new();
    let frame = Frame::trailers(headers);

    assert!(frame.trailers_ref().is_some());
}

#[test]
fn test_frame_trailers_mut() {
    use product_os_http::HeaderMap;

    let headers = HeaderMap::new();
    let mut frame = Frame::trailers(headers);

    assert!(frame.trailers_mut().is_some());
}

// Full tests
#[test]
fn test_full_new() {
    let data = Bytes::from("test");
    let full = Full::new(data.clone());
    assert!(!full.is_end_stream());
}

#[test]
fn test_full_default() {
    let full = Full::<Bytes>::default();
    assert!(full.is_end_stream());
}

#[tokio::test]
async fn test_full_poll_frame() {
    let data = Bytes::from("test");
    let mut full = Full::new(data.clone());

    let waker = noop_waker();
    let mut cx = Context::from_waker(&waker);

    match Pin::new(&mut full).poll_frame(&mut cx) {
        Poll::Ready(Some(Ok(frame))) => {
            assert!(frame.is_data());
        }
        _ => panic!("Expected ready frame"),
    }
}

#[test]
fn test_full_size_hint() {
    let data = Bytes::from("hello");
    let full = Full::new(data.clone());
    let hint = full.size_hint();
    assert_eq!(hint.exact(), Some(data.len() as u64));
}

#[test]
fn test_full_from_bytes() {
    let bytes = Bytes::from("test");
    let full = Full::<Bytes>::from(bytes.clone());
    assert_eq!(full.size_hint().exact(), Some(bytes.len() as u64));
}

#[test]
fn test_full_from_vec() {
    let vec = vec![1u8, 2, 3];
    let full = Full::<Bytes>::from(vec.clone());
    assert_eq!(full.size_hint().exact(), Some(vec.len() as u64));
}

#[test]
fn test_full_from_static_slice() {
    let slice: &'static [u8] = b"static";
    let full = Full::<Bytes>::from(slice);
    assert_eq!(full.size_hint().exact(), Some(slice.len() as u64));
}

#[test]
fn test_full_from_string() {
    let s = String::from("test");
    let len = s.len();
    let full = Full::<Bytes>::from(s);
    assert_eq!(full.size_hint().exact(), Some(len as u64));
}

#[test]
fn test_full_from_str() {
    let s: &'static str = "test";
    let full = Full::<Bytes>::from(s);
    assert_eq!(full.size_hint().exact(), Some(s.len() as u64));
}

// Empty tests
#[test]
fn test_empty_new() {
    let empty = Empty::<Bytes>::new();
    assert!(empty.is_end_stream());
}

#[test]
fn test_empty_default() {
    let empty = Empty::<Bytes>::default();
    assert!(empty.is_end_stream());
}

#[tokio::test]
async fn test_empty_poll_frame() {
    let mut empty = Empty::<Bytes>::new();

    let waker = noop_waker();
    let mut cx = Context::from_waker(&waker);

    match Pin::new(&mut empty).poll_frame(&mut cx) {
        Poll::Ready(None) => {}
        _ => panic!("Expected None"),
    }
}

#[test]
fn test_empty_size_hint() {
    let empty = Empty::<Bytes>::new();
    let hint = empty.size_hint();
    assert_eq!(hint.exact(), Some(0));
}

#[test]
fn test_empty_clone() {
    let empty = Empty::<Bytes>::new();
    let cloned = empty.clone();
    assert!(cloned.is_end_stream());
}

#[test]
fn test_empty_copy() {
    let empty = Empty::<Bytes>::new();
    let copied = empty;
    assert!(copied.is_end_stream());
}

// SizeHint tests
#[test]
fn test_size_hint_new() {
    let hint = SizeHint::new();
    assert_eq!(hint.lower(), 0);
    assert!(hint.upper().is_none());
}

#[test]
fn test_size_hint_default() {
    let hint = SizeHint::default();
    assert_eq!(hint.lower(), 0);
    assert!(hint.upper().is_none());
}

#[test]
fn test_size_hint_with_exact() {
    let hint = SizeHint::with_exact(100);
    assert_eq!(hint.lower(), 100);
    assert_eq!(hint.upper(), Some(100));
    assert_eq!(hint.exact(), Some(100));
}

#[test]
fn test_size_hint_set_lower() {
    let mut hint = SizeHint::new();
    hint.set_lower(50);
    assert_eq!(hint.lower(), 50);
}

#[test]
fn test_size_hint_set_upper() {
    let mut hint = SizeHint::new();
    hint.set_upper(100);
    assert_eq!(hint.upper(), Some(100));
}

#[test]
fn test_size_hint_exact_when_bounds_match() {
    let mut hint = SizeHint::new();
    hint.set_lower(50);
    hint.set_upper(50);
    assert_eq!(hint.exact(), Some(50));
}

#[test]
fn test_size_hint_exact_none_when_bounds_differ() {
    let mut hint = SizeHint::new();
    hint.set_lower(50);
    hint.set_upper(100);
    assert!(hint.exact().is_none());
}

// Either tests
#[test]
fn test_either_left() {
    let full = Full::new(Bytes::from("test"));
    let either: Either<_, Empty<Bytes>> = Either::Left(full);
    assert!(!either.is_end_stream());
}

#[test]
fn test_either_right() {
    let full = Full::new(Bytes::from("test"));
    let either: Either<Empty<Bytes>, _> = Either::Right(full);
    assert!(!either.is_end_stream());
}

#[test]
fn test_either_into_inner_same_type() {
    let data = 42i32;
    let left = Either::<i32, i32>::Left(data);
    assert_eq!(left.into_inner(), data);

    let right = Either::<i32, i32>::Right(data);
    assert_eq!(right.into_inner(), data);
}

#[tokio::test]
async fn test_either_left_poll_frame() {
    let full = Full::new(Bytes::from("test"));
    let mut either: Either<_, Empty<Bytes>> = Either::Left(full);

    let waker = noop_waker();
    let mut cx = Context::from_waker(&waker);

    match Pin::new(&mut either).poll_frame(&mut cx) {
        Poll::Ready(Some(Ok(_))) => {}
        _ => panic!("Expected ready frame"),
    }
}

#[tokio::test]
async fn test_either_right_poll_frame() {
    let full = Full::new(Bytes::from("test"));
    let mut either: Either<Empty<Bytes>, _> = Either::Right(full);

    let waker = noop_waker();
    let mut cx = Context::from_waker(&waker);

    match Pin::new(&mut either).poll_frame(&mut cx) {
        Poll::Ready(Some(Ok(_))) => {}
        _ => panic!("Expected ready frame"),
    }
}

#[test]
fn test_either_size_hint_left() {
    let full = Full::new(Bytes::from("test"));
    let either: Either<_, Empty<Bytes>> = Either::Left(full);
    let hint = either.size_hint();
    assert_eq!(hint.exact(), Some(4));
}

#[test]
fn test_either_size_hint_right() {
    let full = Full::new(Bytes::from("test"));
    let either: Either<Empty<Bytes>, _> = Either::Right(full);
    let hint = either.size_hint();
    assert_eq!(hint.exact(), Some(4));
}

// Collected tests
#[test]
fn test_collected_default() {
    let collected = Collected::<Bytes>::default();
    // Default collected should be empty
    let bytes = collected.to_bytes();
    assert_eq!(bytes.len(), 0);
}

#[test]
fn test_collected_trailers_none() {
    let collected = Collected::<Bytes>::default();
    assert!(collected.trailers().is_none());
}

#[tokio::test]
async fn test_collected_from_full() {
    let data = Bytes::from("test data");
    let full = Full::new(data.clone());

    let collected = full.collect().await.unwrap();
    let bytes = collected.to_bytes();
    assert_eq!(bytes, data);
}

#[tokio::test]
async fn test_collected_aggregate() {
    use bytes::Buf;

    let data = Bytes::from("test");
    let full = Full::new(data.clone());

    let collected = full.collect().await.unwrap();
    let mut buf = collected.aggregate();

    assert_eq!(buf.remaining(), data.len());
}

// BodyExt tests
#[tokio::test]
async fn test_body_ext_collect() {
    let data = Bytes::from("hello world");
    let full = Full::new(data.clone());

    let collected = full.collect().await.unwrap();
    let bytes = collected.to_bytes();
    assert_eq!(bytes, data);
}

#[tokio::test]
async fn test_body_ext_frame() {
    let data = Bytes::from("test");
    let mut full = Full::new(data.clone());

    let frame = full.frame().await;
    assert!(frame.is_some());

    let frame = frame.unwrap().unwrap();
    assert!(frame.is_data());
}

#[test]
fn test_body_ext_map_frame() {
    let data = Bytes::from("test");
    let full = Full::new(data);

    let _mapped = full.map_frame(|frame| frame);
}

#[test]
fn test_body_ext_map_err() {
    let data = Bytes::from("test");
    let full = Full::new(data);

    let _mapped = full.map_err(|e| e);
}

#[test]
fn test_body_ext_boxed() {
    let data = Bytes::from("test");
    let full = Full::new(data);

    let _boxed = full.boxed();
}

#[test]
fn test_body_ext_boxed_unsync() {
    let data = Bytes::from("test");
    let full = Full::new(data);

    let _boxed = full.boxed_unsync();
}

// Limited tests
#[test]
fn test_limited_new() {
    let full = Full::new(Bytes::from("test"));
    let limited = Limited::new(full, 10);
    assert!(!limited.is_end_stream());
}

#[tokio::test]
async fn test_limited_within_limit() {
    let data = Bytes::from("test");
    let full = Full::new(data.clone());
    let limited = Limited::new(full, 100);

    let collected = limited.collect().await.unwrap();
    let bytes = collected.to_bytes();
    assert_eq!(bytes, data);
}

#[tokio::test]
async fn test_limited_exceeds_limit() {
    let data = Bytes::from("test data");
    let full = Full::new(data);
    let limited = Limited::new(full, 4);

    let result = limited.collect().await;
    assert!(result.is_err());
}
