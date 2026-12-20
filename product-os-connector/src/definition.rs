use std::prelude::v1::*;

use product_os_request::Uri;
use product_os_utilities::data::{Data, Mapping};
use product_os_utilities::ProductOSError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Formatter;
use std::str::FromStr;

#[cfg(feature = "definition")]
use matchit::{Match, Router};

#[cfg(feature = "openapi")]
use product_os_openapi::{Parameter, ProductOSOpenAPI, Schema, SchemaType};

#[cfg(feature = "openapi")]
use async_recursion::async_recursion;

#[cfg(feature = "openapi")]
use product_os_request::ProductOSClient;

#[cfg(feature = "connectors")]
use crate::authentication::{Authentication, AuthenticationKind};
use crate::ConnectorKind;

/// Connector definition that describes how to interact with an external API or service.
///
/// A `Definition` encapsulates all the information needed to:
/// - Connect to an external service (addresses, ports, protocols)
/// - Handle inbound requests (API endpoints that this service exposes)
/// - Make outbound requests (calls to external APIs)
/// - Authenticate with the service
/// - Transform request/response data
///
/// # Examples
///
/// ```no_run
/// use product_os_connector::Definition;
/// use serde_json::json;
///
/// let json_def = json!({
///     "info": {
///         "identifier": "my-api",
///         "title": "My API",
///         "version": "1.0.0"
///     },
///     "kind": "rest",
///     "protocol": "https",
///     "addresses": ["api.example.com"],
///     "inwardRoot": "/api/v1",
///     "outwardRoot": "/external",
///     "scopes": [],
///     "configuration": {},
///     "authentication": {
///         "methods": {}
///     },
///     "errors": {},
///     "flowsInward": {},
///     "flowsOutward": {}
/// });
///
/// let definition: Definition = serde_json::from_value(json_def).unwrap();
/// ```
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Definition {
    /// Information about the connector (identifier, title, version, etc.)
    pub info: Information,
    /// The type of connector (REST, GraphQL, WebSocket)
    pub kind: ConnectorKind,
    /// The protocol used for connections (HTTP, HTTPS, WS, WSS)
    pub protocol: Protocol,
    /// List of addresses (hosts) where the service can be reached
    pub addresses: Vec<String>,
    /// Base path for inbound requests (API endpoints this service exposes)
    pub inward_root: Option<String>,
    /// Base path for outbound requests (calls to external APIs)
    pub outward_root: Option<String>,
    /// Optional port number for connections
    pub port: Option<usize>,
    /// Scopes defining permissions and access levels
    pub scopes: Vec<Scope>,
    /// Additional configuration parameters
    pub configuration: Configuration,
    #[cfg(feature = "connectors")]
    /// Authentication configuration for this connector
    pub authentication: Authentication,
    /// Error definitions for handling service-specific errors
    pub errors: BTreeMap<String, ErrorDefinition>,
    /// Inbound flow definitions (API endpoints this service exposes)
    pub flows_inward: InwardFlows,
    /// Outbound flow definitions (calls to external APIs)
    pub flows_outward: OutwardFlows,
    /// Optional logging configuration
    pub logging: Option<Logging>,

    #[cfg(feature = "openapi")]
    open_api_url: Option<String>, // url definition
                                  // #[cfg(feature = "openapi")]
                                  // open_api_definition: Option<product_os_openapi::ProductOSOpenAPI>, // Open API definition
}

impl Definition {
    /// Returns the inward root path for this connector.
    ///
    /// The inward root is the base path for API endpoints that this service exposes.
    /// For example, if the inward root is `/api/v1`, all inbound endpoints will be
    /// prefixed with this path.
    ///
    /// # Returns
    ///
    /// `Some(String)` if an inward root is configured, `None` otherwise.
    pub fn get_inward_root(&self) -> Option<String> {
        self.inward_root.clone()
    }

    /// Returns the outward root path for this connector.
    ///
    /// The outward root is the base path for calls to external APIs. If no outward root
    /// is configured, defaults to `/`.
    ///
    /// # Returns
    ///
    /// The outward root path as a `String`, defaulting to `/` if not configured.
    pub fn get_outward_root(&self) -> String {
        match &self.outward_root {
            None => String::from("/"),
            Some(r) => r.to_owned(),
        }
    }

    /// Constructs a complete URI for inbound requests.
    ///
    /// Combines the protocol, address, port, inward root, and endpoint to create
    /// a full URI for handling incoming requests to this service's API.
    ///
    /// # Arguments
    ///
    /// * `endpoint` - Optional endpoint path to append (e.g., `/users`)
    /// * `select` - Optional index to select a specific address from the addresses list.
    ///   If `None`, a random address will be selected.
    ///
    /// # Returns
    ///
    /// * `Ok(Uri)` - The constructed URI
    /// * `Err(ProductOSError)` - If no valid address is available
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_connector::Definition;
    /// # fn example(definition: Definition) {
    /// // Get URI for the /users endpoint using the first address
    /// let uri = definition.get_inward_uri(Some("/users".to_string()), Some(0));
    /// # }
    /// ```
    pub fn get_inward_uri(
        &self,
        endpoint: Option<String>,
        select: Option<usize>,
    ) -> Result<Uri, ProductOSError> {
        let protocol = self.protocol.to_string();
        let Some(address) = self.addresses.get(match select {
            None if self.addresses.len() == 1 => 0,
            None => product_os_random::random_usize(0, self.addresses.len() - 1),
            Some(s) => s,
        }) else {
            return Err(ProductOSError::GenericError(String::from(
                "No valid address selected",
            )));
        };

        let port = match self.port {
            None => String::new(),
            Some(p) => {
                let mut port = String::from(":");
                port.push_str(p.to_string().as_str());
                port
            }
        };

        let Some(mut root) = self.get_inward_root() else {
            return Err(ProductOSError::GenericError(String::from(
                "No inward root defined",
            )));
        };

        if !root.starts_with('/') {
            root = String::from("/") + root.as_str();
        }

        let mut path = endpoint.unwrap_or_default();
        path = root + path.as_str();
        path = path.replace("//", "/");

        let uri = protocol + "://" + address.as_str() + port.as_str() + path.as_str();

        match Uri::from_str(uri.as_str()) {
            Ok(u) => Ok(u),
            Err(e) => Err(ProductOSError::GenericError(e.to_string())),
        }
    }

    /// Constructs a complete URI for outbound requests to external services.
    ///
    /// Combines the protocol, address, port, outward root, and endpoint to create
    /// a full URI for making calls to external APIs.
    ///
    /// # Arguments
    ///
    /// * `endpoint` - Optional endpoint path to append (e.g., `/data`)
    /// * `select` - Optional index to select a specific address from the addresses list.
    ///   If `None`, a random address will be selected.
    ///
    /// # Returns
    ///
    /// * `Ok(Uri)` - The constructed URI
    /// * `Err(ProductOSError)` - If no valid address is available
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_connector::Definition;
    /// # fn example(definition: Definition) {
    /// // Get URI for calling external /data endpoint
    /// let uri = definition.get_outward_uri(Some("/data".to_string()), Some(0));
    /// # }
    /// ```
    pub fn get_outward_uri(
        &self,
        endpoint: Option<String>,
        select: Option<usize>,
    ) -> Result<Uri, ProductOSError> {
        if self.addresses.is_empty() {
            return Err(ProductOSError::GenericError(String::from(
                "No outbound address configured",
            )));
        }
        let protocol = self.protocol.to_string();
        let Some(address) = self.addresses.get(match select {
            None if self.addresses.len() == 1 => 0,
            None => product_os_random::random_usize(0, self.addresses.len() - 1),
            Some(s) => s,
        }) else {
            return Err(ProductOSError::GenericError(String::from(
                "No valid address selected",
            )));
        };

        let port = match self.port {
            None => String::new(),
            Some(p) => {
                let mut port = String::from(":");
                port.push_str(p.to_string().as_str());
                port
            }
        };

        let mut root = self.get_outward_root();
        if !root.starts_with('/') {
            root = String::from("/") + root.as_str();
        }

        let mut path = endpoint.unwrap_or_default();
        path = root + path.as_str();
        path = path.replace("//", "/");

        let uri = protocol + "://" + address.as_str() + port.as_str() + path.as_str();

        match Uri::from_str(uri.as_str()) {
            Ok(u) => Ok(u),
            Err(e) => Err(ProductOSError::GenericError(e.to_string())),
        }
    }

    /// Registers remote definitions from external sources.
    ///
    /// Fetches and registers flow definitions from remote sources,
    /// such as `OpenAPI` specifications. This allows connectors to dynamically
    /// discover and configure their endpoints based on external API definitions.
    ///
    /// Currently supports:
    /// - `OpenAPI`/Swagger specifications (when the `openapi` feature is enabled)
    #[allow(clippy::unused_async)]
    pub async fn register_remote_definitions(&mut self) {
        self.register_remote_definitions_with_log_trace(&product_os_log_trace::LogTrace::noop())
            .await;
    }

    /// Registers remote definitions and reports safe outcomes to the supplied
    /// consumer hook.
    #[allow(clippy::unused_async)]
    pub async fn register_remote_definitions_with_log_trace(
        &mut self,
        log_trace: &product_os_log_trace::LogTrace,
    ) {
        #[cfg(feature = "openapi")]
        Box::pin(self.register_openapi_flows_by_uri_with_log_trace(log_trace)).await;
        #[cfg(not(feature = "openapi"))]
        let _ = log_trace;
    }

    /// Registers flows from an `OpenAPI` specification URL.
    ///
    /// Fetches an `OpenAPI` specification from the configured URL and generates
    /// inbound/outward flow definitions based on the API paths and operations
    /// defined in the spec.
    ///
    /// Only available when the `openapi` feature is enabled.
    #[cfg(feature = "openapi")]
    pub async fn register_openapi_flows_by_uri(&mut self) {
        self.register_openapi_flows_by_uri_with_log_trace(&product_os_log_trace::LogTrace::noop())
            .await;
    }

