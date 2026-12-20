use crate::action::{Action, ActionMemory};
use crate::{Actor, Request, ResponseContent};
use async_trait::async_trait;
use product_os_request::Method;
use product_os_routing::{BeforeResult, RequestData};
use product_os_server::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use product_os_store::{KeyValueKind, KeyValueStore, ProductOSKeyValueStore};
use product_os_utilities::ProductOSError;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use url::Url;
use uuid::{uuid, Uuid};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PersistKind {
    Header,
    Cookie,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PersistForm {
    Request,
    Response,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PersistDirection {
    Inbound,
    Outbound,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatcherKind {
    Is,
    Contains,
    Not,
    NotContains,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct PersistCookie {
    pub name: String,
    pub domain: String,
    pub path: String,
    pub value: String,
    pub expires: String,
    #[serde(rename = "HttpOnly")]
    pub http_only: String,
    #[serde(rename = "Secure")]
    pub secure: String,
    #[serde(rename = "SameSite")]
    pub same_site: String,
    pub priority: String,
}

impl PersistCookie {
    pub fn from_string(str: &str) -> Self {
        let parts = str.split(";").collect::<Vec<&str>>();

        Self {
            name: parts.first().unwrap_or(&"").to_string(),
            domain: parts.get(1).unwrap_or(&"").to_string(),
            path: parts.get(2).unwrap_or(&"").to_string(),
            value: parts.get(3).unwrap_or(&"").to_string(),
            expires: parts.get(4).unwrap_or(&"").to_string(),
            http_only: parts.get(5).unwrap_or(&"").to_string(),
            secure: parts.get(6).unwrap_or(&"").to_string(),
            same_site: parts.get(7).unwrap_or(&"").to_string(),
            priority: parts.get(8).unwrap_or(&"").to_string(),
        }
    }
    pub fn assign_attribute(&mut self, key: &str, value: &str) -> Result<(), ProductOSError> {
        match key.to_lowercase().as_str() {
            "domain" => self.domain = value.to_string(),
            "path" => self.path = value.to_string(),
            "expires" => self.expires = value.to_string(),
            "httponly" => {
                self.http_only = if !value.is_empty() {
                    value.to_string()
                } else {
                    String::from("true")
                }
            }
            "http_only" => {
                self.http_only = if !value.is_empty() {
                    value.to_string()
                } else {
                    String::from("true")
                }
            }
            "secure" => {
                self.secure = if !value.is_empty() {
                    value.to_string()
                } else {
                    String::from("true")
                }
            }
            "samesite" => self.same_site = value.to_string(),
            "same_site" => self.same_site = value.to_string(),
            "priority" => self.priority = value.to_string(),
            "maxage" | "max_age" | "partitioned" | "sameparty" | "same_party" => {}
            _ => {
                self.name = key.to_string();
                self.value = value.to_string();
            }
        }

        Ok(())
    }

    pub fn map_key(&self) -> String {
        let mut str = String::new();

        str.push_str(self.name.as_str());
        str.push(';');
        str.push_str(self.domain.as_str());
        str.push(';');
        str.push_str(self.path.as_str());
        str.push(';');

        str
    }

    #[allow(dead_code)]
    pub fn key_value(&self) -> String {
        let mut str = String::new();

        str.push_str(self.name.as_str());
        str.push('=');
        str.push_str(self.value.as_str());

        str
    }

    pub fn to_string(&self) -> String {
        let mut str = String::new();

        str.push_str(self.name.as_str());
        str.push(';');
        str.push_str(self.domain.as_str());
        str.push(';');
        str.push_str(self.path.as_str());
        str.push(';');
        str.push_str(self.value.as_str());
        str.push(';');
        str.push_str(self.expires.as_str());
        str.push(';');
        str.push_str(self.http_only.as_str());
        str.push(';');
        str.push_str(self.secure.as_str());
        str.push(';');
        str.push_str(self.same_site.as_str());
        str.push(';');
        str.push_str(self.priority.as_str());
        str.push(';');

        str
    }
}

#[derive(Clone, Debug)]
pub struct PersistRequest {
    pub name: String,
    pub kind: PersistKind,
    pub uri_matcher: Regex,
    pub domain: String,
    pub parent_domain_depth: u8,
    pub save: bool,
    pub save_key: String,
    pub restore: bool,
    pub restore_key: String,
    pub key_matcher: Regex,
    pub key_matcher_kind: MatcherKind,
    pub separator: Option<String>,
    pub value_matcher: Regex,
    pub value_matcher_kind: MatcherKind,
    pub form: Option<PersistForm>,
    pub direction: Option<PersistDirection>,
    pub method: Option<Method>,
}

pub const PERSIST_ACTOR_UUID: Uuid = uuid!("efdb10c9-9431-42a7-a8cd-5db960f460ff");

#[derive(Clone)]
pub struct PersistActor {
    identifier: String,
    persist_requests: Vec<PersistRequest>,
    store: Arc<ProductOSKeyValueStore>,
}

impl PersistActor {
    pub fn new(
        identifier: Option<String>,
        store: Arc<ProductOSKeyValueStore>,
        persist_requests: Vec<PersistRequest>,
    ) -> Self {
        let identifier = match identifier {
            None => Uuid::new_v4().to_string(),
            Some(i) => i,
        };

        Self {
            identifier,
            store,
            persist_requests,
        }
    }
    fn handle_persists(
        &self,
        persist_requests: &Vec<PersistRequest>,
        headers: &mut HeaderMap,
        uri: &str,
        current_form: PersistForm,
        current_direction: PersistDirection,
        current_method: &Method,
    ) {
        for persist_request in persist_requests {
            match &persist_request.kind {
                PersistKind::Header => {
                    let form = match &persist_request.form {
                        None => &PersistForm::Request,
                        Some(f) => f,
                    };

                    let direction = match &persist_request.direction {
                        None => &PersistDirection::Inbound,
                        Some(d) => d,
                    };

                    let method = match &persist_request.method {
                        None => &Method::GET,
                        Some(m) => m,
                    };

                    if current_form == *form
                        && current_direction == *direction
                        && current_method == method
                        && persist_request.uri_matcher.is_match(uri)
                    {
                        let mut restored = false;

                        if persist_request.restore {
                            match self.store.group_specific_get(
                                persist_request.name.as_str(),
                                "persist_headers",
                            ) {
                                Ok(contents) => match &persist_request.separator {
                                    None => match HeaderValue::from_str(contents.as_str()) {
                                        Ok(value) => {
                                            match HeaderName::from_bytes(
                                                persist_request.restore_key.as_bytes(),
                                            ) {
                                                Ok(name) => {
                                                    headers.append(name, value);
                                                    restored = true;
                                                }
                                                Err(_e) => (),
                                            }
                                        }
                                        Err(_e) => (),
                                    },
                                    Some(s) => {
                                        let contents_array =
                                            contents.split(s.as_str()).collect::<Vec<&str>>();
                                        for contents in contents_array {
                                            match HeaderValue::from_str(contents) {
                                                Ok(value) => {
                                                    match HeaderName::from_bytes(
                                                        persist_request.restore_key.as_bytes(),
                                                    ) {
                                                        Ok(name) => {
                                                            headers.append(name, value);
                                                            restored = true;
                                                        }
                                                        Err(_e) => (),
                                                    }
                                                }
                                                Err(_e) => (),
                                            }
                                        }
                                    }
                                },
                                Err(_e) => (),
                            }
                        }

                        if !restored && persist_request.save {
                            let mut value = String::new();
                            for each_value in headers.get_all(persist_request.save_key.as_str()) {
                                value.push_str(
                                    match each_value.to_str() {
                                        Ok(v) => {
                                            let mut value = String::from(v);
                                            value.push_str(
                                                persist_request
                                                    .separator
                                                    .to_owned()
                                                    .unwrap_or(String::from(";"))
                                                    .as_str(),
                                            );
                                            value
                                        }
                                        Err(_) => String::new(),
                                    }
                                    .as_str(),
                                );
                            }

                            if persist_request.value_matcher.is_match(value.as_str()) {
                                match self.store.group_specific_set(
                                    persist_request.name.as_str(),
                                    value.as_str(),
                                    "persist_headers",
                                ) {
                                    Ok(_) => {}
                                    Err(_e) => {}
                                }
                            }
                        }
                    }
                }
                PersistKind::Cookie => {
                    let url = match Url::parse(uri) {
                        Ok(u) => u,
                        Err(_e) => Url::parse("http://com.com").unwrap(),
                    };

                    let url_host = match url.host() {
                        None => String::from("."),
                        Some(h) => {
                            let mut host = h.to_string();
                            if !host.ends_with(".") {
                                host.push('.');
                            }
                            match host.strip_prefix(".") {
                                None => {}
                                Some(h) => {
                                    host = h.to_string();
                                }
                            }
                            host
                        }
                    };

                    let url_path = url.path();

                    let mut persist_cookies = HashMap::new();
                    match self
                        .store
                        .group_specific_get(persist_request.name.as_str(), "persist_cookies")
                    {
                        Ok(contents) => {
                            let cookie_strings = contents.split("\n").collect::<Vec<&str>>();
                            for cookie_string in cookie_strings {
                                let persist_cookie = PersistCookie::from_string(cookie_string);

                                match persist_request.key_matcher_kind {
                                    MatcherKind::Is => {
                                        if persist_request.key_matcher.as_str()
                                            == persist_cookie.name.as_str()
                                        {
                                            persist_cookies
                                                .insert(persist_cookie.map_key(), persist_cookie);
                                        }
                                    }
                                    MatcherKind::Contains => {
                                        if persist_request
                                            .key_matcher
                                            .is_match(persist_cookie.name.as_str())
                                        {
                                            persist_cookies
                                                .insert(persist_cookie.map_key(), persist_cookie);
                                        }
                                    }
                                    MatcherKind::Not => {
                                        if persist_request.key_matcher.as_str()
                                            != persist_cookie.name.as_str()
                                        {
                                            persist_cookies
                                                .insert(persist_cookie.map_key(), persist_cookie);
                                        }
                                    }
                                    MatcherKind::NotContains => {
                                        if !persist_request
                                            .key_matcher
                                            .is_match(persist_cookie.name.as_str())
                                        {
                                            persist_cookies
                                                .insert(persist_cookie.map_key(), persist_cookie);
                                        }
                                    }
                                }
                            }
                        }
                        Err(_e) => (),
                    }

                    // Save Cookies
                    match current_form {
                        PersistForm::Request => {}
                        PersistForm::Response => {
                            for each_value in headers.get_all("set-cookie") {
                                match each_value.to_str() {
                                    Ok(v) => {
                                        let settings = v.split(";").collect::<Vec<&str>>();

                                        if !settings.is_empty() {
                                            let mut persist_cookie = PersistCookie::default();

                                            for setting in settings {
                                                let key_value =
                                                    setting.splitn(2, "=").collect::<Vec<&str>>();
                                                match key_value.first() {
                                                    None => {}
                                                    Some(key) => match key_value.get(1) {
                                                        None => {
                                                            let _ = persist_cookie
                                                                .assign_attribute(key.trim(), "");
                                                        }
                                                        Some(value) => {
                                                            let _ = persist_cookie
                                                                .assign_attribute(
                                                                    key.trim(),
                                                                    value,
                                                                );
                                                        }
                                                    },
                                                }
                                            }

                                            let mut domain_match = false;
                                            if persist_cookie.domain.as_str() == ""
                                                && url_host
                                                    .contains(persist_request.domain.as_str())
                                            {
                                                domain_match = true;
                                            } else {
                                                let mut parent_domain_count = 0;
                                                let mut domain_check =
                                                    persist_request.domain.as_str();
                                                let persist_cookie_domain =
                                                    match persist_cookie.domain.strip_prefix(".") {
                                                        None => persist_cookie.domain.as_str(),
                                                        Some(pcd) => pcd,
                                                    };

                                                while parent_domain_count
                                                    <= persist_request.parent_domain_depth
                                                {
                                                    if persist_cookie_domain == domain_check {
                                                        domain_match = true;
                                                    }

                                                    domain_check = match domain_check
                                                        .splitn(2, ".")
                                                        .collect::<Vec<&str>>()
                                                        .get(1)
                                                    {
                                                        None => domain_check,
                                                        Some(pd) => pd,
                                                    };
                                                    parent_domain_count += 1;
                                                }
                                            }

                                            let mut do_save = false;
                                            if domain_match {
                                                match persist_request.key_matcher_kind {
                                                    MatcherKind::Is => {
                                                        if persist_request.key_matcher.as_str()
                                                            == persist_cookie.name.as_str()
                                                        {
                                                            do_save = true;
                                                        }
                                                    }
                                                    MatcherKind::Contains => {
                                                        if persist_request
                                                            .key_matcher
                                                            .is_match(persist_cookie.name.as_str())
                                                        {
                                                            do_save = true;
                                                        }
                                                    }
                                                    MatcherKind::Not => {
                                                        if persist_request.key_matcher.as_str()
                                                            != persist_cookie.name.as_str()
                                                        {
                                                            do_save = true;
                                                        }
                                                    }
                                                    MatcherKind::NotContains => {
                                                        if !persist_request
                                                            .key_matcher
                                                            .is_match(persist_cookie.name.as_str())
                                                        {
                                                            do_save = true;
                                                        }
                                                    }
                                                }
                                            }

                                            if do_save {
                                                persist_cookies.insert(
                                                    persist_cookie.map_key(),
                                                    persist_cookie,
                                                );
                                            }
                                        }
                                    }
                                    Err(_e) => {}
                                }
                            }

                            let mut save_map = String::new();
                            for persist_cookie in persist_cookies.values() {
                                save_map.push_str(persist_cookie.to_string().as_str());
                                save_map.push('\n');
                            }

                            match self.store.group_specific_set(
                                persist_request.name.as_str(),
                                save_map.as_str(),
                                "persist_cookies",
                            ) {
                                Ok(_) => {}
                                Err(_e) => {}
                            }
                        }
                    }

                    // Add cookies
                    if persist_request.uri_matcher.is_match(uri) {
                        match current_form {
                            PersistForm::Request => {
                                for persist_cookie in persist_cookies.values() {
                                    if persist_cookie.name.as_str() != "" {
                                        let mut domain = persist_cookie.domain.to_owned();
                                        if !domain.ends_with(".") {
                                            domain.push('.');
                                        }
                                        match domain.strip_prefix(".") {
                                            None => {}
                                            Some(d) => {
                                                domain = d.to_string();
                                            }
                                        }

                                        if url_host.ends_with(domain.as_str())
                                            && (persist_cookie.path.as_str() == ""
                                                || url_path
                                                    .starts_with(persist_cookie.path.as_str()))
                                        {
                                            let name = persist_cookie.name.as_str();
                                            let value = persist_cookie.value.as_str();
                                            let cookie = format!("{name}={value}");

                                            let mut is_defined = false;

                                            for value in headers.get_all("cookie") {
                                                if let Ok(a_cookie) = value.to_str() {
                                                    let a_cookie_parts = a_cookie
                                                        .splitn(2, "=")
                                                        .collect::<Vec<&str>>();
                                                    let a_name = match a_cookie_parts.first() {
                                                        None => "",
                                                        Some(n) => n,
                                                    };
                                                    let _a_value = match a_cookie_parts.get(1) {
                                                        None => "",
                                                        Some(v) => v,
                                                    };

                                                    if a_name == name {
                                                        is_defined = true;
                                                    }
                                                }
                                            }

                                            if !name.is_empty() && !value.is_empty() && !is_defined
                                            {
                                                match HeaderValue::from_str(cookie.as_str()) {
                                                    Ok(value) => {
                                                        match HeaderName::from_bytes(
                                                            "cookie".as_bytes(),
                                                        ) {
                                                            Ok(name) => {
                                                                headers.append(name, value);
                                                            }
                                                            Err(_e) => (),
                                                        }
                                                    }
                                                    Err(_e) => (),
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            PersistForm::Response => {}
                        }
                    }
                }
            }
        }
    }
}

impl Default for PersistActor {
    fn default() -> Self {
        fn fallback_store() -> ProductOSKeyValueStore {
            let memory = KeyValueStore {
                kind: KeyValueKind::Memory,
                ..Default::default()
            };
            ProductOSKeyValueStore::try_new(&memory).unwrap_or_else(|_e| {
                ProductOSKeyValueStore::try_new(&memory)
                    .expect("memory key-value store must initialize")
            })
        }
        let store = ProductOSKeyValueStore::try_new(&KeyValueStore::default())
            .unwrap_or_else(|_e| fallback_store());
        Self {
            identifier: Uuid::new_v4().to_string(),
            store: Arc::new(store),
            persist_requests: vec![],
        }
    }
}

#[async_trait]
impl Actor for PersistActor {
    async fn init(&mut self) {
        // Do nothing
    }

    async fn check_response_content_valid(
        &self,
        _request: &Request,
        _response_content: &mut ResponseContent,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn act_on_response_content(
        &self,
        _response_content: &mut ResponseContent,
        _memory: &mut ActionMemory,
        _input_action: &Option<Action>,
    ) -> Result<Option<Action>, ProductOSError> {
        Ok(None)
    }

    async fn act_on_http_request(
        &self,
        uri: &mut String,
        method: &mut Method,
        headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
    ) -> Result<(), ProductOSError> {
        self.handle_persists(
            &self.persist_requests,
            headers,
            uri.as_str(),
            PersistForm::Request,
            PersistDirection::Inbound,
            method,
        );
        Ok(())
    }

    async fn act_on_http_response(
        &self,
        _status: &mut StatusCode,
        headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
        request_data: &RequestData,
    ) -> Result<(), ProductOSError> {
        self.handle_persists(
            &self.persist_requests,
            headers,
            request_data.uri.to_string().as_str(),
            PersistForm::Response,
            PersistDirection::Inbound,
            &request_data.method,
        );
        Ok(())
    }

    async fn act_on_http_and_bypass(
        &self,
        _uri: &mut String,
        _method: &mut Method,
        _headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
    ) -> Result<Option<BeforeResult>, ProductOSError> {
        Ok(None)
    }

    async fn get_kind(&self) -> Uuid {
        PERSIST_ACTOR_UUID
    }

    fn get_identifier(&self) -> String {
        self.identifier.to_owned()
    }
}
