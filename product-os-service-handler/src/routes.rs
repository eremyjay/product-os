use std::collections::HashMap;
use std::sync::Arc;
use product_os_routing::backend::{Body, State, ProductOSRouterError, Json, MethodRouter, Path, Query, Response, StatusCode};
use product_os_store::ProductOSRelationalStore;
use serde_json::Value;

use crate::handler::ProductOSServiceHandler;
use crate::conversions::query::{query_to_object, query_object_to_query_expression};
use crate::conversions::row::row_to_object;
use crate::conversions::update::update_object_to_fields_values;

/// Register service routes to the router
///
/// Sets up both collection routes (/:path) and
/// individual resource routes (/:path/:id).
pub(crate) fn service_handler(
    path: String,
    router: &mut product_os_routing::backend::ProductOSRouter,
    service_handler: Arc<ProductOSServiceHandler>,
) {
    let service_state = Arc::clone(&service_handler);

    router.add_backend_route(
        path.as_str(),
        MethodRouter::new()
            .get(find)
            .post(create)
            .with_state(Arc::clone(&service_state)),
    );

    let mut specific_path = path.to_string();
    specific_path.push_str("/:id");

    router.add_backend_route(
        specific_path.as_str(),
        MethodRouter::new()
            .get(get)
            .put(update)
            .patch(patch)
            .delete(remove)
            .with_state(service_state),
    );
}

/*
FeathersJS Service Interface:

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

/// Find multiple records with pagination
///
/// Handles GET /:path
///
/// Returns a paginated list of records matching the query parameters.
/// Response format:
/// ```json
/// {
///   "total": <total number of records>,
///   "limit": <max number of items per page>,
///   "offset": <number of skipped items>,
///   "data": [/* array of records */]
/// }
/// ```
async fn find(
    State(service): State<Arc<ProductOSServiceHandler>>,
    Query(query_params): Query<HashMap<String, Value>>,
) -> Response<Body> {


    let store: Arc<ProductOSRelationalStore> = service.get_store();
    let table_name = service.get_table_name();
    let identifier_name = service.get_identifier_name();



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
                            return ProductOSRouterError::error_response(
                                ProductOSRouterError::Process("Query type error".to_string()),
                                &StatusCode::INTERNAL_SERVER_ERROR,
                            )
                        }
                    }
                }
            }
            _ => {
                return ProductOSRouterError::error_response(
                    ProductOSRouterError::Process("Query type error".to_string()),
                    &StatusCode::INTERNAL_SERVER_ERROR,
                )
            }
        }
    }

    let query_object = query_to_object(params);
    match query_object_to_query_expression(
        table_name.to_string(),
        query_object,
        service.get_default_offset(),
        service.get_default_limit(),
    ) {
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
                let result = store.get_all_specific(&query_expression.clone()).await;

                match result {
                    Ok(rows) => {
                        let mut values_vec = vec![];

                        for row in rows {
                            match row_to_object(row) {
                                Ok(row_object) => {
                                    let mut object = row_object.clone();
                                    if let serde_json::Value::Object(mut obj) = row_object {
                                        if let Some(id) = obj.get(identifier_name) {
                                            obj.insert("_id".to_string(), id.clone());
                                            object = serde_json::Value::Object(obj);
                                        }

                                        values_vec.push(object);
                                    } else {
                                        ProductOSRouterError::error_response(
                                            ProductOSRouterError::Process(format!(
                                                "Error making request - problem with object"
                                            )),
                                            &StatusCode::INTERNAL_SERVER_ERROR,
                                        );
                                    }
                                }
                                Err(e) => {
                                    return ProductOSRouterError::error_response(
                                        e,
                                        &StatusCode::INTERNAL_SERVER_ERROR,
                                    )
                                }
                            }
                        }

                        let rows_object = serde_json::Value::Array(values_vec);

                        let total_count =
                            match store.count(&query_expression, identifier_name).await {
                                Ok(value) => serde_json::Number::from(value),
                                Err(e) => {
                                    return ProductOSRouterError::error_response(
                                        ProductOSRouterError::Process(format!(
                                            "Count error: {:?}",
                                            e
                                        )),
                                        &StatusCode::INTERNAL_SERVER_ERROR,
                                    )
                                }
                            };

                        let mut response_object = serde_json::Map::new();

                        response_object.insert(String::from("data"), rows_object);
                        response_object
                            .insert(String::from("total"), serde_json::Value::Number(total_count));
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
                    Err(e) => ProductOSRouterError::error_response(
                        ProductOSRouterError::Process(format!("Unable to fetch records: {:?}", e)),
                        &StatusCode::INTERNAL_SERVER_ERROR,
                    ),
                }
            } else {
                ProductOSRouterError::error_response(
                    ProductOSRouterError::Process("Query type error".to_string()),
                    &StatusCode::INTERNAL_SERVER_ERROR,
                )
            }
        }
        Err(e) => ProductOSRouterError::error_response(
            ProductOSRouterError::Process(format!("Problem with query: {:?}", e)),
            &StatusCode::BAD_REQUEST,
        ),
    }
}

