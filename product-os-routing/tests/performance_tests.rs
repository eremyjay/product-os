#![cfg(feature = "legacy-api")]
//! Performance-related tests

#[cfg(feature = "framework_flow")]
mod flow_performance {
    use product_os_routing::flow_impl::performance::*;

    #[test]
    fn test_buffer_pooling() {
        // Get and return buffers
        let buf1 = buffer_pool::get_buffer(1024);
        assert!(buf1.capacity() >= 1024);
        buffer_pool::return_buffer(buf1);

        let buf2 = buffer_pool::get_buffer(2048);
        assert!(buf2.capacity() >= 2048);
        buffer_pool::return_buffer(buf2);

        // Test string pooling
        let s1 = buffer_pool::get_string(512);
        assert!(s1.capacity() >= 512);
        buffer_pool::return_string(s1);
    }

    #[test]
    fn test_pooled_buffer_guard() {
        let mut buf = buffer_pool::PooledBuffer::new(2048);
        buf.extend_from_slice(b"test data");
        assert_eq!(&buf[..9], b"test data");
        // Buffer automatically returned when dropped
    }

    #[test]
    fn test_simd_find_byte() {
        let haystack = b"hello world";
        assert_eq!(simd::find_byte(haystack, b' '), Some(5));
        assert_eq!(simd::find_byte(haystack, b'x'), None);
        assert_eq!(simd::find_byte(haystack, b'h'), Some(0));
        assert_eq!(simd::find_byte(haystack, b'd'), Some(10));
    }

    #[test]
    fn test_simd_count_byte() {
        let data = b"hello";
        assert_eq!(simd::count_byte(data, b'l'), 2);
        assert_eq!(simd::count_byte(data, b'x'), 0);
        assert_eq!(simd::count_byte(data, b'h'), 1);
    }

    #[test]
    fn test_simd_is_ascii() {
        assert!(simd::is_ascii(b"hello world"));
        assert!(simd::is_ascii(b"123"));
        assert!(simd::is_ascii(b""));
    }

    #[test]
    fn test_simd_path_separators() {
        let path = b"/api/v1/users/123";
        let positions = simd::find_path_separators(path);
        assert_eq!(positions, vec![0, 4, 7, 13]);

        let no_slashes = b"nopath";
        let empty = simd::find_path_separators(no_slashes);
        assert_eq!(empty, Vec::<usize>::new());
    }

    #[test]
    fn test_simd_case_insensitive_compare() {
        assert!(simd::ascii_eq_ignore_case(b"Hello", b"hello"));
        assert!(simd::ascii_eq_ignore_case(b"API", b"api"));
        assert!(simd::ascii_eq_ignore_case(b"TeSt", b"test"));
        assert!(!simd::ascii_eq_ignore_case(b"hello", b"world"));
        assert!(!simd::ascii_eq_ignore_case(b"hi", b"hello"));
    }

    #[test]
    fn test_simd_url_decode() {
        let mut output = Vec::new();

        simd::url_decode_inplace(b"hello%20world", &mut output).unwrap();
        assert_eq!(&output, b"hello world");

        output.clear();
        simd::url_decode_inplace(b"test+value", &mut output).unwrap();
        assert_eq!(&output, b"test value");

        output.clear();
        simd::url_decode_inplace(b"no%2Fslash", &mut output).unwrap();
        assert_eq!(&output, b"no/slash");
    }

    #[test]
    fn test_radix_tree_basic() {
        use product_os_routing::flow_impl::core::RadixTree;

        let mut tree = RadixTree::new();
        tree.insert("/api/users", "users_handler");
        tree.insert("/api/posts", "posts_handler");
        tree.insert("/api/users/:id", "user_handler");

        assert_eq!(
            tree.lookup("/api/users").map(|(v, _)| v),
            Some("users_handler")
        );
        assert_eq!(
            tree.lookup("/api/posts").map(|(v, _)| v),
            Some("posts_handler")
        );
        assert_eq!(
            tree.lookup("/api/users/123").map(|(v, _)| v),
            Some("user_handler")
        );
        assert!(tree.lookup("/notfound").is_none());
    }

    #[test]
    fn test_radix_tree_wildcard() {
        use product_os_routing::flow_impl::core::RadixTree;

        let mut tree = RadixTree::new();
        tree.insert("/files/*path", "file_handler");

        assert_eq!(
            tree.lookup("/files/doc.txt").map(|(v, _)| v),
            Some("file_handler")
        );
        assert_eq!(
            tree.lookup("/files/a/b/c").map(|(v, _)| v),
            Some("file_handler")
        );
    }
}

// Benchmark-style tests (not real benchmarks, just comparative tests)
#[test]
fn test_route_registration_overhead() {
    use product_os_routing::ProductOSRouter;
    use std::time::Instant;

    async fn handler() -> &'static str {
        "test"
    }

    let start = Instant::now();
    let mut router = ProductOSRouter::new();

    // Register many routes
    for i in 0..100 {
        router.add_backend_get(&format!("/route{}", i), handler);
    }

    let elapsed = start.elapsed();
    println!("Registered 100 routes in {:?}", elapsed);

    // Just verify it doesn't take an unreasonable amount of time
    assert!(elapsed.as_secs() < 1, "Route registration took too long");
}
