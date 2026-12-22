//! Stable browser lifecycle and operation event descriptors.
//!
//! The browser crate publishes only event codes and constrained fields. The
//! consuming application supplies severity, message, filtering, and output.

use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};

const CREATED_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed lifecycle outcome.").required(),
    FieldDescriptor::explanation("explanation", "What this lifecycle observation confirms.")
        .required(),
    FieldDescriptor::code("browser_kind", "Allowlisted browser engine category."),
    FieldDescriptor::boolean(
        "headless",
        "Whether the browser runs without a visible window.",
    ),
];
/// Browser instance construction completed.
pub static BROWSER_CREATED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.created"),
    "Browser instance creation completed",
    "After browser configuration validation and runtime initialization succeed.",
    CREATED_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Succeeded);

const PROXY_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed lifecycle outcome.").required(),
    FieldDescriptor::explanation("explanation", "What this lifecycle observation confirms.")
        .required(),
    FieldDescriptor::count("port", "Resolved proxy listener port."),
    FieldDescriptor::count("insecure_port", "Resolved non-TLS proxy listener port."),
];
/// Embedded browser proxy startup completed.
pub static PROXY_STARTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.proxy.started"),
    "Embedded browser proxy started",
    "After the embedded proxy reports a started state.",
    PROXY_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);
const PROXY_FAILURE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed outcome limits and possible causes.",
    )
    .required(),
    FieldDescriptor::code("stage", "Allowlisted proxy startup stage."),
    FieldDescriptor::code("reason", "Static proxy failure category.").required(),
];
/// Embedded proxy startup or middleware setup failed.
pub static PROXY_START_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.proxy.start_failed"),
    "Embedded browser proxy setup failed",
    "When proxy startup or middleware restart fails; raw errors and addresses are excluded.",
    PROXY_FAILURE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
const PROXY_WAIT_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Deadline outcome.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed outcome limits and possible causes.",
    )
    .required(),
    FieldDescriptor::code("stage", "Allowlisted proxy lifecycle wait stage."),
    FieldDescriptor::duration_ms("timeout_ms", "Configured proxy lifecycle wait limit."),
];
/// Embedded proxy failed to reach the requested lifecycle state before a deadline.
pub static PROXY_WAIT_TIMEOUT: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.proxy.wait_timeout"),
    "Embedded browser proxy lifecycle wait timed out",
    "When a bounded wait for proxy startup or shutdown expires.",
    PROXY_WAIT_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::TimedOut);

const CLIENT_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed lifecycle outcome.").required(),
    FieldDescriptor::explanation("explanation", "What this lifecycle observation confirms.")
        .required(),
    FieldDescriptor::code("browser_kind", "Allowlisted browser engine category."),
    FieldDescriptor::boolean(
        "headless",
        "Whether the browser runs without a visible window.",
    ),
];
/// Browser automation client registration completed.
pub static CLIENT_REGISTERED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.client.registered"),
    "Browser automation client registered",
    "After an initialized browser client is added to the instance registry.",
    CLIENT_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Succeeded);

const INITIALIZATION_FAILURE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed outcome limits and possible causes.",
    )
    .required(),
    FieldDescriptor::code("component", "Allowlisted browser component category."),
    FieldDescriptor::code("stage", "Allowlisted initialization stage."),
    FieldDescriptor::code("reason", "Static initialization failure category.").required(),
];
/// Browser client or window initialization failed.
pub static INITIALIZATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.initialization.failed"),
    "Browser initialization failed",
    "When browser client, socket, or initial-window setup cannot complete; raw errors and identifiers are excluded.",
    INITIALIZATION_FAILURE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

const SOCKET_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed lifecycle outcome.").required(),
    FieldDescriptor::explanation("explanation", "What this lifecycle observation confirms.")
        .required(),
    FieldDescriptor::count("port", "Local automation WebSocket listener port."),
    FieldDescriptor::boolean("secure", "Whether the automation listener uses TLS."),
];
/// Per-client automation WebSocket listener started.
pub static SOCKET_STARTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.socket.started"),
    "Browser automation listener started",
    "After the per-client automation WebSocket listener begins accepting connections.",
    SOCKET_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);

/// A browser automation WebSocket connection closed.
pub static SOCKET_DISCONNECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.socket.disconnected"),
    "Browser automation connection closed",
    "After the connection ends; peer address and window identifiers are excluded.",
    &[
        FieldDescriptor::code("reason", "Observed lifecycle outcome.").required(),
        FieldDescriptor::explanation("explanation", "Lifecycle confirmation limits.").required(),
    ],
)
    .with_outcome(::product_os_log_trace::EventOutcome::Observed);

/// A browser window was registered with an automation socket.
pub static WINDOW_INITIALIZED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.window.initialized"),
    "Browser window initialized",
    "After a browser window is registered; the window identifier is excluded.",
    &[
        FieldDescriptor::code("reason", "Observed lifecycle outcome.").required(),
        FieldDescriptor::explanation("explanation", "Lifecycle confirmation limits.").required(),
    ],
)
    .with_outcome(::product_os_log_trace::EventOutcome::Succeeded);

const WINDOW_TRANSPORT_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed lifecycle outcome.").required(),
    FieldDescriptor::explanation("explanation", "What this lifecycle observation confirms.")
        .required(),
    FieldDescriptor::code("role", "Allowlisted window transport role."),
    FieldDescriptor::boolean(
        "transport_attached",
        "Whether a live socket transport was attached.",
    ),
    FieldDescriptor::boolean(
        "replaced_existing_transport",
        "Whether this registration replaced an existing transport.",
    ),
    FieldDescriptor::boolean(
        "session_recovery",
        "Whether this was a primary session recovery.",
    ),
    FieldDescriptor::count("session_generation", "Primary session generation number."),
];
/// A browser window automation transport was registered.
pub static WINDOW_TRANSPORT_REGISTERED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.window_transport.registered"),
    "Browser window automation transport registered",
    "After a window transport is installed; window and parent identifiers are excluded.",
    WINDOW_TRANSPORT_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Succeeded);

/// The automation transport reported a connection state.
const TRANSPORT_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed lifecycle outcome.").required(),
    FieldDescriptor::explanation("explanation", "What this lifecycle observation confirms.")
        .required(),
    FieldDescriptor::code(
        "transport",
        "Allowlisted page automation transport category.",
    ),
    FieldDescriptor::code("state", "Allowlisted automation transport state."),
];
/// Automation transport state changed.
pub static AUTOMATION_TRANSPORT: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.transport.state"),
    "Browser automation transport state changed",
    "When the page reports transport state; page URL and window identifier are excluded.",
    TRANSPORT_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Contextual);

