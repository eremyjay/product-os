//! Product OS Service Handler
//!
//! REST handlers for database tables using the FeathersJS service protocol.
//!
//! # Overview
//!
//! The [FeathersJS](https://feathersjs.com/) service operations are
//!
//! - **find**: Query multiple records with pagination, filtering, and sorting
//! - **get**: Retrieve a single record by ID
//! - **create**: Insert new records into the database
//! - **patch**: Partially update existing records
//! - **remove**: Delete records from the database
//! - **update**: Full record replacement (not yet implemented)
//!
//! # FeathersJS Compatibility
//!
//! The service handler implements the standard FeathersJS query syntax including:
//! - Query operators: `$limit`, `$skip`, `$sort`, `$select`
//! - Comparison operators: `$lt`, `$lte`, `$gt`, `$gte`, `$ne`, `$in`, `$nin`
//! - Logical operators: `$or`
//! - Wildcard search with `*`
//!
//! # Example
//!
//! ```rust,no_run
//! use std::sync::Arc;
//! use parking_lot::Mutex;
//! use product_os_service_handler::ProductOSServiceHandler;
//! # use product_os_command_control::ProductOSController;
//! # use product_os_router::backend::ProductOSRouter;
//!
//! # async fn example(controller: Arc<Mutex<ProductOSController>>) -> Result<(), Box<dyn std::error::Error>> {
//! // Create a service for the "users" table
//! let service = ProductOSServiceHandler::new(
//!     "users".to_string(),
//!     "/api/users".to_string(),
//!     "users".to_string(),
//!     "id".to_string(),
//!     controller
//! );
//!
//! // Load the service into a router
//! let mut router = ProductOSRouter::new();
//! service.load_service(&mut router).await;
//! # Ok(())
//! # }
//! ```
//!
//! # Features
//!
//! - `postgres_store` - Enable PostgreSQL database support
//! - `sqlite_store` - Enable SQLite database support
//!
//! # Architecture
//!
//! The handler follows a layered architecture:
//! 1. **HTTP Layer**: Route handlers process HTTP requests
//! 2. **Conversion Layer**: Transform between JSON and database formats
//! 3. **Database Layer**: Execute queries via `ProductOSRelationalStore`

#![cfg(feature = "service_handler")]

use extractors::{ObservedJson, ObservedPath, ObservedQuery};
use parking_lot::Mutex;
use product_os_capabilities::{Feature, RegistryFeature, What};
use product_os_command_control::ProductOSController;
use product_os_router::backend::{
    Body, MethodRouter, ProductOSRouterError, Response, State, StatusCode,
};
use product_os_store::{DbValue, Expression, ProductOSRelationalStore, Row};
use std::collections::HashMap;
use std::sync::Arc;

use lazy_static::lazy_static;
use regex::Regex;
use std::str::FromStr;

pub use async_trait::async_trait;
use serde_json::Value;
mod diagnostics;
pub mod events;
mod extractors;

lazy_static! {
    /// Regex pattern for parsing array and object notation in query parameters.
    ///
    /// Matches patterns like `[key]` or `[]` in query strings to support nested
    /// object and array access in FeathersJS style queries.
    ///
    /// Examples:
    /// - `user[name]` - Object property access
    /// - `tags[]` - Array element
    /// - `filters[age][$gt]` - Nested object access
    static ref OBJECT_ARRAY_ELEMENT_REGEX: Regex = Regex::new(r"\[([%$a-zA-Z0-9_-]*)\]").unwrap();
}

/// Product OS Service Handler
///
/// A FeathersJS-compatible service handler that manages CRUD operations for a specific
/// database table. Each handler instance is bound to a single table and provides
/// RESTful endpoints following the FeathersJS service pattern.
///
/// # Fields
///
/// - `name`: Service identifier (e.g., "users")
/// - `path`: URL path for the service (e.g., "/api/users")
/// - `table_name`: Database table name
/// - `identifier_name`: Primary key column name (e.g., "id")
/// - `controller`: Reference to the ProductOS controller
/// - `store`: Database connection and query interface
/// - `default_limit`: Default pagination limit
/// - `default_offset`: Default pagination offset
///
/// # Thread Safety
///
/// This struct is thread-safe and can be safely shared across threads using `Arc`.
/// The internal `ProductOSRelationalStore` uses connection pooling for concurrent access.
///
/// # Example
///
/// ```rust,no_run
/// # use std::sync::Arc;
/// # use parking_lot::Mutex;
/// # use product_os_service_handler::ProductOSServiceHandler;
/// # use product_os_command_control::ProductOSController;
/// # async fn example(controller: Arc<Mutex<ProductOSController>>) {
/// let service = ProductOSServiceHandler::new(
///     "products".to_string(),
///     "/api/products".to_string(),
///     "products".to_string(),
///     "product_id".to_string(),
///     controller
/// );
/// # }
/// ```
pub struct ProductOSServiceHandler {
    name: String,
    path: String,

    table_name: String,
    identifier_name: String,

    controller: Option<Arc<Mutex<ProductOSController>>>,
    store: Arc<ProductOSRelationalStore>,

    default_limit: Option<u32>,
    default_offset: Option<u32>,
    log_trace: product_os_log_trace::LogTrace,
}

impl ProductOSServiceHandler {
    /// Creates a new service handler instance
    ///
    /// Initializes a service handler bound to a specific database table.
    /// It extracts configuration from the controller including default pagination
    /// settings and database connection information.
    ///
    /// # Arguments
    ///
    /// * `name` - The service identifier (e.g., "users", "products")
    /// * `path` - The URL path where this service will be mounted (e.g., "/api/users")
    /// * `table_name` - The name of the database table this service manages
    /// * `identifier_name` - The primary key column name (e.g., "id", "user_id")
    /// * `controller` - Shared reference to the ProductOS controller
    ///
    /// # Returns
    ///
    /// A new `ProductOSServiceHandler` instance configured with the specified parameters.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// # use std::sync::Arc;
    /// # use parking_lot::Mutex;
    /// # use product_os_service_handler::ProductOSServiceHandler;
    /// # use product_os_command_control::ProductOSController;
    /// # async fn example(controller: Arc<Mutex<ProductOSController>>) {
    /// let service = ProductOSServiceHandler::new(
    ///     "users".to_string(),
    ///     "/api/users".to_string(),
    ///     "users".to_string(),
    ///     "id".to_string(),
    ///     controller
    /// );
    /// # }
    /// ```
    pub fn new(
        name: String,
        path: String,
        table_name: String,
        identifier_name: String,
        controller: Arc<Mutex<ProductOSController>>,
    ) -> Self {
        let controller_unlocked = controller.clone();
        let mut controller_locked = controller_unlocked.lock();

        let store = controller_locked.get_relational_store();

        // Match product-os-store RelationalStore config defaults (see store README).
        let default_limit = Some(100);
        let default_offset = Some(0);

        Self {
            name,
            path,

            table_name,
            identifier_name,

            controller: Some(controller),
            store,

            default_limit,
            default_offset,
            log_trace: product_os_log_trace::LogTrace::noop(),
        }
    }

    /// Sets the consuming application's event hook.
    pub fn with_log_trace(mut self, log_trace: product_os_log_trace::LogTrace) -> Self {
        self.log_trace = log_trace;
        self
    }

    /// Registers this service with a router
    ///
    /// Registers the service with the ProductOS controller and adds
    /// all necessary routes to the provided router. It sets up both collection
    /// routes (for find/create) and individual resource routes (for get/update/patch/remove).
    ///
    /// # Arguments
    ///
    /// * `router` - Mutable reference to the ProductOS router where routes will be registered
    ///
    /// # Routes Created
    ///
    /// - `GET {path}` - Find multiple records
    /// - `POST {path}` - Create a new record
    /// - `GET {path}/:id` - Get a single record
    /// - `PUT {path}/:id` - Update a record (not implemented)
    /// - `PATCH {path}/:id` - Patch a record
    /// - `DELETE {path}/:id` - Remove a record
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// # use std::sync::Arc;
    /// # use parking_lot::Mutex;
    /// # use product_os_service_handler::ProductOSServiceHandler;
    /// # use product_os_command_control::ProductOSController;
    /// # use product_os_router::backend::ProductOSRouter;
    /// # async fn example(controller: Arc<Mutex<ProductOSController>>) {
    /// let service = ProductOSServiceHandler::new(
    ///     "users".to_string(),
    ///     "/api/users".to_string(),
    ///     "users".to_string(),
    ///     "id".to_string(),
    ///     controller
    /// );
    ///
    /// let mut router = ProductOSRouter::new();
    /// service.load_service(&mut router).await;
    /// # }
    /// ```
    #[allow(clippy::await_holding_lock)] // Controller method requires the lock across the await
    pub async fn load_service(self, router: &mut product_os_router::backend::ProductOSRouter) {
        if let Some(ctr) = self.controller.clone() {
            let path = self.get_path().to_string();
            let service_arc = Arc::new(self);

            let controller_unlocked = Arc::clone(&ctr);
            let mut controller = controller_unlocked.lock();
            controller
                .add_feature(service_arc.clone(), path, router)
                .await;
        } else {
            crate::events::emit_registration_rejected(&self.log_trace, "controller_missing");
        }
    }

    /// Returns a reference to the relational store
    ///
    /// Provides access to the underlying database connection for executing queries.
    pub fn get_store(&self) -> Arc<ProductOSRelationalStore> {
        self.store.clone()
    }

    /// Returns the database table name
    ///
    /// This is the name of the table in the database that this service manages.
    pub fn get_table_name(&self) -> String {
        self.table_name.to_owned()
    }

    /// Returns the identifier column name
    ///
    /// This is the name of the primary key column used for identifying records.
    pub fn get_identifier_name(&self) -> String {
        self.identifier_name.to_owned()
    }

    /// Returns the service path
    ///
    /// This is the URL path where the service is mounted (e.g., "/api/users").
    pub fn get_path(&self) -> String {
        self.path.to_owned()
    }

    /// Returns the default query limit
    ///
    /// This limit is used when no explicit `$limit` is provided in queries.
    pub fn get_default_limit(&self) -> Option<u32> {
        self.default_limit
    }

    /// Returns the default query offset
    ///
    /// This offset is used when no explicit `$skip` is provided in queries.
    pub fn get_default_offset(&self) -> Option<u32> {
        self.default_offset
    }

