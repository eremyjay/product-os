//! Crawler diagnostics with reviewed explanations and observed outcomes.
use product_os_log_trace::{EventCode, EventDescriptor, FieldDescriptor};

static LINK_SUMMARY_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::count("link_count", "Candidates returned by link extraction.").required(),
    FieldDescriptor::count("invalid_count", "Candidates that could not be parsed.").required(),
    FieldDescriptor::count("out_of_scope_count", "Candidates rejected by crawl scope.").required(),
    FieldDescriptor::count(
        "revisit_skipped_count",
        "Candidates skipped by revisit policy.",
    )
    .required(),
    FieldDescriptor::count(
        "queue_returned_count",
        "Successful queue calls, including sink acknowledgments.",
    )
    .required(),
    FieldDescriptor::count(
        "failed_count",
        "Candidates whose serialization or queue call failed.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Time spent processing the extracted candidates.",
    )
    .required(),
    FieldDescriptor::code("reason", "Observed summary reason.").required(),
    FieldDescriptor::explanation("explanation", "Meaning and limits of the summary.").required(),
    FieldDescriptor::code("outcome", "Candidate processing outcome.").required(),
];

/// Processing of one extracted link set returned.
pub static LINK_SET_PROCESSED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.links.processed"),
    "Crawler processed an extracted link set",
    "Counts describe one page's candidates and queue calls, not persisted requests or crawl completion.",
    LINK_SUMMARY_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Contextual);

const DISPATCH_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::identifier("dispatch_id", "Generated identifier for one dispatch pass.")
        .required(),
    FieldDescriptor::count(
        "browser_count",
        "Configured browsers in this dispatch pass.",
    )
    .required(),
    FieldDescriptor::count("visited_count", "Browsers whose inspection began.").required(),
    FieldDescriptor::count("idle_count", "Browsers observed idle.").required(),
    FieldDescriptor::count("busy_count", "Browsers observed non-idle.").required(),
    FieldDescriptor::count("lock_timeout_count", "Browser inspection lock timeouts.").required(),
    FieldDescriptor::count("status_failed_count", "Browser status calls that failed.").required(),
    FieldDescriptor::count(
        "queue_decoded_count",
        "Queue requests decoded successfully.",
    )
    .required(),
    FieldDescriptor::count("queue_empty_count", "Queue removal calls reporting empty.").required(),
    FieldDescriptor::count(
        "queue_invalid_count",
        "Removed records that could not be decoded.",
    )
    .required(),
    FieldDescriptor::count(
        "queue_failed_count",
        "Queue removal calls failing for other reasons.",
    )
    .required(),
    FieldDescriptor::count(
        "state_failed_count",
        "Requests whose state could not be read or decoded.",
    )
    .required(),
    FieldDescriptor::count(
        "revisit_skipped_count",
        "Decoded requests rejected by the revisit check.",
    )
    .required(),
    FieldDescriptor::count(
        "requeue_returned_count",
        "Throttled request enqueue calls returning success.",
    )
    .required(),
    FieldDescriptor::count(
        "requeue_failed_count",
        "Throttled request enqueue calls returning failure.",
    )
    .required(),
    FieldDescriptor::count(
        "selected_count",
        "Requests returned to the browser dispatcher.",
    )
    .required(),
    FieldDescriptor::count(
        "submitted_count",
        "Download task spawn calls returning a handle.",
    )
    .required(),
    FieldDescriptor::count(
        "no_request_count",
        "Idle browsers for which no request was returned.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed dispatch pass time.").required(),
    FieldDescriptor::code("reason", "Observed dispatch result.").required(),
    FieldDescriptor::code("outcome", "Dispatch pass outcome.").required(),
    FieldDescriptor::explanation("explanation", "Meaning and limits of the dispatch counts.")
        .required(),
];

/// One browser dispatch pass returned, possibly after handling failures.
pub static DISPATCH_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.dispatch.returned"),
    "Crawler dispatch pass returned",
    "Counts describe one dispatch pass and task submissions, excluding download completion.",
    DISPATCH_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// One browser dispatch pass returned after handling failures.
pub static DISPATCH_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.dispatch.degraded"),
    "Crawler dispatch pass encountered failures",
    "Inspection or queue operations failed during this pass; prior effects may remain.",
    DISPATCH_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// A dispatch pass was dropped before its result was observed.