const ENGINE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("browser_kind", "Allowlisted browser engine category."),
    FieldDescriptor::code("reason", "Observed startup outcome.").required(),
    FieldDescriptor::explanation("explanation", "Startup confirmation limits.").required(),
];
/// Browser engine started successfully.
pub static ENGINE_STARTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.engine.started"),
    "Browser engine started",
    "After the browser process is spawned; process identifiers and launch arguments are excluded.",
    ENGINE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);
/// Browser engine stopped successfully.
pub static ENGINE_STOPPED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.engine.stopped"),
    "Browser engine stop operation returned",
    "After the engine stop operation succeeds.",
    &[
        FieldDescriptor::code("browser_kind", "Engine category."),
        FieldDescriptor::code("reason", "Local stop return category.").required(),
        FieldDescriptor::explanation("explanation", "Limits of the adapter stop result.")
            .required(),
    ],
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

const ENGINE_FAILURE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed outcome limits and possible causes.",
    )
    .required(),
    FieldDescriptor::code("browser_kind", "Allowlisted browser engine category."),
    FieldDescriptor::code("reason", "Static engine startup failure category.").required(),
];
/// Browser engine startup failed.
pub static ENGINE_START_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.engine.start_failed"),
    "Browser engine startup failed",
    "When starting the engine returns an error; raw error text is excluded.",
    ENGINE_FAILURE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// Browser engine stop failed.
pub static ENGINE_STOP_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.engine.stop_failed"),
    "Browser engine stop failed",
    "When stopping the engine returns an error; raw error text is excluded.",
    ENGINE_FAILURE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

const OPERATION_RETRY_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed outcome limits and possible causes.",
    )
    .required(),
    FieldDescriptor::code("operation", "Allowlisted browser operation category."),
    FieldDescriptor::count("attempt", "Current retry attempt, starting at one."),
    FieldDescriptor::count("max_attempts", "Maximum configured retry count."),
    FieldDescriptor::code("reason", "Static retryable failure category.").required(),
];
/// A browser operation failed and will be retried.
pub static OPERATION_RETRY: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.operation.retrying"),
    "Browser operation entered recovery",
    "After a retryable failure and before waiting for readiness; a later attempt is not guaranteed.",
    OPERATION_RETRY_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Retrying);

const SESSION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed readiness outcome.").required(),
    FieldDescriptor::explanation("explanation", "Readiness observation and limits.").required(),
    FieldDescriptor::duration_ms(
        "wait_duration_ms",
        "Time spent waiting for an automation session.",
    )
    .required(),
];
/// Browser automation session became ready.
pub static SESSION_READY: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.session.ready"),
    "Browser automation session became ready",
    "After the page automation socket registers successfully.",
    SESSION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Succeeded);
/// Browser automation session did not become ready before its deadline.
pub static SESSION_TIMEOUT: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.session.timeout"),
    "Browser automation session readiness timed out",
    "After the bounded readiness wait expires.",
    SESSION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::TimedOut);

const NAVIGATION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed request/result category.").required(),
    FieldDescriptor::explanation("explanation", "What this observation confirms.").required(),
    FieldDescriptor::code("method", "Allowlisted HTTP method category.").required(),
];
/// Browser navigation began.
pub static NAVIGATION_STARTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.navigation.started"),
    "Browser navigation started",
    "Immediately before a navigation request is sent to the page automation socket.",
    NAVIGATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);
const NAVIGATION_COMPLETED_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed request/result category.").required(),
    FieldDescriptor::explanation("explanation", "What this observation confirms.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed navigation duration.").required(),
];
/// Browser navigation completed.
pub static NAVIGATION_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.navigation.completed"),
    "Browser navigation completed",
    "After navigation content is available; target URL is excluded.",
    NAVIGATION_COMPLETED_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

const ACTION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed request/result category.").required(),
    FieldDescriptor::explanation("explanation", "What this observation confirms.").required(),
    FieldDescriptor::code("action", "Allowlisted browser action category."),
    FieldDescriptor::count(
        "text_length",
        "Length of submitted text; text itself is excluded.",
    ),
];
/// Browser action was submitted.
pub static ACTION_SUBMITTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.action.submitted"),
    "Browser action submitted",
    "At entry to the instrumented action method, before waiting and dispatch.",
    ACTION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);

const SCREENSHOT_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed request/result category.").required(),
    FieldDescriptor::explanation("explanation", "What this observation confirms.").required(),
    FieldDescriptor::code("mode", "Allowlisted screenshot capture mode."),
    FieldDescriptor::count("bytes", "Captured screenshot size in bytes."),
];
/// Browser screenshot capture completed.
pub static SCREENSHOT_CAPTURED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.screenshot.captured"),
    "Browser screenshot captured",
    "After screenshot bytes have been collected.",
    SCREENSHOT_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Succeeded);

const SCRIPT_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed request/result category.").required(),
    FieldDescriptor::explanation("explanation", "What this observation confirms.").required(),
    FieldDescriptor::count(
        "script_length",
        "Requested script length in bytes; source excluded.",
    )
    .required(),
];
/// Script evaluation was submitted.
pub static SCRIPT_SUBMITTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.script.submitted"),
    "Browser script evaluation submitted",
    "At entry to script evaluation, before dispatch; script contents are excluded.",
    SCRIPT_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);

const ACTOR_SCRIPT_LOAD_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("stage", "Last local actor-script loading stage.").required(),
    FieldDescriptor::code("reason", "Classified loading outcome.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Observed effects and investigation guidance.",
    )
    .required(),
    FieldDescriptor::count(
        "actors_registered",
        "Actors registered before the load returned.",
    )
    .required(),
];

/// Actor script loading returned after local registration.
pub static ACTOR_SCRIPT_LOAD_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.actor_script.load_completed"),
    "Actor script loading completed",
    "After all script entries have returned from local actor registration.",
    ACTOR_SCRIPT_LOAD_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// Actor script loading failed after zero or more local registrations.
pub static ACTOR_SCRIPT_LOAD_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.actor_script.load_failed"),
    "Actor script loading failed",
    "When reading, parsing or registering an actor script fails.",
    ACTOR_SCRIPT_LOAD_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

