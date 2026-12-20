//! Standalone event trigger tests (supplements in-module tests).

use product_os_jobs::{
    matches_filters, AgentEvent, AgentEventKind, EventSourceIdentity, EventTriggerFilters,
};
use serde_json::json;

#[test]
fn empty_tags_any_is_wildcard() {
    let event = AgentEvent {
        kind: AgentEventKind::HarnessQualitySummary,
        payload: json!({ "verify_passed": false }),
        source: EventSourceIdentity::default(),
    };
    let filters = EventTriggerFilters {
        tags_any: vec![],
        ..Default::default()
    };
    assert!(matches_filters(&event, &filters, &event.source));
}