    /// Internal: Registers HTTP routes with the router
    ///
    /// This private method handles the actual route registration, setting up
    /// both collection and individual resource endpoints.
    fn service_handler(
        path: String,
        router: &mut product_os_router::backend::ProductOSRouter,
        service_handler: Arc<ProductOSServiceHandler>,
    ) {
        let service_state = service_handler.clone();

        let log_trace = service_handler.log_trace.clone();
        let collection_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            router.add_backend_route(
                path.as_str(),
                MethodRouter::new()
                    .get(ProductOSServiceHandler::find)
                    .post(ProductOSServiceHandler::create)
                    .with_state(service_state.clone()),
            );
        }));
        if let Err(payload) = collection_result {
            crate::events::emit_registration_failed(&log_trace, "collection_route");
            std::panic::resume_unwind(payload);
        }

        let mut specific_path = path.to_string();
        specific_path.push_str("/:id");

        let resource_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            router.add_backend_route(
                specific_path.as_str(),
                MethodRouter::new()
                    .get(ProductOSServiceHandler::get)
                    .put(ProductOSServiceHandler::update)
                    .patch(ProductOSServiceHandler::patch)
                    .delete(ProductOSServiceHandler::remove)
                    .with_state(service_state),
            );
        }));
        if let Err(payload) = resource_result {
            crate::events::emit_registration_failed(&log_trace, "resource_route");
            std::panic::resume_unwind(payload);
        }
    }

    /*

    const myService = {
      async find(params) {
        return [];
      },
      async get(id, params) {},
      async create(data, params) {},
      async update(id, data, params) {},
      async patch(id, data, params) {},
      async remove(id, params) {},
      setup(app, path) {}
    }

    params contain additional information for the service method call. Some properties in params can be set by Feathers already. Commonly used are:

    params.query - the query parameters from the client, either passed as URL query parameters (see the REST chapter) or through websockets (see Socket.io or Primus).
    params.provider - The transport (rest, socketio or primus) used for this service call. Will be undefined for internal calls from the server (unless passed explicitly).
    params.authentication - The authentication information to use for the authentication service
    params.user - The authenticated user, either set by Feathers authentication or passed explicitly.
    params.connection - If the service call has been made by a real-time transport (e.g. through websockets), params.connection is the connection object that can be used with channels.
    params.headers - The HTTP headers connected to this service call if available. This is either the headers of the REST call or the headers passed when initializing a websocket connection.

    */
    async fn find(
        State(service): State<Arc<ProductOSServiceHandler>>,
        ObservedQuery(query_params): ObservedQuery<HashMap<String, Value>>,
    ) -> Response<Body> {
        let mut diagnostic =
            diagnostics::Operation::new(&service.log_trace, "find", service.store.kind());
        let response = async {
            let store: Arc<ProductOSRelationalStore> = service.get_store();
            let table_name: String = service.get_table_name();
            let identifier_name: String = service.get_identifier_name();

            let mut params: Vec<(String, String)> = vec![];
            for (k, val) in query_params.clone() {
                match val {
                    Value::String(str) => {
                        params.push((k.to_string(), str));
                    }
                    Value::Array(arr) => {
                        for v in arr {
                            match v {
                                Value::String(str) => {
                                    params.push((k.to_string(), str));
                                }
                                _ => {
                                    return diagnostic.error_response(
                                        "query_decode",
                                        "unsupported_query_type",
                                        ProductOSRouterError::Process(
                                            "Query type error".to_string(),
                                        ),
                                        &StatusCode::INTERNAL_SERVER_ERROR,
                                    )
                                }
                            }
                        }
                    }
                    _ => {
                        return diagnostic.error_response(
                            "query_decode",
                            "unsupported_query_type",
                            ProductOSRouterError::Process("Query type error".to_string()),
                            &StatusCode::INTERNAL_SERVER_ERROR,
                        )
                    }
                }
            }

            // Find
            /*
            {
              "total": "<total number of records>",
              "limit": "<max number of items per page>",
              "skip": "<number of skipped items (offset)>",
              "data": [/* data */]
            }
            */
            let query = try_query_to_object(params).and_then(|query_object| {
                query_object_to_query_expression(
                    table_name.clone(),
                    query_object,
                    service.get_default_offset(),
                    service.get_default_limit(),
                )
            });
            match query {
                Ok(query_expression) => {
                    if let product_os_store::Query::QueryComplete(
                        _,
                        _,
                        _,
                        _,
                        _,
                        _,
                        _,
                        _,
                        Some(product_os_store::Fetch::CountWithOffset(offset, limit)),
                        _,
                    ) = query_expression
                    {
                        diagnostic.enter("fetch");
                        let result = store.get_all_specific(&query_expression.clone()).await;
                        diagnostic.enter("row_decode");

                        match result {
                            Ok(rows) => {
                                diagnostic.fetched(rows.len() as u64);
                                let mut values_vec = vec![];

                                for row in rows {
                                    match row_to_object_neutral(row) {
                                        Ok(row_object) => {
                                            let mut object = row_object.clone();
                                            if let serde_json::Value::Object(mut obj) = row_object {
                                                match obj.get(identifier_name.as_str()) {
                                                    None => {}
                                                    Some(id) => {
                                                        obj.insert("_id".to_string(), id.clone());
                                                        object = serde_json::Value::Object(obj);
                                                    }
                                                }

                                                values_vec.push(object);
                                            } else {
                                                diagnostic.skipped_row();
                                            }
                                        }
                                        Err(e) => {
                                            return diagnostic.error_response(
                                                "row_decode",
                                                "row_conversion_failed",
                                                e,
                                                &StatusCode::INTERNAL_SERVER_ERROR,
                                            )
                                        }
                                    }
                                }

                                let rows_object = serde_json::Value::Array(values_vec);

                                diagnostic.enter("count");
                                let total_count = match store
                                    .count(&query_expression, identifier_name.as_str())
                                    .await
                                {
                                    Ok(value) => {
                                        diagnostic.total(value);
                                        serde_json::Number::from(value)
                                    }
                                    Err(e) => {
                                        return diagnostic.store_error_response(
                                            "count",
                                            &e,
                                            ProductOSRouterError::Process(format!(
                                                "Count error: {:?}",
                                                e
                                            )),
                                            &StatusCode::INTERNAL_SERVER_ERROR,
                                        )
                                    }
                                };

                                diagnostic.enter("response_build");
                                let mut response_object = serde_json::Map::new();

                                response_object.insert(String::from("data"), rows_object);
                                response_object.insert(
                                    String::from("total"),
                                    serde_json::Value::Number(total_count),
                                );
                                response_object.insert(
                                    String::from("limit"),
                                    serde_json::Value::Number(serde_json::Number::from(limit)),
                                );
                                response_object.insert(
                                    String::from("offset"),
                                    serde_json::Value::Number(serde_json::Number::from(offset)),
                                );

                                let response = serde_json::Value::Object(response_object);

                                Response::builder()
                                    .status(StatusCode::OK)
                                    .header("content-type", "application/json")
                                    .body(Body::from(response.to_string()))
                                    .unwrap()
                            }
                            Err(e) => diagnostic.store_error_response(
                                "fetch",
                                &e,
                                ProductOSRouterError::Process(format!(
                                    "Unable to fetch records: {:?}",
                                    e
                                )),
                                &StatusCode::INTERNAL_SERVER_ERROR,
                            ),
                        }
                    } else {
                        diagnostic.error_response(
                            "query_convert",
                            "unexpected_query_shape",
                            ProductOSRouterError::Process("Query type error".to_string()),
                            &StatusCode::INTERNAL_SERVER_ERROR,
                        )
                    }
                }
                Err(e) => diagnostic.error_response(
                    "query_convert",
                    query_error_reason(&e),
                    ProductOSRouterError::Process(format!("Problem with query: {:?}", e)),
                    &StatusCode::BAD_REQUEST,
                ),
            }
        }
        .await;
        diagnostic.finish(response.status());
        response
    }

    async fn get(
        State(service): State<Arc<ProductOSServiceHandler>>,
        ObservedPath(identifier): ObservedPath,
        ObservedQuery(query_params): ObservedQuery<HashMap<String, Value>>,
    ) -> Response<Body> {
        let mut diagnostic =
            diagnostics::Operation::new(&service.log_trace, "get", service.store.kind());
        let response = async {
            let store: Arc<ProductOSRelationalStore> = service.get_store();
            let table_name: String = service.get_table_name();
            let identifier_name: String = service.get_identifier_name();

            let mut select_fields = product_os_store::Fields::All;
            let mut sort_by = vec![(identifier_name.clone(), product_os_store::SortOrder::DESC)];

            let mut params: Vec<(String, String)> = vec![];
            for (k, val) in query_params.clone() {
                match val {
                    Value::String(str) => {
                        params.push((k.to_string(), str));
                    }
                    Value::Array(arr) => {
                        for v in arr {
                            match v {
                                Value::String(str) => {
                                    params.push((k.to_string(), str));
                                }
                                _ => {
                                    return diagnostic.error_response(
                                        "query_decode",
                                        "unsupported_query_type",
                                        ProductOSRouterError::Process(
                                            "Query type error".to_string(),
                                        ),
                                        &StatusCode::INTERNAL_SERVER_ERROR,
                                    )
                                }
                            }
                        }
                    }
                    _ => {
                        return diagnostic.error_response(
                            "query_decode",
                            "unsupported_query_type",
                            ProductOSRouterError::Process("Query type error".to_string()),
                            &StatusCode::INTERNAL_SERVER_ERROR,
                        )
                    }
                }
            }

            let query_object = query_to_object(params);
            if let Ok(product_os_store::Query::QueryComplete(
                _,
                _,
                fields,
                _,
                _,
                _,
                _,
                sort,
                _,
                _,
            )) = query_object_to_query_expression(
                table_name.clone(),
                query_object,
                service.get_default_offset(),
                service.get_default_limit(),
            ) {
                if let Some(f) = fields {
                    select_fields = f;
                }

                if let Some(s) = sort {
                    sort_by = s;
                }
            } else {
                diagnostic.query_fallback();
            }

            // Get
            diagnostic.enter("fetch");
            let result = store
                .get_one_specific(&product_os_store::Query::QueryComplete(
                    product_os_store::Table::Table(table_name),
                    None,
                    Some(select_fields),
                    None,
                    Some(product_os_store::Expression::EqualTo(
                        identifier_name.clone(),
                        identifier,
                    )),
                    None,
                    None,
                    Some(sort_by),
                    None,
                    None,
                ))
                .await;

            diagnostic.enter("row_decode");
            if let Ok(row) = &result {
                diagnostic.fetched(u64::from(row.is_some()));
            }

            match result {
                Ok(res) => match res {
                    None => diagnostic.error_response(
                        "fetch",
                        "not_found",
                        ProductOSRouterError::Process(format!(
                            "Not found: {:?}",
                            service.get_identifier_name()
                        )),
                        &StatusCode::NOT_FOUND,
                    ),
                    Some(row) => match row_to_object_neutral(row) {
                        Ok(row_object) => {
                            let mut object = row_object.clone();
                            if let serde_json::Value::Object(mut obj) = row_object {
                                match obj.get(identifier_name.as_str()) {
                                    None => {}
                                    Some(id) => {
                                        obj.insert("_id".to_string(), id.clone());
                                        object = serde_json::Value::Object(obj);
                                    }
                                }

                                Response::builder()
                                    .status(StatusCode::OK)
                                    .header("content-type", "application/json")
                                    .body(Body::from(object.to_string()))
                                    .unwrap()
                            } else {
                                diagnostic.error_response(
                                    "row_decode",
                                    "invalid_row_shape",
                                    ProductOSRouterError::Process(
                                        "Error making request - problem with object".to_string(),
                                    ),
                                    &StatusCode::INTERNAL_SERVER_ERROR,
                                )
                            }
                        }
                        Err(e) => diagnostic.error_response(
                            "row_decode",
                            "row_conversion_failed",
                            ProductOSRouterError::Process(format!("Error making request: {:?}", e)),
                            &StatusCode::INTERNAL_SERVER_ERROR,
                        ),
                    },
                },
                Err(e) => diagnostic.store_error_response(
                    "fetch",
                    &e,
                    ProductOSRouterError::Process(format!("Error making request: {:?}", e)),
                    &StatusCode::INTERNAL_SERVER_ERROR,
                ),
            }
        }
        .await;
        diagnostic.finish(response.status());
        response
    }

    async fn create(
        State(service): State<Arc<ProductOSServiceHandler>>,
        ObservedQuery(query_params): ObservedQuery<HashMap<String, Value>>,
        ObservedJson(payload): ObservedJson,
    ) -> Response<Body> {
        let mut diagnostic =
            diagnostics::Operation::new(&service.log_trace, "create", service.store.kind());
        let response = async {
            let store: Arc<ProductOSRelationalStore> = service.get_store();
            let table_name: String = service.get_table_name();
            // let identifier_name: String = service.get_identifier_name();

            let mut params: Vec<(String, String)> = vec![];
            for (k, val) in query_params.clone() {
                match val {
                    Value::String(str) => {
                        params.push((k.to_string(), str));
                    }
                    Value::Array(arr) => {
                        for v in arr {
                            match v {
                                Value::String(str) => {
                                    params.push((k.to_string(), str));
                                }
                                _ => {
                                    return diagnostic.error_response(
                                        "query_decode",
                                        "unsupported_query_type",
                                        ProductOSRouterError::Process(
                                            "Query type error".to_string(),
                                        ),
                                        &StatusCode::INTERNAL_SERVER_ERROR,
                                    )
                                }
                            }
                        }
                    }
                    _ => {
                        return diagnostic.error_response(
                            "query_decode",
                            "unsupported_query_type",
                            ProductOSRouterError::Process("Query type error".to_string()),
                            &StatusCode::INTERNAL_SERVER_ERROR,
                        )
                    }
                }
            }

            let mut fields = vec![];
            let mut values = vec![];
            let Some(payload_object) = payload.as_object() else {
                return diagnostic.error_response(
                    "payload_convert",
                    "unsupported_payload",
                    ProductOSRouterError::Process("Expected an object payload".into()),
                    &StatusCode::BAD_REQUEST,
                );
            };
            for (name, value) in payload_object.iter() {
                fields.push(name.to_string());
                match value {
                    serde_json::Value::Null => {
                        values.push(product_os_store::Value::Null);
                    }
                    serde_json::Value::Bool(b) => {
                        values.push(product_os_store::Value::Boolean(b.to_owned()))
                    }
                    serde_json::Value::Number(n) => {
                        values.push(product_os_store::Value::BigNumber(i128::from(
                            match n.as_i64() {
                                Some(value) => value,
                                None => {
                                    return diagnostic.error_response(
                                        "payload_convert",
                                        "unsupported_payload",
                                        ProductOSRouterError::Process(
                                            "Expected a signed 64-bit integer".into(),
                                        ),
                                        &StatusCode::BAD_REQUEST,
                                    )
                                }
                            },
                        )));
                    }
                    serde_json::Value::String(s) => {
                        values.push(product_os_store::Value::String(s.to_string()));
                    }
                    serde_json::Value::Array(arr) => {
                        let mut a = vec![];
                        for e in arr {
                            match e {
                                serde_json::Value::Bool(b) => {
                                    a.push(product_os_store::Value::Boolean(b.to_owned()))
                                }
                                serde_json::Value::Number(n) => {
                                    a.push(product_os_store::Value::BigNumber(i128::from(match n
                                        .as_i64()
                                    {
                                        Some(value) => value,
                                        None => {
                                            return diagnostic.error_response(
                                                "payload_convert",
                                                "unsupported_payload",
                                                ProductOSRouterError::Process(
                                                    "Expected a signed 64-bit integer".into(),
                                                ),
                                                &StatusCode::BAD_REQUEST,
                                            )
                                        }
                                    })));
                                }
                                serde_json::Value::String(s) => {
                                    a.push(product_os_store::Value::String(s.to_string()))
                                }
                                _ => {
                                    return diagnostic.error_response(
                                        "payload_convert",
                                        "unsupported_payload",
                                        ProductOSRouterError::Process(
                                            "Error processing request data".to_string(),
                                        ),
                                        &StatusCode::INTERNAL_SERVER_ERROR,
                                    )
                                }
                            }
                        }
                        values.push(product_os_store::Value::Array(a.to_owned()));
                    }
                    serde_json::Value::Object(o) => {
                        values.push(product_os_store::Value::Json(serde_json::Value::Object(
                            o.to_owned(),
                        )));
                    }
                }
            }

            let insert_instruction = product_os_store::Instruction::InstructionComplete(
                product_os_store::InstructionType::Insert,
                table_name,
                Some(product_os_store::Fields::SpecificString(fields)),
                Some(vec![values]),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            );

            diagnostic.enter("execute");
            let result = store.execute(&insert_instruction).await;
            diagnostic.enter("response_build");
            match result {
                Ok(result) => {
                    diagnostic.affected(result.rows_affected);
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/json")
                        .body(Body::from(payload.to_string()))
                        .unwrap()
                }
                Err(e) => diagnostic.store_error_response(
                    "execute",
                    &e,
                    ProductOSRouterError::Process(format!("Error making request: {:?}", e)),
                    &StatusCode::INTERNAL_SERVER_ERROR,
                ),
            }
        }
        .await;
        diagnostic.finish(response.status());
        response
    }

    async fn update(
        State(_service): State<Arc<ProductOSServiceHandler>>,
        ObservedPath(_identifier): ObservedPath,
        ObservedQuery(_query_params): ObservedQuery<HashMap<String, Value>>,
        ObservedJson(_payload): ObservedJson,
    ) -> Response<Body> {
        let diagnostic =
            diagnostics::Operation::new(&_service.log_trace, "update", _service.store.kind());
        let response = async {
            Response::builder()
                .status(StatusCode::NOT_IMPLEMENTED)
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap()
        }
        .await;
        diagnostic.finish(response.status());
        response
    }

    async fn patch(
        State(service): State<Arc<ProductOSServiceHandler>>,
        ObservedPath(identifier): ObservedPath,
        ObservedQuery(query_params): ObservedQuery<HashMap<String, Value>>,
        ObservedJson(payload): ObservedJson,
    ) -> Response<Body> {
        let mut diagnostic =
            diagnostics::Operation::new(&service.log_trace, "patch", service.store.kind());
        let response = async {
            let store: Arc<ProductOSRelationalStore> = service.get_store();
            let table_name: String = service.get_table_name();
            let identifier_name: String = service.get_identifier_name();

            let mut params: Vec<(String, String)> = vec![];
            for (k, val) in query_params.clone() {
                match val {
                    Value::String(str) => {
                        params.push((k.to_string(), str));
                    }
                    Value::Array(arr) => {
                        for v in arr {
                            match v {
                                Value::String(str) => {
                                    params.push((k.to_string(), str));
                                }
                                _ => {
                                    return diagnostic.error_response(
                                        "query_decode",
                                        "unsupported_query_type",
                                        ProductOSRouterError::Process(
                                            "Query type error".to_string(),
                                        ),
                                        &StatusCode::INTERNAL_SERVER_ERROR,
                                    )
                                }
                            }
                        }
                    }
                    _ => {
                        return diagnostic.error_response(
                            "query_decode",
                            "unsupported_query_type",
                            ProductOSRouterError::Process("Query type error".to_string()),
                            &StatusCode::INTERNAL_SERVER_ERROR,
                        )
                    }
                }
            }

            match update_object_to_fields_values(payload.clone()) {
                Ok((fields, values)) => {
                    let update_instruction = product_os_store::Instruction::InstructionComplete(
                        product_os_store::InstructionType::Update,
                        table_name,
                        Some(product_os_store::Fields::SpecificString(fields)),
                        Some(vec![values]),
                        None,
                        Some(product_os_store::Expression::EqualTo(
                            identifier_name,
                            identifier,
                        )),
                        None,
                        None,
                        None,
                        None,
                        None,
                    );

                    diagnostic.enter("execute");
                    let result = store.execute(&update_instruction).await;
                    diagnostic.enter("response_build");
                    match result {
                        Ok(result) => {
                            diagnostic.affected(result.rows_affected);
                            Response::builder()
                                .status(StatusCode::OK)
                                .header("content-type", "application/json")
                                .body(Body::from(payload.to_string()))
                                .unwrap()
                        }
                        Err(e) => diagnostic.store_error_response(
                            "execute",
                            &e,
                            ProductOSRouterError::Process(format!("Error making request: {:?}", e)),
                            &StatusCode::INTERNAL_SERVER_ERROR,
                        ),
                    }
                }
                Err(e) => diagnostic.error_response(
                    "payload_convert",
                    update_error_reason(&e),
                    e,
                    &StatusCode::BAD_REQUEST,
                ),
            }
        }
        .await;
        diagnostic.finish(response.status());
        response
    }

    async fn remove(
        State(service): State<Arc<ProductOSServiceHandler>>,
        ObservedPath(identifier): ObservedPath,
        ObservedQuery(query_params): ObservedQuery<HashMap<String, Value>>,
    ) -> Response<Body> {
        let mut diagnostic =
            diagnostics::Operation::new(&service.log_trace, "remove", service.store.kind());
        let response = async {
            let store: Arc<ProductOSRelationalStore> = service.get_store();
            let table_name: String = service.get_table_name();
            let identifier_name: String = service.get_identifier_name();

            let mut params: Vec<(String, String)> = vec![];
            for (k, val) in query_params.clone() {
                match val {
                    Value::String(str) => {
                        params.push((k.to_string(), str));
                    }
                    Value::Array(arr) => {
                        for v in arr {
                            match v {
                                Value::String(str) => {
                                    params.push((k.to_string(), str));
                                }
                                _ => {
                                    return diagnostic.error_response(
                                        "query_decode",
                                        "unsupported_query_type",
                                        ProductOSRouterError::Process(
                                            "Query type error".to_string(),
                                        ),
                                        &StatusCode::INTERNAL_SERVER_ERROR,
                                    )
                                }
                            }
                        }
                    }
                    _ => {
                        return diagnostic.error_response(
                            "query_decode",
                            "unsupported_query_type",
                            ProductOSRouterError::Process("Query type error".to_string()),
                            &StatusCode::INTERNAL_SERVER_ERROR,
                        )
                    }
                }
            }

            let delete_instruction = product_os_store::Instruction::InstructionComplete(
                product_os_store::InstructionType::Delete,
                table_name,
                None,
                None,
                None,
                Some(product_os_store::Expression::EqualTo(
                    identifier_name,
                    identifier,
                )),
                None,
                None,
                None,
                None,
                None,
            );

            diagnostic.enter("execute");
            let result = store.execute(&delete_instruction).await;
            diagnostic.enter("response_build");
            match result {
                Ok(result) => {
                    diagnostic.affected(result.rows_affected);
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/json")
                        .body(Body::from("{}"))
                        .unwrap()
                }
                Err(e) => diagnostic.store_error_response(
                    "execute",
                    &e,
                    ProductOSRouterError::Process(format!("Error making request: {:?}", e)),
                    &StatusCode::INTERNAL_SERVER_ERROR,
                ),
            }
        }
        .await;
        diagnostic.finish(response.status());
        response
    }
}