pub(crate) fn actor_script_load(
    trace: &LogTrace,
    completed: bool,
    stage: &'static str,
    reason: &'static str,
    registered: u64,
) {
    let explanation = match reason {
        "file_missing" => "The actor script file was not found. Check the configured file and working directory. No entries were registered by this load.",
        "permission_denied" => "The actor script could not be read due to permissions. Check access to the configured file. No entries were registered by this load.",
        "read_failed" => "Reading the actor script failed. Check file availability and storage health. No entries were registered by this load.",
        "invalid_json" => "The actor script could not be decoded as the expected JSON structure. Check its syntax and entry schema. No entries were registered by this load.",
        "registration_failed" => "An actor registration returned an error. Earlier entries may already be registered; inspect the reported count before retrying. Remote synchronization is unconfirmed.",
        "load_returned" => "All entries returned from local actor registration. This does not confirm remote synchronization or that any actor has run.",
        _ => "Actor script loading returned without a confirmed result for this stage.",
    };
    let fields = [
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed actor script explanation"),
            ),
        ),
        EventField::new("actors_registered", FieldValue::Count(registered)),
    ];
    let descriptor = if completed {
        &ACTOR_SCRIPT_LOAD_COMPLETED
    } else {
        &ACTOR_SCRIPT_LOAD_FAILED
    };
    let _ = trace.emit(&Event::new(descriptor, &fields));
}

/// Normalizes externally configurable browser-kind values to safe categories.
pub(crate) fn browser_kind(value: &str) -> &'static str {
    if value.eq_ignore_ascii_case("chromium") || value.eq_ignore_ascii_case("chrome") {
        "chromium"
    } else if value.eq_ignore_ascii_case("firefox") || value.eq_ignore_ascii_case("gecko") {
        "firefox"
    } else {
        "other"
    }
}

/// Dispatches one browser-created event.
pub(crate) fn browser_created(log_trace: &LogTrace, kind: &str, headless: bool) {
    let fields = [
        EventField::new("reason", FieldValue::Code("instance_created")),
        detail("instance_created"),
        EventField::new("browser_kind", FieldValue::Code(browser_kind(kind))),
        EventField::new("headless", FieldValue::Bool(headless)),
    ];
    let _ = log_trace.emit(&Event::new(&BROWSER_CREATED, &fields));
}

/// Dispatches a proxy-started event.
pub(crate) fn proxy_started(log_trace: &LogTrace, port: u16, insecure_port: u16) {
    let fields = [
        EventField::new("reason", FieldValue::Code("proxy_started")),
        detail("proxy_started"),
        EventField::new("port", FieldValue::Count(port.into())),
        EventField::new("insecure_port", FieldValue::Count(insecure_port.into())),
    ];
    let _ = log_trace.emit(&Event::new(&PROXY_STARTED, &fields));
}

/// Dispatches a categorized proxy setup failure.
pub(crate) fn proxy_start_failed(log_trace: &LogTrace, stage: &'static str) {
    let fields = [
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("reason", FieldValue::Code("startup_failed")),
        detail("startup_failed"),
    ];
    let _ = log_trace.emit(&Event::new(&PROXY_START_FAILED, &fields));
}

/// Dispatches a proxy lifecycle wait timeout.
pub(crate) fn proxy_wait_timeout(log_trace: &LogTrace, stage: &'static str, timeout_ms: u64) {
    let fields = [
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("timeout_ms", FieldValue::DurationMs(timeout_ms)),
        EventField::new("reason", FieldValue::Code("deadline_elapsed")),
        detail("proxy_deadline_elapsed"),
    ];
    let _ = log_trace.emit(&Event::new(&PROXY_WAIT_TIMEOUT, &fields));
}

/// Dispatches a client-registration event.
pub(crate) fn client_registered(log_trace: &LogTrace, kind: &str, headless: bool) {
    let fields = [
        EventField::new("reason", FieldValue::Code("client_registered")),
        detail("client_registered"),
        EventField::new("browser_kind", FieldValue::Code(browser_kind(kind))),
        EventField::new("headless", FieldValue::Bool(headless)),
    ];
    let _ = log_trace.emit(&Event::new(&CLIENT_REGISTERED, &fields));
}

/// Dispatches a categorized browser initialization failure.
pub(crate) fn initialization_failed(
    log_trace: &LogTrace,
    component: &'static str,
    stage: &'static str,
    reason: &'static str,
) {
    let component = match component {
        "client" | "socket" | "window" => component,
        _ => "other",
    };
    let stage = match stage {
        "engine_setup"
        | "helper_registration"
        | "listener_start"
        | "status_update"
        | "window_registry"
        | "active_window"
        | "window_socket"
        | "visible_window" => stage,
        _ => "other",
    };
    let reason = match reason {
        "lock_timeout" | "operation_failed" | "missing_server" | "retry_exhausted"
        | "window_lookup_failed" => reason,
        _ => "other",
    };
    let fields = [
        EventField::new("component", FieldValue::Code(component)),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("reason", FieldValue::Code(reason)),
        detail(reason),
    ];
    let _ = log_trace.emit(&Event::new(&INITIALIZATION_FAILED, &fields));
}

/// Dispatches a WebSocket-listener-started event.
pub(crate) fn socket_started(log_trace: &LogTrace, port: u16, secure: bool) {
    let fields = [
        EventField::new("reason", FieldValue::Code("listener_started")),
        detail("listener_started"),
        EventField::new("port", FieldValue::Count(port.into())),
        EventField::new("secure", FieldValue::Bool(secure)),
    ];
    let _ = log_trace.emit(&Event::new(&SOCKET_STARTED, &fields));
}

/// Dispatches a socket-disconnected event.
pub(crate) fn socket_disconnected(log_trace: &LogTrace) {
    let fields = [
        EventField::new("reason", FieldValue::Code("connection_ended")),
        detail("connection_ended"),
    ];
    let _ = log_trace.emit(&Event::new(&SOCKET_DISCONNECTED, &fields));
}

/// Dispatches a window-initialized event.
pub(crate) fn window_initialized(log_trace: &LogTrace) {
    let fields = [
        EventField::new("reason", FieldValue::Code("window_registered")),
        detail("window_registered"),
    ];
    let _ = log_trace.emit(&Event::new(&WINDOW_INITIALIZED, &fields));
}

/// Dispatches a window transport registration event without identifiers.
pub(crate) fn window_transport_registered(
    log_trace: &LogTrace,
    role: &str,
    transport_attached: bool,
    replaced_existing_transport: bool,
    session_recovery: bool,
    session_generation: u64,
) {
    let role = match role {
        "primary" => "primary",
        "iframe_document" => "iframe_document",
        _ => "other",
    };
    let fields = [
        EventField::new("reason", FieldValue::Code("transport_registered")),
        detail("transport_registered"),
        EventField::new("role", FieldValue::Code(role)),
        EventField::new("transport_attached", FieldValue::Bool(transport_attached)),
        EventField::new(
            "replaced_existing_transport",
            FieldValue::Bool(replaced_existing_transport),
        ),
        EventField::new("session_recovery", FieldValue::Bool(session_recovery)),
        EventField::new("session_generation", FieldValue::Count(session_generation)),
    ];
    let _ = log_trace.emit(&Event::new(&WINDOW_TRANSPORT_REGISTERED, &fields));
}

