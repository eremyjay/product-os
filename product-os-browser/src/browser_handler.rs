use crate::action::{ActionMemory, ActionResultFormat, ActionValue, JsonAction};
use crate::actor::actor_script::ActorScript;
use crate::actor::one_time_actor::OneStepActor;
use crate::client::WindowSelect;
use crate::{Actor, ProductOSBrowser};
use parking_lot::Mutex;
use product_os_capabilities::{Feature, What};
use product_os_request::Method;
use product_os_routing::backend::{
    extension_layer, Extension, Json, MethodRouter, Response, ServiceBuilder, StatusCode,
};
use product_os_routing::shared::Body;
use product_os_utilities::ProductOSError;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

#[repr(u8)]
pub enum HandlerAction {
    Download = 1,
    AddActor = 2,
    CallActor = 3,
    Act = 4,
    Status = 5,
    NewClient = 6,
    GetClients = 7,
    GetWindows = 8,
}

impl HandlerAction {
    fn to_u8(self) -> u8 {
        self as u8
    }
}

impl TryFrom<u8> for HandlerAction {
    type Error = ProductOSError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(HandlerAction::Download),
            2 => Ok(HandlerAction::AddActor),
            3 => Ok(HandlerAction::CallActor),
            4 => Ok(HandlerAction::Act),
            5 => Ok(HandlerAction::Status),
            6 => Ok(HandlerAction::NewClient),
            7 => Ok(HandlerAction::GetClients),
            8 => Ok(HandlerAction::GetWindows),
            _ => Err(ProductOSError::GenericError(format!(
                "Instruction does not exist: {:?}",
                value
            ))),
        }
    }
}

pub fn browser_handler_mut(
    base_path: String,
    router: &mut product_os_routing::ProductOSRouter,
    browser: Arc<Mutex<dyn Feature>>,
) {
    router.add_backend_route(
        (base_path.to_owned() + "/visit").as_str(),
        MethodRouter::new()
            .post(browser_visit_handler)
            .layer(ServiceBuilder::new().layer(extension_layer(browser.clone()))),
    );

    router.add_backend_route(
        (base_path.to_owned() + "/add_actor").as_str(),
        MethodRouter::new()
            .post(add_actor_handler)
            .layer(ServiceBuilder::new().layer(extension_layer(browser.clone()))),
    );

    router.add_backend_route(
        (base_path.to_owned() + "/act").as_str(),
        MethodRouter::new()
            .post(browser_act_handler)
            .layer(ServiceBuilder::new().layer(extension_layer(browser.clone()))),
    );

    router.add_backend_route(
        (base_path.to_owned() + "/call_actor").as_str(),
        MethodRouter::new()
            .post(call_actor_handler)
            .layer(ServiceBuilder::new().layer(extension_layer(browser.clone()))),
    );

    router.add_backend_route(
        (base_path.to_owned() + "/status").as_str(),
        MethodRouter::new()
            .get(browser_status_handler)
            .layer(ServiceBuilder::new().layer(extension_layer(browser.clone()))),
    );

    router.add_backend_route(
        (base_path.to_owned() + "/new_client").as_str(),
        MethodRouter::new()
            .post(browser_new_client_handler)
            .layer(ServiceBuilder::new().layer(extension_layer(browser.clone()))),
    );

    router.add_backend_route(
        (base_path.to_owned() + "/clients").as_str(),
        MethodRouter::new()
            .get(browser_clients_handler)
            .layer(ServiceBuilder::new().layer(extension_layer(browser.clone()))),
    );

    router.add_backend_route(
        (base_path.to_owned() + "/windows").as_str(),
        MethodRouter::new()
            .get(browser_windows_handler)
            .layer(ServiceBuilder::new().layer(extension_layer(browser.clone()))),
    );
}

