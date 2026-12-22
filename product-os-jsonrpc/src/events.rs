//! Safe JSON-RPC stdio transport event points.

use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};

const OPERATION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Allowlisted JSON-RPC method category.").required(),
    FieldDescriptor::code("outcome", "Protocol operation outcome category.").required(),
    FieldDescriptor::code("reason", "Static protocol or transport reason category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed cause and guidance.").required(),
    FieldDescriptor::code("stage", "Transport or dispatch stage.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed time in milliseconds.").required(),
    FieldDescriptor::code("framing", "Stdio framing mode category.").required(),
];
const EOF_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::count("frames_processed", "Number of frames read before EOF.").required(),
    FieldDescriptor::code("reason", "Reason the input loop ended.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed meaning of input closure.").required(),
    FieldDescriptor::code("stage", "Transport stage.").required(),
    FieldDescriptor::code("outcome", "Observed input outcome.").required(),
];

/// A JSON-RPC request or notification completed.
pub static REQUEST_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.jsonrpc.request.completed"),
    "A JSON-RPC request or notification completed.",
    "After dispatch and any response write completed successfully.",
    OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// A JSON-RPC frame was rejected by parser or protocol validation.
pub static REQUEST_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.jsonrpc.request.rejected"),
    "A JSON-RPC request or notification was rejected.",
    "After malformed JSON, invalid envelope, or a protocol-level rejection.",
    OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// A JSON-RPC transport or handler operation failed.
pub static OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.jsonrpc.operation.failed"),
    "A JSON-RPC transport or handler operation failed.",
    "After a frame read, response write, or handler operation fails.",
    OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// The JSON-RPC stdio peer closed its input stream.
pub static TRANSPORT_EOF: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.jsonrpc.transport.eof"),
    "The JSON-RPC stdio peer reached EOF.",
    "When the server loop observes end-of-input.",
    EOF_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Observed);

/// A host lifecycle transition was requested; this does not imply worker termination.
pub static TRANSPORT_LIFECYCLE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.jsonrpc.transport.lifecycle"),
    "A stdio transport lifecycle transition was requested.",
    "After response flushing for restart, or when the host observes a shutdown signal.",
    OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Contextual);

/// A client action completed; stage and explanation define what was confirmed.
pub static CLIENT_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.jsonrpc.client.completed"), "A JSON-RPC client action completed.",
    "After process spawn, response receipt, notification flush, or child reaping; spawning is not protocol readiness.", OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// Allowlisted request categories. Arbitrary method names are never attached.
pub fn method_category(method: &str) -> &'static str {
    match method {
        "initialize" => "initialize",
        "initialized" => "lsp_initialized",
        "shutdown" => "lsp_shutdown",
        "exit" => "lsp_exit",
        "textDocument/didOpen" => "lsp_document_open",
        "textDocument/didChange" => "lsp_document_change",
        "textDocument/didClose" => "lsp_document_close",
        "textDocument/definition" => "lsp_definition",
        "textDocument/references" => "lsp_references",
        "textDocument/hover" => "lsp_hover",
        "textDocument/documentSymbol" => "lsp_document_symbols",
        "workspace/symbol" => "lsp_workspace_symbols",
        "textDocument/rename" => "lsp_rename",
        "textDocument/prepareRename" => "lsp_prepare_rename",
        "textDocument/codeAction" => "lsp_code_action",
        "textDocument/formatting" => "lsp_formatting",
        "notifications/initialized" => "initialized_notification",
        "notifications/cancelled" => "cancelled_notification",
        "ping" => "ping",
        "tools/list" => "tools_list",
        "tools/call" => "tools_call",
        "resources/list" => "resources_list",
        "resources/read" => "resources_read",
        "resources/templates/list" => "resource_templates_list",
        "prompts/list" => "prompts_list",
        "prompts/get" => "prompts_get",
        "completion/complete" => "completion",
        "logging/setLevel" => "logging_level_change",
        "server/discover" => "server_discover",
        "resources/subscribe" => "resources_subscribe",
        "resources/unsubscribe" => "resources_unsubscribe",
        "notifications/drain" => "notifications_drain",
        "tasks/get" => "tasks_get",
        "tasks/result" => "tasks_result",
        "tasks/cancel" => "tasks_cancel",
        _ => "other",
    }
}

/// Emit one typed operation event. All strings are producer-owned categories.
pub fn emit_operation(
    log_trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    method: &'static str,
    outcome: &'static str,
    reason: &'static str,
    duration_ms: u64,
    framing: &'static str,
) {
    let explanation = match reason {
        "malformed_json" => "The frame does not contain valid JSON; check peer serialization.",
        "invalid_envelope" => "The JSON-RPC envelope is invalid; check version and required fields.",
        "none" => "Dispatch and response delivery completed successfully.",
        _ => "The operation did not complete as expected; inspect the reported stage and related domain diagnostics.",
    };
    emit_operation_detail(
        log_trace,
        descriptor,
        method,
        outcome,
        reason,
        explanation,
        reason,
        duration_ms,
        framing,
    );
}

/// Emit reviewed diagnostic detail without exporting raw transport or handler errors.
#[allow(clippy::too_many_arguments)]
pub fn emit_operation_detail(
    log_trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    method: &'static str,
    outcome: &'static str,
    reason: &'static str,
    explanation: &'static str,
    stage: &'static str,
    duration_ms: u64,
    framing: &'static str,
) {
    let fields = [
        EventField::new("operation", FieldValue::Code(method)),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed explanation"),
            ),
        ),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("duration_ms", FieldValue::DurationMs(duration_ms)),
        EventField::new("framing", FieldValue::Code(framing)),
    ];
    let _ = log_trace.emit(&Event::new(descriptor, &fields));
}

/// Emit a bounded end-of-stream record.
pub fn emit_eof(log_trace: &LogTrace, frames_processed: u64) {
    let fields = [
        EventField::new("frames_processed", FieldValue::Count(frames_processed)),
        EventField::new("reason", FieldValue::Code("input_eof")),
        EventField::new("explanation", FieldValue::Explanation(Explanation::from_reviewed(
            "The input stream reached EOF. Response delivery remains unconfirmed."
        ).expect("reviewed EOF explanation"))),
        EventField::new("stage", FieldValue::Code("frame_read")),
        EventField::new("outcome", FieldValue::Code("input_closed")),
    ];
    let _ = log_trace.emit(&Event::new(&TRANSPORT_EOF, &fields));
}

/// Complete producer descriptor manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[
    &REQUEST_COMPLETED,
    &REQUEST_REJECTED,
    &OPERATION_FAILED,
    &TRANSPORT_EOF,
    &TRANSPORT_LIFECYCLE,
    &CLIENT_COMPLETED,
];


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
