//! Stable event descriptors for connector operations.

use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};

const AUTHENTICATION_METHODS: &[&str] = &["oauth2", "jwt", "key", "user_pass", "ip_addr", "none"];

const AUTHENTICATION_OPERATIONS: &[&str] = &[
    "token_load",
    "token_refresh",
    "header_injection",
    "body_injection",
    "jwt_generation",
    "oauth_validation",
    "jwt_validation",
    "key_validation",
    "user_pass_validation",
    "unsupported_validation",
];

const AUTHENTICATION_OUTCOMES: &[&str] = &["accepted", "rejected", "failed"];

const AUTHENTICATION_REASONS: &[&str] = &[
    "valid_credential",
    "credential_rejected",
    "token_missing",
    "token_invalid_type",
    "token_refresh_failed",
    "payload_mapping_failed",
    "credential_generation_failed",
    "validation_failed",
    "authentication_disabled",
    "unsupported_auth_method",
];

const DEFINITION_OPERATIONS: &[&str] = &["openapi_definition", "inward_routes", "outward_routes"];

const DEFINITION_OUTCOMES: &[&str] = &["completed", "failed"];

const DEFINITION_REASONS: &[&str] = &[
    "none",
    "fetch_failed",
    "invalid_json",
    "invalid_definition",
    "flow_generation_failed",
    "route_conflict",
];

static AUTHENTICATION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed meaning and cause hints without credential material.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "method",
        AUTHENTICATION_METHODS,
        "Configured authentication method category; credential values are excluded.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "operation",
        AUTHENTICATION_OPERATIONS,
        "Authentication operation being evaluated or applied.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "outcome",
        AUTHENTICATION_OUTCOMES,
        "Authentication operation outcome.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "reason",
        AUTHENTICATION_REASONS,
        "Static authentication result category without credential material or raw errors.",
    )
    .required(),
];

static DEFINITION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed stage outcome and investigation hints.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "operation",
        DEFINITION_OPERATIONS,
        "Connector definition or route-registration operation.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "outcome",
        DEFINITION_OUTCOMES,
        "Definition or route registration outcome.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "reason",
        DEFINITION_REASONS,
        "Static definition or route-registration failure category.",
    )
    .required(),
];

/// Authentication credential validation or injection outcome.
pub static AUTHENTICATION_OPERATION: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.authentication.operation"),
    "A connector authentication operation completed, was rejected, or failed.",
    "After credential validation or credential injection returns; secret values and request data are excluded.",
    AUTHENTICATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Contextual);

/// A connector definition or route registration completed or failed.
pub static DEFINITION_OPERATION: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.definition.operation"),
    "A connector definition or route-registration operation completed or failed.",
    "After an OpenAPI definition is fetched/converted or a route table is rebuilt; URLs and source documents are excluded.",
    DEFINITION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Contextual);

/// An authentication input was rejected.
pub static AUTHENTICATION_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.authentication.rejected"),
    "Connector authentication rejected",
    "Input was rejected without credential disclosure.",
    AUTHENTICATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);
/// Authentication processing failed; denial is not necessarily established.
pub static AUTHENTICATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.authentication.failed"),
    "Connector authentication failed",
    "Authentication operation could not complete.",
    AUTHENTICATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// Definition fetch, conversion, or route registration failed.
pub static DEFINITION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.definition.failed"),
    "Connector definition failed",
    "Definition or route processing did not fully complete.",
    DEFINITION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

