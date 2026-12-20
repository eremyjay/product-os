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

fn graphql_json_media(content_type: &str) -> bool {
    let media = content_type.split(';').next().unwrap_or("").trim();
    media.eq_ignore_ascii_case("application/json")
        || media.eq_ignore_ascii_case("application/graphql-response+json")
}

pub struct GraphQL {
    connector: Connector,
}

impl GraphQL {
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
        let mut operation = crate::events::OutboundCall::new(log_trace, "graphql");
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
                                    media if graphql_json_media(media) => {
                                        operation.stage("json_response");
                                        match client.json(response).await {
                                            Ok(json) => {
                                                operation.graphql_response(&json);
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
                                                operation.graphql_non_json_response();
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
impl Interface for GraphQL {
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

        if let ConnectorKind::GraphQL = self.connector.get_definition().kind {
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

                    path.push_str("/*path");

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
mod diagnostic_graphql_tests {
    use super::*;
    #[test]
    fn diagnostic_graphql_media_types_include_parameters() {
        for media in [
            "application/json",
            "application/json; charset=utf-8",
            "Application/GraphQL-Response+Json; charset=UTF-8",
        ] {
            assert!(graphql_json_media(media));
        }
        for media in [
            "text/html",
            "text/plain",
            "application/json-invalid",
            "multipart/mixed",
        ] {
            assert!(!graphql_json_media(media));
        }
    }
    #[test]
    fn diagnostic_graphql_envelopes_report_errors_without_provider_content() {
        use crate::events::{OutboundCall, CALL_COMPLETED, CALL_FAILED, CALL_PARTIAL};
        let capture = Box::leak(Box::new(crate::events::tests::Capture::default()));
        let trace = product_os_log_trace::LogTrace::from_static(capture);
        let cases = [
            (
                serde_json::json!({"data":{"PRIVATE_KEY":"PRIVATE_VALUE"}}),
                CALL_COMPLETED.code.as_str(),
                "response_decoded",
                "no_reported_errors",
                None,
            ),
            (
                serde_json::json!({"data":{"PRIVATE_KEY":null}, "errors":[{"message":"PRIVATE_MESSAGE", "path":["PRIVATE_PATH"], "extensions":{"code":"PRIVATE_CODE"}}]}),
                CALL_PARTIAL.code.as_str(),
                "graphql_partial_data",
                "partial_data",
                Some("1"),
            ),
            (
                serde_json::json!({"errors":[{"message":"PRIVATE_MESSAGE"},{"message":"PRIVATE_SECOND"}]}),
                CALL_FAILED.code.as_str(),
                "graphql_application_errors",
                "application_errors",
                Some("2"),
            ),
            (
                serde_json::json!({"data":null, "errors":[{"message":"PRIVATE_MESSAGE"}]}),
                CALL_FAILED.code.as_str(),
                "graphql_application_errors",
                "application_errors",
                Some("1"),
            ),
            (
                serde_json::json!({"errors":"PRIVATE_NOT_ARRAY"}),
                CALL_FAILED.code.as_str(),
                "graphql_envelope_unexpected",
                "unexpected_envelope",
                None,
            ),
            (
                serde_json::json!({"data":{}, "errors":[]}),
                CALL_FAILED.code.as_str(),
                "graphql_envelope_unexpected",
                "unexpected_envelope",
                Some("0"),
            ),
            (
                serde_json::json!({"data":{}, "errors":[{"message":1}]}),
                CALL_FAILED.code.as_str(),
                "graphql_envelope_unexpected",
                "unexpected_envelope",
                Some("1"),
            ),
            (
                serde_json::json!({"data":[]}),
                CALL_FAILED.code.as_str(),
                "graphql_envelope_unexpected",
                "unexpected_envelope",
                None,
            ),
            (
                serde_json::json!({}),
                CALL_FAILED.code.as_str(),
                "graphql_envelope_unexpected",
                "unexpected_envelope",
                None,
            ),
        ];
        for (value, _, _, _, _) in &cases {
            let mut operation = OutboundCall::new(&trace, "graphql");
            operation.status(Some(200));
            operation.stage("json_response");
            operation.graphql_response(value);
            operation.finish(true);
        }
        // HTTP failures remain primary but retain the application classification.
        let mut operation = OutboundCall::new(&trace, "graphql");
        operation.status(Some(503));
        operation.stage("json_response");
        operation.graphql_response(&cases[1].0);
        operation.finish(true);
        let mut operation = OutboundCall::new(&trace, "graphql");
        operation.status(Some(200));
        operation.stage("text_response");
        operation.graphql_non_json_response();
        operation.finish(true);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), cases.len() + 2);
        for (index, (_, code, reason, outcome, errors)) in cases.iter().enumerate() {
            assert_eq!(records[index].0, *code);
            for (key, value) in [
                ("reason", *reason),
                ("graphql_outcome", *outcome),
                ("status", "200"),
            ] {
                assert!(records[index].1.iter().any(|(k, v)| k == key && v == value));
            }
            assert_eq!(
                records[index]
                    .1
                    .iter()
                    .find(|(k, _)| k == "graphql_error_count")
                    .map(|(_, v)| v.as_str()),
                *errors
            );
        }
        assert!(records[cases.len()]
            .1
            .iter()
            .any(|(k, v)| k == "reason" && v == "upstream_server_error"));
        assert!(records[cases.len()]
            .1
            .iter()
            .any(|(k, v)| k == "graphql_outcome" && v == "partial_data"));
        assert!(records
            .last()
            .unwrap()
            .1
            .iter()
            .any(|(k, v)| k == "reason" && v == "graphql_media_type_unexpected"));
        assert!(records
            .last()
            .unwrap()
            .1
            .iter()
            .any(|(k, v)| k == "graphql_data_state" && v == "uninspected"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
}
