//! Consumer-owned baseline event policies.
use super::*;

/// Returns a baseline host policy for Product OS Server lifecycle and monitoring codes.
///
/// This convenience mapping is intended for small Product OS hosts that want
/// safe lifecycle output immediately. Applications with distinct operational
/// needs should provide their own resolver to [`TracingEventHook::new`]. An
/// unknown code remains unmapped and is emitted as a safe error without fields.
pub fn product_os_server_default_policy(code: &str) -> Option<EventPolicy> {
    if code == "product_os.server.http3.stream_failed" {
        return Some(EventPolicy::new(
            EventLevel::Warn,
            "HTTP/3 stream operation failed",
            &["reason", "explanation", "stage", "outcome", "connection_id"],
        ));
    }
    const TASK: &[&str] = &[
        "connection_id",
        "transport",
        "stage",
        "reason",
        "outcome",
        "explanation",
        "active_count",
        "duration_ms",
    ];
    match code {
        "product_os.server.listener.interrupted" => {
            return Some(EventPolicy::new(
                EventLevel::Info,
                "Server listener stopped with drain unconfirmed",
                TASK,
            ))
        }
        "product_os.server.task.panicked" => {
            return Some(EventPolicy::new(
                EventLevel::Error,
                "Server task unwound",
                TASK,
            ))
        }
        "product_os.server.connection.task_returned" => {
            return Some(EventPolicy::new(
                EventLevel::Trace,
                "Server connection task returned",
                TASK,
            ))
        }
        "product_os.server.connection.task_interrupted" => {
            return Some(EventPolicy::new(
                EventLevel::Debug,
                "Server connection task interrupted",
                TASK,
            ))
        }
        _ => {}
    }
    const UPGRADE: &[&str] = &[
        "protocol",
        "connection_id",
        "transport",
        "stage",
        "reason",
        "outcome",
        "explanation",
        "duration_ms",
    ];
    match code {
        "product_os.server.upgrade.established" => {
            return Some(EventPolicy::new(
                EventLevel::Debug,
                "Server WebSocket established",
                UPGRADE,
            ))
        }
        "product_os.server.upgrade.returned" => {
            return Some(EventPolicy::new(
                EventLevel::Debug,
                "Server WebSocket handler returned",
                UPGRADE,
            ))
        }
        "product_os.server.upgrade.failed" => {
            return Some(EventPolicy::new(
                EventLevel::Warn,
                "Server WebSocket upgrade failed",
                UPGRADE,
            ))
        }
        "product_os.server.upgrade.interrupted" => {
            return Some(EventPolicy::new(
                EventLevel::Debug,
                "Server WebSocket task interrupted",
                UPGRADE,
            ))
        }
        "product_os.server.upgrade.panicked" => {
            return Some(EventPolicy::new(
                EventLevel::Error,
                "Server WebSocket task unwound",
                UPGRADE,
            ))
        }
        _ => {}
    }
    const REQUEST_HANDLER: &[&str] = &[
        "protocol",
        "connection_id",
        "method",
        "status",
        "stage",
        "reason",
        "outcome",
        "explanation",
        "duration_ms",
    ];
    match code {
        "product_os.server.request_handler.rejected" => {
            return Some(EventPolicy::new(
                EventLevel::Warn,
                "Server request returned a client error",
                REQUEST_HANDLER,
            ))
        }
        "product_os.server.request_handler.response_failed" => {
            return Some(EventPolicy::new(
                EventLevel::Error,
                "Server request returned a server error",
                REQUEST_HANDLER,
            ))
        }
        "product_os.server.request_handler.returned" => {
            return Some(EventPolicy::new(
                EventLevel::Trace,
                "Server request service returned",
                REQUEST_HANDLER,
            ))
        }
        "product_os.server.request_handler.failed" => {
            return Some(EventPolicy::new(
                EventLevel::Error,
                "Server request service failed",
                REQUEST_HANDLER,
            ))
        }
        "product_os.server.request_handler.interrupted" => {
            return Some(EventPolicy::new(
                EventLevel::Debug,
                "Server request service interrupted",
                REQUEST_HANDLER,
            ))
        }
        "product_os.server.request_handler.panicked" => {
            return Some(EventPolicy::new(
                EventLevel::Error,
                "Server request service unwound",
                REQUEST_HANDLER,
            ))
        }
        _ => {}
    }
    const REQUEST_BODY: &[&str] = &[
        "protocol",
        "connection_id",
        "method",
        "stage",
        "reason",
        "outcome",
        "explanation",
        "byte_count",
        "frame_count",
        "duration_ms",
    ];
    match code {
        "product_os.server.request_body.completed" => {
            return Some(EventPolicy::new(
                EventLevel::Trace,
                "Server request body completed",
                REQUEST_BODY,
            ))
        }
        "product_os.server.request_body.failed" => {
            return Some(EventPolicy::new(
                EventLevel::Warn,
                "Server request body failed",
                REQUEST_BODY,
            ))
        }
        "product_os.server.request_body.interrupted" => {
            return Some(EventPolicy::new(
                EventLevel::Debug,
                "Server request body observation interrupted",
                REQUEST_BODY,
            ))
        }
        _ => {}
    }
    const RESPONSE_BODY: &[&str] = &[
        "protocol",
        "connection_id",
        "method",
        "status",
        "stage",
        "reason",
        "outcome",
        "explanation",
        "byte_count",
        "frame_count",
        "duration_ms",
    ];
    match code {
        "product_os.server.response_body.completed" => {
            return Some(EventPolicy::new(
                EventLevel::Trace,
                "Server response body finished",
                RESPONSE_BODY,
            ))
        }
        "product_os.server.response_body.failed" => {
            return Some(EventPolicy::new(
                EventLevel::Error,
                "Server response body failed",
                RESPONSE_BODY,
            ))
        }
        "product_os.server.response_body.interrupted" => {
            return Some(EventPolicy::new(
                EventLevel::Debug,
                "Server response body observation interrupted",
                RESPONSE_BODY,
            ))
        }
        _ => {}
    }
    if let Some(policy) = product_os_agent_default_policy(code) {
        return Some(policy);
    }
    if let Some(policy) = product_os_model_sandbox_default_policy(code) {
        return Some(policy);
    }
    if let Some(policy) = product_os_oauth_endpoint_default_policy(code) {
        return Some(policy);
    }
    if let Some(policy) = product_os_oauth_token_default_policy(code) {
        return Some(policy);
    }
    if let Some(policy) = product_os_oauth_cimd_default_policy(code) {
        return Some(policy);
    }
    if let Some(policy) = product_os_router_default_policy(code) {
        return Some(policy);
    }
    if let Some(policy) = product_os_browser_proxy_default_policy(code) {
        return Some(policy);
    }

    if let Some(policy) = product_os_authentication_default_policy(code) {
        return Some(policy);
    }
    if let Some(policy) = product_os_vpn_default_policy(code) {
        return Some(policy);
    }
    const COMPONENT_OPERATION_REASON: &[&str] = &[
        "component",
        "operation",
        "reason",
        "explanation",
        "stage",
        "outcome",
    ];
    const COMPONENT_OPERATION_OUTCOME: &[&str] = &[
        "component",
        "operation",
        "reason",
        "explanation",
        "stage",
        "outcome",
    ];
    const CONFIGURATION_REASON: &[&str] =
        &["configuration", "reason", "explanation", "stage", "outcome"];
    const TRANSPORT_STAGE_REASON: &[&str] = &[
        "connection_id",
        "transport",
        "stage",
        "reason",
        "explanation",
    ];
    const COMMAND: &[&str] = &[
        "operation",
        "status",
        "reason",
        "explanation",
        "stage",
        "outcome",
        "deadline_ms",
    ];
    const COMMAND_FAILURE: &[&str] = &[
        "operation",
        "status",
        "reason",
        "explanation",
        "stage",
        "outcome",
        "deadline_ms",
    ];

    let policy = match code {
        "product_os.server.executor.default_requested" => EventPolicy::new(
            EventLevel::Info,
            "Default server executor requested",
            &["reason", "explanation", "stage", "outcome"],
        ),
        "product_os.server.starting" => EventPolicy::new(
            EventLevel::Info,
            "Product OS Server startup began",
            &["reason", "explanation", "stage", "outcome"],
        ),
        "product_os.server.log_trace_attached" => EventPolicy::new(
            EventLevel::Debug,
            "Product OS Server event policy attached",
            &["reason", "explanation", "stage", "outcome"],
        ),
        "product_os.server.http_listener_starting" => EventPolicy::new(
            EventLevel::Info,
            "HTTP listener setup began",
            &["reason", "explanation", "stage", "outcome"],
        ),
        "product_os.server.listener.started" => EventPolicy::new(
            EventLevel::Info,
            "Product OS Server listener bound successfully",
            &[
                "reason",
                "explanation",
                "stage",
                "outcome",
                "transport",
                "port",
                "bound_port",
                "with_connect_info",
            ],
        ),
        "product_os.server.operation.failed" => EventPolicy::new(
            EventLevel::Error,
            "Product OS Server operation failed",
            COMPONENT_OPERATION_REASON,
        ),
        "product_os.server.operation.completed" => EventPolicy::new(
            EventLevel::Info,
            "Product OS Server operation completed",
            COMPONENT_OPERATION_OUTCOME,
        ),
        "product_os.server.configuration.warning" => EventPolicy::new(
            EventLevel::Warn,
            "Product OS Server configuration needs attention",
            CONFIGURATION_REASON,
        ),
        "product_os.server.feature.requested" => EventPolicy::new(
            EventLevel::Debug,
            "Request reached feature dispatch",
            &["reason", "explanation", "stage", "outcome"],
        ),
        "product_os.server.feature.not_found" => EventPolicy::new(
            EventLevel::Warn,
            "Feature dispatch found no registered feature",
            &["reason", "explanation", "stage", "outcome", "status"],
        ),
        "product_os.server.connection.failed" => EventPolicy::new(
            EventLevel::Error,
            "Product OS Server connection failed",
            TRANSPORT_STAGE_REASON,
        ),
        "product_os.server.command.completed" => EventPolicy::new(
            EventLevel::Info,
            "Command control success response selected",
            COMMAND,
        ),
        "product_os.server.command.rejected" => EventPolicy::new(
            EventLevel::Warn,
            "Command control rejection response selected",
            COMMAND_FAILURE,
        ),
        "product_os.server.command.failed" => EventPolicy::new(
            EventLevel::Error,
            "Command control failure response selected",
            COMMAND_FAILURE,
        ),
        _ => {
            return product_os_operations_default_policy(code)
                .or_else(|| product_os_capabilities_default_policy(code))
                .or_else(|| product_os_voice_default_policy(code))
                .or_else(|| product_os_messaging_default_policy(code))
                .or_else(|| product_os_vcs_client_default_policy(code))
                .or_else(|| product_os_compute_default_policy(code))
                .or_else(|| product_os_patchwork_default_policy(code))
                .or_else(|| product_os_models_default_policy(code))
                .or_else(|| product_os_monitoring_default_policy(code))
                .or_else(|| product_os_utilities_default_policy(code))
                .or_else(|| product_os_request_default_policy(code))
                .or_else(|| product_os_store_default_policy(code))
                .or_else(|| product_os_jsonrpc_default_policy(code))
                .or_else(|| product_os_mcp_default_policy(code))
                .or_else(|| product_os_diagnostics_default_policy(code))
                .or_else(|| product_os_command_control_default_policy(code))
                .or_else(|| product_os_print_server_default_policy(code))
                .or_else(|| product_os_io_uring_default_policy(code))
                .or_else(|| product_os_service_handler_default_policy(code))
                .or_else(|| product_os_crawler_default_policy(code))
                .or_else(|| product_os_analytics_default_policy(code))
                .or_else(|| product_os_analytics_outbox_default_policy(code))
                .or_else(|| product_os_analytics_capture_default_policy(code))
                .or_else(|| product_os_content_default_policy(code))
                .or_else(|| product_os_content_setup_default_policy(code))
                .or_else(|| product_os_connector_default_policy(code))
        }
    };
    Some(policy)
}
