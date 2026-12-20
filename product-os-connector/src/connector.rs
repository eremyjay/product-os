//! Connector implementation for handling API requests and workflows.

use std::prelude::v1::*;

use crate::definition::{Behaviour, Definition, InputDataAction, OutputDataAction};
use crate::ConnectorKind;
use async_trait::async_trait;
use parking_lot::Mutex;
use product_os_capabilities::{RegistryService, Service};
use product_os_log_trace::LogTrace;
use product_os_request::{Method, ProductOSClient};
use product_os_routing::BodyBytes;
use product_os_utilities::data::{Data, DataFormat, DataTransformMethod, Mapping};
use product_os_utilities::ProductOSError;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use crate::authentication::AuthenticationKind;
use crate::graphql::GraphQL;
use crate::interface::InterfaceMap;
use crate::rest::Rest;
use crate::ws::WebSocket;

/// Core connector that handles inward and outward API requests.
///
/// A `Connector` represents a single API service with its own configuration,
/// authentication, and request/response flows. It processes:
///
/// - **Inward requests**: Incoming API calls to this service
/// - **Outward requests**: Calls made to external services
/// - **Workflows**: Multi-step data transformations and service chaining
///
/// # Data Flow
///
/// ```text
/// Inward Request → Auth → Input Mapping → Process Steps → Output Mapping → Response
///                                              ↓
///                                    Outward Requests (if needed)
/// ```
///
/// # Example
///
/// ```no_run
/// # use product_os_connector::connector::Connector;
/// # use product_os_connector::Definition;
/// # fn example(definition: Definition) {
/// let connector = Connector::new(definition);
///
/// // Connector can now handle inward/outward requests
/// // via handle_inward() and handle_outward()
/// # }
/// ```
#[derive(Clone)]
pub struct Connector {
    /// The connector's configuration including flows, auth, and metadata
    definition: Definition,
    /// Unique identifier for this connector instance
    key: String,
    /// Whether the connector is enabled for processing
    enabled: bool,
    /// Whether the connector is currently active
    active: bool,
    /// Registry of other connectors that can be called in workflows
    interfaces: Option<InterfaceMap>,
    /// Consumer-owned logging/event hook.
    log_trace: LogTrace,
}

impl Connector {
    /// Creates a new connector from a definition.
    ///
    /// The connector is initialized in an enabled and active state,
    /// ready to process requests once registered with a router.
    ///
    /// # Arguments
    ///
    /// * `definition` - Complete connector configuration
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_connector::connector::Connector;
    /// # use product_os_connector::Definition;
    /// # fn example(definition: Definition) {
    /// let connector = Connector::new(definition);
    /// # }
    /// ```
    pub fn new(
        definition: Definition, /*relational_store: Option<Arc<ProductOSRelationalStore>>*/
    ) -> Self {
        Self {
            key: definition.info.identifier.clone(),
            definition,

            enabled: true,
            active: true,

            interfaces: None,
            log_trace: LogTrace::noop(),
            //relational_store
        }
    }

    /// Sets the consumer-owned event hook used for authentication outcomes.
    pub fn set_log_trace(&mut self, log_trace: LogTrace) {
        self.log_trace = log_trace;
    }

    /// Returns the explicitly injected consumer event hook.
    pub fn log_trace(&self) -> &LogTrace {
        &self.log_trace
    }

    /// Registers a shared interface map for cross-connector communication.
    ///
    /// This allows workflow steps to call methods on other connectors
    /// by referencing their identifiers.
    ///
    /// # Arguments
    ///
    /// * `interfaces` - Map of connector IDs to their interface implementations
    pub fn register_interfaces(&mut self, interfaces: Option<InterfaceMap>) {
        self.interfaces = interfaces;
    }

    /// Helper function to create a prefixed key string efficiently.
    ///
    /// This reduces memory allocations by pre-calculating the required capacity.
    ///
    /// # Arguments
    ///
    /// * `prefix` - Single character prefix (e.g., '?', '#', ':', '@')
    /// * `key` - The key to prefix
    ///
    /// # Returns
    ///
    /// A new String with the format: `{prefix}{key}`
    #[inline]
    #[allow(dead_code)]
    fn make_prefixed_key(prefix: char, key: &str) -> String {
        let mut result = String::with_capacity(1 + key.len());
        result.push(prefix);
        result.push_str(key);
        result
    }

    /// Helper function to extract value based on a prefixed key.
    ///
    /// This handles the common pattern of extracting values from different sources
    /// based on a prefix character.
    ///
    /// # Arguments
    ///
    /// * `prefixed_key` - Key with prefix (e.g., "?name", "#id", ":userId", "@field")
    /// * `params` - Path parameters map
    /// * `query` - Query string parameters map
    /// * `meta` - Metadata/headers map
    /// * `payload` - Request payload mapping
    ///
    /// # Returns
    ///
    /// Optional extracted value as String
    #[inline]
    #[allow(dead_code)]
    fn extract_prefixed_value(
        prefixed_key: &str,
        params: &BTreeMap<String, String>,
        query: &BTreeMap<String, String>,
        meta: &BTreeMap<String, String>,
        payload: &Mapping,
    ) -> Option<String> {
        if let Some(stripped) = prefixed_key.strip_prefix(':') {
            params.get(stripped).cloned()
        } else if let Some(stripped) = prefixed_key.strip_prefix('?') {
            query.get(stripped).cloned()
        } else if let Some(stripped) = prefixed_key.strip_prefix('#') {
            meta.get(stripped).cloned()
        } else if let Some(stripped) = prefixed_key.strip_prefix('@') {
            let value = payload.get_property(stripped.to_string(), Data::Nothing);
            match value {
                Data::Text(text) => Some(text),
                Data::Integer(i) => Some(i.to_string()),
                Data::Number(n) => Some(n.to_string()),
                Data::Boolean(b) => Some(b.to_string()),
                _ => None,
            }
        } else {
            None
        }
    }

    /// Returns the inward root path for this connector.
    ///
    /// The inward root is the base path where this connector accepts requests.
    /// Returns `None` if no inward endpoints are configured.
    pub fn get_inward_root(&self) -> Option<String> {
        self.definition.get_inward_root()
    }

    /// Returns the outward root path for this connector.
    ///
    /// The outward root is the base path used when making calls to external services.
    #[allow(dead_code)]
    pub fn get_outward_root(&self) -> String {
        self.definition.get_outward_root()
    }

    /// Returns an immutable reference to the connector's definition.
    pub fn get_definition(&self) -> &Definition {
        &self.definition
    }

    /// Returns a mutable reference to the connector's definition.
    ///
    /// Allows runtime modification of the connector configuration,
    /// such as updating `OpenAPI` definitions.
    pub fn get_mut_definition(&mut self) -> &mut Definition {
        &mut self.definition
    }

