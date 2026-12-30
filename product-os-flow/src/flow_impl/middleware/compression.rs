//! Response compression for Pathway and Tower service profiles.

#[cfg(feature = "compression")]
mod pathway {
    use crate::{Request, Response};
    use async_compression::tokio::bufread::{
        BrotliEncoder, DeflateEncoder, GzipEncoder, ZstdEncoder,
    };
    use futures_util::TryStreamExt;
    use pin_project::pin_project;
    use product_os_http::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, VARY};
    use product_os_http::{HeaderValue, Method, StatusCode};
    use product_os_http_body::{Body as _, BodyBytes, BodyExt};
    use std::{
        future::Future,
        io,
        pin::Pin,
        task::{Context, Poll},
    };
    use tokio::io::{AsyncRead, BufReader};
    use tokio_util::io::{ReaderStream, StreamReader};

    type FlowRequest = Request<BodyBytes>;
    type FlowResponse = Response<BodyBytes>;

    /// Selects which response encodings the wrapper may produce.
    #[derive(Clone, Debug)]
    pub struct CompressionConfig {
        /// Responses with a known body size below this value are left intact.
        pub min_size: usize,
        /// Enable gzip encoding.
        pub gzip: bool,
        /// Enable Brotli encoding.
        pub brotli: bool,
        /// Enable zstd encoding.
        pub zstd: bool,
        /// Enable deflate encoding.
        pub deflate: bool,
    }

    impl Default for CompressionConfig {
        fn default() -> Self {
            Self {
                min_size: 256,
                gzip: true,
                brotli: true,
                zstd: true,
                deflate: true,
            }
        }
    }

    /// Pathway wrapper that negotiates and streams compressed response bodies.
    #[derive(Clone, Debug, Default)]
    pub struct CompressionWrapper {
        config: CompressionConfig,
    }

    impl CompressionWrapper {
        /// Build a wrapper with the supplied codec and size policy.
        pub fn new(config: CompressionConfig) -> Self {
            Self { config }
        }
    }

    impl<S> product_os_pathway::ServiceWrapper<S> for CompressionWrapper {
        type Service = CompressionService<S>;

        fn wrap(&self, inner: S) -> Self::Service {
            CompressionService {
                inner,
                config: self.config.clone(),
            }
        }
    }

    /// Service produced by [`CompressionWrapper`].
    #[derive(Clone, Debug)]
    pub struct CompressionService<S> {
        inner: S,
        config: CompressionConfig,
    }

    #[derive(Clone, Copy)]
    enum Encoding {
        Brotli,
        Zstd,
        Gzip,
        Deflate,
    }

    #[pin_project]
    /// Future returned by [`CompressionService`].
    pub struct CompressionFuture<F> {
        #[pin]
        inner: F,
        encoding: Option<Encoding>,
        min_size: usize,
        head_request: bool,
    }

    impl<F, E> Future for CompressionFuture<F>
    where
        F: Future<Output = Result<FlowResponse, E>>,
    {
        type Output = Result<FlowResponse, E>;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            let this = self.project();
            match this.inner.poll(cx) {
                Poll::Ready(Ok(response)) => Poll::Ready(Ok(compress_response(
                    response,
                    *this.encoding,
                    *this.min_size,
                    *this.head_request,
                ))),
                Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
                Poll::Pending => Poll::Pending,
            }
        }
    }

    impl<S> product_os_pathway::Service<FlowRequest> for CompressionService<S>
    where
        S: product_os_pathway::Service<FlowRequest, Response = FlowResponse>,
        for<'a> S::Future<'a>: Send,
    {
        type Response = FlowResponse;
        type Error = S::Error;
        type Future<'a>
            = CompressionFuture<S::Future<'a>>
        where
            Self: 'a,
            FlowRequest: 'a;

        fn execute<'a>(
            &'a self,
            request: FlowRequest,
            context: &'a product_os_pathway::RequestContext,
        ) -> Self::Future<'a>
        where
            FlowRequest: 'a,
        {
            let encoding = request
                .headers()
                .get(ACCEPT_ENCODING)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| select_encoding(value, &self.config));
            let head_request = request.method() == Method::HEAD;
            CompressionFuture {
                inner: self.inner.execute(request, context),
                encoding,
                min_size: self.config.min_size,
                head_request,
            }
        }
    }

    fn select_encoding(value: &str, config: &CompressionConfig) -> Option<Encoding> {
        let mut qualities = std::collections::HashMap::<String, f32>::new();
        for part in value.split(',') {
            let mut pieces = part.trim().split(';');
            let coding = pieces.next().unwrap_or_default().trim();
            if coding.is_empty() {
                continue;
            }
            let mut quality = 1.0;
            for parameter in pieces {
                let Some((name, value)) = parameter.trim().split_once('=') else {
                    continue;
                };
                if name.trim().eq_ignore_ascii_case("q") {
                    quality = value
                        .trim()
                        .parse::<f32>()
                        .ok()
                        .filter(|quality| (0.0..=1.0).contains(quality))
                        .unwrap_or(0.0);
                    break;
                }
            }
            qualities
                .entry(coding.to_ascii_lowercase())
                .and_modify(|current| *current = current.max(quality))
                .or_insert(quality);
        }

        let wildcard = qualities.get("*").copied().unwrap_or(0.0);
        [
            ("br", config.brotli, Encoding::Brotli),
            ("zstd", config.zstd, Encoding::Zstd),
            ("gzip", config.gzip, Encoding::Gzip),
            ("deflate", config.deflate, Encoding::Deflate),
        ]
        .into_iter()
        .enumerate()
        .filter_map(|(preference, (name, enabled, encoding))| {
            let quality = qualities.get(name).copied().unwrap_or(wildcard);
            (enabled && quality > 0.0).then_some((quality, preference, encoding))
        })
        .max_by(|left, right| {
            left.0
                .total_cmp(&right.0)
                .then_with(|| right.1.cmp(&left.1))
        })
        .map(|(_, _, encoding)| encoding)
    }

    fn compress_response(
        mut response: FlowResponse,
        encoding: Option<Encoding>,
        min_size: usize,
        head_request: bool,
    ) -> FlowResponse {
        append_vary_encoding(response.headers_mut());
        let Some(encoding) = encoding else {
            return response;
        };
        if head_request
            || response.status().is_informational()
            || matches!(
                response.status(),
                StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED
            )
            || response.headers().contains_key(CONTENT_ENCODING)
            || response.headers().contains_key("content-range")
            || response
                .headers()
                .get("cache-control")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.to_ascii_lowercase().contains("no-transform"))
            || response
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok())
                .is_some_and(is_non_compressible_content_type)
            || response
                .body()
                .size_hint()
                .exact()
                .is_some_and(|size| size < min_size as u64)
        {
            return response;
        }

        let coding = match encoding {
            Encoding::Brotli => "br",
            Encoding::Zstd => "zstd",
            Encoding::Gzip => "gzip",
            Encoding::Deflate => "deflate",
        };
        let body = response.body_mut();
        let source = std::mem::replace(body, BodyBytes::empty());
        let input = source
            .into_data_stream()
            .map_err(|error| io::Error::other(error));
        let reader = BufReader::new(StreamReader::new(input));
        let encoded: Pin<Box<dyn AsyncRead + Send>> = match encoding {
            Encoding::Brotli => Box::pin(BrotliEncoder::new(reader)),
            Encoding::Zstd => Box::pin(ZstdEncoder::new(reader)),
            Encoding::Gzip => Box::pin(GzipEncoder::new(reader)),
            Encoding::Deflate => Box::pin(DeflateEncoder::new(reader)),
        };
        *body = BodyBytes::new_stream(ReaderStream::new(encoded));
        response
            .headers_mut()
            .insert(CONTENT_ENCODING, HeaderValue::from_static(coding));
        response.headers_mut().remove(CONTENT_LENGTH);
        response
    }

    fn append_vary_encoding(headers: &mut product_os_http::HeaderMap) {
        let already_varies = headers.get_all(VARY).iter().any(|value| {
            value.to_str().ok().is_some_and(|value| {
                value.split(',').any(|name| {
                    let name = name.trim();
                    name == "*" || name.eq_ignore_ascii_case("accept-encoding")
                })
            })
        });
        if !already_varies {
            headers.append(VARY, HeaderValue::from_static("Accept-Encoding"));
        }
    }

    fn is_non_compressible_content_type(value: &str) -> bool {
        let value = value.to_ascii_lowercase();
        value.starts_with("image/")
            || value.starts_with("audio/")
            || value.starts_with("video/")
            || value.starts_with("application/grpc")
            || value.starts_with("text/event-stream")
    }
}

