//! Consumer-owned baseline event policies.
use super::*;

/// Local content import diagnostics without paths or asset content.
pub fn product_os_content_setup_default_policy(code: &str) -> Option<EventPolicy> {
    let (level, message) = match code {
        "product_os.content_setup.stage" => (EventLevel::Info, "Content import stage reached"),
        "product_os.content_setup.assets.discovered" => {
            (EventLevel::Info, "Content asset category processed")
        }
        "product_os.content_setup.completed" => (EventLevel::Info, "Content import completed"),
        "product_os.content_setup.write.failed" => {
            (EventLevel::Error, "Content import write failed")
        }
        "product_os.content_setup.reference_check.failed" => {
            (EventLevel::Error, "Content reference lookup failed")
        }
        "product_os.content_setup.operation.failed" => {
            (EventLevel::Error, "Content import operation failed")
        }
        "product_os.content_setup.failed" => (EventLevel::Error, "Content import stopped"),
        "product_os.content_setup.operation.degraded" => {
            (EventLevel::Warn, "Content import continued with omissions")
        }
        "product_os.content_setup.operation.skipped" => {
            (EventLevel::Debug, "Content import item skipped")
        }
        "product_os.content_setup.assets.failed" => {
            (EventLevel::Error, "Asset import category stopped")
        }
        "product_os.content_setup.assets.interrupted" => {
            (EventLevel::Info, "Asset import category interrupted")
        }
        _ => return None,
    };
    Some(EventPolicy::new(
        level,
        message,
        &[
            "operation",
            "reason",
            "outcome",
            "explanation",
            "step",
            "asset_count",
            "ignored_count",
            "duration_ms",
            "observed_files",
            "skipped_paths",
        ],
    ))
}

/// Content schema, request, and storage diagnostics.
pub fn product_os_content_default_policy(code: &str) -> Option<EventPolicy> {
    let (level, message) = match code {
        "product_os.content.operation.completed" => {
            (EventLevel::Info, "Content schema operation accepted")
        }
        "product_os.content.operation.failed" => (EventLevel::Error, "Content operation failed"),
        "product_os.content.request.rejected" => (EventLevel::Warn, "Content request rejected"),
        "product_os.content.response.ready" => {
            return Some(EventPolicy::new(
                EventLevel::Debug,
                "Content response ready",
                &[
                    "operation",
                    "stage",
                    "reason",
                    "outcome",
                    "explanation",
                    "duration_ms",
                    "status",
                ],
            ))
        }
        "product_os.content.response.rejected" => {
            return Some(EventPolicy::new(
                EventLevel::Warn,
                "Content rejection response ready",
                &[
                    "operation",
                    "stage",
                    "reason",
                    "outcome",
                    "explanation",
                    "duration_ms",
                    "status",
                ],
            ))
        }
        "product_os.content.response.failed" => {
            return Some(EventPolicy::new(
                EventLevel::Error,
                "Content failure response ready",
                &[
                    "operation",
                    "stage",
                    "reason",
                    "outcome",
                    "explanation",
                    "duration_ms",
                    "status",
                ],
            ))
        }
        "product_os.content.request.interrupted" => {
            return Some(EventPolicy::new(
                EventLevel::Info,
                "Content request interrupted",
                &[
                    "operation",
                    "stage",
                    "reason",
                    "outcome",
                    "explanation",
                    "duration_ms",
                    "status",
                ],
            ))
        }
        "product_os.content.error_page.default" => {
            return Some(EventPolicy::new(
                EventLevel::Debug,
                "Default content error page",
                &[
                    "operation",
                    "stage",
                    "reason",
                    "outcome",
                    "explanation",
                    "duration_ms",
                    "status",
                ],
            ))
        }
        "product_os.content.error_page.degraded" => {
            return Some(EventPolicy::new(
                EventLevel::Warn,
                "Content error page degraded",
                &[
                    "operation",
                    "stage",
                    "reason",
                    "outcome",
                    "explanation",
                    "duration_ms",
                    "status",
                ],
            ))
        }
        _ => return None,
    };
    Some(EventPolicy::new(
        level,
        message,
        &["operation", "stage", "reason", "outcome", "explanation"],
    ))
}