    /// Fetches an OpenAPI definition and emits a bounded completion or failure
    /// category without exposing the source URL or document contents.
    #[cfg(feature = "openapi")]
    pub async fn register_openapi_flows_by_uri_with_log_trace(
        &mut self,
        log_trace: &product_os_log_trace::LogTrace,
    ) {
        match self.open_api_url.clone() {
            None => {}
            Some(url) => {
                let mut requester = product_os_request::ProductOSRequestClient::new();
                requester.set_log_trace(log_trace.clone());
                match requester
                    .request_simple(product_os_request::Method::GET, url.as_str())
                    .await
                {
                    Ok(result) => match requester.json(result).await {
                        Ok(json) => match serde_json::from_value::<ProductOSOpenAPI>(json) {
                            Ok(oai) => {
                                match self
                                    .from_openapi_with_log_trace(oai, url.as_str(), log_trace)
                                    .await
                                {
                                    Ok(()) => crate::events::emit_definition_operation(
                                        log_trace,
                                        "openapi_definition",
                                        "completed",
                                        "none",
                                    ),
                                    Err(_) => crate::events::emit_definition_operation(
                                        log_trace,
                                        "openapi_definition",
                                        "failed",
                                        "flow_generation_failed",
                                    ),
                                }
                            }
                            Err(_) => crate::events::emit_definition_operation(
                                log_trace,
                                "openapi_definition",
                                "failed",
                                "invalid_definition",
                            ),
                        },
                        Err(_) => crate::events::emit_definition_operation(
                            log_trace,
                            "openapi_definition",
                            "failed",
                            "invalid_json",
                        ),
                    },
                    Err(_) => crate::events::emit_definition_operation(
                        log_trace,
                        "openapi_definition",
                        "failed",
                        "fetch_failed",
                    ),
                }
            }
        }
    }

    /// Parses an `OpenAPI` specification and generates flow definitions.
    ///
    /// Converts paths, operations, parameters, and schemas from an `OpenAPI` spec
    /// into connector flow definitions. This enables automatic API client/server
    /// generation from `OpenAPI`/Swagger files.
    ///
    /// # Arguments
    ///
    /// * `openapi` - The parsed `OpenAPI` specification
    /// * `openapi_url` - The URL where the `OpenAPI` spec was fetched from
    ///
    /// # Returns
    ///
    /// * `Ok(())` - If the flows were successfully generated
    /// * `Err(ProductOSError)` - If there was an error parsing the spec
    ///
    /// # Supported `OpenAPI` Versions
    ///
    /// - `OpenAPI` 2.0 (Swagger)
    /// - `OpenAPI` 3.0.x
    /// - `OpenAPI` 3.1.x
    ///
    /// Only available when the `openapi` feature is enabled.
    // https://swagger.io/specification/v2/ - 2.0
    // https://swagger.io/specification/ - 3.1.0
    #[cfg(feature = "openapi")]
    #[allow(clippy::too_many_lines)]
    pub async fn from_openapi(
        &mut self,
        openapi: ProductOSOpenAPI,
        openapi_url: &str,
    ) -> Result<(), ProductOSError> {
        self.from_openapi_with_log_trace(
            openapi,
            openapi_url,
            &product_os_log_trace::LogTrace::noop(),
        )
        .await
    }

