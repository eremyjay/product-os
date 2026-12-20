//! Governance: policy, audit, rate limits, and redaction hooks.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{ProductOSMcpError, Result};
use crate::registry::McpRequestContext;

/// Risk classification for tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ToolRiskClass {
    /// Read-only, no side effects.
    ReadOnly,
    /// Idempotent mutation.
    Idempotent,
    /// Mutating operation.
    Mutating,
    /// Destructive or irreversible.
    Destructive,
    /// Requires human approval.
    ApprovalRequired,
    /// Default / unknown.
    #[default]
    Unknown,
}

/// Policy decision for a capability invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDecision {
    /// Allowed.
    Allow,
    /// Hidden from discovery and denied at call time.
    Deny(String),
    /// Requires approval before execution.
    ApprovalRequired(String),
}

/// Policy engine trait.
pub trait McpPolicyEngine: Send + Sync {
    /// Filter tool names from discovery.
    fn filter_tools(&self, tools: &[String], ctx: &McpRequestContext) -> Vec<String>;
    /// Decide whether a tool call is permitted.
    fn decide_tool_call(&self, name: &str, ctx: &McpRequestContext) -> PolicyDecision;
}

/// Default permissive policy.
#[derive(Debug, Default)]
pub struct AllowAllPolicy;

impl McpPolicyEngine for AllowAllPolicy {
    fn filter_tools(&self, tools: &[String], _ctx: &McpRequestContext) -> Vec<String> {
        tools.to_vec()
    }

    fn decide_tool_call(&self, _name: &str, _ctx: &McpRequestContext) -> PolicyDecision {
        PolicyDecision::Allow
    }
}

/// Structured audit event.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    /// Action performed (e.g. `tools/call`).
    pub action: String,
    /// Target capability or resource.
    pub target: String,
    /// Outcome of the action (e.g. `allow`, `deny`).
    pub outcome: String,
    /// Tenant the action was performed for, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
}

/// In-memory audit log (production would use pluggable backend).
#[derive(Debug, Default)]
pub struct AuditLog {
    events: Mutex<Vec<AuditEvent>>,
}

impl AuditLog {
    /// Create an empty audit log.
    pub fn new() -> Self {
        Self::default()
    }

    /// Append an audit event.
    pub fn record(&self, event: AuditEvent) {
        if let Ok(mut g) = self.events.lock() {
            g.push(event);
        }
    }

    /// Snapshot all recorded events.
    pub fn events(&self) -> Vec<AuditEvent> {
        self.events.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

/// Simple in-memory rate limiter keyed by caller + tool.
#[derive(Debug, Default)]
pub struct RateLimiter {
    buckets: Mutex<HashMap<String, (u32, Instant)>>,
    max_per_window: u32,
    window: Duration,
}

impl RateLimiter {
    /// Create a rate limiter allowing `max_per_window` calls per `window`.
    pub fn new(max_per_window: u32, window: Duration) -> Self {
        Self {
            buckets: Mutex::new(HashMap::new()),
            max_per_window,
            window,
        }
    }

    /// Record a call for `key`, returning an error if the limit is exceeded.
    pub fn check(&self, key: &str) -> Result<()> {
        let mut buckets = self
            .buckets
            .lock()
            .map_err(|_| ProductOSMcpError::Other("rate limiter poisoned".into()))?;
        let now = Instant::now();
        let entry = buckets.entry(key.to_string()).or_insert((0, now));
        if now.duration_since(entry.1) > self.window {
            *entry = (0, now);
        }
        if entry.0 >= self.max_per_window {
            return Err(ProductOSMcpError::RateLimited(format!(
                "retry after {}s",
                self.window.as_secs()
            )));
        }
        entry.0 += 1;
        Ok(())
    }
}

/// Redact common secret patterns from tool output text.
pub fn redact_secrets(text: &str) -> String {
    text.replace("Bearer ", "Bearer [REDACTED] ")
        .replace("api_key=", "api_key=[REDACTED]")
}

/// Whether the caller holds any required scope for a tool.
pub fn scopes_satisfied(required: &[String], ctx: &McpRequestContext) -> bool {
    required.is_empty() || required.iter().all(|scope| ctx.scopes.contains(scope))
}

/// Apply redaction to all text blocks in a tool result.
pub fn redact_tool_result(
    mut result: crate::protocol::tools::ToolCallResult,
) -> crate::protocol::tools::ToolCallResult {
    use crate::protocol::content::ContentBlock;
    for block in &mut result.content {
        if let ContentBlock::Text { text } = block {
            *text = redact_secrets(text);
        }
    }
    if let Some(ref mut structured) = result.structured_content {
        if let Some(s) = structured.as_str() {
            *structured = Value::String(redact_secrets(s));
        }
    }
    result
}

/// Policy-aware server wrapper.
#[derive(Clone)]
pub struct GovernedMcpRuntime {
    /// Policy engine deciding tool visibility and call permission.
    pub policy: Arc<dyn McpPolicyEngine>,
    /// Audit log for recording capability invocations.
    pub audit: Arc<AuditLog>,
    /// Rate limiter for capability invocations.
    pub rate_limiter: Arc<RateLimiter>,
}

impl Default for GovernedMcpRuntime {
    fn default() -> Self {
        Self {
            policy: Arc::new(AllowAllPolicy),
            audit: Arc::new(AuditLog::new()),
            rate_limiter: Arc::new(RateLimiter::new(1000, Duration::from_secs(60))),
        }
    }
}

impl GovernedMcpRuntime {
    /// Construct a runtime from explicit policy, audit, and rate-limit components.
    pub fn new(
        policy: Arc<dyn McpPolicyEngine>,
        audit: Arc<AuditLog>,
        rate_limiter: Arc<RateLimiter>,
    ) -> Self {
        Self {
            policy,
            audit,
            rate_limiter,
        }
    }
}