pub static DISPATCH_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.dispatch.interrupted"),
    "Crawler dispatch pass result unconfirmed",
    "Partial queue or browser effects may remain after interruption.",
    DISPATCH_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Crawler operation category.").required(),
    FieldDescriptor::code("stage", "Affected operation stage.").required(),
    FieldDescriptor::code("reason", "Reviewed reason category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed meaning and cause hints.").required(),
    FieldDescriptor::code(
        "outcome",
        "Observed outcome, not a whole-crawl completion claim.",
    )
    .required(),
    FieldDescriptor::count("link_count", "Candidate link count before filtering."),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed operation duration when measured."),
    FieldDescriptor::code_location(
        "cause_location",
        "Validated source location of a storage cause.",
    ),
];

/// Seed URL rejected.
pub static URL_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.url.rejected"),
    "Seed URL rejected",
    "Published without URLs, payloads, document content, or raw error strings.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// Crawler operation failed.
pub static OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.operation.failed"),
    "Crawler operation failed",
    "Published without URLs, payloads, document content, or raw error strings.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Crawler operation continued with degraded state.
pub static OPERATION_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.operation.degraded"),
    "Crawler operation continued with degraded state",
    "Published without URLs, payloads, document content, or raw error strings.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// Crawler actor setup completed.
pub static CRAWL_STARTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.started"),
    "Crawler actor setup completed",
    "Published without URLs, payloads, document content, or raw error strings.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Started);

/// Seed received for processing.
pub static SEED_RECEIVED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.seed.received"),
    "Seed received for processing",
    "Published without URLs, payloads, document content, or raw error strings.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);

/// The queue backend accepted the seed request call.
pub static SEED_ACCEPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.seed.accepted"),
    "Seed queue call accepted",
    "Published without URLs, payloads, document content, or raw error strings.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Succeeded);

/// Seed enqueue skipped by revisit policy.
pub static SEED_SKIPPED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.seed.skipped"),
    "Seed enqueue skipped by revisit policy",
    "Published without URLs, payloads, document content, or raw error strings.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// A seed was placed in the pending-domain state.
pub static SEED_DEFERRED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.seed.deferred"),
    "Crawler seed deferred",
    "The pending-domain state write returned success because the concurrency limit was reached.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Contextual);

/// A seed matched an already active or pending domain.
pub static SEED_DUPLICATE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.seed.duplicate"),
    "Crawler seed already active or pending",
    "This call did not submit another request for the domain.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Contextual);

/// A seed was ignored by the selected crawl method.
pub static SEED_IGNORED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.seed.ignored"),
    "Crawler seed ignored",
    "The selected crawl method does not schedule domain crawling.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// Candidate links extracted.
pub static LINK_SET_DISCOVERED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.links.discovered"),
    "Candidate links extracted",
    "Published without URLs, payloads, document content, or raw error strings.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);

/// Browser download operation completed.
pub static DOWNLOAD_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.download.completed"),
    "Browser download operation completed",
    "Published without URLs, payloads, document content, or raw error strings.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// Complete producer manifest.
pub static ALL: &[&EventDescriptor] = &[
    &DISPATCH_RETURNED,
    &DISPATCH_DEGRADED,
    &DISPATCH_INTERRUPTED,
    &STARTUP_PROGRESS,
    &STARTUP_RETURNED,
    &STARTUP_DEGRADED,
    &STARTUP_FAILED,
    &STARTUP_INTERRUPTED,
    &STARTUP_PANICKED,
    &TASK_SUBMITTED,
    &TASK_STARTED,
    &TASK_RETURNED,
    &TASK_INTERRUPTED,
    &TASK_PANICKED,
    &TASK_REJECTED,
    &ACTOR_STEP_RETURNED,
    &ACTOR_STEP_DEGRADED,
    &ACTOR_STEP_INTERRUPTED,
    &ACTOR_STEP_PANICKED,
    &STATE_RETURNED,
    &STATE_DEGRADED,
    &URL_REJECTED,
    &OPERATION_FAILED,
    &OPERATION_REJECTED,
    &OPERATION_DEGRADED,
    &CRAWL_STARTED,
    &SEED_RECEIVED,
    &SEED_ACCEPTED,
    &SEED_SKIPPED,
    &SEED_DEFERRED,
    &SEED_DUPLICATE,
    &SEED_IGNORED,
    &LINK_SET_DISCOVERED,
    &LINK_SET_PROCESSED,
    &DOWNLOAD_COMPLETED,
];

