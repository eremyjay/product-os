//! Stable event contracts for local content import diagnostics.

use product_os_log_trace::{EventCode, EventDescriptor, FieldDescriptor};

const SETUP_STEPS: &[&str] = &[
    "site",
    "templates",
    "javascript",
    "stylesheet",
    "fonts",
    "images",
    "files",
    "error_pages",
    "views",
    "applets",
    "cms",
    "complete",
];
const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Import boundary.").required(),
    FieldDescriptor::code("reason", "Reviewed cause or progress category.").required(),
    FieldDescriptor::code("outcome", "Observed result.").required(),
    FieldDescriptor::explanation("explanation", "Meaning and investigation hints.").required(),
    FieldDescriptor::code_with_values("step", SETUP_STEPS, "Content stage when known."),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed asset category time when supplied."),
    FieldDescriptor::count(
        "observed_files",
        "UTF-8 regular-file entries reached by this category.",
    ),
    FieldDescriptor::count(
        "skipped_paths",
        "Non-UTF-8 paths skipped before metadata or processing.",
    ),
    FieldDescriptor::count(
        "ignored_count",
        "Entries ignored for the named reason; no names or values.",
    ),
    FieldDescriptor::count(
        "asset_count",
        "File entries processed in this category; not a new-row count.",
    ),
];

const ASSET_SUMMARY_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Last asset-category boundary.").required(),
    FieldDescriptor::code("reason", "Reviewed completion or termination reason.").required(),
    FieldDescriptor::code("outcome", "Observed category result.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Meaning and limitations of partial progress.",
    )
    .required(),
    FieldDescriptor::code_with_values("step", SETUP_STEPS, "Content stage when known."),
    FieldDescriptor::count(
        "ignored_count",
        "Entries ignored for a named reason when supplied.",
    ),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed asset category time.").required(),
    FieldDescriptor::count("observed_files", "UTF-8 regular files encountered.").required(),
    FieldDescriptor::count(
        "asset_count",
        "Files whose processing returned success; not new rows.",
    )
    .required(),
    FieldDescriptor::count(
        "skipped_paths",
        "Non-UTF-8 paths skipped before metadata or processing.",
    )
    .required(),
];

pub static SETUP_STAGE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content_setup.stage"),
    "Local content setup reached a named stage.",
    "While creating the site record or importing one content category.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Observed);
pub static ASSETS_DISCOVERED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content_setup.assets.discovered"),
    "Local content asset entries were processed.",
    "After the producer finishes processing file entries for one asset category; this is not a count of newly inserted rows.",
    ASSET_SUMMARY_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Observed);
pub static CONTENT_WRITE_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content_setup.write.failed"),
    "A content or asset write failed.",
    "When a database operation fails; file names, paths, and raw database errors are excluded.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static REFERENCE_CHECK_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content_setup.reference_check.failed"),
    "A content reference uniqueness check failed.",
    "When a database lookup used to generate a unique reference fails.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static CONTENT_SETUP_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content_setup.completed"),
    "The configured local content import completed.",
    "After all enabled content categories have been imported.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

pub static OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content_setup.operation.failed"),
    "Content import operation failed",
    "Filesystem or other non-write import failure.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static SETUP_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content_setup.failed"),
    "Content import stopped",
    "A child operation failed; prior writes may remain applied.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

pub static OPERATION_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content_setup.operation.degraded"),
    "Content import continued with omissions",
    "Invalid configuration or unreadable metadata was ignored.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);
pub static OPERATION_SKIPPED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content_setup.operation.skipped"),
    "Content import item skipped",
    "An unsupported item was intentionally skipped.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);

pub static ASSET_BATCH_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content_setup.assets.failed"),
    "Asset category stopped",
    "Partial observed and processed counts after a child failure.",
    ASSET_SUMMARY_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static ASSET_BATCH_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content_setup.assets.interrupted"),
    "Asset category interrupted",
    "Partial counts without a confirmed terminal operation result.",
    ASSET_SUMMARY_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

pub static ALL: &[&EventDescriptor] = &[
    &SETUP_STAGE,
    &ASSETS_DISCOVERED,
    &CONTENT_WRITE_FAILED,
    &REFERENCE_CHECK_FAILED,
    &CONTENT_SETUP_COMPLETED,
    &OPERATION_FAILED,
    &SETUP_FAILED,
    &OPERATION_DEGRADED,
    &OPERATION_SKIPPED,
    &ASSET_BATCH_FAILED,
    &ASSET_BATCH_INTERRUPTED,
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
