//! Event-driven schedule triggers for agent lifecycle and trace events.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

/// Agent lifecycle / trace events that can trigger schedules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentEventKind {
    /// Session reached a terminal state.
    #[serde(alias = "session.finished")]
    SessionFinished,
    /// Iteration harness quality summary emitted.
    HarnessQualitySummary,
    /// Model HTTP step is about to start.
    ModelStepStart,
}

impl AgentEventKind {
    /// Parse from trace `kind` or session event type string.
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "session.finished" => Some(Self::SessionFinished),
            "harness_quality_summary" => Some(Self::HarnessQualitySummary),
            "model_step_start" => Some(Self::ModelStepStart),
            _ => None,
        }
    }

    /// Wire / trace name for this event.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SessionFinished => "session.finished",
            Self::HarnessQualitySummary => "harness_quality_summary",
            Self::ModelStepStart => "model_step_start",
        }
    }
}

/// Shared include flags across event kinds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SharedContextInclude {
    /// Include source job/session/workspace/agent identity.
    pub source_identity: bool,
}

impl Default for SharedContextInclude {
    fn default() -> Self {
        Self {
            source_identity: true,
        }
    }
}

/// Context include options for [`AgentEventKind::SessionFinished`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SessionFinishedContextInclude {
    /// Shared identity include flags.
    #[serde(flatten)]
    pub shared: SharedContextInclude,
    /// Include terminal session status (`completed`, `failed`, …).
    pub terminal_status: bool,
    /// Include structured error details when the session failed.
    pub error: bool,
    /// Include the final assistant message text.
    pub final_assistant_message: bool,
    /// Include up to N recent chat messages when set.
    pub recent_messages: Option<u32>,
    /// Include up to N recent tool calls when set.
    pub recent_tool_calls: Option<u32>,
    /// Include harness quality summary fields.
    pub harness_summary: bool,
    /// Include serialized run result payload.
    pub run_result: bool,
}

impl Default for SessionFinishedContextInclude {
    fn default() -> Self {
        Self {
            shared: SharedContextInclude::default(),
            terminal_status: true,
            error: false,
            final_assistant_message: false,
            recent_messages: None,
            recent_tool_calls: None,
            harness_summary: false,
            run_result: false,
        }
    }
}

/// Context include options for [`AgentEventKind::HarnessQualitySummary`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HarnessQualityContextInclude {
    /// Shared identity include flags.
    #[serde(flatten)]
    pub shared: SharedContextInclude,
    /// Include count of completed quality phases.
    pub quality_phases_completed: bool,
    /// Include whether verify step passed.
    pub verify_passed: bool,
    /// Include evaluate-phase pass count.
    pub evaluate_passes: bool,
    /// Include replan count from harness.
    pub replan_count: bool,
    /// Include fabrication recovery count.
    pub fabrication_recoveries: bool,
    /// Include latest assistant message text.
    pub latest_assistant_message: bool,
    /// Include up to N recent chat messages when set.
    pub recent_messages: Option<u32>,
}

impl Default for HarnessQualityContextInclude {
    fn default() -> Self {
        Self {
            shared: SharedContextInclude::default(),
            quality_phases_completed: true,
            verify_passed: true,
            evaluate_passes: false,
            replan_count: false,
            fabrication_recoveries: false,
            latest_assistant_message: false,
            recent_messages: None,
        }
    }
}

/// Context include options for [`AgentEventKind::ModelStepStart`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ModelStepStartContextInclude {
    /// Shared identity include flags.
    #[serde(flatten)]
    pub shared: SharedContextInclude,
    /// Include iteration phase name.
    pub phase: bool,
    /// Include sub-pass identifier.
    pub sub_pass: bool,
    /// Include model iteration index.
    pub model_iteration: bool,
    /// Include inner step index within the model call.
    pub inner_step: bool,
    /// Include context budget snapshot fields.
    pub context_budget: bool,
    /// Include truncated assistant preview text.
    pub assistant_preview: bool,
    /// Include up to N recent tool calls when set.
    pub recent_tool_calls: Option<u32>,
    /// Include up to N recent chat messages when set.
    pub recent_messages: Option<u32>,
}

impl Default for ModelStepStartContextInclude {
    fn default() -> Self {
        Self {
            shared: SharedContextInclude::default(),
            phase: true,
            sub_pass: true,
            model_iteration: false,
            inner_step: false,
            context_budget: false,
            assistant_preview: false,
            recent_tool_calls: None,
            recent_messages: None,
        }
    }
}