/// The lifecycle API is unsupported for this invocation.
pub static OPERATION_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.operation.rejected"),
    "Crawler operation rejected",
    "An unsupported lifecycle or immutable-service invocation was rejected.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);

const STATE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "State read or write.").required(),
    FieldDescriptor::code("stage", "Reviewed state category; never a key or domain.").required(),
    FieldDescriptor::code("reason", "Observed storage or decoding outcome.").required(),
    FieldDescriptor::explanation("explanation", "Meaning and limits of the observed result.")
        .required(),
    FieldDescriptor::code(
        "outcome",
        "Returned, absent, failed, skipped, or continued.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed synchronous store call.").required(),
    FieldDescriptor::code("cause_reason", "Typed storage failure category."),
    FieldDescriptor::explanation(
        "cause_explanation",
        "Reviewed storage investigation guidance.",
    ),
    FieldDescriptor::code_location(
        "cause_location",
        "Validated source location of the storage cause.",
    ),
];

/// A state call returned or reported expected absence; not a crawl completion.
pub static STATE_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.state.returned"),
    "Crawler state call returned",
    "Emitted at Debug for local state reads, store write acknowledgments and missing state.",
    STATE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// A state call or decoding operation failed.
pub static STATE_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.state.degraded"),
    "Crawler state unavailable or invalid",
    "A state call or decode failed. Caller fallback and multi-write partial effects remain possible.",
    STATE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);

const ACTOR_STEP_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Actor step operation.").required(),
    FieldDescriptor::code("stage", "Refresh, scroll, custom actor or click boundary.").required(),
    FieldDescriptor::code("reason", "Observed return or interruption category.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Meaning, consequence and limits of the observation.",
    )
    .required(),
    FieldDescriptor::code(
        "outcome",
        "Returned, continued after error, or unconfirmed.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Elapsed time since this step was first polled.",
    )
    .required(),
    FieldDescriptor::count(
        "actor_index",
        "Zero-based custom actor index; omitted for other stages.",
    ),
    FieldDescriptor::code("cause_reason", "Typed browser error category."),
    FieldDescriptor::explanation(
        "cause_explanation",
        "Reviewed cause hints, excluding payloads.",
    ),
];

/// One awaited actor step returned successfully.
pub static ACTOR_STEP_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.actor_step.returned"),
    "Crawler actor step returned",
    "A returned call or ignored returned action; not whole-page success.",
    ACTOR_STEP_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// A returned step error was ignored by the existing pipeline.
pub static ACTOR_STEP_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.actor_step.degraded"),
    "Crawler continues after actor error",
    "The existing pipeline continues after this awaited step fails.",
    ACTOR_STEP_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);
/// A polled step was dropped before its result was observed.
pub static ACTOR_STEP_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.actor_step.interrupted"),
    "Crawler actor result unconfirmed",
    "Cancellation does not imply that prior page or storage effects were undone.",
    ACTOR_STEP_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// An unwinding panic crossed an active actor step.
pub static ACTOR_STEP_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.actor_step.panicked"),
    "Crawler actor step unwound",
    "Visible only for unwinding panics; process aborts do not run Drop.",
    ACTOR_STEP_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

const TASK_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::identifier(
        "dispatch_id",
        "Dispatch pass that submitted this download task.",
    ),
    FieldDescriptor::identifier(
        "task_id",
        "Generated task identifier, unrelated to page or user data.",
    )
    .required(),
    FieldDescriptor::identifier(
        "parent_task_id",
        "Generated parent task identifier when spawned inside an observed task.",
    ),
    FieldDescriptor::code(
        "operation",
        "Scoring, following, link search, download or status task.",
    )
    .required(),
    FieldDescriptor::code("stage", "Scheduling, queued, running or returned.").required(),
    FieldDescriptor::code("reason", "Observed lifecycle reason.").required(),
    FieldDescriptor::explanation("explanation", "Meaning, limits and investigation hints.")
        .required(),
    FieldDescriptor::code(
        "outcome",
        "Submitted, started, returned, rejected or unconfirmed.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Elapsed time since the spawn attempt began, including queue wait.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "run_duration_ms",
        "Elapsed time since first poll; absent before first poll.",
    ),
];