pub async fn browser_input_output(
    browser: &ProductOSBrowser,
    what: &What,
    payload: &Option<Value>,
    _semver: &str,
) -> Response<Body> {
    match what {
        What::Id(id) => match HandlerAction::try_from(id.to_owned()).unwrap() {
            HandlerAction::Status => browser_status_input_output(browser, what, payload).await,
            HandlerAction::GetClients => browser_clients_input_output(browser, what, payload).await,
            HandlerAction::GetWindows => browser_windows_input_output(browser, what, payload).await,
            _ => Response::builder()
                .status(StatusCode::NOT_ACCEPTABLE)
                .body(Body::from("{}"))
                .unwrap(),
        },
        _ => Response::builder()
            .status(StatusCode::INTERNAL_SERVER_ERROR)
            .body(Body::from("{}"))
            .unwrap(),
    }
}

pub async fn browser_mut_input_output(
    browser: &mut ProductOSBrowser,
    what: &What,
    payload: &Option<Value>,
    _semver: &str,
) -> Response<Body> {
    match what {
        What::Id(id) => match HandlerAction::try_from(id.to_owned()).unwrap() {
            HandlerAction::Download => browser_visit_input_output(browser, what, payload).await,
            HandlerAction::AddActor => add_actor_input_output(browser, what, payload).await,
            HandlerAction::CallActor => call_actor_input_output(browser, what, payload).await,
            HandlerAction::Act => browser_act_input_output(browser, what, payload).await,
            HandlerAction::NewClient => {
                browser_new_client_input_output(browser, what, payload).await
            }
            _ => Response::builder()
                .status(StatusCode::NOT_ACCEPTABLE)
                .body(Body::from("{}"))
                .unwrap(),
        },
        _ => Response::builder()
            .status(StatusCode::INTERNAL_SERVER_ERROR)
            .body(Body::from("{}"))
            .unwrap(),
    }
}

async fn browser_visit_handler(
    Extension(browser): Extension<Arc<Mutex<dyn Feature>>>,
    Json(payload): Json<Value>,
) -> Response<Body> {
    let browser_locked = browser.try_lock_for(core::time::Duration::new(10, 0));
    match browser_locked {
        Some(mut browser) => {
            browser
                .request_mut(
                    &What::Id(HandlerAction::Download.to_u8()),
                    &Some(payload),
                    "1.0",
                )
                .await
        }
        None => Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .body(Body::from("Failed to locate browser for use"))
            .unwrap(),
    }
}