fn auth_explanation(reason: &str) -> &'static str {
    match reason {
        "valid_credential" => "The configured credential validation returned success; this does not confirm downstream request execution or broader authorization.",
        "credential_rejected" => "The supplied credential did not satisfy the configured check; inspect authentication configuration without logging credential or identity values.",
        "token_missing" => "The configured token source had no token; check token acquisition and the configured mapping before sending the request.",
        "token_invalid_type" => "The token mapping produced an unsupported value type; check the mapping schema rather than the credential contents.",
        "token_refresh_failed" => "Token refresh failed; inspect refresh endpoint, credential configuration, and correlated transport diagnostics. A usable refreshed token was not established.",
        "payload_mapping_failed" => "Credential injection could not map the payload into the configured location; check mapping paths and value types without logging the payload.",
        "credential_generation_failed" => "Credential generation failed; inspect signing/encryption configuration and the approved security provider. No generated credential is confirmed.",
        "authentication_disabled" => "Authentication validation was requested while this authentication configuration is disabled; check connector setup and intended access policy.",
        "unsupported_auth_method" => "The requested authentication method has no supported validator on this path; select a supported method or implementation.",
        _ => "Authentication validation returned an error; this boundary does not retain a typed denial versus infrastructure cause. Inspect the underlying authentication operation before concluding credentials were invalid.",
    }
}
fn definition_explanation(operation: &str, reason: &str) -> &'static str {
    match reason {
        "fetch_failed" => "Fetching the OpenAPI document failed; check transport and configured endpoint. No source document or endpoint value is included.",
        "invalid_json" => "The fetched document could not be read as JSON; check response format and body completeness before definition conversion.",
        "invalid_definition" => "The JSON document does not match the supported OpenAPI schema; check specification version and required fields.",
        "flow_generation_failed" => "OpenAPI conversion failed while generating connector flows; inspect supported operations and mappings. Existing or earlier mutations are not claimed to be rolled back.",
        "route_conflict" => "At least one route could not be inserted, due to a conflicting or invalid pattern. Other routes may already be registered; the rebuilt table is not confirmed complete.",
        _ if operation == "openapi_definition" => "The fetched definition was converted into connector flows; this does not establish upstream availability or successful request execution.",
        _ => "The configured route-table rebuild completed without a reported insertion error; this does not establish that upstream services are ready.",
    }
}

const ROUTE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code(
        "operation",
        "Inward or outward route rebuild or incremental addition.",
    )
    .required(),
    FieldDescriptor::code("reason", "Reviewed insertion or summary category.").required(),
    FieldDescriptor::code("outcome", "Observed registration state.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Meaning and investigation hints without paths.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed route registration time.").required(),
    FieldDescriptor::count(
        "attempted",
        "Flow entries visited so far, including defaults.",
    )
    .required(),
    FieldDescriptor::count("registered", "Normal routes successfully inserted so far.").required(),
    FieldDescriptor::count("rejected", "Normal route insertions rejected so far.").required(),
    FieldDescriptor::count(
        "fallbacks",
        "Inward fallback entries selected; last entry wins if multiple.",
    )
    .required(),
];
/// Route insertion rejected without exposing the conflicting path.
pub static ROUTE_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.route.rejected"),
    "Connector route rejected",
    "Typed route insertion failure with partial counts.",
    ROUTE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);
/// Route registration finished without insertion failures.
pub static ROUTES_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.routes.completed"),
    "Connector routes registered",
    "Observed registrations, not upstream readiness.",
    ROUTE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// Route registration finished with rejected entries.
pub static ROUTES_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.routes.failed"),
    "Connector route registration incomplete",
    "Accepted routes may remain installed.",
    ROUTE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