/// Analytics capture outcomes; no event content or application statements.
pub fn product_os_analytics_capture_default_policy(code: &str) -> Option<EventPolicy> {
    let (level, message) = match code {
        "product_os.analytics.capture.completed" => {
            (EventLevel::Debug, "Analytics capture accepted")
        }
        "product_os.analytics.capture.rejected" => (EventLevel::Warn, "Analytics capture rejected"),
        "product_os.analytics.capture.failed" => (EventLevel::Error, "Analytics capture failed"),
        "product_os.analytics.capture.interrupted" => {
            (EventLevel::Info, "Analytics capture interrupted")
        }
        _ => return None,
    };
    Some(EventPolicy::new(
        level,
        message,
        &[
            "operation",
            "stage",
            "reason",
            "outcome",
            "explanation",
            "duration_ms",
            "destination_count",
            "statement_count",
        ],
    ))
}

/// Analytics outbox state transitions and batch summaries.
pub fn product_os_analytics_outbox_default_policy(code: &str) -> Option<EventPolicy> {
    let (level, message) = match code {
        "product_os.analytics.dispatch.batch.completed" => {
            (EventLevel::Info, "Analytics batch processed")
        }
        "product_os.analytics.dispatch.batch.idle" => {
            (EventLevel::Debug, "No analytics rows claimed")
        }
        "product_os.analytics.dispatch.batch.interrupted" => {
            (EventLevel::Warn, "Analytics batch outcome unconfirmed")
        }
        "product_os.analytics.dispatch.delivered" => {
            (EventLevel::Debug, "Analytics delivery acknowledged")
        }
        "product_os.analytics.dispatch.retry_scheduled" => {
            (EventLevel::Warn, "Analytics retry scheduled")
        }
        "product_os.analytics.dispatch.dead_lettered" => {
            (EventLevel::Error, "Analytics event dead-lettered")
        }
        "product_os.analytics.dispatch.lease_lost" => (EventLevel::Warn, "Analytics lease lost"),
        "product_os.analytics.dispatch.attempt_failed" => {
            (EventLevel::Warn, "Analytics delivery attempt failed")
        }
        "product_os.analytics.dispatch.storage_failed" => {
            (EventLevel::Error, "Analytics outbox operation failed")
        }
        _ => return None,
    };
    Some(EventPolicy::new(
        level,
        message,
        &[
            "operation",
            "reason",
            "outcome",
            "explanation",
            "duration_ms",
            "claimed",
            "delivered",
            "retried",
            "dead_letter",
            "lease_lost",
            "attempt_count",
            "retry_delay_ms",
            "destination_reason",
        ],
    ))
}

/// Destination analytics diagnostics excluding event payloads and provider messages.
pub fn product_os_analytics_default_policy(code: &str) -> Option<EventPolicy> {
    let (level, message) = match code {
        "product_os.analytics.destination.operation.completed" => (
            EventLevel::Info,
            "Analytics destination operation completed",
        ),
        "product_os.analytics.destination.operation.failed" => {
            (EventLevel::Error, "Analytics destination operation failed")
        }
        "product_os.analytics.destination.operation.rejected" => {
            (EventLevel::Warn, "Analytics destination operation rejected")
        }
        _ => return None,
    };
    Some(EventPolicy::new(
        level,
        message,
        &[
            "operation",
            "reason",
            "stage",
            "outcome",
            "explanation",
            "duration_ms",
            "status_class",
            "status",
            "issue_count",
        ],
    ))
}