/// Task handle returned; not whole-crawl completion.
pub static TASK_SUBMITTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.task.submitted"),
    "Task handle returned",
    "Lifecycle observation for existing detached work, excluding page, URL and panic payloads.",
    TASK_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Started);

/// Task first polled; not whole-crawl completion.
pub static TASK_STARTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.task.started"),
    "Task first polled",
    "Lifecycle observation for existing detached work, excluding page, URL and panic payloads.",
    TASK_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Started);

/// Task body returned; not whole-crawl completion.
pub static TASK_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.task.returned"),
    "Task body returned",
    "Lifecycle observation for existing detached work, excluding page, URL and panic payloads.",
    TASK_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// Task result unconfirmed; not whole-crawl completion.
pub static TASK_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.task.interrupted"),
    "Task result unconfirmed",
    "Lifecycle observation for existing detached work, excluding page, URL and panic payloads.",
    TASK_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

/// Task unwound; not whole-crawl completion.
pub static TASK_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.task.panicked"),
    "Task unwound",
    "Lifecycle observation for existing detached work, excluding page, URL and panic payloads.",
    TASK_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Task scheduling rejected; not whole-crawl completion.
pub static TASK_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.task.rejected"),
    "Task scheduling rejected",
    "Lifecycle observation for existing detached work, excluding page, URL and panic payloads.",
    TASK_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);

const STARTUP_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Crawler initialization.").required(),
    FieldDescriptor::code("stage", "Current initialization boundary.").required(),
    FieldDescriptor::code("reason", "Observed startup result or interruption.").required(),
    FieldDescriptor::code(
        "outcome",
        "Started, returned, continued, failed or unconfirmed.",
    )
    .required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed meaning, consequences and cause hints.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed initialization time.").required(),
    FieldDescriptor::boolean(
        "discovery_complete",
        "Whether the browser count was observed.",
    )
    .required(),
    FieldDescriptor::count(
        "browser_count",
        "Discovered browser instances, not ready sessions.",
    )
    .required(),
    FieldDescriptor::count("browser_attempted", "Initialization calls attempted.").required(),
    FieldDescriptor::count(
        "browser_returned",
        "Initialization calls returning Ok, including no-ops.",
    )
    .required(),
    FieldDescriptor::count("browser_failed", "Initialization calls returning errors.").required(),
    FieldDescriptor::count(
        "browser_lock_timeouts",
        "Browser locks whose acquisition timed out.",
    )
    .required(),
    FieldDescriptor::count(
        "browser_index",
        "Zero-based browser index within this initialization call.",
    ),
    FieldDescriptor::duration_ms(
        "timeout_ms",
        "Lock or shared proxy budget; not a browser initialization deadline.",
    ),
    FieldDescriptor::code("cause_reason", "Typed browser failure category."),
    FieldDescriptor::explanation(
        "cause_explanation",
        "Reviewed cause guidance excluding raw errors.",
    ),
];

/// Initialization progress; does not claim operational readiness.
pub static STARTUP_PROGRESS: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.startup.progress"), "Crawler initialization progress",
    "Reports observed initialization calls and partial state without configuration or payload values.", STARTUP_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Observed);

/// Initialization returned; does not claim operational readiness.
pub static STARTUP_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.startup.returned"), "Crawler initialization returned",
    "Reports observed initialization calls and partial state without configuration or payload values.", STARTUP_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// Initialization degraded; does not claim operational readiness.
pub static STARTUP_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.startup.degraded"), "Crawler initialization degraded",
    "Reports observed initialization calls and partial state without configuration or payload values.", STARTUP_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// Initialization failed; does not claim operational readiness.
pub static STARTUP_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.startup.failed"), "Crawler initialization failed",
    "Reports observed initialization calls and partial state without configuration or payload values.", STARTUP_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Initialization interrupted; does not claim operational readiness.
pub static STARTUP_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.startup.interrupted"), "Crawler initialization interrupted",
    "Reports observed initialization calls and partial state without configuration or payload values.", STARTUP_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

/// Initialization panicked; does not claim operational readiness.
pub static STARTUP_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.crawler.startup.panicked"), "Crawler initialization panicked",
    "Reports observed initialization calls and partial state without configuration or payload values.", STARTUP_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);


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
