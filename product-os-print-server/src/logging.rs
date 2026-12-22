//! Reviewed IPP diagnostics without document, device, or user payloads.
use crate::events;
use product_os_log_trace::{Event, EventDescriptor, EventField, Explanation, FieldValue, LogTrace};
use product_os_utilities::ProductOSError;

pub(crate) fn emit(trace: &LogTrace, descriptor: &'static EventDescriptor) {
    if descriptor.code == events::REQUEST_RECEIVED.code {
        let _ = trace.emit(&Event::new(descriptor, &[]));
    } else {
        let (reason, text) = if descriptor.code == events::PRINTER_STARTED.code {
            ("accepting", "The printer service entered its accepting state; this does not confirm device readiness.")
        } else {
            ("stopped", "The printer service entered its stopped state.")
        };
        emit_detail(trace, descriptor, reason, text, "printer_state", None, None);
    }
}

pub(crate) fn emit_detail(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    reason: &'static str,
    explanation: &'static str,
    stage: &'static str,
    bytes: Option<u64>,
    duration: Option<u64>,
) {
    emit_job_detail(trace, descriptor, reason, explanation, stage, bytes, duration, None, None);
}

pub(crate) fn emit_job_detail(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    reason: &'static str,
    explanation: &'static str,
    stage: &'static str,
    bytes: Option<u64>,
    duration: Option<u64>,
    job_id: Option<usize>,
    queue_ms: Option<u64>,
) {
    let mut fields = vec![
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed explanation"),
            ),
        ),
        EventField::new("stage", FieldValue::Code(stage)),
    ];
    if let Some(bytes) = bytes {
        fields.push(EventField::new("byte_count", FieldValue::Count(bytes)));
    }
    if let Some(duration) = duration {
        fields.push(EventField::new(
            "duration_ms",
            FieldValue::DurationMs(duration),
        ));
    }
    if let Some(id) = job_id {
        fields.push(EventField::new("job_id", FieldValue::Count(id as u64)));
    }
    if let Some(duration) = queue_ms {
        fields.push(EventField::new("queue_ms", FieldValue::DurationMs(duration)));
    }
    let _ = trace.emit(&Event::new(descriptor, &fields));
}

pub(crate) fn emit_rejection(trace: &LogTrace, reason: &'static str) {
    let (stage, explanation) = match reason {
        "content_type" => ("http_headers", "The request must declare application/ipp; check the client's content type."),
        "decode" => ("request_decode", "The request body could not be decoded as IPP; check framing, attributes, and compression."),
        "protocol_version" => ("protocol_validate", "The IPP major version is unsupported; use a supported protocol version."),
        "request_id" => ("protocol_validate", "The IPP request identifier is invalid; the protocol requires a nonzero identifier."),
        "operation_id" | "unsupported_operation" => ("operation_dispatch", "The requested IPP operation is unsupported or malformed; check the server's supported operations."),
        "operation_attributes" => ("attributes_validate", "Required IPP operation attributes are missing or malformed; check attribute types and ordering."),
        "compression_attribute" => ("decompress", "The compression attribute has an invalid type; supply a supported compression keyword."),
        "decompression_failed" => ("decompress", "The compressed document could not be decoded; check the selected compression mode and payload integrity."),
        "unsupported_compression" => ("decompress", "The requested compression is unsupported by this build; use an advertised compression mode."),
        _ => ("request_validate", "The print request was rejected; inspect the protocol requirements for this operation."),
    };
    emit_detail(
        trace,
        &events::REQUEST_REJECTED,
        reason,
        explanation,
        stage,
        None,
        None,
    );
}

pub(crate) fn error_detail(error: &ProductOSError) -> (&'static str, &'static str) {
    match error {
        ProductOSError::Io(_) => ("io_failed", "The processor or request operation encountered I/O failure; inspect device, spool, and transport diagnostics."),
        ProductOSError::Timeout(_) => ("operation_timeout", "The operation exceeded its deadline; inspect processor or device responsiveness."),
        ProductOSError::Parse(_) => ("data_invalid", "The operation rejected malformed data; check the supported document and protocol formats."),
        ProductOSError::NotFound(_) => ("resource_missing", "A required job, device, or resource was absent; inspect its lifecycle and configuration."),
        _ => ("operation_failed", "The operation returned an unclassified error; inspect the processor or request implementation for its originating cause."),
    }
}

pub(crate) fn emit_error(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    error: &ProductOSError,
    stage: &'static str,
    bytes: Option<u64>,
    duration: Option<u64>,
) {
    let (reason, explanation) = error_detail(error);
    emit_detail(
        trace,
        descriptor,
        reason,
        explanation,
        stage,
        bytes,
        duration,
    );
}

pub(crate) fn emit_lock_timeout(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    stage: &'static str,
) {
    emit_detail(trace, descriptor, "lock_timeout", "The operation could not acquire its lock within ten seconds; inspect contention or a stalled processor.", stage, None, None);
}
