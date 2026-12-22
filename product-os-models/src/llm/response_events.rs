//! Payload-free operational diagnostics for API response streams.
use product_os_log_trace::{
    Event, EventCode, EventContext, EventDescriptor, EventField, Explanation, FieldDescriptor,
    FieldValue, LogTrace,
};
use std::time::Instant;

const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "reason",
        &[
            "json_not_decoded",
            "invalid_utf8",
            "body_eof",
            "body_error_ignored",
            "non_data_frame",
            "missing_stream",
            "incomplete_stream",
            "context_overflow",
            "provider_reported_error",
            "http_error",
            "completion_marker",
            "drain_completed",
            "empty_token_limit",
            "drain_failed",
            "read_interrupted",
            "cli_frame",
            "cli_stdout_closed",
            "cli_completion_marker",
            "cli_read_timeout",
            "cli_read_failed",
            "cli_provider_error",
            "cli_process_failed",
            "cli_frame_shape",
            "cli_arguments_failed",
            "cli_binary_unavailable",
            "cli_spawn_failed",
        ],
        "Observed response-processing outcome.",
    )
    .required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed meaning, possible checks and uncertainty; excludes provider content.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "stage",
        &[
            "frame_read",
            "token_decode",
            "ndjson_decode",
            "sse_decode",
            "provider_status",
            "drain",
            "cli_frame_read",
            "cli_parse",
            "cli_process_exit",
            "cli_setup",
        ],
        "Response-processing stage.",
    )
    .required(),
    FieldDescriptor::count(
        "data_frames",
        "Data frames read so far, not tokens or complete protocol messages.",
    )
    .required(),
    FieldDescriptor::count(
        "body_bytes",
        "Data bytes read so far; payloads are excluded.",
    )
    .required(),
    FieldDescriptor::count(
        "body_errors",
        "Body read errors observed so far, including errors skipped by the existing read loop.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Elapsed time since response diagnostic state was constructed, including idle time.",
    )
    .required(),
    FieldDescriptor::status_code("status", "Provider HTTP response status when known."),
    FieldDescriptor::code_with_values(
        "cause_reason",
        &[
            "json_eof",
            "json_syntax",
            "json_data",
            "json_io",
            "network_error",
            "io_permission_denied",
            "io_timeout",
            "io_error",
            "decode_to_bytes",
            "decode_failed",
            "unknown_body_error",
        ],
        "Typed HTTP-body error category, when available.",
    ),
];
/// Non-terminal progress or an observed completion boundary.
pub static PROGRESS: EventDescriptor = EventDescriptor::new(EventCode::new("product_os.models.response.progress"), "Model response progress was observed.", "At body EOF, provider completion marker or aggregate drain completion; none implies application success.", FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Observed);
/// A response issue or expected provider rejection that needs investigation.
pub static DEGRADED: EventDescriptor = EventDescriptor::new(EventCode::new("product_os.models.response.degraded"), "Model response processing observed an issue.", "For skipped body errors, non-data frames, client-error status, context rejection or aggregate early stop.", FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);
/// Response processing could not complete as expected.
pub static FAILED: EventDescriptor = EventDescriptor::new(EventCode::new("product_os.models.response.failed"), "Model response processing failed.", "For missing streams, incomplete generation, provider-reported/server failure or failed aggregate drain.", FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// An awaited frame read was dropped before returning.
pub static INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.models.response.interrupted"),
    "Model frame read ended without an observed result.",
    "When a pending read future is dropped; remote generation and partial effects may continue.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// Manifest for consumer policy validation.
pub static ALL: &[&EventDescriptor] = &[
    &PROGRESS,
    &DEGRADED,
    &FAILED,
    &INTERRUPTED,
    &REQUEST_RETURNED,
    &REQUEST_FAILED,
    &REQUEST_INTERRUPTED,
    &FIRST_OUTPUT,
    &USAGE_REPORTED,
];

pub(crate) struct ResponseDiagnostics {
    pub log_trace: LogTrace,
    pub context: EventContext,
    pub status: Option<u16>,
    pub data_frames: u64,
    pub body_bytes: u64,
    pub body_errors: u64,
    started: Instant,
    pub(crate) provider: &'static str,
    pub(crate) operation: &'static str,
    first_output_observed: bool,
    usage_observed: bool,
}
impl Default for ResponseDiagnostics {
    fn default() -> Self {
        Self {
            log_trace: LogTrace::noop(),
            context: EventContext::default(),
            status: None,
            data_frames: 0,
            body_bytes: 0,
            body_errors: 0,
            started: Instant::now(),
            provider: "unknown",
            operation: "unknown",
            first_output_observed: false,
            usage_observed: false,
        }
    }
}
impl ResponseDiagnostics {
    pub(crate) fn set_request_origin(
        &mut self,
        provider: &'static str,
        operation: &'static str,
        started: Instant,
    ) {
        self.provider = provider;
        self.operation = operation;
        self.started = started;
    }

    pub fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        stage: &'static str,
        cause: Option<&'static str>,
    ) {
        let explanation = match reason {
            "json_not_decoded" if stage == "cli_parse" => "A CLI stdout line did not decode as JSON and was skipped. Check provider framing and the typed parse category. Output may be incomplete.",
            "json_not_decoded" if stage == "sse_decode" => "The JSON decoder rejected the current SSE chunk, which the existing parser skips. A split or combined protocol message can cause this as well as malformed data. Inspect framing and the typed parse category; skipped content may make generation incomplete.",
            "json_not_decoded" => "The buffered JSON did not decode. A non-EOF syntax/data error or a still-incomplete final buffer was observed; the existing parser keeps buffering or returns no payload at EOF. Inspect protocol framing and schema compatibility without logging content.",
            "invalid_utf8" => "The current response bytes were rejected by the UTF-8 decoder. Check encoding and frame boundaries; a multibyte character split across chunks may also trigger the existing parser. The payload is excluded.",
            "body_eof" => "The transport body reached EOF. This alone does not prove a provider completion marker, valid generated output or successful tool execution; inspect generation outcome events.",
            "body_error_ignored" => "The body reader returned an error that the existing frame loop skips before trying another frame. Data may be missing even if later reads succeed. Check the typed cause and transport health; no retry or delivery guarantee is implied.",
            "non_data_frame" => "The body yielded a non-data frame that this reader cannot process as model content. Check transport framing and trailers; the existing method returns an error and no header values are logged.",
            "missing_stream" => "No API response body stream is attached. Check response construction and whether the caller selected a streaming API for a non-streaming or CLI response.",
            "incomplete_stream" => "The provider response could not be consumed through its expected completion boundary. Check earlier frame/parse outcomes and transport health. Partial output may exist; this record does not authorize automatic replay.",
            "context_overflow" => "The response was classified as exceeding provider context capacity. Inspect context-window budgeting before retrying; no prompt or provider error body is included.",
            "provider_reported_error" => "The provider returned an error payload within its response. Inspect status and correlated provider diagnostics; the payload and credentials are excluded and the exact cause is not retained here.",
            "http_error" => "The provider returned an HTTP error status. Use the status and existing retry metadata to assess authentication, limits or service availability; status alone does not identify the root cause or permit replay.",
            "completion_marker" => "The current parser recognized the provider's completion marker. This does not establish valid output, correct tool arguments or successful downstream effects.",
            "drain_completed" => "The aggregate response reader observed its done outcome and stopped draining. Inspect provider metadata and prior stream issues before treating accumulated output as complete or valid.",
            "empty_token_limit" => "The aggregate reader stopped after more than five consecutive empty token results. This is an early-stop heuristic, not proof of provider completion; inspect stream framing and progress before using partial output.",
            "drain_failed" => "The aggregate reader stopped after token processing returned an error. It may still return accumulated partial text; inspect earlier stage diagnostics and provider failure metadata.",
            "cli_frame" => "A CLI stdout line was read. Counts describe observed bytes and lines, and do not establish valid JSON or completed generation.",
            "cli_stdout_closed" => "The CLI stdout reader closed. This boundary alone does not establish valid output or successful generation.",
            "cli_completion_marker" => "The CLI parser recognized a completion marker. Check process and output outcomes before treating generation as successful.",
            "cli_read_timeout" => "The CLI stdout wait timed out and termination was requested. Check process health and timeout settings. Partial output may remain.",
            "cli_read_failed" => "The CLI stdout reader returned an I/O error. Check process and pipe health. Partial output may remain.",
            "cli_provider_error" => "The CLI parser recognized a provider error. Inspect the provider's protected error channel and configuration before retrying.",
            "cli_process_failed" => "The CLI produced no visible output and reported a process failure. Check the provider's protected error channel and process configuration.",
            "cli_frame_shape" => "A CLI stdout JSON value was not an object and was skipped. Check the provider's JSONL protocol; output may be incomplete.",
            "cli_arguments_failed" => "CLI argument or input preparation failed before process launch. Check the configured invocation mode and supported request options.",
            "cli_binary_unavailable" => "The configured CLI executable could not be resolved. Check the provider installation and executable configuration.",
            "cli_spawn_failed" => "The CLI process could not be started or its pipes prepared. Check process permissions and runtime availability. Request content is excluded.",
            _ => "The pending frame-read future was dropped before a result was observed, possibly due to cancellation or unwinding. The response may remain usable and remote generation may continue; no rollback or safe replay is confirmed.",
        };
        let mut fields = vec![
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed stream outcome"),
                ),
            ),
            EventField::new("stage", FieldValue::Code(stage)),
            EventField::new("data_frames", FieldValue::Count(self.data_frames)),
            EventField::new("body_bytes", FieldValue::Count(self.body_bytes)),
            EventField::new("body_errors", FieldValue::Count(self.body_errors)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        if let Some(status) = self.status {
            fields.push(EventField::new("status", FieldValue::StatusCode(status)));
        }
        if let Some(cause) = cause {
            fields.push(EventField::new("cause_reason", FieldValue::Code(cause)));
        }
        let _ = self.log_trace.emit(&Event {
            descriptor,
            context: self.context,
            fields: &fields,
        });
    }
}