async fn browser_visit_input_output(
    browser: &mut ProductOSBrowser,
    _what: &What,
    payload: &Option<Value>,
) -> Response<Body> {
    let payload = match payload {
        None => {
            return Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .body(Body::from("No payload provided"))
                .unwrap()
        }
        Some(payload) => payload,
    };

    match payload {
        Value::Object(o) => {
            let download_url = match o.get("url") {
                Some(url_value) => match url_value {
                    Value::String(url) => match url::Url::parse(url.as_str()) {
                        Ok(download_url) => download_url,
                        Err(e) => {
                            return Response::builder()
                                .status(StatusCode::BAD_REQUEST)
                                .body(Body::from(format!("{}", e)))
                                .unwrap()
                        }
                    },
                    _ => {
                        return Response::builder()
                            .status(StatusCode::BAD_REQUEST)
                            .body(Body::from("Invalid format for url"))
                            .unwrap()
                    }
                },
                None => {
                    return Response::builder()
                        .status(StatusCode::BAD_REQUEST)
                        .body(Body::from("No URL provided"))
                        .unwrap()
                }
            };

            let window = match o.get("window_id") {
                Some(window_id) => match window_id {
                    Value::String(window_id) => WindowSelect::Id(window_id.to_owned()),
                    _ => {
                        return Response::builder()
                            .status(StatusCode::BAD_REQUEST)
                            .body(Body::from("Invalid format for window ID"))
                            .unwrap()
                    }
                },
                None => WindowSelect::Visible,
            };

            if download_url.scheme() == "file" {
                return match browser.open_local_file(&window, &download_url).await {
                    Ok(window_id) => Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(
                            serde_json::json!({ "window": window_id }).to_string(),
                        ))
                        .unwrap(),
                    Err(error) => Response::builder()
                        .status(StatusCode::BAD_REQUEST)
                        .body(Body::from(format!("{error}")))
                        .unwrap(),
                };
            }

            let mut headers = HashMap::new();
            match o.get("cookie") {
                None => {}
                Some(cookie_value) => match cookie_value {
                    Value::String(cookie) => {
                        headers.insert(String::from("cookie"), cookie.to_owned());
                    }
                    Value::Object(map) => {
                        for (key, value) in map {
                            match value {
                                Value::String(cookie) => {
                                    headers.insert(String::from(key.as_str()), cookie.to_owned());
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                },
            };

            let download_request = crate::Request {
                url: download_url,
                link_chain: vec![],
                method: Method::GET,
                payload: None,
                headers,
                reload: false,
            };

            match browser.download_content(&window, download_request).await {
                Ok(response_content) => {
                    let window_id = response_content.get_window_id();
                    let mut response_map = serde_json::Map::new();
                    response_map.insert("window".to_string(), Value::String(window_id.to_string()));
                    let response_object = Value::Object(response_map).to_string();

                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(response_object))
                        .unwrap()
                }
                Err(e) => Response::builder()
                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                    .body(Body::from(format!("{}", e)))
                    .unwrap(),
            }
        }
        _ => Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .body(Body::from("Missing body in JSON object format"))
            .unwrap(),
    }
}

async fn add_actor_handler(
    Extension(browser): Extension<Arc<Mutex<dyn Feature>>>,
    Json(payload): Json<Value>,
) -> Response<Body> {
    let browser_locked = browser.try_lock_for(core::time::Duration::new(10, 0));
    match browser_locked {
        Some(mut browser) => {
            browser
                .request_mut(
                    &What::Id(HandlerAction::AddActor.to_u8()),
                    &Some(payload),
                    "1.0",
                )
                .await
        }
        None => Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .body(Body::from("Failed to locate browser for use"))
            .unwrap(),
    }
}

async fn add_actor_input_output(
    browser: &mut ProductOSBrowser,
    _what: &What,
    payload: &Option<Value>,
) -> Response<Body> {
    let payload = match payload {
        None => {
            return Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .body(Body::from("No payload provided"))
                .unwrap()
        }
        Some(payload) => payload,
    };

    let actor_script: ActorScript = match serde_json::from_value(payload.to_owned()) {
        Ok(actor_config) => actor_config,
        Err(_) => {
            return Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .body(Body::from("Problem with actor script format"))
                .unwrap()
        }
    };

    match browser.add_actor_from_script(actor_script).await {
        Ok(_) => Response::builder()
            .status(StatusCode::OK)
            .body(Body::from("Success"))
            .unwrap(),
        Err(e) => Response::builder()
            .status(StatusCode::INTERNAL_SERVER_ERROR)
            .body(Body::from(format!("{}", e)))
            .unwrap(),
    }
}

async fn call_actor_handler(
    Extension(browser): Extension<Arc<Mutex<dyn Feature>>>,
    Json(payload): Json<Value>,
) -> Response<Body> {
    let browser_locked = browser.try_lock_for(core::time::Duration::new(10, 0));
    match browser_locked {
        Some(mut browser) => {
            browser
                .request_mut(
                    &What::Id(HandlerAction::CallActor.to_u8()),
                    &Some(payload),
                    "1.0",
                )
                .await
        }
        None => Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .body(Body::from("Failed to locate browser for use"))
            .unwrap(),
    }
}

async fn call_actor_input_output(
    browser: &mut ProductOSBrowser,
    _what: &What,
    payload: &Option<Value>,
) -> Response<Body> {
    let payload = match payload {
        None => {
            return Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .body(Body::from("No payload provided"))
                .unwrap()
        }
        Some(payload) => payload,
    };

    match payload {
        Value::Object(o) => {
            let window = match o.get("window_id") {
                Some(window_id) => match window_id {
                    Value::String(window_id) => WindowSelect::Id(window_id.to_owned()),
                    _ => {
                        return Response::builder()
                            .status(StatusCode::BAD_REQUEST)
                            .body(Body::from("Invalid format for window ID"))
                            .unwrap()
                    }
                },
                None => WindowSelect::Visible,
            };

            let actor_id = match o.get("actor_id") {
                Some(actor_id) => match actor_id {
                    Value::String(actor_id) => actor_id.to_owned(),
                    _ => {
                        return Response::builder()
                            .status(StatusCode::BAD_REQUEST)
                            .body(Body::from("Invalid format for actor ID"))
                            .unwrap()
                    }
                },
                None => {
                    return Response::builder()
                        .status(StatusCode::BAD_REQUEST)
                        .body(Body::from("No actor defined"))
                        .unwrap()
                }
            };

            match browser
                .act_on_cached_response_content(
                    actor_id.as_str(),
                    &window,
                    &mut ActionMemory::new(),
                )
                .await
            {
                Ok(_) => match browser.refresh_current_cached_content(&window).await {
                    Ok(response_content) => match response_content.raw_content() {
                        Ok(content) => Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from(content))
                            .unwrap(),
                        Err(e) => Response::builder()
                            .status(StatusCode::INTERNAL_SERVER_ERROR)
                            .body(Body::from(format!("{}", e)))
                            .unwrap(),
                    },
                    Err(e) => Response::builder()
                        .status(StatusCode::INTERNAL_SERVER_ERROR)
                        .body(Body::from(format!("{}", e)))
                        .unwrap(),
                },
                Err(e) => Response::builder()
                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                    .body(Body::from(format!("{}", e)))
                    .unwrap(),
            }
        }
        _ => Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .body(Body::from("Missing body in JSON object format"))
            .unwrap(),
    }
}

async fn browser_act_handler(
    Extension(browser): Extension<Arc<Mutex<dyn Feature>>>,
    Json(payload): Json<Value>,
) -> Response<Body> {
    let browser_locked = browser.try_lock_for(core::time::Duration::new(10, 0));
    match browser_locked {
        Some(mut browser) => {
            browser
                .request_mut(&What::Id(HandlerAction::Act.to_u8()), &Some(payload), "1.0")
                .await
        }
        None => Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .body(Body::from("Failed to locate browser for use"))
            .unwrap(),
    }
}

async fn browser_act_input_output(
    browser: &mut ProductOSBrowser,
    _what: &What,
    payload: &Option<Value>,
) -> Response<Body> {
    let payload = match payload {
        None => {
            return Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .body(Body::from("No payload provided"))
                .unwrap()
        }
        Some(payload) => payload,
    };

    match payload {
        Value::Object(o) => {
            let window = match o.get("window_id") {
                Some(window_id) => match window_id {
                    Value::String(window_id) => WindowSelect::Id(window_id.to_owned()),
                    _ => {
                        return Response::builder()
                            .status(StatusCode::BAD_REQUEST)
                            .body(Body::from("Invalid format for window ID"))
                            .unwrap()
                    }
                },
                None => WindowSelect::Visible,
            };

            let action = match o.get("action") {
                Some(action) => match action {
                    Value::Array(a) => match JsonAction::json_array_to_action(a) {
                        Ok(action) => OneStepActor::new(action),
                        Err(e) => {
                            return Response::builder()
                                .status(StatusCode::BAD_REQUEST)
                                .body(Body::from(format!("{}", e)))
                                .unwrap()
                        }
                    },
                    Value::Object(o) => {
                        match JsonAction::json_to_action(&Value::Object(o.to_owned())) {
                            Ok(action) => OneStepActor::new(action),
                            Err(e) => {
                                return Response::builder()
                                    .status(StatusCode::BAD_REQUEST)
                                    .body(Body::from(format!("{}", e)))
                                    .unwrap()
                            }
                        }
                    }
                    _ => {
                        return Response::builder()
                            .status(StatusCode::BAD_REQUEST)
                            .body(Body::from("Invalid format for action"))
                            .unwrap()
                    }
                },
                None => {
                    return Response::builder()
                        .status(StatusCode::BAD_REQUEST)
                        .body(Body::from("No action defined"))
                        .unwrap()
                }
            };

            match browser.get_current_cached_content(&window) {
                Ok(mut response_content) => {
                    match action
                        .act_on_response_content(
                            &mut response_content,
                            &mut ActionMemory::new(),
                            &None,
                        )
                        .await
                    {
                        Ok(result) => match result {
                            None => Response::builder()
                                .status(StatusCode::OK)
                                .body(Body::from("Success"))
                                .unwrap(),
                            Some(action_result) => match action_result.result_format {
                                ActionResultFormat::Default => match action_result.value {
                                    ActionValue::Value(v) => {
                                        let value = match v {
                                            Value::Null => String::new(),
                                            Value::Bool(b) => b.to_string(),
                                            Value::Number(n) => n.to_string(),
                                            Value::String(s) => s,
                                            Value::Array(_a) => String::new(),
                                            Value::Object(_o) => String::new(),
                                        };

                                        Response::builder()
                                            .status(StatusCode::OK)
                                            .body(Body::from(value))
                                            .unwrap()
                                    }
                                    _ => Response::builder()
                                        .status(StatusCode::INTERNAL_SERVER_ERROR)
                                        .body(Body::from("Invalid action result value returned"))
                                        .unwrap(),
                                },
                                ActionResultFormat::Value(_kind_value) => {
                                    match action_result.value {
                                        ActionValue::Value(value) => Response::builder()
                                            .status(StatusCode::OK)
                                            .body(Body::from(value.to_string()))
                                            .unwrap(),
                                        _ => Response::builder()
                                            .status(StatusCode::INTERNAL_SERVER_ERROR)
                                            .body(Body::from(
                                                "Invalid action result value returned",
                                            ))
                                            .unwrap(),
                                    }
                                }
                                _ => Response::builder()
                                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                                    .body(Body::from("Invalid action result format returned"))
                                    .unwrap(),
                            },
                        },
                        Err(e) => Response::builder()
                            .status(StatusCode::INTERNAL_SERVER_ERROR)
                            .body(Body::from(format!("{}", e)))
                            .unwrap(),
                    }
                }
                Err(e) => Response::builder()
                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                    .body(Body::from(format!("{}", e)))
                    .unwrap(),
            }
        }
        _ => Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .body(Body::from("Missing body in JSON object format"))
            .unwrap(),
    }
}

async fn browser_status_handler(
    Extension(browser): Extension<Arc<Mutex<dyn Feature>>>,
) -> Response<Body> {
    let browser_locked = browser.try_lock_for(core::time::Duration::new(10, 0));
    match browser_locked {
        Some(browser) => {
            browser
                .request(&What::Id(HandlerAction::Status.to_u8()), &None, "1.0")
                .await
        }
        None => Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .body(Body::from("Failed to locate browser for use"))
            .unwrap(),
    }
}

async fn browser_status_input_output(
    _: &ProductOSBrowser,
    _: &What,
    _: &Option<Value>,
) -> Response<Body> {
    Response::builder()
        .status(StatusCode::OK)
        .body(Body::from("{}"))
        .unwrap()
}

async fn browser_new_client_handler(
    Extension(browser): Extension<Arc<Mutex<dyn Feature>>>,
    Json(payload): Json<Value>,
) -> Response<Body> {
    let browser_locked = browser.try_lock_for(core::time::Duration::new(10, 0));
    match browser_locked {
        Some(mut browser) => {
            browser
                .request_mut(
                    &What::Id(HandlerAction::NewClient.to_u8()),
                    &Some(payload),
                    "1.0",
                )
                .await
        }
        None => Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .body(Body::from("Failed to locate browser for use"))
            .unwrap(),
    }
}

async fn browser_new_client_input_output(
    browser: &mut ProductOSBrowser,
    _what: &What,
    payload: &Option<Value>,
) -> Response<Body> {
    let payload = match payload {
        None => {
            return Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .body(Body::from("No payload provided"))
                .unwrap()
        }
        Some(payload) => payload,
    };

    match payload {
        Value::Object(o) => {
            let kind = match o.get("kind") {
                None => None,
                Some(k) => match k {
                    Value::String(k) => Some(k.to_string()),
                    _ => {
                        return Response::builder()
                            .status(StatusCode::BAD_REQUEST)
                            .body(Body::from("Invalid format for url"))
                            .unwrap()
                    }
                },
            };

            match browser.new_client(kind).await {
                Ok(_) => {
                    let all_windows = browser.get_window_ids().await;
                    let mut all_windows_value = vec![];

                    for (window_id, status) in all_windows {
                        let mut window_map = serde_json::Map::new();
                        window_map.insert(String::from("id"), Value::String(window_id));
                        window_map
                            .insert(String::from("status"), Value::String(status.to_string()));

                        let window_object = Value::Object(window_map);

                        all_windows_value.push(window_object);
                    }

                    let mut response_map = serde_json::Map::new();
                    response_map.insert(String::from("windows"), Value::Array(all_windows_value));

                    let response_object = Value::Object(response_map);

                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(response_object.to_string()))
                        .unwrap()
                }
                Err(e) => Response::builder()
                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                    .body(Body::from(format!("{}", e)))
                    .unwrap(),
            }
        }
        _ => Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .body(Body::from("Missing body in JSON object format"))
            .unwrap(),
    }
}

