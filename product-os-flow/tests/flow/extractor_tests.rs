use product_os_flow::flow_impl::extractors::context::RequestId;
use product_os_flow::flow_impl::extractors::trace_context::TraceContext;
use product_os_flow::FromRequestParts;
use product_os_flow::Request;

#[test]
fn test_request_id_from_header() {
    futures::executor::block_on(async {
        let req = Request::builder()
            .header("x-request-id", "custom-id-123")
            .body(())
            .unwrap();

        let (mut parts, _body) = req.into_parts();
        let id = RequestId::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        assert_eq!(id.0, "custom-id-123");
    });
}

#[test]
fn test_request_id_generated_when_missing() {
    futures::executor::block_on(async {
        let req = Request::builder().body(()).unwrap();
        let (mut parts, _body) = req.into_parts();
        let id = RequestId::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        assert!(id.0.starts_with("flow-"));
    });
}

#[test]
fn test_request_id_monotonic() {
    futures::executor::block_on(async {
        let req1 = Request::builder().body(()).unwrap();
        let (mut parts1, _) = req1.into_parts();
        let id1 = RequestId::from_request_parts(&mut parts1, &())
            .await
            .unwrap();

        let req2 = Request::builder().body(()).unwrap();
        let (mut parts2, _) = req2.into_parts();
        let id2 = RequestId::from_request_parts(&mut parts2, &())
            .await
            .unwrap();

        assert_ne!(id1.0, id2.0);
    });
}

#[test]
fn test_trace_context_valid_header() {
    futures::executor::block_on(async {
        let req = Request::builder()
            .header(
                "traceparent",
                "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01",
            )
            .body(())
            .unwrap();

        let (mut parts, _) = req.into_parts();
        let ctx = TraceContext::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        assert_eq!(ctx.version, 0);
        assert_eq!(ctx.trace_id, "0af7651916cd43dd8448eb211c80319c");
        assert_eq!(ctx.parent_id, "b7ad6b7169203331");
        assert_eq!(ctx.trace_flags, 1);
        assert!(ctx.trace_state.is_none());
    });
}

#[test]
fn test_trace_context_with_tracestate() {
    futures::executor::block_on(async {
        let req = Request::builder()
            .header(
                "traceparent",
                "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01",
            )
            .header("tracestate", "rojo=00f067aa0ba902b7")
            .body(())
            .unwrap();

        let (mut parts, _) = req.into_parts();
        let ctx = TraceContext::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        assert_eq!(ctx.trace_state.as_deref(), Some("rojo=00f067aa0ba902b7"));
    });
}

#[test]
fn test_trace_context_missing_header() {
    futures::executor::block_on(async {
        let req = Request::builder().body(()).unwrap();
        let (mut parts, _) = req.into_parts();
        let result = TraceContext::from_request_parts(&mut parts, &()).await;
        assert!(result.is_err());
    });
}

#[test]
fn test_trace_context_invalid_format() {
    futures::executor::block_on(async {
        let req = Request::builder()
            .header("traceparent", "invalid-header")
            .body(())
            .unwrap();

        let (mut parts, _) = req.into_parts();
        let result = TraceContext::from_request_parts(&mut parts, &()).await;
        assert!(result.is_err());
    });
}