#[cfg(feature = "llm-cli")]
pub(crate) fn emit_cli_setup_failure(log_trace: &LogTrace, reason: &'static str) {
    let mut diagnostics = ResponseDiagnostics::default();
    diagnostics.log_trace = log_trace.clone();
    diagnostics.emit(&FAILED, reason, "cli_setup", None);
}

pub(crate) struct FrameRead<'a> {
    pub diagnostics: &'a mut ResponseDiagnostics,
    pub returned: bool,
    pub stage: &'static str,
}
impl Drop for FrameRead<'_> {
    fn drop(&mut self) {
        if !self.returned {
            self.diagnostics
                .emit(&INTERRUPTED, "read_interrupted", self.stage, None);
        }
    }
}

#[cfg(feature = "llm-api")]
pub(crate) fn body_error_reason(error: &product_os_request::BodyError) -> &'static str {
    use product_os_request::BodyError;
    match error {
        BodyError::Network(_) => "network_error",
        BodyError::Io(error) => match error.kind() {
            std::io::ErrorKind::PermissionDenied => "io_permission_denied",
            std::io::ErrorKind::TimedOut => "io_timeout",
            _ => "io_error",
        },
        BodyError::DecodeToBytes(_) => "decode_to_bytes",
        BodyError::Decode => "decode_failed",
        BodyError::Unknown => "unknown_body_error",
    }
}