#[cfg(feature = "definition")]
#[derive(Default)]
pub(crate) struct RouteCounts {
    pub(crate) attempted: u64,
    pub(crate) registered: u64,
    pub(crate) rejected: u64,
    pub(crate) fallbacks: u64,
}
#[cfg(feature = "definition")]
fn emit_route(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    operation: &'static str,
    reason: &'static str,
    outcome: &'static str,
    text: &'static str,
    counts: &RouteCounts,
    duration: u64,
) {
    let fields = [
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(text).expect("reviewed explanation"),
            ),
        ),
        EventField::new("duration_ms", FieldValue::DurationMs(duration)),
        EventField::new("attempted", FieldValue::Count(counts.attempted)),
        EventField::new("registered", FieldValue::Count(counts.registered)),
        EventField::new("rejected", FieldValue::Count(counts.rejected)),
        EventField::new("fallbacks", FieldValue::Count(counts.fallbacks)),
    ];
    let _ = trace.emit(&Event::new(descriptor, &fields));
}
#[cfg(feature = "definition")]
pub(crate) fn route_rejected(
    trace: &LogTrace,
    operation: &'static str,
    error: &matchit::InsertError,
    counts: &RouteCounts,
    duration: u64,
) {
    let (reason, text) = match error {
        matchit::InsertError::Conflict { .. } => ("route_conflict", "The route conflicts with an entry already inserted; inspect duplicate or overlapping route definitions. The conflicting path is excluded."),
        matchit::InsertError::InvalidParamSegment => ("parameter_segment_invalid", "The route segment contains an unsupported parameter arrangement; check parameter placement and the supported segment syntax."),
        matchit::InsertError::InvalidParam => ("parameter_invalid", "The route parameter has an invalid name or unmatched braces; check route syntax without logging request paths."),
        matchit::InsertError::InvalidCatchAll => ("catch_all_invalid", "The catch-all parameter must be at the end of the route; check wildcard placement."),
        _ => ("route_insert_failed", "The router rejected the entry with an unrecognized insertion category; check route syntax and router compatibility."),
    };
    emit_route(
        trace,
        &ROUTE_REJECTED,
        operation,
        reason,
        "rejected",
        text,
        counts,
        duration,
    );
}
#[cfg(feature = "definition")]
pub(crate) fn routes_finished(
    trace: &LogTrace,
    operation: &'static str,
    counts: &RouteCounts,
    duration: u64,
) {
    let incremental = operation.ends_with("_add");
    let text = if incremental {
        "Counts describe only this addition batch, not the whole table. Accepted routes remain installed if other entries fail. Configuration entries are retained even when runtime insertion fails; inspect rejected definitions before rebuilding. Inward fallback entries are counted separately and the last configured fallback wins. Completion does not establish upstream readiness."
    } else {
        "Counts describe entries visited and normal routes inserted or rejected. Accepted routes remain installed if other entries fail. Inward fallback entries are counted separately and the last configured fallback wins. Rebuild completion does not establish upstream readiness."
    };
    let reason = if counts.rejected > 0 {
        "entries_rejected"
    } else if incremental {
        "addition_finished"
    } else {
        "rebuild_finished"
    };
    emit_route(
        trace,
        if counts.rejected > 0 {
            &ROUTES_FAILED
        } else {
            &ROUTES_COMPLETED
        },
        operation,
        reason,
        if counts.rejected > 0 {
            "partial"
        } else {
            "completed"
        },
        text,
        counts,
        duration,
    );
}

const CALL_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("protocol", "Connector protocol category.").required(),
    FieldDescriptor::code("stage", "Last attempted outbound operation stage.").required(),
    FieldDescriptor::code("reason", "Reviewed outcome category.").required(),
    FieldDescriptor::code("outcome", "Observed local call outcome.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Meaning and investigation hints excluding payloads and endpoints.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed local connector call time.").required(),
    FieldDescriptor::count(
        "status",
        "Observed HTTP response status; absent before a response.",
    ),
    FieldDescriptor::count(
        "graphql_error_count",
        "Number of entries in an observed GraphQL errors array; absent if not an array.",
    ),
    FieldDescriptor::code(
        "graphql_data_state",
        "Observed GraphQL data field: absent, null, object, unexpected, or uninspected.",
    ),
    FieldDescriptor::code(
        "graphql_outcome",
        "Local GraphQL envelope classification; not a full schema validator.",
    ),
];
const PARTIAL_CALL_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("protocol", "Connector protocol category.").required(),
    FieldDescriptor::code("stage", "Last attempted outbound operation stage.").required(),
    FieldDescriptor::code("reason", "Reviewed outcome category.").required(),
    FieldDescriptor::code("outcome", "Observed local call outcome.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Meaning and investigation hints excluding payloads and endpoints.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed local connector call time.").required(),
    FieldDescriptor::count(
        "status",
        "Observed HTTP response status; absent before a response.",
    ),
    FieldDescriptor::count(
        "graphql_error_count",
        "Number of entries in an observed GraphQL errors array; absent if not an array.",
    )
    .required(),
    FieldDescriptor::code(
        "graphql_data_state",
        "Observed GraphQL data field: absent, null, object, unexpected, or uninspected.",
    )
    .required(),
    FieldDescriptor::code(
        "graphql_outcome",
        "Local GraphQL envelope classification; not a full schema validator.",
    )
    .required(),
];
/// Local response body conversion completed; HTTP/application success is not implied.
pub static CALL_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.call.completed"),
    "Connector call decoded",
    "Local response conversion completed; not upstream business success.",
    CALL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// Upstream returned a client-error status after body conversion.
pub static CALL_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.call.rejected"),
    "Connector upstream rejected request",
    "HTTP client-error status; body conversion may still succeed.",
    CALL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);