    /// Handles an inward API request through the configured workflow.
    ///
    /// This is the main entry point for processing incoming requests. It:
    /// 1. Matches the path against defined inward flows
    /// 2. Validates and applies authentication
    /// 3. Maps input data according to configuration
    /// 4. Executes any configured process steps (including outward calls)
    /// 5. Maps output data and returns response
    ///
    /// # Arguments
    ///
    /// * `path` - Request path (e.g., "/users/123")
    /// * `method` - HTTP method (e.g., "get", "post")
    /// * `payload` - Request body data
    /// * `query` - Query parameters from URL
    /// * `meta` - Request headers/metadata
    ///
    /// # Returns
    ///
    /// Returns `Ok((status, data))` with optional HTTP status code and response data,
    /// or `Err` if the request cannot be processed.
    ///
    /// # Errors
    ///
    /// - No matching flow path
    /// - No matching HTTP method
    /// - Authentication failure
    /// - Data transformation errors
    /// - Errors from outward service calls
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_connector::connector::Connector;
    /// # use product_os_utilities::data::Data;
    /// # use std::collections::BTreeMap;
    /// # async fn example(connector: Connector) {
    /// let result = connector.handle_inward(
    ///     "/users".to_string(),
    ///     "get".to_string(),
    ///     Data::Nothing,
    ///     BTreeMap::new(),
    ///     BTreeMap::new()
    /// ).await;
    /// # }
    /// ```
    #[allow(clippy::await_holding_lock, clippy::too_many_lines)]
    pub async fn handle_inward(
        &self,
        path: String,
        method: String,
        payload: Data,
        query: BTreeMap<String, String>,
        meta: BTreeMap<String, String>,
    ) -> Result<(Option<String>, Data), ProductOSError> {
        match self.definition.flows_inward.find(path.as_str()) {
            None => Err(ProductOSError::GenericError(String::from(
                "No matching inward flow path",
            ))),
            Some(match_result) => {
                let flow = match_result.value;
                let flow_params = match_result.params;

                match flow.methods.get(method.as_str()) {
                    None => Err(ProductOSError::GenericError(String::from(
                        "No matching inward flow method for path",
                    ))),
                    Some(method) => {
                        let auth_method = match &method.auth_method {
                            None => AuthenticationKind::None,
                            Some(am) => am.to_owned(),
                        };

                        match self.definition.authentication.get(&auth_method) {
                            None => Err(ProductOSError::GenericError(String::from(
                                "No matching authentication for inward flow path and method",
                            ))),
                            Some(auth_method) => {
                                // let settings = &method.settings;
                                let query_def = &method.query; // represented as ?
                                let params_def = &method.params; // represented as :
                                let meta_def = &method.meta; // represented as #
                                let input = &method.input;
                                let output = &method.output;
                                // let scope = &method.scopes;
                                // let feedback = &method.feedback;
                                let process = &method.process;
                                // let errors = &method.errors;

                                let original_payload_mapped = match input {
                                    // represented as @
                                    None => payload,
                                    Some(input) => {
                                        match payload
                                            .transform_and_remap_from_mapping_with_log_trace(
                                                input,
                                                None,
                                                self.log_trace(),
                                            ) {
                                            Ok(pm) => pm,
                                            Err(e) => return Err(e),
                                        }
                                    }
                                }
                                .to_mapping();

                                match auth_method
                                    .unlock_with_log_trace(
                                        &original_payload_mapped,
                                        &self.log_trace,
                                    )
                                    .await
                                {
                                    Ok(payload_mapped) => {
                                        let mut value_map = BTreeMap::new();
                                        for (key, value) in &query {
                                            match query_def {
                                                None => {
                                                    value_map.insert(
                                                        String::from("?") + key.as_str(),
                                                        value.to_owned(),
                                                    );
                                                }
                                                Some(def) => {
                                                    if def.has_property(key) {
                                                        value_map.insert(
                                                            String::from("?") + key.as_str(),
                                                            value.to_owned(),
                                                        );
                                                    }
                                                }
                                            }
                                        }

                                        for (key, value) in &meta {
                                            match meta_def {
                                                None => {
                                                    value_map.insert(
                                                        String::from("#") + key.as_str(),
                                                        value.to_owned(),
                                                    );
                                                }
                                                Some(def) => {
                                                    if def.has_property(key) {
                                                        value_map.insert(
                                                            String::from("#") + key.as_str(),
                                                            value.to_owned(),
                                                        );
                                                    }
                                                }
                                            }
                                        }

                                        let params_map = BTreeMap::new();
                                        for (key, value) in flow_params.iter() {
                                            match params_def {
                                                None => {
                                                    value_map.insert(
                                                        String::from(":") + key,
                                                        value.to_owned(),
                                                    );
                                                }
                                                Some(def) => {
                                                    if def.has_property(key) {
                                                        value_map.insert(
                                                            String::from(":") + key,
                                                            value.to_owned(),
                                                        );
                                                    }
                                                }
                                            }
                                        }

                                        value_map.extend(params_map);

                                        let (status, final_output_data) = match process {
                                            None => match output {
                                                None => (None, payload_mapped.to_owned()),
                                                Some(output) => {
                                                    match payload_mapped
                                                        .transform_and_remap_with_log_trace(
                                                            output,
                                                            Some(value_map),
                                                            self.log_trace(),
                                                        ) {
                                                        Ok(post_mapping_data) => {
                                                            (None, post_mapping_data)
                                                        }
                                                        Err(e) => return Err(e),
                                                    }
                                                }
                                            },
                                            Some(process) => {
                                                let input_data = payload_mapped.to_owned();
                                                let mut output_data = payload_mapped.to_owned();

                                                for step in &process.steps {
                                                    let step_data = match &step.input_action {
                                                        None => input_data.clone(),
                                                        Some(action) => match action {
                                                            InputDataAction::Original => {
                                                                input_data.clone()
                                                            }
                                                            InputDataAction::Output => {
                                                                output_data.clone()
                                                            }
                                                        },
                                                    };

                                                    let input_mapped = match &step.input {
                                                        None => step_data.clone(),
                                                        Some(input_mapping) => {
                                                            match step_data
                                                                .transform_and_remap_with_log_trace(
                                                                    input_mapping,
                                                                    None,
                                                                    self.log_trace(),
                                                                ) {
                                                                Ok(output) => output,
                                                                Err(e) => return Err(e),
                                                            }
                                                        }
                                                    };

                                                    match &step.handler {
                                                        None => match &step.output_action {
                                                            None => output_data = step_data,
                                                            Some(action) => match action {
                                                                OutputDataAction::Replace => {
                                                                    output_data = match &step.output {
                                                                                None => step_data,
                                                                                Some(output_mapping) => {
                                                                                    match step_data.transform_and_remap_with_log_trace(output_mapping, Some(value_map.clone()), self.log_trace()) {
                                                                                        Ok(result) => result,
                                                                                        Err(e) => return Err(e)
                                                                                    }
                                                                                }
                                                                            };
                                                                }
                                                                OutputDataAction::Augment => {
                                                                    output_data = match &step.output {
                                                                                None => step_data,
                                                                                Some(output_mapping) => {
                                                                                    match step_data.transform_and_augment_with_log_trace(output_mapping, Some(value_map.clone()), self.log_trace()) {
                                                                                        Ok(o) => o,
                                                                                        Err(e) => return Err(e)
                                                                                    }
                                                                                }
                                                                            };
                                                                }
                                                            },
                                                        },
                                                        Some(handler) => {
                                                            let connector = match &handler
                                                                .connector_identifier
                                                            {
                                                                None => self
                                                                    .definition
                                                                    .info
                                                                    .identifier
                                                                    .clone(),
                                                                Some(id) => id.to_owned(),
                                                            };

                                                            let method = handler.method.clone();

                                                            let query_data = match handler
                                                                .get_query(&self.definition)
                                                            {
                                                                Ok(query) => {
                                                                    let mut query_data =
                                                                        BTreeMap::new();

                                                                    for (
                                                                        key,
                                                                        mapped_key_prefixed,
                                                                    ) in &query
                                                                    {
                                                                        if let Some(prefix) =
                                                                            mapped_key_prefixed
                                                                                .get(0..1)
                                                                        {
                                                                            match prefix {
                                                                                ":" => {
                                                                                    match mapped_key_prefixed.strip_prefix(":") {
                                                                                        None => {}
                                                                                        Some(mapped_key) => {
                                                                                            match flow_params.get(mapped_key) {
                                                                                                None => {}
                                                                                                Some(value) => {
                                                                                                    query_data.insert(key.to_owned(), value.to_string());
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                "?" => {
                                                                                    match mapped_key_prefixed.strip_prefix("?") {
                                                                                        None => {}
                                                                                        Some(mapped_key) => {
                                                                                            match query.get(mapped_key) {
                                                                                                None => {}
                                                                                                Some(value) => {
                                                                                                    query_data.insert(key.to_owned(), value.clone());
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                "#" => {
                                                                                    match mapped_key_prefixed.strip_prefix("#") {
                                                                                        None => {}
                                                                                        Some(mapped_key) => {
                                                                                            match meta.get(mapped_key) {
                                                                                                None => {}
                                                                                                Some(value) => {
                                                                                                    query_data.insert(key.to_owned(), value.clone());
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                "@" => {
                                                                                    match mapped_key_prefixed.strip_prefix("@") {
                                                                                        None => {}
                                                                                        Some(mapped_key) => {
                                                                                            if let Data::Text(value) = original_payload_mapped.get_property(mapped_key.to_string(), Data::Nothing) { query_data.insert(key.to_owned(), value); }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                _ => {}
                                                                            }
                                                                        }
                                                                    }

                                                                    query_data
                                                                }
                                                                Err(_) => BTreeMap::new(),
                                                            };

                                                            let meta_data = match handler
                                                                .get_meta(&self.definition)
                                                            {
                                                                Ok(headers) => {
                                                                    let mut meta_data =
                                                                        BTreeMap::new();

                                                                    for (
                                                                        key,
                                                                        mapped_key_prefixed,
                                                                    ) in &headers
                                                                    {
                                                                        if let Some(prefix) =
                                                                            mapped_key_prefixed
                                                                                .get(0..1)
                                                                        {
                                                                            match prefix {
                                                                                ":" => {
                                                                                    match mapped_key_prefixed.strip_prefix(":") {
                                                                                        None => {}
                                                                                        Some(mapped_key) => {
                                                                                            match flow_params.get(mapped_key) {
                                                                                                None => {}
                                                                                                Some(value) => {
                                                                                                    meta_data.insert(key.to_owned(), value.to_string());
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                "?" => {
                                                                                    match mapped_key_prefixed.strip_prefix("?") {
                                                                                        None => {}
                                                                                        Some(mapped_key) => {
                                                                                            match query.get(mapped_key) {
                                                                                                None => {}
                                                                                                Some(value) => {
                                                                                                    meta_data.insert(key.to_owned(), value.clone());
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                "#" => {
                                                                                    match mapped_key_prefixed.strip_prefix("#") {
                                                                                        None => {}
                                                                                        Some(mapped_key) => {
                                                                                            match meta.get(mapped_key) {
                                                                                                None => {}
                                                                                                Some(value) => {
                                                                                                    meta_data.insert(key.to_owned(), value.clone());
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                "@" => {
                                                                                    match mapped_key_prefixed.strip_prefix("@") {
                                                                                        None => {}
                                                                                        Some(mapped_key) => {
                                                                                            if let Data::Text(value) = original_payload_mapped.get_property(mapped_key.to_string(), Data::Nothing) { meta_data.insert(key.to_owned(), value); }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                _ => {}
                                                                            }
                                                                        }
                                                                    }

                                                                    meta_data
                                                                }
                                                                Err(_) => BTreeMap::new(),
                                                            };

                                                            let param_data = match handler
                                                                .get_params(&self.definition)
                                                            {
                                                                Err(_) => BTreeMap::new(),
                                                                Ok(params) => {
                                                                    let mut param_data =
                                                                        BTreeMap::new();

                                                                    for (
                                                                        key,
                                                                        mapped_key_prefixed,
                                                                    ) in &params
                                                                    {
                                                                        if let Some(prefix) =
                                                                            mapped_key_prefixed
                                                                                .get(0..1)
                                                                        {
                                                                            match prefix {
                                                                                ":" => {
                                                                                    match mapped_key_prefixed.strip_prefix(":") {
                                                                                        None => {}
                                                                                        Some(mapped_key) => {
                                                                                            match flow_params.get(mapped_key) {
                                                                                                None => {}
                                                                                                Some(value) => {
                                                                                                    param_data.insert(key.to_owned(), value.to_string());
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                "?" => {
                                                                                    match mapped_key_prefixed.strip_prefix("?") {
                                                                                        None => {}
                                                                                        Some(mapped_key) => {
                                                                                            match query.get(mapped_key) {
                                                                                                None => {}
                                                                                                Some(value) => {
                                                                                                    param_data.insert(key.to_owned(), value.clone());
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                "#" => {
                                                                                    match mapped_key_prefixed.strip_prefix("#") {
                                                                                        None => {}
                                                                                        Some(mapped_key) => {
                                                                                            match meta.get(mapped_key) {
                                                                                                None => {}
                                                                                                Some(value) => {
                                                                                                    param_data.insert(key.to_owned(), value.clone());
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                "@" => {
                                                                                    match mapped_key_prefixed.strip_prefix("@") {
                                                                                        None => {}
                                                                                        Some(mapped_key) => {
                                                                                            if let Data::Text(value) = original_payload_mapped.get_property(mapped_key.to_string(), Data::Nothing) { param_data.insert(key.to_owned(), value); }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                _ => {}
                                                                            }
                                                                        }
                                                                    }

                                                                    param_data
                                                                }
                                                            };

                                                            match input_mapped.get() {
                                                                Ok(payload) => {
                                                                    match &self.interfaces {
                                                                        None => {
                                                                            let path = match &handler.name {
                                                                                None => match &handler.path {
                                                                                    None => return Err(ProductOSError::GenericError(String::from("No name or path provided outward"))),
                                                                                    Some(path) => path.to_owned()
                                                                                }
                                                                                Some(name) => {
                                                                                    match self.definition.flows_outward.get_path(name.as_str()) {
                                                                                        None => return Err(ProductOSError::GenericError(String::from("No valid path based on name"))),
                                                                                        Some(path) => path
                                                                                    }
                                                                                }
                                                                            };

                                                                            match self.handle_outward(path, method, payload, query_data, meta_data, param_data).await {
                                                                                Ok((_, result_data)) => {
                                                                                    match &step.output_action {
                                                                                        None => output_data = step_data,
                                                                                        Some(action) => {
                                                                                            match action {
                                                                                                OutputDataAction::Replace => {
                                                                                                    output_data = match &step.output {
                                                                                                        None => result_data.to_mapping(),
                                                                                                        Some(output_mapping) => {
                                                                                                            match result_data.transform_and_remap_from_mapping_with_log_trace(output_mapping, Some(value_map.clone()), self.log_trace()) {
                                                                                                                Ok(result) => result.to_mapping(),
                                                                                                                Err(e) => return Err(e)
                                                                                                            }
                                                                                                        }
                                                                                                    };
                                                                                                },
                                                                                                OutputDataAction::Augment => {
                                                                                                    output_data = match &step.output {
                                                                                                        None => result_data.to_mapping(),
                                                                                                        Some(output_mapping) => {
                                                                                                            match result_data.to_mapping().transform_and_augment_with_log_trace(output_mapping, Some(value_map.clone()), self.log_trace()) {
                                                                                                                Ok(o) => o,
                                                                                                                Err(e) => return Err(e)
                                                                                                            }
                                                                                                        }
                                                                                                    };
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                Err(e) => return Err(e)
                                                                            }
                                                                        },
                                                                        Some(interfaces) => {
                                                                            match interfaces.get(connector.as_str()) {
                                                                                None => return Err(ProductOSError::GenericError(String::from("No matching interface to call outward"))),
                                                                                Some(i) => {
                                                                                    match i.try_lock_for(Duration::from_secs(10)) {
                                                                                        None => return Err(ProductOSError::GenericError(String::from("Failed to get interface"))),
                                                                                        Some(i) => {
                                                                                            let connector = i.connector();

                                                                                            let path = match &handler.name {
                                                                                                None => match &handler.path {
                                                                                                    None => return Err(ProductOSError::GenericError(String::from("No name or path provided outward"))),
                                                                                                    Some(path) => path.to_owned()
                                                                                                }
                                                                                                Some(name) => {
                                                                                                    match connector.definition.flows_outward.get_path(name.as_str()) {
                                                                                                        None => return Err(ProductOSError::GenericError(String::from("No valid path based on name"))),
                                                                                                        Some(path) => path
                                                                                                    }
                                                                                                }
                                                                                            };

                                                                                            match connector.handle_outward(path, method, payload, query_data, meta_data, param_data).await {
                                                                                                Ok((_, result_data)) => {
                                                                                                    match &step.output_action {
                                                                                                        None => output_data = step_data,
                                                                                                        Some(action) => {
                                                                                                            match action {
                                                                                                                OutputDataAction::Replace => {
                                                                                                                    output_data = match &step.output {
                                                                                                                        None => result_data.to_mapping(),
                                                                                                                        Some(output_mapping) => {
                                                                                                                            match result_data.transform_and_remap_from_mapping_with_log_trace(output_mapping, Some(value_map.clone()), self.log_trace()) {
                                                                                                                                Ok(result) => result.to_mapping(),
                                                                                                                                Err(e) => return Err(e)
                                                                                                                            }
                                                                                                                        }
                                                                                                                    };
                                                                                                                },
                                                                                                                OutputDataAction::Augment => {
                                                                                                                    output_data = match &step.output {
                                                                                                                        None => result_data.to_mapping(),
                                                                                                                        Some(output_mapping) => {
                                                                                                                            match result_data.to_mapping().transform_and_augment_with_log_trace(output_mapping, Some(value_map.clone()), self.log_trace()) {
                                                                                                                                Ok(o) => o,
                                                                                                                                Err(e) => return Err(e)
                                                                                                                            }
                                                                                                                        }
                                                                                                                    };
                                                                                                                }
                                                                                                            }
                                                                                                        }
                                                                                                    }
                                                                                                }
                                                                                                Err(e) => return Err(e)
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                Err(e) => return Err(e),
                                                            }
                                                        }
                                                    }
                                                }

                                                let behaviour = match &method.behaviour {
                                                    None => Behaviour::Listen,
                                                    Some(b) => b.to_owned(),
                                                };

                                                match behaviour {
                                                    Behaviour::Listen => {
                                                        match output_data.get() {
                                                            Ok(pre_mapping_data) => {
                                                                match output {
                                                                    None => (None, pre_mapping_data.to_mapping()),
                                                                    Some(output) => {
                                                                        match pre_mapping_data.transform_and_remap_from_mapping_with_log_trace(output, Some(value_map.clone()), self.log_trace()) {
                                                                            Ok(post_mapping_data) => (None, post_mapping_data.to_mapping()),
                                                                            Err(e) => return Err(e)
                                                                        }
                                                                    }
                                                                }
                                                            },
                                                            Err(e) => return Err(e),
                                                        }
                                                    }
                                                    Behaviour::Notify => {
                                                        match &process.notify {
                                                            None => return Err(ProductOSError::GenericError(String::from("No connect definition found"))),
                                                            Some(notify_definition) => {
                                                                let uri = match notify_definition.get_uri(&self.definition) {
                                                                    Ok(u) => u,
                                                                    Err(e) => return Err(e)
                                                                };

                                                                let query_data = match notify_definition.get_query(&self.definition) {
                                                                    Ok(q) => q,
                                                                    Err(e) => return Err(e)
                                                                };

                                                                let header_data = match notify_definition.get_meta(&self.definition) {
                                                                    Ok(q) => q,
                                                                    Err(e) => return Err(e)
                                                                };

                                                                let method = Method::from_str(notify_definition.get_method().as_str());

                                                                let client = product_os_request::ProductOSRequestClient::new();

                                                                let mut request = client.new_request(method.clone(), uri.to_string().as_str());
                                                                request.add_params(query_data);
                                                                request.add_headers(header_data, false);

                                                                match method {
                                                                    Method::POST | Method::PATCH | Method::PUT => {
                                                                        match output_data.get() {
                                                                            Ok(pre_mapping_data) => {
                                                                                match output {
                                                                                    None => {},
                                                                                    Some(output) => {
                                                                                        match pre_mapping_data.transform_and_remap_from_mapping_with_log_trace(output, Some(value_map.clone()), self.log_trace()) {
                                                                                            Ok(post_mapping_data) => {
                                                                                                match post_mapping_data.transform(DataFormat::JSON, DataTransformMethod::Value) {
                                                                                                    Ok(json_data) => {
                                                                                                        match json_data {
                                                                                                            Data::JSON(j) => {
                                                                                                                request.set_body(BodyBytes::from(j.to_string()));
                                                                                                            }
                                                                                                            _ => return Err(ProductOSError::GenericError(String::from("Incorrect generated request format")))
                                                                                                        }
                                                                                                    }
                                                                                                    Err(e) => return Err(e)
                                                                                                }
                                                                                            },
                                                                                            Err(e) => return Err(e)
                                                                                        }
                                                                                    }
                                                                                }
                                                                            },
                                                                            Err(e) => return Err(e),
                                                                        }
                                                                    }
                                                                    _ => {}
                                                                }

                                                                match client.request(request).await {
                                                                    Ok(response) => {
                                                                        let status = response.try_status()
                                                                            .map_or_else(String::new, |s| s.to_string());

                                                                        match client.json(response).await {
                                                                            Ok(res) => (Some(status), Data::JSON(res).to_mapping()),
                                                                            Err(e) => return Err(ProductOSError::GenericError(e.to_string()))
                                                                        }
                                                                    }
                                                                    Err(e) => return Err(ProductOSError::GenericError(e.to_string()))
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        };

                                        match final_output_data.get() {
                                            Ok(final_data) => Ok((status, final_data)),
                                            Err(e) => Err(e),
                                        }
                                    }
                                    Err(e) => Err(e),
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Handles polling for async workflows or event-driven flows.
    ///
    /// Polls configured outward flows marked with "poll" method,
    /// executes them, and processes results through any defined workflows.
    ///
    /// # Arguments
    ///
    /// * `payload` - Optional initial data for the polling operation
    ///
    /// # Returns
    ///
    /// Returns the first successful poll result with status and data.
    ///
    /// # Errors
    ///
    /// Returns error if no poll methods configured or all polls fail.
    /// Handles polling operations for periodic external API calls.
    ///
    /// Iterates through all outward flows that have a "poll" method
    /// defined and executes them. Polling is typically used for:
    /// - Periodic data synchronization
    /// - Status updates from external services
    /// - Scheduled data collection
    ///
    /// # Arguments
    ///
    /// * `payload` - Optional input mapping for polling operations
    ///
    /// # Returns
    ///
    /// Returns `Ok((status, aggregated_data))` with results from all poll operations,
    /// or `Err` if critical polling operations fail.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_connector::connector::Connector;
    /// # use product_os_connector::Definition;
    /// # async fn example(connector: Connector) {
    /// // Execute all configured polling operations
    /// match connector.handle_polling(None).await {
    ///     Ok((status, data)) => {
    ///         // Process polling results
    ///     }
    ///     Err(e) => {
    ///         // Handle polling errors
    ///     }
    /// }
    /// # }
    /// ```
    #[allow(dead_code)]
    #[allow(clippy::too_many_lines)]
    pub async fn handle_polling(
        &self,
        payload: Option<Mapping>,
    ) -> Result<(Option<String>, Data), ProductOSError> {
        for (path, flow) in self.definition.flows_outward.get_all() {
            match flow.methods.get("poll") {
                None => {}
                Some(method) => {
                    let auth_method = match &method.auth_method {
                        None => AuthenticationKind::None,
                        Some(am) => am.to_owned(),
                    };

                    match self.definition.authentication.get(&auth_method) {
                        None => {}
                        Some(auth_method) => {
                            // let settings = &method.settings;
                            // let query = &method.query;
                            // let params = &method.params;
                            // let meta = &method.meta;
                            let input = &method.input;
                            let output = &method.output;
                            // let scope = &method.scopes;
                            // let feedback = &method.feedback;
                            let process = &method.process;
                            // let errors = &method.errors;

                            let payload_mapped = match payload {
                                None => Mapping::new_with_log_trace(
                                    None,
                                    Data::JSON(Value::Object(serde_json::Map::new())),
                                    &self.log_trace,
                                ),
                                Some(payload) => {
                                    let payload_pre_locked = match input {
                                        None => payload,
                                        Some(input) => {
                                            match payload.transform_and_remap_with_log_trace(
                                                input,
                                                None,
                                                self.log_trace(),
                                            ) {
                                                Ok(pm) => pm,
                                                Err(e) => return Err(e),
                                            }
                                        }
                                    };

                                    auth_method
                                        .lock_with_log_trace(&payload_pre_locked, &self.log_trace)
                                        .await
                                        .to_owned()
                                }
                            };

                            let payload_data = match payload_mapped.get() {
                                Ok(payload) => payload,
                                Err(e) => return Err(e),
                            };

                            let query_data = match method.get_query() {
                                Ok(q) => q,
                                Err(e) => return Err(e),
                            };

                            let meta_data = match method.get_meta() {
                                Ok(q) => q,
                                Err(e) => return Err(e),
                            };

                            let request_method = match &method.alternate_method {
                                None => String::from("GET"),
                                Some(m) => m.to_owned(),
                            };

                            let mut value_map = BTreeMap::new();
                            for (key, value) in &query_data {
                                value_map
                                    .insert(String::from("?") + key.as_str(), value.to_owned());
                            }
                            for (key, value) in &meta_data {
                                value_map
                                    .insert(String::from("#") + key.as_str(), value.to_owned());
                            }

                            match self
                                .handle_outward(
                                    path.to_owned(),
                                    request_method,
                                    payload_data,
                                    query_data,
                                    meta_data,
                                    BTreeMap::new(),
                                )
                                .await
                            {
                                Ok((status, response)) => {
                                    let final_output_data = match process {
                                        None => match output {
                                            None => response,
                                            Some(output_options) => {
                                                let status_match = match &status {
                                                    None => "",
                                                    Some(s) => s.as_str(),
                                                };

                                                match output_options.get(status_match) {
                                                        None => {
                                                            match output_options.get("*") {
                                                                None => response,
                                                                Some(output_default) => {
                                                                    match response.transform_and_remap_from_mapping_with_log_trace(output_default, Some(value_map.clone()), self.log_trace()) {
                                                                        Ok(post_mapping_data) => post_mapping_data,
                                                                        Err(e) => return Err(e)
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        Some(output) => {
                                                            match response.transform_and_remap_from_mapping_with_log_trace(output, Some(value_map.clone()), self.log_trace()) {
                                                                Ok(post_mapping_data) => post_mapping_data,
                                                                Err(e) => return Err(e)
                                                            }
                                                        }
                                                    }
                                            }
                                        },
                                        Some(process) => {
                                            let mut output_data = response.to_mapping();

                                            for step in &process.steps {
                                                let input_mapped = match &step.input {
                                                    None => output_data.clone(),
                                                    Some(input_mapping) => {
                                                        match output_data
                                                            .transform_and_remap_with_log_trace(
                                                                input_mapping,
                                                                None,
                                                                self.log_trace(),
                                                            ) {
                                                            Ok(mapping_data) => mapping_data,
                                                            Err(e) => return Err(e),
                                                        }
                                                    }
                                                };

                                                match &step.handler {
                                                    None => {
                                                        let output_mapped = match &step.output {
                                                            None => input_mapped,
                                                            Some(output_mapping) => {
                                                                match input_mapped.transform_and_remap_with_log_trace(output_mapping, Some(value_map.clone()), self.log_trace()) {
                                                                    Ok(result) => result,
                                                                    Err(e) => return Err(e)
                                                                }
                                                            }
                                                        };

                                                        output_data = output_mapped;
                                                    }
                                                    Some(handler) => {
                                                        let path = match &handler.name {
                                                            None => match &handler.path {
                                                                None => return Err(ProductOSError::GenericError(String::from("No name or path provided outward"))),
                                                                Some(path) => path.to_owned()
                                                            }
                                                            Some(name) => {
                                                                match self.definition.flows_outward.get_path(name.as_str()) {
                                                                    None => return Err(ProductOSError::GenericError(String::from("No valid path based on name"))),
                                                                    Some(path) => path
                                                                }
                                                            }
                                                        };

                                                        let method = handler.method.clone();

                                                        let query_data: BTreeMap<String, String> =
                                                            handler
                                                                .get_query(&self.definition)
                                                                .unwrap_or_default();

                                                        let header_data: BTreeMap<String, String> =
                                                            handler
                                                                .get_meta(&self.definition)
                                                                .unwrap_or_default();

                                                        match input_mapped.get() {
                                                            Ok(payload) => {
                                                                if let Ok((_, result_data)) = self
                                                                    .handle_outward(
                                                                        path,
                                                                        method,
                                                                        payload,
                                                                        query_data,
                                                                        header_data,
                                                                        BTreeMap::new(),
                                                                    )
                                                                    .await
                                                                {
                                                                    let output_mapped = match &step.output {
                                                                        None => result_data.to_mapping(),
                                                                        Some(output_mapping) => {
                                                                            match result_data.transform_and_remap_from_mapping_with_log_trace(output_mapping, Some(value_map.clone()), self.log_trace()) {
                                                                                Ok(result) => result.to_mapping(),
                                                                                Err(e) => return Err(e)
                                                                            }
                                                                        }
                                                                    };

                                                                    output_data = output_mapped;
                                                                }
                                                            }
                                                            Err(e) => return Err(e),
                                                        }
                                                    }
                                                }
                                            }

                                            let behaviour = match &method.behaviour {
                                                None => Behaviour::Listen,
                                                Some(b) => b.to_owned(),
                                            };

                                            match behaviour {
                                                Behaviour::Listen => match output_data.get() {
                                                    Ok(pre_mapping_data) => match output {
                                                        None => pre_mapping_data,
                                                        Some(output_options) => {
                                                            let status_match = match &status {
                                                                None => "",
                                                                Some(s) => s.as_str(),
                                                            };

                                                            match output_options.get(status_match) {
                                                                        None => {
                                                                            match output_options.get("*") {
                                                                                None => pre_mapping_data,
                                                                                Some(output_default) => {
                                                                                    match pre_mapping_data.transform_and_remap_from_mapping_with_log_trace(output_default, Some(value_map.clone()), self.log_trace()) {
                                                                                        Ok(post_mapping_data) => post_mapping_data,
                                                                                        Err(e) => return Err(e)
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                        Some(output) => {
                                                                            match pre_mapping_data.transform_and_remap_from_mapping_with_log_trace(output, Some(value_map.clone()), self.log_trace()) {
                                                                                Ok(post_mapping_data) => post_mapping_data,
                                                                                Err(e) => return Err(e)
                                                                            }
                                                                        }
                                                                    }
                                                        }
                                                    },
                                                    Err(e) => return Err(e),
                                                },
                                                Behaviour::Notify => {
                                                    match &process.notify {
                                                        None => return Err(
                                                            ProductOSError::GenericError(
                                                                String::from(
                                                                    "No connect definition found",
                                                                ),
                                                            ),
                                                        ),
                                                        Some(notify_definition) => {
                                                            let uri = match notify_definition
                                                                .get_uri(&self.definition)
                                                            {
                                                                Ok(u) => u,
                                                                Err(e) => return Err(e),
                                                            };

                                                            let query_data = match notify_definition
                                                                .get_query(&self.definition)
                                                            {
                                                                Ok(q) => q,
                                                                Err(e) => return Err(e),
                                                            };

                                                            let header_data =
                                                                match notify_definition
                                                                    .get_meta(&self.definition)
                                                                {
                                                                    Ok(q) => q,
                                                                    Err(e) => return Err(e),
                                                                };

                                                            let method = Method::from_str(
                                                                notify_definition
                                                                    .get_method()
                                                                    .as_str(),
                                                            );

                                                            let client = product_os_request::ProductOSRequestClient::new();

                                                            let mut request = client.new_request(
                                                                method.clone(),
                                                                uri.to_string().as_str(),
                                                            );
                                                            request.add_params(query_data);
                                                            request.add_headers(header_data, false);

                                                            match method {
                                                                Method::POST | Method::PATCH | Method::PUT => {
                                                                    match output_data.get() {
                                                                        Ok(pre_mapping_data) => {
                                                                            match output {
                                                                                None => pre_mapping_data,
                                                                                Some(output_options) => {
                                                                                    let status_match = match &status {
                                                                                        None => "",
                                                                                        Some(s) => s.as_str()
                                                                                    };

                                                                                    match output_options.get(status_match) {
                                                                                        None => {
                                                                                            match output_options.get("*") {
                                                                                                None => pre_mapping_data,
                                                                                                Some(output_default) => {
                                                                                                    match pre_mapping_data.transform_and_remap_from_mapping_with_log_trace(output_default, Some(value_map.clone()), self.log_trace()) {
                                                                                                        Ok(post_mapping_data) => {
                                                                                                            match post_mapping_data.transform(DataFormat::JSON, DataTransformMethod::Value) {
                                                                                                                Ok(json_data) => {
                                                                                                                    match json_data {
                                                                                                                        Data::JSON(j) => {
                                                                                                                            request.set_body(BodyBytes::from(j.to_string()));
                                                                                                                            post_mapping_data
                                                                                                                        }
                                                                                                                        _ => return Err(ProductOSError::GenericError(String::from("Incorrect generated request format")))
                                                                                                                    }
                                                                                                                }
                                                                                                                Err(e) => return Err(e)
                                                                                                            }
                                                                                                        },
                                                                                                        Err(e) => return Err(e)
                                                                                                    }
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                        Some(output) => {
                                                                                            match pre_mapping_data.transform_and_remap_from_mapping_with_log_trace(output, Some(value_map.clone()), self.log_trace()) {
                                                                                                Ok(post_mapping_data) => {
                                                                                                    match post_mapping_data.transform(DataFormat::JSON, DataTransformMethod::Value) {
                                                                                                        Ok(json_data) => {
                                                                                                            match json_data {
                                                                                                                Data::JSON(j) => {
                                                                                                                    request.set_body(BodyBytes::from(j.to_string()));
                                                                                                                    post_mapping_data
                                                                                                                }
                                                                                                                _ => return Err(ProductOSError::GenericError(String::from("Incorrect generated request format")))
                                                                                                            }
                                                                                                        }
                                                                                                        Err(e) => return Err(e)
                                                                                                    }
                                                                                                },
                                                                                                Err(e) => return Err(e)
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        },
                                                                        Err(e) => return Err(e),
                                                                    }
                                                                }
                                                                _ => return Err(ProductOSError::GenericError(String::from("Invalid request method")))
                                                            };

                                                            match client.request(request).await {
                                                                Ok(response) => {
                                                                    match client.json(response).await {
                                                                        Ok(result) => Data::JSON(result),
                                                                        Err(e) => return Err(ProductOSError::GenericError(e.to_string()))
                                                                    }
                                                                }
                                                                Err(e) => return Err(
                                                                    ProductOSError::GenericError(
                                                                        e.to_string(),
                                                                    ),
                                                                ),
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    };

                                    return Ok((status, final_output_data));
                                }
                                Err(e) => return Err(e),
                            }
                        }
                    }
                }
            }
        }

        Err(ProductOSError::GenericError(String::from(
            "No poll method found",
        )))
    }

    /// Makes an outward API call to an external service.
    ///
    /// Handles calls to external APIs configured in outward flows, including:
    /// - Authentication (OAuth, JWT, API keys, etc.)
    /// - Input data mapping
    /// - Protocol-specific request execution (REST, GraphQL, WebSocket)
    /// - Output data mapping
    /// - Status code handling
    ///
    /// # Arguments
    ///
    /// * `path` - API path to call
    /// * `method` - HTTP method or operation
    /// * `payload` - Request data
    /// * `query` - Query parameters
    /// * `meta` - Headers/metadata
    /// * `params` - Path parameters (e.g., :id)
    ///
    /// # Returns
    ///
    /// Returns `Ok((status, data))` with response status and data.
    ///
    /// # Errors
    ///
    /// - No matching outward flow
    /// - Authentication failure
    /// - Network/protocol errors
    ///
    /// Handles an outward API request to an external service.
    ///
    /// Makes calls to external APIs as part of a workflow.
    /// It matches the path against defined outward flows, applies authentication,
    /// and executes the external API call.
    ///
    /// # Arguments
    ///
    /// * `path` - Target API path on the external service
    /// * `method` - HTTP method to use (e.g., "get", "post")
    /// * `payload` - Request body data to send
    /// * `query` - Query parameters to include
    /// * `meta` - Headers/metadata for the request
    /// * `params` - Path parameters for URL construction
    ///
    /// # Returns
    ///
    /// Returns `Ok((status, response_data))` with the HTTP status and response data,
    /// or `Err` if the call fails.
    ///
    /// # Errors
    ///
    /// - No matching outward flow configuration
    /// - No matching HTTP method
    /// - Authentication failure
    /// - Network/HTTP errors
    /// - Invalid response data
    #[allow(clippy::too_many_lines)]
    pub async fn handle_outward(
        &self,
        path: String,
        method: String,
        payload: Data,
        query: BTreeMap<String, String>,
        meta: BTreeMap<String, String>,
        params: BTreeMap<String, String>,
    ) -> Result<(Option<String>, Data), ProductOSError> {
        match self.definition.flows_outward.find(path.as_str()) {
            None => Err(ProductOSError::GenericError(format!(
                "No matching outward flow path for {} called {}",
                self.definition.info.identifier, path
            ))),
            Some(match_result) => {
                let flow = match_result.value;
                // let flow_params = match_result.params;

                match flow.methods.get(method.as_str()) {
                    None => Err(ProductOSError::GenericError(String::from(
                        "No matching outward flow method for path",
                    ))),
                    Some(outward_method) => {
                        let auth_method = match &outward_method.auth_method {
                            None => AuthenticationKind::None,
                            Some(am) => am.to_owned(),
                        };

                        match self.definition.authentication.get(&auth_method) {
                            None => Err(ProductOSError::GenericError(String::from("No matching authentication for inward flow path and outward_method"))),
                            Some(auth_outward_method) => {
                                // let settings = &outward_method.settings;
                                // let query = &outward_method.query;
                                // let params = &outward_method.params;
                                // let meta = &outward_method.meta;
                                let input = &outward_method.input;
                                let output = &outward_method.output;
                                // let scope = &outward_method.scopes;
                                // let feedback = &outward_method.feedback;
                                // let process = &outward_method.process;
                                // let errors = &outward_method.errors;

                                let empty_mapping = Mapping::new_with_log_trace(None, payload, &self.log_trace);
                                let payload_locked = auth_outward_method
                                    .lock_with_log_trace(&empty_mapping, &self.log_trace)
                                    .await;

                                let payload_mapped = match input {
                                    None => payload_locked.to_owned(),
                                    Some(input) => {
                                        match payload_locked.transform_and_remap_with_log_trace(input, None, self.log_trace()) {
                                            Ok(pm) => pm,
                                            Err(e) => return Err(e)
                                        }
                                    }
                                };

                                let mut path_with_params = path.clone();
                                for (key, value) in &params {
                                    let param = String::from(":") + key;
                                    path_with_params = path_with_params.replace(&param, value);
                                }

                                let (status, result_mapped) = match outward_method.connector_kind {
                                    ConnectorKind::Rest => {
                                        match Rest::call_with_log_trace(path_with_params, method.clone(), &self.definition, &payload_mapped, self.log_trace()).await {
                                            Ok((status, data_mapped)) => (status, data_mapped),
                                            Err(e) => return Err(e)
                                        }
                                    },
                                    ConnectorKind::GraphQL => {
                                        match GraphQL::call_with_log_trace(path_with_params, method.clone(), &self.definition, &payload_mapped, self.log_trace()).await {
                                            Ok((status, data_mapped)) => (status, data_mapped),
                                            Err(e) => return Err(e)
                                        }
                                    }
                                    ConnectorKind::WebSocket => {
                                        match WebSocket::call_with_log_trace(path_with_params, method.clone(), &self.definition, &payload_mapped, self.log_trace()).await {
                                            Ok((status, data_mapped)) => (status, data_mapped),
                                            Err(e) => return Err(e)
                                        }
                                    }
                                };

                                let mut value_map = BTreeMap::new();
                                for (key, value) in &query {
                                    value_map.insert(String::from("?") + key.as_str(), value.to_owned());
                                }
                                for (key, value) in &meta {
                                    value_map.insert(String::from("#") + key.as_str(), value.to_owned());
                                }
                                for (key, value) in &params {
                                    value_map.insert(String::from(":") + key.as_str(), value.to_owned());
                                }

                                match output {
                                    None => {
                                        match result_mapped.get() {
                                            Ok(data) => Ok((status, data)),
                                            Err(e) => Err(e)
                                        }
                                    },
                                    Some(output_options) => {
                                        let status_match = match &status {
                                            None => "",
                                            Some(s) => s.as_str()
                                        };

                                        match output_options.get(status_match) {
                                            None => {
                                                match output_options.get("*") {
                                                    None => match result_mapped.get() {
                                                        Ok(data) => Ok((status, data)),
                                                        Err(e) => Err(e)
                                                    }
                                                    Some(output_default) => {
                                                        match result_mapped.transform_and_remap_with_log_trace(output_default, Some(value_map.clone()), self.log_trace()) {
                                                            Ok(output_data) => {
                                                                match output_data.get() {
                                                                    Ok(data) => Ok((status, data)),
                                                                    Err(e) => Err(e)
                                                                }
                                                            },
                                                            Err(e) => Err(e)
                                                        }
                                                    }
                                                }
                                            }
                                            Some(output) => {
                                                match result_mapped.transform_and_remap_with_log_trace(output, Some(value_map.clone()), self.log_trace()) {
                                                    Ok(output_data) => {
                                                        match output_data.get() {
                                                            Ok(data) => Ok((status, data)),
                                                            Err(e) => Err(e)
                                                        }
                                                    },
                                                    Err(e) => Err(e)
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Parses a URL query string into a key-value map.
    ///
    /// URL-decodes both keys and values, handling standard query string format.
    ///
    /// # Arguments
    ///
    /// * `query` - Raw query string (without leading `?`)
    ///
    /// # Examples
    ///
    /// ```
    /// # use product_os_connector::connector::Connector;
    /// use std::collections::BTreeMap;
    ///
    /// let result = Connector::parse_query_string("name=John&age=30");
    /// assert_eq!(result.get("name"), Some(&"John".to_string()));
    /// assert_eq!(result.get("age"), Some(&"30".to_string()));
    /// ```
    /// Parses a URL query string into a map of key-value pairs.
    ///
    /// Handles URL decoding of both keys and values. Duplicate keys
    /// will result in only the last value being retained.
    ///
    /// # Arguments
    ///
    /// * `query` - Query string to parse (e.g., "name=John&age=30")
    ///
    /// # Returns
    ///
    /// A `BTreeMap` containing the decoded query parameters.
    ///
    /// # Examples
    ///
    /// ```
    /// # use product_os_connector::connector::Connector;
    /// # use std::collections::BTreeMap;
    /// let result = Connector::parse_query_string("name=John%20Doe&age=30");
    /// assert_eq!(result.get("name"), Some(&"John Doe".to_string()));
    /// assert_eq!(result.get("age"), Some(&"30".to_string()));
    /// ```
    #[must_use]
    pub fn parse_query_string(query: &str) -> BTreeMap<String, String> {
        let mut query_pairs = BTreeMap::new();

        if query.is_empty() {
            return query_pairs;
        }

        for pair in query.split('&') {
            if pair.is_empty() {
                continue;
            }

            let mut key_value = pair.splitn(2, '=');
            let key = key_value
                .next()
                .map(|k| urlencoding::decode(k).unwrap_or_else(|_| k.to_string().into()))
                .unwrap_or_default()
                .to_string();
            let value = key_value
                .next()
                .map(|v| urlencoding::decode(v).unwrap_or_else(|_| v.to_string().into()))
                .unwrap_or_default()
                .to_string();
            query_pairs.insert(key, value);
        }

        query_pairs
    }

    /*
    pub async fn handle_error(&self, error_definition: BTreeMap<String, ErrorDefinition>, error: Data) -> Result<Data, ProductOSError> {
        Ok(Data::Nothing)
    }
    */
}

#[async_trait]
impl Service for Connector {
    async fn register(&self, _service: Arc<dyn Service>) -> RegistryService {
        std::panic!("Immutable connector not allowed to be registered")
    }

    async fn register_mut(&self, service: Arc<Mutex<dyn Service>>) -> RegistryService {
        RegistryService {
            identifier: "Connector".to_string(),
            key: self.key.clone(),
            kind: "Connector".to_string(),
            active: false,
            enabled: false,
            created_at: 0,
            updated_at: 0,
            service: None,
            service_mut: Some(service),
        }
    }

    fn identifier(&self) -> String {
        "Connector".to_string()
    }

    fn key(&self) -> String {
        self.key.clone()
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn is_active(&self) -> bool {
        self.active
    }

    async fn status(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn init_service(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn start(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn stop(&self) -> Result<(), ()> {
        todo!()
    }

    async fn restart(&self) -> Result<(), ()> {
        todo!()
    }

    async fn init_service_mut(&mut self) -> Result<(), ()> {
        Ok(())
    }

    async fn start_mut(&mut self) -> Result<(), ()> {
        Ok(())
    }

    async fn stop_mut(&mut self) -> Result<(), ()> {
        todo!()
    }

    async fn restart_mut(&mut self) -> Result<(), ()> {
        todo!()
    }
}
