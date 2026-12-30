//! Server-owned security policy shared by cloned routers and active listeners.
use product_os_router::backend::{
    from_fn, Body, HeaderMap, HeaderValue, Next, ProductOSRouter, Request, Response, StatusCode,
};
use product_os_security::Security;
use std::sync::{Arc, RwLock};

#[derive(Clone)]
pub(crate) struct SecurityPolicy(Arc<RwLock<Policy>>);

#[derive(Default)]
struct Policy {
    headers: HeaderMap,
    invalid: bool,
    #[cfg(any(feature = "csrf", feature = "tower-csrf"))]
    csrf: Option<product_os_router::backend::CsrfConfig>,
}

impl SecurityPolicy {
    pub(crate) fn new() -> Self {
        Self(Arc::new(RwLock::new(Policy::default())))
    }

    pub(crate) fn update(
        &self,
        security: Option<&Security>,
        host: &str,
        secure: bool,
        invalid: bool,
    ) {
        let Ok(mut policy) = self.0.write() else {
            return;
        };
        let mut next = Policy {
            invalid,
            ..Policy::default()
        };
        if let Some(_security) = security.filter(|security| security.enable) {
            let mut add = |name: &'static str, value: &str| {
                if let Ok(value) = HeaderValue::from_str(value) {
                    next.headers.insert(name, value);
                }
            };
            #[cfg(feature = "cspolicy")]
            {
                let config = _security
                    .csp
                    .as_ref()
                    .map_or_else(product_os_security::CSPConfig::new, Clone::clone);
                let value = crate::csp::ContentSecurityPolicy::from_csp_config(&config).get_csp();
                add("content-security-policy", &value);
            }
            add("cross-origin-embedder-policy", "require-corp");
            add("cross-origin-opener-policy", "same-origin");
            add("referrer-policy", "strict-origin-when-cross-origin");
            if secure {
                add(
                    "strict-transport-security",
                    "max-age=86400; includeSubDomains; preload",
                );
            }
            add("x-content-type-options", "nosniff");
            add("x-powered-by", host);
            #[cfg(any(feature = "csrf", feature = "tower-csrf"))]
            if _security.csrf {
                next.csrf = Some(policy.csrf.clone().unwrap_or_default().with_secure(secure));
            }
        }
        *policy = next;
    }

    pub(crate) fn install<S: Clone + Send + Sync + 'static>(
        &self,
        router: &mut ProductOSRouter<S>,
    ) {
        let policy = self.clone();
        let wrapper = from_fn(move |mut request: Request<Body>, next: Next| {
            let policy = policy.clone();
            async move {
                let snapshot = {
                    let Ok(snapshot) = policy.0.read() else {
                        return Response::builder()
                            .status(StatusCode::INTERNAL_SERVER_ERROR)
                            .body(Body::empty())
                            .unwrap();
                    };
                    if snapshot.invalid {
                        return Response::builder()
                            .status(StatusCode::INTERNAL_SERVER_ERROR)
                            .body(Body::empty())
                            .unwrap();
                    }
                    #[cfg(any(feature = "csrf", feature = "tower-csrf"))]
                    {
                        (snapshot.headers.clone(), snapshot.csrf.clone())
                    }
                    #[cfg(not(any(feature = "csrf", feature = "tower-csrf")))]
                    {
                        snapshot.headers.clone()
                    }
                };
                #[cfg(any(feature = "csrf", feature = "tower-csrf"))]
                let (headers, csrf) = snapshot;
                #[cfg(not(any(feature = "csrf", feature = "tower-csrf")))]
                let headers = snapshot;
                #[cfg(any(feature = "csrf", feature = "tower-csrf"))]
                let csrf_valid = csrf.as_ref().is_none_or(|csrf| {
                    let valid = csrf.request_is_valid(&request);
                    csrf.prepare_request(&mut request);
                    valid
                });
                #[cfg(any(feature = "csrf", feature = "tower-csrf"))]
                let csrf_token = request
                    .extensions()
                    .get::<product_os_router::CsrfToken>()
                    .cloned();
                #[cfg(not(any(feature = "csrf", feature = "tower-csrf")))]
                let _ = &mut request;
                #[cfg(any(feature = "csrf", feature = "tower-csrf"))]
                let mut response = if csrf_valid {
                    next.run(request).await
                } else {
                    Response::builder()
                        .status(StatusCode::FORBIDDEN)
                        .body(Body::empty())
                        .unwrap()
                };
                #[cfg(not(any(feature = "csrf", feature = "tower-csrf")))]
                let mut response = next.run(request).await;
                for (name, value) in headers.iter() {
                    if !response.headers().contains_key(name) {
                        response.headers_mut().insert(name.clone(), value.clone());
                    }
                }
                #[cfg(any(feature = "csrf", feature = "tower-csrf"))]
                if let Some(token) = csrf_token {
                    let already_set =
                        response
                            .headers()
                            .get_all("set-cookie")
                            .iter()
                            .any(|value| {
                                value
                                    .to_str()
                                    .ok()
                                    .is_some_and(|value| value.starts_with("Csrf_Token="))
                            });
                    if !already_set {
                        token.append_cookie(response.headers_mut());
                    }
                }
                response
            }
        });
        #[cfg(feature = "tower-compat")]
        router.add_backend_middleware(wrapper);
        #[cfg(not(feature = "tower-compat"))]
        router.add_pathway_wrapper(wrapper, |_: &Request<Body>| {
            product_os_router::pathway::RequestContext::new()
        });
    }
}