/// Crawler outcomes and lifecycle state, without URL or page content.
pub fn product_os_crawler_default_policy(code: &str) -> Option<EventPolicy> {
    if code.starts_with("product_os.crawler.dispatch.") {
        let level = match code {
            "product_os.crawler.dispatch.returned" => EventLevel::Debug,
            "product_os.crawler.dispatch.degraded" => EventLevel::Warn,
            "product_os.crawler.dispatch.interrupted" => EventLevel::Info,
            _ => return None,
        };
        return Some(EventPolicy::new(
            level,
            "Crawler dispatch pass",
            &[
                "dispatch_id",
                "browser_count",
                "visited_count",
                "idle_count",
                "busy_count",
                "lock_timeout_count",
                "status_failed_count",
                "queue_decoded_count",
                "queue_empty_count",
                "queue_invalid_count",
                "queue_failed_count",
                "state_failed_count",
                "revisit_skipped_count",
                "requeue_returned_count",
                "requeue_failed_count",
                "selected_count",
                "submitted_count",
                "no_request_count",
                "duration_ms",
                "reason",
                "outcome",
                "explanation",
            ],
        ));
    }
    if code == "product_os.crawler.links.processed" {
        return Some(EventPolicy::new(
            EventLevel::Info,
            "Crawler link set processed",
            &[
                "link_count",
                "invalid_count",
                "out_of_scope_count",
                "revisit_skipped_count",
                "queue_returned_count",
                "failed_count",
                "duration_ms",
                "reason",
                "explanation",
                "outcome",
            ],
        ));
    }
    if code.starts_with("product_os.crawler.startup.") {
        let level = match code {
            "product_os.crawler.startup.progress" => EventLevel::Debug,
            "product_os.crawler.startup.returned" | "product_os.crawler.startup.interrupted" => {
                EventLevel::Info
            }
            "product_os.crawler.startup.degraded" => EventLevel::Warn,
            "product_os.crawler.startup.failed" | "product_os.crawler.startup.panicked" => {
                EventLevel::Error
            }
            _ => return None,
        };
        return Some(EventPolicy::new(
            level,
            "Crawler initialization outcome",
            &[
                "operation",
                "stage",
                "reason",
                "outcome",
                "explanation",
                "duration_ms",
                "discovery_complete",
                "browser_count",
                "browser_attempted",
                "browser_returned",
                "browser_failed",
                "browser_lock_timeouts",
                "browser_index",
                "timeout_ms",
                "cause_reason",
                "cause_explanation",
            ],
        ));
    }

    if code.starts_with("product_os.crawler.task.") {
        let level = match code {
            "product_os.crawler.task.submitted"
            | "product_os.crawler.task.started"
            | "product_os.crawler.task.returned" => EventLevel::Debug,
            "product_os.crawler.task.interrupted" => EventLevel::Info,
            "product_os.crawler.task.panicked" | "product_os.crawler.task.rejected" => {
                EventLevel::Error
            }
            _ => return None,
        };
        return Some(EventPolicy::new(
            level,
            "Crawler task lifecycle",
            &[
                "task_id",
                "dispatch_id",
                "parent_task_id",
                "operation",
                "stage",
                "reason",
                "explanation",
                "outcome",
                "duration_ms",
                "run_duration_ms",
            ],
        ));
    }

    if code.starts_with("product_os.crawler.actor_step.") {
        let level = match code {
            "product_os.crawler.actor_step.returned" => EventLevel::Debug,
            "product_os.crawler.actor_step.degraded" => EventLevel::Warn,
            "product_os.crawler.actor_step.interrupted" => EventLevel::Info,
            "product_os.crawler.actor_step.panicked" => EventLevel::Error,
            _ => return None,
        };
        return Some(EventPolicy::new(
            level,
            "Crawler actor step outcome",
            &[
                "operation",
                "stage",
                "reason",
                "explanation",
                "outcome",
                "duration_ms",
                "actor_index",
                "cause_reason",
                "cause_explanation",
            ],
        ));
    }

    if matches!(
        code,
        "product_os.crawler.state.returned" | "product_os.crawler.state.degraded"
    ) {
        return Some(EventPolicy::new(
            if code.ends_with(".degraded") {
                EventLevel::Warn
            } else {
                // State reads can occur once per discovered link.
                EventLevel::Trace
            },
            "Crawler state outcome",
            &[
                "operation",
                "stage",
                "reason",
                "explanation",
                "outcome",
                "duration_ms",
                "cause_reason",
                "cause_explanation",
                "cause_location",
            ],
        ));
    }

    let (level, message) = match code {
        "product_os.crawler.url.rejected" => (EventLevel::Warn, "Crawler URL rejected"),
        "product_os.crawler.operation.rejected" => (EventLevel::Warn, "Crawler operation rejected"),
        "product_os.crawler.operation.failed" => (EventLevel::Error, "Crawler operation failed"),
        "product_os.crawler.operation.degraded" => (EventLevel::Warn, "Crawler operation degraded"),
        "product_os.crawler.started" => (EventLevel::Info, "Crawler actor initialized"),
        "product_os.crawler.seed.received" => (EventLevel::Debug, "Crawler seed received"),
        "product_os.crawler.seed.accepted" => {
            (EventLevel::Info, "Crawler seed queue call accepted")
        }
        "product_os.crawler.seed.skipped" => (EventLevel::Debug, "Crawler seed skipped"),
        "product_os.crawler.seed.deferred" => (EventLevel::Debug, "Crawler seed deferred"),
        "product_os.crawler.seed.duplicate" => {
            (EventLevel::Debug, "Crawler seed already active or pending")
        }
        "product_os.crawler.seed.ignored" => (EventLevel::Debug, "Crawler seed ignored"),
        "product_os.crawler.links.discovered" => {
            (EventLevel::Debug, "Crawler candidate links extracted")
        }
        "product_os.crawler.download.completed" => {
            (EventLevel::Info, "Crawler download call completed")
        }
        _ => return None,
    };
    Some(EventPolicy::new(
        level,
        message,
        &[
            "operation",
            "stage",
            "reason",
            "explanation",
            "outcome",
            "link_count",
            "duration_ms",
            "cause_location",
        ],
    ))
}