/// GraphQL returned data alongside reported application errors.
pub static CALL_PARTIAL: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.call.partial"),
    "Connector response contains partial data",
    "Application errors accompanied non-null data.",
    PARTIAL_CALL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);
/// Outbound connector call failed at a reviewed stage.
pub static CALL_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.call.failed"),
    "Connector call failed",
    "Failure phase with reviewed cause hints.",
    CALL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// Outbound call scope ended without an observed result.
pub static CALL_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.call.interrupted"),
    "Connector call outcome unconfirmed",
    "Call scope ended before a result was observed.",
    CALL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

const SOCKET_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("stage", "Last inbound WebSocket stage.").required(),
    FieldDescriptor::code("reason", "Reviewed socket outcome category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed socket outcome guidance.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed socket handler time.").required(),
    FieldDescriptor::count("received", "Messages received by this handler.").required(),
    FieldDescriptor::count("sent", "Messages whose send returned successfully.").required(),
    FieldDescriptor::count("failures", "Observed failed stages.").required(),
];

/// The inbound socket handler observed the end of the receive stream.
pub static SOCKET_CLOSED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.socket.closed"),
    "Connector socket handler closed",
    "The receive stream ended; successful sends do not prove peer receipt.",
    SOCKET_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// An inbound socket stage failed, possibly with a fallback response.
pub static SOCKET_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.socket.failed"),
    "Connector socket stage failed",
    "A receive, processing or send stage failed. The stage identifies whether the handler continued.",
    SOCKET_FIELDS,
).with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// A message failed while the socket handler continued with a fallback response.
pub static SOCKET_MESSAGE_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.socket.message_failed"),
    "Connector socket message failed",
    "A message could not be processed or represented as a binary response; the handler attempts an error response.",
    SOCKET_FIELDS,
).with_outcome(::product_os_log_trace::EventOutcome::Degraded);
/// The inbound socket handler ended before observing the receive stream end.
pub static SOCKET_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.connector.socket.interrupted"),
    "Connector socket handler interrupted",
    "The handler scope ended without observing a terminal socket result.",
    SOCKET_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

#[cfg(all(feature = "connectors", feature = "definition"))]
pub(crate) struct SocketObservation<'a> {
    trace: &'a LogTrace,
    started: std::time::Instant,
    stage: &'static str,
    received: u64,
    sent: u64,
    failures: u64,
    finished: bool,
}

#[cfg(all(feature = "connectors", feature = "definition"))]
impl<'a> SocketObservation<'a> {
    pub(crate) fn new(trace: &'a LogTrace) -> Self {
        Self {
            trace,
            started: std::time::Instant::now(),
            stage: "receive",
            received: 0,
            sent: 0,
            failures: 0,
            finished: false,
        }
    }
    pub(crate) fn received(&mut self) {
        self.stage = "process";
        self.received = self.received.saturating_add(1);
    }
    pub(crate) fn sending(&mut self) {
        self.stage = "send";
    }
    pub(crate) fn sent(&mut self) {
        self.sent = self.sent.saturating_add(1);
        self.stage = "receive";
    }
    pub(crate) fn failure(
        &mut self,
        reason: &'static str,
        explanation: &'static str,
        terminal: bool,
    ) {
        self.failures = self.failures.saturating_add(1);
        self.finished = terminal;
        self.emit(
            if terminal {
                &SOCKET_FAILED
            } else {
                &SOCKET_MESSAGE_FAILED
            },
            reason,
            explanation,
        );
    }
    pub(crate) fn closed(&mut self) {
        self.finished = true;
        self.stage = "receive";
        self.emit(&SOCKET_CLOSED, "receive_ended", "The receive stream ended. Sent counts describe successful local sends and do not confirm peer receipt.");
    }
    fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        detail: &'static str,
    ) {
        let fields = [
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(detail).expect("reviewed socket explanation"),
                ),
            ),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
            EventField::new("received", FieldValue::Count(self.received)),
            EventField::new("sent", FieldValue::Count(self.sent)),
            EventField::new("failures", FieldValue::Count(self.failures)),
        ];
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}