#[async_trait]
impl Feature for ProductOSServiceHandler {
    async fn register(
        &self,
        feature: Arc<dyn Feature>,
        base_path: String,
        router: &mut product_os_router::backend::ProductOSRouter,
    ) -> RegistryFeature {
        // Downcast the feature to ProductOSServiceHandler
        // This is safe because we know the feature is a ProductOSServiceHandler when registering
        let service_handler = Arc::new(ProductOSServiceHandler {
            name: self.name.clone(),
            path: self.path.clone(),
            table_name: self.table_name.clone(),
            identifier_name: self.identifier_name.clone(),
            controller: self.controller.clone(),
            store: self.store.clone(),
            default_limit: self.default_limit,
            default_offset: self.default_offset,
            log_trace: self.log_trace.clone(),
        });

        ProductOSServiceHandler::service_handler(base_path.clone(), router, service_handler);
        crate::events::emit_registered(&self.log_trace);

        let mut identifier = self.name.to_owned();
        identifier.push_str("Handler");

        RegistryFeature {
            identifier,
            paths: vec![base_path],
            feature: Some(feature),
            feature_mut: None,
        }
    }

    async fn register_mut(
        &self,
        _feature: Arc<Mutex<dyn Feature>>,
        _base_path: String,
        _router: &mut product_os_router::backend::ProductOSRouter,
    ) -> RegistryFeature {
        crate::events::emit_registration_rejected(
            &self.log_trace,
            "mutable_registration_unsupported",
        );
        panic!("Mutable service handler not allowed to be registered")
    }

