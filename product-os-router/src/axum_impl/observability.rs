//! Request outcome observations for the Axum backend.

use crate::_real_std::{prelude::v1::*, time::Instant};
use axum::{
    extract::{MatchedPath, Request},
    middleware::Next,
    response::Response,
};
use product_os_log_trace::{EventContext, Identifier, LogTrace};

pub(super) async fn observe(mut request: Request, next: Next, trace: LogTrace) -> Response {
    let method = match request.method().as_str() {
        "GET" => "get",
        "POST" => "post",
        "PUT" => "put",
        "PATCH" => "patch",
        "DELETE" => "delete",
        "HEAD" => "head",
        "OPTIONS" => "options",
        _ => "other",
    };
    let inherited = request
        .extensions()
        .get::<EventContext>()
        .copied()
        .unwrap_or_default();
    let context = {
        let header = |name| {
            request
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
        };
        EventContext {
            request_id: inherited
                .request_id
                .or_else(|| header("x-request-id").and_then(Identifier::from_request_header)),
            trace_id: inherited
                .trace_id
                .or_else(|| header("traceparent").and_then(Identifier::from_traceparent)),
            ..inherited
        }
    };
    let interested = [
        &crate::events::REQUEST_COMPLETED,
        &crate::events::REQUEST_REJECTED,
        &crate::events::REQUEST_FAILED,
        &crate::events::REQUEST_UNEXPECTED,
        &crate::events::REQUEST_INTERRUPTED,
        &crate::events::REQUEST_PANICKED,
    ]
    .iter()
    .any(|descriptor| trace.enabled(descriptor, product_os_log_trace::DetailLevel::Diagnostic));
    let route = if interested {
        request
            .extensions()
            .get::<MatchedPath>()
            .map(|path| path.as_str().to_owned())
    } else {
        None
    };
    request.extensions_mut().insert(context);
    let mut observation = Observation {
        trace: trace.with_context(context),
        method,
        route,
        started: Instant::now(),
        finished: false,
    };
    let response = next.run(request).await;
    observation.finished = true;
    crate::events::emit_request_completed_with_route(
        &observation.trace,
        method,
        response.status().as_u16(),
        observation.elapsed(),
        observation.route.as_deref(),
    );
    response
}

struct Observation {
    trace: LogTrace,
    method: &'static str,
    route: Option<String>,
    started: Instant,
    finished: bool,
}

impl Observation {
    fn elapsed(&self) -> u64 {
        self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
    }
}

impl Drop for Observation {
    fn drop(&mut self) {
        if !self.finished {
            let _ = crate::_real_std::panic::catch_unwind(
                crate::_real_std::panic::AssertUnwindSafe(|| {
                    crate::events::emit_request_interrupted(
                        &self.trace,
                        self.method,
                        "response_future",
                        self.elapsed(),
                        crate::_real_std::thread::panicking(),
                        self.route.as_deref(),
                    );
                }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::_real_std::{
        sync::{Arc, Mutex},
        vec,
    };
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    use tower::ServiceExt;

    #[derive(Default)]
    struct Capture(Mutex<Vec<Option<String>>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let route = event.fields.iter().find_map(|field| match field.value {
                FieldValue::RouteTemplate(route) => Some(route.as_str().to_owned()),
                _ => None,
            });
            self.0.lock().unwrap().push(route);
            Ok(())
        }
    }

    #[tokio::test]
    async fn matched_path_excludes_request_values() {
        let capture = Arc::new(Capture::default());
        let mut router = crate::ProductOSRouter::new();
        router.with_log_trace(LogTrace::from_arc(capture.clone()));
        router.add_get_no_state("/users/:id", || async { "ok" });
        let service = router.into_service();
        for uri in [
            "/users/PRIVATE_ID?token=PRIVATE_TOKEN",
            "/unknown/PRIVATE_ID",
        ] {
            let request = product_os_http::Request::builder()
                .uri(uri)
                .body(crate::shared::Body::empty())
                .unwrap();
            service.clone().oneshot(request).await.unwrap();
        }
        assert_eq!(
            *capture.0.lock().unwrap(),
            vec![Some("/users/{id}".into()), None]
        );
    }
}
