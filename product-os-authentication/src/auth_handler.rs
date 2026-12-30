//! HTTP integration points for authentication.
//!
//! Passkey-enabled applications call [`PasskeyAuth::register_routes`] with the
//! `ProductOSRouter` owned by `ProductOSServer`, then call
//! [`require_passkey_session`] at the start of protected dashboard and API
//! handlers. Authentication routes remain public so that users can sign in.

#[cfg(feature = "passkeys")]
pub use crate::passkeys::{require_passkey_session, PasskeyAuth, PasskeyIdentity};

/// Install the shared source limiter through the selected Router backend.
#[cfg(any(feature = "capabilities_integration", feature = "passkeys"))]
pub(crate) fn install_source_limiter<S>(
    router: &mut product_os_router::ProductOSRouter<S>,
    limiter: product_os_router::SourceRateLimitLayer,
) where
    S: Clone + Send + Sync + 'static,
{
    #[cfg(all(
        feature = "pathway-service",
        feature = "framework_flow",
        not(feature = "framework_axum")
    ))]
    router.add_pathway_wrapper(limiter, |_| {
        product_os_router::pathway::RequestContext::new()
    });
    #[cfg(not(all(
        feature = "pathway-service",
        feature = "framework_flow",
        not(feature = "framework_axum")
    )))]
    router.add_shared_middleware(limiter);
}

/// Registers only the public login/account-bootstrap endpoints. Protected host
/// resources still require the host's authentication middleware.
#[cfg(feature = "capabilities_integration")]
pub fn register_routes(
    base_path: &str,
    router: &mut product_os_router::ProductOSRouter,
    feature: std::sync::Arc<dyn product_os_capabilities::Feature>,
) {
    use product_os_capabilities::What;
    use product_os_router::shared::{Json, MethodRouter, State};
    use product_os_router::SourceRateLimitLayer;
    let limiter = SourceRateLimitLayer::authentication(vec![format!(
        "{}/user/",
        base_path.trim_end_matches('/')
    )]);
    for suffix in [
        "user/create",
        "user/activate",
        "user/authenticate/init",
        "user/authenticate",
        "user/authenticate/verify",
    ] {
        let path = format!("{}/{}", base_path.trim_end_matches('/'), suffix);
        let action = path.clone();
        let dispatch =
            move |State(feature): State<std::sync::Arc<dyn product_os_capabilities::Feature>>,
                  Json(body): Json<serde_json::Value>| {
                let action = action.clone();
                async move {
                    feature
                        .request(&What::Characteristic(action), &Some(body), "")
                        .await
                }
            };
        router.add_route(
            &path,
            MethodRouter::new()
                .post(dispatch)
                .with_state(feature.clone()),
        );
    }
    install_source_limiter(router, limiter);
}