/// Dispatches an allowlisted automation transport state event.
pub(crate) fn automation_transport(log_trace: &LogTrace, transport: &str, state: &str) {
    let transport = match transport {
        "websocket" | "document_websocket" => "websocket",
        "shared_worker" => "shared_worker",
        _ => "other",
    };
    let state = match state {
        "connected" | "ready" => "connected",
        "disconnected" | "closed" => "disconnected",
        "connecting" => "connecting",
        _ => "other",
    };
    let reason = match state {
        "connected" => "transport_connected_reported",
        "disconnected" => "transport_disconnected_reported",
        "connecting" => "transport_connecting_reported",
        _ => "transport_state_unknown",
    };
    let fields = [
        EventField::new("reason", FieldValue::Code(reason)),
        detail(reason),
        EventField::new("transport", FieldValue::Code(transport)),
        EventField::new("state", FieldValue::Code(state)),
    ];
    let _ = log_trace.emit(&Event::new(&AUTOMATION_TRANSPORT, &fields));
}

/// Dispatches a browser-engine-stopped event.
pub(crate) fn engine_stopped(log_trace: &LogTrace, kind: &str) {
    let fields = [EventField::new("reason", FieldValue::Code("stop_returned")),
        EventField::new("explanation", FieldValue::Explanation(Explanation::from_reviewed("The engine adapter stop operation returned successfully. Inspect child termination events to distinguish an observed exit from no owned child; detached descendants and native webview shutdown are not confirmed.").expect("reviewed stop explanation"))), EventField::new(
        "browser_kind",
        FieldValue::Code(browser_kind(kind)),
    )];
    let _ = log_trace.emit(&Event::new(&ENGINE_STOPPED, &fields));
}

/// Dispatches a browser-engine-started event.
pub(crate) fn engine_started(log_trace: &LogTrace, kind: &str) {
    let fields = [
        EventField::new("reason", FieldValue::Code("engine_start_returned")),
        detail("engine_start_returned"),
        EventField::new("browser_kind", FieldValue::Code(browser_kind(kind))),
    ];
    let _ = log_trace.emit(&Event::new(&ENGINE_STARTED, &fields));
}

/// Dispatches a sanitized browser-engine startup failure event.
pub(crate) fn engine_start_failed(log_trace: &LogTrace, kind: &str) {
    let fields = [
        EventField::new("browser_kind", FieldValue::Code(browser_kind(kind))),
        EventField::new("reason", FieldValue::Code("startup_failed")),
        detail("startup_failed"),
    ];
    let _ = log_trace.emit(&Event::new(&ENGINE_START_FAILED, &fields));
}

/// Dispatches a sanitized browser-engine stop failure event.
pub(crate) fn engine_stop_failed(log_trace: &LogTrace, kind: &str) {
    let fields = [
        EventField::new("browser_kind", FieldValue::Code(browser_kind(kind))),
        EventField::new("reason", FieldValue::Code("stop_failed")),
        detail("stop_failed"),
    ];
    let _ = log_trace.emit(&Event::new(&ENGINE_STOP_FAILED, &fields));
}

/// Dispatches a retry event using a bounded operation category.
pub(crate) fn operation_retry(
    log_trace: &LogTrace,
    operation: &'static str,
    attempt: u32,
    max_attempts: u32,
    reason: &'static str,
) {
    let fields = [
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("attempt", FieldValue::Count(attempt.into())),
        EventField::new("max_attempts", FieldValue::Count(max_attempts.into())),
        EventField::new("reason", FieldValue::Code(reason)),
        detail("retry_pending"),
    ];
    let _ = log_trace.emit(&Event::new(&OPERATION_RETRY, &fields));
}

/// Dispatches a session-ready event with elapsed wait time.
pub(crate) fn session_ready(log_trace: &LogTrace, duration_ms: u64) {
    let fields = [
        EventField::new("reason", FieldValue::Code("session_registered")),
        detail("session_registered"),
        EventField::new("wait_duration_ms", FieldValue::DurationMs(duration_ms)),
    ];
    let _ = log_trace.emit(&Event::new(&SESSION_READY, &fields));
}

/// Dispatches a session-timeout event with elapsed wait time.
pub(crate) fn session_timeout(log_trace: &LogTrace, duration_ms: u64) {
    let fields = [
        EventField::new("reason", FieldValue::Code("session_deadline_elapsed")),
        detail("session_deadline_elapsed"),
        EventField::new("wait_duration_ms", FieldValue::DurationMs(duration_ms)),
    ];
    let _ = log_trace.emit(&Event::new(&SESSION_TIMEOUT, &fields));
}

/// Dispatches a navigation-started event with an allowlisted method category.
pub(crate) fn navigation_started(log_trace: &LogTrace, method: &'static str) {
    let fields = [
        EventField::new("reason", FieldValue::Code("navigation_requested")),
        detail("navigation_requested"),
        EventField::new("method", FieldValue::Code(method)),
    ];
    let _ = log_trace.emit(&Event::new(&NAVIGATION_STARTED, &fields));
}

/// Dispatches a navigation-completed event with elapsed time.
pub(crate) fn navigation_completed(log_trace: &LogTrace, duration_ms: u64) {
    let fields = [
        EventField::new("reason", FieldValue::Code("navigation_content_available")),
        detail("navigation_content_available"),
        EventField::new("duration_ms", FieldValue::DurationMs(duration_ms)),
    ];
    let _ = log_trace.emit(&Event::new(&NAVIGATION_COMPLETED, &fields));
}

/// Dispatches an action event with a safe action category.
pub(crate) fn action_submitted(log_trace: &LogTrace, action: &'static str, text_length: u64) {
    let fields = [
        EventField::new("reason", FieldValue::Code("action_requested")),
        detail("action_requested"),
        EventField::new("action", FieldValue::Code(action)),
        EventField::new("text_length", FieldValue::Count(text_length)),
    ];
    let _ = log_trace.emit(&Event::new(&ACTION_SUBMITTED, &fields));
}

/// Dispatches a screenshot event with a safe capture mode.
pub(crate) fn screenshot_captured(log_trace: &LogTrace, mode: &'static str, bytes: u64) {
    let fields = [
        EventField::new("reason", FieldValue::Code("capture_bytes_collected")),
        detail("capture_bytes_collected"),
        EventField::new("mode", FieldValue::Code(mode)),
        EventField::new("bytes", FieldValue::Count(bytes)),
    ];
    let _ = log_trace.emit(&Event::new(&SCREENSHOT_CAPTURED, &fields));
}

