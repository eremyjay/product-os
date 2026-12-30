//! Baseline policies for scheduler, daemon, relay and CLI observations.
use super::*;

/// Default policy for Patchwork coordination and MCP tool operations.
pub fn product_os_patchwork_default_policy(code: &str) -> Option<EventPolicy> {
    const FIELDS: &[&str] = &["operation", "duration_ms", "outcome_uncertain"];
    let (level, message) = match code {
        "product_os.patchwork.operation.completed"
        | "product_os.patchwork_mcp.operation.completed" => {
            (EventLevel::Debug, "Coordination operation returned")
        }
        "product_os.patchwork.operation.failed" | "product_os.patchwork_mcp.operation.failed" => {
            (EventLevel::Warn, "Coordination operation failed")
        }
        _ => return None,
    };
    Some(EventPolicy::new(level, message, FIELDS))
}

/// Default policy for version-control coordination observations.
pub fn product_os_vcs_client_default_policy(code: &str) -> Option<EventPolicy> {
    const FIELDS: &[&str] = &["operation", "duration_ms", "exit_code"];
    let (level, message) = match code {
        "product_os.vcs_client.operation.completed" => {
            (EventLevel::Debug, "Version-control operation returned")
        }
        "product_os.vcs_client.operation.failed" => {
            (EventLevel::Warn, "Version-control operation failed")
        }
        _ => return None,
    };
    Some(EventPolicy::new(level, message, FIELDS))
}

/// Default policy for host-observed compute operations.
pub fn product_os_compute_default_policy(code: &str) -> Option<EventPolicy> {
    const FIELDS: &[&str] = &["backend", "operation", "duration_ms"];
    let (level, message) = match code {
        "product_os.compute.operation.completed" => {
            (EventLevel::Debug, "Compute operation returned")
        }
        "product_os.compute.operation.failed" => (EventLevel::Warn, "Compute operation failed"),
        _ => return None,
    };
    Some(EventPolicy::new(level, message, FIELDS))
}

/// Default policy for service and feature registry observations.
pub fn product_os_capabilities_default_policy(code: &str) -> Option<EventPolicy> {
    const FIELDS: &[&str] = &["kind", "stage", "duration_ms", "explanation"];
    let (level, message) = match code {
        "product_os.capabilities.registration.completed" => {
            (EventLevel::Debug, "Registry registration returned")
        }
        "product_os.capabilities.registration.degraded" => {
            (EventLevel::Warn, "Registry initialization failed")
        }
        "product_os.capabilities.registration.failed" => {
            (EventLevel::Error, "Registry registration failed")
        }
        "product_os.capabilities.registration.interrupted" => {
            (EventLevel::Warn, "Registry registration interrupted")
        }
        _ => return None,
    };
    Some(EventPolicy::new(level, message, FIELDS))
}

/// Default policy for voice setup and synthesis observations.
pub fn product_os_voice_default_policy(code: &str) -> Option<EventPolicy> {
    const FIELDS: &[&str] = &["engine", "operation", "duration_ms", "byte_count", "reason"];
    let (level, message) = match code {
        "product_os.voice.operation.completed" => (EventLevel::Debug, "Voice operation returned"),
        "product_os.voice.operation.failed" => (EventLevel::Warn, "Voice operation failed"),
        _ => return None,
    };
    Some(EventPolicy::new(level, message, FIELDS))
}

/// Default policy for mailbox ingestion and delivery observations.
pub fn product_os_messaging_default_policy(code: &str) -> Option<EventPolicy> {
    const FIELDS: &[&str] = &["kind", "stage", "reason", "duration_ms", "attempt"];
    let (level, message) = match code {
        "product_os.messaging.mailbox.completed" => {
            (EventLevel::Debug, "Mailbox operation returned")
        }
        "product_os.messaging.mailbox.failed" => (EventLevel::Warn, "Mailbox operation failed"),
        _ => return None,
    };
    Some(EventPolicy::new(level, message, FIELDS))
}

