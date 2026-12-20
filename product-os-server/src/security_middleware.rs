//! Server-owned security policy shared by cloned routers and active listeners.
use product_os_routing::backend::{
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
    #[cfg(feature = "csrf")]
    csrf: Option<product_os_routing::backend::CsrfConfig>,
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
            #[cfg(feature = "csrf")]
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
        router.add_backend_middleware(from_fn(move |mut request: Request<Body>, next: Next| {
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
                    #[cfg(feature = "csrf")]
                    {
                        (snapshot.headers.clone(), snapshot.csrf.clone())
                    }
                    #[cfg(not(feature = "csrf"))]
                    {
                        snapshot.headers.clone()
                    }
                };
                #[cfg(feature = "csrf")]
                let (headers, csrf) = snapshot;
                #[cfg(not(feature = "csrf"))]
                let headers = snapshot;
                #[cfg(feature = "csrf")]
                if let Some(csrf) = csrf {
                    csrf.prepare_request(&mut request);
                }
                #[cfg(not(feature = "csrf"))]
                let _ = &mut request;
                let mut response = next.run(request).await;
                for (name, value) in headers.iter() {
                    if !response.headers().contains_key(name) {
                        response.headers_mut().insert(name.clone(), value.clone());
                    }
                }
                response
            }
        }));
    }
}
