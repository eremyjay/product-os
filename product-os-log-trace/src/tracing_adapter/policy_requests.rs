//! Consumer-owned baseline event policies.
use super::*;

/// Baseline request-client policy preserving reviewed failure explanations.
pub fn product_os_request_default_policy(code: &str) -> Option<EventPolicy> {
    const FIELDS: &[&str] = &[
        "backend",
        "operation",
        "reason",
        "explanation",
        "code_location",
    ];
    const RESPONSE: &[&str] = &[
        "backend",
        "operation",
        "status",
        "phase",
        "duration_ms",
        "reason",
        "explanation",
        "byte_count",
    ];
    const INTERRUPTED: &[&str] = &[
        "backend",
        "operation",
        "phase",
        "reason",
        "explanation",
        "duration_ms",
    ];
    match code {
        "product_os.request.configuration.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "HTTP client configuration failed",
            FIELDS,
        )),
        "product_os.request.configuration.warning" => Some(EventPolicy::new(
            EventLevel::Warn,
            "HTTP client configuration needs attention",
            FIELDS,
        )),
        "product_os.request.operation.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "HTTP request operation failed",
            FIELDS,
        )),
        "product_os.request.operation.interrupted" => Some(EventPolicy::new(
            EventLevel::Warn,
            "HTTP request operation interrupted",
            INTERRUPTED,
        )),
        "product_os.request.stream.completed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Response stream consumed",
            RESPONSE,
        )),
        "product_os.request.stream.closed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Response stream closed before completion",
            RESPONSE,
        )),
        "product_os.request.stream.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "Response stream read failed",
            RESPONSE,
        )),
        "product_os.request.response.received" => Some(EventPolicy::new(
            EventLevel::Debug,
            "HTTP response received",
            RESPONSE,
        )),
        "product_os.request.response.rejected" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Upstream rejected the HTTP request",
            RESPONSE,
        )),
        "product_os.request.response.failed" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Upstream returned an HTTP server error",
            RESPONSE,
        )),
        _ => None,
    }
}

/// Reviewed utility fallback policy, including the selected bind scope.
pub fn product_os_utilities_default_policy(code: &str) -> Option<EventPolicy> {
    match code {
        "product_os.utilities.mapping.value_skipped" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Mapping metadata was ignored",
            &["reason", "explanation"],
        )),
        "product_os.utilities.mapping.remap_degraded" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Mapping remap skipped values",
            &["reason", "explanation", "format", "affected_count"],
        )),
        "product_os.utilities.mapping.remap_failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "Mapping remap failed",
            &["reason", "explanation", "format", "affected_count"],
        )),
        "product_os.utilities.socket_address.fallback" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Socket address configuration selected a fallback",
            &["operation", "reason", "explanation", "fallback_scope"],
        )),
        "product_os.utilities.interfaces.enumerated" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Network interfaces enumerated",
            &["interface_count", "address_count"],
        )),
        "product_os.utilities.interfaces.empty" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Network interface enumeration returned no addresses",
            &["interface_count", "address_count", "reason", "explanation"],
        )),
        _ => None,
    }
}

/// Baseline monitoring policy: frequent measurements are Debug, failed or
/// incomplete probes are Warn with reviewed diagnostic context.
pub fn product_os_monitoring_default_policy(code: &str) -> Option<EventPolicy> {
    const FAILURE: &[&str] = &[
        "resource",
        "stage",
        "reason",
        "explanation",
        "available_sample_count",
    ];
    match code {
        "product_os.monitoring.sample" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Resource measurement captured",
            &["resource", "metric", "value"],
        )),
        "product_os.monitoring.sample.failed" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Resource probe failed",
            FAILURE,
        )),
        "product_os.monitoring.sample.partial" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Resource probe incomplete; some measurements remain available",
            FAILURE,
        )),
        _ => None,
    }
}