#[cfg(feature = "compression")]
pub use pathway::{CompressionConfig, CompressionFuture, CompressionService, CompressionWrapper};

#[cfg(feature = "tower-compression")]
mod tower {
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

    /// Tower profile settings for response compression.
    #[derive(Clone)]
    pub struct TowerCompressionConfig {
        /// Responses with a known body size below this value are left intact.
        pub min_size: usize,
        /// Enable gzip encoding.
        pub gzip: bool,
        /// Enable Brotli encoding.
        pub brotli: bool,
        /// Enable zstd encoding.
        pub zstd: bool,
        /// Enable deflate encoding.
        pub deflate: bool,
    }

    impl Default for TowerCompressionConfig {
        fn default() -> Self {
            Self {
                min_size: 256,
                gzip: true,
                brotli: true,
                zstd: true,
                deflate: false,
            }
        }
    }

    /// Tower layer that streams compressed responses.
    #[derive(Clone)]
    pub struct TowerCompressionLayer {
        config: TowerCompressionConfig,
    }

    impl TowerCompressionLayer {
        /// Build a Tower compression layer.
        pub fn new(config: TowerCompressionConfig) -> Self {
            Self { config }
        }
    }

    impl Default for TowerCompressionLayer {
        fn default() -> Self {
            Self::new(TowerCompressionConfig::default())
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
    pub struct TowerCompressionService<S> {
        inner: Compression<S, SizePredicate>,
    }

    impl<S> Layer<S> for TowerCompressionLayer {
        type Service = TowerCompressionService<S>;
        fn layer(&self, inner: S) -> Self::Service {
            let inner = Compression::new(inner)
                .gzip(self.config.gzip)
                .br(self.config.brotli)
                .zstd(self.config.zstd)
                .deflate(self.config.deflate)
                .compress_when(SizePredicate(self.config.min_size));
            TowerCompressionService { inner }
        }
    }

    impl<S> Service<Request<Body>> for TowerCompressionService<S>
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
            Box::pin(async move { Ok(into_flow_response(future.await?)) })
        }
    }

    fn into_flow_response<B>(mut response: product_os_http::Response<B>) -> Response
    where
        B: HttpBody<Data = product_os_http_body::Bytes> + Send + Sync + 'static,
        B::Error: core::fmt::Display,
    {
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
        response.map(Body::from_body)
    }
}

#[cfg(feature = "tower-compression")]
pub use tower::{TowerCompressionConfig, TowerCompressionLayer, TowerCompressionService};