/// Generic CRUD handler outcomes without route names or request data.
pub fn product_os_service_handler_default_policy(code: &str) -> Option<EventPolicy> {
    let (level, message) = match code {
        "product_os.service_handler.service.registered" => {
            return Some(EventPolicy::new(
                EventLevel::Info,
                "Service routes registered",
                &["operation", "stage", "reason", "outcome", "explanation"],
            ))
        }
        "product_os.service_handler.registration.rejected" => {
            return Some(EventPolicy::new(
                EventLevel::Warn,
                "Service registration rejected",
                &["operation", "stage", "reason", "outcome", "explanation"],
            ))
        }
        "product_os.service_handler.registration.failed" => {
            return Some(EventPolicy::new(
                EventLevel::Error,
                "Service route registration failed",
                &["operation", "stage", "reason", "outcome", "explanation"],
            ))
        }
        "product_os.service_handler.operation.completed" => {
            (EventLevel::Info, "CRUD handler completed")
        }
        "product_os.service_handler.operation.failed" => (EventLevel::Error, "CRUD handler failed"),
        "product_os.service_handler.operation.rejected" => {
            (EventLevel::Warn, "CRUD request rejected")
        }
        "product_os.service_handler.operation.degraded" => {
            (EventLevel::Warn, "CRUD response degraded")
        }
        "product_os.service_handler.operation.interrupted" => {
            (EventLevel::Info, "CRUD completion unobserved")
        }
        _ => return None,
    };
    Some(EventPolicy::new(
        level,
        message,
        &[
            "operation",
            "backend",
            "outcome",
            "stage",
            "reason",
            "explanation",
            "duration_ms",
            "status",
            "fetched_count",
            "skipped_count",
            "total_count",
            "affected_count",
        ],
    ))
}

/// IO runtime failures and best-effort configuration degradation.
pub fn product_os_io_uring_default_policy(code: &str) -> Option<EventPolicy> {
    match code {
        "product_os.io_uring.runtime.state" => Some(EventPolicy::new(
            EventLevel::Info,
            "IO runtime state",
            &["backend", "stage", "reason", "explanation", "outcome"],
        )),
        "product_os.io_uring.configuration.warning" => Some(EventPolicy::new(
            EventLevel::Warn,
            "IO runtime configuration degraded",
            &["backend", "operation", "reason", "explanation", "outcome"],
        )),
        "product_os.io_uring.worker.operation.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "IO runtime operation failed",
            &["backend", "stage", "reason", "explanation", "outcome"],
        )),
        _ => None,
    }
}

/// Print lifecycle policy distinguishes queued jobs from processor outcomes.
pub fn product_os_print_server_default_policy(code: &str) -> Option<EventPolicy> {
    const FIELDS: &[&str] = &[
        "reason",
        "explanation",
        "stage",
        "byte_count",
        "duration_ms",
        "job_id",
        "queue_ms",
    ];
    let (level, message) = match code {
        "product_os.print_server.discovery.failed" => {
            (EventLevel::Warn, "Printer discovery registration failed")
        }
        "product_os.print_server.request.received" => {
            return Some(EventPolicy::new(
                EventLevel::Debug,
                "IPP request received",
                &[],
            ))
        }
        "product_os.print_server.request.rejected" => (EventLevel::Warn, "IPP request rejected"),
        "product_os.print_server.request.failed" => (EventLevel::Error, "IPP request failed"),
        "product_os.print_server.printer.started" => {
            (EventLevel::Info, "Printer service accepting requests")
        }
        "product_os.print_server.printer.stopped" => (EventLevel::Info, "Printer service stopped"),
        "product_os.print_server.job.accepted" => (EventLevel::Info, "Print job queued"),
        "product_os.print_server.job.completed" => (EventLevel::Info, "Print processor completed"),
        "product_os.print_server.job.failed" => (EventLevel::Error, "Print processor failed"),
        "product_os.print_server.job.cancellation_requested" => {
            (EventLevel::Info, "Print job cancellation requested")
        }
        "product_os.print_server.job.cancelled" => {
            (EventLevel::Info, "Print processor cancellation completed")
        }
        "product_os.print_server.job.cancellation_failed" => {
            (EventLevel::Error, "Print job cancellation failed")
        }
        _ => return None,
    };
    Some(EventPolicy::new(level, message, FIELDS))
}