/// Get a single record by ID
///
/// Handles GET /:path/:id
async fn get(
    State(service): State<Arc<ProductOSServiceHandler>>,
    Path(identifier): Path<String>,
    Query(query_params): Query<HashMap<String, Value>>,
) -> Response<Body> {


    let store: Arc<ProductOSRelationalStore> = service.get_store();
    let table_name = service.get_table_name();
    let identifier_name = service.get_identifier_name();

    let mut select_fields = product_os_store::Fields::All;
    let mut sort_by = vec![(
        identifier_name.to_string(),
        product_os_store::SortOrder::DESC,
    )];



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
                            return ProductOSRouterError::error_response(
                                ProductOSRouterError::Process("Query type error".to_string()),
                                &StatusCode::INTERNAL_SERVER_ERROR,
                            )
                        }
                    }
                }
            }
            _ => {
                return ProductOSRouterError::error_response(
                    ProductOSRouterError::Process("Query type error".to_string()),
                    &StatusCode::INTERNAL_SERVER_ERROR,
                )
            }
        }
    }

    let query_object = query_to_object(params);
    match query_object_to_query_expression(
        table_name.to_string(),
        query_object,
        service.get_default_offset(),
        service.get_default_limit(),
    ) {
        Ok(query_expression) => {
            if let product_os_store::Query::QueryComplete(_, _, fields, _, _, _, _, sort, _, _) =
                query_expression
            {
                if let Some(f) = fields {
                    select_fields = f;
                }

                if let Some(s) = sort {
                    sort_by = s;
                }
            }
        }
        Err(_) => {}
    }

    // Get
    let result = store
        .get_one_specific(&product_os_store::Query::QueryComplete(
            product_os_store::Table::Table(table_name.to_string()),
            None,
            Some(select_fields),
            None,
            Some(product_os_store::Expression::EqualTo(
                identifier_name.to_string(),
                identifier,
            )),
            None,
            None,
            Some(sort_by),
            None,
            None,
        ))
        .await;

    match result {
        Ok(res) => match res {
            None => ProductOSRouterError::error_response(
                ProductOSRouterError::Process(format!(
                    "Not found: {:?}",
                    service.get_identifier_name()
                )),
                &StatusCode::NOT_FOUND,
            ),
            Some(row) => match row_to_object(row) {
                Ok(row_object) => {
                    let mut object = row_object.clone();
                    if let serde_json::Value::Object(mut obj) = row_object {
                        if let Some(id) = obj.get(identifier_name) {
                            obj.insert("_id".to_string(), id.clone());
                            object = serde_json::Value::Object(obj);
                        }

                        Response::builder()
                            .status(StatusCode::OK)
                            .header("content-type", "application/json")
                            .body(Body::from(object.to_string()))
                            .unwrap()
                    } else {
                        ProductOSRouterError::error_response(
                            ProductOSRouterError::Process(format!(
                                "Error making request - problem with object"
                            )),
                            &StatusCode::INTERNAL_SERVER_ERROR,
                        )
                    }
                }
                Err(e) => {

                    ProductOSRouterError::error_response(
                        ProductOSRouterError::Process(format!("Error making request: {:?}", e)),
                        &StatusCode::INTERNAL_SERVER_ERROR,
                    )
                }
            },
        },
        Err(e) => {

            ProductOSRouterError::error_response(
                ProductOSRouterError::Process(format!("Error making request: {:?}", e)),
                &StatusCode::INTERNAL_SERVER_ERROR,
            )
        }
    }
}

