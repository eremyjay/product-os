//! Route native Flow TCP upgrades through middleware and bind the returned response.
extern crate std as real_std;

use hyper::{Request, Response, StatusCode};
use product_os_router::backend::flow_impl::{router::WsHandlerCallback, ws::Http3Upgrade};
use real_std::sync::{Arc, Mutex};

#[derive(Clone)]
struct Marker(Arc<()>);

struct State {
    response: Option<hyper::http::response::Parts>,
    websocket: Option<hyper_tungstenite::HyperWebsocket>,
    handler: Option<WsHandlerCallback>,
}

pub(crate) struct TcpUpgrade {
    state: Arc<Mutex<State>>,
    marker: Arc<()>,
}

impl TcpUpgrade {
    pub(crate) fn prepare<B>(request: &mut Request<B>) -> Result<(Self, Http3Upgrade), ()> {
        let (response, websocket) = hyper_tungstenite::upgrade(request, None).map_err(|_| ())?;
        let (parts, _) = response.into_parts();
        let state = Arc::new(Mutex::new(State {
            response: Some(parts),
            websocket: Some(websocket),
            handler: None,
        }));
        let marker = Arc::new(());
        let accept_state = state.clone();
        let accept_marker = marker.clone();
        let adapter = Http3Upgrade::with_protocols(move |handler, protocols| {
            let mut state = accept_state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(parts) = state.response.take() else {
                return Response::builder()
                    .status(StatusCode::BAD_REQUEST)
                    .body(product_os_router::backend::Body::empty())
                    .unwrap();
            };
            state.handler = Some(handler);
            let mut response =
                Response::from_parts(parts, product_os_router::backend::Body::empty());
            if let Some(protocol) = protocols
                .first()
                .and_then(|value| hyper::header::HeaderValue::from_str(value).ok())
            {
                response
                    .headers_mut()
                    .insert("sec-websocket-protocol", protocol);
            }
            response
                .extensions_mut()
                .insert(Marker(accept_marker.clone()));
            response
        });
        Ok((Self { state, marker }, adapter))
    }

    /// Start only when middleware returned the response created by the adapter.
    pub(crate) fn finish<B>(
        self,
        response: &Response<B>,
        tasks: &crate::listener_task_observation::UpgradeTasks,
        permit: &mut Option<tokio::sync::OwnedSemaphorePermit>,
        trace: product_os_log_trace::LogTrace,
        context: crate::response_body_observation::HttpContext,
        transport: &'static str,
    ) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let handler = state.handler.take();
        let websocket = state.websocket.take();
        let valid = response.status() == StatusCode::SWITCHING_PROTOCOLS
            && response
                .extensions()
                .get::<Marker>()
                .is_some_and(|marker| Arc::ptr_eq(&self.marker, &marker.0));
        if let (true, Some(handler), Some(websocket)) = (valid, handler, websocket) {
            let permit = permit.take();
            let mut observation =
                crate::upgrade_observation::UpgradeObservation::new(trace, context, transport);
            observation.handshake_pending();
            tasks.spawn(async move {
                let _permit = permit;
                match websocket.await {
                    Ok(stream) => {
                        observation.established();
                        handler(product_os_router::backend::flow_impl::ws::WebSocket::new(
                            stream,
                        ))
                        .await;
                        observation.returned();
                    }
                    Err(_) => observation.failed(),
                }
            });
            true
        } else {
            false
        }
    }
}