#[cfg(all(feature = "connectors", feature = "definition"))]
impl Drop for SocketObservation<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.emit(&SOCKET_INTERRUPTED, "scope_ended", "The socket handler ended before its terminal result was observed. An in-progress send or processing operation may have had effects.");
            }));
        }
    }
}
#[cfg(all(feature = "connectors", feature = "definition"))]
struct GraphqlResponse {
    errors: Option<u64>,
    data: &'static str,
    outcome: &'static str,
}
#[cfg(all(feature = "connectors", feature = "definition"))]
fn classify_graphql(value: &serde_json::Value) -> GraphqlResponse {
    let data = match value.get("data") {
        None => "absent",
        Some(serde_json::Value::Null) => "null",
        Some(serde_json::Value::Object(_)) => "object",
        Some(_) => "unexpected",
    };
    let errors = value.get("errors").and_then(serde_json::Value::as_array);
    let malformed_errors = value.get("errors").is_some()
        && errors.is_none_or(|items| {
            items.is_empty()
                || items.iter().any(|item| {
                    item.get("message")
                        .and_then(serde_json::Value::as_str)
                        .is_none()
                })
        });
    let outcome = if !value.is_object() || malformed_errors || data == "unexpected" {
        "unexpected_envelope"
    } else if errors.is_some_and(|items| !items.is_empty()) {
        if data == "object" {
            "partial_data"
        } else {
            "application_errors"
        }
    } else if data == "absent" {
        "unexpected_envelope"
    } else {
        "no_reported_errors"
    };
    GraphqlResponse {
        errors: errors.map(|items| items.len() as u64),
        data,
        outcome,
    }
}

