//! Reviewed CRUD diagnostics; request data and formatted errors are never exported.
use product_os_log_trace::{CodeLocation, Event, EventField, Explanation, FieldValue, LogTrace};
use product_os_routing::backend::{Body, ProductOSRouterError, Response, StatusCode};
use std::time::Instant;

pub(crate) struct Operation {
    trace: LogTrace,
    operation: &'static str,
    backend: &'static str,
    started: Instant,
    active_stage: &'static str,
    detail: Option<(&'static str, &'static str)>,
    finished: bool,
    explanation: Option<&'static str>,
    fetched: Option<u64>,
    skipped: Option<u64>,
    total: Option<u64>,
    affected: Option<u64>,
    location: Option<CodeLocation>,
}
impl Operation {
    pub(crate) fn new(trace: &LogTrace, operation: &'static str, backend: &'static str) -> Self {
        Self {
            trace: trace.clone(),
            operation,
            backend,
            started: Instant::now(),
            active_stage: "handler",
            detail: None,
            finished: false,
            explanation: None,
            fetched: None,
            skipped: None,
            total: None,
            affected: None,
            location: None,
        }
    }
    /// Record the boundary currently being awaited or processed. A dropped
    /// handler reports this stage without claiming the operation rolled back.
    pub(crate) fn enter(&mut self, stage: &'static str) {
        self.active_stage = stage;
    }
    #[track_caller]
    pub(crate) fn error_response(
        &mut self,
        stage: &'static str,
        reason: &'static str,
        error: ProductOSRouterError,
        status: &StatusCode,
    ) -> Response<Body> {
        self.detail = Some((stage, reason));
        self.location = caller_location();
        ProductOSRouterError::error_response(error, status)
    }
    #[track_caller]
    pub(crate) fn store_error_response(
        &mut self,
        stage: &'static str,
        error: &product_os_store::ProductOSStoreError,
        response_error: ProductOSRouterError,
        status: &StatusCode,
    ) -> Response<Body> {
        let (reason, explanation) = error.diagnostic_detail();
        let response = self.error_response(stage, reason, response_error, status);
        self.location = error.diagnostic_location().or(self.location);
        self.explanation = Some(explanation);
        response
    }
    pub(crate) fn query_fallback(&self) {
        self.emit(
            &crate::events::OPERATION_DEGRADED,
            "continued",
            "query_convert",
            "query_defaults_used",
            None,
        );
    }
    #[track_caller]
    pub(crate) fn extraction_rejected(&mut self, stage: &'static str, reason: &'static str) {
        self.detail = Some((stage, reason));
        self.location = caller_location();
    }
    pub(crate) fn fetched(&mut self, count: u64) {
        self.fetched = Some(count);
        self.skipped = Some(0);
    }
    #[track_caller]
    pub(crate) fn skipped_row(&mut self) {
        self.skipped = Some(self.skipped.unwrap_or(0).saturating_add(1));
        self.detail = Some(("row_decode", "invalid_row_shape"));
        self.location = caller_location();
    }
    pub(crate) fn total(&mut self, count: i64) {
        match u64::try_from(count) {
            Ok(count) => self.total = Some(count),
            Err(_) => self.detail = Some(("count", "invalid_total_count")),
        }
    }
    pub(crate) fn affected(&mut self, count: u64) {
        self.affected = Some(count);
        if count == 0 {
            self.detail = Some(("execute", "no_rows_affected"));
        }
    }
    pub(crate) fn finish(mut self, status: StatusCode) {
        let (stage, reason) = self
            .detail
            .unwrap_or(if status == StatusCode::NOT_IMPLEMENTED {
                ("dispatch", "unsupported_operation")
            } else if status.is_success() {
                ("response_build", "completed")
            } else {
                ("handler", "handler_failed")
            });
        let (descriptor, outcome) =
            if status == StatusCode::NOT_IMPLEMENTED || status.is_client_error() {
                (&crate::events::OPERATION_REJECTED, "rejected")
            } else if status.is_server_error() {
                (&crate::events::OPERATION_FAILED, "failed")
            } else if self.detail.is_some() && reason != "no_rows_affected" {
                (&crate::events::OPERATION_DEGRADED, "degraded")
            } else {
                (&crate::events::OPERATION_COMPLETED, "completed")
            };
        self.emit(descriptor, outcome, stage, reason, Some(status.as_u16()));
        self.finished = true;
    }
    fn emit(
        &self,
        descriptor: &'static product_os_log_trace::EventDescriptor,
        outcome: &'static str,
        stage: &'static str,
        reason: &'static str,
        status: Option<u16>,
    ) {
        let mut fields = vec![
            EventField::new("operation", FieldValue::Code(self.operation)),
            EventField::new("backend", FieldValue::Code(self.backend)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new("stage", FieldValue::Code(stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(if reason == "completion_unobserved" {
                        match stage {
                            "execute" => "The handler stopped waiting for the mutation result. The database may still have applied it. Check the durable state before retrying.",
                            "count" => "The handler stopped waiting for the total-count query. Previously fetched rows are reported when known, but no response outcome was observed.",
                            "fetch" => "The handler stopped waiting for the database read. No response outcome was observed.",
                            _ => explanation(reason),
                        }
                    } else {
                        self.explanation.unwrap_or_else(|| explanation(reason))
                    })
                    .expect("reviewed explanation"),
                ),
            ),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        if let Some(status) = status {
            fields.push(EventField::new("status", FieldValue::StatusCode(status)));
        }
        if let Some(location) = self.location {
            fields.push(EventField::new(
                "code_location",
                FieldValue::CodeLocation(location),
            ));
        }
        for (key, value) in [
            ("fetched_count", self.fetched),
            ("skipped_count", self.skipped),
            ("total_count", self.total),
            ("affected_count", self.affected),
        ] {
            if let Some(value) = value {
                fields.push(EventField::new(key, FieldValue::Count(value)));
            }
        }
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}

#[track_caller]
fn caller_location() -> Option<CodeLocation> {
    let caller = std::panic::Location::caller();
    CodeLocation::from_compiler_location(
        "product-os-service-handler",
        env!("CARGO_MANIFEST_DIR"),
        caller.file(),
        caller.line(),
        caller.column(),
    )
    .ok()
}
impl Drop for Operation {
    fn drop(&mut self) {
        if !self.finished {
            self.emit(
                &crate::events::OPERATION_INTERRUPTED,
                "interrupted",
                self.active_stage,
                "completion_unobserved",
                None,
            );
        }
    }
}
fn explanation(reason: &str) -> &'static str {
    match reason {
        "completed" => "The handler built a successful response after its operation completed; this does not confirm delivery to the client.",
        "unsupported_operation" => "This service operation is not implemented; use a supported CRUD method.",
        "unsupported_query_type" => "A query value has an unsupported type; use the query shapes supported by this service.",
        "query_extraction_failed" => "The HTTP query extractor could not decode the request query. Check query encoding and the expected parameter shape. Query contents are excluded.",
        "path_extraction_failed" => "The HTTP path extractor could not resolve or decode the resource identifier. Check route configuration and path encoding. The identifier is excluded.",
        "json_extraction_failed" => "The HTTP JSON extractor rejected the request body or content type. Check the media type, body size and JSON shape. Body contents are excluded.",
        "query_defaults_used" => "Query conversion failed or returned an unsupported shape. The lookup continues with default field selection and sorting; requested options were not applied.",
        "invalid_query" => "The query could not be converted to a database expression; check operators, field selection, and pagination.",
        "query_path_conflict" => "Query paths assign incompatible shapes to the same field. Check bracket nesting and repeated parameters.",
        "invalid_query_operand" => "A query operator received an unsupported value shape. Check the operator's scalar or array requirements.",
        "invalid_query_operator" => "A query operator is unsupported at this position. Check the supported comparison and logical operators.",
        "query_depth_exceeded" => "The query exceeds the supported nesting depth. Simplify the filter structure.",
        "query_group_too_large" => "The logical group exceeds the supported number of alternatives. Split or simplify the query.",
        "unexpected_query_shape" => "Query conversion produced an unsupported expression shape; check pagination and the query converter contract.",
        "invalid_row_shape" => "A decoded database row was not an object; check the row conversion contract. A successful status can indicate a skipped row.",
        "row_conversion_failed" => "A database row could not be converted to the response format; check stored types and supported conversions.",
        "count_failed" => "The total-count database query failed; check database availability, schema, and query compatibility.",
        "invalid_total_count" => "The count query returned a negative total. The value cannot be reported as a row count; check the storage adapter and count query contract.",
        "fetch_failed" => "The database read failed; check database availability, schema, and query compatibility.",
        "write_failed" => "The database mutation failed; check connectivity, constraints, permissions, and transaction state. No raw database error is exported here.",
        "no_rows_affected" => "The mutation returned successfully and the backend reported zero affected rows. Check the matching record and backend affected-row semantics; a change is unconfirmed.",
        "not_found" => "The lookup returned no matching record; check whether the resource exists and the identifier is correct.",
        "unsupported_payload" => "The request payload contains an unsupported value or shape; check this operation's accepted data types.",
        "unsupported_update_number" => "The update contains a number outside the supported signed 64-bit integer representation.",
        "unsupported_update_operator" => "The update uses an unsupported mutation operator. Check the supported update operations before retrying.",
        "completion_unobserved" => "The operation scope ended without a response outcome, for example during cancellation or unwinding. This does not prove a database mutation was rolled back.",
        _ => "The handler returned an unsuccessful response; inspect the stage and status for the affected boundary.",
    }
}