/// Default command-control policy retaining reviewed authentication and operation causes.
pub fn product_os_command_control_default_policy(code: &str) -> Option<EventPolicy> {
    const AUTH: &[&str] = &["reason", "explanation"];
    const OPERATION: &[&str] = &[
        "operation",
        "outcome",
        "reason",
        "explanation",
        "stage",
        "status",
        "duration_ms",
        "discovered_count",
        "skipped_count",
        "error_count",
    ];
    const REGISTRY: &[&str] = &["operation", "reason", "explanation", "stage"];
    match code {
        "product_os.command_control.authentication.allowed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Command-control authentication allowed",
            AUTH,
        )),
        "product_os.command_control.authentication.denied" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Command-control authentication denied",
            AUTH,
        )),
        "product_os.command_control.operation.completed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Command-control operation completed",
            OPERATION,
        )),
        "product_os.command_control.operation.rejected" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Command-control operation rejected",
            OPERATION,
        )),
        "product_os.command_control.operation.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "Command-control operation failed",
            OPERATION,
        )),
        "product_os.command_control.operation.degraded" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Command-control operation completed with partial results",
            OPERATION,
        )),
        "product_os.command_control.registry.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "Command-control registry operation failed",
            REGISTRY,
        )),
        "product_os.command_control.registry.missing" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Command-control registry entry absent",
            REGISTRY,
        )),
        _ => None,
    }
}

/// Stored-diagnostic summaries contain references and safe counts only.
pub fn product_os_diagnostics_default_policy(code: &str) -> Option<EventPolicy> {
    match code {
        "product_os.diagnostics.exception.accepted" => Some(EventPolicy::new(
            EventLevel::Info,
            "Sanitized diagnostic stored",
            &[
                "report_id",
                "level",
                "source",
                "cause_count",
                "frame_count",
                "fingerprint",
            ],
        )),
        _ => None,
    }
}

/// Baseline MCP policies with reviewed operation and negotiation details.
pub fn product_os_mcp_default_policy(code: &str) -> Option<EventPolicy> {
    const FIELDS: &[&str] = &[
        "operation",
        "outcome",
        "reason",
        "explanation",
        "stage",
        "duration_ms",
    ];
    match code {
        "product_os.mcp.operation.completed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "MCP operation completed",
            FIELDS,
        )),
        "product_os.mcp.operation.rejected" => Some(EventPolicy::new(
            EventLevel::Warn,
            "MCP operation rejected",
            FIELDS,
        )),
        "product_os.mcp.operation.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "MCP operation failed",
            FIELDS,
        )),
        "product_os.mcp.operation.interrupted" => Some(EventPolicy::new(
            EventLevel::Info,
            "MCP operation interrupted",
            FIELDS,
        )),
        "product_os.mcp.protocol.fallback" => Some(EventPolicy::new(
            EventLevel::Warn,
            "MCP protocol fallback selected",
            FIELDS,
        )),
        "product_os.mcp.transport.initialization_missing" => Some(EventPolicy::new(
            EventLevel::Warn,
            "MCP input closed before initialization",
            &[
                "frames_processed",
                "reason",
                "explanation",
                "stage",
                "outcome",
            ],
        )),
        _ => None,
    }
}

/// Baseline JSON-RPC transport policies preserving stage and reviewed causes.
pub fn product_os_jsonrpc_default_policy(code: &str) -> Option<EventPolicy> {
    const FIELDS: &[&str] = &[
        "operation",
        "outcome",
        "reason",
        "explanation",
        "stage",
        "duration_ms",
        "framing",
    ];
    match code {
        "product_os.jsonrpc.client.completed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "JSON-RPC client action completed",
            FIELDS,
        )),
        "product_os.jsonrpc.request.completed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "JSON-RPC operation completed",
            FIELDS,
        )),
        "product_os.jsonrpc.request.rejected" => Some(EventPolicy::new(
            EventLevel::Warn,
            "JSON-RPC operation rejected",
            FIELDS,
        )),
        "product_os.jsonrpc.operation.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "JSON-RPC operation failed",
            FIELDS,
        )),
        "product_os.jsonrpc.transport.lifecycle" => Some(EventPolicy::new(
            EventLevel::Info,
            "JSON-RPC lifecycle transition requested",
            FIELDS,
        )),
        "product_os.jsonrpc.transport.eof" => Some(EventPolicy::new(
            EventLevel::Info,
            "JSON-RPC input closed",
            &[
                "frames_processed",
                "reason",
                "explanation",
                "stage",
                "outcome",
            ],
        )),
        _ => None,
    }
}
