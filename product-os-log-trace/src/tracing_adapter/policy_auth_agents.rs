//! Authentication and agent event policies.
use super::*;

/// Policies for the shared authentication producer; identities and credentials are excluded.
pub fn product_os_authentication_default_policy(code: &str) -> Option<EventPolicy> {
    let (level, message, fields): (_, _, &'static [&'static str]) = match code {
        "product_os.authentication.operation.returned" => (
            EventLevel::Debug,
            "Authentication operation returned",
            &["operation", "reason", "explanation", "duration_ms"],
        ),
        "product_os.authentication.operation.interrupted" => (
            EventLevel::Info,
            "Authentication operation interrupted",
            &["operation", "reason", "explanation", "duration_ms"],
        ),
        "product_os.authentication.write.returned" => (
            EventLevel::Info,
            "Authentication write returned",
            &[
                "operation",
                "reason",
                "explanation",
                "rows_affected",
                "duration_ms",
            ],
        ),
        "product_os.authentication.operation.rejected" => (
            EventLevel::Warn,
            "Authentication operation rejected",
            &["operation", "reason", "explanation"],
        ),
        "product_os.authentication.operation.completed" => (
            EventLevel::Info,
            "Authentication operation completed",
            &["operation", "outcome", "reason", "explanation"],
        ),
        "product_os.authentication.operation.failed" => (
            EventLevel::Error,
            "Authentication operation failed",
            &[
                "operation",
                "reason",
                "explanation",
                "stage",
                "status",
                "cause_reason",
                "cause_explanation",
            ],
        ),
        "product_os.authentication.configuration.warning" => (
            EventLevel::Warn,
            "Authentication configuration warning",
            &["operation", "reason", "explanation"],
        ),
        _ => return None,
    };
    Some(EventPolicy::new(level, message, fields))
}

/// Shared sandbox policy for standalone and agent-host consumers.
pub fn product_os_model_sandbox_default_policy(code: &str) -> Option<EventPolicy> {
    const DETAIL_FIELDS: &[&str] = &["reason", "explanation", "stage", "outcome"];
    const EXECUTION_FIELDS: &[&str] = &[
        "succeeded",
        "duration_ms",
        "reason",
        "explanation",
        "stage",
        "outcome",
    ];
    const RESTRICTION_FIELDS: &[&str] =
        &["restriction", "reason", "explanation", "stage", "outcome"];
    const CAPABILITY_FIELDS: &[&str] = &[
        "seccomp_available",
        "landlock_available",
        "reason",
        "explanation",
        "stage",
        "outcome",
    ];

    const FAILURE_FIELDS: &[&str] = &[
        "operation",
        "reason",
        "explanation",
        "stage",
        "outcome",
        "duration_ms",
        "deadline_ms",
        "cause_reason",
        "stdout_bytes",
        "stderr_bytes",
    ];
    const DECISION_FIELDS: &[&str] = &[
        "reason",
        "explanation",
        "stage",
        "outcome",
        "category",
        "rule_source",
    ];
    match code {
        "product_os.model_sandbox.policy.degraded" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Sandbox policy allowed request with incomplete checks",
            DECISION_FIELDS,
        )),
        "product_os.model_sandbox.policy.allowed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Sandbox policy allowed request",
            DECISION_FIELDS,
        )),
        "product_os.model_sandbox.policy.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "Sandbox policy resolution failed",
            DECISION_FIELDS,
        )),
        "product_os.model_sandbox.execution.pty_timeout" => Some(EventPolicy::new(
            EventLevel::Error,
            "Sandbox PTY deadline reached",
            FAILURE_FIELDS,
        )),
        "product_os.model_sandbox.gateway.stream.completed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Sandbox gateway stream completed",
            &[
                "reason",
                "explanation",
                "stage",
                "outcome",
                "chunks",
                "bytes",
            ],
        )),
        "product_os.model_sandbox.gateway.stream.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "Sandbox gateway stream failed",
            &[
                "reason",
                "explanation",
                "stage",
                "outcome",
                "chunks",
                "bytes",
            ],
        )),
        "product_os.model_sandbox.gateway.stream.interrupted" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Sandbox gateway stream interrupted",
            &[
                "reason",
                "explanation",
                "stage",
                "outcome",
                "chunks",
                "bytes",
            ],
        )),
        "product_os.model_sandbox.execution.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "Sandbox process helper failed",
            FAILURE_FIELDS,
        )),
        "product_os.model_sandbox.execution.cancelled" => Some(EventPolicy::new(
            EventLevel::Info,
            "Sandbox process helper cancelled",
            FAILURE_FIELDS,
        )),
        "product_os.model_sandbox.configuration.permission_conflict" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Sandbox permissions conflict",
            DETAIL_FIELDS,
        )),
        "product_os.model_sandbox.execution.completed" => Some(EventPolicy::new(
            EventLevel::Info,
            "Sandboxed process completed",
            EXECUTION_FIELDS,
        )),
        "product_os.model_sandbox.policy.denied" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Sandbox policy denied request",
            DECISION_FIELDS,
        )),
        "product_os.model_sandbox.audit.write_failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "Sandbox audit record could not be persisted",
            DETAIL_FIELDS,
        )),
        "product_os.model_sandbox.os_restriction.unavailable" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Configured sandbox restriction is not enforced by the operating system",
            RESTRICTION_FIELDS,
        )),
        "product_os.model_sandbox.linux.capabilities.detected" => Some(EventPolicy::new(
            EventLevel::Info,
            "Linux sandbox capabilities detected",
            CAPABILITY_FIELDS,
        )),
        "product_os.model_sandbox.gateway.started" => Some(EventPolicy::new(
            EventLevel::Info,
            "Model sandbox gateway startup requested",
            DETAIL_FIELDS,
        )),
        "product_os.model_sandbox.gateway.proxy_failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "Model sandbox gateway request failed",
            DETAIL_FIELDS,
        )),
        "product_os.model_sandbox.configuration.discovered" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Sandbox configuration discovered",
            DETAIL_FIELDS,
        )),
        "product_os.model_sandbox.shell.completed" => Some(EventPolicy::new(
            EventLevel::Info,
            "Sandboxed shell completed",
            DETAIL_FIELDS,
        )),
        "product_os.model_sandbox.execution.unsuccessful" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Sandbox child exited unsuccessfully",
            EXECUTION_FIELDS,
        )),
        "product_os.model_sandbox.shell.unsuccessful" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Sandbox shell exited unsuccessfully",
            DETAIL_FIELDS,
        )),
        _ => None,
    }
}

