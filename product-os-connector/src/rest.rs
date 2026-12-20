use std::prelude::v1::*;

use crate::connector::Connector;
use crate::definition::Definition;
use crate::interface::{
    inbound_no_payload_handler, inbound_payload_request_handler, Interface, InterfaceMap,
};
use crate::ConnectorKind;
use async_trait::async_trait;
use product_os_request::{Method, ProductOSClient};
use product_os_routing::shared::{Path, Request};
use product_os_routing::{BodyBytes, ProductOSRouter};
use product_os_utilities::data::{Data, DataFormat, DataTransformMethod, Mapping};
use product_os_utilities::ProductOSError;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Cloneable state wrapper for the connector
#[allow(dead_code)]
#[derive(Clone)]
struct ConnectorState {
    connector: Arc<Connector>,
}

pub struct Rest {
    connector: Connector,
}

impl Rest {
    pub fn new(definition: &Definition) -> Self {
        let definition_to_register = definition.to_owned();

        let connector = Connector::new(definition_to_register);

        Self { connector }
    }

    pub async fn call(
        path: String,
        method: String,
        definition: &Definition,
        payload: &Mapping,
    ) -> Result<(Option<String>, Mapping), ProductOSError> {
        Self::call_with_log_trace(
            path,
            method,
            definition,
            payload,
            &product_os_log_trace::LogTrace::noop(),
        )
        .await
    }

