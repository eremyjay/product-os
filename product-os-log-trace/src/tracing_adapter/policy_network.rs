//! Consumer-owned baseline event policies.
use super::*;

/// Flow response and startup observations preserve reasons and readiness limits.
pub fn product_os_router_default_policy(code: &str) -> Option<EventPolicy> {
    const RESPONSE: &[&str] = &[
        "method",
        "route_template",
        "status",
        "duration_ms",
        "stage",
        "reason",
        "outcome",
        "explanation",
    ];
    const INTERRUPTED: &[&str] = &[
        "method",
        "route_template",
        "duration_ms",
        "stage",
        "reason",
        "outcome",
        "explanation",
    ];
    const CONNECTION: &[&str] = &[
        "backend",
        "stage",
        "reason",
        "outcome",
        "explanation",
        "duration_ms",
        "cause_reason",
        "cause_explanation",
        "cause_depth",
        "cause_truncated",
    ];
    match code {
        "product_os.router.connection.closed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Router connection driver returned",
            CONNECTION,
        )),
        "product_os.router.connection.degraded" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Router connection serving ended early",
            CONNECTION,
        )),
        "product_os.router.connection.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "Router connection serving failed",
            CONNECTION,
        )),
        "product_os.router.connection.interrupted" => Some(EventPolicy::new(
            EventLevel::Info,
            "Router connection outcome unconfirmed",
            CONNECTION,
        )),
        "product_os.router.connection.panicked" => Some(EventPolicy::new(
            EventLevel::Error,
            "Router connection serving unwound",
            CONNECTION,
        )),
        "product_os.router.request.completed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Router response returned",
            RESPONSE,
        )),
        "product_os.router.request.unexpected" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Router nonstandard response returned",
            RESPONSE,
        )),
        "product_os.router.request.rejected" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Router client-error response returned",
            RESPONSE,
        )),
        "product_os.router.request.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "Router server-error response returned",
            RESPONSE,
        )),
        "product_os.router.request.interrupted" => Some(EventPolicy::new(
            EventLevel::Info,
            "Router response outcome unconfirmed",
            INTERRUPTED,
        )),
        "product_os.router.request.panicked" => Some(EventPolicy::new(
            EventLevel::Error,
            "Router request unwound",
            INTERRUPTED,
        )),
        "product_os.router.server.started" => Some(EventPolicy::new(
            EventLevel::Info,
            "Router server startup requested",
            &[
                "backend",
                "worker_count",
                "stage",
                "reason",
                "outcome",
                "explanation",
            ],
        )),
        "product_os.router.server.operation.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "Router server operation failed",
            &["backend", "stage", "reason", "outcome", "explanation"],
        )),
        _ => None,
    }
}

/// VPN outcomes retain stage and typed cause details without child output.
pub fn product_os_vpn_default_policy(code: &str) -> Option<EventPolicy> {
    let (level, message) = match code {
        "product_os.vpn.process.state" => (EventLevel::Info, "VPN owned-process state observed"),
        "product_os.vpn.refresh.completed" => {
            (EventLevel::Info, "VPN configuration refresh completed")
        }
        "product_os.vpn.refresh.failed" => (EventLevel::Error, "VPN configuration refresh failed"),
        "product_os.vpn.refresh.interrupted" => {
            (EventLevel::Info, "VPN configuration refresh interrupted")
        }
        "product_os.vpn.configuration.stage" => (EventLevel::Debug, "VPN configuration stage"),
        "product_os.vpn.configuration.files_found" => {
            (EventLevel::Info, "VPN configuration files found")
        }
        "product_os.vpn.configuration.failed" => (EventLevel::Error, "VPN configuration failed"),
        "product_os.vpn.configuration.path_unavailable" => {
            (EventLevel::Error, "VPN configuration path unavailable")
        }
        "product_os.vpn.protocol.fallback" => (EventLevel::Warn, "VPN protocol fallback"),
        "product_os.vpn.connection.started" => (EventLevel::Info, "VPN connection started"),
        "product_os.vpn.connection.attempt_finished" => {
            (EventLevel::Info, "VPN connection attempt returned")
        }
        "product_os.vpn.connection.waiting" => (EventLevel::Debug, "VPN connection waiting"),
        "product_os.vpn.connection.established" => (EventLevel::Info, "VPN connection established"),
        "product_os.vpn.connection.interrupted" => {
            (EventLevel::Info, "VPN initialization outcome unconfirmed")
        }
        "product_os.vpn.connection.failed" => (EventLevel::Error, "VPN connection failed"),
        "product_os.vpn.connection.disconnected" => {
            (EventLevel::Info, "VPN connection disconnected")
        }
        "product_os.vpn.connection.disconnect_failed" => {
            (EventLevel::Error, "VPN connection disconnect failed")
        }
        _ => return None,
    };
    let fields: &'static [&'static str] = match code {
        "product_os.vpn.process.state" => &[
            "stage",
            "reason",
            "outcome",
            "explanation",
            "duration_ms",
            "exit_code",
            "exit_signal",
        ],
        "product_os.vpn.refresh.completed"
        | "product_os.vpn.refresh.failed"
        | "product_os.vpn.refresh.interrupted" => &[
            "stage",
            "reason",
            "outcome",
            "explanation",
            "duration_ms",
            "discovered",
            "updated",
            "unchanged",
        ],
        "product_os.vpn.configuration.files_found" => &[
            "stage",
            "reason",
            "outcome",
            "explanation",
            "duration_ms",
            "file_count",
        ],
        "product_os.vpn.connection.waiting" => &[
            "stage",
            "reason",
            "outcome",
            "explanation",
            "duration_ms",
            "wait_seconds",
        ],
        _ => &["stage", "reason", "outcome", "explanation", "duration_ms"],
    };
    Some(EventPolicy::new(level, message, fields))
}

