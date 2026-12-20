use std::prelude::v1::*;

use crate::connector::Connector;
use async_trait::async_trait;
use parking_lot::Mutex;
use product_os_routing::shared::{
    Body, FromRequest, FromRequestParts, HeaderMap, IntoResponse, Json, Path, Request,
    RequestMethod, Response, ResponseBuilder, StatusCode, Uri,
};
use product_os_routing::ProductOSRouter;
use product_os_utilities::data::Data;
use serde_json::Value;
use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;

pub type InterfaceMap = Arc<BTreeMap<String, Arc<Mutex<dyn Interface>>>>;

#[async_trait]
pub trait Interface: Send + Sync {
    async fn register(&mut self, router: &mut ProductOSRouter);
    fn register_interfaces(&mut self, interfaces: Option<InterfaceMap>);
    /// Injects the application-owned event hook. Implementations that do not
    /// emit structured events may keep the default no-op method.
    fn set_log_trace(&mut self, _log_trace: product_os_log_trace::LogTrace) {}
    fn connector(&self) -> &Connector;
}

pub async fn inbound_no_payload_handler(
    Path(params): Path<BTreeMap<String, String>>,
    connector: Arc<Connector>,
    request: Request,
) -> Response {
    let path = match params.get("path") {
        None => "unknown",
        Some(p) => p,
    }
    .to_string();

    let _semver = match params.get("semver") {
        None => "unknown",
        Some(v) => v,
    }
    .to_string();

    let query_string = request.uri().query().unwrap_or("");
    let query: BTreeMap<_, _> = Connector::parse_query_string(query_string);

    let mut meta = BTreeMap::new();
    for (key, value) in request.headers() {
        if let Ok(val) = value.to_str() {
            meta.insert(key.to_string(), val.to_string());
        }
    }

    match connector
        .handle_inward(
            path.clone(),
            request.method().to_string().to_lowercase(),
            Data::JSON(Value::Object(serde_json::Map::new())),
            query,
            meta,
        )
        .await
    {
        Ok((status, result)) => {
            let status = match status {
                None => StatusCode::OK,
                Some(s) => match StatusCode::from_str(s.as_str()) {
                    Ok(stat) => stat,
                    Err(_) => StatusCode::OK,
                },
            };

            match result {
                Data::JSON(json) => ResponseBuilder::default()
                    .status(status)
                    .header("content-type", "application/json")
                    .body(Body::from(json.to_string()))
                    .unwrap()
                    .into_response(),
                _ => ResponseBuilder::default()
                    .status(StatusCode::BAD_REQUEST)
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap()
                    .into_response(),
            }
        }
        Err(e) => {
            let error = format!("{e}");
            let body = format!(r#"{{ "error": "{error}" }}"#);

            ResponseBuilder::default()
                .status(StatusCode::NOT_FOUND)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap()
                .into_response()
        }
    }
}

pub async fn inbound_payload_handler(
    Path(params): Path<BTreeMap<String, String>>,
    connector: Arc<Connector>,
    uri: Uri,
    headers: HeaderMap,
    RequestMethod(method): RequestMethod,
    Json(payload): Json<Value>,
) -> Response {
    let path = match params.get("path") {
        None => "unknown",
        Some(p) => p,
    }
    .to_string();

    let _semver = match params.get("semver") {
        None => "unknown",
        Some(v) => v,
    }
    .to_string();

    let query_string = uri.query().unwrap_or("");
    let query: BTreeMap<_, _> = Connector::parse_query_string(query_string);

    let mut meta = BTreeMap::new();
    for (key, value) in headers {
        if let Ok(val) = value.to_str() {
            match key {
                None => {}
                Some(key) => {
                    meta.insert(key.to_string(), val.to_string());
                }
            }
        }
    }

    match connector
        .handle_inward(
            path.clone(),
            method.to_http_method().to_string().to_lowercase(),
            Data::JSON(payload),
            query,
            meta,
        )
        .await
    {
        Ok((status, result)) => {
            let status = match status {
                None => StatusCode::OK,
                Some(s) => match StatusCode::from_str(s.as_str()) {
                    Ok(stat) => stat,
                    Err(_) => StatusCode::OK,
                },
            };

            match result {
                Data::JSON(json) => {
                    let json_str = match json.as_str() {
                        None => "{}",
                        Some(j) => j,
                    }
                    .to_string();

                    ResponseBuilder::default()
                        .status(status)
                        .header("content-type", "application/json")
                        .body(Body::from(json_str))
                        .unwrap()
                        .into_response()
                }
                _ => ResponseBuilder::default()
                    .status(StatusCode::BAD_REQUEST)
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap()
                    .into_response(),
            }
        }
        Err(e) => {
            let error = format!("{e}");
            let body = format!(r#"{{ "error": "{error}" }}"#);

            ResponseBuilder::default()
                .status(StatusCode::NOT_FOUND)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap()
                .into_response()
        }
    }
}

pub async fn inbound_payload_request_handler(
    connector: Arc<Connector>,
    request: Request,
) -> Response {
    let (mut parts, body) = request.into_parts();
    let path = match Path::<BTreeMap<String, String>>::from_request_parts(&mut parts, &()).await {
        Ok(path) => path,
        Err(rejection) => return rejection.into_response(),
    };
    let uri = parts.uri.clone();
    let headers = parts.headers.clone();
    let method = match RequestMethod::from_request_parts(&mut parts, &()).await {
        Ok(method) => method,
        Err(rejection) => return rejection.into_response(),
    };
    let payload = match Json::<Value>::from_request(Request::from_parts(parts, body), &()).await {
        Ok(payload) => payload,
        Err(rejection) => return rejection.into_response(),
    };
    inbound_payload_handler(path, connector, uri, headers, method, payload).await
}