/// Dispatches a script-submitted event without including its source text.
pub(crate) fn script_submitted(log_trace: &LogTrace, script_length: u64) {
    let fields = [
        EventField::new("reason", FieldValue::Code("script_requested")),
        detail("script_requested"),
        EventField::new("script_length", FieldValue::Count(script_length)),
    ];
    let _ = log_trace.emit(&Event::new(&SCRIPT_SUBMITTED, &fields));
}

/// A process spawn failed while the operating-system error was still typed.
pub static ENGINE_SPAWN_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.engine.spawn_failed"),
    "Browser process spawn failed",
    "Immediate spawn failure; executable paths, arguments and raw OS errors are excluded.",
    &[
        FieldDescriptor::code("browser_kind", "Engine category.").required(),
        FieldDescriptor::code("reason", "Operating-system error kind.").required(),
        FieldDescriptor::explanation("explanation", "Reviewed cause category and checks.")
            .required(),
    ],
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

pub(crate) fn engine_spawn_failed(trace: &LogTrace, kind: &str, error: &std::io::Error) {
    use std::io::ErrorKind;
    let (reason, explanation) = match error.kind() {
        ErrorKind::NotFound => ("executable_not_found", "Process spawn reported a missing resource. Check the configured executable and its interpreter/loader; this does not prove which resource was absent."),
        ErrorKind::PermissionDenied => ("spawn_permission_denied", "The operating system denied process spawn. Check executable and directory permissions and the runtime sandbox policy."),
        ErrorKind::InvalidInput => ("spawn_invalid_input", "The operating system rejected process spawn input. Check executable configuration and launch arguments; their values are omitted."),
        ErrorKind::WouldBlock => ("spawn_resource_unavailable", "Process spawn could not acquire an operating-system resource immediately. Check process/resource limits; a retry is not guaranteed to succeed."),
        ErrorKind::Interrupted => ("spawn_interrupted", "The operating system interrupted process spawn. No child handle was returned to this operation; inspect runtime state before retrying."),
        ErrorKind::OutOfMemory => ("spawn_out_of_memory", "The operating system reported insufficient memory during process spawn. Check memory pressure and runtime limits."),
        _ => ("spawn_io_error", "Process spawn returned another operating-system error. No child handle was returned; more specific raw diagnostics require an approved diagnostic path."),
    };
    let fields = [
        EventField::new("browser_kind", FieldValue::Code(browser_kind(kind))),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed spawn explanation"),
            ),
        ),
    ];
    let _ = trace.emit(&Event::new(&ENGINE_SPAWN_FAILED, &fields));
}

const PROFILE_CLEANUP_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("stage", "Profile cleanup boundary.").required(),
    FieldDescriptor::code("reason", "First observed failure or returned status.").required(),
    FieldDescriptor::explanation("explanation", "Limits of best-effort cleanup.").required(),
    FieldDescriptor::code("directory_status", "Profile directory preparation result.").required(),
    FieldDescriptor::code("lock_status", "Profile lock removal result.").required(),
    FieldDescriptor::code("discovery_status", "Process discovery result.").required(),
    FieldDescriptor::count("signal_count", "Processes submitted for signaling.").required(),
    FieldDescriptor::count("signal_failure_count", "Signal attempts that did not return success.").required(),
    FieldDescriptor::count("files_written_count", "Profile state files written.").required(),
    FieldDescriptor::count("files_skipped_count", "Missing or empty profile state files.").required(),
    FieldDescriptor::count("files_failed_count", "Profile state files that could not be updated.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed profile cleanup time.").required(),
    FieldDescriptor::code("cause_reason", "Typed OS error for the first failure, when known."),
];

pub static ENGINE_PROFILE_CLEANUP_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.engine.profile_cleanup_returned"),
    "Browser profile cleanup returned",
    "Best-effort profile cleanup returned without an observed failure. Process exit is unconfirmed.",
    PROFILE_CLEANUP_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

pub static ENGINE_PROFILE_CLEANUP_INCOMPLETE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.engine.profile_cleanup_incomplete"),
    "Browser profile cleanup incomplete",
    "Best-effort profile cleanup encountered a discovery, signal or filesystem failure.",
    PROFILE_CLEANUP_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);

const TERMINATION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("browser_kind", "Engine category.").required(),
    FieldDescriptor::code("reason", "Observed local child termination result.").required(),
    FieldDescriptor::explanation("explanation", "Limits of termination confirmation.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed child termination wait.").required(),
    FieldDescriptor::code("stage", "Last owned-child termination stage entered.").required(),
    FieldDescriptor::code(
        "cause_reason",
        "Typed operating-system failure category when present.",
    ),
];
pub static ENGINE_TERMINATION_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.engine.termination_returned"),
    "Browser termination returned",
    "Reports observed child exit or absence of an owned child, not all descendant processes.",
    TERMINATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);
pub static ENGINE_TERMINATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.engine.termination_failed"),
    "Browser termination failed",
    "A kill/wait operation returned an OS error; exit remains unconfirmed.",
    TERMINATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static ENGINE_TERMINATION_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.engine.termination_interrupted"),
    "Browser child termination interrupted",
    "The polled termination future was dropped before owned child exit was confirmed.",
    TERMINATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

pub(crate) fn engine_termination(
    trace: &LogTrace,
    kind: &str,
    reason: &'static str,
    error: Option<std::io::ErrorKind>,
    started: std::time::Instant,
) {
    let stage = match reason {
        "kill_failed" => "kill",
        "wait_failed" | "child_exit_observed" => "wait",
        "no_owned_child" => "ownership",
        _ => "kill_or_wait",
    };
    engine_termination_at(trace, kind, reason, stage, error, started);
}