pub(crate) fn json_error_reason(error: &serde_json::Error) -> &'static str {
    match error.classify() {
        serde_json::error::Category::Io => "json_io",
        serde_json::error::Category::Syntax => "json_syntax",
        serde_json::error::Category::Data => "json_data",
        serde_json::error::Category::Eof => "json_eof",
    }
}

#[cfg(all(test, feature = "llm-api"))]
mod tests {
    use super::*;
    use crate::llm::model_response::ModelResponse;
    use product_os_request::{
        Body, BodyBytes, BodyError, BodyExt, Bytes, Frame, ProductOSResponse,
    };
    use std::{
        collections::VecDeque,
        pin::Pin,
        sync::{Arc, Mutex},
        task::{Context, Poll},
    };

    #[derive(Clone, Debug)]
    struct Record {
        code: String,
        fields: Vec<(String, String)>,
        context: EventContext,
    }
    impl Record {
        fn field(&self, key: &str) -> Option<&str> {
            self.fields
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, value)| value.as_str())
        }
    }
    #[derive(Default)]
    struct Capture(Mutex<Vec<Record>>);
    impl product_os_log_trace::EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
            event.validate().unwrap();
            let mut fields = Vec::new();
            for field in event.fields {
                let remaining: Vec<_> = event
                    .fields
                    .iter()
                    .filter(|f| f.key != field.key)
                    .copied()
                    .collect();
                let required = event
                    .descriptor
                    .fields
                    .iter()
                    .find(|f| f.key == field.key)
                    .unwrap()
                    .required;
                assert_eq!(
                    Event::new(event.descriptor, &remaining).validate().is_err(),
                    required
                );
                let value = match field.value {
                    FieldValue::Code(v) => v.to_owned(),
                    FieldValue::Explanation(v) => {
                        assert!(!v.as_str().is_empty());
                        v.as_str().to_owned()
                    }
                    FieldValue::Count(v) | FieldValue::DurationMs(v) => v.to_string(),
                    FieldValue::StatusCode(v) => v.to_string(),
                    _ => panic!("unexpected response field"),
                };
                assert!(!value.contains("PRIVATE_"));
                fields.push((field.key.to_owned(), value));
            }
            self.0.lock().unwrap().push(Record {
                code: event.descriptor.code.as_str().to_owned(),
                fields,
                context: event.context,
            });
            Ok(())
        }
    }
    struct Frames {
        frames: VecDeque<Result<Frame<Bytes>, BodyError>>,
        pending: bool,
    }
    impl Body for Frames {
        type Data = Bytes;
        type Error = BodyError;
        fn poll_frame(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Bytes>, BodyError>>> {
            if let Some(frame) = self.frames.pop_front() {
                Poll::Ready(Some(frame))
            } else if self.pending {
                Poll::Pending
            } else {
                Poll::Ready(None)
            }
        }
    }
    fn correlation() -> EventContext {
        EventContext {
            request_id: Some(product_os_log_trace::Identifier([3; 16])),
            trace_id: None,
            span_id: None,
            operation_id: None,
        }
    }
    fn response(
        status: u16,
        frames: Vec<Result<Frame<Bytes>, BodyError>>,
        pending: bool,
        capture: &Arc<Capture>,
    ) -> ModelResponse {
        let body = BodyBytes::from(
            Frames {
                frames: frames.into(),
                pending,
            }
            .boxed(),
        );
        let (mut parts, body) = ProductOSResponse::from_body(body, "PRIVATE_url".into())
            .try_parts()
            .unwrap();
        parts.status = status.try_into().unwrap();
        ModelResponse::from_stream(
            "PRIVATE_prompt".into(),
            ProductOSResponse::from_parts(parts, body, "PRIVATE_url".into()),
            false,
        )
        .with_log_trace(LogTrace::from_arc(capture.clone()))
        .with_event_context(correlation())
    }
    fn data(value: &'static str) -> Result<Frame<Bytes>, BodyError> {
        Ok(Frame::data(Bytes::from_static(value.as_bytes())))
    }

    #[tokio::test]
    async fn diagnostic_frame_error_is_retained_while_existing_reader_continues() {
        let capture = Arc::new(Capture::default());
        let mut response = response(
            200,
            vec![
                Err(BodyError::Io(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "PRIVATE_path",
                ))),
                data("PRIVATE_data"),
            ],
            false,
            &capture,
        );
        assert_eq!(
            response.next_frame().await.unwrap().unwrap(),
            b"PRIVATE_data"
        );
        assert!(response.next_frame().await.unwrap().is_none());
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].field("reason"), Some("body_error_ignored"));
        assert_eq!(rows[0].field("cause_reason"), Some("io_permission_denied"));
        assert_eq!(rows[1].field("reason"), Some("body_eof"));
        assert_eq!(rows[1].field("data_frames"), Some("1"));
        assert_eq!(rows[1].field("body_bytes"), Some("12"));
        assert_eq!(rows[1].field("body_errors"), Some("1"));
        assert!(rows.iter().all(|row| row.context == correlation()));
    }

    #[tokio::test]
    async fn diagnostic_non_data_missing_and_cancelled_frame_reads() {
        use std::future::Future;
        let capture = Arc::new(Capture::default());
        let mut trailer = response(
            200,
            vec![Ok(Frame::trailers(Default::default()))],
            false,
            &capture,
        );
        assert!(trailer.next_frame().await.is_err());
        let mut absent = ModelResponse::from_string("PRIVATE_prompt".into(), "PRIVATE_text".into())
            .with_log_trace(LogTrace::from_arc(capture.clone()));
        assert!(absent.next_frame().await.is_err());
        let mut pending = response(200, vec![], true, &capture);
        let mut read = Box::pin(pending.next_frame());
        std::future::poll_fn(|cx| {
            assert!(read.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(read);
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].field("reason"), Some("non_data_frame"));
        assert_eq!(rows[1].field("reason"), Some("missing_stream"));
        assert_eq!(rows[1].field("status"), None);
        assert_eq!(rows[2].field("reason"), Some("read_interrupted"));
        assert!(rows[2].code.ends_with("interrupted"));
    }

    #[tokio::test]
    async fn diagnostic_provider_rejections_incomplete_and_complete_generation() {
        for status in [400, 413, 429, 500] {
            let capture = Arc::new(Capture::default());
            let mut response = response(
                status,
                vec![data("PRIVATE_provider_error")],
                false,
                &capture,
            );
            assert!(response.next_token_full().await.is_err());
            let rows = capture.0.lock().unwrap();
            let http = rows
                .iter()
                .find(|row| row.field("reason") == Some("http_error"))
                .unwrap();
            assert_eq!(http.field("status"), Some(status.to_string().as_str()));
            assert_eq!(http.code.ends_with("failed"), status >= 500);
        }
        for (payload, reason) in [
            (
                "{\"error\":\"PRIVATE_provider_error\"}\n",
                "provider_reported_error",
            ),
            (
                "{\"error\":\"context window exceeded PRIVATE_details\"}\n",
                "context_overflow",
            ),
        ] {
            let capture = Arc::new(Capture::default());
            let mut response = response(200, vec![data(payload)], false, &capture);
            assert!(response.next_token_full().await.is_err());
            assert!(capture
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|row| row.field("reason") == Some(reason)));
        }
        let capture = Arc::new(Capture::default());
        let mut complete = response(
            200,
            vec![data("{\"response\":\"PRIVATE_output\",\"done\":true}\n")],
            false,
            &capture,
        );
        assert_eq!(complete.get_stream_response().await, Some("PRIVATE_output"));
        assert!(capture
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|row| row.field("reason") == Some("completion_marker")));
        assert!(capture
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|row| row.field("reason") == Some("drain_completed")));
        let mut partial = response(
            200,
            vec![data("{\"response\":\"PRIVATE_partial\",\"done\":false}\n")],
            false,
            &capture,
        );
        assert_eq!(partial.get_stream_response().await, Some("PRIVATE_partial"));
        let rows = capture.0.lock().unwrap();
        assert!(rows
            .iter()
            .any(|row| row.field("reason") == Some("incomplete_stream")));
        assert!(rows
            .iter()
            .any(|row| row.field("reason") == Some("drain_failed")));
    }

    #[tokio::test]
    async fn diagnostic_aggregate_empty_token_limit_is_not_completion() {
        let capture = Arc::new(Capture::default());
        let mut response = response(200, (0..7).map(|_| data("{}\n")).collect(), false, &capture);
        assert!(response.get_stream_response().await.is_none());
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].field("reason"), Some("empty_token_limit"));
        assert_eq!(rows[0].field("data_frames"), Some("6"));
    }
    #[tokio::test]
    async fn diagnostic_parser_reasons_preserve_existing_sse_skip_and_json_buffering() {
        let capture = Arc::new(Capture::default());
        let mut sse = response(
            200,
            vec![data(
                "data: {PRIVATE_invalid}

",
            )],
            false,
            &capture,
        );
        assert_eq!(sse.next_token_http_sse().await.unwrap(), (None, false));
        let mut incomplete = response(200, vec![data("{\"response\":")], false, &capture);
        assert!(incomplete.next_json_payload().await.unwrap().is_none());
        let mut utf8 = response(
            200,
            vec![Ok(Frame::data(Bytes::from_static(&[0xff])))],
            false,
            &capture,
        );
        assert!(utf8.next_token_http_sse().await.is_err());
        let rows = capture.0.lock().unwrap();
        assert!(rows
            .iter()
            .any(|row| row.field("stage") == Some("sse_decode")
                && row.field("cause_reason") == Some("json_syntax")));
        assert!(rows
            .iter()
            .any(|row| row.field("stage") == Some("ndjson_decode")
                && row.field("cause_reason") == Some("json_eof")));
        assert!(rows
            .iter()
            .any(|row| row.field("reason") == Some("invalid_utf8")));
    }
}