/// Connector authentication and definition outcomes with consumer-selected levels.
pub fn product_os_connector_default_policy(code: &str) -> Option<EventPolicy> {
    let (level, message, fields): (_, _, &'static [&'static str]) = match code {
        "product_os.connector.socket.closed" => (
            EventLevel::Debug,
            "Connector socket receive stream ended",
            &[
                "stage",
                "reason",
                "explanation",
                "duration_ms",
                "received",
                "sent",
                "failures",
            ],
        ),
        "product_os.connector.socket.failed" => (
            EventLevel::Error,
            "Connector socket stage failed",
            &[
                "stage",
                "reason",
                "explanation",
                "duration_ms",
                "received",
                "sent",
                "failures",
            ],
        ),
        "product_os.connector.socket.message_failed" => (
            EventLevel::Warn,
            "Connector socket message failed",
            &[
                "stage",
                "reason",
                "explanation",
                "duration_ms",
                "received",
                "sent",
                "failures",
            ],
        ),
        "product_os.connector.socket.interrupted" => (
            EventLevel::Warn,
            "Connector socket handler interrupted",
            &[
                "stage",
                "reason",
                "explanation",
                "duration_ms",
                "received",
                "sent",
                "failures",
            ],
        ),
        "product_os.connector.authentication.operation" => (
            EventLevel::Debug,
            "Connector authentication operation accepted",
            &["method", "operation", "reason", "outcome", "explanation"],
        ),
        "product_os.connector.authentication.rejected" => (
            EventLevel::Warn,
            "Connector authentication rejected",
            &["method", "operation", "reason", "outcome", "explanation"],
        ),
        "product_os.connector.authentication.failed" => (
            EventLevel::Error,
            "Connector authentication failed",
            &["method", "operation", "reason", "outcome", "explanation"],
        ),
        "product_os.connector.definition.operation" => (
            EventLevel::Info,
            "Connector definition operation completed",
            &["operation", "reason", "outcome", "explanation"],
        ),
        "product_os.connector.definition.failed" => (
            EventLevel::Error,
            "Connector definition operation failed",
            &["operation", "reason", "outcome", "explanation"],
        ),
        "product_os.connector.route.rejected" => (
            EventLevel::Warn,
            "Connector route rejected",
            &[
                "operation",
                "reason",
                "outcome",
                "explanation",
                "duration_ms",
                "attempted",
                "registered",
                "rejected",
                "fallbacks",
            ],
        ),
        "product_os.connector.routes.completed" => (
            EventLevel::Info,
            "Connector routes registered",
            &[
                "operation",
                "reason",
                "outcome",
                "explanation",
                "duration_ms",
                "attempted",
                "registered",
                "rejected",
                "fallbacks",
            ],
        ),
        "product_os.connector.routes.failed" => (
            EventLevel::Error,
            "Connector route registration incomplete",
            &[
                "operation",
                "reason",
                "outcome",
                "explanation",
                "duration_ms",
                "attempted",
                "registered",
                "rejected",
                "fallbacks",
            ],
        ),
        "product_os.connector.call.completed" => (
            EventLevel::Debug,
            "Connector response decoded",
            &[
                "protocol",
                "stage",
                "reason",
                "outcome",
                "explanation",
                "duration_ms",
                "status",
                "graphql_error_count",
                "graphql_data_state",
                "graphql_outcome",
            ],
        ),
        "product_os.connector.call.rejected" => (
            EventLevel::Warn,
            "Connector upstream rejected request",
            &[
                "protocol",
                "stage",
                "reason",
                "outcome",
                "explanation",
                "duration_ms",
                "status",
                "graphql_error_count",
                "graphql_data_state",
                "graphql_outcome",
            ],
        ),
        "product_os.connector.call.partial" => (
            EventLevel::Warn,
            "Connector response contains partial data",
            &[
                "protocol",
                "stage",
                "reason",
                "outcome",
                "explanation",
                "duration_ms",
                "status",
                "graphql_error_count",
                "graphql_data_state",
                "graphql_outcome",
            ],
        ),
        "product_os.connector.call.failed" => (
            EventLevel::Error,
            "Connector call failed",
            &[
                "protocol",
                "stage",
                "reason",
                "outcome",
                "explanation",
                "duration_ms",
                "status",
                "graphql_error_count",
                "graphql_data_state",
                "graphql_outcome",
            ],
        ),
        "product_os.connector.call.interrupted" => (
            EventLevel::Info,
            "Connector call outcome unconfirmed",
            &[
                "protocol",
                "stage",
                "reason",
                "outcome",
                "explanation",
                "duration_ms",
                "status",
                "graphql_error_count",
                "graphql_data_state",
                "graphql_outcome",
            ],
        ),
        _ => return None,
    };
    Some(EventPolicy::new(level, message, fields))
}