async fn browser_clients_handler(
    Extension(browser): Extension<Arc<Mutex<dyn Feature>>>,
) -> Response<Body> {
    let browser_locked = browser.try_lock_for(core::time::Duration::new(10, 0));
    match browser_locked {
        Some(browser) => {
            browser
                .request(&What::Id(HandlerAction::GetClients.to_u8()), &None, "1.0")
                .await
        }
        None => Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .body(Body::from("Failed to locate browser for use"))
            .unwrap(),
    }
}

async fn browser_clients_input_output(
    browser: &ProductOSBrowser,
    _what: &What,
    _payload: &Option<Value>,
) -> Response<Body> {
    let all_clients = browser.get_client_ids().await;
    let mut all_clients_value = vec![];
    for client in all_clients {
        all_clients_value.push(Value::String(client));
    }

    let mut response_map = serde_json::Map::new();
    response_map.insert(String::from("clients"), Value::Array(all_clients_value));

    let response_object = Value::Object(response_map);

    Response::builder()
        .status(StatusCode::OK)
        .body(Body::from(response_object.to_string()))
        .unwrap()
}

async fn browser_windows_handler(
    Extension(browser): Extension<Arc<Mutex<dyn Feature>>>,
) -> Response<Body> {
    let browser_locked = browser.try_lock_for(core::time::Duration::new(10, 0));
    match browser_locked {
        Some(browser) => {
            browser
                .request(&What::Id(HandlerAction::GetWindows.to_u8()), &None, "1.0")
                .await
        }
        None => Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .body(Body::from("Failed to locate browser for use"))
            .unwrap(),
    }
}

async fn browser_windows_input_output(
    browser: &ProductOSBrowser,
    _what: &What,
    _payload: &Option<Value>,
) -> Response<Body> {
    let all_windows = browser.get_window_ids().await;
    let mut all_windows_value = vec![];

    for (window_id, status) in all_windows {
        let mut window_map = serde_json::Map::new();
        window_map.insert(String::from("id"), Value::String(window_id));
        window_map.insert(
            String::from("status"),
            Value::String(status.to_string().to_lowercase()),
        );

        let window_object = Value::Object(window_map);

        all_windows_value.push(window_object);
    }

    let mut response_map = serde_json::Map::new();
    response_map.insert(String::from("windows"), Value::Array(all_windows_value));

    let response_object = Value::Object(response_map);

    Response::builder()
        .status(StatusCode::OK)
        .body(Body::from(response_object.to_string()))
        .unwrap()
}
