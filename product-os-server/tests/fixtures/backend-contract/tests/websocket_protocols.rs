use product_os_router::shared::{self, FromRequestParts};

fn request_parts() -> product_os_router::shared::RequestParts {
    let request = shared::RequestBuilder::new()
        .method("GET")
        .uri("/socket")
        .header("connection", "upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header("sec-websocket-protocol", "superchat, chat")
        .body(shared::Body::empty())
        .unwrap();
    request.into_parts().0
}

#[tokio::test]
async fn shared_upgrade_forwards_server_protocol_preferences_to_the_transport() {
    use std::sync::{Arc, Mutex};

    let selected = Arc::new(Mutex::new(Vec::new()));
    let selected_by_adapter = selected.clone();
    let adapter = shared::ExternalWebSocketUpgrade::new(move |protocols, _callback| {
        *selected_by_adapter.lock().unwrap() = protocols.clone();
        let mut response = shared::Response::new(shared::Body::empty());
        *response.status_mut() = shared::StatusCode::SWITCHING_PROTOCOLS;
        if let Some(protocol) = protocols.first() {
            response
                .headers_mut()
                .insert("sec-websocket-protocol", protocol.parse().unwrap());
        }
        response
    });
    let mut parts = request_parts();
    parts.extensions.insert(adapter);

    let upgrade = shared::WebSocketUpgrade::from_request_parts(&mut parts, &())
        .await
        .unwrap();
    let response = upgrade
        .protocols(["chat", "superchat"])
        .on_upgrade(|_| async {});

    assert_eq!(response.status(), shared::StatusCode::SWITCHING_PROTOCOLS);
    assert_eq!(response.headers()["sec-websocket-protocol"], "chat");
    assert_eq!(*selected.lock().unwrap(), ["chat", "superchat"]);
}

#[cfg(all(feature = "flow", not(feature = "compat")))]
#[tokio::test]
async fn flow_selects_a_server_protocol_offered_by_the_client() {
    use product_os_router::backend::flow_impl::ws::Http3Upgrade;
    use std::sync::{Arc, Mutex};

    let selected = Arc::new(Mutex::new(Vec::new()));
    let selected_by_adapter = selected.clone();
    let adapter = Http3Upgrade::with_protocols(move |_, protocols| {
        *selected_by_adapter.lock().unwrap() = protocols;
        product_os_router::backend::flow_impl::core::body::Response::new(
            product_os_router::backend::flow_impl::core::body::Body::empty(),
        )
    });
    let mut parts = request_parts();
    parts.extensions.insert(adapter);

    let upgrade = shared::WebSocketUpgrade::from_request_parts(&mut parts, &())
        .await
        .unwrap();
    let _response = upgrade
        .protocols(["chat", "superchat"])
        .on_upgrade(|_| async {});

    assert_eq!(*selected.lock().unwrap(), ["chat"]);
}