    fn identifier(&self) -> String {
        "Content".to_string()
    }

    async fn request(
        &self,
        _action: &What,
        _input: &Option<serde_json::Value>,
        _semver: &str,
    ) -> product_os_router::shared::Response {
        let diagnostic =
            diagnostics::Operation::new(&self.log_trace, "feature_dispatch", self.store.kind());
        let response = product_os_router::shared::ResponseBuilder::new()
            .status(StatusCode::NOT_IMPLEMENTED)
            .header("content-type", "application/json")
            .body(product_os_router::shared::Body::from("{}"))
            .unwrap();
        diagnostic.finish(response.status());
        response
    }

    async fn request_mut(
        &mut self,
        action: &What,
        input: &Option<serde_json::Value>,
        semver: &str,
    ) -> product_os_router::shared::Response {
        self.request(action, input, semver).await
    }
}

fn row_to_object_neutral(row: Row) -> Result<serde_json::Value, ProductOSRouterError> {
    let mut values = serde_json::Map::new();

    for column in row.columns() {
        let value = match row.value(column) {
            Some(DbValue::Null) | None => serde_json::Value::Null,
            Some(DbValue::Bool(value)) => serde_json::Value::Bool(*value),
            Some(DbValue::I64(value)) => serde_json::Value::Number((*value).into()),
            Some(DbValue::F64(value)) => serde_json::Number::from_f64(*value)
                .map(serde_json::Value::Number)
                .unwrap_or(serde_json::Value::Null),
            // Preserve the full precision of database decimals in JSON.
            Some(DbValue::Decimal(value)) => serde_json::Value::String(value.to_string()),
            Some(DbValue::Text(value)) => serde_json::Value::String(value.clone()),
            Some(DbValue::Bytes(value)) => serde_json::Value::Array(
                value
                    .iter()
                    .map(|value| serde_json::Value::Number((*value).into()))
                    .collect(),
            ),
            Some(DbValue::Json(value)) => value.clone(),
            Some(DbValue::Timestamp(value)) => serde_json::Value::String(value.to_rfc3339()),
            Some(DbValue::Uuid(value)) => serde_json::Value::String(value.to_string()),
        };
        values.insert(column.to_owned(), value);
    }

    Ok(serde_json::Value::Object(values))
}

/// Convert bracketed query parameters into a JSON object.
/// Conflicting paths return null, which the query converter rejects.
pub fn query_to_object(query: Vec<(String, String)>) -> serde_json::Value {
    // A null sentinel is rejected by the query converter if paths conflict.
    try_query_to_object(query).unwrap_or(serde_json::Value::Null)
}

fn try_query_to_object(
    query: Vec<(String, String)>,
) -> Result<serde_json::Value, ProductOSRouterError> {
    use serde_json::Value as JsonValue;
    let mut object = JsonValue::Object(serde_json::Map::new());
    for (full_key, value) in query {
        let mut key = full_key
            .split('[')
            .next()
            .ok_or_else(|| query_error("query_path_conflict"))?
            .to_string();
        let mut cursor = &mut object;
        let mut array_end = false;
        let mut captures = OBJECT_ARRAY_ELEMENT_REGEX
            .captures_iter(&full_key)
            .peekable();
        let mut depth = 0;
        while let Some(capture) = captures.next() {
            depth += 1;
            if depth > 32 {
                return Err(query_error("query_depth_exceeded"));
            }
            let part = &capture[1];
            let map = cursor
                .as_object_mut()
                .ok_or_else(|| query_error("query_path_conflict"))?;
            cursor = map.entry(key.clone()).or_insert_with(|| {
                if part.is_empty() {
                    JsonValue::Array(Vec::new())
                } else {
                    JsonValue::Object(serde_json::Map::new())
                }
            });
            if part.is_empty() {
                if !cursor.is_array() || captures.peek().is_some() {
                    return Err(query_error("query_path_conflict"));
                }
                array_end = true;
                break;
            }
            if !cursor.is_object() {
                return Err(query_error("query_path_conflict"));
            }
            key = part.to_string();
        }
        if array_end {
            cursor
                .as_array_mut()
                .ok_or_else(|| query_error("query_path_conflict"))?
                .push(JsonValue::String(value));
        } else {
            let map = cursor
                .as_object_mut()
                .ok_or_else(|| query_error("query_path_conflict"))?;
            if map
                .get(&key)
                .is_some_and(|existing| existing.is_object() || existing.is_array())
            {
                return Err(query_error("query_path_conflict"));
            }
            map.insert(key, JsonValue::String(value));
        }
    }
    Ok(object)
}

/// Converts a query string to a JSON object
///
/// Parses a URL query string in the format `key1=value1&key2=value2` and converts
/// it to a nested JSON structure using the same logic as [`query_to_object`].
///
/// # Arguments
///
/// * `query_string` - A URL-encoded query string (e.g., "name=John&age[$gt]=21")
///
/// # Returns
///
/// A `serde_json::Value` representing the query as a JSON object.
///
/// # Example
///
/// ```rust
/// # use product_os_service_handler::query_string_to_object;
/// let query_str = "name=John&age[$gt]=21".to_string();
/// let result = query_string_to_object(query_str);
/// // result: {"name": "John", "age": {"$gt": "21"}}
/// ```
pub fn query_string_to_object(query_string: String) -> serde_json::Value {
    let query_string_elements = query_string.split("&").collect::<Vec<&str>>();

    let mut query_array = Vec::new();
    for element in query_string_elements {
        let key_value = element.split("=").collect::<Vec<&str>>();
        if key_value.len() == 2 {
            let full_key = key_value.first().unwrap().to_string();
            let value = key_value.get(1).unwrap().to_string();

            query_array.push((full_key, value));
        }
    }

    query_to_object(query_array)
}