/// Create a new record
///
/// Handles POST /:path
async fn create(
    State(service): State<Arc<ProductOSServiceHandler>>,
    Query(query_params): Query<HashMap<String, Value>>,
    Json(payload): Json<serde_json::Value>,
) -> Response<Body> {


    let store: Arc<ProductOSRelationalStore> = service.get_store();
    let table_name = service.get_table_name();
    // let identifier_name = service.get_identifier_name();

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
                            return ProductOSRouterError::error_response(
                                ProductOSRouterError::Process("Query type error".to_string()),
                                &StatusCode::INTERNAL_SERVER_ERROR,
                            )
                        }
                    }
                }
            }
            _ => {
                return ProductOSRouterError::error_response(
                    ProductOSRouterError::Process("Query type error".to_string()),
                    &StatusCode::INTERNAL_SERVER_ERROR,
                )
            }
        }
    }

    let mut fields = vec![];
    let mut values = vec![];
    for (name, value) in payload.as_object().unwrap().iter() {
        fields.push(name.to_string());
        match value {
            serde_json::Value::Null => {
                values.push(product_os_store::Value::Null);
            }
            serde_json::Value::Bool(b) => values.push(product_os_store::Value::Boolean(*b)),
            serde_json::Value::Number(n) => {
                values.push(product_os_store::Value::BigNumber(i128::from(
                    n.as_i64().unwrap(),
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
                            a.push(product_os_store::Value::Boolean(*b))
                        }
                        serde_json::Value::Number(n) => {
                            a.push(product_os_store::Value::BigNumber(i128::from(
                                n.as_i64().unwrap(),
                            )));
                        }
                        serde_json::Value::String(s) => {
                            a.push(product_os_store::Value::String(s.to_string()))
                        }
                        _ => {
                            return ProductOSRouterError::error_response(
                                ProductOSRouterError::Process(format!(
                                    "Error processing request data"
                                )),
                                &StatusCode::INTERNAL_SERVER_ERROR,
                            )
                        }
                    }
                }
                values.push(product_os_store::Value::Array(a));
            }
            serde_json::Value::Object(o) => {
                values.push(product_os_store::Value::Json(serde_json::Value::Object(
                    o.clone(),
                )));
            }
        }
    }

    let insert_instruction = product_os_store::Instruction::InstructionComplete(
        product_os_store::InstructionType::Insert,
        table_name.to_string(),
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

    match store.execute(&insert_instruction).await {
        Ok(_) => Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap(),
        Err(e) => ProductOSRouterError::error_response(
            ProductOSRouterError::Process(format!("Error making request: {:?}", e)),
            &StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

/// Update a record (replace all fields)
///
/// Handles PUT /:path/:id
async fn update(
    State(_service): State<Arc<ProductOSServiceHandler>>,
    Path(identifier): Path<String>,
    Query(query_params): Query<HashMap<String, Value>>,
    Json(payload): Json<serde_json::Value>,
) -> Response<Body> {


    Response::builder()
        .status(StatusCode::NOT_IMPLEMENTED)
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap()
}

/// Patch a record (update specific fields)
///
/// Handles PATCH /:path/:id
async fn patch(
    State(service): State<Arc<ProductOSServiceHandler>>,
    Path(identifier): Path<String>,
    Query(query_params): Query<HashMap<String, Value>>,
    Json(payload): Json<serde_json::Value>,
) -> Response<Body> {


    let store: Arc<ProductOSRelationalStore> = service.get_store();
    let table_name = service.get_table_name();
    let identifier_name = service.get_identifier_name();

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
                            return ProductOSRouterError::error_response(
                                ProductOSRouterError::Process("Query type error".to_string()),
                                &StatusCode::INTERNAL_SERVER_ERROR,
                            )
                        }
                    }
                }
            }
            _ => {
                return ProductOSRouterError::error_response(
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
                table_name.to_string(),
                Some(product_os_store::Fields::SpecificString(fields)),
                Some(vec![values]),
                None,
                Some(product_os_store::Expression::EqualTo(
                    identifier_name.to_string(),
                    identifier,
                )),
                None,
                None,
                None,
                None,
                None,
            );

            match store.execute(&update_instruction).await {
                Ok(_) => Response::builder()
                    .status(StatusCode::OK)
                    .header("content-type", "application/json")
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
                Err(e) => ProductOSRouterError::error_response(
                    ProductOSRouterError::Process(format!("Error making request: {:?}", e)),
                    &StatusCode::INTERNAL_SERVER_ERROR,
                ),
            }
        }
        Err(e) => ProductOSRouterError::error_response(e, &StatusCode::BAD_REQUEST),
    }
}

/// Remove a record
///
/// Handles DELETE /:path/:id
async fn remove(
    State(service): State<Arc<ProductOSServiceHandler>>,
    Path(identifier): Path<String>,
    Query(query_params): Query<HashMap<String, Value>>,
) -> Response<Body> {


    let store: Arc<ProductOSRelationalStore> = service.get_store();
    let table_name = service.get_table_name();
    let identifier_name = service.get_identifier_name();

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
                            return ProductOSRouterError::error_response(
                                ProductOSRouterError::Process("Query type error".to_string()),
                                &StatusCode::INTERNAL_SERVER_ERROR,
                            )
                        }
                    }
                }
            }
            _ => {
                return ProductOSRouterError::error_response(
                    ProductOSRouterError::Process("Query type error".to_string()),
                    &StatusCode::INTERNAL_SERVER_ERROR,
                )
            }
        }
    }

    let delete_instruction = product_os_store::Instruction::InstructionComplete(
        product_os_store::InstructionType::Delete,
        table_name.to_string(),
        None,
        None,
        None,
        Some(product_os_store::Expression::EqualTo(
            identifier_name.to_string(),
            identifier,
        )),
        None,
        None,
        None,
        None,
        None,
    );

    match store.execute(&delete_instruction).await {
        Ok(_) => Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap(),
        Err(e) => ProductOSRouterError::error_response(
            ProductOSRouterError::Process(format!("Error making request: {:?}", e)),
            &StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}