pub(crate) fn engine_termination_at(
    trace: &LogTrace,
    kind: &str,
    reason: &'static str,
    stage: &'static str,
    error: Option<std::io::ErrorKind>,
    started: std::time::Instant,
) {
    let explanation = match reason {
        "termination_interrupted" => "The polled termination operation ended before the owned child exit was confirmed. A kill signal may have been sent. Inspect process state before starting a replacement; detached descendants are unobserved.",
        "kill_failed" => "The operating system rejected the owned child kill request. Exit remains unconfirmed; inspect the typed cause and process state before starting a replacement.",
        "wait_failed" => "The kill request returned successfully but waiting for the owned child failed. Exit remains unconfirmed; inspect the typed cause and process state.",
        "child_exit_observed" => "The owned child exit was observed during the termination check or wait. This does not confirm that detached descendants or other processes using the profile have exited.",
        "no_owned_child" => "No owned child process was available to terminate. No OS process exit or native webview shutdown is confirmed by this operation.",
        _ => "The owned child kill/wait operation failed. Process exit is unconfirmed; inspect the typed cause and process state before starting a replacement. No cleanup rollback is confirmed.",
    };
    let mut fields = vec![
        EventField::new("browser_kind", FieldValue::Code(browser_kind(kind))),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed termination explanation"),
            ),
        ),
        EventField::new(
            "duration_ms",
            FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
        ),
    ];
    if let Some(kind) = error {
        let cause = match kind {
            std::io::ErrorKind::PermissionDenied => "permission_denied",
            std::io::ErrorKind::NotFound => "not_found",
            std::io::ErrorKind::InvalidInput => "invalid_input",
            std::io::ErrorKind::Interrupted => "interrupted",
            std::io::ErrorKind::TimedOut => "timed_out",
            _ => "io_error",
        };
        fields.push(EventField::new("cause_reason", FieldValue::Code(cause)));
    }
    let descriptor = if reason == "termination_interrupted" {
        &ENGINE_TERMINATION_INTERRUPTED
    } else if error.is_some() {
        &ENGINE_TERMINATION_FAILED
    } else {
        &ENGINE_TERMINATION_RETURNED
    };
    let _ = trace.emit(&Event::new(descriptor, &fields));
}

const SOCKET_OPERATION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Allowlisted request category.").required(),
    FieldDescriptor::code("stage", "Last local stage entered.").required(),
    FieldDescriptor::code("reason", "Observed terminal outcome.").required(),
    FieldDescriptor::explanation("explanation", "Outcome limits and next checks.").required(),
    FieldDescriptor::count(
        "attempts_started",
        "Attempts entered, not successful sends.",
    )
    .required(),
    FieldDescriptor::count("max_attempts", "Configured attempt limit.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed local operation time.").required(),
    FieldDescriptor::duration_ms("recovery_wait_ms", "Observed time spent waiting for socket readiness.").required(),
    FieldDescriptor::duration_ms("backoff_ms", "Observed time spent in retry backoff.").required(),
];
pub static SOCKET_OPERATION_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.socket.operation_returned"),
    "Browser socket response returned",
    "The request loop returned a socket payload; application effects remain separate.",
    SOCKET_OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);
pub static SOCKET_OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.socket.operation_failed"),
    "Browser socket operation failed",
    "Retry loop stopped without a successful response.",
    SOCKET_OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static SOCKET_OPERATION_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.browser.socket.operation_interrupted"),
    "Browser socket operation interrupted",
    "The local future was dropped without a terminal return being recorded.",
    SOCKET_OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

pub(crate) struct SocketOperation<'a> {
    trace: &'a LogTrace,
    operation: &'static str,
    stage: &'static str,
    attempts: u64,
    max_attempts: u64,
    started: std::time::Instant,
    stage_started: std::time::Instant,
    recovery_wait_ms: u64,
    backoff_ms: u64,
    finished: bool,
}
impl<'a> SocketOperation<'a> {
    pub(crate) fn new(trace: &'a LogTrace, instruction: &str, max_attempts: u64) -> Self {
        let operation = match instruction {
            "goto" | "navigate" => "navigate",
            "action" | "click" | "type" => "action",
            "page_snapshot" | "get_content" => "content",
            _ => "other",
        };
        Self {
            trace,
            operation,
            stage: "preparation",
            attempts: 0,
            max_attempts,
            started: std::time::Instant::now(),
            stage_started: std::time::Instant::now(),
            recovery_wait_ms: 0,
            backoff_ms: 0,
            finished: false,
        }
    }
    pub(crate) fn attempt(&mut self) {
        self.attempts = self.attempts.saturating_add(1);
        self.stage("awaiting_response");
    }
    pub(crate) fn stage(&mut self, stage: &'static str) {
        self.close_stage();
        self.stage = stage;
    }
    fn close_stage(&mut self) {
        let elapsed = self.stage_started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        match self.stage {
            "recovery_wait" => self.recovery_wait_ms = self.recovery_wait_ms.saturating_add(elapsed),
            "backoff" => self.backoff_ms = self.backoff_ms.saturating_add(elapsed),
            _ => {}
        }
        self.stage_started = std::time::Instant::now();
    }
    pub(crate) fn finish(&mut self, reason: &'static str) {
        self.close_stage();
        self.finished = true;
        self.emit(
            if reason == "response_received" {
                &SOCKET_OPERATION_RETURNED
            } else {
                &SOCKET_OPERATION_FAILED
            },
            reason,
        );
    }
    fn emit(&self, descriptor: &'static EventDescriptor, reason: &'static str) {
        let explanation = match reason {
            "response_received" => "The socket request loop returned a payload after the reported attempts. Response decoding and application effects are not confirmed; attempts count entered calls, not successful transmissions.",
            "recovery_wait_expired" => "The recovery readiness wait ended without a ready socket, so the retry loop stopped. Check session/transport recovery; prior request effects may be unknown and no further retry is confirmed.",
            "attempts_exhausted" => "The retry loop reached its attempt limit with a recoverable-classified error. Inspect transport/session health; classification uses typed transport errors and is not proof of a precise underlying cause.",
            "non_retryable_error" => "The socket call returned an error outside the current retry classification. The loop stopped; this includes uncertain-outcome errors that should not be blindly replayed. Inspect current page state before retrying an action.",
            _ => "The local operation was dropped during the reported stage before a terminal return was recorded. Pending remote actions may still execute; no rollback, remote cancellation or safe replay is confirmed.",
        };
        let fields = [
            EventField::new("operation", FieldValue::Code(self.operation)),
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed socket outcome"),
                ),
            ),
            EventField::new("attempts_started", FieldValue::Count(self.attempts)),
            EventField::new("max_attempts", FieldValue::Count(self.max_attempts)),
            EventField::new("recovery_wait_ms", FieldValue::DurationMs(self.recovery_wait_ms)),
            EventField::new("backoff_ms", FieldValue::DurationMs(self.backoff_ms)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}
impl Drop for SocketOperation<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.close_stage();
            self.emit(&SOCKET_OPERATION_INTERRUPTED, "operation_unconfirmed");
        }
    }
}