    /// Converts a definition with the caller's diagnostic hook at route insertion boundaries.
    #[cfg(feature = "openapi")]
    #[allow(clippy::too_many_lines)]
    pub async fn from_openapi_with_log_trace(
        &mut self,
        openapi: ProductOSOpenAPI,
        openapi_url: &str,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> Result<(), ProductOSError> {
        let (openapi_schemas, openapi_parameter_schemas) = match &openapi.components {
            None => match &openapi.definitions {
                None => (BTreeMap::new(), BTreeMap::new()),
                Some(definitions) => (definitions.to_owned(), BTreeMap::new()),
            },
            Some(components) => {
                let schemas = match &components.schemas {
                    None => BTreeMap::new(),
                    Some(schemas) => schemas.to_owned(),
                };

                let parameters = match &components.parameters {
                    None => BTreeMap::new(),
                    Some(parameters) => parameters.to_owned(),
                };

                (schemas, parameters)
            }
        };

        self.kind = ConnectorKind::Rest;

        self.info.title = Some(openapi.info.title.clone());

        self.info.description.clone_from(&openapi.info.description);
        self.info.version = match openapi.info.description {
            None => String::from("1.0.0"),
            Some(version) => version.clone(),
        };

        match openapi.info.contact {
            None => {}
            Some(contact) => {
                self.info.contact_name.clone_from(&contact.name);
                self.info.contact_email = Some(contact.email.clone());
                self.info.contact_url.clone_from(&contact.url);
            }
        }

        // Set outward root url
        match openapi.host {
            None => match openapi.servers {
                None => {}
                Some(servers) => {
                    for server in servers {
                        if let Ok(uri) = Uri::from_str(server.url.as_str()) {
                            match uri.host() {
                                None => {}
                                Some(host) => {
                                    self.addresses.push(host.to_string());
                                }
                            }

                            self.outward_root = Some(uri.path().to_string());

                            if uri.scheme().is_some() {
                                self.protocol = Protocol::HTTPS;
                            }

                            if let Some(port) = uri.port() {
                                self.port = Some(usize::from(port.as_u16()));
                            }
                        }
                    }
                }
            },
            Some(host) => {
                self.addresses.push(host);

                match openapi.schemes {
                    None => {}
                    Some(schemes) => {
                        if !schemes.is_empty() {
                            self.protocol = Protocol::HTTPS;
                        }
                    }
                }

                if let Some(base_path) = openapi.base_path {
                    self.outward_root = Some(base_path);
                }
            }
        }

        let mut operations: BTreeMap<String, product_os_openapi::Operation> = BTreeMap::new();

        match openapi.paths {
            None => {}
            Some(paths) => {
                let mut paths_vector: Vec<_> = paths.into_iter().collect();
                paths_vector.sort_by(|x, y| {
                    x.0.matches('/')
                        .count()
                        .cmp(&y.0.matches('/').count())
                        .reverse()
                });

                for (path, path_items) in paths_vector {
                    let mut outward_methods = BTreeMap::new();
                    let path = Definition::brace_to_colon_parameters(path.as_str());

                    match path_items.get {
                        None => {}
                        Some(operation) => {
                            let outward_method = Definition::openapi_operation_to_outward_method(
                                &operation,
                                &openapi_schemas,
                                &openapi_parameter_schemas,
                                openapi_url,
                            )
                            .await;

                            match &outward_method {
                                Ok(om) => {
                                    match &om.identifier {
                                        None => {}
                                        Some(id) => {
                                            operations.insert(id.to_owned(), operation);
                                        }
                                    }

                                    let method = String::from("get");
                                    outward_methods.insert(method.clone(), om.to_owned());
                                }
                                Err(e) => return Err(e.to_owned()),
                            }
                        }
                    }

                    match path_items.put {
                        None => {}
                        Some(operation) => {
                            let outward_method = Definition::openapi_operation_to_outward_method(
                                &operation,
                                &openapi_schemas,
                                &openapi_parameter_schemas,
                                openapi_url,
                            )
                            .await;

                            match &outward_method {
                                Ok(om) => {
                                    match &om.identifier {
                                        None => {}
                                        Some(id) => {
                                            operations.insert(id.to_owned(), operation);
                                        }
                                    }

                                    let method = String::from("put");
                                    outward_methods.insert(method.clone(), om.to_owned());
                                }
                                Err(e) => return Err(e.to_owned()),
                            }
                        }
                    }

                    match path_items.post {
                        None => {}
                        Some(operation) => {
                            let outward_method = Definition::openapi_operation_to_outward_method(
                                &operation,
                                &openapi_schemas,
                                &openapi_parameter_schemas,
                                openapi_url,
                            )
                            .await;

                            match &outward_method {
                                Ok(om) => {
                                    match &om.identifier {
                                        None => {}
                                        Some(id) => {
                                            operations.insert(id.to_owned(), operation);
                                        }
                                    }

                                    let method = String::from("post");
                                    outward_methods.insert(method.clone(), om.to_owned());
                                }
                                Err(e) => return Err(e.to_owned()),
                            }
                        }
                    }

                    match path_items.delete {
                        None => {}
                        Some(operation) => {
                            let outward_method = Definition::openapi_operation_to_outward_method(
                                &operation,
                                &openapi_schemas,
                                &openapi_parameter_schemas,
                                openapi_url,
                            )
                            .await;

                            match &outward_method {
                                Ok(om) => {
                                    match &om.identifier {
                                        None => {}
                                        Some(id) => {
                                            operations.insert(id.to_owned(), operation);
                                        }
                                    }

                                    let method = String::from("delete");
                                    outward_methods.insert(method.clone(), om.to_owned());
                                }
                                Err(e) => return Err(e.to_owned()),
                            }
                        }
                    }

                    match path_items.options {
                        None => {}
                        Some(operation) => {
                            let outward_method = Definition::openapi_operation_to_outward_method(
                                &operation,
                                &openapi_schemas,
                                &openapi_parameter_schemas,
                                openapi_url,
                            )
                            .await;

                            match &outward_method {
                                Ok(om) => {
                                    match &om.identifier {
                                        None => {}
                                        Some(id) => {
                                            operations.insert(id.to_owned(), operation);
                                        }
                                    }

                                    let method = String::from("options");
                                    outward_methods.insert(method.clone(), om.to_owned());
                                }
                                Err(e) => return Err(e.to_owned()),
                            }
                        }
                    }

                    match path_items.head {
                        None => {}
                        Some(operation) => {
                            let outward_method = Definition::openapi_operation_to_outward_method(
                                &operation,
                                &openapi_schemas,
                                &openapi_parameter_schemas,
                                openapi_url,
                            )
                            .await;

                            match &outward_method {
                                Ok(om) => {
                                    match &om.identifier {
                                        None => {}
                                        Some(id) => {
                                            operations.insert(id.to_owned(), operation);
                                        }
                                    }

                                    let method = String::from("head");
                                    outward_methods.insert(method.clone(), om.to_owned());
                                }
                                Err(e) => return Err(e.to_owned()),
                            }
                        }
                    }

                    match path_items.patch {
                        None => {}
                        Some(operation) => {
                            let outward_method = Definition::openapi_operation_to_outward_method(
                                &operation,
                                &openapi_schemas,
                                &openapi_parameter_schemas,
                                openapi_url,
                            )
                            .await;

                            match &outward_method {
                                Ok(om) => {
                                    match &om.identifier {
                                        None => {}
                                        Some(id) => {
                                            operations.insert(id.to_owned(), operation);
                                        }
                                    }

                                    let method = String::from("patch");
                                    outward_methods.insert(method.clone(), om.to_owned());
                                }
                                Err(e) => return Err(e.to_owned()),
                            }
                        }
                    }

                    match path_items.trace {
                        None => {}
                        Some(operation) => {
                            let outward_method = Definition::openapi_operation_to_outward_method(
                                &operation,
                                &openapi_schemas,
                                &openapi_parameter_schemas,
                                openapi_url,
                            )
                            .await;

                            match &outward_method {
                                Ok(om) => {
                                    match &om.identifier {
                                        None => {}
                                        Some(id) => {
                                            operations.insert(id.to_owned(), operation);
                                        }
                                    }

                                    let method = String::from("trace");
                                    outward_methods.insert(method.clone(), om.to_owned());
                                }
                                Err(e) => return Err(e.to_owned()),
                            }
                        }
                    }

                    self.flows_outward.add_flow_with_log_trace(path.clone(), OutwardFlow {
                        name: None,
                        description: None,
                        path: path.clone(),
                        methods: outward_methods.clone()
                    }, log_trace).map_err(|_| ProductOSError::GenericError(String::from("OpenAPI route insertion failed; definition may be partially applied")))?;
                }
            }
        }

        match openapi.security {
            None => {}
            Some(_security_settings) => {}
        }

        match openapi.components {
            None => {}
            Some(_components) => {}
        }

        Ok(())
    }

    #[cfg(feature = "openapi")]
    async fn openapi_operation_to_outward_method(
        operation: &product_os_openapi::Operation,
        schemas: &BTreeMap<String, Schema>,
        parameter_schemas: &BTreeMap<String, Parameter>,
        openapi_url: &str,
    ) -> Result<OutwardMethod, ProductOSError> {
        let identifier = operation.operation_id.clone();
        let name = operation.summary.clone();
        let description = operation.description.clone();

        let mut outward_method = OutwardMethod {
            identifier,
            name,
            description,
            connector_kind: ConnectorKind::Rest,
            alternate_method: None,
            behaviour: None,
            #[cfg(feature = "connectors")]
            auth_method: None,
            settings: None,
            meta: None,
            input: None,
            input_content_type: None,
            output: None,
            output_content_type: None,
            query: None,
            params: None,
            scopes: None,
            errors: None,
            sample: None,
            process: None,
            feedback: None,
        };

        let mut value_map: BTreeMap<String, String> = BTreeMap::new();

        match &operation.parameters {
            None => {}
            Some(parameters) => {
                for parameter in parameters {
                    match Definition::openapi_parameter_to_data(
                        parameter,
                        schemas,
                        parameter_schemas,
                        &mut value_map,
                        &mut outward_method,
                        openapi_url,
                    )
                    .await
                    {
                        Ok(()) => {}
                        Err(e) => return Err(e),
                    };
                }
            }
        }

        match &operation.request_body {
            None => {}
            Some(request_body) => {
                for (content_type, body) in &request_body.content {
                    match &body.schema {
                        None => {}
                        Some(schema) => {
                            match Definition::openapi_schema_to_data(
                                schema,
                                Some(content_type.as_str()),
                                schemas,
                                &mut value_map,
                                openapi_url,
                            )
                            .await
                            {
                                Ok(input_data) => {
                                    match input_data {
                                        None => { /* Do nothing */ }
                                        Some(input) => {
                                            outward_method.input = Some(Mapping::new_value(input));
                                        }
                                    }
                                }
                                Err(e) => return Err(e),
                            }
                        }
                    }
                }
            }
        }

        match &operation.responses {
            None => {}
            Some(responses) => {
                let mut response_outputs = outward_method.output.clone().unwrap_or_default();

                for (code, body) in responses {
                    match &body.content {
                        None => {}
                        Some(body_content) => {
                            for (content_type, response_kind) in body_content {
                                match &response_kind.schema {
                                    None => {}
                                    Some(schema) => {
                                        match Definition::openapi_schema_to_data(
                                            schema,
                                            Some(content_type.as_str()),
                                            schemas,
                                            &mut value_map,
                                            openapi_url,
                                        )
                                        .await
                                        {
                                            Ok(output_data) => {
                                                match output_data {
                                                    None => { /* Do nothing */ }
                                                    Some(output) => {
                                                        response_outputs.insert(
                                                            code.to_owned(),
                                                            Mapping::new_value(output),
                                                        );
                                                        outward_method.output =
                                                            Some(response_outputs.clone());
                                                    }
                                                }
                                            }
                                            Err(e) => return Err(e),
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let _ = operation.callbacks.is_none();

        if operation.security.is_some() {
            // Security requirements defined
        }

        Ok(outward_method)
    }

    #[cfg(feature = "openapi")]
    fn brace_to_colon_parameters(path: &str) -> String {
        let path_var_regex = regex::Regex::new("[{]([$!@#%^&*a-zA-Z0-9]+)[}]").unwrap();

        let mut path = path.to_string();
        for matches in path_var_regex.captures_iter(path.clone().as_str()) {
            path = path.replace(&matches[0], (String::from(":") + &matches[1]).as_str());
        }

        path
    }

    #[cfg(feature = "openapi")]
    #[async_recursion]
    #[allow(clippy::too_many_lines)]
    async fn openapi_schema_to_data(
        schema: &Schema,
        _content_type: Option<&'async_recursion str>,
        schemas: &BTreeMap<String, Schema>,
        value_map: &mut BTreeMap<String, String>,
        openapi_url: &str,
    ) -> Result<Option<Data>, ProductOSError> {
        let schema = match &schema.reference {
            None => schema.to_owned(),
            Some(reference) => {
                let reference_path = reference.split('/').collect::<Vec<&str>>();

                if reference.starts_with('#') {
                    if reference_path.len() == 4 {
                        if *reference_path.get(1).unwrap() == "components"
                            && *reference_path.get(2).unwrap() == "schemas"
                        {
                            let schema_name = (*reference_path.get(3).unwrap()).to_string();

                            match schemas.get(&schema_name) {
                                None => {
                                    return Err(ProductOSError::GenericError(format!(
                                        "Invalid schema name provided: {schema_name}"
                                    )))
                                }
                                Some(referenced_schema) => referenced_schema.to_owned(),
                            }
                        } else {
                            return Err(ProductOSError::GenericError(format!(
                                "Invalid path provided: {reference}"
                            )));
                        }
                    } else if reference_path.len() == 3 {
                        if *reference_path.get(1).unwrap() == "definitions" {
                            let schema_name = (*reference_path.get(2).unwrap()).to_string();

                            match schemas.get(&schema_name) {
                                None => {
                                    return Err(ProductOSError::GenericError(format!(
                                        "Invalid schema name provided: {schema_name}"
                                    )))
                                }
                                Some(referenced_schema) => referenced_schema.to_owned(),
                            }
                        } else {
                            return Err(ProductOSError::GenericError(format!(
                                "Invalid path provided: {reference}"
                            )));
                        }
                    } else {
                        return Err(ProductOSError::GenericError(format!(
                            "Invalid path provided: {reference}"
                        )));
                    }
                } else {
                    let requester = product_os_request::ProductOSRequestClient::new();

                    let openapi_url_parts = openapi_url.split('/').collect::<Vec<&str>>();

                    let protocol = openapi_url_parts.first().unwrap();
                    let host = openapi_url_parts.get(1).unwrap();

                    let schema_url = (*protocol).to_string() + host + reference.as_str();

                    match requester
                        .request_simple(product_os_request::Method::GET, schema_url.as_str())
                        .await
                    {
                        Ok(result) => match requester.json(result).await {
                            Ok(json) => match serde_json::from_value::<Schema>(json) {
                                Ok(schema) => schema,
                                Err(_) => {
                                    return Err(ProductOSError::GenericError(format!(
                                        "Invalid path provided: {reference}"
                                    )))
                                }
                            },
                            Err(_) => {
                                return Err(ProductOSError::GenericError(format!(
                                    "Invalid path provided: {reference}"
                                )))
                            }
                        },
                        Err(_) => {
                            return Err(ProductOSError::GenericError(format!(
                                "Invalid path provided: {reference}"
                            )))
                        }
                    }
                }
            }
        };

        match &schema.all_of {
            None => match &schema.kind {
                None => {
                    return Err(ProductOSError::GenericError(format!(
                        "Invalid schema missing type: {schema:?}"
                    )))
                }
                Some(kind) => match kind {
                    SchemaType::Object => {
                        let mut map = serde_json::Map::new();

                        match &schema.properties {
                            None => {}
                            Some(properties) => {
                                for (property_id, property_schema) in properties {
                                    let name = property_id.to_owned();

                                    let mut map_described = serde_json::Map::new();

                                    match &property_schema.description {
                                        None => {}
                                        Some(desc) => {
                                            map_described.insert(
                                                String::from("description"),
                                                serde_json::Value::String(desc.to_owned()),
                                            );
                                        }
                                    }

                                    match &property_schema.kind {
                                        None => {}
                                        Some(kind) => {
                                            map_described.insert(
                                                String::from("type"),
                                                serde_json::Value::String(kind.to_string()),
                                            );
                                        }
                                    }

                                    match &property_schema.min_items {
                                        None => {}
                                        Some(min) => {
                                            map_described.insert(
                                                String::from("min_items"),
                                                serde_json::Value::Number(
                                                    serde_json::Number::from(min.to_owned()),
                                                ),
                                            );
                                        }
                                    }

                                    match &property_schema.min_length {
                                        None => {}
                                        Some(min) => {
                                            map_described.insert(
                                                String::from("min_length"),
                                                serde_json::Value::Number(
                                                    serde_json::Number::from(min.to_owned()),
                                                ),
                                            );
                                        }
                                    }

                                    match &property_schema.required {
                                        None => {}
                                        Some(required_items) => {
                                            if required_items.contains(property_id) {
                                                map_described.insert(
                                                    String::from("required"),
                                                    serde_json::Value::Bool(true),
                                                );
                                            }
                                        }
                                    }

                                    value_map.insert(name.clone(), format!("@{name}"));
                                    map.insert(
                                        name.clone(),
                                        serde_json::Value::Object(map_described),
                                    );
                                }
                            }
                        }

                        let object = serde_json::Value::Object(map);
                        let json = Data::JSON(object);

                        let output_data = json;
                        Ok(Some(output_data))
                    }
                    SchemaType::Array => {
                        let mut map = serde_json::Map::new();

                        map.insert(
                            String::from("type"),
                            serde_json::Value::String(kind.to_string()),
                        );

                        match &schema.items {
                            None => {}
                            Some(items) => {
                                match Definition::openapi_schema_to_data(
                                    items,
                                    None,
                                    schemas,
                                    value_map,
                                    openapi_url,
                                )
                                .await
                                {
                                    Ok(items) => {
                                        if let Some(Data::JSON(serde_json::Value::Object(
                                            schema_map,
                                        ))) = items
                                        {
                                            for (property, value) in schema_map {
                                                map.insert(format!("item_{property}"), value);
                                            }
                                        }
                                    }
                                    Err(e) => return Err(e),
                                }
                            }
                        }

                        let object = serde_json::Value::Object(map);
                        let json = Data::JSON(object);

                        let output_data = json;
                        Ok(Some(output_data))
                    }
                    _ => {
                        let mut map = serde_json::Map::new();

                        map.insert(
                            String::from("type"),
                            serde_json::Value::String(kind.to_string()),
                        );

                        match &schema.format {
                            None => {}
                            Some(format) => {
                                map.insert(
                                    String::from("format"),
                                    serde_json::Value::String(format.clone()),
                                );
                            }
                        }

                        let object = serde_json::Value::Object(map);
                        let json = Data::JSON(object);

                        let output_data = json;
                        Ok(Some(output_data))
                    }
                },
            },
            Some(schemas_composed) => {
                let mut composed_schema =
                    Data::JSON(serde_json::Value::Object(serde_json::Map::new()));

                for schema_to_compose in schemas_composed {
                    match Definition::openapi_schema_to_data(
                        schema_to_compose,
                        None,
                        schemas,
                        value_map,
                        openapi_url,
                    )
                    .await
                    {
                        Ok(data) => match data {
                            None => {}
                            Some(data) => match composed_schema.augment(&data) {
                                Ok(result) => composed_schema = result,
                                Err(e) => return Err(e),
                            },
                        },
                        Err(_e) => {
                            return Err(ProductOSError::GenericError(format!(
                            "Problem with definition of composition schema: {schema_to_compose:?}"
                        )))
                        }
                    };
                }

                Ok(Some(composed_schema))
            }
        }
    }

    #[cfg(feature = "openapi")]
    #[async_recursion]
    #[allow(clippy::too_many_lines)]
    async fn openapi_parameter_to_data(
        parameter: &Parameter,
        schemas: &BTreeMap<String, Schema>,
        parameter_schemas: &BTreeMap<String, Parameter>,
        value_map: &mut BTreeMap<String, String>,
        outward_method: &mut OutwardMethod,
        openapi_url: &str,
    ) -> Result<(), ProductOSError> {
        let parameter = match &parameter.reference {
            Some(reference) => {
                let reference_path = reference.split('/').collect::<Vec<&str>>();

                if reference.starts_with('#') {
                    if reference_path.len() == 4 {
                        if *reference_path.get(1).unwrap() == "components"
                            && *reference_path.get(2).unwrap() == "parameters"
                        {
                            let parameter_name = (*reference_path.get(3).unwrap()).to_string();

                            match parameter_schemas.get(&parameter_name) {
                                None => {
                                    return Err(ProductOSError::GenericError(format!(
                                        "Invalid parameter name provided: {parameter_name}"
                                    )))
                                }
                                Some(referenced_parameter) => referenced_parameter.to_owned(),
                            }
                        } else {
                            return Err(ProductOSError::GenericError(format!(
                                "Invalid path provided: {reference}"
                            )));
                        }
                    } else if reference_path.len() == 3 {
                        if *reference_path.get(1).unwrap() == "definitions" {
                            let parameter_name = (*reference_path.get(2).unwrap()).to_string();

                            match parameter_schemas.get(&parameter_name) {
                                None => {
                                    return Err(ProductOSError::GenericError(format!(
                                        "Invalid parameter name provided: {parameter_name}"
                                    )))
                                }
                                Some(referenced_parameter) => referenced_parameter.to_owned(),
                            }
                        } else {
                            return Err(ProductOSError::GenericError(format!(
                                "Invalid path provided: {reference}"
                            )));
                        }
                    } else {
                        return Err(ProductOSError::GenericError(format!(
                            "Invalid path provided: {reference}"
                        )));
                    }
                } else {
                    let requester = product_os_request::ProductOSRequestClient::new();

                    let openapi_url_parts = openapi_url.split('/').collect::<Vec<&str>>();

                    let protocol = openapi_url_parts.first().unwrap();
                    let host = openapi_url_parts.get(1).unwrap();

                    let parameter_url = (*protocol).to_string() + host + reference.as_str();

                    match requester
                        .request_simple(product_os_request::Method::GET, parameter_url.as_str())
                        .await
                    {
                        Ok(result) => match requester.json(result).await {
                            Ok(json) => match serde_json::from_value::<Parameter>(json) {
                                Ok(parameter) => parameter,
                                Err(_) => {
                                    return Err(ProductOSError::GenericError(format!(
                                        "Invalid path provided: {reference}"
                                    )))
                                }
                            },
                            Err(_) => {
                                return Err(ProductOSError::GenericError(format!(
                                    "Invalid path provided: {reference}"
                                )))
                            }
                        },
                        Err(_) => {
                            return Err(ProductOSError::GenericError(format!(
                                "Invalid path provided: {reference}"
                            )))
                        }
                    }
                }
            }
            None => parameter.to_owned(),
        };

        let name = match &parameter.name {
            None => {
                return Err(ProductOSError::GenericError(format!(
                    "OpenAPI error: Name required for parameter: {parameter:?}"
                )))
            }
            Some(name) => name.to_owned(),
        };

        let description = match &parameter.description {
            None => String::new(),
            Some(desc) => desc.to_owned(),
        };

        let required: bool = parameter.required.unwrap_or_default();

        let deprecated: bool = parameter.deprecated.unwrap_or_default();

        let allow_empty: bool = parameter.allow_empty_value.unwrap_or_default();

        let mut map = serde_json::Map::new();

        let mut map_described = serde_json::Map::new();

        match &parameter.schema {
            None => {}
            Some(schema) => {
                match Definition::openapi_schema_to_data(
                    schema,
                    None,
                    schemas,
                    value_map,
                    openapi_url,
                )
                .await
                {
                    Ok(data) => {
                        if let Some(Data::JSON(serde_json::Value::Object(schema_map))) = data {
                            for (property, value) in schema_map {
                                map_described.insert(property, value);
                            }
                        }
                    }
                    Err(e) => return Err(e),
                };
            }
        }

        // parameter.schema - ignore
        // parameter.allow_reserved - ignore
        // parameter.example - ignore

        let location = match &parameter.location {
            None => String::from("path"),
            Some(loc) => loc.to_owned(),
        };

        match location.as_str() {
            "query" => {
                map_described.insert(
                    String::from("description"),
                    serde_json::Value::String(description),
                );
                map_described.insert(String::from("required"), serde_json::Value::Bool(required));
                map_described.insert(
                    String::from("deprecated"),
                    serde_json::Value::Bool(deprecated),
                );
                map_described.insert(
                    String::from("allow_empty"),
                    serde_json::Value::Bool(allow_empty),
                );

                map.insert(name.clone(), serde_json::Value::Object(map_described));

                let object = serde_json::Value::Object(map);
                let mut json = Data::JSON(object);

                match &outward_method.query {
                    None => {}
                    Some(existing_map) => match &existing_map.map {
                        None => {}
                        Some(data) => {
                            json = match json.augment(data) {
                                Ok(augmented) => augmented,
                                Err(_e) => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "OpenAPI error: data structure invalid for parameter",
                                    )))
                                }
                            }
                        }
                    },
                }

                outward_method.query = Some(Mapping::new_value(json));
                value_map.insert(name.clone(), format!("?{name}"));

                Ok(())
            }
            "header" => {
                map_described.insert(
                    String::from("description"),
                    serde_json::Value::String(description),
                );
                map_described.insert(String::from("required"), serde_json::Value::Bool(required));
                map_described.insert(
                    String::from("deprecated"),
                    serde_json::Value::Bool(deprecated),
                );
                map_described.insert(
                    String::from("allow_empty"),
                    serde_json::Value::Bool(allow_empty),
                );

                map.insert(name.clone(), serde_json::Value::Object(map_described));

                let object = serde_json::Value::Object(map);
                let mut json = Data::JSON(object);

                match &outward_method.meta {
                    None => {}
                    Some(existing_map) => match &existing_map.map {
                        None => {}
                        Some(data) => {
                            json = match json.augment(data) {
                                Ok(augmented) => augmented,
                                Err(_e) => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "OpenAPI error: data structure invalid for parameter",
                                    )))
                                }
                            }
                        }
                    },
                }

                outward_method.meta = Some(Mapping::new_value(json));
                value_map.insert(name.clone(), format!("#{name}"));

                Ok(())
            }
            "path" => {
                map_described.insert(
                    String::from("description"),
                    serde_json::Value::String(description),
                );
                map_described.insert(String::from("required"), serde_json::Value::Bool(required));
                map_described.insert(
                    String::from("deprecated"),
                    serde_json::Value::Bool(deprecated),
                );
                map_described.insert(
                    String::from("allow_empty"),
                    serde_json::Value::Bool(allow_empty),
                );

                map.insert(name.clone(), serde_json::Value::Object(map_described));

                let object = serde_json::Value::Object(map);
                let mut json = Data::JSON(object);

                match &outward_method.params {
                    None => {}
                    Some(existing_map) => match &existing_map.map {
                        None => {}
                        Some(data) => {
                            json = match json.augment(data) {
                                Ok(augmented) => augmented,
                                Err(_e) => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "OpenAPI error: data structure invalid for parameter",
                                    )))
                                }
                            }
                        }
                    },
                }

                outward_method.params = Some(Mapping::new_value(json));
                value_map.insert(name.clone(), format!(":{name}"));

                Ok(())
            }
            "cookie" => {
                // No action required for now

                Ok(())
            }
            "body" => {
                /*
                map_described.insert(String::from("_description"), serde_json::Value::String(description));
                map_described.insert(String::from("_required"), serde_json::Value::Bool(required));
                map_described.insert(String::from("_deprecated"), serde_json::Value::Bool(deprecated));
                map_described.insert(String::from("_allow_empty"), serde_json::Value::Bool(allow_empty));
                */

                map.insert(name.clone(), serde_json::Value::Object(map_described));

                let object = serde_json::Value::Object(map);
                let mut json = Data::JSON(object);

                match &outward_method.input {
                    None => {}
                    Some(existing_map) => match &existing_map.map {
                        None => {}
                        Some(data) => {
                            json = match json.augment(data) {
                                Ok(augmented) => augmented,
                                Err(_e) => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "OpenAPI error: data structure invalid for parameter",
                                    )))
                                }
                            }
                        }
                    },
                }

                outward_method.input = Some(Mapping::new_value(json));
                value_map.insert(name.clone(), format!("@{name}"));

                Ok(())
            }
            _ => Err(ProductOSError::GenericError(String::from(
                "Unknown parameter location",
            ))),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Logging {
    pub fatal: Option<Mapping>,
    pub error: Option<Mapping>,
    pub warn: Option<Mapping>,
    pub info: Option<Mapping>,
    pub verbose: Option<Mapping>,
    pub debug: Option<Mapping>,
    pub trace: Option<Mapping>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InwardFlows {
    flows: BTreeMap<String, InwardFlow>,
    default: Option<InwardFlow>,

    #[serde(skip)]
    router: Router<InwardFlow>,
}

impl InwardFlows {
    #[allow(clippy::wrong_self_convention, clippy::new_ret_no_self)]
    pub fn new(&mut self) {
        self.router = Router::new();
    }

    pub fn add_flow(&mut self, name: String, flow: InwardFlow) {
        let _ = self.add_flow_with_log_trace(name, flow, &product_os_log_trace::LogTrace::noop());
    }

    /// Adds an entry and reports its actual insertion result without exposing paths.
    pub fn add_flow_with_log_trace(
        &mut self,
        _name: String,
        flow: InwardFlow,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> Result<(), matchit::InsertError> {
        self.add_entries_with_log_trace(std::iter::once(flow), log_trace)
    }

    pub fn add_flows(&mut self, flows: BTreeMap<String, InwardFlow>) {
        let _ = self.add_flows_with_log_trace(flows, &product_os_log_trace::LogTrace::noop());
    }

    /// Attempts all entries; returns the first insertion error after emitting totals.
    pub fn add_flows_with_log_trace(
        &mut self,
        flows: BTreeMap<String, InwardFlow>,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> Result<(), matchit::InsertError> {
        self.add_entries_with_log_trace(flows.into_values(), log_trace)
    }

    fn add_entries_with_log_trace(
        &mut self,
        flows: impl Iterator<Item = InwardFlow>,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> Result<(), matchit::InsertError> {
        let started = std::time::Instant::now();
        let mut counts = crate::events::RouteCounts::default();
        let mut first_error = None;
        for flow in flows {
            counts.attempted += 1;
            // Preserve the existing configuration-update semantics even if runtime insertion fails.
            self.flows.insert(flow.path.clone(), flow.clone());
            if flow.path.starts_with("/*") || flow.path.starts_with('*') {
                self.default = Some(flow);
                counts.fallbacks += 1;
                continue;
            }
            match self.router.insert(flow.path.clone(), flow) {
                Ok(()) => counts.registered += 1,
                Err(error) => {
                    counts.rejected += 1;
                    crate::events::route_rejected(
                        log_trace,
                        "inward_routes_add",
                        &error,
                        &counts,
                        started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    );
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        crate::events::routes_finished(
            log_trace,
            "inward_routes_add",
            &counts,
            started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        );
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    pub fn register_flows(&mut self) {
        self.register_flows_with_log_trace(&product_os_log_trace::LogTrace::noop());
    }

    /// Rebuilds inward routes and emits a safe registration outcome.
    pub fn register_flows_with_log_trace(&mut self, log_trace: &product_os_log_trace::LogTrace) {
        self.router = Router::new();
        self.default = None;
        let started = std::time::Instant::now();
        let mut counts = crate::events::RouteCounts::default();
        for flow in self.flows.values() {
            counts.attempted += 1;
            if flow.path.starts_with("/*") || flow.path.starts_with('*') {
                self.default = Some(flow.to_owned());
                counts.fallbacks += 1;
            } else {
                match self.router.insert(flow.path.clone(), flow.to_owned()) {
                    Ok(()) => counts.registered += 1,
                    Err(error) => {
                        counts.rejected += 1;
                        crate::events::route_rejected(
                            log_trace,
                            "inward_routes",
                            &error,
                            &counts,
                            started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                        );
                    }
                }
            }
        }
        crate::events::routes_finished(
            log_trace,
            "inward_routes",
            &counts,
            started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        );
    }

    pub fn find<'a>(&'a self, path: &'a str) -> Option<Match<'a, 'a, &'a InwardFlow>> {
        self.router.at(path).ok()
    }

    pub fn get_path<'a>(&'a self, name: &'a str) -> Option<String> {
        self.flows.get(name).map(|flow| flow.path.clone())
    }

    pub fn get_all(&self) -> &BTreeMap<String, InwardFlow> {
        &self.flows
    }
}

impl std::fmt::Debug for InwardFlows {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.flows)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InwardFlow {
    pub name: Option<String>,
    pub description: Option<String>,
    pub path: String,
    pub methods: BTreeMap<String, InwardMethod>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Behaviour {
    Listen,
    Notify,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InwardMethod {
    pub identifier: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub behaviour: Option<Behaviour>,
    #[cfg(feature = "connectors")]
    pub auth_method: Option<AuthenticationKind>,
    pub settings: Option<Mapping>,
    pub meta: Option<Mapping>,
    pub input: Option<Mapping>,
    pub input_content_type: Option<String>,
    pub output: Option<Mapping>,
    pub output_content_type: Option<String>,
    pub query: Option<Mapping>,
    pub params: Option<Mapping>,
    pub scopes: Option<Vec<String>>,
    pub errors: Option<BTreeMap<String, ErrorDefinition>>,
    pub sample: Option<Mapping>,
    pub process: Option<Process>,
    pub feedback: Option<Mapping>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutwardFlows {
    flows: BTreeMap<String, OutwardFlow>,

    #[serde(skip)]
    router: Router<OutwardFlow>,
}

impl OutwardFlows {
    #[allow(clippy::wrong_self_convention, clippy::new_ret_no_self)]
    pub fn new(&mut self) {
        self.router = Router::new();
    }

    pub fn add_flow(&mut self, name: String, flow: OutwardFlow) {
        let _ = self.add_flow_with_log_trace(name, flow, &product_os_log_trace::LogTrace::noop());
    }

    /// Adds an entry and reports its actual insertion result without exposing paths.
    pub fn add_flow_with_log_trace(
        &mut self,
        _name: String,
        flow: OutwardFlow,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> Result<(), matchit::InsertError> {
        self.add_entries_with_log_trace(std::iter::once(flow), log_trace)
    }

    pub fn add_flows(&mut self, flows: BTreeMap<String, OutwardFlow>) {
        let _ = self.add_flows_with_log_trace(flows, &product_os_log_trace::LogTrace::noop());
    }

    /// Attempts all entries; returns the first insertion error after emitting totals.
    pub fn add_flows_with_log_trace(
        &mut self,
        flows: BTreeMap<String, OutwardFlow>,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> Result<(), matchit::InsertError> {
        self.add_entries_with_log_trace(flows.into_values(), log_trace)
    }

    fn add_entries_with_log_trace(
        &mut self,
        flows: impl Iterator<Item = OutwardFlow>,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> Result<(), matchit::InsertError> {
        let started = std::time::Instant::now();
        let mut counts = crate::events::RouteCounts::default();
        let mut first_error = None;
        for flow in flows {
            counts.attempted += 1;
            // Preserve the existing configuration-update semantics even if runtime insertion fails.
            self.flows.insert(flow.path.clone(), flow.clone());
            match self.router.insert(flow.path.clone(), flow) {
                Ok(()) => counts.registered += 1,
                Err(error) => {
                    counts.rejected += 1;
                    crate::events::route_rejected(
                        log_trace,
                        "outward_routes_add",
                        &error,
                        &counts,
                        started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    );
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        crate::events::routes_finished(
            log_trace,
            "outward_routes_add",
            &counts,
            started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        );
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    pub fn register_flows(&mut self) {
        self.register_flows_with_log_trace(&product_os_log_trace::LogTrace::noop());
    }

    /// Rebuilds outward routes and emits a safe registration outcome.
    pub fn register_flows_with_log_trace(&mut self, log_trace: &product_os_log_trace::LogTrace) {
        self.router = Router::new();
        let started = std::time::Instant::now();
        let mut counts = crate::events::RouteCounts::default();
        for flow in self.flows.values() {
            counts.attempted += 1;
            match self.router.insert(flow.path.clone(), flow.to_owned()) {
                Ok(()) => counts.registered += 1,
                Err(error) => {
                    counts.rejected += 1;
                    crate::events::route_rejected(
                        log_trace,
                        "outward_routes",
                        &error,
                        &counts,
                        started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    );
                }
            }
        }
        crate::events::routes_finished(
            log_trace,
            "outward_routes",
            &counts,
            started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        );
    }

    pub fn find<'a>(&'a self, path: &'a str) -> Option<Match<'a, 'a, &'a OutwardFlow>> {
        self.router.at(path).ok()
    }

    pub fn get_path<'a>(&'a self, name: &'a str) -> Option<String> {
        self.flows.get(name).map(|flow| flow.path.clone())
    }

    pub fn get_all(&self) -> &BTreeMap<String, OutwardFlow> {
        &self.flows
    }
}

impl std::fmt::Debug for OutwardFlows {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.flows)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutwardFlow {
    pub name: Option<String>,
    pub description: Option<String>,
    pub path: String,
    pub methods: BTreeMap<String, OutwardMethod>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutwardMethod {
    pub identifier: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub connector_kind: ConnectorKind,
    pub alternate_method: Option<String>,
    pub behaviour: Option<Behaviour>, // used for polling
    #[cfg(feature = "connectors")]
    pub auth_method: Option<AuthenticationKind>,
    pub settings: Option<Mapping>,
    pub meta: Option<Mapping>,
    pub input: Option<Mapping>,
    pub input_content_type: Option<String>,
    pub output: Option<BTreeMap<String, Mapping>>,
    pub output_content_type: Option<String>,
    pub query: Option<Mapping>,
    pub params: Option<Mapping>,
    pub scopes: Option<Vec<String>>,
    pub errors: Option<BTreeMap<String, ErrorDefinition>>,
    pub sample: Option<Mapping>,
    pub process: Option<Process>, // used for polling
    pub feedback: Option<Mapping>,
}

impl OutwardMethod {
    pub fn get_query(&self) -> Result<BTreeMap<String, String>, ProductOSError> {
        match &self.query {
            None => Ok(BTreeMap::new()),
            Some(query) => {
                match query.get() {
                    Ok(query) => match query {
                        Data::JSON(json) => match json {
                            serde_json::Value::Object(map) => {
                                let mut output_map = BTreeMap::new();

                                for (key, value) in map {
                                    match value {
                                                serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to querys")))
                                            }
                                }

                                Ok(output_map)
                            }
                            _ => Err(ProductOSError::GenericError(String::from(
                                "Invalid internal type for converting to querys",
                            ))),
                        },
                        _ => Err(ProductOSError::GenericError(String::from(
                            "Invalid data format",
                        ))),
                    },
                    Err(e) => Err(e),
                }
            }
        }
    }

    pub fn get_meta(&self) -> Result<BTreeMap<String, String>, ProductOSError> {
        match &self.meta {
            None => Ok(BTreeMap::new()),
            Some(meta) => {
                match meta.get() {
                    Ok(meta) => match meta {
                        Data::JSON(json) => match json {
                            serde_json::Value::Object(map) => {
                                let mut output_map = BTreeMap::new();

                                for (key, value) in map {
                                    match value {
                                                serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to metas")))
                                            }
                                }

                                Ok(output_map)
                            }
                            _ => Err(ProductOSError::GenericError(String::from(
                                "Invalid internal type for converting to metas",
                            ))),
                        },
                        _ => Err(ProductOSError::GenericError(String::from(
                            "Invalid data format",
                        ))),
                    },
                    Err(e) => Err(e),
                }
            }
        }
    }
}

/// Represents an action with inputs, processing steps, and outputs
#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    /// Optional name for the action
    pub name: Option<String>,
    /// Optional description
    pub description: Option<String>,
    /// Input mapping configuration
    pub inputs: Mapping,
    /// Process steps to execute
    pub process: Process,
    /// Output mapping configuration
    pub outputs: Mapping,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Process {
    pub steps: Vec<Step>,
    pub notify: Option<Notify>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub name: Option<String>,
    pub description: Option<String>,
    pub conditions: Mapping,
    pub input: Option<Mapping>,
    pub input_action: Option<InputDataAction>,
    pub handler: Option<Connect>,
    pub output: Option<Mapping>,
    pub output_action: Option<OutputDataAction>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InputDataAction {
    Original,
    Output,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputDataAction {
    Replace,
    Augment,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connect {
    pub connector_identifier: Option<String>,
    pub name: Option<String>,
    pub path: Option<String>,
    pub method: String,
    pub query: Option<Mapping>,
    pub meta: Option<Mapping>,
    pub params: Option<Mapping>,
}

impl Connect {
    pub fn get_method(&self) -> String {
        self.method.clone()
    }

    pub fn get_query(
        &self,
        definition: &Definition,
    ) -> Result<BTreeMap<String, String>, ProductOSError> {
        let path = match &self.path {
            None => "",
            Some(path) => path.as_str(),
        };

        match definition.flows_outward.find(path) {
            None => match &self.query {
                None => Ok(BTreeMap::new()),
                Some(query) => match query.get() {
                    Ok(query) => match query {
                        Data::JSON(json) => match json {
                            serde_json::Value::Object(map) => {
                                let mut output_map = BTreeMap::new();

                                for (key, value) in map {
                                    match value {
                                                        serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                        _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to querys")))
                                                    }
                                }

                                Ok(output_map)
                            }
                            _ => Err(ProductOSError::GenericError(String::from(
                                "Invalid internal type for converting to querys",
                            ))),
                        },
                        _ => Err(ProductOSError::GenericError(String::from(
                            "Invalid data format",
                        ))),
                    },
                    Err(e) => Err(e),
                },
            },
            Some(match_result) => {
                let method = self.get_method();

                let flow = match_result.value;
                // let flow_params = match_result.params;

                match flow.methods.get(method.as_str()) {
                    None => Ok(BTreeMap::new()),
                    Some(om) => {
                        let query = match &om.query {
                            None => Data::JSON(serde_json::Value::Object(serde_json::Map::new()))
                                .to_mapping(),
                            Some(q) => q.to_owned(),
                        };

                        match query.get() {
                            Ok(query_map) => match query_map {
                                Data::JSON(json) => match json {
                                    serde_json::Value::Object(map) => {
                                        let mut output_map = BTreeMap::new();

                                        for (key, value) in map {
                                            match value {
                                                        serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                        _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to querys")))
                                                    }
                                        }

                                        Ok(output_map)
                                    }
                                    _ => Err(ProductOSError::GenericError(String::from(
                                        "Invalid internal type for converting to querys",
                                    ))),
                                },
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Invalid type for converting to querys",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                }
            }
        }
    }

    pub fn get_meta(
        &self,
        definition: &Definition,
    ) -> Result<BTreeMap<String, String>, ProductOSError> {
        let path = match &self.path {
            None => "",
            Some(path) => path.as_str(),
        };

        match definition.flows_outward.find(path) {
            None => match &self.meta {
                None => Ok(BTreeMap::new()),
                Some(meta) => match meta.get() {
                    Ok(meta) => match meta {
                        Data::JSON(json) => match json {
                            serde_json::Value::Object(map) => {
                                let mut output_map = BTreeMap::new();

                                for (key, value) in map {
                                    match value {
                                                        serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                        _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to metas")))
                                                    }
                                }

                                Ok(output_map)
                            }
                            _ => Err(ProductOSError::GenericError(String::from(
                                "Invalid internal type for converting to metas",
                            ))),
                        },
                        _ => Err(ProductOSError::GenericError(String::from(
                            "Invalid data format",
                        ))),
                    },
                    Err(e) => Err(e),
                },
            },
            Some(match_result) => {
                let method = self.get_method();

                let flow = match_result.value;
                // let flow_params = match_result.params;

                match flow.methods.get(method.as_str()) {
                    None => Ok(BTreeMap::new()),
                    Some(om) => {
                        let meta = match &om.meta {
                            None => Data::JSON(serde_json::Value::Object(serde_json::Map::new()))
                                .to_mapping(),
                            Some(m) => m.to_owned(),
                        };

                        match meta.get() {
                            Ok(header_map) => match header_map {
                                Data::JSON(json) => match json {
                                    serde_json::Value::Object(map) => {
                                        let mut output_map = BTreeMap::new();

                                        for (key, value) in map {
                                            match value {
                                                        serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                        _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to meta")))
                                                    }
                                        }

                                        Ok(output_map)
                                    }
                                    _ => Err(ProductOSError::GenericError(String::from(
                                        "Invalid internal type for converting to meta",
                                    ))),
                                },
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Invalid type for converting to meta",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                }
            }
        }
    }

    pub fn get_params(
        &self,
        definition: &Definition,
    ) -> Result<BTreeMap<String, String>, ProductOSError> {
        let path = match &self.path {
            None => "",
            Some(path) => path.as_str(),
        };

        match definition.flows_outward.find(path) {
            None => match &self.params {
                None => Ok(BTreeMap::new()),
                Some(params) => match params.get() {
                    Ok(params) => match params {
                        Data::JSON(json) => match json {
                            serde_json::Value::Object(map) => {
                                let mut output_map = BTreeMap::new();

                                for (key, value) in map {
                                    match value {
                                                        serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                        _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to params")))
                                                    }
                                }

                                Ok(output_map)
                            }
                            _ => Err(ProductOSError::GenericError(String::from(
                                "Invalid internal type for converting to params",
                            ))),
                        },
                        _ => Err(ProductOSError::GenericError(String::from(
                            "Invalid data format",
                        ))),
                    },
                    Err(e) => Err(e),
                },
            },
            Some(match_result) => {
                let method = self.get_method();

                let flow = match_result.value;
                // let flow_params = match_result.params;

                match flow.methods.get(method.as_str()) {
                    None => Ok(BTreeMap::new()),
                    Some(om) => {
                        let params = match &om.params {
                            None => Data::JSON(serde_json::Value::Object(serde_json::Map::new()))
                                .to_mapping(),
                            Some(m) => m.to_owned(),
                        };

                        match params.get() {
                            Ok(header_map) => match header_map {
                                Data::JSON(json) => match json {
                                    serde_json::Value::Object(map) => {
                                        let mut output_map = BTreeMap::new();

                                        for (key, value) in map {
                                            match value {
                                                        serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                        _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to param")))
                                                    }
                                        }

                                        Ok(output_map)
                                    }
                                    _ => Err(ProductOSError::GenericError(String::from(
                                        "Invalid internal type for converting to params",
                                    ))),
                                },
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Invalid type for converting to params",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notify {
    pub path: String,
    pub method: Option<String>,
    pub protocol: Option<Protocol>,
    pub addresses: Vec<String>,
    pub port: Option<usize>,
    pub query: Mapping,
    pub meta: Mapping,
    pub params: Option<Mapping>,
}

impl Notify {
    pub fn get_uri(&self, definition: &Definition) -> Result<Uri, ProductOSError> {
        match definition.flows_outward.find(self.path.as_str()) {
            None => self.get_defined_uri(None),
            Some(match_result) => {
                let flow = match_result.value;
                // let flow_params = match_result.params;

                definition.get_outward_uri(Some(flow.path.clone()), None)
            }
        }
    }

    pub fn get_method(&self) -> String {
        match &self.method {
            None => String::from("GET"),
            Some(m) => m.to_owned(),
        }
    }

    pub fn get_query(
        &self,
        definition: &Definition,
    ) -> Result<BTreeMap<String, String>, ProductOSError> {
        match definition.flows_outward.find(self.path.as_str()) {
            None => {
                match self.query.get() {
                    Ok(query) => match query {
                        Data::JSON(json) => match json {
                            serde_json::Value::Object(map) => {
                                let mut output_map = BTreeMap::new();

                                for (key, value) in map {
                                    match value {
                                                serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to querys")))
                                            }
                                }

                                Ok(output_map)
                            }
                            _ => Err(ProductOSError::GenericError(String::from(
                                "Invalid internal type for converting to querys",
                            ))),
                        },
                        _ => Err(ProductOSError::GenericError(String::from(
                            "Invalid data format",
                        ))),
                    },
                    Err(e) => Err(e),
                }
            }
            Some(match_result) => {
                let method = self.get_method();

                let flow = match_result.value;
                // let flow_params = match_result.params;

                match flow.methods.get(method.as_str()) {
                    None => Ok(BTreeMap::new()),
                    Some(om) => {
                        let query = match &om.query {
                            None => Data::JSON(serde_json::Value::Object(serde_json::Map::new()))
                                .to_mapping(),
                            Some(q) => q.to_owned(),
                        };

                        match query.get() {
                            Ok(query_map) => match query_map {
                                Data::JSON(json) => match json {
                                    serde_json::Value::Object(map) => {
                                        let mut output_map = BTreeMap::new();

                                        for (key, value) in map {
                                            match value {
                                                        serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                        _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to querys")))
                                                    }
                                        }

                                        Ok(output_map)
                                    }
                                    _ => Err(ProductOSError::GenericError(String::from(
                                        "Invalid internal type for converting to querys",
                                    ))),
                                },
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Invalid type for converting to querys",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                }
            }
        }
    }

    pub fn get_meta(
        &self,
        definition: &Definition,
    ) -> Result<BTreeMap<String, String>, ProductOSError> {
        match definition.flows_outward.find(self.path.as_str()) {
            None => {
                match self.meta.get() {
                    Ok(meta) => match meta {
                        Data::JSON(json) => match json {
                            serde_json::Value::Object(map) => {
                                let mut output_map = BTreeMap::new();

                                for (key, value) in map {
                                    match value {
                                                serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to metas")))
                                            }
                                }

                                Ok(output_map)
                            }
                            _ => Err(ProductOSError::GenericError(String::from(
                                "Invalid internal type for converting to metas",
                            ))),
                        },
                        _ => Err(ProductOSError::GenericError(String::from(
                            "Invalid data format",
                        ))),
                    },
                    Err(e) => Err(e),
                }
            }
            Some(match_result) => {
                let method = self.get_method();

                let flow = match_result.value;
                // let flow_params = match_result.params;

                match flow.methods.get(method.as_str()) {
                    None => Ok(BTreeMap::new()),
                    Some(om) => {
                        let meta = match &om.meta {
                            None => Data::JSON(serde_json::Value::Object(serde_json::Map::new()))
                                .to_mapping(),
                            Some(m) => m.to_owned(),
                        };

                        match meta.get() {
                            Ok(header_map) => match header_map {
                                Data::JSON(json) => match json {
                                    serde_json::Value::Object(map) => {
                                        let mut output_map = BTreeMap::new();

                                        for (key, value) in map {
                                            match value {
                                                        serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                        _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to meta")))
                                                    }
                                        }

                                        Ok(output_map)
                                    }
                                    _ => Err(ProductOSError::GenericError(String::from(
                                        "Invalid internal type for converting to meta",
                                    ))),
                                },
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Invalid type for converting to meta",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                }
            }
        }
    }

    pub fn get_params(
        &self,
        definition: &Definition,
    ) -> Result<BTreeMap<String, String>, ProductOSError> {
        let path = self.path.clone();

        match definition.flows_outward.find(path.as_str()) {
            None => match &self.params {
                None => Ok(BTreeMap::new()),
                Some(params) => match params.get() {
                    Ok(params) => match params {
                        Data::JSON(json) => match json {
                            serde_json::Value::Object(map) => {
                                let mut output_map = BTreeMap::new();

                                for (key, value) in map {
                                    match value {
                                                        serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                        _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to params")))
                                                    }
                                }

                                Ok(output_map)
                            }
                            _ => Err(ProductOSError::GenericError(String::from(
                                "Invalid internal type for converting to params",
                            ))),
                        },
                        _ => Err(ProductOSError::GenericError(String::from(
                            "Invalid data format",
                        ))),
                    },
                    Err(e) => Err(e),
                },
            },
            Some(match_result) => {
                let method = self.get_method();

                let flow = match_result.value;
                // let flow_params = match_result.params;

                match flow.methods.get(method.as_str()) {
                    None => Ok(BTreeMap::new()),
                    Some(om) => {
                        let params = match &om.params {
                            None => Data::JSON(serde_json::Value::Object(serde_json::Map::new()))
                                .to_mapping(),
                            Some(m) => m.to_owned(),
                        };

                        match params.get() {
                            Ok(header_map) => match header_map {
                                Data::JSON(json) => match json {
                                    serde_json::Value::Object(map) => {
                                        let mut output_map = BTreeMap::new();

                                        for (key, value) in map {
                                            match value {
                                                        serde_json::Value::String(v) => { output_map.insert(key, v); }
                                                        _ => return Err(ProductOSError::GenericError(String::from("Invalid internal inner type for converting to param")))
                                                    }
                                        }

                                        Ok(output_map)
                                    }
                                    _ => Err(ProductOSError::GenericError(String::from(
                                        "Invalid internal type for converting to params",
                                    ))),
                                },
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Invalid type for converting to params",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                }
            }
        }
    }

    pub fn get_defined_uri(&self, select: Option<usize>) -> Result<Uri, ProductOSError> {
        let protocol = match &self.protocol {
            None => Protocol::HTTPS,
            Some(p) => p.to_owned(),
        }
        .to_string();

        let Some(address) = self.addresses.get(match select {
            None if self.addresses.len() == 1 => 0,
            None => product_os_random::random_usize(0, self.addresses.len() - 1),
            Some(s) => s,
        }) else {
            return Err(ProductOSError::GenericError(String::from(
                "No valid address selected",
            )));
        };

        let port = match &self.port {
            None => String::new(),
            Some(p) => {
                let mut port = String::from(":");
                port.push_str(p.to_string().as_str());
                port
            }
        };

        let mut path = self.path.clone();
        if !path.starts_with('/') {
            path = String::from("/") + path.as_str();
        }
        path = path.replace("//", "/");

        let uri = protocol + "://" + address.as_str() + port.as_str() + path.as_str();

        match Uri::from_str(uri.as_str()) {
            Ok(u) => Ok(u),
            Err(e) => Err(ProductOSError::GenericError(e.to_string())),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorDefinition {
    pub status: String,
    pub kind: String,
    pub value: String,
    pub default: String,
    pub label: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Information {
    pub identifier: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub terms_of_service: Option<String>,
    pub contact_name: Option<String>,
    pub contact_email: Option<String>,
    pub contact_url: Option<String>,
    pub contact_number: Option<String>,
    pub licence: Option<String>,
    pub version: String,
    pub icon: Option<Vec<u8>>,
    pub icon_path: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[allow(clippy::upper_case_acronyms)]
pub enum Protocol {
    HTTPS,
}

impl std::fmt::Display for Protocol {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scope {
    pub identifier: String,
    pub label: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Configuration {
    pub min_retry_timeout: Option<usize>,
    pub max_retry_timeout: Option<usize>,
    pub retry_timeout_factor: Option<f32>,
}

/*


{
    info: {
        title: "",
        description: "",
        termsOfService: "url",
        contact: "email@email.com",
        license: "",
        version: "1.0.0"
    },
    protocol: 'https',
    address: 'api.domain.com',
    addresses: ['api1.domain.com', 'api2.domain.com'],
    root: '/path',
    scopes: {
        'scope': {
            'label': ''
        },
        ...
    },
    settings: {
        maxRetryTimeout: 300000,
        minRetryTimeout: 1000,
        timeoutFactor: 2
    }
    locks: {
        'name': {
            type: 'none|key|userpass|oauth2',
            enabled: boolean,
            definition: {}
        }
    },
    errors: {
        'code'/'default': {
            _status: 000,
            _type: '',
            _value: '',
            _default: '',
            _label: '',
            'name': {...},
            ...
        }
    },
    in: {
        'point': {
            path: 'point',
            'method': {
                type: '',
                settings: {
                    'name': {...},
                },
                meta: { // headers, other kinds of descriptive data
                    _type: '',
                    _value: '',
                    _default: '',
                    _label: '',
                    'name': {...},
                    ...
                },
                input: {
                    _type: '',
                    _validation: '',
                    _sample: '',
                    _default: '',
                    _map: '',
                    _label: '',
                    'name': {...},
                    ...
                },
                output: {
                    _type: '',
                    _value: '',
                    _default: '',
                    _label: '',
                    'name': {...},
                    ...
                },
                query: {
                    _type: '',
                    _value: '',
                    _default: '',
                    _label: '',
                    'name': {...},
                    ...
                },
                params: {
                    _type: '',
                    _value: '',
                    _default: '',
                    _label: '',
                    'name': {...},
                    ...
                },
                scopes: ['name',...],
                feedback: {
                    _status: 000,
                    _type: '',
                    _value: '',
                    _default: '',
                    _label: '',
                    'name': {...},
                    ...
                },
                errors: {
                    'code'/'default': {
                        _status: 000,
                        _type: '',
                        _value: '',
                        _default: '',
                        _label: '',
                        'name': {...},
                        ...
                    }
                },
                sample: {},
                process: {
                    conditions: {
                        $and,$or,'name': {}:''
                    },
                    actions: [],
                    send: {
                        point: '',
                        pipe: ''
                    }
                }||[process]||'', // definition or predefined process
            }
        },
        ...,
        default: {
            // Defined in the application, canbe overridden
        }
    }
    out: {
        'point': {
            path: 'point',
            'method': {
                type: ''
                settings: {
                    'name': {...},
                },
                meta: { // headers, other kinds of descriptive data
                    _type: '',
                    _value: '',
                    _default: '',
                    _label: '',
                    'name': {...},
                    ...
                }
                input: {
                    _type: '',
                    _validation: '',
                    _sample: '',
                    _default: '',
                    _map: '',
                    _label: '',
                    'name': {...},
                    ...
                },
                output: {
                    _type: '',
                    _value: '',
                    _default: '',
                    _label: '',
                    'name': {...},
                    ...
                },
                query: {
                    _type: '',
                    _value: '',
                    _default: '',
                    _label: '',
                    'name': {...},
                    ...
                },
                params: {
                    _type: '',
                    _value: '',
                    _default: '',
                    _label: '',
                    'name': {...},
                    ...
                }
                scopes: ['name',...],
                feedback: {
                    _status: 000,
                    _type: '',
                    _value: '',
                    _default: '',
                    _label: '',
                    'name': {...},
                    ...
                },
                errors: {
                    'code'/'default': {
                        _status: 000,
                        _type: '',
                        _value: '',
                        _default: '',
                        _label: '',
                        'name': {...},
                        ...
                    }
                },,
                process: {
                    conditions: {
                        $and,$or,'name': {}:''
                    },
                    actions: [],
                    send: {
                        point: '',
                        pipe: ''
                    }
                }||[process]||'', // definition or predefined process
                sample: {}
            }
        },
        ...,
        default: {
            // Defined in the application, can be overridden
        }
    },
    types: {
        'type': {
            definition: regex|values|remotecall
        },
        ...
    },
    actions: {
        name: {
            input: [],
            process: '...',
            output: {
                key: value,
                ...
            }
        }
    },
    logging: {
        fatal: {}
        error: {}
        warn: {}
        info: {}
        verbose: {}
        debug: {}
        trace: {}
    }
}



 */

#[cfg(test)]
mod diagnostic_route_tests {
    use super::*;
    #[cfg(feature = "openapi")]
    #[test]
    fn diagnostic_openapi_route_rejection_reaches_hook_and_returns_failure() {
        let capture = Box::leak(Box::new(crate::events::tests::Capture::default()));
        let trace = product_os_log_trace::LogTrace::from_static(capture);
        let mut definition: Definition = serde_json::from_value(serde_json::json!({
            "info": {"identifier":"fixture", "version":"1"},
            "kind":"rest", "protocol":"https", "addresses":[], "scopes":[],
            "configuration":{}, "authentication":{"methods":{}}, "errors":{},
            "flowsInward":{"flows":{}}, "flowsOutward":{"flows":{}}
        }))
        .unwrap();
        let document = || {
            serde_json::from_value(serde_json::json!({
                "openapi":"3.0.0", "info":{"title":"PRIVATE_DOCUMENT", "version":"1"},
                "paths":{"/PRIVATE_ROUTE":{}}
            }))
            .unwrap()
        };
        // This fixture has no schema references or network operations; conversion is ready on its first poll.
        for succeeds in [true, false] {
            let mut future = Box::pin(definition.from_openapi_with_log_trace(
                document(),
                "https://PRIVATE_HOST",
                &trace,
            ));
            let mut context = core::task::Context::from_waker(core::task::Waker::noop());
            match core::future::Future::poll(future.as_mut(), &mut context) {
                core::task::Poll::Ready(result) => assert_eq!(result.is_ok(), succeeds),
                core::task::Poll::Pending => core::panic!("local conversion unexpectedly pending"),
            }
        }
        assert!(definition.flows_outward.find("/PRIVATE_ROUTE").is_some());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 3);
        assert_eq!(records[0].0, crate::events::ROUTES_COMPLETED.code.as_str());
        assert_eq!(records[1].0, crate::events::ROUTE_REJECTED.code.as_str());
        assert_eq!(records[2].0, crate::events::ROUTES_FAILED.code.as_str());
        assert!(records[1]
            .1
            .iter()
            .any(|(k, v)| k == "reason" && v == "route_conflict"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[test]
    fn diagnostic_outbound_address_selection_handles_empty_single_and_multiple() {
        let mut definition: Definition = serde_json::from_value(serde_json::json!({
            "info":{"identifier":"fixture", "version":"1"}, "kind":"rest",
            "protocol":"https", "addresses":[], "scopes":[],
            "configuration":{}, "authentication":{"methods":{}}, "errors":{},
            "flowsInward":{"flows":{}}, "flowsOutward":{"flows":{}}
        }))
        .unwrap();
        assert!(definition.get_outward_uri(None, None).is_err());
        definition.addresses.push("one.example".into());
        assert!(definition
            .get_outward_uri(None, None)
            .unwrap()
            .to_string()
            .contains("one.example"));
        definition.addresses.push("two.example".into());
        assert!(definition
            .get_outward_uri(None, Some(1))
            .unwrap()
            .to_string()
            .contains("two.example"));
        assert!(definition.get_outward_uri(None, Some(2)).is_err());
        for _ in 0..64 {
            let uri = definition.get_outward_uri(None, None).unwrap();
            assert!(
                uri.to_string().contains("one.example") || uri.to_string().contains("two.example")
            );
        }
    }

    #[test]
    fn diagnostic_incremental_batches_preserve_partial_results_and_count_only_additions() {
        let capture = Box::leak(Box::new(crate::events::tests::Capture::default()));
        let trace = product_os_log_trace::LogTrace::from_static(capture);
        let outward = |path: &str| OutwardFlow {
            name: None,
            description: None,
            path: path.into(),
            methods: BTreeMap::new(),
        };
        let mut routes = OutwardFlows {
            flows: BTreeMap::new(),
            router: Router::new(),
        };
        routes
            .add_flow_with_log_trace("existing".into(), outward("/PRIVATE_EXISTING"), &trace)
            .unwrap();
        let result = routes.add_flows_with_log_trace(
            BTreeMap::from([
                ("a".into(), outward("/PRIVATE_EXISTING")),
                ("b".into(), outward("/{}")),
                ("c".into(), outward("/PRIVATE_ACCEPTED")),
            ]),
            &trace,
        );
        assert!(matches!(result, Err(matchit::InsertError::Conflict { .. })));
        assert!(routes.find("/PRIVATE_EXISTING").is_some());
        assert!(routes.find("/PRIVATE_ACCEPTED").is_some());
        // Failed entries remain in configuration, matching the existing API semantics.
        assert!(routes.flows.contains_key("/{}"));
        routes
            .add_flows_with_log_trace(BTreeMap::new(), &trace)
            .unwrap();
        let inward = |path: &str| InwardFlow {
            name: None,
            description: None,
            path: path.into(),
            methods: BTreeMap::new(),
        };
        let mut inbound = InwardFlows {
            flows: BTreeMap::new(),
            default: None,
            router: Router::new(),
        };
        let result = inbound.add_flows_with_log_trace(
            BTreeMap::from([
                ("a".into(), inward("/*PRIVATE_FIRST")),
                ("b".into(), inward("/*PRIVATE_LAST")),
                ("c".into(), inward("/{}")),
                ("d".into(), inward("/PRIVATE_VALID")),
            ]),
            &trace,
        );
        assert!(matches!(result, Err(matchit::InsertError::InvalidParam)));
        assert_eq!(inbound.default.as_ref().unwrap().path, "/*PRIVATE_LAST");
        assert!(inbound.find("/PRIVATE_VALID").is_some());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 7);
        for (index, attempted, registered, rejected, fallbacks) in [
            (0, "1", "1", "0", "0"),
            (3, "3", "1", "2", "0"),
            (4, "0", "0", "0", "0"),
            (6, "4", "1", "1", "2"),
        ] {
            for (key, value) in [
                ("attempted", attempted),
                ("registered", registered),
                ("rejected", rejected),
                ("fallbacks", fallbacks),
            ] {
                assert!(
                    records[index].1.iter().any(|(k, v)| k == key && v == value),
                    "{records:?}"
                );
            }
        }
        assert_eq!(records[3].0, crate::events::ROUTES_FAILED.code.as_str());
        assert!(records[3]
            .1
            .iter()
            .any(|(k, v)| k == "operation" && v == "outward_routes_add"));
        assert!(records[6]
            .1
            .iter()
            .any(|(k, v)| k == "operation" && v == "inward_routes_add"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[test]
    fn diagnostic_route_syntax_reports_actual_router_causes() {
        for (path, reason) in [
            ("/{}", "parameter_invalid"),
            ("/{a}{b}", "parameter_segment_invalid"),
            ("/{*rest}/tail", "catch_all_invalid"),
        ] {
            let capture = Box::leak(Box::new(crate::events::tests::Capture::default()));
            let trace = product_os_log_trace::LogTrace::from_static(capture);
            let flow = OutwardFlow {
                name: None,
                description: None,
                path: path.into(),
                methods: BTreeMap::new(),
            };
            let mut routes = OutwardFlows {
                flows: BTreeMap::from([("invalid".into(), flow)]),
                router: Router::new(),
            };
            routes.register_flows_with_log_trace(&trace);
            let records = capture.0.lock().unwrap();
            assert_eq!(records.len(), 2);
            assert_eq!(records[0].0, crate::events::ROUTE_REJECTED.code.as_str());
            assert!(
                records[0]
                    .1
                    .iter()
                    .any(|(k, v)| k == "reason" && v == reason),
                "{records:?}"
            );
            for (key, value) in [
                ("attempted", "1"),
                ("registered", "0"),
                ("rejected", "1"),
                ("fallbacks", "0"),
            ] {
                assert!(records[1].1.iter().any(|(k, v)| k == key && v == value));
            }
        }
    }

    #[test]
    fn diagnostic_route_rebuild_clears_removed_fallback() {
        let capture = Box::leak(Box::new(crate::events::tests::Capture::default()));
        let trace = product_os_log_trace::LogTrace::from_static(capture);
        let flow = InwardFlow {
            name: None,
            description: None,
            path: "/*".into(),
            methods: BTreeMap::new(),
        };
        let mut routes = InwardFlows {
            flows: BTreeMap::from([("fallback".into(), flow)]),
            default: None,
            router: Router::new(),
        };
        routes.register_flows_with_log_trace(&trace);
        assert!(routes.default.is_some());
        routes.flows.clear();
        routes.register_flows_with_log_trace(&trace);
        assert!(routes.default.is_none());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        for (index, attempted, fallbacks) in [(0, "1", "1"), (1, "0", "0")] {
            assert_eq!(
                records[index].0,
                crate::events::ROUTES_COMPLETED.code.as_str()
            );
            for (key, value) in [
                ("attempted", attempted),
                ("registered", "0"),
                ("rejected", "0"),
                ("fallbacks", fallbacks),
            ] {
                assert!(records[index].1.iter().any(|(k, v)| k == key && v == value));
            }
        }
    }

    #[test]
    fn diagnostic_route_conflicts_report_failure_without_claiming_rollback() {
        let capture = Box::leak(Box::new(crate::events::tests::Capture::default()));
        let trace = product_os_log_trace::LogTrace::from_static(capture);
        let inward = InwardFlow {
            name: None,
            description: None,
            path: "/PRIVATE_PATH".into(),
            methods: BTreeMap::new(),
        };
        let mut inward_routes = InwardFlows {
            flows: BTreeMap::from([("first".into(), inward.clone()), ("second".into(), inward)]),
            default: None,
            router: Router::new(),
        };
        inward_routes.register_flows_with_log_trace(&trace);
        assert!(inward_routes.find("/PRIVATE_PATH").is_some());
        let outward = OutwardFlow {
            name: None,
            description: None,
            path: "/PRIVATE_PATH".into(),
            methods: BTreeMap::new(),
        };
        let mut outward_routes = OutwardFlows {
            flows: BTreeMap::from([
                ("first".into(), outward.clone()),
                ("second".into(), outward),
            ]),
            router: Router::new(),
        };
        outward_routes.register_flows_with_log_trace(&trace);
        assert!(outward_routes.find("/PRIVATE_PATH").is_some());
        inward_routes.flows.clear();
        inward_routes.register_flows_with_log_trace(&trace);
        assert!(inward_routes.find("/PRIVATE_PATH").is_none());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 5);
        for index in [0, 2] {
            assert_eq!(
                records[index].0,
                crate::events::ROUTE_REJECTED.code.as_str()
            );
            assert!(records[index]
                .1
                .iter()
                .any(|(key, value)| key == "reason" && value == "route_conflict"));
        }
        for index in [1, 3] {
            assert_eq!(records[index].0, crate::events::ROUTES_FAILED.code.as_str());
            for (key, value) in [
                ("attempted", "2"),
                ("registered", "1"),
                ("rejected", "1"),
                ("fallbacks", "0"),
            ] {
                assert!(records[index].1.iter().any(|(k, v)| k == key && v == value));
            }
        }
        assert_eq!(records[4].0, crate::events::ROUTES_COMPLETED.code.as_str());
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
}
