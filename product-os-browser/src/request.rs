use product_os_request::Method;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Request {
    pub url: url::Url,
    pub link_chain: Vec<url::Url>,
    pub method: Method,
    pub payload: Option<serde_json::Value>,
    pub headers: HashMap<String, String>,
    /// When true, perform a full navigation even if the page is already at the target URL.
    #[serde(default)]
    pub reload: bool,
}

impl Default for Request {
    fn default() -> Self {
        Self::new()
    }
}

impl Request {
    pub fn new() -> Self {
        Self {
            url: url::Url::parse("http://empty.none/").unwrap(),
            link_chain: vec![],
            method: Method::GET,
            payload: None,
            headers: HashMap::new(),
            reload: false,
        }
    }
}
