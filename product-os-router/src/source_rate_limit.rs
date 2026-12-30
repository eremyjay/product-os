//! Bounded per-source abuse protection for authentication routes.
//! Forwarding headers are never trusted here. A host which has authenticated
//! its reverse proxy may insert `VerifiedClientIp` before this layer runs.
use crate::_real_std as std;
use crate::shared::{Body, ConnectInfo, Request, Response, ResponseBuilder};
use std::prelude::v1::*;
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
#[cfg(feature = "tower-compat")]
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};
#[cfg(feature = "tower-compat")]
use tower::{Layer, Service};

#[derive(Clone, Copy, Debug)]
pub struct VerifiedClientIp(pub IpAddr);

#[derive(Clone)]
pub struct SourceRateLimitLayer {
    prefixes: Arc<Vec<String>>,
    buckets: Arc<Mutex<HashMap<Option<IpAddr>, (Instant, u32)>>>,
    limit: u32,
    window: Duration,
    capacity: usize,
}
impl SourceRateLimitLayer {
    /// Shares a 120/minute source budget across the selected route prefixes.
    /// Missing peer metadata shares one bounded fallback bucket; it never
    /// disables protection. IPv4-mapped IPv6 addresses use the IPv4 bucket.
    pub fn authentication(prefixes: Vec<String>) -> Self {
        Self {
            prefixes: Arc::new(prefixes),
            buckets: Default::default(),
            limit: 120,
            window: Duration::from_secs(60),
            capacity: 10_000,
        }
    }
    fn permits(&self, request: &Request) -> bool {
        if !self
            .prefixes
            .iter()
            .any(|prefix| request.uri().path().starts_with(prefix))
        {
            return true;
        }
        let source = request
            .extensions()
            .get::<VerifiedClientIp>()
            .map(|ip| ip.0)
            .or_else(|| {
                request
                    .extensions()
                    .get::<ConnectInfo<SocketAddr>>()
                    .map(|peer| peer.0.ip())
            })
            .map(|ip| match ip {
                IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
                _ => ip,
            });
        let now = Instant::now();
        let Ok(mut buckets) = self.buckets.lock() else {
            return false;
        };
        if let Some((started, count)) = buckets.get_mut(&source) {
            if now.duration_since(*started) >= self.window {
                *started = now;
                *count = 0;
            }
            if *count >= self.limit {
                return false;
            }
            *count += 1;
            return true;
        }
        if buckets.len() >= self.capacity {
            buckets.retain(|_, (started, _)| now.duration_since(*started) < self.window);
            if buckets.len() >= self.capacity {
                return false;
            }
        }
        buckets.insert(source, (now, 1));
        true
    }
}
#[cfg(feature = "tower-compat")]
impl<S> Layer<S> for SourceRateLimitLayer {
    type Service = SourceRateLimitService<S>;
    fn layer(&self, inner: S) -> Self::Service {
        SourceRateLimitService {
            inner,
            limiter: self.clone(),
        }
    }
}
#[cfg(feature = "pathway")]
impl<S> product_os_pathway::ServiceWrapper<S> for SourceRateLimitLayer {
    type Service = SourceRateLimitService<S>;
    fn wrap(&self, inner: S) -> Self::Service {
        SourceRateLimitService {
            inner,
            limiter: self.clone(),
        }
    }
}
#[derive(Clone)]
pub struct SourceRateLimitService<S> {
    inner: S,
    limiter: SourceRateLimitLayer,
}
#[cfg(feature = "tower-compat")]
impl<S> Service<Request> for SourceRateLimitService<S>
where
    S: Service<Request, Response = Response> + Clone + Send + 'static,
    S::Future: Send + 'static,
    S::Error: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }
    fn call(&mut self, request: Request) -> Self::Future {
        if !self.limiter.permits(&request) {
            let response = rejected_response(self.limiter.window);
            return Box::pin(async move { Ok(response) });
        }
        let future = self.inner.call(request);
        Box::pin(future)
    }
}

fn rejected_response(window: Duration) -> Response {
    ResponseBuilder::default()
        .status(429)
        .header("retry-after", window.as_secs().to_string())
        .header("cache-control", "no-store")
        .header("content-type", "application/json")
        .body(Body::from("{\"error\":\"too_many_requests\"}"))
        .unwrap()
}

