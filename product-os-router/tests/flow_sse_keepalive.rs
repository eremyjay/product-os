#![cfg(all(
    feature = "framework_flow",
    feature = "sse",
    not(feature = "flow_axum_compat")
))]

use product_os_http_body::BodyExt;
use product_os_router::flow_impl::{
    core::IntoResponse,
    sse::{Event, KeepAlive, Sse},
};
use std::{convert::Infallible, time::Duration};

#[tokio::test]
async fn sends_keepalive_while_stream_is_idle() {
    let stream = futures::stream::pending::<Result<Event, Infallible>>();
    let response = Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_millis(10))
                .text("ping"),
        )
        .into_response();
    let mut body = response.into_body();
    let frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(frame.into_data().unwrap().as_ref(), b": ping\n\n");
}