/// Shared policy for agent durable-write and acknowledgement failure observations.
pub fn product_os_agent_persistence_default_policy(code: &str) -> Option<EventPolicy> {
    const FIELDS: &[&str] = &[
        "reason",
        "explanation",
        "stage",
        "outcome",
        "item_count",
        "duration_ms",
    ];
    const INBOX_FIELDS: &[&str] = &[
        "reason",
        "explanation",
        "stage",
        "outcome",
        "item_count",
        "duration_ms",
        "newly_delivered_count",
        "previously_delivered_count",
    ];
    const INBOX_BATCH_FIELDS: &[&str] = &[
        "reason",
        "explanation",
        "stage",
        "outcome",
        "received_count",
        "invalid_count",
        "duplicate_count",
        "newly_delivered_count",
        "previously_delivered_count",
        "acknowledgement_count",
        "checkpoint_status",
        "acknowledgement_status",
        "cleanup_status",
        "duration_ms",
    ];
    if matches!(
        code,
        "product_os.agents.runner.inbox.batch_returned"
            | "product_os.agents.runner.inbox.batch_incomplete"
    ) {
        let (level, message) = if code.ends_with("batch_returned") {
            (EventLevel::Trace, "Durable inbox batch processed")
        } else {
            (EventLevel::Warn, "Durable inbox batch incomplete")
        };
        return Some(EventPolicy::new(level, message, INBOX_BATCH_FIELDS));
    }
    if matches!(
        code,
        "product_os.agents.runner.inbox.acknowledgement_failed"
            | "product_os.agents.runner.inbox.read_failed"
    ) {
        let message = if code.ends_with("read_failed") {
            "Durable inbox read failed"
        } else {
            "Durable inbox acknowledgement unconfirmed"
        };
        return Some(EventPolicy::new(EventLevel::Error, message, INBOX_FIELDS));
    }
    let (level, message) = match code {
        "product_os.agents.runner.command_log.append_failed" => {
            (EventLevel::Warn, "Command record append unconfirmed")
        }
        "product_os.agents.runner.transcript.checkpoint_failed" => {
            (EventLevel::Error, "Transcript checkpoint unconfirmed")
        }
        "product_os.agents.runner.task_list.read_failed"
        | "product_os.agents.runner.task_list.write_failed"
        | "product_os.agents.runner.directive.persistence_failed" => {
            (EventLevel::Warn, "Agent runner artifact persistence failed")
        }
        "product_os.agents.runner.prompt_content.persistence_failed" => (
            EventLevel::Error,
            "Typed prompt content persistence unconfirmed",
        ),
        _ => return None,
    };
    Some(EventPolicy::new(level, message, FIELDS))
}

