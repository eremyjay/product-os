#![cfg(all(feature = "connectors", feature = "definition"))]

use product_os_connector::{connector::Connector, Definition};
use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
use product_os_utilities::data::{Data, Mapping};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

struct Capture(Arc<Mutex<Vec<String>>>);

impl EventHook for Capture {
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        event.validate().unwrap();
        if event.descriptor.code.as_str() == "product_os.utilities.mapping.remap_degraded" {
            let reason = event
                .fields
                .iter()
                .find_map(|field| match field.value {
                    FieldValue::Code(value) if field.key == "reason" => Some(value),
                    _ => None,
                })
                .unwrap();
            self.0.lock().unwrap().push(reason.to_owned());
        }
        Ok(())
    }
}

#[tokio::test]
async fn inward_mapping_delivers_diagnostics_to_the_connector_hook() {
    let mut definition: Definition = serde_json::from_value(json!({
        "info": {"identifier": "test", "title": "Test", "version": "1"},
        "kind": "rest", "protocol": "https", "addresses": ["example.com"],
        "scopes": [], "configuration": {}, "authentication": {"methods": {}},
        "errors": {}, "flowsInward": {"flows": {}}, "flowsOutward": {"flows": {}}
    }))
    .unwrap();
    let input = Mapping::new_value(Data::JSON(json!({"result": "@PRIVATE_MISSING"})));
    let flow = serde_json::from_value(json!({
        "path": "/test",
        "methods": {"post": {"input": serde_json::to_value(input).unwrap()}}
    }))
    .unwrap();
    definition.flows_inward.add_flow("/test".into(), flow);
    let records = Arc::new(Mutex::new(Vec::new()));
    let mut connector = Connector::new(definition);
    connector.set_log_trace(LogTrace::new(Capture(records.clone())));
    let result = connector
        .handle_inward(
            "/test".into(),
            "post".into(),
            Data::JSON(json!({"private": "PRIVATE_VALUE"})),
            BTreeMap::new(),
            BTreeMap::new(),
        )
        .await;
    assert!(result.is_ok());
    assert_eq!(*records.lock().unwrap(), ["source_missing"]);
}