    pub async fn call_with_log_trace(
        path: String,
        method: String,
        definition: &Definition,
        payload: &Mapping,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> Result<(Option<String>, Mapping), ProductOSError> {
        let mut operation = crate::events::OutboundCall::new(log_trace, "rest");
        let result =
            Self::call_inner(path, method, definition, payload, log_trace, &mut operation).await;
        if let Err(error) = &result {
            operation.product_error(error);
        }
        operation.finish(result.is_ok());
        result
    }

    async fn call_inner(
        path: String,
        method: String,
        definition: &Definition,
        payload: &Mapping,
        log_trace: &product_os_log_trace::LogTrace,
        operation: &mut crate::events::OutboundCall<'_>,
    ) -> Result<(Option<String>, Mapping), ProductOSError> {
        let uri = match definition.get_outward_uri(Some(path.clone()), None) {
            Ok(u) => u,
            Err(e) => return Err(e),
        };

        operation.stage("route");
        match definition.flows_outward.find(path.as_str()) {
            None => Err(ProductOSError::GenericError(String::from(
                "Definition by path could not be found",
            ))),
            Some(flow) => {
                operation.stage("method");
                match flow.value.methods.get(method.as_str()) {
                    None => Err(ProductOSError::GenericError(String::from(
                        "Definition path method could not be found",
                    ))),
                    Some(flow_method) => {
                        operation.stage("query");
                        let query_data = match flow_method.get_query() {
                            Ok(q) => q,
                            Err(e) => return Err(e),
                        };

                        operation.stage("headers");
                        let header_data = match flow_method.get_meta() {
                            Ok(q) => q,
                            Err(e) => return Err(e),
                        };

                        let request_method = Method::from_str(method.as_str());

                        let mut client = product_os_request::ProductOSRequestClient::new();
                        client.set_log_trace(log_trace.clone());
                        let mut request =
                            client.new_request(request_method.clone(), uri.to_string().as_str());

                        request.add_params(query_data);
                        request.add_headers(header_data, false);

                        match request_method {
                            Method::POST | Method::PATCH | Method::PUT => {
                                operation.stage("payload");
                                match payload.get() {
                                    Ok(pre_mapping_data) => {
                                        let input = match &flow_method.input {
                                            None => Data::Nothing.to_mapping(),
                                            Some(input) => input.to_owned(),
                                        };

                                        operation.stage("input_transform");
                                        match pre_mapping_data.transform_from_mapping(&input) {
                                            Ok(post_mapping_data) => {
                                                operation.stage("json_transform");
                                                match post_mapping_data.transform(
                                                    DataFormat::JSON,
                                                    DataTransformMethod::Value,
                                                ) {
                                                    Ok(json_data) => {
                                                        operation.stage("request_format");
                                                        match json_data {
                                                            Data::JSON(j) => {
                                                                request.set_body(BodyBytes::from(j.to_string()));
                                                            }
                                                            _ => return Err(ProductOSError::GenericError(String::from("Incorrect generated request format")))
                                                        }
                                                    }
                                                    Err(e) => return Err(e),
                                                }
                                            }
                                            Err(e) => return Err(e),
                                        }
                                    }
                                    Err(e) => return Err(e),
                                }
                            }
                            _ => {}
                        }

                        operation.stage("transport");
                        match client.request(request).await {
                            Ok(response) => {
                                operation
                                    .status(response.try_status().map(|status| status.as_u16()));
                                let content_type = response
                                    .try_get_headers()
                                    .and_then(|h| h.get("content-type").cloned())
                                    .unwrap_or_else(|| String::from("application/json"));

                                let status = response
                                    .try_status()
                                    .map_or_else(String::new, |s| s.to_string());
                                match content_type.as_str() {
                                    "application/json" => {
                                        operation.stage("json_response");
                                        match client.json(response).await {
                                            Ok(json) => {
                                                Ok((Some(status), Data::JSON(json).to_mapping()))
                                            }
                                            Err(e) => {
                                                operation.request_error(&e);
                                                Err(ProductOSError::GenericError(e.to_string()))
                                            }
                                        }
                                    }
                                    _ => {
                                        operation.stage("text_response");
                                        match client.text(response).await {
                                            Ok(text) => {
                                                Ok((Some(status), Data::Text(text).to_mapping()))
                                            }
                                            Err(e) => {
                                                operation.request_error(&e);
                                                Err(ProductOSError::GenericError(e.to_string()))
                                            }
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                operation.request_error(&e);
                                Err(ProductOSError::GenericError(e.to_string()))
                            }
                        }
                    }
                }
            }
        }
    }
}

#[async_trait]
impl Interface for Rest {
    async fn register(&mut self, router: &mut ProductOSRouter) {
        let log_trace = self.connector.log_trace().clone();
        let definition = self.connector.get_mut_definition();
        Box::pin(definition.register_remote_definitions_with_log_trace(&log_trace)).await;
        definition
            .flows_inward
            .register_flows_with_log_trace(&log_trace);
        definition
            .flows_outward
            .register_flows_with_log_trace(&log_trace);

        if let ConnectorKind::Rest = self.connector.get_definition().kind {
            let mut path = "/".to_string();

            match self.connector.get_inward_root() {
                None => {}
                Some(root) => {
                    let root = match root.strip_prefix("/") {
                        None => root.as_str(),
                        Some(trim) => trim,
                    };

                    let root = match root.strip_suffix("/") {
                        None => root,
                        Some(trim) => trim,
                    };

                    path.push_str(root);
                    path.push('/');

                    path = path.replace("//", "/");

                    path.push_str("*path");

                    let connector_arc = Arc::new(self.connector.clone());

                    let conn_get = connector_arc.clone();
                    let conn_post = connector_arc.clone();
                    let conn_patch = connector_arc.clone();
                    let conn_put = connector_arc.clone();
                    let conn_delete = connector_arc.clone();
                    let conn_trace = connector_arc.clone();
                    let conn_head = connector_arc.clone();

                    router.add_handler_no_state(
                        path.as_str(),
                        Method::GET,
                        move |path: Path<BTreeMap<String, String>>, request: Request| {
                            inbound_no_payload_handler(path, conn_get.clone(), request)
                        },
                    );

                    router.add_shared_handler(
                        path.as_str(),
                        Method::POST,
                        move |request: Request| {
                            let connector = conn_post.clone();
                            async move { inbound_payload_request_handler(connector, request).await }
                        },
                    );

                    router.add_shared_handler(
                        path.as_str(),
                        Method::PATCH,
                        move |request: Request| {
                            let connector = conn_patch.clone();
                            async move { inbound_payload_request_handler(connector, request).await }
                        },
                    );

                    router.add_shared_handler(
                        path.as_str(),
                        Method::PUT,
                        move |request: Request| {
                            let connector = conn_put.clone();
                            async move { inbound_payload_request_handler(connector, request).await }
                        },
                    );

                    router.add_shared_handler(
                        path.as_str(),
                        Method::DELETE,
                        move |request: Request| {
                            let connector = conn_delete.clone();
                            async move { inbound_payload_request_handler(connector, request).await }
                        },
                    );

                    router.add_handler_no_state(
                        path.as_str(),
                        Method::TRACE,
                        move |path: Path<BTreeMap<String, String>>, request: Request| {
                            inbound_no_payload_handler(path, conn_trace.clone(), request)
                        },
                    );

                    router.add_handler_no_state(
                        path.as_str(),
                        Method::HEAD,
                        move |path: Path<BTreeMap<String, String>>, request: Request| {
                            inbound_no_payload_handler(path, conn_head.clone(), request)
                        },
                    );
                }
            }
        }
    }

    fn register_interfaces(&mut self, interfaces: Option<InterfaceMap>) {
        self.connector.register_interfaces(interfaces);
    }

    fn set_log_trace(&mut self, log_trace: product_os_log_trace::LogTrace) {
        self.connector.set_log_trace(log_trace);
    }

    fn connector(&self) -> &Connector {
        &self.connector
    }
}

#[cfg(test)]
mod diagnostic_call_tests {
    use super::*;
    use crate::definition::OutwardFlow;
    use std::collections::BTreeMap;

    fn ready<F: core::future::Future>(future: F) -> F::Output {
        let mut future = Box::pin(future);
        let mut context = core::task::Context::from_waker(core::task::Waker::noop());
        match core::future::Future::poll(future.as_mut(), &mut context) {
            core::task::Poll::Ready(result) => result,
            core::task::Poll::Pending => core::panic!("local fixture unexpectedly pending"),
        }
    }

    #[test]
    fn diagnostic_outbound_local_failures_retain_protocol_and_stage() {
        let capture = Box::leak(Box::new(crate::events::tests::Capture::default()));
        let trace = product_os_log_trace::LogTrace::from_static(capture);
        let mut definition: Definition = serde_json::from_value(serde_json::json!({
            "info":{"identifier":"fixture", "version":"1"}, "kind":"rest",
            "protocol":"https", "addresses":["PRIVATE_HOST"], "scopes":[],
            "configuration":{}, "authentication":{"methods":{}}, "errors":{},
            "flowsInward":{"flows":{}}, "flowsOutward":{"flows":{}}
        }))
        .unwrap();
        let payload = Data::Text("PRIVATE_PAYLOAD".into()).to_mapping();
        for protocol in ["rest", "graphql"] {
            let result = if protocol == "rest" {
                ready(Rest::call_with_log_trace(
                    "/PRIVATE_MISSING".into(),
                    "get".into(),
                    &definition,
                    &payload,
                    &trace,
                ))
            } else {
                ready(crate::graphql::GraphQL::call_with_log_trace(
                    "/PRIVATE_MISSING".into(),
                    "get".into(),
                    &definition,
                    &payload,
                    &trace,
                ))
            };
            assert!(result.is_err());
        }
        definition.flows_outward.add_flow(
            "fixture".into(),
            OutwardFlow {
                name: None,
                description: None,
                path: "/PRIVATE_ROUTE".into(),
                methods: BTreeMap::new(),
            },
        );
        assert!(ready(Rest::call_with_log_trace(
            "/PRIVATE_ROUTE".into(),
            "get".into(),
            &definition,
            &payload,
            &trace
        ))
        .is_err());
        assert!(ready(crate::ws::WebSocket::call_with_log_trace(
            "/PRIVATE_ROUTE".into(),
            "get".into(),
            &definition,
            &payload,
            &trace
        ))
        .is_err());
        definition.addresses.clear();
        assert!(ready(Rest::call_with_log_trace(
            "/PRIVATE_ROUTE".into(),
            "get".into(),
            &definition,
            &payload,
            &trace
        ))
        .is_err());
        definition.addresses.push("PRIVATE_HOST".into());
        for stage in ["query", "headers"] {
            let mut method: crate::definition::OutwardMethod =
                serde_json::from_value(serde_json::json!({"connectorKind":"rest"})).unwrap();
            let invalid = Data::Text("PRIVATE_MAPPING".into()).to_mapping();
            if stage == "query" {
                method.query = Some(invalid);
            } else {
                method.meta = Some(invalid);
            }
            let path = format!("/PRIVATE_{stage}");
            definition.flows_outward.add_flow(
                stage.into(),
                OutwardFlow {
                    name: None,
                    description: None,
                    path: path.clone(),
                    methods: BTreeMap::from([("get".into(), method)]),
                },
            );
            assert!(ready(Rest::call_with_log_trace(
                path,
                "get".into(),
                &definition,
                &payload,
                &trace
            ))
            .is_err());
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 7);
        for (index, protocol, stage, reason) in [
            (0, "rest", "route", "route_missing"),
            (1, "graphql", "route", "route_missing"),
            (2, "rest", "method", "method_missing"),
            (3, "websocket", "unsupported", "operation_unsupported"),
            (4, "rest", "uri", "uri_generation_failed"),
            (5, "rest", "query", "query_mapping_failed"),
            (6, "rest", "headers", "header_mapping_failed"),
        ] {
            assert_eq!(records[index].0, crate::events::CALL_FAILED.code.as_str());
            for (key, value) in [
                ("protocol", protocol),
                ("stage", stage),
                ("reason", reason),
                ("outcome", "failed"),
            ] {
                assert!(
                    records[index].1.iter().any(|(k, v)| k == key && v == value),
                    "{records:?}"
                );
            }
        }
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[test]
    fn diagnostic_outbound_typed_errors_exclude_raw_messages() {
        use product_os_request::ProductOSRequestError as RequestError;
        use product_os_utilities::ProductOSError as MappingError;
        let capture = Box::leak(Box::new(crate::events::tests::Capture::default()));
        let trace = product_os_log_trace::LogTrace::from_static(capture);
        for (error, reason) in [
            (
                RequestError::InvalidUri("PRIVATE_URI".into()),
                "request_uri_invalid",
            ),
            (
                RequestError::Timeout("PRIVATE_TIMEOUT".into()),
                "request_timed_out",
            ),
            (
                RequestError::Tls("PRIVATE_TLS".into()),
                "request_tls_failed",
            ),
            (
                RequestError::BodyError("PRIVATE_BODY".into()),
                "response_body_failed",
            ),
        ] {
            let mut operation = crate::events::OutboundCall::new(&trace, "rest");
            operation.stage("transport");
            operation.request_error(&error);
            operation.product_error(&MappingError::GenericError("PRIVATE_WRAPPER".into()));
            operation.finish(false);
            assert!(capture
                .0
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .1
                .iter()
                .any(|(key, value)| key == "reason" && value == reason));
        }
        for (error, reason) in [
            (
                MappingError::Timeout("PRIVATE_TIMEOUT".into()),
                "mapping_timed_out",
            ),
            (MappingError::Io("PRIVATE_IO".into()), "mapping_io_failed"),
            (
                MappingError::Parse("PRIVATE_PARSE".into()),
                "mapping_parse_failed",
            ),
            (
                MappingError::NotFound("PRIVATE_ID".into()),
                "mapping_value_missing",
            ),
        ] {
            let mut operation = crate::events::OutboundCall::new(&trace, "rest");
            operation.stage("input_transform");
            operation.product_error(&error);
            operation.finish(false);
            assert!(capture
                .0
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .1
                .iter()
                .any(|(key, value)| key == "reason" && value == reason));
        }
        assert!(!format!("{:?}", capture.0.lock().unwrap()).contains("PRIVATE_"));
    }

    #[test]
    fn diagnostic_outbound_status_classification_preserves_decode_failure() {
        let capture = Box::leak(Box::new(crate::events::tests::Capture::default()));
        let trace = product_os_log_trace::LogTrace::from_static(capture);
        for (status, decoded) in [
            (200, true),
            (302, true),
            (401, true),
            (503, true),
            (503, false),
        ] {
            let mut operation = crate::events::OutboundCall::new(&trace, "rest");
            operation.status(Some(status));
            operation.stage("json_response");
            operation.finish(decoded);
        }
        let records = capture.0.lock().unwrap();
        for (index, code, reason) in [
            (
                0,
                crate::events::CALL_COMPLETED.code.as_str(),
                "response_decoded",
            ),
            (
                1,
                crate::events::CALL_COMPLETED.code.as_str(),
                "response_decoded",
            ),
            (
                2,
                crate::events::CALL_REJECTED.code.as_str(),
                "upstream_client_error",
            ),
            (
                3,
                crate::events::CALL_FAILED.code.as_str(),
                "upstream_server_error",
            ),
            (
                4,
                crate::events::CALL_FAILED.code.as_str(),
                "json_response_failed",
            ),
        ] {
            assert_eq!(records[index].0, code);
            assert!(records[index]
                .1
                .iter()
                .any(|(k, v)| k == "reason" && v == reason));
            assert!(records[index].1.iter().any(|(k, _)| k == "status"));
        }
    }

    #[test]
    fn diagnostic_outbound_scope_drop_does_not_claim_completion_or_rollback() {
        let capture = Box::leak(Box::new(crate::events::tests::Capture::default()));
        let trace = product_os_log_trace::LogTrace::from_static(capture);
        let mut future = Box::pin(async {
            let mut operation = crate::events::OutboundCall::new(&trace, "rest");
            operation.stage("transport");
            core::future::pending::<()>().await;
            operation.finish(true);
        });
        let mut context = core::task::Context::from_waker(core::task::Waker::noop());
        assert!(core::future::Future::poll(future.as_mut(), &mut context).is_pending());
        drop(future);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, crate::events::CALL_INTERRUPTED.code.as_str());
        assert!(records[0]
            .1
            .iter()
            .any(|(k, v)| k == "outcome" && v == "unconfirmed"));
        assert!(records[0]
            .1
            .iter()
            .any(|(k, v)| k == "stage" && v == "transport"));
    }
}