/// Baseline policies for Browser and Proxy producers, shared by hosts that embed them.
/// Host-specific overrides can resolve codes before delegating to this function.
pub fn product_os_browser_proxy_default_policy(code: &str) -> Option<EventPolicy> {
    use EventLevel::{Error, Info, Warn};
    let policy = match code {
        "product_os.browser.actor_script.load_completed" => EventPolicy::new(
            Info,
            "Browser actor script registration returned",
            &["stage", "reason", "explanation", "actors_registered"],
        ),
        "product_os.browser.actor_script.load_failed" => EventPolicy::new(
            Warn,
            "Browser actor script loading failed",
            &["stage", "reason", "explanation", "actors_registered"],
        ),
        "product_os.browser.created" => EventPolicy::new(
            Info,
            "Browser instance created",
            &["reason", "explanation", "browser_kind", "headless"],
        ),
        "product_os.browser.proxy.started" => EventPolicy::new(
            Info,
            "Browser proxy started",
            &["reason", "explanation", "port", "insecure_port"],
        ),
        "product_os.browser.proxy.start_failed" => EventPolicy::new(
            Error,
            "Browser proxy setup failed",
            &["stage", "reason", "explanation"],
        ),
        "product_os.browser.proxy.wait_timeout" => EventPolicy::new(
            Warn,
            "Browser proxy lifecycle wait timed out",
            &["stage", "timeout_ms", "reason", "explanation"],
        ),
        "product_os.proxy.lifecycle.started" => {
            EventPolicy::new(Info, "Proxy listener started", &["explanation", "reason"])
        }
        "product_os.proxy.lifecycle.stopped" => EventPolicy::new(
            Info,
            "Proxy listener stopped",
            &[
                "connections_at_drain_start",
                "drain_duration_ms",
                "explanation",
                "reason",
            ],
        ),
        "product_os.proxy.lifecycle.failed" => EventPolicy::new(
            Error,
            "Proxy lifecycle operation failed",
            &[
                "duration_ms",
                "timeout_ms",
                "cause_reason",
                "cause_explanation",
                "explanation",
                "stage",
                "reason",
            ],
        ),
        "product_os.proxy.lifecycle.degraded" => EventPolicy::new(
            Warn,
            "Proxy lifecycle operation is degraded",
            &[
                "duration_ms",
                "timeout_ms",
                "cause_reason",
                "cause_explanation",
                "explanation",
                "stage",
                "reason",
            ],
        ),
        "product_os.proxy.operation.failed" => EventPolicy::new(
            Error,
            "Proxy network operation failed",
            &["explanation", "stage", "reason", "direction", "internal"],
        ),
        "product_os.proxy.operation.degraded" => EventPolicy::new(
            Warn,
            "Proxy network operation degraded",
            &["explanation", "stage", "reason", "direction", "internal"],
        ),
        "product_os.proxy.operation.completed" => EventPolicy::new(
            Info,
            "Proxy network operation completed",
            &["explanation", "reason", "stage", "duration_ms"],
        ),
        "product_os.proxy.request.phase_returned" => EventPolicy::new(
            EventLevel::Debug,
            "Proxy request phase returned",
            &["stage", "duration_ms"],
        ),
        "product_os.proxy.request.rejected" => EventPolicy::new(
            Warn,
            "Proxy request returned client error",
            &[
                "explanation",
                "reason",
                "method",
                "protocol",
                "status",
                "duration_ms",
            ],
        ),
        "product_os.proxy.request.failed" => EventPolicy::new(
            Error,
            "Proxy request returned server error",
            &[
                "explanation",
                "reason",
                "method",
                "protocol",
                "status",
                "duration_ms",
            ],
        ),
        "product_os.proxy.request.unexpected_status" => EventPolicy::new(
            Warn,
            "Proxy request returned unexpected status",
            &[
                "explanation",
                "reason",
                "method",
                "protocol",
                "status",
                "duration_ms",
            ],
        ),
        "product_os.proxy.request.completed" => EventPolicy::new(
            EventLevel::Debug,
            "Proxy request completed",
            &[
                "explanation",
                "reason",
                "method",
                "protocol",
                "status",
                "duration_ms",
            ],
        ),
        "product_os.browser.client.registered" => EventPolicy::new(
            Info,
            "Browser client registered",
            &["reason", "explanation", "browser_kind", "headless"],
        ),
        "product_os.browser.initialization.failed" => EventPolicy::new(
            Error,
            "Browser initialization failed",
            &["component", "stage", "reason", "explanation"],
        ),
        "product_os.browser.socket.operation_returned" => EventPolicy::new(
            EventLevel::Debug,
            "Browser socket response returned",
            &[
                "operation",
                "stage",
                "reason",
                "explanation",
                "attempts_started",
                "max_attempts",
                "duration_ms",
                "recovery_wait_ms",
                "backoff_ms",
            ],
        ),
        "product_os.browser.socket.operation_failed" => EventPolicy::new(
            Error,
            "Browser socket operation failed",
            &[
                "operation",
                "stage",
                "reason",
                "explanation",
                "attempts_started",
                "max_attempts",
                "duration_ms",
                "recovery_wait_ms",
                "backoff_ms",
            ],
        ),
        "product_os.browser.socket.operation_interrupted" => EventPolicy::new(
            Info,
            "Browser socket operation interrupted",
            &[
                "operation",
                "stage",
                "reason",
                "explanation",
                "attempts_started",
                "max_attempts",
                "duration_ms",
                "recovery_wait_ms",
                "backoff_ms",
            ],
        ),
        "product_os.browser.socket.started" => EventPolicy::new(
            Info,
            "Browser automation listener started",
            &["reason", "explanation", "port", "secure"],
        ),
        "product_os.browser.socket.disconnected" => EventPolicy::new(
            Warn,
            "Browser automation connection closed",
            &["reason", "explanation"],
        ),
        "product_os.browser.window.initialized" => EventPolicy::new(
            Info,
            "Browser window initialized",
            &["reason", "explanation"],
        ),
        "product_os.browser.window_transport.registered" => EventPolicy::new(
            Info,
            "Browser window automation transport registered",
            &[
                "reason",
                "explanation",
                "role",
                "transport_attached",
                "replaced_existing_transport",
                "session_recovery",
                "session_generation",
            ],
        ),
        "product_os.browser.engine.started" => EventPolicy::new(
            Info,
            "Browser engine started",
            &["reason", "explanation", "browser_kind"],
        ),
        "product_os.browser.engine.stopped" => EventPolicy::new(
            Info,
            "Browser engine stop operation returned",
            &["browser_kind", "reason", "explanation"],
        ),
        "product_os.browser.engine.profile_cleanup_returned"
        | "product_os.browser.engine.profile_cleanup_incomplete" => EventPolicy::new(
            if code.ends_with("incomplete") {
                Warn
            } else {
                EventLevel::Debug
            },
            if code.ends_with("incomplete") {
                "Browser profile cleanup incomplete"
            } else {
                "Browser profile cleanup returned"
            },
            &[
                "stage",
                "reason",
                "explanation",
                "directory_status",
                "lock_status",
                "discovery_status",
                "signal_count",
                "signal_failure_count",
                "files_written_count",
                "files_skipped_count",
                "files_failed_count",
                "duration_ms",
                "cause_reason",
            ],
        ),
        "product_os.browser.engine.termination_interrupted" => EventPolicy::new(
            Warn,
            "Browser child termination interrupted",
            &[
                "browser_kind",
                "reason",
                "explanation",
                "duration_ms",
                "stage",
                "cause_reason",
            ],
        ),
        "product_os.browser.engine.termination_returned" => EventPolicy::new(
            Info,
            "Browser child termination returned",
            &[
                "browser_kind",
                "reason",
                "explanation",
                "duration_ms",
                "stage",
                "cause_reason",
            ],
        ),
        "product_os.browser.engine.termination_failed" => EventPolicy::new(
            Error,
            "Browser child termination failed",
            &[
                "browser_kind",
                "reason",
                "explanation",
                "duration_ms",
                "stage",
                "cause_reason",
            ],
        ),
        "product_os.browser.engine.spawn_failed" => EventPolicy::new(
            Error,
            "Browser process spawn failed",
            &["browser_kind", "reason", "explanation"],
        ),
        "product_os.browser.engine.start_failed" => EventPolicy::new(
            Error,
            "Browser engine failed to start",
            &["browser_kind", "reason", "explanation"],
        ),
        "product_os.browser.engine.stop_failed" => EventPolicy::new(
            Error,
            "Browser engine failed to stop",
            &["browser_kind", "reason", "explanation"],
        ),
        "product_os.browser.operation.retrying" => EventPolicy::new(
            Warn,
            "Browser operation entered recovery",
            &[
                "operation",
                "attempt",
                "max_attempts",
                "reason",
                "explanation",
            ],
        ),
        "product_os.browser.session.ready" => EventPolicy::new(
            Info,
            "Browser automation session ready",
            &["wait_duration_ms", "reason", "explanation"],
        ),
        "product_os.browser.session.timeout" => EventPolicy::new(
            Warn,
            "Browser automation session readiness timed out",
            &["wait_duration_ms", "reason", "explanation"],
        ),
        "product_os.browser.navigation.started" => EventPolicy::new(
            EventLevel::Debug,
            "Browser navigation started",
            &["reason", "explanation", "method"],
        ),
        "product_os.browser.navigation.completed" => EventPolicy::new(
            Info,
            "Browser navigation completed",
            &["reason", "explanation", "duration_ms"],
        ),
        "product_os.browser.action.submitted" => EventPolicy::new(
            Info,
            "Browser action requested",
            &["reason", "explanation", "action", "text_length"],
        ),
        "product_os.browser.screenshot.captured" => EventPolicy::new(
            Info,
            "Browser screenshot captured",
            &["reason", "explanation", "mode", "bytes"],
        ),
        "product_os.browser.script.submitted" => EventPolicy::new(
            EventLevel::Debug,
            "Browser script evaluation requested",
            &["reason", "explanation", "script_length"],
        ),
        "product_os.browser.transport.state" => EventPolicy::new(
            EventLevel::Debug,
            "Browser automation transport state changed",
            &["reason", "explanation", "transport", "state"],
        ),
        _ => return None,
    };
    Some(policy)
}