#[cfg(test)]
mod observability_policy_contract {
    use super::*;
    use product_os_log_trace::tracing::{
        product_os_server_default_policy, validate_policy_coverage,
    };

    #[test]
    fn shared_policy_covers_compiled_descriptors() {
        for manifest in [ALL] {
            for descriptor in manifest {
                let suppressions = &[];
                let policy = product_os_server_default_policy(descriptor.code.as_str());
                let result = validate_policy_coverage(descriptor, policy, suppressions);
                assert!(result.is_ok(), "{}: {result:?}", descriptor.code.as_str());
            }
        }
    }
}

const INFERENCE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "provider",
        &["ollama", "vllm", "sglang", "max", "cli", "unknown"],
        "Provider family.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "operation",
        &["chat", "prompt", "unknown"],
        "Request operation.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "channel",
        &["response", "thinking"],
        "First observed text channel.",
    ),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Elapsed time since request start, when known.",
    )
    .required(),
    FieldDescriptor::count("prompt_tokens", "Provider-reported input tokens."),
    FieldDescriptor::count("completion_tokens", "Provider-reported output tokens."),
    FieldDescriptor::count("total_tokens", "Provider-reported total tokens."),
    FieldDescriptor::status_code("status", "Provider HTTP status when available."),
];

/// The provider request returned response headers.
pub static REQUEST_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.models.inference.request_returned"),
    "Provider response opened",
    "Response headers were received; generation and application success remain unconfirmed.",
    INFERENCE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// The provider request failed before response headers were received.