#[cfg(all(feature = "connectors", feature = "definition"))]
pub(crate) struct OutboundCall<'a> {
    trace: &'a LogTrace,
    protocol: &'static str,
    stage: &'static str,
    started: std::time::Instant,
    finished: bool,
    status: Option<u16>,
    graphql: Option<GraphqlResponse>,
    cause: Option<(&'static str, &'static str)>,
}
#[cfg(all(feature = "connectors", feature = "definition"))]
impl<'a> OutboundCall<'a> {
    pub(crate) fn new(trace: &'a LogTrace, protocol: &'static str) -> Self {
        Self {
            trace,
            protocol,
            stage: "uri",
            started: std::time::Instant::now(),
            finished: false,
            status: None,
            graphql: None,
            cause: None,
        }
    }
    pub(crate) fn graphql_non_json_response(&mut self) {
        self.graphql = Some(GraphqlResponse {
            errors: None,
            data: "uninspected",
            outcome: "non_json_response",
        });
    }
    pub(crate) fn graphql_response(&mut self, value: &serde_json::Value) {
        self.graphql = Some(classify_graphql(value));
    }
    pub(crate) fn status(&mut self, status: Option<u16>) {
        self.status = status;
    }
    pub(crate) fn stage(&mut self, stage: &'static str) {
        self.stage = stage;
    }
    pub(crate) fn request_error(&mut self, error: &product_os_request::ProductOSRequestError) {
        use product_os_request::ProductOSRequestError as Error;
        let cause = match error {
            Error::InvalidUri(_) => Some((
                "request_uri_invalid",
                "The request client rejected the URI. Check endpoint configuration; the URI is excluded.",
            )),
            Error::Timeout(_) => Some((
                "request_timed_out",
                "The request client reported a timeout. Check the configured deadline and upstream availability; request details are excluded.",
            )),
            Error::Tls(_) => Some((
                "request_tls_failed",
                "The request client reported a TLS failure. Check the integration's trust and certificate configuration; certificate and endpoint details are excluded.",
            )),
            Error::BodyError(_) => Some((
                "response_body_failed",
                "The request client could not read or parse the response body. Check response completeness and format; body contents are excluded.",
            )),
            _ => None,
        };
        if cause.is_some() {
            self.cause = cause;
        }
    }
    pub(crate) fn product_error(&mut self, error: &product_os_utilities::ProductOSError) {
        use product_os_utilities::ProductOSError as Error;
        if self.cause.is_some() {
            return;
        }
        self.cause = match error {
            Error::Timeout(_) => Some((
                "mapping_timed_out",
                "The mapping operation reported a timeout. Check the transformation and its dependencies; raw error details are excluded.",
            )),
            Error::Io(_) => Some((
                "mapping_io_failed",
                "The mapping operation reported an I/O failure. Check the configured input and storage availability; raw error details are excluded.",
            )),
            Error::Parse(_) => Some((
                "mapping_parse_failed",
                "The mapping operation reported a parsing or validation failure. Check the configured value shape and transformation rules; raw input is excluded.",
            )),
            Error::NotFound(_) => Some((
                "mapping_value_missing",
                "The mapping operation reported a missing resource. Check required input values and mapping configuration; raw identifiers are excluded.",
            )),
            _ => None,
        };
    }
    fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        outcome: &'static str,
        explanation: &'static str,
    ) {
        let mut fields = std::vec![
            EventField::new("protocol", FieldValue::Code(self.protocol)),
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed explanation"),
                ),
            ),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        if let Some(status) = self.status {
            fields.push(EventField::new(
                "status",
                FieldValue::Count(u64::from(status)),
            ));
        }
        if let Some(graphql) = &self.graphql {
            if let Some(errors) = graphql.errors {
                fields.push(EventField::new(
                    "graphql_error_count",
                    FieldValue::Count(errors),
                ));
            }
            fields.push(EventField::new(
                "graphql_data_state",
                FieldValue::Code(graphql.data),
            ));
            fields.push(EventField::new(
                "graphql_outcome",
                FieldValue::Code(graphql.outcome),
            ));
        }
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
    pub(crate) fn finish(&mut self, succeeded: bool) {
        self.finished = true;
        if succeeded {
            if self.status.is_some_and(|status| status >= 500) {
                self.emit(&CALL_FAILED, "upstream_server_error", "response_decoded", "The upstream returned a server-error HTTP status and its body was converted. Check upstream availability and request-level diagnostics; body conversion does not make the operation successful.");
                return;
            }
            if self
                .status
                .is_some_and(|status| (400..500).contains(&status))
            {
                self.emit(&CALL_REJECTED, "upstream_client_error", "response_decoded", "The upstream returned a client-error HTTP status and its body was converted. Check credentials, permissions, request shape, resource existence, or rate limits according to the status; no specific cause is inferred from status alone.");
                return;
            }
            if let Some(graphql) = &self.graphql {
                match graphql.outcome {
                    "partial_data" => {
                        self.emit(&CALL_PARTIAL, "graphql_partial_data", "partial", "The decoded GraphQL response contains an object-valued data field and reported errors. Some fields may be unavailable; inspect resolver, authorization, and input handling through protected diagnostics. Error messages, paths, extensions, and data values are excluded.");
                        return;
                    }
                    "application_errors" => {
                        self.emit(&CALL_FAILED, "graphql_application_errors", "failed", "The decoded GraphQL response reports errors without object-valued data. HTTP success does not establish application success. Check operation validation, authorization, and resolver failures; provider messages and payloads are excluded.");
                        return;
                    }
                    "non_json_response" => {
                        self.emit(&CALL_FAILED, "graphql_media_type_unexpected", "unconfirmed", "The response was read as text because its media type was not a supported GraphQL JSON type. Check endpoint routing and content type; application success is unconfirmed and the body is excluded. Multipart and streaming responses are not handled by this path.");
                        return;
                    }
                    "unexpected_envelope" => {
                        self.emit(&CALL_FAILED, "graphql_envelope_unexpected", "failed", "The decoded JSON does not have the expected GraphQL data/errors shape. Check endpoint selection and response format. This is a basic envelope check, not schema validation; no provider content is logged.");
                        return;
                    }
                    _ => {}
                }
            }
            self.emit(&CALL_COMPLETED, "response_decoded", "completed", "The response body was converted to a connector mapping. This does not establish a successful HTTP status or application-level outcome; inspect request status diagnostics and response semantics.");
        } else if let Some((reason, explanation)) = self.cause {
            self.emit(&CALL_FAILED, reason, "failed", explanation);
        } else {
            let (reason, explanation) = match self.stage {
                "uri" => ("uri_generation_failed", "The configured outbound URI could not be generated; check addresses, protocol, port, and path configuration."),
                "route" => ("route_missing", "No registered outbound route matched the requested path; check registration failures and route parameter syntax."),
                "method" => ("method_missing", "The matched route has no definition for the requested method; check method naming and supported operations."),
                "query" => ("query_mapping_failed", "Configured query data could not be extracted; check mapping shape and required values."),
                "headers" => ("header_mapping_failed", "Configured header data could not be extracted; check mapping shape. Header values are excluded."),
                "payload" => ("payload_mapping_failed", "The input mapping could not be read; check its configured source and value shape."),
                "input_transform" => ("input_transform_failed", "The input transformation failed; check expected fields and transformation rules."),
                "json_transform" => ("json_transform_failed", "The mapped input could not be converted to JSON; check transformation format and value types."),
                "request_format" => ("request_format_invalid", "The transformation returned a non-JSON value for a JSON request body; check the input transformation contract."),
                "transport" => ("request_failed", "Request execution failed before a response was available; inspect request-level diagnostics for configuration, timeout, TLS, and transport causes."),
                "json_response" => ("json_response_failed", "The response could not be read or decoded as JSON; inspect request body diagnostics and verify content type and response completeness."),
                "text_response" => ("text_response_failed", "The response could not be read as text; inspect body-read diagnostics and response encoding."),
                "unsupported" => ("operation_unsupported", "Outbound WebSocket calls are not implemented; configure a supported transport. No connection was attempted."),
                _ => ("call_failed", "The connector call failed at an unclassified stage; inspect lower-level diagnostics."),
            };
            self.emit(&CALL_FAILED, reason, "failed", explanation);
        }
    }
}
#[cfg(all(feature = "connectors", feature = "definition"))]
impl Drop for OutboundCall<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.emit(&CALL_INTERRUPTED, "scope_ended", "unconfirmed", "The outbound call scope ended before its result was observed. This can follow cancellation or unwinding; it does not establish that remote work stopped or was rolled back.");
        }
    }
}