/// Shared policy for the complete Agents event catalog.
pub fn product_os_agent_default_policy(code: &str) -> Option<EventPolicy> {
    const RUN_TRACE_FIELDS: &[&str] = &[
        "reason",
        "explanation",
        "stage",
        "outcome",
        "turn_id",
        "model_iteration",
        "inner_step",
        "request_step",
        "attempt",
        "max_attempts",
        "max_retries",
        "delay_ms",
        "status",
        "not_started_count",
        "no_effect_count",
        "confirmed_effect_count",
        "unknown_count",
    ];
    let run_trace_policy = match code {
        "product_os.agents.runner.model_step.started" => {
            Some((EventLevel::Debug, "Model step started"))
        }
        "product_os.agents.runner.model_step.completed" => {
            Some((EventLevel::Debug, "Model step returned"))
        }
        "product_os.agents.runner.provider.retry_scheduled" => {
            Some((EventLevel::Warn, "Provider retry scheduled"))
        }
        "product_os.agents.runner.tool_adapter.retry_started" => {
            Some((EventLevel::Warn, "Tool adapter retry started"))
        }
        "product_os.agents.runner.tool_call.recovered" => {
            Some((EventLevel::Warn, "Interrupted tool calls reconciled"))
        }
        "product_os.agents.runner.turn.failed" => Some((EventLevel::Error, "Agent turn failed")),
        _ => None,
    };
    if let Some((level, message)) = run_trace_policy {
        return Some(EventPolicy::new(level, message, RUN_TRACE_FIELDS));
    }
    if let Some(policy) = product_os_agent_persistence_default_policy(code) {
        return Some(policy);
    }
    const TOWER_FIELDS: &[&str] = &[
        "reason",
        "explanation",
        "stage",
        "outcome",
        "event_count",
        "acknowledged_count",
        "duration_ms",
    ];
    const DETAIL_FIELDS: &[&str] = &["reason", "explanation", "stage", "outcome"];
    const SELECTION_PHASE_REASON: &[&str] = &["phase", "reason", "explanation", "stage", "outcome"];
    const RUNNER_OPERATION: &[&str] = &["operation", "reason", "explanation", "stage", "outcome"];
    const TASK_COUNT: &[&str] = &["task_count", "reason", "explanation", "stage", "outcome"];
    const PLUGIN_FAILURE_COUNT: &[&str] =
        &["failure_count", "reason", "explanation", "stage", "outcome"];
    const SKIPPED_SKILL_COUNT: &[&str] = &["count", "reason", "explanation", "stage", "outcome"];
    match code {
        "product_os.agents.control_tower.publish.completed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Control Tower acknowledged trace envelopes",
            TOWER_FIELDS,
        )),
        "product_os.agents.control_tower.publish.incomplete" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Control Tower did not acknowledge all trace envelopes",
            TOWER_FIELDS,
        )),
        "product_os.agents.runner.iteration.planning_disabled" => Some(EventPolicy::new(
            EventLevel::Info,
            "Configured planner fallback selected",
            SELECTION_PHASE_REASON,
        )),
        "product_os.agents.runner.resume.capabilities_changed" => Some(EventPolicy::new(
            EventLevel::Info,
            "Agent capabilities changed since the session checkpoint",
            DETAIL_FIELDS,
        )),
        "product_os.agents.runner.resume.backend_changed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Agent model backend changed since the session checkpoint",
            DETAIL_FIELDS,
        )),
        "product_os.agents.runner.transcript.legacy_compaction_skipped" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Legacy transcript compaction was skipped",
            DETAIL_FIELDS,
        )),
        "product_os.agents.runner.selection.degraded" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Agent capability selection degraded",
            &[
                "phase",
                "reason",
                "explanation",
                "stage",
                "outcome",
                "cause_reason",
                "cause_explanation",
                "duration_ms",
                "skipped_source_count",
            ],
        )),
        "product_os.agents.runner.iteration.degraded" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Agent iteration reported a fallback or configured limit",
            SELECTION_PHASE_REASON,
        )),
        "product_os.agents.runner.persistence.degraded" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Agent runner persistence or summary operation degraded",
            RUNNER_OPERATION,
        )),
        "product_os.agents.runner.task_board.hydrated" => Some(EventPolicy::new(
            EventLevel::Info,
            "Agent task board was hydrated",
            TASK_COUNT,
        )),
        "product_os.agents.runner.task_board.legacy_path_loaded" => Some(EventPolicy::new(
            EventLevel::Info,
            "A legacy task-list file was read",
            DETAIL_FIELDS,
        )),
        "product_os.agents.session.transcript.record_skipped" => Some(EventPolicy::new(
            EventLevel::Warn,
            "A session transcript record was skipped",
            DETAIL_FIELDS,
        )),
        "product_os.agents.mcp.read_only_call.retrying" => Some(EventPolicy::new(
            EventLevel::Warn,
            "A read-only MCP retry was planned after a transport failure",
            DETAIL_FIELDS,
        )),
        "product_os.agents.plugin.quarantined" => Some(EventPolicy::new(
            EventLevel::Warn,
            "An agent plugin was quarantined after repeated runtime failures",
            PLUGIN_FAILURE_COUNT,
        )),
        "product_os.agents.discovery.skills_skipped" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Invalid skill manifests were skipped during workspace discovery",
            SKIPPED_SKILL_COUNT,
        )),
        _ => None,
    }
}