/// Per-event context include specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum EventContextInclude {
    /// Context for [`AgentEventKind::SessionFinished`].
    #[serde(alias = "session.finished")]
    SessionFinished {
        /// Per-field include toggles for session-finished events.
        #[serde(default)]
        include: SessionFinishedContextInclude,
        /// Template variable overrides for prompt rendering.
        #[serde(default)]
        vars: HashMap<String, String>,
    },
    /// Context for [`AgentEventKind::HarnessQualitySummary`].
    HarnessQualitySummary {
        /// Per-field include toggles for harness quality events.
        #[serde(default)]
        include: HarnessQualityContextInclude,
        /// Template variable overrides for prompt rendering.
        #[serde(default)]
        vars: HashMap<String, String>,
    },
    /// Context for [`AgentEventKind::ModelStepStart`].
    ModelStepStart {
        /// Per-field include toggles for model-step-start events.
        #[serde(default)]
        include: ModelStepStartContextInclude,
        /// Template variable overrides for prompt rendering.
        #[serde(default)]
        vars: HashMap<String, String>,
    },
}

impl EventContextInclude {
    /// Event kind for this include block.
    pub fn event_kind(&self) -> AgentEventKind {
        match self {
            Self::SessionFinished { .. } => AgentEventKind::SessionFinished,
            Self::HarnessQualitySummary { .. } => AgentEventKind::HarnessQualitySummary,
            Self::ModelStepStart { .. } => AgentEventKind::ModelStepStart,
        }
    }

    /// Merged vars from context block.
    pub fn context_vars(&self) -> &HashMap<String, String> {
        match self {
            Self::SessionFinished { vars, .. }
            | Self::HarnessQualitySummary { vars, .. }
            | Self::ModelStepStart { vars, .. } => vars,
        }
    }
}

/// Optional filters — omitted/null/empty fields are wildcards.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct EventTriggerFilters {
    /// Match only events from this agent name.
    pub agent_name: Option<String>,
    /// Match when any listed tag is present on the source agent.
    #[serde(default)]
    pub tags_any: Vec<String>,
    /// Match when all listed tags are present on the source agent.
    #[serde(default)]
    pub tags_all: Vec<String>,
    /// For session-finished events, match terminal status string.
    pub status: Option<String>,
    /// For model-step-start events, match phase name.
    pub phase: Option<String>,
    /// For model-step-start events, match sub-pass name.
    pub sub_pass: Option<String>,
    /// For harness-quality events, match verify pass/fail.
    pub verify_passed: Option<bool>,
}

/// Event-driven trigger definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventTriggerSpec {
    /// Event kind that activates this trigger.
    pub event: AgentEventKind,
    /// Optional source/event payload filters.
    #[serde(default)]
    pub filters: EventTriggerFilters,
    /// Context fields to include in the dispatched job prompt.
    pub context: EventContextInclude,
    /// Top-level template variable overrides (merged over context vars).
    #[serde(default)]
    pub vars: HashMap<String, String>,
}

impl EventTriggerSpec {
    /// Ensure top-level `event` matches `context.event`.
    pub fn validate(&self) -> Result<(), String> {
        if self.event != self.context.event_kind() {
            return Err(format!(
                "trigger event {:?} does not match context event {:?}",
                self.event,
                self.context.event_kind()
            ));
        }
        Ok(())
    }

    /// All vars aliases (top-level merged over context vars).
    pub fn merged_vars(&self) -> HashMap<String, String> {
        let mut out = self.context.context_vars().clone();
        out.extend(self.vars.clone());
        out
    }
}

/// Source agent identity for filter matching.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EventSourceIdentity {
    /// Source agent name, if known.
    pub agent_name: Option<String>,
    /// Tags from the source agent configuration.
    pub agent_tags: Vec<String>,
}

/// Incoming agent event for schedule routing.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentEvent {
    /// Lifecycle or trace event kind.
    pub kind: AgentEventKind,
    /// Event-specific payload (status, phase, trace fields, …).
    pub payload: JsonValue,
    /// Source agent identity for filter matching.
    pub source: EventSourceIdentity,
}