/// Complete descriptor manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[
    &SOCKET_CLOSED,
    &SOCKET_FAILED,
    &SOCKET_MESSAGE_FAILED,
    &SOCKET_INTERRUPTED,
    &CALL_COMPLETED,
    &CALL_PARTIAL,
    &CALL_REJECTED,
    &CALL_FAILED,
    &CALL_INTERRUPTED,
    &AUTHENTICATION_OPERATION,
    &AUTHENTICATION_REJECTED,
    &AUTHENTICATION_FAILED,
    &DEFINITION_OPERATION,
    &DEFINITION_FAILED,
    &ROUTE_REJECTED,
    &ROUTES_COMPLETED,
    &ROUTES_FAILED,
];

/// Emits a typed authentication outcome to the explicitly injected consumer.
pub fn emit_authentication_operation(
    log_trace: &LogTrace,
    method: &'static str,
    operation: &'static str,
    outcome: &'static str,
    reason: &'static str,
) {
    let fields = [
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(auth_explanation(reason)).expect("reviewed explanation"),
            ),
        ),
        EventField::new("method", FieldValue::Code(method)),
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new("reason", FieldValue::Code(reason)),
    ];
    let descriptor = match outcome {
        "rejected" => &AUTHENTICATION_REJECTED,
        "failed" => &AUTHENTICATION_FAILED,
        _ => &AUTHENTICATION_OPERATION,
    };
    let _ = log_trace.emit(&Event::new(descriptor, &fields));
}

