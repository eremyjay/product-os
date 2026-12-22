//! Optional, host-owned observations for native request execution boundaries.

use crate::{
    NativeRequestExecutor, NativeResponse, NativeWebSocketSession, RelayError, RelayErrorCode,
};
use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, EventOutcome, FieldDescriptor, FieldValue,
    LogTrace,
};
use std::sync::Arc;
use std::time::Instant;

static FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "method",
        &[
            "get", "post", "put", "patch", "delete", "head", "options", "other",
        ],
        "Normalized method.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "stage",
        &["http_execute", "websocket_open"],
        "Observed boundary.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "reason",
        &["returned", "timeout", "failed", "unobserved"],
        "Local result category.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed local operation time.").required(),
    FieldDescriptor::status_code("status", "HTTP status returned by the executor."),
    FieldDescriptor::count("request_bytes", "Request body length in bytes.").required(),
    FieldDescriptor::count(
        "response_bytes",
        "Collected response body length when available.",
    ),
];

macro_rules! descriptor {
    ($name:ident, $code:literal, $outcome:ident) => {
        static $name: EventDescriptor = EventDescriptor::new(
            EventCode::new($code),
            "Native request execution result",
            "Local executor boundary. Peer receipt and application success are unconfirmed.",
            FIELDS,
        )
        .with_outcome(EventOutcome::$outcome);
    };
}
descriptor!(
    RETURNED,
    "product_os.relay_client.execution.returned",
    Completed
);
descriptor!(FAILED, "product_os.relay_client.execution.failed", Failed);
descriptor!(
    INTERRUPTED,
    "product_os.relay_client.execution.interrupted",
    Interrupted
);

/// An executor wrapper that reports local outcomes through an injected trace.
///
/// It forwards requests unchanged and excludes targets, headers and body content
/// from events. The host can attach request and operation context to the trace.
#[derive(Clone)]
pub struct ObservedNativeRequestExecutor {
    inner: Arc<dyn NativeRequestExecutor>,
    trace: LogTrace,
}

impl ObservedNativeRequestExecutor {
    /// Wrap a host-owned executor.
    pub fn new(inner: Arc<dyn NativeRequestExecutor>, trace: LogTrace) -> Self {
        Self { inner, trace }
    }
}

struct Observation<'a> {
    trace: &'a LogTrace,
    method: &'static str,
    stage: &'static str,
    request_bytes: u64,
    started: Instant,
    finished: bool,
}

impl<'a> Observation<'a> {
    fn new(trace: &'a LogTrace, method: &str, stage: &'static str, bytes: usize) -> Self {
        let method = match method {
            "GET" => "get",
            "POST" => "post",
            "PUT" => "put",
            "PATCH" => "patch",
            "DELETE" => "delete",
            "HEAD" => "head",
            "OPTIONS" => "options",
            _ => "other",
        };
        Self {
            trace,
            method,
            stage,
            request_bytes: bytes as u64,
            started: Instant::now(),
            finished: false,
        }
    }

    fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        response: Option<(u16, usize)>,
    ) {
        let mut fields = vec![
            EventField::new("method", FieldValue::Code(self.method)),
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
            EventField::new("request_bytes", FieldValue::Count(self.request_bytes)),
        ];
        if let Some((status, bytes)) = response {
            fields.push(EventField::new("status", FieldValue::StatusCode(status)));
            fields.push(EventField::new(
                "response_bytes",
                FieldValue::Count(bytes as u64),
            ));
        }
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }

    fn finish(&mut self, error: Option<&RelayError>, response: Option<(u16, usize)>) {
        self.finished = true;
        match error {
            None => self.emit(&RETURNED, "returned", response),
            Some(error) => self.emit(
                &FAILED,
                if error.code == RelayErrorCode::Timeout {
                    "timeout"
                } else {
                    "failed"
                },
                None,
            ),
        }
    }
}

impl Drop for Observation<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.emit(&INTERRUPTED, "unobserved", None)
            }));
        }
    }
}

impl NativeRequestExecutor for ObservedNativeRequestExecutor {
    fn clone_for_background_work(&self) -> Option<Box<dyn NativeRequestExecutor>> {
        self.inner.clone_for_background_work().map(|inner| {
            Box::new(Self {
                inner: Arc::from(inner),
                trace: self.trace.clone(),
            }) as Box<dyn NativeRequestExecutor>
        })
    }

    fn maximum_request_body_bytes(&self) -> usize {
        self.inner.maximum_request_body_bytes()
    }

    fn execute(
        &self,
        method: &str,
        target: &str,
        headers: &[(String, String)],
        body: &[u8],
        websocket: bool,
    ) -> Result<NativeResponse, RelayError> {
        let mut observation = Observation::new(&self.trace, method, "http_execute", body.len());
        let result = self.inner.execute(method, target, headers, body, websocket);
        observation.finish(
            result.as_ref().err(),
            result.as_ref().ok().map(|r| (r.status, r.body.len())),
        );
        result
    }

    fn open_websocket(
        &self,
        method: &str,
        target: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<Box<dyn NativeWebSocketSession>, RelayError> {
        let mut observation = Observation::new(&self.trace, method, "websocket_open", body.len());
        let result = self.inner.open_websocket(method, target, headers, body);
        observation.finish(result.as_ref().err(), None);
        result
    }
}

#[cfg(test)]
mod observability_policy_contract {
    use super::*;
    use product_os_log_trace::tracing::{
        product_os_server_default_policy, validate_policy_coverage,
    };

    #[derive(Default)]
    struct Capture(std::sync::Mutex<Vec<(String, Vec<(&'static str, String)>)>>);
    impl product_os_log_trace::EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
            let fields = event
                .fields
                .iter()
                .map(|f| (f.key, format!("{:?}", f.value)))
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().to_owned(), fields));
            Ok(())
        }
    }
    struct Fake;
    impl NativeRequestExecutor for Fake {
        fn execute(
            &self,
            _: &str,
            _: &str,
            _: &[(String, String)],
            _: &[u8],
            _: bool,
        ) -> Result<NativeResponse, RelayError> {
            Ok(NativeResponse {
                status: 503,
                headers: vec![],
                body: vec![0; 3],
            })
        }
    }

    #[test]
    fn wrapper_reports_local_result_without_request_content() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let executor = ObservedNativeRequestExecutor::new(Arc::new(Fake), trace);
        let response = executor
            .execute("GET", "private-target", &[], b"private-body", false)
            .unwrap();
        assert_eq!(response.status, 503);
        assert!(executor
            .open_websocket("GET", "private-target", &[], &[])
            .is_err());
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows[0].0, "product_os.relay_client.execution.returned");
        assert_eq!(rows[1].0, "product_os.relay_client.execution.failed");
        let rendered = format!("{rows:?}");
        assert!(!rendered.contains("private-target") && !rendered.contains("private-body"));
    }

    #[test]
    fn shared_policy_covers_compiled_descriptors() {
        for descriptor in [&RETURNED, &FAILED, &INTERRUPTED] {
            let result = validate_policy_coverage(
                descriptor,
                product_os_server_default_policy(descriptor.code.as_str()),
                &[],
            );
            assert!(result.is_ok(), "{}: {result:?}", descriptor.code.as_str());
        }
    }
}
