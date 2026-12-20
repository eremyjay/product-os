// Tests for different feature combinations to ensure API stability

// Test with default features (std + stream)
#[cfg(all(feature = "std", feature = "stream"))]
mod default_features {
    use http_body::Body;
    use product_os_http_body::{BodyBytes, Bytes};

    #[test]
    fn test_default_features_available() {
        let body = BodyBytes::new(Bytes::from("test"));
        assert!(!body.is_end_stream());
    }

    #[test]
    fn test_http_body_available() {
        // http_body should be available with std feature
        use http_body::Body;
        let body = BodyBytes::empty();
        assert!(body.is_end_stream());
    }

    #[test]
    fn test_http_body_util_available() {
        use http_body_util::{Empty, Full};
        let _full = Full::new(Bytes::from("test"));
        let _empty = Empty::<Bytes>::new();
    }

    #[test]
    fn test_stream_features_available() {
        use futures_util::stream;
        use http_body::Body;

        let stream = stream::iter(vec![Ok::<_, std::io::Error>(Bytes::from("test"))]);
        let body = BodyBytes::new_stream(stream);
        assert!(!body.is_end_stream());
    }
}

// Test with std feature only (no stream)
#[cfg(all(feature = "std", not(feature = "stream")))]
mod std_only {
    use http_body::Body;
    use product_os_http_body::{BodyBytes, Bytes};

    #[test]
    fn test_std_features_available() {
        let body = BodyBytes::new(Bytes::from("test"));
        assert!(!body.is_end_stream());
    }

    #[test]
    fn test_http_body_available() {
        use http_body::Body;
        let body = BodyBytes::empty();
        assert!(body.is_end_stream());
    }
}

// Test with no_std (no default features)
#[cfg(not(feature = "std"))]
mod no_std {
    use product_os_http_body::{Body, Bytes, Empty, Full};

    #[test]
    fn test_no_std_features_available() {
        let full = Full::new(Bytes::from("test"));
        assert!(!full.is_end_stream());

        let empty = Empty::<Bytes>::new();
        assert!(empty.is_end_stream());
    }

    #[test]
    fn test_frame_available() {
        let frame = Frame::data(Bytes::from("test"));
        assert!(frame.is_data());
    }
}

// Test axum feature
#[cfg(feature = "axum")]
mod axum_integration {
    use axum_core::response::IntoResponse;
    use product_os_http_body::{BodyBytes, Bytes};

    #[test]
    fn test_axum_into_response() {
        let body = BodyBytes::new(Bytes::from("response"));
        let response = body.into_response();
        assert_eq!(response.status(), 200);
    }
}

// Test box_body feature
#[cfg(feature = "box_body")]
mod box_body {
    use http_body_util::combinators::BoxBody;
    use http_body_util::Full;
    use product_os_http_body::BodyError;
    use product_os_http_body::{BodyBytes, Bytes};

    #[test]
    fn test_box_body_from() {
        use http_body_util::BodyExt;

        let full = Full::new(Bytes::from("test"));
        let boxed: BoxBody<Bytes, BodyError> = full
            .map_err(|_: std::convert::Infallible| BodyError::Unknown)
            .boxed();
        let body = BodyBytes::from(boxed);

        // BoxBody doesn't implement is_end_stream without Body trait import
        drop(body);
    }

    #[test]
    fn test_box_body_from_stream() {
        use futures_util::stream;

        let stream = stream::iter(vec![
            Ok::<_, std::io::Error>(Bytes::from("chunk1")),
            Ok(Bytes::from("chunk2")),
        ]);

        let _body = BodyBytes::from_stream(stream);
        // Just ensure it compiles
    }
}

// Test incoming feature
#[cfg(feature = "incoming")]
mod incoming {
    use hyper::body::Incoming;
    use product_os_http_body::BodyBytes;

    // Incoming bodies require a live HTTP connection; check the conversion at compile time.
    #[test]
    fn test_incoming_type_available() {
        fn _accepts_incoming(incoming: Incoming) -> BodyBytes {
            BodyBytes::from(incoming)
        }
    }
}

// Test stream feature
#[cfg(feature = "stream")]
mod stream {
    use futures_util::stream;
    use product_os_http_body::{BodyBytes, Bytes};

    #[test]
    fn test_new_stream() {
        let stream = stream::iter(vec![
            Ok::<_, std::io::Error>(Bytes::from("chunk1")),
            Ok(Bytes::from("chunk2")),
        ]);

        let _body = BodyBytes::new_stream(stream);
        // Just ensure it compiles
    }

    // Note: DataStreamBody is not part of public API, so we can't test it directly
}

// Cross-feature integration tests
#[cfg(all(feature = "std", feature = "stream"))]
mod cross_feature {
    use http_body_util::BodyExt;
    use product_os_http_body::{BodyBytes, Bytes};

    #[tokio::test]
    async fn test_std_and_stream_together() {
        use futures_util::stream;

        let stream = stream::iter(vec![
            Ok::<_, std::io::Error>(Bytes::from("chunk1")),
            Ok(Bytes::from("chunk2")),
        ]);

        let body = BodyBytes::new_stream(stream);

        // Use http_body_util (std feature) with streaming body
        let collected = body.collect().await.unwrap();
        let bytes = collected.to_bytes();

        assert!(!bytes.is_empty());
    }
}

// Minimal feature test - ensure crate works with no features
#[cfg(not(any(
    feature = "std",
    feature = "stream",
    feature = "axum",
    feature = "box_body",
    feature = "incoming"
)))]
mod minimal {
    use product_os_http_body::{Body, Bytes, Empty, Full};

    #[test]
    fn test_minimal_features() {
        // With no features, we should still have the no_std types
        let full = Full::new(Bytes::from("test"));
        assert!(!full.is_end_stream());

        let empty = Empty::<Bytes>::new();
        assert!(empty.is_end_stream());

        let frame = Frame::data(Bytes::from("data"));
        assert!(frame.is_data());
    }
}

// Test that commonly used feature combinations work
#[test]
fn test_basic_functionality_always_available() {
    // These should work regardless of features
    use product_os_http_body::Bytes;

    let bytes = Bytes::from("test");
    assert_eq!(bytes.len(), 4);
}
