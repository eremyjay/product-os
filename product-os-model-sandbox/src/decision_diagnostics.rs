//! Reviewed policy decision details; never retains requested targets or rules.
use crate::{events, state::AuditCategory};
use product_os_log_trace::{Event, EventField, Explanation, FieldValue, LogTrace};

pub(crate) fn prompt_failure_reason(error: &crate::error::SandboxError) -> &'static str {
    use crate::error::SandboxError;
    use std::io::ErrorKind;
    match error {
        SandboxError::Io(error) => match error.kind() {
            ErrorKind::PermissionDenied => "prompt_permission_denied",
            ErrorKind::NotConnected | ErrorKind::NotFound => "prompt_unavailable",
            ErrorKind::BrokenPipe | ErrorKind::UnexpectedEof => "prompt_input_closed",
            ErrorKind::TimedOut => "prompt_timeout",
            ErrorKind::Interrupted => "prompt_interrupted",
            _ => "prompt_io_failed",
        },
        SandboxError::Cancelled => "prompt_cancelled",
        SandboxError::Policy(_) => "prompt_policy_failed",
        _ => "prompt_failed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SandboxError;

    #[test]
    fn prompt_backend_failures_keep_typed_categories() {
        for (kind, expected) in [
            (
                std::io::ErrorKind::PermissionDenied,
                "prompt_permission_denied",
            ),
            (std::io::ErrorKind::NotFound, "prompt_unavailable"),
            (std::io::ErrorKind::BrokenPipe, "prompt_input_closed"),
            (std::io::ErrorKind::TimedOut, "prompt_timeout"),
            (std::io::ErrorKind::Interrupted, "prompt_interrupted"),
            (std::io::ErrorKind::Other, "prompt_io_failed"),
        ] {
            let error = SandboxError::Io(std::io::Error::new(kind, "PRIVATE_PAYLOAD"));
            assert_eq!(prompt_failure_reason(&error), expected);
        }
        assert_eq!(
            prompt_failure_reason(&SandboxError::Cancelled),
            "prompt_cancelled"
        );
        assert_eq!(
            prompt_failure_reason(&SandboxError::Policy("PRIVATE_PAYLOAD".into())),
            "prompt_policy_failed"
        );
    }
}

pub(crate) fn emit(log: &LogTrace, category: AuditCategory, source: &str, reason: &'static str) {
    let category = match category {
        AuditCategory::Command => "command",
        AuditCategory::FileRead => "file_read",
        AuditCategory::FileWrite => "file_write",
        AuditCategory::FileExecute => "file_execute",
        AuditCategory::NetworkConnect => "network_connect",
        AuditCategory::NetworkListen => "network_listen",
        AuditCategory::EnvironmentRead => "environment_read",
        AuditCategory::SignalSend => "signal_send",
        AuditCategory::SyscallInvoke => "syscall_invoke",
        AuditCategory::DeviceAccess => "device_access",
        AuditCategory::IpcAccess => "ipc_access",
        AuditCategory::DnsResolve => "dns_resolve",
        AuditCategory::ClipboardRead => "clipboard_read",
        AuditCategory::ClipboardWrite => "clipboard_write",
        AuditCategory::RuntimeInvoke => "runtime_invoke",
    };
    let source = match source {
        "command_rules" => "command_rules",
        "resolved_command" => "resolved_command",
        "permissions" => "permissions",
        "permissions.network" => "permissions.network",
        "filesystem.deny" => "filesystem.deny",
        "filesystem.allow" => "filesystem.allow",
        "network.hosts.deny" => "network.hosts.deny",
        "network.hosts.allow" => "network.hosts.allow",
        "network.ip_addresses.deny" => "network.ip_addresses.deny",
        "network.ip_addresses.allow" => "network.ip_addresses.allow",
        "network.tcp_ports.deny" => "network.tcp_ports.deny",
        "network.udp_ports.deny" => "network.udp_ports.deny",
        "filesystem" => "filesystem",
        "network" => "network",
        _ => "other",
    };
    let (descriptor, outcome, explanation) = match reason {
        "rule_allowed" => (
            &events::POLICY_ALLOWED,
            "allowed",
            "Command policy allowed this request. No child execution or successful effect is established by the decision.",
        ),
        "prompt_allowed" => (
            &events::POLICY_ALLOWED,
            "allowed",
            "The command permission resolver allowed this request. The decision may come from a cache; this does not establish a new user interaction or completed execution.",
        ),
        "acl_prompt_allowed" => (
            &events::POLICY_ALLOWED,
            "allowed",
            "The access permission resolver approved an otherwise denied ACL request. This may be a cached approval. The OS can still deny the actual operation; no resource access is established.",
        ),
        "acl_allowed" => (
            &events::POLICY_ALLOWED,
            "allowed",
            "Applicable software ACL checks allowed this request. This does not establish successful access or kernel enforcement. Network checks use available host/IP/port components and do not resolve hostnames to enforce IP rules.",
        ),
        "network_unparsed_allowed" => (
            &events::POLICY_DEGRADED,
            "allowed",
            "The target was not parsed into network components. Existing policy used the raw target for host matching and skipped component-specific IP/port checks. The request was allowed; no connection or kernel enforcement is established.",
        ),
        "resolved_rule_denied" => (
            &events::POLICY_DENIED,
            "denied",
            "An explicit deny rule matched a resolved executable candidate. That deny takes precedence over an allow for the caller-supplied command alias; execution did not start through this path.",
        ),
        "rule_denied" => (
            &events::POLICY_DENIED,
            "denied",
            "Command rule evaluation denied this request. Inspect allow/deny rules and the default policy; command arguments are excluded.",
        ),
        "prompt_denied" => (
            &events::POLICY_DENIED,
            "denied",
            "The command permission resolver denied this request. The decision may be cached; no new interactive denial is inferred.",
        ),
        "acl_prompt_denied" => (
            &events::POLICY_DENIED,
            "denied",
            "The access permission resolver denied the ACL request. This may be a cached decision; inspect the rule source and prompt policy without recording private targets.",
        ),
        "acl_denied" => (
            &events::POLICY_DENIED,
            "denied",
            "The software ACL rejected the request at the indicated rule source. Check the category's permission toggle, deny entries or allowlist as applicable; targets and rule contents are excluded.",
        ),
        "prompt_permission_denied"
        | "prompt_unavailable"
        | "prompt_input_closed"
        | "prompt_timeout"
        | "prompt_interrupted"
        | "prompt_io_failed"
        | "prompt_cancelled"
        | "prompt_policy_failed"
        | "prompt_failed" => (
            &events::POLICY_FAILED,
            "failed",
            "The permission resolver returned an error before a decision was available. Inspect the reason for input, availability, permission or policy failures. The original error is returned and raw backend text is excluded.",
        ),
        _ => (
            &events::POLICY_FAILED,
            "failed",
            "The policy observer received an unclassified decision category. Inspect the producer's decision mapping; private inputs are excluded.",
        ),
    };
    let fields = [
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(Explanation::from_reviewed(explanation).unwrap()),
        ),
        EventField::new("stage", FieldValue::Code("policy_decision")),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new("category", FieldValue::Code(category)),
        EventField::new("rule_source", FieldValue::Code(source)),
    ];
    let _ = log.emit(&Event::new(descriptor, &fields));
}
