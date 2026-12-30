//! Framework dispatch and coordinated startup for the HTTP/3 listener.

use crate::http3_server::Incoming;
use crate::response_body_observation::{HttpContext, ObservedBody};
use crate::{ConnectionId, ProductOSServer, ServerShutdown};
use hyper::{Request, Response};
use product_os_log_trace::LogTrace;
use std::net::SocketAddr;
use std::prelude::v1::*;

fn context(request: &mut Request<Incoming>, id: Option<ConnectionId>) -> HttpContext {
    *request.version_mut() = hyper::Version::HTTP_3;
    let context = HttpContext::from_request(request).with_connection(id);
    context.mark_request(request);
    request.extensions_mut().insert(context.correlation);
    if let Some(id) = id {
        request.extensions_mut().insert(id);
    }
    context
}

#[cfg(feature = "ws")]
fn observe_upgrade(request: &Request<Incoming>, trace: &LogTrace, context: &HttpContext) {
    if let Some(upgrade) = request
        .extensions()
        .get::<crate::http3_websocket::Upgrade>()
    {
        upgrade.observe(trace.clone(), context.clone());
    }
}

#[cfg(all(feature = "ws", any(feature = "framework-axum", any())))]
fn attach_shared_upgrade<B>(request: &mut Request<B>) {
    if let Some(upgrade) = request
        .extensions()
        .get::<crate::http3_websocket::Upgrade>()
        .cloned()
    {
        let adapter =
            product_os_router::shared::ExternalWebSocketUpgrade::new(move |protocols, callback| {
                let protocols: Vec<&str> = protocols.iter().map(String::as_str).collect();
                upgrade
                    .begin(&protocols, move |socket| {
                        callback(product_os_router::shared::WebSocket::from_http3(socket))
                    })
                    .map(|_| product_os_router::shared::Body::empty())
            });
        request.extensions_mut().insert(adapter);
    }
}

#[cfg(feature = "framework-axum")]
async fn axum_dispatch(
    router: axum::Router,
    mut request: Request<Incoming>,
    peer: SocketAddr,
    id: Option<ConnectionId>,
    connect_info: bool,
    trace: LogTrace,
) -> Response<ObservedBody<axum::body::Body>> {
    let context = context(&mut request, id);
    #[cfg(feature = "ws")]
    {
        observe_upgrade(&request, &trace, &context);
        attach_shared_upgrade(&mut request);
    }
    if connect_info {
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(peer));
        request
            .extensions_mut()
            .insert(product_os_router::shared::ConnectInfo(peer));
    }
    let request = request.map(|body| {
        axum::body::Body::new(crate::request_body_observation::observe_body(
            body,
            trace.clone(),
            context.clone(),
        ))
    });
    let response = crate::request_service_observation::observe_service(
        || crate::tower_dispatch::dispatch(router, request),
        trace.clone(),
        context.clone(),
    )
    .await
    .unwrap_or_else(|error| match error {});
    crate::response_body_observation::observe_response(response, trace, context)
}