/// Emits a typed connector definition or route-registration outcome.
pub fn emit_definition_operation(
    log_trace: &LogTrace,
    operation: &'static str,
    outcome: &'static str,
    reason: &'static str,
) {
    let fields = [
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(definition_explanation(operation, reason))
                    .expect("reviewed explanation"),
            ),
        ),
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new("reason", FieldValue::Code(reason)),
    ];
    let _ = log_trace.emit(&Event::new(
        if outcome == "failed" {
            &DEFINITION_FAILED
        } else {
            &DEFINITION_OPERATION
        },
        &fields,
    ));
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::prelude::v1::*;
    use std::sync::Mutex;
    #[derive(Default)]
    pub(crate) struct Capture(pub(crate) Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl product_os_log_trace::EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
            event.validate().unwrap();
            for omitted in event.fields {
                let fields: Vec<_> = event
                    .fields
                    .iter()
                    .filter(|field| field.key != omitted.key)
                    .map(|field| EventField::new(field.key, field.value))
                    .collect();
                assert_eq!(
                    Event::new(event.descriptor, &fields).validate().is_err(),
                    event
                        .descriptor
                        .fields
                        .iter()
                        .any(|field| field.key == omitted.key && field.required)
                );
            }
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                event
                    .fields
                    .iter()
                    .map(|field| {
                        (
                            field.key.into(),
                            match field.value {
                                FieldValue::Code(value) => value.into(),
                                FieldValue::Explanation(value) => value.as_str().into(),
                                FieldValue::Count(value) | FieldValue::DurationMs(value) => {
                                    value.to_string()
                                }
                                _ => core::panic!("unexpected field"),
                            },
                        )
                    })
                    .collect(),
            ));
            Ok(())
        }
    }
    #[cfg(all(feature = "connectors", feature = "definition"))]
    #[test]
    fn diagnostic_socket_stages_track_fallbacks_and_unconfirmed_sends() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        {
            let mut socket = SocketObservation::new(&trace);
            socket.received();
            socket.failure("processing_failed", "Reviewed processing failure.", false);
            socket.sending();
            socket.sent();
            socket.received();
            socket.sending();
            socket.failure("send_failed", "Reviewed send failure.", true);
        }
        {
            let mut socket = SocketObservation::new(&trace);
            socket.received();
            socket.sending();
        }
        {
            let mut socket = SocketObservation::new(&trace);
            socket.closed();
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 4);
        for (index, descriptor, stage, received, sent, failures) in [
            (0, &SOCKET_MESSAGE_FAILED, "process", "1", "0", "1"),
            (1, &SOCKET_FAILED, "send", "2", "1", "2"),
            (2, &SOCKET_INTERRUPTED, "send", "1", "0", "0"),
            (3, &SOCKET_CLOSED, "receive", "0", "0", "0"),
        ] {
            assert_eq!(records[index].0, descriptor.code.as_str());
            for (key, value) in [
                ("stage", stage),
                ("received", received),
                ("sent", sent),
                ("failures", failures),
            ] {
                assert!(records[index].1.iter().any(|(k, v)| k == key && v == value));
            }
            assert_eq!(
                product_os_log_trace::tracing::validate_policy_coverage(
                    descriptor,
                    product_os_log_trace::tracing::product_os_server_default_policy(
                        descriptor.code.as_str()
                    ),
                    &[],
                ),
                Ok(())
            );
        }
    }
    #[test]
    fn diagnostic_authentication_outcomes_and_required_explanations() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        for reason in AUTHENTICATION_REASONS {
            let outcome = match *reason {
                "valid_credential" => "accepted",
                "credential_rejected" => "rejected",
                _ => "failed",
            };
            emit_authentication_operation(&trace, "key", "key_validation", outcome, reason);
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), AUTHENTICATION_REASONS.len());
        assert_eq!(records[0].0, AUTHENTICATION_OPERATION.code.as_str());
        assert_eq!(records[1].0, AUTHENTICATION_REJECTED.code.as_str());
        assert!(records[2..]
            .iter()
            .all(|(code, _)| code == AUTHENTICATION_FAILED.code.as_str()));
        let explanations: std::collections::HashSet<_> = records
            .iter()
            .map(|(_, fields)| {
                fields
                    .iter()
                    .find(|(key, _)| key == "explanation")
                    .unwrap()
                    .1
                    .as_str()
            })
            .collect();
        assert_eq!(explanations.len(), AUTHENTICATION_REASONS.len());
    }
    #[test]
    fn diagnostic_definition_outcomes_and_consumer_policy() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        for reason in DEFINITION_REASONS {
            emit_definition_operation(
                &trace,
                "openapi_definition",
                if *reason == "none" {
                    "completed"
                } else {
                    "failed"
                },
                reason,
            );
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), DEFINITION_REASONS.len());
        assert_eq!(records[0].0, DEFINITION_OPERATION.code.as_str());
        assert!(records[1..]
            .iter()
            .all(|(code, _)| code == DEFINITION_FAILED.code.as_str()));
        for descriptor in ALL {
            assert_eq!(
                product_os_log_trace::tracing::validate_policy_coverage(
                    descriptor,
                    product_os_log_trace::tracing::product_os_server_default_policy(
                        descriptor.code.as_str()
                    ),
                    &[]
                ),
                Ok(())
            );
        }
    }
}


#[cfg(test)]
mod observability_policy_contract {
    use super::*;
    use product_os_log_trace::tracing::{product_os_server_default_policy, validate_policy_coverage};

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
