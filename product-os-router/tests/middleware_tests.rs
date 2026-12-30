//! Unit tests for middleware traits and implementations

#[cfg(feature = "tower-middleware")]
mod middleware_tests {
    use product_os_http::{Request, Response};
    use product_os_http_body::BodyBytes;
    use product_os_router::middleware::*;
    use product_os_router::Layer;
    use std::sync::Arc;

    struct TestMiddleware;

    impl ProductOSMiddleware for TestMiddleware {}

    #[async_trait::async_trait]
    impl ProductOSMiddlewareAsync for TestMiddleware {
        async fn before(&self, request: Request<BodyBytes>) -> BeforeResult {
            BeforeResult::Result(request)
        }

        async fn after(
            &self,
            response: Response<BodyBytes>,
            _request_data: RequestData,
        ) -> Response<BodyBytes> {
            response
        }

        async fn success(
            &self,
            response: Response<BodyBytes>,
            _request_data: RequestData,
        ) -> Response<BodyBytes> {
            response
        }

        async fn failure(
            &self,
            response: Response<BodyBytes>,
            _request_data: RequestData,
        ) -> Response<BodyBytes> {
            response
        }

        async fn error(&self) -> Response<BodyBytes> {
            Response::builder()
                .status(500)
                .body(BodyBytes::from("error"))
                .unwrap()
        }

        async fn before_product_os_response(&self, request: Request<BodyBytes>) -> BeforeResult {
            BeforeResult::Result(request)
        }

        async fn after_product_os_response(
            &self,
            response: product_os_request::ProductOSResponse<BodyBytes>,
            _request_data: RequestData,
        ) -> Response<BodyBytes> {
            let (parts, body) = response.try_parts().expect("response not consumed");
            Response::from_parts(parts, body)
        }
    }

    #[tokio::test]
    async fn test_middleware_async_before_result() {
        use tower::{Service, ServiceExt};

        let middleware = Arc::new(TestMiddleware);
        let service = tower::service_fn(|_req: Request<BodyBytes>| async {
            Ok::<_, std::convert::Infallible>(
                Response::builder()
                    .status(200)
                    .body(BodyBytes::from("OK"))
                    .unwrap(),
            )
        });

        let layer = MiddlewareHandlerAsyncLayer::new(middleware);
        let mut middleware_service = layer.layer(service);

        let request = Request::builder()
            .uri("/test")
            .body(BodyBytes::from(""))
            .unwrap();

        let response: Response<BodyBytes> = middleware_service
            .ready()
            .await
            .unwrap()
            .call(request)
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
    }

    #[test]
    fn test_request_data_new() {
        let data = RequestData::new();
        assert!(matches!(data.method, product_os_request::Method::GET));
    }

    struct TestSyncMiddleware;

    impl ProductOSMiddleware for TestSyncMiddleware {}

    impl ProductOSMiddlewareSync for TestSyncMiddleware {
        fn before(&self, request: Request<BodyBytes>) -> BeforeResult {
            BeforeResult::Result(request)
        }

        fn after(
            &self,
            response: Response<BodyBytes>,
            _request_data: RequestData,
        ) -> Response<BodyBytes> {
            response
        }

        fn success(
            &self,
            response: Response<BodyBytes>,
            _request_data: RequestData,
        ) -> Response<BodyBytes> {
            response
        }

        fn failure(
            &self,
            response: Response<BodyBytes>,
            _request_data: RequestData,
        ) -> Response<BodyBytes> {
            response
        }

        fn error(&self) -> Response<BodyBytes> {
            Response::builder()
                .status(500)
                .body(BodyBytes::from("error"))
                .unwrap()
        }

        fn before_product_os_response(&self, request: Request<BodyBytes>) -> BeforeResult {
            BeforeResult::Result(request)
        }

        fn after_product_os_response(
            &self,
            response: product_os_request::ProductOSResponse<BodyBytes>,
            _request_data: RequestData,
        ) -> Response<BodyBytes> {
            let (parts, body) = response.try_parts().expect("response not consumed");
            Response::from_parts(parts, body)
        }
    }

    #[tokio::test]
    async fn test_middleware_sync_before_result() {
        use tower::{Service, ServiceExt};

        let middleware = Arc::new(TestSyncMiddleware);
        let service = tower::service_fn(|_req: Request<BodyBytes>| async {
            Ok::<_, std::convert::Infallible>(
                Response::builder()
                    .status(200)
                    .body(BodyBytes::from("OK"))
                    .unwrap(),
            )
        });

        let layer = MiddlewareHandlerLayer::new(middleware);
        let mut middleware_service = layer.layer(service);

        let request = Request::builder()
            .uri("/test")
            .body(BodyBytes::from(""))
            .unwrap();

        let response: Response<BodyBytes> = middleware_service
            .ready()
            .await
            .unwrap()
            .call(request)
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
    }
}
