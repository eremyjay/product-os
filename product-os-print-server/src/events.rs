//! Stable event contracts for the IPP print server.

use product_os_log_trace::{EventCode, EventDescriptor, FieldDescriptor};

const DETAIL_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Stable event reason.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed cause, outcome, and guidance.")
        .required(),
    FieldDescriptor::code("stage", "Request or job lifecycle stage.").required(),
    FieldDescriptor::count(
        "byte_count",
        "Document bytes supplied to the processor, when known.",
    ),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed operation time, when measured."),
    FieldDescriptor::count("job_id", "Job identifier scoped to this printer instance."),
    FieldDescriptor::duration_ms("queue_ms", "Time from job creation to processing, when known."),
];

/// Printer discovery registration failed.
pub static DISCOVERY_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.print_server.discovery.failed"),
    "Printer discovery registration failed.",
    "When the local printer advertisement could not be registered.",
    DETAIL_FIELDS,
).with_outcome(product_os_log_trace::EventOutcome::Failed);

pub static REQUEST_RECEIVED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.print_server.request.received"),
    "An IPP request reached the print server.",
    "After the request handler receives the HTTP request.",
    &[],
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);
pub static REQUEST_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.print_server.request.rejected"),
    "An IPP request was rejected.",
    "When content type, protocol version, request ID, operation, or request attributes fail validation.",
    DETAIL_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Rejected);
pub static REQUEST_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.print_server.request.failed"),
    "An IPP request could not be processed.",
    "When request decoding, printer lookup, or response encoding fails.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static PRINTER_STARTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.print_server.printer.started"),
    "The printer entered its accepting state.",
    "When the printer service starts.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Started);
pub static PRINTER_STOPPED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.print_server.printer.stopped"),
    "The printer entered its stopped state.",
    "When the printer service stops.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
pub static PRINT_JOB_ACCEPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.print_server.job.accepted"),
    "A print job passed request validation and was queued for processing.",
    "After an IPP Print-Job request is accepted.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Succeeded);
pub static PRINT_JOB_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.print_server.job.completed"),
    "A print job completed successfully.",
    "After the configured print processor returns success.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
pub static PRINT_JOB_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.print_server.job.failed"),
    "A print job failed.",
    "After the configured print processor returns an error; job content and error text are excluded.",
    DETAIL_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

pub static JOB_CANCELLATION_REQUESTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.print_server.job.cancellation_requested"),
    "Job cancellation requested.",
    "After cancellation is marked locally, before the processor confirms cleanup.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Started);
pub static JOB_CANCELLED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.print_server.job.cancelled"), "Processor cancellation completed.",
    "After the processor's cancel callback returns success; physical output depends on its contract.", DETAIL_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);
pub static JOB_CANCELLATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.print_server.job.cancellation_failed"),
    "Processor cancellation failed.",
    "When acquiring the job lock or invoking processor cancellation fails.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

pub static ALL: &[&EventDescriptor] = &[
    &DISCOVERY_FAILED,
    &REQUEST_RECEIVED,
    &REQUEST_REJECTED,
    &REQUEST_FAILED,
    &PRINTER_STARTED,
    &PRINTER_STOPPED,
    &PRINT_JOB_ACCEPTED,
    &PRINT_JOB_COMPLETED,
    &PRINT_JOB_FAILED,
    &JOB_CANCELLATION_REQUESTED,
    &JOB_CANCELLED,
    &JOB_CANCELLATION_FAILED,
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
