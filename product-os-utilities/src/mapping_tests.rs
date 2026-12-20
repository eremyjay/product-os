use crate::std::prelude::v1::*;
use crate::{
    data::{Data, Mapping},
    events,
};
use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
use std::sync::Mutex;

#[derive(Default)]
struct Capture(Mutex<Vec<(String, String)>>);

impl EventHook for Capture {
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        event.validate().unwrap();
        assert_eq!(event.descriptor.code, events::MAPPING_VALUE_SKIPPED.code);
        let reason = event
            .fields
            .iter()
            .find_map(|field| match field.value {
                FieldValue::Code(value) if field.key == "reason" => Some(value.to_string()),
                _ => None,
            })
            .unwrap();
        let explanation = event
            .fields
            .iter()
            .find_map(|field| match field.value {
                FieldValue::Explanation(value) => Some(value.as_str().to_string()),
                _ => None,
            })
            .unwrap();
        self.0.lock().unwrap().push((reason, explanation));
        Ok(())
    }
}

#[test]
fn nested_mapping_reports_only_reviewed_metadata() {
    let capture = Box::leak(Box::new(Capture::default()));
    let trace = LogTrace::from_static(capture);
    let data = serde_json::json!({
        "PRIVATE_PARENT": {
            "__map": "PRIVATE_VALUE",
            "__options": "PRIVATE_OPTIONS",
            "__PRIVATE_KEY": "PRIVATE_DIRECTIVE"
        }
    });
    let _ = Mapping::new_with_log_trace(None, Data::JSON(data), &trace);
    let records = capture.0.lock().unwrap();
    let mut reasons: Vec<_> = records.iter().map(|(reason, _)| reason.as_str()).collect();
    reasons.sort_unstable();
    assert_eq!(reasons, ["invalid_options", "reserved_key", "unknown_key"]);
    assert!(records
        .iter()
        .all(|(_, explanation)| !explanation.is_empty()));
    assert!(!format!("{records:?}").contains("PRIVATE_"));
}

#[derive(Default)]
struct RemapCapture(Mutex<Vec<Vec<(String, String)>>>);

impl EventHook for RemapCapture {
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        event.validate().unwrap();
        assert!(
            event.descriptor.code == events::MAPPING_REMAP_DEGRADED.code
                || event.descriptor.code == events::MAPPING_REMAP_FAILED.code
        );
        if event.fields.iter().any(|field| {
            field.key == "reason"
                && matches!(field.value, FieldValue::Code("input_conversion_failed"))
        }) {
            assert_eq!(event.descriptor.code, events::MAPPING_REMAP_FAILED.code);
        }
        let fields = event
            .fields
            .iter()
            .map(|field| {
                let value = match field.value {
                    FieldValue::Code(value) => value.to_string(),
                    FieldValue::Count(value) => value.to_string(),
                    FieldValue::Explanation(value) => value.as_str().to_string(),
                    _ => core::panic!("unexpected remap field"),
                };
                (field.key.to_string(), value)
            })
            .collect();
        self.0.lock().unwrap().push(fields);
        Ok(())
    }
}

#[test]
fn remapping_reports_aggregated_reasons_without_input_values() {
    let capture = Box::leak(Box::new(RemapCapture::default()));
    let trace = LogTrace::from_static(capture);
    let input = Data::JSON(serde_json::json!({"name": "PRIVATE_VALUE"}));
    let directives = Mapping::new_value(Data::JSON(serde_json::json!({
        "output": "@name", "missing1": "@PRIVATE_ONE", "missing2": "@PRIVATE_TWO",
        "literal": "PRIVATE_LITERAL", "empty": ""
    })));
    let result = input
        .remap_with_log_trace(&directives, None, &trace)
        .unwrap();
    match result {
        Data::JSON(value) => assert_eq!(
            value,
            serde_json::json!({"output": "PRIVATE_VALUE", "missing1": null, "missing2": null})
        ),
        _ => core::panic!("expected JSON"),
    }
    let records = capture.0.lock().unwrap();
    let has = |reason: &str, count: &str| {
        records.iter().any(|fields| {
            fields.contains(&("reason".into(), reason.into()))
                && fields.contains(&("affected_count".into(), count.into()))
                && fields.contains(&("format".into(), "json".into()))
        })
    };
    assert_eq!(records.len(), 3);
    assert!(has("source_missing", "2"));
    assert!(has("value_map_missing", "1"));
    assert!(has("invalid_directive", "1"));
    assert!(!format!("{records:?}").contains("PRIVATE_"));
}