pub static REQUEST_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.models.inference.request_failed"),
    "Provider request failed",
    "The transport returned an error. Provider receipt may be unconfirmed.",
    INFERENCE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// The provider request ended before a result was observed.
pub static REQUEST_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.models.inference.request_interrupted"),
    "Provider request interrupted",
    "The request future was dropped before a result was observed.",
    INFERENCE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// The first text output was observed.
pub static FIRST_OUTPUT: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.models.inference.first_output"),
    "First model text observed",
    "The response reader produced its first nonempty text or thinking token.",
    INFERENCE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);
/// Provider-reported token usage became available.
pub static USAGE_REPORTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.models.inference.usage_reported"),
    "Provider token usage observed",
    "Reported token counts are included when available. Counts are not estimates.",
    INFERENCE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);

fn inference_event(
    trace: &LogTrace,
    context: EventContext,
    descriptor: &'static EventDescriptor,
    provider: &'static str,
    operation: &'static str,
    started: Instant,
    extras: &[EventField<'_>],
) {
    if !trace.enabled(descriptor, product_os_log_trace::DetailLevel::Standard) {
        return;
    }
    let mut fields = vec![
        EventField::new("provider", FieldValue::Code(provider)),
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new(
            "duration_ms",
            FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
        ),
    ];
    fields.extend_from_slice(extras);
    let _ = trace.emit(&Event::new(descriptor, &fields).with_context(context));
}

#[cfg(feature = "llm-api")]
struct RequestObservation<'a> {
    trace: &'a LogTrace,
    provider: &'static str,
    operation: &'static str,
    started: Instant,
    finished: bool,
}