/// Returns true when all set filter dimensions match the event and source.
pub fn matches_filters(
    event: &AgentEvent,
    filters: &EventTriggerFilters,
    source: &EventSourceIdentity,
) -> bool {
    if let Some(ref name) = filters.agent_name {
        if source.agent_name.as_deref() != Some(name.as_str()) {
            return false;
        }
    }
    if !filters.tags_any.is_empty()
        && !filters
            .tags_any
            .iter()
            .any(|tag| source.agent_tags.iter().any(|t| t == tag))
    {
        return false;
    }
    if !filters.tags_all.is_empty()
        && !filters
            .tags_all
            .iter()
            .all(|tag| source.agent_tags.iter().any(|t| t == tag))
    {
        return false;
    }

    match event.kind {
        AgentEventKind::SessionFinished => {
            if let Some(ref status) = filters.status {
                let actual = event
                    .payload
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if actual != status {
                    return false;
                }
            }
        }
        AgentEventKind::HarnessQualitySummary => {
            if let Some(expected) = filters.verify_passed {
                let actual = event.payload.get("verify_passed").and_then(|v| v.as_bool());
                if actual != Some(expected) {
                    return false;
                }
            }
        }
        AgentEventKind::ModelStepStart => {
            if let Some(ref phase) = filters.phase {
                let actual = event
                    .payload
                    .get("phase")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if actual != phase {
                    return false;
                }
            }
            if let Some(ref sub_pass) = filters.sub_pass {
                let actual = event
                    .payload
                    .get("sub_pass")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if actual != sub_pass {
                    return false;
                }
            }
        }
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn source(name: &str, tags: &[&str]) -> EventSourceIdentity {
        EventSourceIdentity {
            agent_name: Some(name.to_string()),
            agent_tags: tags.iter().map(|t| t.to_string()).collect(),
        }
    }

    #[test]
    fn ux_session_finished_wire_deserializes() {
        let spec: EventTriggerSpec = serde_json::from_value(json!({
            "event": "session.finished",
            "context": {
                "event": "session.finished",
                "include": { "source_identity": true }
            }
        }))
        .expect("deserialize");
        assert_eq!(spec.event, AgentEventKind::SessionFinished);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn wildcard_filters_match_any() {
        let event = AgentEvent {
            kind: AgentEventKind::SessionFinished,
            payload: json!({ "status": "failed" }),
            source: source("a", &["ci"]),
        };
        assert!(matches_filters(
            &event,
            &EventTriggerFilters::default(),
            &event.source
        ));
    }

    #[test]
    fn status_filter_restricts_session_finished() {
        let filters = EventTriggerFilters {
            status: Some("completed".into()),
            ..Default::default()
        };
        let completed = AgentEvent {
            kind: AgentEventKind::SessionFinished,
            payload: json!({ "status": "completed" }),
            source: EventSourceIdentity::default(),
        };
        let failed = AgentEvent {
            kind: AgentEventKind::SessionFinished,
            payload: json!({ "status": "failed" }),
            source: EventSourceIdentity::default(),
        };
        assert!(matches_filters(&completed, &filters, &completed.source));
        assert!(!matches_filters(&failed, &filters, &failed.source));
    }

    #[test]
    fn tags_any_requires_overlap() {
        let filters = EventTriggerFilters {
            tags_any: vec!["ci".into()],
            ..Default::default()
        };
        let src = source("x", &["ci", "review"]);
        let event = AgentEvent {
            kind: AgentEventKind::ModelStepStart,
            payload: json!({ "phase": "execute" }),
            source: src.clone(),
        };
        assert!(matches_filters(&event, &filters, &src));
        let no_tag = source("x", &[]);
        let event2 = AgentEvent {
            kind: AgentEventKind::ModelStepStart,
            payload: json!({}),
            source: no_tag.clone(),
        };
        assert!(!matches_filters(&event2, &filters, &no_tag));
    }

    #[test]
    fn phase_filter_on_model_step_start() {
        let filters = EventTriggerFilters {
            phase: Some("execute".into()),
            ..Default::default()
        };
        let ok = AgentEvent {
            kind: AgentEventKind::ModelStepStart,
            payload: json!({ "phase": "execute", "sub_pass": "main" }),
            source: EventSourceIdentity::default(),
        };
        let bad = AgentEvent {
            kind: AgentEventKind::ModelStepStart,
            payload: json!({ "phase": "plan" }),
            source: EventSourceIdentity::default(),
        };
        assert!(matches_filters(&ok, &filters, &ok.source));
        assert!(!matches_filters(&bad, &filters, &bad.source));
    }

    #[test]
    fn event_trigger_spec_validate_event_context_match() {
        let spec = EventTriggerSpec {
            event: AgentEventKind::SessionFinished,
            filters: EventTriggerFilters::default(),
            context: EventContextInclude::SessionFinished {
                include: SessionFinishedContextInclude::default(),
                vars: HashMap::new(),
            },
            vars: HashMap::new(),
        };
        assert!(spec.validate().is_ok());

        let bad = EventTriggerSpec {
            event: AgentEventKind::ModelStepStart,
            filters: EventTriggerFilters::default(),
            context: EventContextInclude::SessionFinished {
                include: SessionFinishedContextInclude::default(),
                vars: HashMap::new(),
            },
            vars: HashMap::new(),
        };
        assert!(bad.validate().is_err());
    }
}