#[cfg(feature = "pathway")]
impl<S> product_os_pathway::Service<Request> for SourceRateLimitService<S>
where
    S: product_os_pathway::Service<Request, Response = Response>,
    for<'a> S::Future<'a>: Send,
    S::Error: 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future<'a>
        = product_os_pathway::SendBoxFuture<'a, Result<Response, Self::Error>>
    where
        Self: 'a,
        Request: 'a;

    fn execute<'a>(
        &'a self,
        request: Request,
        context: &'a product_os_pathway::RequestContext,
    ) -> Self::Future<'a>
    where
        Request: 'a,
    {
        if !self.limiter.permits(&request) {
            let response = rejected_response(self.limiter.window);
            return Box::pin(async move { Ok(response) });
        }
        Box::pin(self.inner.execute(request, context))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::_real_std::vec;
    use crate::shared::RequestBuilder;
    #[cfg(feature = "tower-compat")]
    use tower::ServiceExt;

    #[cfg(feature = "tower-compat")]
    fn source_request(peer: &str, forwarded: &str, verified: Option<&str>) -> Request {
        let mut request = RequestBuilder::default()
            .uri("/auth/login")
            .header("x-forwarded-for", forwarded)
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
        if let Some(verified) = verified {
            request
                .extensions_mut()
                .insert(VerifiedClientIp(verified.parse().unwrap()));
        }
        request
    }

    #[test]
    fn forged_forwarding_headers_cannot_reset_source_budget() {
        let mut limit = SourceRateLimitLayer::authentication(vec!["/auth/".into()]);
        limit.limit = 2;
        let mut req = RequestBuilder::default()
            .uri("/auth/login")
            .body(Body::empty())
            .unwrap();
        req.extensions_mut()
            .insert(ConnectInfo("192.0.2.1:1234".parse::<SocketAddr>().unwrap()));
        assert!(limit.permits(&req));
        req.headers_mut()
            .insert("x-forwarded-for", "192.0.2.99".parse().unwrap());
        assert!(limit.clone().permits(&req));
        assert!(!limit.permits(&req));
        req.extensions_mut()
            .insert(VerifiedClientIp("192.0.2.2".parse().unwrap()));
        assert!(limit.permits(&req));
        *req.uri_mut() = "/health".parse().unwrap();
        assert!(limit.permits(&req));
    }
    #[test]
    fn missing_peer_and_capacity_fail_closed_and_expired_slots_recover() {
        let mut limit = SourceRateLimitLayer::authentication(vec!["/".into()]);
        limit.limit = 1;
        limit.capacity = 1;
        let mut req = Request::new(Body::empty());
        assert!(limit.permits(&req));
        assert!(!limit.permits(&req));
        req.extensions_mut()
            .insert(VerifiedClientIp("192.0.2.1".parse().unwrap()));
        assert!(!limit.permits(&req));
        limit
            .buckets
            .lock()
            .unwrap()
            .values_mut()
            .for_each(|v| v.0 = Instant::now() - Duration::from_secs(61));
        assert!(limit.permits(&req));
    }

    #[test]
    #[cfg(feature = "tower-compat")]
    fn rate_limit_service_uses_verified_or_socket_peer_never_forwarding_headers() {
        futures::executor::block_on(async {
            let mut limiter = SourceRateLimitLayer::authentication(vec!["/auth/".into()]);
            limiter.limit = 1;
            let inner = tower::service_fn(|_| async {
                Ok::<_, std::convert::Infallible>(Response::new(Body::empty()))
            });
            let service = limiter.layer(inner);

            let response = service
                .clone()
                .oneshot(source_request("192.0.2.1:1000", "198.51.100.9", None))
                .await
                .unwrap();
            assert_eq!(response.status(), 200);

            let response = service
                .clone()
                .oneshot(source_request("192.0.2.1:1000", "203.0.113.8", None))
                .await
                .unwrap();
            assert_eq!(response.status(), 429);
            assert_eq!(response.headers()["cache-control"], "no-store");

            let response = service
                .clone()
                .oneshot(source_request("192.0.2.2:1000", "203.0.113.8", None))
                .await
                .unwrap();
            assert_eq!(response.status(), 200);

            let response = service
                .clone()
                .oneshot(source_request(
                    "192.0.2.1:1000",
                    "198.51.100.9",
                    Some("203.0.113.5"),
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), 200);

            let response = service
                .oneshot(source_request(
                    "192.0.2.2:1000",
                    "203.0.113.99",
                    Some("203.0.113.5"),
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), 429);
        });
    }
}
