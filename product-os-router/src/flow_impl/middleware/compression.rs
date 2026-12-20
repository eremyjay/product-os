//! Streaming response compression for native Flow.

mod native {
    use super::super::super::core::body::{Body, Response};
    use crate::Request;
    use product_os_http_body::Body as HttpBody;
    use std::boxed::Box;
    use std::{
        convert::Infallible,
        future::Future,
        pin::Pin,
        task::{Context, Poll},
    };
    use tower::{Layer, Service};
    use tower_http::compression::{
        predicate::{NotForContentType, Predicate},
        Compression,
    };

    #[derive(Clone)]
    pub struct CompressionConfig {
        pub min_size: usize,
        pub gzip: bool,
        pub brotli: bool,
        pub zstd: bool,
    }

    impl Default for CompressionConfig {
        fn default() -> Self {
            Self {
                min_size: 256,
                gzip: true,
                brotli: true,
                zstd: true,
            }
        }
    }

    #[derive(Clone)]
    pub struct CompressionLayer {
        config: CompressionConfig,
    }

    impl CompressionLayer {
        pub fn new(config: CompressionConfig) -> Self {
            Self { config }
        }
    }

    impl Default for CompressionLayer {
        fn default() -> Self {
            Self::new(CompressionConfig::default())
        }
    }

    #[derive(Clone)]
    pub struct SizePredicate(usize);

    impl Predicate for SizePredicate {
        fn should_compress<B: HttpBody>(&self, response: &product_os_http::Response<B>) -> bool {
            let size = response.body().size_hint().exact();
            size.map_or(true, |size| size >= self.0 as u64)
                && NotForContentType::GRPC.should_compress(response)
                && NotForContentType::IMAGES.should_compress(response)
                && NotForContentType::SSE.should_compress(response)
        }
    }

    #[derive(Clone)]
    pub struct CompressionService<S> {
        inner: Compression<S, SizePredicate>,
    }

    impl<S> Layer<S> for CompressionLayer {
        type Service = CompressionService<S>;
        fn layer(&self, inner: S) -> Self::Service {
            let inner = Compression::new(inner)
                .gzip(self.config.gzip)
                .br(self.config.brotli)
                .zstd(self.config.zstd)
                .deflate(false)
                .compress_when(SizePredicate(self.config.min_size));
            CompressionService { inner }
        }
    }

    impl<S> Service<Request<Body>> for CompressionService<S>
    where
        S: Service<Request<Body>, Response = Response, Error = Infallible>,
        S::Future: Send + 'static,
    {
        type Response = Response;
        type Error = Infallible;
        type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;
        fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
            self.inner.poll_ready(cx)
        }
        fn call(&mut self, request: Request<Body>) -> Self::Future {
            let future = self.inner.call(request);
            Box::pin(async move {
                let mut response = future.await?;
                let varies_on_encoding = response.headers().get_all("vary").iter().any(|value| {
                    value.to_str().ok().is_some_and(|value| {
                        value.split(',').any(|name| {
                            let name = name.trim();
                            name == "*" || name.eq_ignore_ascii_case("accept-encoding")
                        })
                    })
                });
                if !varies_on_encoding {
                    response.headers_mut().append(
                        "vary",
                        product_os_http::HeaderValue::from_static("Accept-Encoding"),
                    );
                }
                #[cfg(not(feature = "flow_axum_compat"))]
                let response = response.map(Body::from_body);
                #[cfg(feature = "flow_axum_compat")]
                let response = response.map(Body::new);
                Ok(response)
            })
        }
    }
}

pub use native::*;