/// All event descriptors published by this crate.
pub const ALL: &[&EventDescriptor] = &[
    &ACTOR_SCRIPT_LOAD_COMPLETED,
    &ACTOR_SCRIPT_LOAD_FAILED,
    &SOCKET_OPERATION_RETURNED,
    &SOCKET_OPERATION_FAILED,
    &SOCKET_OPERATION_INTERRUPTED,
    &ENGINE_PROFILE_CLEANUP_RETURNED,
    &ENGINE_PROFILE_CLEANUP_INCOMPLETE,
    &ENGINE_TERMINATION_RETURNED,
    &ENGINE_TERMINATION_FAILED,
    &ENGINE_TERMINATION_INTERRUPTED,
    &ENGINE_SPAWN_FAILED,
    &BROWSER_CREATED,
    &PROXY_STARTED,
    &PROXY_START_FAILED,
    &PROXY_WAIT_TIMEOUT,
    &CLIENT_REGISTERED,
    &INITIALIZATION_FAILED,
    &SOCKET_STARTED,
    &SOCKET_DISCONNECTED,
    &WINDOW_INITIALIZED,
    &WINDOW_TRANSPORT_REGISTERED,
    &AUTOMATION_TRANSPORT,
    &ENGINE_STARTED,
    &ENGINE_STOPPED,
    &ENGINE_START_FAILED,
    &ENGINE_STOP_FAILED,
    &OPERATION_RETRY,
    &SESSION_READY,
    &SESSION_TIMEOUT,
    &NAVIGATION_STARTED,
    &NAVIGATION_COMPLETED,
    &ACTION_SUBMITTED,
    &SCREENSHOT_CAPTURED,
    &SCRIPT_SUBMITTED,
];