#[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
async fn flow_dispatch<S: Clone + Send + Sync + 'static>(
    #[allow(unused_mut)] mut router: product_os_router::backend::ProductOSRouter<S>,
    mut request: Request<Incoming>,
    peer: SocketAddr,
    id: Option<ConnectionId>,
    connect_info: bool,
    trace: LogTrace,
) -> Response<ObservedBody<product_os_router::backend::Body>> {
    let context = context(&mut request, id);
    #[cfg(feature = "ws")]
    observe_upgrade(&request, &trace, &context);
    #[cfg(all(feature = "ws", any()))]
    attach_shared_upgrade(&mut request);
    if connect_info {
        request
            .extensions_mut()
            .insert(product_os_router::ConnectInfo(peer));
        request
            .extensions_mut()
            .insert(product_os_router::shared::ConnectInfo(peer));
        #[cfg(any())]
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(peer));
    }
    #[cfg(all(feature = "ws", not(any())))]
    if let Some(upgrade) = request
        .extensions()
        .get::<crate::http3_websocket::Upgrade>()
        .cloned()
    {
        let adapter = product_os_router::Http3Upgrade::with_protocols(
            move |handler, protocols| {
                let protocols: Vec<&str> = protocols.iter().map(String::as_str).collect();
                upgrade
                    .begin(&protocols, move |socket| async move {
                        handler(
                            product_os_router::WebSocket::from_http3(
                                socket,
                            ),
                        )
                        .await;
                    })
                    .map(|_| product_os_router::backend::Body::empty())
            },
        );
        request.extensions_mut().insert(adapter);
    }
    #[cfg(any())]
    let request = request.map(|body| {
        product_os_router::backend::Body::new(crate::request_body_observation::observe_body(
            body,
            trace.clone(),
            context.clone(),
        ))
    });
    #[cfg(not(any()))]
    let request = request.map(|body| {
        crate::request_body_observation::observe_flow_body(body, trace.clone(), context.clone())
    });
    #[cfg(feature = "pathway")]
    let scope = crate::pathway_request_scope::RequestScope::new();
    #[cfg(feature = "pathway")]
    let observed = crate::request_service_observation::observe_service(
        || product_os_router::pathway::Service::execute(&router, request, scope.context()),
        trace.clone(),
        context.clone(),
    );
    #[cfg(not(feature = "pathway"))]
    let observed = crate::request_service_observation::observe_service(
        || crate::tower_dispatch::dispatch(router, request),
        trace.clone(),
        context.clone(),
    );
    let response = observed.await.unwrap_or_else(|error| match error {});
    crate::response_body_observation::observe_response(response, trace, context)
}

impl<S, E, X> ProductOSServer<S, E, X>
where
    S: Clone + Send + Sync + 'static,
    E: product_os_async_executor::Executor<X>
        + product_os_async_executor::ExecutorPerform<X>
        + product_os_async_executor::Timer
        + 'static,
{
    pub(crate) async fn start_http3(
        &mut self,
        foreground: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let settings = self.config.http3.clone();
        let address = self
            .config
            .socket_address(None, self.config.network.listen_all_interfaces);
        let prepared = crate::http3_server::prepare(
            address,
            self.certificates.clone(),
            self.config.tls_mode,
            settings.clone(),
        )
        .await
        .map_err(|error| {
            crate::events::emit_connection_failed(
                &self.log_trace,
                "http3",
                "startup",
                "configuration_or_bind_error",
            );
            error
        })?;
        let shutdown = self
            .listener_shutdown
            .get_or_insert_with(|| {
                ServerShutdown::new(std::time::Duration::from_secs(settings.shutdown_grace_secs))
            })
            .clone();
        let trace = self.log_trace.clone();
        let connect_info = self.config.network.connect_info;
        #[cfg(feature = "framework-axum")]
        let router = self.router.clone().into_axum_router();
        #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
        let router = self.router.clone();
        let tcp_router = router.clone();
        let dispatch_trace = trace.clone();
        let tcp_trace = trace.clone();
        let task = crate::http3_server::coordinated(
            prepared,
            shutdown,
            trace,
            move |listener, address, tls, advertisement, shutdown| async move {
                #[cfg(feature = "framework-axum")]
                return crate::https_server::serve_https_on_listener(
                    listener,
                    address,
                    tls,
                    tcp_router,
                    connect_info,
                    tcp_trace,
                    Some(shutdown),
                    Some(advertisement),
                )
                .await;
                #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
                return crate::flow_https_server::serve_flow_https_on_listener(
                    listener,
                    address,
                    tls,
                    crate::into_flow_router(tcp_router),
                    connect_info,
                    tcp_trace,
                    Some(shutdown),
                    Some(advertisement),
                )
                .await;
            },
            move |request, peer, id| {
                let router = router.clone();
                let trace = dispatch_trace.clone();
                #[cfg(feature = "framework-axum")]
                return axum_dispatch(router, request, peer, id, connect_info, trace);
                #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
                return flow_dispatch(router, request, peer, id, connect_info, trace);
            },
        );
        if foreground {
            task.await
        } else {
            crate::server_executor::ServerExecutor::spawn(self.executor.clone(), async move {
                let _ = task.await;
            })
            .map_err(|error| -> Box<dyn std::error::Error + Send + Sync> { error.into() })
        }
    }
}