/// Converts a JSON object back to a query string
///
/// This is the inverse operation of [`query_to_object`], converting a nested JSON
/// structure back into a URL query string format compatible with FeathersJS.
///
/// # Arguments
///
/// * `query_object` - A JSON value to convert to query string format
/// * `prefix` - A prefix for nested keys (use empty string for top-level)
///
/// # Returns
///
/// A URL query string representation of the JSON object.
///
/// # Example
///
/// ```rust
/// # use product_os_service_handler::object_to_query_string;
/// # use serde_json::json;
/// let obj = json!({"name": "John", "age": {"$gt": 21}});
/// let query_str = object_to_query_string(obj, String::new());
/// // result: "name=John&age[$gt]=21"
/// ```
pub fn object_to_query_string(query_object: serde_json::Value, prefix: String) -> String {
    let mut query_string = String::new();

    match query_object {
        serde_json::Value::Object(object) => {
            for (mut key, value) in object {
                match value.clone() {
                    serde_json::Value::Array(array) => {
                        if !prefix.is_empty() {
                            key = format!("{prefix}[{key}]");
                        }

                        for (counter, val) in array.iter().enumerate() {
                            match val {
                                serde_json::Value::Object(_) | serde_json::Value::Array(_) => {
                                    let array_prefix = if !prefix.is_empty() {
                                        format!("{prefix}[{counter}]")
                                    } else {
                                        format!("{key}[{counter}]")
                                    };

                                    query_string.push_str(
                                        object_to_query_string(val.clone(), array_prefix).as_str(),
                                    );
                                    query_string.push('&');
                                }
                                serde_json::Value::Bool(boolean) => {
                                    let b = boolean.to_string();
                                    query_string.push_str(format!("{key}[]={b}&").as_str())
                                }
                                serde_json::Value::Number(number) => {
                                    let n = number.to_string();
                                    query_string.push_str(format!("{key}[]={n}&").as_str())
                                }
                                serde_json::Value::String(string) => {
                                    let s = string;
                                    query_string.push_str(format!("{key}[]={s}&").as_str())
                                }
                                serde_json::Value::Null => {}
                            }
                        }
                    }
                    serde_json::Value::Object(object) => {
                        if object.contains_key("_bsontype") {
                            #[allow(clippy::collapsible_match)] // Clearer as separate steps
                            match object.get("_bsontype") {
                                None => {}
                                Some(value) => {
                                    if let serde_json::Value::String(val) = value {
                                        if val.as_str() == "ObjectID" {
                                            match object.get("id") {
                                                None => {}
                                                Some(identifier) => {
                                                    if let serde_json::Value::Array(array) =
                                                        identifier
                                                    {
                                                        let mut hex_value = String::new();
                                                        for hex in array {
                                                            if let serde_json::Value::Number(
                                                                number,
                                                            ) = hex
                                                            {
                                                                hex_value.push_str(
                                                                    format!(
                                                                        "{:x}",
                                                                        number.as_i64().unwrap()
                                                                    )
                                                                    .as_str(),
                                                                );
                                                            }
                                                        }

                                                        if !prefix.is_empty() {
                                                            key = format!("{prefix}[{key}]");
                                                        }

                                                        query_string.push_str(
                                                            format!("{key}={hex_value}&").as_str(),
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        } else {
                            let object_prefix = if !prefix.is_empty() {
                                format!("{prefix}[{key}]")
                            } else {
                                key
                            };

                            query_string.push_str(
                                object_to_query_string(value.clone(), object_prefix).as_str(),
                            );
                            query_string.push('&');
                        }
                    }
                    serde_json::Value::Bool(boolean) => {
                        if !prefix.is_empty() {
                            key = format!("{prefix}[{key}]");
                        }

                        let b = boolean.to_string();
                        query_string.push_str(format!("{key}={b}&").as_str())
                    }
                    serde_json::Value::Number(number) => {
                        if !prefix.is_empty() {
                            key = format!("{prefix}[{key}]");
                        }

                        let n = number.to_string();
                        query_string.push_str(format!("{key}={n}&").as_str())
                    }
                    serde_json::Value::String(string) => {
                        if !prefix.is_empty() {
                            key = format!("{prefix}[{key}]");
                        }

                        let s = string;
                        query_string.push_str(format!("{key}={s}&").as_str())
                    }
                    serde_json::Value::Null => {
                        if !prefix.is_empty() {
                            key = format!("{prefix}[{key}]");
                        }

                        query_string.push_str(format!("{key}=&").as_str())
                    }
                }
            }

            query_string.trim_matches(&['&'] as &[_]).to_string()
        }
        _ => query_string,
    }
}

fn invalid_query_shape() -> ProductOSRouterError {
    ProductOSRouterError::Process("Unsupported query control value".into())
}

fn query_error(reason: &'static str) -> ProductOSRouterError {
    ProductOSRouterError::Process(reason.into())
}

fn query_error_reason(error: &ProductOSRouterError) -> &'static str {
    match error {
        ProductOSRouterError::Process(reason) => match reason.as_str() {
            "query_path_conflict" => "query_path_conflict",
            "invalid_query_operand" => "invalid_query_operand",
            "invalid_query_operator" => "invalid_query_operator",
            "query_depth_exceeded" => "query_depth_exceeded",
            "query_group_too_large" => "query_group_too_large",
            _ => "invalid_query",
        },
        _ => "invalid_query",
    }
}

fn parse_query_number<T: FromStr>(value: &serde_json::Value) -> Result<T, ProductOSRouterError> {
    value
        .as_str()
        .and_then(|text| text.parse::<T>().ok())
        .ok_or_else(invalid_query_shape)
}

fn query_object_to_query_expression(
    table_name: String,
    object: serde_json::Value,
    default_offset: Option<u32>,
    default_limit: Option<u32>,
) -> Result<product_os_store::Query, ProductOSRouterError> {
    let table = product_os_store::Table::Table(table_name);
    let join = None;
    let mut fields = Some(product_os_store::Fields::All);
    let distinct = None;
    // let mut expression = Some(product_os_store::Expression::Empty);
    let group_by = None;
    let having = None;
    let mut sort_by = None;
    let offset = default_offset.unwrap_or_default();
    let limit = default_limit.unwrap_or(100);
    let mut fetch = Some(product_os_store::Fetch::CountWithOffset(offset, limit));
    let table_creation = None;

    let mut filter_expression = vec![];

    match object.as_object() {
        None => return Err(invalid_query_shape()),
        Some(query_object) => {
            for (key, value) in query_object {
                match key.as_str() {
                    "$limit" => {
                        if let Some(product_os_store::Fetch::CountWithOffset(offset, _)) = fetch {
                            fetch = Some(product_os_store::Fetch::CountWithOffset(offset, parse_query_number::<u32>(value)?));
                        }
                    },
                    "$skip" => {
                        if let Some(product_os_store::Fetch::CountWithOffset(_, count)) = fetch {
                            fetch = Some(product_os_store::Fetch::CountWithOffset(parse_query_number::<u32>(value)?, count));
                        }
                    },
                    "$sort" => {
                        let mut sort_vec = vec!();
                        for (key, value) in value.as_object().ok_or_else(invalid_query_shape)? {
                            match parse_query_number::<i32>(value)? {
                                -1 => sort_vec.push((key.to_string(), product_os_store::SortOrder::DESC)),
                                _ => sort_vec.push((key.to_string(), product_os_store::SortOrder::ASC))
                            }
                        }
                        sort_by = Some(sort_vec);
                    }
                    "$select" => {
                        let mut array = vec!();
                        let value_array = value.as_array().ok_or_else(invalid_query_shape)?;

                        for value in value_array {
                            array.push(value.as_str().ok_or_else(invalid_query_shape)?.to_string());
                        }

                        fields = Some(product_os_store::Fields::SpecificString(array));
                    }
                    "$or" => {
                        match query_object_to_expression(value, 1) {
                            Ok(expression) => filter_expression.push(expression),
                            Err(e) => return Err(e)
                        };
                    },
                    key /* $eq */ => {
                        build_query(&mut filter_expression, key, value, 0)?;
                    }
                }
            }
        }
    }

    let and_expression_count = filter_expression.len();

    let expression = match and_expression_count {
        0 => None,
        1 => Some(filter_expression.remove(0)),
        2 => Some(product_os_store::Expression::And(
            Box::new(filter_expression.remove(0)),
            Box::new(filter_expression.remove(0)),
        )),
        3 => Some(product_os_store::Expression::And3(
            Box::new(filter_expression.remove(0)),
            Box::new(filter_expression.remove(0)),
            Box::new(filter_expression.remove(0)),
        )),
        4 => Some(product_os_store::Expression::And4(
            Box::new(filter_expression.remove(0)),
            Box::new(filter_expression.remove(0)),
            Box::new(filter_expression.remove(0)),
            Box::new(filter_expression.remove(0)),
        )),
        5 => Some(product_os_store::Expression::And5(
            Box::new(filter_expression.remove(0)),
            Box::new(filter_expression.remove(0)),
            Box::new(filter_expression.remove(0)),
            Box::new(filter_expression.remove(0)),
            Box::new(filter_expression.remove(0)),
        )),
        _ => {
            return Err(query_error("query_group_too_large"));
        }
    };

    Ok(product_os_store::Query::QueryComplete(
        table,
        join,
        fields,
        distinct,
        expression,
        group_by,
        having,
        sort_by,
        fetch,
        table_creation,
    ))

    /*
        Table, // table, Option is for providing an alias
        Option<Join>, // join
        Option<Fields>, // fields
        Option<(DistinctType, Vec<String>)>, // distinct
        Option<Expression>, // where conditions
        Option<Vec<String>>, // group_by, PostgreSQL evaluates the GROUP BY clause after the FROM and WHERE clauses and before the HAVING SELECT, DISTINCT, ORDER BY and LIMIT/FETCH clauses
        Option<Expression>, // having, PostgreSQL evaluates the HAVING clause after the FROM, WHERE, GROUP BY, and before the SELECT, DISTINCT, ORDER BY and LIMIT/FETCH clauses
        Option<Vec<(String, SortOrder)>>, // sort_by
        Option<Fetch>, // fetch
        Option<(bool, String)> // Into -> temporary/permanent table name creation
    */
}

fn query_scalar(value: &serde_json::Value) -> Result<String, ProductOSRouterError> {
    match value {
        serde_json::Value::String(text) => Ok(text.clone()),
        serde_json::Value::Number(number) => Ok(number.to_string()),
        serde_json::Value::Bool(boolean) => Ok(boolean.to_string()),
        _ => Err(query_error("invalid_query_operand")),
    }
}

fn query_values(
    value: &serde_json::Value,
) -> Result<Vec<product_os_store::Value>, ProductOSRouterError> {
    value
        .as_array()
        .ok_or_else(|| query_error("invalid_query_operand"))?
        .iter()
        .map(|item| query_scalar(item).map(product_os_store::Value::String))
        .collect()
}

/// Convert each filter recursively and propagate malformed operator values.
fn build_query(
    filters: &mut Vec<Expression>,
    key: &str,
    value: &serde_json::Value,
    depth: usize,
) -> Result<(), ProductOSRouterError> {
    if depth > 32 {
        return Err(query_error("query_depth_exceeded"));
    }
    if key == "$or" {
        filters.push(query_object_to_expression(value, depth + 1)?);
        return Ok(());
    }
    if key.starts_with('$') {
        return Err(query_error("invalid_query_operator"));
    }
    match value {
        serde_json::Value::Object(object) => {
            if object.is_empty() {
                return Err(query_error("invalid_query_operand"));
            }
            for (operator, operand) in object {
                let expression = match operator.as_str() {
                    "$in" => Expression::In(key.into(), query_values(operand)?),
                    "$nin" => Expression::Not(Box::new(Expression::In(
                        key.into(),
                        query_values(operand)?,
                    ))),
                    "$lt" => Expression::LessThan(key.into(), query_scalar(operand)?),
                    "$lte" => Expression::LessThanEqualTo(key.into(), query_scalar(operand)?),
                    "$gt" => Expression::GreaterThan(key.into(), query_scalar(operand)?),
                    "$gte" => Expression::GreaterThanEqualTo(key.into(), query_scalar(operand)?),
                    "$ne" => Expression::NotEqualTo(key.into(), query_scalar(operand)?),
                    "$eq" => Expression::EqualTo(key.into(), query_scalar(operand)?),
                    _ if operator.starts_with('$') => {
                        return Err(query_error("invalid_query_operator"))
                    }
                    _ => {
                        let nested_key = format!("{key}->>'{operator}'");
                        build_query(filters, &nested_key, operand, depth + 1)?;
                        continue;
                    }
                };
                filters.push(expression);
            }
        }
        serde_json::Value::Array(_) => {
            filters.push(Expression::In(key.into(), query_values(value)?))
        }
        _ => filters.push(Expression::Like(
            key.into(),
            query_scalar(value)?.replace('*', "%"),
        )),
    }
    Ok(())
}

/// Convert an OR group, accepting arrays or indexed objects of filter objects.
fn query_object_to_expression(
    value: &serde_json::Value,
    depth: usize,
) -> Result<Expression, ProductOSRouterError> {
    if depth > 32 {
        return Err(query_error("query_depth_exceeded"));
    }
    if value.as_array().is_some_and(|items| items.len() > 5)
        || value.as_object().is_some_and(|items| items.len() > 5)
    {
        return Err(query_error("query_group_too_large"));
    }
    let mut terms = Vec::new();
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                let object = item
                    .as_object()
                    .ok_or_else(|| query_error("invalid_query_operand"))?;
                let mut filters = Vec::new();
                for (key, operand) in object {
                    build_query(&mut filters, key, operand, depth + 1)?;
                }
                let mut terms_iter = filters.into_iter();
                let first = terms_iter
                    .next()
                    .ok_or_else(|| query_error("invalid_query_operand"))?;
                terms.push(terms_iter.fold(first, |left, right| {
                    Expression::And(Box::new(left), Box::new(right))
                }));
            }
        }
        serde_json::Value::Object(object)
            if object.keys().all(|key| key.parse::<usize>().is_ok()) =>
        {
            for item in object.values() {
                let mut filters = Vec::new();
                for (key, operand) in item
                    .as_object()
                    .ok_or_else(|| query_error("invalid_query_operand"))?
                {
                    build_query(&mut filters, key, operand, depth + 1)?;
                }
                let mut terms_iter = filters.into_iter();
                let first = terms_iter
                    .next()
                    .ok_or_else(|| query_error("invalid_query_operand"))?;
                terms.push(terms_iter.fold(first, |left, right| {
                    Expression::And(Box::new(left), Box::new(right))
                }));
            }
        }
        serde_json::Value::Object(object) => {
            for (key, operand) in object {
                let mut filters = Vec::new();
                build_query(&mut filters, key, operand, depth + 1)?;
                let mut terms_iter = filters.into_iter();
                let first = terms_iter
                    .next()
                    .ok_or_else(|| query_error("invalid_query_operand"))?;
                terms.push(terms_iter.fold(first, |left, right| {
                    Expression::And(Box::new(left), Box::new(right))
                }));
            }
        }
        _ => return Err(query_error("invalid_query_operand")),
    }
    if terms.len() > 5 {
        return Err(query_error("query_group_too_large"));
    }
    let mut terms = terms.into_iter();
    let first = terms
        .next()
        .ok_or_else(|| query_error("invalid_query_operand"))?;
    Ok(terms.fold(first, |left, right| {
        Expression::Or(Box::new(left), Box::new(right))
    }))
}

fn update_object_to_fields_values(
    object: serde_json::Value,
) -> Result<(Vec<String>, Vec<product_os_store::Value>), ProductOSRouterError> {
    let mut fields = vec![];
    let mut values = vec![];

    match object.as_object() {
        None => return Err(invalid_update_payload()),
        Some(update_object) => {
            for (key, value) in update_object {
                match build_update_object(&mut fields, &mut values, key, value, false, None) {
                    Ok(_) => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }

    Ok((fields, values))
}

fn invalid_update_payload() -> ProductOSRouterError {
    ProductOSRouterError::Process("Unsupported update payload value".into())
}

fn signed_update_number(number: &serde_json::Number) -> Result<i128, ProductOSRouterError> {
    number
        .as_i64()
        .map(i128::from)
        .ok_or_else(|| ProductOSRouterError::Process("unsupported_update_number".into()))
}

fn update_error_reason(error: &ProductOSRouterError) -> &'static str {
    match error {
        ProductOSRouterError::Process(reason) if reason == "unsupported_update_number" => {
            "unsupported_update_number"
        }
        ProductOSRouterError::Process(reason) if reason == "unsupported_update_operator" => {
            "unsupported_update_operator"
        }
        _ => "unsupported_payload",
    }
}

fn build_update_object(
    fields: &mut Vec<String>,
    values: &mut Vec<product_os_store::Value>,
    key: &str,
    value: &serde_json::Value,
    is_json: bool,
    json_key: Option<&str>,
) -> Result<(), ProductOSRouterError> {
    match value {
        serde_json::Value::Object(obj) => {
            for (sub_key, sub_value) in obj {
                match sub_key.as_str() {
                    "$push" => {
                        if let serde_json::Value::Object(obj) = sub_value {
                            if obj.len() != 1 {
                                return Err(invalid_update_payload());
                            }
                            let mut extended_key = String::new();
                            let mut sub_value = serde_json::Value::Object(serde_json::Map::new());

                            for (s_key, s_value) in obj {
                                extended_key = s_key.clone();
                                sub_value = s_value.clone();
                            }

                            extended_key.push(',');
                            extended_key.push_str("999999999");

                            match update_key_value_to_fields_values(
                                fields,
                                values,
                                key,
                                &sub_value,
                                true,
                                Some(extended_key.as_str()),
                            ) {
                                Ok(_) => {}
                                Err(e) => return Err(e),
                            }
                        } else {
                            return Err(invalid_update_payload());
                        }
                    }
                    "$pull" => {
                        /*
                        Remove the last tag:
                        UPDATE test SET data = data #- '{tags,-1}'
                        */
                        return Err(ProductOSRouterError::Process(
                            "unsupported_update_operator".into(),
                        ));
                    }
                    _ if sub_key.starts_with('$') => {
                        return Err(ProductOSRouterError::Process(
                            "unsupported_update_operator".into(),
                        ));
                    }
                    _ => {
                        let extended_key = match json_key {
                            None => String::from(sub_key),
                            Some(jk) => {
                                let mut extended_key = jk.to_string();

                                extended_key.push(',');
                                extended_key.push_str(sub_key.as_str());

                                extended_key
                            }
                        };

                        match update_key_value_to_fields_values(
                            fields,
                            values,
                            key,
                            sub_value,
                            true,
                            Some(extended_key.as_str()),
                        ) {
                            Ok(_) => {}
                            Err(e) => return Err(e),
                        }

                        /*
                        match sub_value {
                            serde_json::Value::Object(obj) => {
                                if obj.keys().len() > 1 {
                                    match update_key_value_to_fields_values(fields, values, key, sub_value, true, Some(extended_key.as_str())) {
                                        Ok(_) => {}
                                        Err(e) => return Err(e)
                                    }
                                }
                                else {
                                    build_update_object(fields, values, key, sub_value, true, Some(extended_key.as_str()));
                                }
                            },
                            _ => {
                                match update_key_value_to_fields_values(fields, values, key, sub_value, true, Some(extended_key.as_str())) {
                                    Ok(_) => {}
                                    Err(e) => return Err(e)
                                }
                            }
                        }
                        */
                    }
                }
            }
        }
        _ => {
            match update_key_value_to_fields_values(fields, values, key, value, is_json, json_key) {
                Ok(_) => {}
                Err(e) => return Err(e),
            }
        }
    }

    Ok(())
}

fn update_key_value_to_fields_values(
    fields: &mut Vec<String>,
    values: &mut Vec<product_os_store::Value>,
    key: &str,
    value: &serde_json::Value,
    is_json: bool,
    json_key: Option<&str>,
) -> Result<(), ProductOSRouterError> {
    if fields.contains(&key.to_string()) && is_json {
        match fields.iter().position(|field| field == key) {
            Some(field_position) => {
                let current_value = values.remove(field_position);

                if let product_os_store::Value::JsonSet(key, jkey, jvalue) = current_value {
                    let store_value = match value {
                        serde_json::Value::Null => product_os_store::Value::Null,
                        serde_json::Value::Bool(b) => {
                            product_os_store::Value::Boolean(b.to_owned())
                        }
                        serde_json::Value::Number(n) => {
                            product_os_store::Value::BigNumber(signed_update_number(n)?)
                        }
                        serde_json::Value::String(s) => {
                            product_os_store::Value::String(s.to_string())
                        }
                        serde_json::Value::Array(arr) => {
                            let mut a = vec![];
                            for e in arr {
                                match e {
                                    serde_json::Value::Bool(b) => {
                                        a.push(product_os_store::Value::Boolean(b.to_owned()))
                                    }
                                    serde_json::Value::Number(n) => {
                                        a.push(product_os_store::Value::BigNumber(
                                            signed_update_number(n)?,
                                        ))
                                    }
                                    serde_json::Value::String(s) => {
                                        a.push(product_os_store::Value::String(s.to_string()))
                                    }
                                    _ => {
                                        return Err(ProductOSRouterError::Process(
                                            "Error processing request data".to_string(),
                                        ))
                                    }
                                }
                            }

                            product_os_store::Value::Array(a.to_owned())
                        }
                        obj => product_os_store::Value::Json(obj.clone()),
                    };

                    values.insert(
                        field_position,
                        product_os_store::Value::JsonSet(
                            Box::new(product_os_store::Value::JsonSet(
                                key.clone(),
                                jkey.clone(),
                                jvalue.clone(),
                            )),
                            json_key.ok_or_else(invalid_update_payload)?.to_string(),
                            Box::new(store_value),
                        ),
                    );
                } else {
                    return Err(invalid_update_payload());
                }
            }
            None => {
                return Err(ProductOSRouterError::Process(
                    "Error processing request data".to_string(),
                ))
            }
        }
    } else {
        fields.push(key.to_string());

        match value {
            serde_json::Value::Null => {
                if is_json {
                    values.push(product_os_store::Value::JsonSet(
                        Box::new(product_os_store::Value::Raw(key.to_string())),
                        json_key.ok_or_else(invalid_update_payload)?.to_string(),
                        Box::new(product_os_store::Value::Null),
                    ));
                } else {
                    values.push(product_os_store::Value::Null);
                }
            }
            serde_json::Value::Bool(b) => {
                if is_json {
                    values.push(product_os_store::Value::JsonSet(
                        Box::new(product_os_store::Value::Raw(key.to_string())),
                        json_key.ok_or_else(invalid_update_payload)?.to_string(),
                        Box::new(product_os_store::Value::Boolean(b.to_owned())),
                    ));
                } else {
                    values.push(product_os_store::Value::Boolean(b.to_owned()));
                }
            }
            serde_json::Value::Number(n) => {
                if is_json {
                    values.push(product_os_store::Value::JsonSet(
                        Box::new(product_os_store::Value::Raw(key.to_string())),
                        json_key.ok_or_else(invalid_update_payload)?.to_string(),
                        Box::new(product_os_store::Value::BigNumber(signed_update_number(n)?)),
                    ));
                } else {
                    values.push(product_os_store::Value::BigNumber(signed_update_number(n)?));
                }
            }
            serde_json::Value::String(s) => {
                if is_json {
                    values.push(product_os_store::Value::JsonSet(
                        Box::new(product_os_store::Value::Raw(key.to_string())),
                        json_key.ok_or_else(invalid_update_payload)?.to_string(),
                        Box::new(product_os_store::Value::String(s.to_string())),
                    ));
                } else {
                    values.push(product_os_store::Value::String(s.to_string()));
                }
            }
            serde_json::Value::Array(arr) => {
                let mut a = vec![];
                for e in arr {
                    match e {
                        serde_json::Value::Bool(b) => {
                            a.push(product_os_store::Value::Boolean(b.to_owned()))
                        }
                        serde_json::Value::Number(n) => {
                            a.push(product_os_store::Value::BigNumber(signed_update_number(n)?))
                        }
                        serde_json::Value::String(s) => {
                            a.push(product_os_store::Value::String(s.to_string()))
                        }
                        _ => {
                            return Err(ProductOSRouterError::Process(
                                "Error processing request data".to_string(),
                            ))
                        }
                    }
                }

                if is_json {
                    values.push(product_os_store::Value::JsonSet(
                        Box::new(product_os_store::Value::Raw(key.to_string())),
                        json_key.ok_or_else(invalid_update_payload)?.to_string(),
                        Box::new(product_os_store::Value::Array(a.to_owned())),
                    ));
                } else {
                    values.push(product_os_store::Value::Array(a.to_owned()));
                }
            }
            obj => {
                if is_json {
                    values.push(product_os_store::Value::JsonSet(
                        Box::new(product_os_store::Value::Raw(key.to_string())),
                        json_key.ok_or_else(invalid_update_payload)?.to_string(),
                        Box::new(product_os_store::Value::Json(obj.clone())),
                    ));
                } else {
                    values.push(product_os_store::Value::Json(obj.clone()));
                }
            }
        }
    }

    Ok(())
}

/*
    jsonb_set(
        jsonb_set(
            '{age:26}'::jsonb,
            '{age}',
            '"30"'::jsonb)::jsonb,
        '{city}',
        '"new york city"'::jsonb
    )
*/

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    use std::sync::Mutex as StdMutex;
    #[derive(Default)]
    struct Capture(StdMutex<Vec<(String, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|f| {
                    (
                        f.key.into(),
                        match f.value {
                            FieldValue::Code(v) => v.into(),
                            FieldValue::Explanation(v) => v.as_str().into(),
                            FieldValue::DurationMs(v) => v.to_string(),
                            FieldValue::StatusCode(v) => v.to_string(),
                            FieldValue::Count(v) => v.to_string(),
                            FieldValue::CodeLocation(v) => {
                                format!("{}:{}", v.component(), v.path())
                            }
                            _ => panic!("unexpected value"),
                        },
                    )
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), fields));
            Ok(())
        }
    }
    fn fixture() -> (Arc<ProductOSServiceHandler>, Arc<Capture>) {
        let config = product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sink,
            host: "PRIVATE_HOST".into(),
            port: 5432,
            secure: false,
            db_name: "PRIVATE_DB".into(),
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
            connection_url: None,
        };
        let capture = Arc::new(Capture::default());
        let service = ProductOSServiceHandler {
            name: "PRIVATE_SERVICE".into(),
            path: "/PRIVATE_ROUTE".into(),
            table_name: "private_table".into(),
            identifier_name: "id".into(),
            controller: None,
            store: Arc::new(ProductOSRelationalStore::try_new(&config).unwrap()),
            default_limit: Some(100),
            default_offset: Some(0),
            log_trace: LogTrace::from_arc(capture.clone()),
        };
        (Arc::new(service), capture)
    }
    fn has(fields: &[(String, String)], key: &str, value: &str) -> bool {
        fields.iter().any(|(k, v)| k == key && v == value)
    }

    #[tokio::test]
    async fn extraction_rejections_preserve_http_responses_and_exclude_input() {
        use product_os_router::backend::{FromRequest, FromRequestParts, Request};

        let (service, capture) = fixture();
        let (mut parts, _) = Request::builder()
            .uri("/?PRIVATE_QUERY=value")
            .body(())
            .unwrap()
            .into_parts();
        let response = ObservedQuery::<Vec<u32>>::from_request_parts(&mut parts, &service)
            .await
            .err()
            .unwrap();
        assert!(response.status().is_client_error());
        let request = Request::builder()
            .header("content-type", "application/json")
            .body(Body::from("{PRIVATE_BODY"))
            .unwrap();
        let response = ObservedJson::from_request(request, &service)
            .await
            .err()
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let request = Request::builder().body(Body::from("PRIVATE_BODY")).unwrap();
        let response = ObservedJson::from_request(request, &service)
            .await
            .err()
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
        let response = ObservedPath::from_request_parts(&mut parts, &service)
            .await
            .err()
            .unwrap();
        // The backends classify a missing path parameter differently.
        #[cfg(feature = "framework_axum")]
        assert!(response.status().is_server_error());
        #[cfg(not(feature = "framework_axum"))]
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let request = Request::builder()
            .header("content-type", "application/json")
            .body(Body::from("{\"ok\":true}"))
            .unwrap();
        assert!(ObservedJson::from_request(request, &service).await.is_ok());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 4);
        assert!(has(&records[0].1, "reason", "query_extraction_failed"));
        assert!(has(&records[1].1, "reason", "json_extraction_failed"));
        assert!(has(&records[2].1, "status", "415"));
        assert!(has(&records[3].1, "reason", "path_extraction_failed"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[cfg(feature = "framework_axum")]
    #[tokio::test]
    async fn registered_routes_report_extraction_rejections_before_crud() {
        use product_os_router::backend::{Request, ServiceExt};

        let (service, capture) = fixture();
        let mut router = product_os_router::backend::ProductOSRouter::new();
        ProductOSServiceHandler::service_handler("/PRIVATE_ROUTE".into(), &mut router, service);
        let app = router.into_axum_router();

        let malformed_json = Request::builder()
            .method("POST")
            .uri("/PRIVATE_ROUTE")
            .header("content-type", "application/json")
            .body(Body::from("{PRIVATE_BODY"))
            .unwrap();
        let response = app.clone().oneshot(malformed_json).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        let invalid_path = Request::builder()
            .uri("/PRIVATE_ROUTE/%FF")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(invalid_path).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert!(records
            .iter()
            .all(|(code, _)| code == events::OPERATION_REJECTED.code.as_str()));
        assert!(has(&records[0].1, "operation", "request_extract"));
        assert!(has(&records[0].1, "reason", "json_extraction_failed"));
        assert!(has(&records[1].1, "reason", "path_extraction_failed"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[cfg(all(
        feature = "pathway-service",
        feature = "framework_flow",
        not(feature = "framework_axum")
    ))]
    #[tokio::test]
    async fn native_registered_routes_reject_malformed_json_before_crud() {
        use product_os_router::pathway::{RequestContext, Service};

        let (service, capture) = fixture();
        let mut router = product_os_router::backend::ProductOSRouter::new();
        ProductOSServiceHandler::service_handler("/PRIVATE_ROUTE".into(), &mut router, service);
        let request = product_os_router::backend::Request::builder()
            .method("POST")
            .uri("/PRIVATE_ROUTE")
            .header("content-type", "application/json")
            .body(Body::from("{PRIVATE_BODY"))
            .unwrap();
        let response = router
            .execute(request, &RequestContext::new())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let records = capture.0.lock().unwrap();
        assert!(records
            .iter()
            .any(|(code, _)| code == events::OPERATION_REJECTED.code.as_str()));
        assert!(!format!("{records:?}").contains("PRIVATE_BODY"));
    }

    #[test]
    fn invalid_total_is_reported_without_a_fabricated_count() {
        let (service, capture) = fixture();
        let mut operation =
            diagnostics::Operation::new(&service.log_trace, "find", service.store.kind());
        operation.total(-1);
        operation.finish(StatusCode::OK);
        let records = capture.0.lock().unwrap();
        assert!(records[0].0.ends_with("operation.degraded"));
        assert!(has(&records[0].1, "reason", "invalid_total_count"));
        assert!(!records[0].1.iter().any(|(key, _)| key == "total_count"));
    }

    #[cfg(all(
        feature = "sqlite_store",
        any(
            feature = "pathway-service",
            feature = "framework_axum",
            feature = "framework_flow"
        )
    ))]
    #[tokio::test]
    async fn routes_round_trip_sqlite_crud() {
        use http_body_util::BodyExt;
        use product_os_router::shared::{Body as PortableBody, Request, RequestBuilder, Response};

        async fn dispatch(
            router: &product_os_router::backend::ProductOSRouter,
            request: Request,
        ) -> Response {
            #[cfg(all(
                feature = "pathway-service",
                feature = "framework_flow",
                not(feature = "framework_axum")
            ))]
            {
                use product_os_router::pathway::{RequestContext, Service};
                router
                    .execute(request, &RequestContext::new())
                    .await
                    .unwrap()
            }
            #[cfg(not(all(
                feature = "pathway-service",
                feature = "framework_flow",
                not(feature = "framework_axum")
            )))]
            {
                use product_os_router::ServiceExt;
                router
                    .clone()
                    .into_service()
                    .oneshot(request)
                    .await
                    .unwrap()
            }
        }

        let (mut service, _) = fixture();
        let mut store = ProductOSRelationalStore::try_new(&product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sqlite,
            db_name: ":memory:".into(),
            pool_size: 1,
            ..Default::default()
        })
        .unwrap();
        store.connect().await.unwrap();
        store
            .execute_raw("CREATE TABLE private_table (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
            .await
            .unwrap();
        Arc::get_mut(&mut service).unwrap().store = Arc::new(store);
        let mut router = product_os_router::backend::ProductOSRouter::new();
        ProductOSServiceHandler::service_handler("/items".into(), &mut router, service);
        for (method, path, body) in [
            ("POST", "/items", r#"{"id":1,"name":"first"}"#),
            ("PATCH", "/items/1", r#"{"name":"updated"}"#),
        ] {
            let request = RequestBuilder::new()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(PortableBody::from(body))
                .unwrap();
            let response = dispatch(&router, request).await;
            assert_eq!(response.status(), StatusCode::OK, "{method} {path}");
        }
        let duplicate = RequestBuilder::new()
            .method("POST")
            .uri("/items")
            .header("content-type", "application/json")
            .body(PortableBody::from(r#"{"id":1,"name":"duplicate"}"#))
            .unwrap();
        assert_eq!(
            dispatch(&router, duplicate).await.status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        let list = |router: product_os_router::backend::ProductOSRouter| async move {
            let request = RequestBuilder::new()
                .uri("/items")
                .body(PortableBody::empty())
                .unwrap();
            let response = dispatch(&router, request).await;
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        };
        let result = list(router.clone()).await;
        assert_eq!(result["total"], 1);
        assert_eq!(result["data"][0]["name"], "updated");
        let request = RequestBuilder::new()
            .method("DELETE")
            .uri("/items/1")
            .body(PortableBody::empty())
            .unwrap();
        assert_eq!(dispatch(&router, request).await.status(), StatusCode::OK);
        assert_eq!(list(router).await["total"], 0);
    }

    #[cfg(feature = "sqlite_store")]
    #[tokio::test]
    async fn sqlite_dropped_create_reports_unconfirmed_execution() {
        use std::future::{poll_fn, Future};
        use std::task::Poll;

        let (mut service, capture) = fixture();
        let config = product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sqlite,
            host: String::new(),
            port: 0,
            secure: false,
            db_name: ":memory:".into(),
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
            connection_url: None,
        };
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect().await.unwrap();
        store
            .execute_raw("CREATE TABLE private_table (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
            .await
            .unwrap();
        Arc::get_mut(&mut service).unwrap().store = Arc::new(store);

        {
            let mut create = std::pin::pin!(ProductOSServiceHandler::create(
                State(service.clone()),
                ObservedQuery(HashMap::new()),
                ObservedJson(serde_json::json!({"id": 1, "name": "PRIVATE_BODY"})),
            ));
            let pending = poll_fn(|cx| Poll::Ready(create.as_mut().poll(cx).is_pending())).await;
            assert!(
                pending,
                "SQLite mutation unexpectedly completed in one poll"
            );
        }

        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, events::OPERATION_INTERRUPTED.code.as_str());
        assert!(has(&records[0].1, "operation", "create"));
        assert!(has(&records[0].1, "stage", "execute"));
        assert!(has(&records[0].1, "reason", "completion_unobserved"));
        assert!(!records[0].1.iter().any(|(key, _)| key == "affected_count"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[cfg(feature = "sqlite_store")]
    #[tokio::test]
    async fn sqlite_crud_reports_real_counts_and_constraint_causes() {
        let (mut service, capture) = fixture();
        let config = product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sqlite,
            host: String::new(),
            port: 0,
            secure: false,
            db_name: ":memory:".into(),
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
            connection_url: None,
        };
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect().await.unwrap();
        store
            .execute_raw("CREATE TABLE private_table (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
            .await
            .unwrap();
        Arc::get_mut(&mut service).unwrap().store = Arc::new(store);

        for id in [1, 2] {
            let response = ProductOSServiceHandler::create(
                State(service.clone()),
                ObservedQuery(HashMap::new()),
                ObservedJson(serde_json::json!({"id": id, "name": "PRIVATE_BODY"})),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
        }
        let duplicate = ProductOSServiceHandler::create(
            State(service.clone()),
            ObservedQuery(HashMap::new()),
            ObservedJson(serde_json::json!({"id": 1, "name": "PRIVATE_DUPLICATE"})),
        )
        .await;
        assert_eq!(duplicate.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let found =
            ProductOSServiceHandler::find(State(service.clone()), ObservedQuery(HashMap::new()))
                .await;
        assert_eq!(
            found.status(),
            StatusCode::OK,
            "{:?}",
            capture.0.lock().unwrap()
        );
        let patched = ProductOSServiceHandler::patch(
            State(service.clone()),
            ObservedPath("1".into()),
            ObservedQuery(HashMap::new()),
            ObservedJson(serde_json::json!({"name": "PRIVATE_UPDATED"})),
        )
        .await;
        assert_eq!(patched.status(), StatusCode::OK);
        for id in ["1", "missing"] {
            let response = ProductOSServiceHandler::remove(
                State(service.clone()),
                ObservedPath(id.into()),
                ObservedQuery(HashMap::new()),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 7);
        assert!(has(&records[0].1, "affected_count", "1"));
        assert!(has(&records[2].1, "reason", "unique_constraint"));
        assert!(has(&records[3].1, "fetched_count", "2"));
        assert!(has(&records[3].1, "total_count", "2"));
        assert!(has(&records[4].1, "affected_count", "1"));
        assert!(has(&records[5].1, "affected_count", "1"));
        assert!(has(&records[6].1, "affected_count", "0"));
        assert!(has(&records[6].1, "reason", "no_rows_affected"));
        assert!(records[6].0.ends_with("operation.completed"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[tokio::test]
    async fn diagnostic_crud_handlers_report_outcomes_without_payloads() {
        let (service, capture) = fixture();
        let result = ProductOSServiceHandler::create(
            State(service.clone()),
            ObservedQuery(HashMap::new()),
            ObservedJson(serde_json::json!(["PRIVATE_BODY"])),
        )
        .await;
        assert_eq!(result.status(), StatusCode::BAD_REQUEST);
        let result = ProductOSServiceHandler::create(
            State(service.clone()),
            ObservedQuery(HashMap::new()),
            ObservedJson(serde_json::json!({"amount": 1.5})),
        )
        .await;
        assert_eq!(result.status(), StatusCode::BAD_REQUEST);
        let result = ProductOSServiceHandler::create(
            State(service.clone()),
            ObservedQuery(HashMap::new()),
            ObservedJson(serde_json::json!({"name":"PRIVATE_BODY"})),
        )
        .await;
        assert_eq!(result.status(), StatusCode::OK);
        let result = ProductOSServiceHandler::get(
            State(service.clone()),
            ObservedPath("PRIVATE_IDENTIFIER".into()),
            ObservedQuery(HashMap::new()),
        )
        .await;
        assert_eq!(result.status(), StatusCode::NOT_FOUND);
        let result = ProductOSServiceHandler::update(
            State(service.clone()),
            ObservedPath("PRIVATE_IDENTIFIER".into()),
            ObservedQuery(HashMap::new()),
            ObservedJson(serde_json::json!({})),
        )
        .await;
        assert_eq!(result.status(), StatusCode::NOT_IMPLEMENTED);
        let result = ProductOSServiceHandler::remove(
            State(service.clone()),
            ObservedPath("PRIVATE_IDENTIFIER".into()),
            ObservedQuery(HashMap::new()),
        )
        .await;
        assert_eq!(result.status(), StatusCode::OK);
        let result =
            ProductOSServiceHandler::find(State(service.clone()), ObservedQuery(HashMap::new()))
                .await;
        assert_eq!(result.status(), StatusCode::OK);
        let result = ProductOSServiceHandler::patch(
            State(service.clone()),
            ObservedPath("PRIVATE_IDENTIFIER".into()),
            ObservedQuery(HashMap::new()),
            ObservedJson(serde_json::json!({"name":"PRIVATE_BODY"})),
        )
        .await;
        assert_eq!(result.status(), StatusCode::OK);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 8);
        assert!(records
            .iter()
            .all(|(_, fields)| has(fields, "backend", "sink")));
        assert!(has(&records[0].1, "reason", "unsupported_payload"));
        assert!(has(&records[1].1, "reason", "unsupported_payload"));
        assert!(has(&records[2].1, "outcome", "completed"));
        assert!(has(&records[2].1, "affected_count", "0"));
        assert!(has(&records[3].1, "reason", "not_found"));
        assert!(has(&records[3].1, "fetched_count", "0"));
        assert!(has(&records[4].1, "reason", "unsupported_operation"));
        assert!(has(&records[6].1, "total_count", "0"));
        assert!(has(&records[7].1, "affected_count", "0"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[tokio::test]
    async fn diagnostic_nested_updates_reject_unsupported_values_without_unwinding() {
        let (service, capture) = fixture();
        for (payload, reason) in [
            (
                serde_json::json!({"profile": {"age": 1.5}}),
                "unsupported_update_number",
            ),
            (
                serde_json::json!({"tags": {"$pull": "PRIVATE_VALUE"}}),
                "unsupported_update_operator",
            ),
            (serde_json::json!(["PRIVATE_VALUE"]), "unsupported_payload"),
        ] {
            let response = ProductOSServiceHandler::patch(
                State(service.clone()),
                ObservedPath("PRIVATE_ID".into()),
                ObservedQuery(HashMap::new()),
                ObservedJson(payload),
            )
            .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            let records = capture.0.lock().unwrap();
            assert!(has(&records.last().unwrap().1, "reason", reason));
            assert!(!format!("{records:?}").contains("PRIVATE_VALUE"));
        }
    }
    #[test]
    fn diagnostic_typed_storage_cause_interruption_and_policy() {
        let (service, capture) = fixture();
        let error =
            product_os_store::ProductOSStoreError::ConnectionError("PRIVATE_DB_ERROR".into());
        let mut operation =
            diagnostics::Operation::new(&service.log_trace, "find", service.store.kind());
        let response = operation.store_error_response(
            "fetch",
            &error,
            ProductOSRouterError::Process("PRIVATE_DB_ERROR".into()),
            &StatusCode::INTERNAL_SERVER_ERROR,
        );
        operation.finish(response.status());
        drop(diagnostics::Operation::new(
            &service.log_trace,
            "patch",
            service.store.kind(),
        ));
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert!(has(&records[0].1, "reason", error.diagnostic_detail().0));
        assert!(has(&records[1].1, "reason", "completion_unobserved"));
        assert!(!records[1].1.iter().any(|(key, _)| key == "status"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
        for descriptor in events::ALL {
            let suppression = [product_os_log_trace::tracing::FieldSuppression {
                key: "code_location",
                rationale: "The shared policy omits source pointers to keep routine output concise. A host may opt in during investigation.",
            }];
            let suppressions = if descriptor
                .fields
                .iter()
                .any(|field| field.key == "code_location")
            {
                &suppression[..]
            } else {
                &[]
            };
            assert_eq!(
                product_os_log_trace::tracing::validate_policy_coverage(
                    descriptor,
                    product_os_log_trace::tracing::product_os_server_default_policy(
                        descriptor.code.as_str()
                    ),
                    suppressions
                ),
                Ok(())
            );
        }
    }

    #[test]
    fn failure_location_identifies_the_reporting_site_without_payloads() {
        let (service, capture) = fixture();
        let mut operation = diagnostics::Operation::new(&service.log_trace, "find", "sink");
        let _ = operation.error_response(
            "fetch",
            "fetch_failed",
            ProductOSRouterError::Process("PRIVATE_ERROR".into()),
            &StatusCode::INTERNAL_SERVER_ERROR,
        );
        operation.finish(StatusCode::INTERNAL_SERVER_ERROR);
        let records = capture.0.lock().unwrap();
        assert!(has(
            &records[0].1,
            "code_location",
            "product-os-service-handler:src/lib.rs"
        ));
        assert!(!format!("{records:?}").contains("PRIVATE_ERROR"));
    }
    #[tokio::test]
    async fn diagnostic_registration_and_feature_dispatch() {
        let (service, capture) = fixture();
        Arc::try_unwrap(service)
            .ok()
            .unwrap()
            .load_service(&mut product_os_router::backend::ProductOSRouter::new())
            .await;
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(has(&records[0].1, "reason", "controller_missing"));
        drop(records);

        let (service, capture) = fixture();
        let mut router = product_os_router::backend::ProductOSRouter::new();
        let _registered = service
            .register(service.clone(), "/test-service".into(), &mut router)
            .await;
        let response = service
            .request(
                &What::Characteristic("PRIVATE_ACTION".into()),
                &Some(serde_json::json!({"secret":"PRIVATE_INPUT"})),
                "PRIVATE_VERSION",
            )
            .await;
        assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].0, events::SERVICE_REGISTERED.code.as_str());
        assert!(has(&records[0].1, "reason", "registered"));
        assert!(has(&records[1].1, "operation", "feature_dispatch"));
        assert!(has(&records[1].1, "reason", "unsupported_operation"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[test]
    fn duplicate_routes_report_the_failing_registration_stage() {
        for resource_conflict in [false, true] {
            let (service, capture) = fixture();
            let mut router = product_os_router::backend::ProductOSRouter::new();
            if resource_conflict {
                router.add_backend_route(
                    "/PRIVATE_ROUTE/:id",
                    MethodRouter::new()
                        .get(ProductOSServiceHandler::get)
                        .with_state(service.clone()),
                );
            } else {
                ProductOSServiceHandler::service_handler(
                    "/PRIVATE_ROUTE".into(),
                    &mut router,
                    service.clone(),
                );
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                ProductOSServiceHandler::service_handler(
                    "/PRIVATE_ROUTE".into(),
                    &mut router,
                    service,
                );
            }));
            assert!(result.is_err());
            let records = capture.0.lock().unwrap();
            let (code, fields) = records.last().unwrap();
            assert_eq!(code, events::REGISTRATION_FAILED.code.as_str());
            let stage = if resource_conflict {
                "resource_route"
            } else {
                "collection_route"
            };
            assert!(has(fields, "stage", stage));
            assert!(has(fields, "reason", "route_registration_panicked"));
            assert!(!format!("{records:?}").contains("PRIVATE_"));
        }
    }

    #[test]
    fn invalid_route_reports_collection_failure() {
        let (service, capture) = fixture();
        let mut router = product_os_router::backend::ProductOSRouter::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ProductOSServiceHandler::service_handler(
                if cfg!(feature = "framework_axum") {
                    "/PRIVATE_ROUTE/{unclosed"
                } else {
                    "PRIVATE_ROUTE"
                }
                .into(),
                &mut router,
                service,
            );
        }));
        assert!(result.is_err());
        let records = capture.0.lock().unwrap();
        let (code, fields) = records.last().unwrap();
        assert_eq!(code, events::REGISTRATION_FAILED.code.as_str());
        assert!(has(fields, "stage", "collection_route"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[tokio::test]
    async fn diagnostic_query_rejection_and_lookup_fallback() {
        let (service, capture) = fixture();
        let query = HashMap::from([(
            "$limit".to_owned(),
            serde_json::Value::String("PRIVATE_INVALID_NUMBER".into()),
        )]);
        let response =
            ProductOSServiceHandler::find(State(service.clone()), ObservedQuery(query.clone()))
                .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let response = ProductOSServiceHandler::get(
            State(service.clone()),
            ObservedPath("PRIVATE_ID".into()),
            ObservedQuery(query),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 3);
        assert!(has(&records[0].1, "reason", "invalid_query"));
        assert!(has(&records[1].1, "reason", "query_defaults_used"));
        assert!(has(&records[1].1, "outcome", "continued"));
        assert!(!records[1].1.iter().any(|(key, _)| key == "status"));
        assert!(has(&records[2].1, "reason", "not_found"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[test]
    fn diagnostic_query_controls_fail_without_unwinding() {
        for value in [
            serde_json::json!({"$limit": "4294967296"}),
            serde_json::json!({"$skip": "-1"}),
            serde_json::json!({"$sort": []}),
            serde_json::json!({"$sort": {"PRIVATE_FIELD":"PRIVATE_DIRECTION"}}),
            serde_json::json!({"$select": "PRIVATE_FIELD"}),
            serde_json::json!({"$select": [42]}),
        ] {
            assert!(query_object_to_query_expression(
                "private_table".into(),
                value,
                Some(0),
                Some(100)
            )
            .is_err());
        }
    }

    #[test]
    fn nested_query_operators_preserve_filters_and_reject_invalid_shapes() {
        let query = serde_json::json!({
            "$or": [{"age": {"$gte": "18", "$lt": "30"}}, {"role": {"$in": ["admin", "editor"]}}]
        });
        let converted =
            query_object_to_query_expression("users".into(), query, None, None).unwrap();
        let product_os_store::Query::QueryComplete(
            _,
            _,
            _,
            _,
            Some(Expression::Or(left, right)),
            _,
            _,
            _,
            _,
            _,
        ) = converted
        else {
            panic!("expected an OR expression");
        };
        assert!(matches!(*left, Expression::And(_, _)));
        assert!(matches!(*right, Expression::In(_, _)));
        for (query, reason) in [
            (
                serde_json::json!({"age": {"$in": "PRIVATE_VALUE"}}),
                "invalid_query_operand",
            ),
            (
                serde_json::json!({"age": {"$gt": ["PRIVATE_VALUE"]}}),
                "invalid_query_operand",
            ),
            (
                serde_json::json!({"age": {"$unknown": "PRIVATE_VALUE"}}),
                "invalid_query_operator",
            ),
            (serde_json::json!({"$or": []}), "invalid_query_operand"),
            (
                serde_json::json!({"$or": [{}, {}, {}, {}, {}, {}]}),
                "query_group_too_large",
            ),
        ] {
            let error =
                query_object_to_query_expression("users".into(), query, None, None).unwrap_err();
            assert_eq!(query_error_reason(&error), reason);
        }
        for params in [
            vec![("age".into(), "1".into()), ("age[$gt]".into(), "2".into())],
            vec![("age[$gt]".into(), "2".into()), ("age".into(), "1".into())],
        ] {
            assert_eq!(
                query_error_reason(&try_query_to_object(params).unwrap_err()),
                "query_path_conflict"
            );
        }
    }

    #[tokio::test]
    async fn diagnostic_nested_query_rejection_reports_specific_cause() {
        let (service, capture) = fixture();
        let query = HashMap::from([("age[$in]".to_owned(), serde_json::json!("PRIVATE_VALUE"))]);
        let response = ProductOSServiceHandler::find(State(service), ObservedQuery(query)).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let records = capture.0.lock().unwrap();
        assert!(has(&records[0].1, "reason", "invalid_query_operand"));
        assert!(!format!("{records:?}").contains("PRIVATE_VALUE"));
    }
}