#[cfg(feature = "llm-api")]
impl Drop for RequestObservation<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                inference_event(
                    self.trace,
                    EventContext::default(),
                    &REQUEST_INTERRUPTED,
                    self.provider,
                    self.operation,
                    self.started,
                    &[],
                )
            }));
        }
    }
}

#[cfg(feature = "llm-api")]
pub(crate) async fn observe_request<E>(
    trace: &LogTrace,
    provider: &'static str,
    operation: &'static str,
    started: Instant,
    request: impl std::future::Future<
        Output = Result<product_os_request::ProductOSResponse<product_os_request::BodyBytes>, E>,
    >,
) -> Result<product_os_request::ProductOSResponse<product_os_request::BodyBytes>, E> {
    let mut observation = RequestObservation {
        trace,
        provider,
        operation,
        started,
        finished: false,
    };
    let result = request.await;
    observation.finished = true;
    match &result {
        Ok(response) => inference_event(
            trace,
            EventContext::default(),
            &REQUEST_RETURNED,
            provider,
            operation,
            started,
            &[EventField::new(
                "status",
                FieldValue::StatusCode(response.status_code()),
            )],
        ),
        Err(_) => inference_event(
            trace,
            EventContext::default(),
            &REQUEST_FAILED,
            provider,
            operation,
            started,
            &[],
        ),
    }
    result
}