/// Resolve operational event policies for daemon, jobs, relay and Code Fixer.
pub fn product_os_operations_default_policy(code: &str) -> Option<EventPolicy> {
    const STORE: &[&str] = &[
        "operation",
        "stage",
        "reason",
        "explanation",
        "outcome",
        "confirmed_steps",
        "skipped_count",
        "duration_ms",
        "cause_reason",
    ];
    const SERVER: &[&str] = &[
        "stage",
        "transport",
        "reason",
        "explanation",
        "outcome",
        "drain",
        "duration_ms",
        "cause_reason",
    ];
    const JOBS: &[&str] = &[
        "operation",
        "stage",
        "reason",
        "explanation",
        "outcome",
        "duration_ms",
        "dispatch_returned",
        "run_saved",
        "lease_claimed",
        "lease_released",
        "retry_enqueued",
        "cause_reason",
        "prior_cause",
    ];
    const RELAY: &[&str] = &[
        "outcome",
        "stage",
        "reason",
        "explanation",
        "connection_id",
        "byte_count",
    ];
    const FIXER: &[&str] = &[
        "reason",
        "explanation",
        "stage",
        "outcome",
        "cause_reason",
        "checker",
        "finding_count",
        "duration_ms",
        "source",
    ];
    const CLIENT: &[&str] = &[
        "method",
        "stage",
        "reason",
        "duration_ms",
        "status",
        "request_bytes",
        "response_bytes",
    ];
    let (level, message, fields): (_, _, &'static [&'static str]) = match code {
        "product_os.daemon.store.failed" => (EventLevel::Error, "Daemon job store failed", STORE),
        "product_os.daemon.store.rejected" => (EventLevel::Debug, "Daemon job not found", STORE),
        "product_os.daemon.store.degraded" => {
            (EventLevel::Warn, "Daemon job store skipped records", STORE)
        }
        "product_os.daemon.store.interrupted" => {
            (EventLevel::Warn, "Daemon job store interrupted", STORE)
        }
        "product_os.daemon.store.panicked" => {
            (EventLevel::Error, "Daemon job store unwound", STORE)
        }
        "product_os.daemon.server.ready" => (EventLevel::Info, "Daemon server ready", SERVER),
        "product_os.daemon.server.stopped" => (EventLevel::Info, "Daemon server stopped", SERVER),
        "product_os.daemon.server.failed" => {
            (EventLevel::Error, "Daemon server stage failed", SERVER)
        }
        "product_os.daemon.server.degraded" => {
            (EventLevel::Warn, "Daemon shutdown degraded", SERVER)
        }
        "product_os.daemon.server.interrupted" => {
            (EventLevel::Warn, "Daemon server interrupted", SERVER)
        }
        "product_os.daemon.server.panicked" => (EventLevel::Error, "Daemon server unwound", SERVER),
        "product_os.daemon.server.connection_failed" => {
            (EventLevel::Warn, "Daemon connection failed", SERVER)
        }
        "product_os.daemon.server.rejected" => {
            (EventLevel::Debug, "Daemon request rejected", SERVER)
        }
        "product_os.jobs.operation.completed" => {
            (EventLevel::Debug, "Scheduler operation completed", JOBS)
        }
        "product_os.jobs.operation.failed" => {
            (EventLevel::Error, "Scheduler operation failed", JOBS)
        }
        "product_os.jobs.operation.panicked" => {
            (EventLevel::Error, "Scheduler operation unwound", JOBS)
        }
        "product_os.jobs.operation.interrupted" => {
            (EventLevel::Warn, "Scheduler operation interrupted", JOBS)
        }
        "product_os.relay.gateway.observed" => {
            (EventLevel::Trace, "Relay gateway stage observed", RELAY)
        }
        "product_os.relay.gateway.completed" => {
            (EventLevel::Debug, "Relay gateway operation returned", RELAY)
        }
        "product_os.relay.gateway.rejected" => {
            (EventLevel::Warn, "Relay gateway request rejected", RELAY)
        }
        "product_os.relay.gateway.failed" => {
            (EventLevel::Error, "Relay gateway operation failed", RELAY)
        }
        "product_os.relay.gateway.timed_out" => {
            (EventLevel::Warn, "Relay gateway wait expired", RELAY)
        }
        "product_os.relay_client.execution.returned" => (
            EventLevel::Debug,
            "Native request executor returned",
            CLIENT,
        ),
        "product_os.relay_client.execution.failed" => {
            (EventLevel::Warn, "Native request executor failed", CLIENT)
        }
        "product_os.relay_client.execution.interrupted" => (
            EventLevel::Warn,
            "Native request executor interrupted",
            CLIENT,
        ),
        "product_os.vm.operation.started" => (
            EventLevel::Debug,
            "Mission operation requested",
            &["operation", "stage", "duration_ms"],
        ),
        "product_os.vm.operation.returned" => (
            EventLevel::Info,
            "Mission operation returned",
            &["operation", "stage", "duration_ms"],
        ),
        "product_os.vm.operation.failed" => (
            EventLevel::Error,
            "Mission operation failed",
            &["operation", "stage", "duration_ms"],
        ),
        "product_os.vm.operation.interrupted" => (
            EventLevel::Warn,
            "Mission operation interrupted",
            &["operation", "stage", "duration_ms"],
        ),
        "product_os.code_fixer.cache.lookup" => {
            (EventLevel::Debug, "Checker cache lookup returned", FIXER)
        }
        "product_os.code_fixer.cache.write" => {
            (EventLevel::Debug, "Checker cache write returned", FIXER)
        }
        "product_os.code_fixer.checker.finished" => {
            (EventLevel::Debug, "Checker execution returned", FIXER)
        }
        "product_os.code_fixer.process.finished" => {
            (EventLevel::Debug, "Process execution returned", FIXER)
        }
        "product_os.code_fixer.report.write" => {
            (EventLevel::Debug, "Report output returned", FIXER)
        }
        "product_os.code_fixer.baseline.finished" => {
            (EventLevel::Debug, "Baseline operation returned", FIXER)
        }
        "product_os.code_fixer.watch.lifecycle" => {
            (EventLevel::Info, "File watcher lifecycle changed", FIXER)
        }
        "product_os.code_fixer.operation.failed" => {
            (EventLevel::Warn, "Code Fixer operation failed", FIXER)
        }
        _ => return None,
    };
    Some(EventPolicy::new(level, message, fields))
}