#[test]
fn remap_fallbacks_and_wrapper_errors_are_observed() {
    let capture = Box::leak(Box::new(RemapCapture::default()));
    let trace = LogTrace::from_static(capture);
    let input = Data::YAML(serde_yaml::from_str("name: PRIVATE_VALUE").unwrap());
    let directives = Mapping::new_value(Data::YAML(
        serde_yaml::from_str("out: '@name'\nmissing: unknown").unwrap(),
    ));
    let values = std::collections::BTreeMap::from([("other".into(), "PRIVATE_VALUE".into())]);
    let result = input
        .remap_with_log_trace(&directives, Some(values), &trace)
        .unwrap();
    match result {
        Data::YAML(value) => assert_eq!(
            value,
            serde_yaml::from_str::<serde_yaml::Value>("out: PRIVATE_VALUE").unwrap()
        ),
        _ => core::panic!("expected YAML"),
    }
    let invalid = Mapping::new_value(Data::JSON(serde_json::json!([])));
    let _ = input.remap_with_log_trace(&invalid, None, &trace).unwrap();
    let bad_input = Data::Text("PRIVATE_INVALID_JSON".into());
    assert!(bad_input
        .transform_and_remap_from_mapping_with_log_trace(&directives, None, &trace)
        .is_err());
    let records = capture.0.lock().unwrap();
    for reason in [
        "value_missing",
        "mapping_invalid",
        "input_conversion_failed",
    ] {
        assert!(records
            .iter()
            .any(|fields| fields.contains(&("reason".into(), reason.into()))));
    }
    assert!(!format!("{records:?}").contains("PRIVATE_"));
}

#[test]
fn remap_preserves_present_null_and_successful_literal_values() {
    let capture = Box::leak(Box::new(RemapCapture::default()));
    let trace = LogTrace::from_static(capture);
    let input = Data::JSON(serde_json::json!({"nested": [{"value": null}]}));
    let directives = Mapping::new_value(Data::JSON(serde_json::json!({
        "null": "@nested.0.value", "literal": "choice"
    })));
    let values = std::collections::BTreeMap::from([("choice".into(), "selected".into())]);
    let output = input
        .remap_with_log_trace(&directives, Some(values), &trace)
        .unwrap();
    match output {
        Data::JSON(value) => {
            assert_eq!(
                value,
                serde_json::json!({"null": null, "literal": "selected"})
            )
        }
        _ => core::panic!("expected JSON"),
    }
    assert!(capture.0.lock().unwrap().is_empty());
}

#[test]
fn augment_reports_missing_and_unconvertible_input() {
    let capture = Box::leak(Box::new(RemapCapture::default()));
    let trace = LogTrace::from_static(capture);
    let mapping = Mapping::new_value(Data::JSON(serde_json::json!({"out": "@name"})));
    let mut missing = Mapping::new_value(Data::Invalid);
    missing.map = None;
    assert!(missing
        .transform_and_augment_with_log_trace(&mapping, None, &trace)
        .is_err());
    let invalid = Mapping::new_value(Data::Text("PRIVATE_INVALID_JSON".into()));
    assert!(invalid
        .transform_and_augment_with_log_trace(&mapping, None, &trace)
        .is_err());
    let records = capture.0.lock().unwrap();
    for reason in ["source_missing", "input_conversion_failed"] {
        assert!(records
            .iter()
            .any(|fields| fields.contains(&("reason".into(), reason.into()))));
    }
    assert!(!format!("{records:?}").contains("PRIVATE_"));
}