impl ResponseDiagnostics {
    pub(crate) fn observe_output(
        &mut self,
        response: Option<&str>,
        thinking: Option<&str>,
        done: bool,
        usage: Option<&super::model_response::TokenUsage>,
    ) {
        if !self.first_output_observed {
            let channel = if response.is_some_and(|s| !s.is_empty()) {
                Some("response")
            } else if thinking.is_some_and(|s| !s.is_empty()) {
                Some("thinking")
            } else {
                None
            };
            if let Some(channel) = channel {
                self.first_output_observed = true;
                inference_event(
                    &self.log_trace,
                    self.context,
                    &FIRST_OUTPUT,
                    self.provider,
                    self.operation,
                    self.started,
                    &[EventField::new("channel", FieldValue::Code(channel))],
                );
            }
        }
        if done && !self.usage_observed {
            if let Some(usage) = usage {
                let mut fields = Vec::new();
                for (key, value) in [
                    ("prompt_tokens", usage.prompt_tokens),
                    ("completion_tokens", usage.completion_tokens),
                    ("total_tokens", usage.total_tokens),
                ] {
                    if let Some(value) = value {
                        fields.push(EventField::new(key, FieldValue::Count(value as u64)));
                    }
                }
                self.usage_observed = true;
                inference_event(
                    &self.log_trace,
                    self.context,
                    &USAGE_REPORTED,
                    self.provider,
                    self.operation,
                    self.started,
                    &fields,
                );
            }
        }
    }
}

#[cfg(all(test, feature = "llm-api"))]
mod inference_observation_tests {
    use super::*;
    use product_os_log_trace::{EmitError, EventHook};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Capture(Mutex<Vec<&'static str>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            if event.descriptor.code == USAGE_REPORTED.code {
                assert!(event.fields.iter().any(|field| field.key == "total_tokens"));
            }
            self.0.lock().unwrap().push(event.descriptor.code.as_str());
            Ok(())
        }
    }

    #[test]
    fn first_output_usage_and_interruption_are_reported_once() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let mut diagnostics = ResponseDiagnostics {
            log_trace: trace.clone(),
            ..Default::default()
        };
        diagnostics.set_request_origin("ollama", "chat", Instant::now());
        let usage = super::super::model_response::TokenUsage {
            prompt_tokens: Some(2),
            completion_tokens: Some(3),
            total_tokens: Some(5),
        };
        diagnostics.observe_output(None, None, false, None);
        diagnostics.observe_output(None, Some("private content"), false, None);
        diagnostics.observe_output(Some("private content"), None, true, Some(&usage));
        diagnostics.observe_output(Some("private content"), None, true, Some(&usage));
        drop(RequestObservation {
            trace: &trace,
            provider: "ollama",
            operation: "chat",
            started: Instant::now(),
            finished: false,
        });
        assert_eq!(
            *capture.0.lock().unwrap(),
            [
                FIRST_OUTPUT.code.as_str(),
                USAGE_REPORTED.code.as_str(),
                REQUEST_INTERRUPTED.code.as_str()
            ]
        );
    }
}