fn detail(reason: &str) -> EventField<'static> {
    let text = match reason {
        "instance_created" => "Browser instance construction returned successfully with the reported engine and headless configuration. This does not confirm a running engine, ready automation session or loaded page.",
        "proxy_started" => "The embedded proxy reported started on the configured listener ports. End-to-end routing, upstream connectivity and certificate acceptance are not confirmed.",
        "client_registered" => "The initialized client was added to the local registry. Registration alone does not establish a ready page or successful browser action.",
        "listener_started" => "The automation listener startup returned with the reported port and TLS setting. Client handshake, window registration and session readiness remain separate observations.",
        "connection_ended" => "The automation connection ended. The close cause is not retained by this event; pending actions may have uncertain outcomes, so inspect session recovery before retrying them.",
        "window_registered" => "The window registration step returned. This does not establish page load completion or that subsequent automation requests will succeed.",
        "transport_registered" => "The transport registration step returned with the reported attachment, replacement and recovery state. Inspect those fields and the session generation; registration does not confirm completion of any in-flight action.",
        "engine_start_returned" => "The engine start operation returned a process or engine handle. This does not confirm ongoing process health, automation readiness or navigation completion.",
        "transport_connected_reported" => "Page automation reported connected or ready transport state. This is a page report, not independent confirmation that a particular request completed.",
        "transport_disconnected_reported" => "Page automation reported a closed or disconnected transport. Pending request outcomes may be unknown; inspect recovery before replaying actions.",
        "transport_connecting_reported" => "Page automation reported a connection attempt. No usable session or completed handshake is confirmed yet.",
        "transport_state_unknown" => "Page automation reported an unrecognized transport state. Its raw value is omitted and readiness remains unconfirmed.",
        "navigation_requested" => "The navigation path accepted a request and is entering dispatch. No target response, page content or completed navigation is confirmed yet.",
        "navigation_content_available" => "The navigation path returned available content after this elapsed time. This does not establish HTTP success, completed background loading or application-level success; target URL and page contents are omitted.",
        "action_requested" => "The instrumented action method was entered before its waiting and dispatch steps. The action is not yet confirmed sent, acknowledged or applied. Text length is a byte count where supplied, not a count of successfully typed characters.",
        "capture_bytes_collected" => "The capture path returned screenshot bytes. The count is the single image length or sum of chunk image lengths; it does not establish visual correctness or delivery to the caller.",
        "script_requested" => "Script evaluation was requested before dispatch. Evaluation, result decoding and page effects are unconfirmed; script length is a byte count and its source is omitted.",
        "startup_failed" => "The component startup operation returned an error. Check engine installation, launch permissions or proxy listener configuration as applicable; this category does not identify the underlying cause or confirm cleanup of partially started work.",
        "stop_failed" => "The engine stop operation failed. The process or transport may still be active; inspect engine state before restarting to avoid overlapping instances.",
        "proxy_deadline_elapsed" => "The proxy did not reach the requested lifecycle state within the configured wait. Check the reported stage, listener availability and shutdown activity; a timeout does not confirm the underlying operation stopped.",
        "lock_timeout" => "The initialization step could not acquire its shared-state lock within the configured wait. Check contention or a stalled holder; no deadlock or recovery is proven by this event.",
        "missing_server" => "Initialization required a server that was not available. Check listener construction and registration ordering; the dependent initialization step did not complete.",
        "window_lookup_failed" => "The selected window could not be resolved before the session readiness wait. Check the window registry and lock availability. No readiness deadline was observed.",
        "retry_exhausted" => "The initialization step exhausted its attempts. Inspect earlier retry events and engine/transport readiness; earlier partial work may remain.",
        "operation_failed" => "The reported initialization stage returned an error. Check the component and stage; this category does not preserve the underlying cause and does not establish whether partial setup remains.",
        "retry_pending" => "The operation failed at the reported attempt and entered its retry path. Retry progress is not recovery; inspect the configured attempt limit and subsequent terminal outcome.",
        "session_registered" => "The automation session readiness check succeeded after this wait. This does not confirm completion of page loading, navigation or a requested browser action.",
        "session_deadline_elapsed" => "The automation session did not become ready during this wait. Check engine startup, page automation injection and socket registration; the browser may still be running.",
        _ => "Initialization failed with an unrecognized category. Inspect the component and stage; the underlying cause and recovery are unconfirmed.",
    };
    EventField::new(
        "explanation",
        FieldValue::Explanation(
            Explanation::from_reviewed(text).expect("reviewed browser explanation"),
        ),
    )
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use std::sync::Mutex;
    #[derive(Default)]
    struct Capture(Mutex<usize>);
    impl product_os_log_trace::EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
            event.validate().unwrap();
            for key in ["reason", "explanation"] {
                let fields: Vec<_> = event
                    .fields
                    .iter()
                    .filter(|field| field.key != key)
                    .copied()
                    .collect();
                assert!(
                    Event::new(event.descriptor, &fields).validate().is_err(),
                    "required {key}"
                );
            }
            for field in event.fields {
                if let FieldValue::Explanation(value) = field.value {
                    assert!(!value.as_str().is_empty());
                    assert!(!value.as_str().contains("PRIVATE_"));
                }
                if let FieldValue::Code(value) = field.value {
                    assert!(!value.contains("PRIVATE_"));
                }
            }
            *self.0.lock().unwrap() += 1;
            Ok(())
        }
    }
    #[test]
    fn diagnostic_browser_socket_operation_terminal_and_drop_records() {
        use std::sync::Arc;
        #[derive(Default)]
        struct Records(Mutex<Vec<(String, Vec<(String, String)>)>>);
        impl product_os_log_trace::EventHook for Records {
            fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
                event.validate().unwrap();
                for field in event.fields {
                    let remaining: Vec<_> = event
                        .fields
                        .iter()
                        .filter(|f| f.key != field.key)
                        .copied()
                        .collect();
                    assert!(Event::new(event.descriptor, &remaining).validate().is_err());
                }
                self.0.lock().unwrap().push((
                    event.descriptor.code.as_str().into(),
                    event
                        .fields
                        .iter()
                        .map(|field| {
                            let value = match field.value {
                                FieldValue::Code(v) => v.to_string(),
                                FieldValue::Explanation(v) => v.as_str().to_string(),
                                FieldValue::Count(v) | FieldValue::DurationMs(v) => v.to_string(),
                                _ => panic!("unexpected field"),
                            };
                            (field.key.into(), value)
                        })
                        .collect(),
                ));
                Ok(())
            }
        }
        let capture = Arc::new(Records::default());
        let trace = LogTrace::from_arc(capture.clone());
        for reason in [
            "response_received",
            "recovery_wait_expired",
            "attempts_exhausted",
            "non_retryable_error",
        ] {
            let mut operation = SocketOperation::new(&trace, "PRIVATE_INSTRUCTION", 15);
            operation.attempt();
            operation.attempt();
            if reason == "recovery_wait_expired" {
                operation.stage("recovery_wait");
                operation.stage_started = std::time::Instant::now() - std::time::Duration::from_millis(42);
            }
            operation.finish(reason);
        }
        for stage in [
            "preparation",
            "awaiting_response",
            "recovery_wait",
            "backoff",
        ] {
            let mut operation = SocketOperation::new(&trace, "click", 15);
            if stage != "preparation" {
                operation.attempt();
            }
            operation.stage(stage);
            if stage == "backoff" {
                operation.stage_started = std::time::Instant::now() - std::time::Duration::from_millis(17);
            }
        }
        let rows = capture.0.lock().unwrap();
        assert_eq!(
            rows.len(),
            8,
            "terminal return must not also emit interruption"
        );
        assert!(rows[0].0.ends_with("operation_returned"));
        assert!(rows[1..4]
            .iter()
            .all(|(code, _)| code.ends_with("operation_failed")));
        assert!(rows[4..]
            .iter()
            .all(|(code, _)| code.ends_with("operation_interrupted")));
        for (_, fields) in &rows[..4] {
            assert!(fields
                .iter()
                .any(|(key, value)| key == "attempts_started" && value == "2"));
            assert!(fields
                .iter()
                .any(|(key, value)| key == "operation" && value == "other"));
        }
        let recovery_wait = rows[1].1.iter()
            .find(|(key, _)| key == "recovery_wait_ms").unwrap().1.parse::<u64>().unwrap();
        assert!(recovery_wait >= 42);
        let backoff = rows[7].1.iter()
            .find(|(key, _)| key == "backoff_ms").unwrap().1.parse::<u64>().unwrap();
        assert!(backoff >= 17);
        assert!(rows[4]
            .1
            .iter()
            .any(|(key, value)| key == "attempts_started" && value == "0"));
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }

    #[test]
    fn diagnostic_browser_failure_and_readiness_contracts() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        proxy_start_failed(&trace, "middleware_setup");
        proxy_wait_timeout(&trace, "startup", 5000);
        for reason in [
            "lock_timeout",
            "operation_failed",
            "missing_server",
            "retry_exhausted",
            "PRIVATE_UNKNOWN",
        ] {
            initialization_failed(&trace, "PRIVATE_COMPONENT", "PRIVATE_STAGE", reason);
        }
        engine_start_failed(&trace, "PRIVATE_ENGINE");
        engine_stop_failed(&trace, "PRIVATE_ENGINE");
        operation_retry(&trace, "window_ready", 1, 3, "socket_unavailable");
        session_ready(&trace, 5);
        session_timeout(&trace, 5000);
        for kind in [
            std::io::ErrorKind::NotFound,
            std::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::InvalidInput,
            std::io::ErrorKind::WouldBlock,
            std::io::ErrorKind::Interrupted,
            std::io::ErrorKind::OutOfMemory,
            std::io::ErrorKind::Other,
        ] {
            engine_spawn_failed(
                &trace,
                "PRIVATE_ENGINE",
                &std::io::Error::new(kind, "PRIVATE_OS_ERROR"),
            );
        }
        engine_termination(
            &trace,
            "chromium",
            "no_owned_child",
            None,
            std::time::Instant::now(),
        );
        engine_termination(
            &trace,
            "chromium",
            "child_exit_observed",
            None,
            std::time::Instant::now(),
        );
        engine_termination(
            &trace,
            "chromium",
            "termination_failed",
            Some(std::io::ErrorKind::PermissionDenied),
            std::time::Instant::now(),
        );
        engine_termination_at(
            &trace, "chromium", "termination_interrupted", "wait", None,
            std::time::Instant::now(),
        );
        engine_stopped(&trace, "chromium");
        browser_created(&trace, "PRIVATE_KIND", true);
        proxy_started(&trace, 443, 80);
        client_registered(&trace, "chromium", true);
        socket_started(&trace, 1234, true);
        socket_disconnected(&trace);
        window_initialized(&trace);
        window_transport_registered(&trace, "PRIVATE_ROLE", false, true, true, 2);
        engine_started(&trace, "chromium");
        for state in ["ready", "closed", "connecting", "PRIVATE_STATE"] {
            automation_transport(&trace, "PRIVATE_TRANSPORT", state);
        }
        navigation_started(&trace, "get");
        navigation_completed(&trace, 4);
        action_submitted(&trace, "type", 3);
        screenshot_captured(&trace, "full", 1024);
        script_submitted(&trace, 12);
        assert_eq!(*capture.0.lock().unwrap(), 41);
        for descriptor in ALL {
            for required in ["reason", "explanation"] {
                assert!(
                    descriptor
                        .fields
                        .iter()
                        .any(|field| field.key == required && field.required),
                    "{} missing required {required}",
                    descriptor.code
                );
            }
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
