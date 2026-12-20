use crate::actor::Behaviour;
use crate::client::{BrowserClient, ResultFormat, WindowSelect};
#[cfg(feature = "local_search")]
use crate::element::{Element, ElementSearchQuery};
use crate::Request;
use parking_lot::Mutex;
use product_os_utilities::ProductOSError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::collections::HashSet;
use std::sync::Arc;
use url::Url;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadedArtifact {
    pub final_url: Url,
    pub status_code: u16,
    pub headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    pub bytes: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested_filename: Option<String>,
}

#[derive(Clone, Debug)]
struct ContentRepresentation {
    response_url: Url,

    content_raw: String,
    fresh: bool,
}

impl ContentRepresentation {
    pub fn new(response_url: Url, content: &str) -> Self {
        Self {
            content_raw: content.to_string(),
            fresh: true,

            response_url,
        }
    }

    pub fn update_content(&mut self, content: String) {
        // let content_css = PageRepresentation::process_content(content.as_str());

        self.content_raw = content;
        self.fresh = true;
        // self.content_css = content_css;
    }

    pub fn update_response_url(&mut self, url: Url) {
        self.response_url = url;
    }

    #[allow(dead_code)]
    pub fn stale_content(&mut self) {
        self.fresh = false;
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum SearchResultFormat {
    Element,
    Location,
    Object,
    Raw,
    Text,
    Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum SearchKind {
    XPath,
    CSS,
    ID,
    Name,
    Variable,
    Header,
    Location,
    None,
}

impl ToString for SearchKind {
    fn to_string(&self) -> String {
        match self {
            SearchKind::XPath => String::from("xpath"),
            SearchKind::CSS => String::from("css"),
            SearchKind::ID => String::from("id"),
            SearchKind::Name => String::from("name"),
            SearchKind::Variable => String::from("variable"),
            SearchKind::Header => String::from("header"),
            SearchKind::Location => String::from("location"),
            SearchKind::None => String::from(""),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ResponseContent {
    request: Request,
    request_start_time: chrono::DateTime<chrono::Utc>,

    content_representation: Arc<Mutex<ContentRepresentation>>,

    client: Arc<dyn BrowserClient>,
    window_id: String,

    // active_window: WindowHandle,
    _config: crate::config::Browser,
}

impl ResponseContent {
    pub fn new(
        request: Request,
        request_start_time: chrono::DateTime<chrono::Utc>,
        response_url: Url,
        response_content: &str,
        client: Arc<dyn BrowserClient>,
        window_id: String,
        config: crate::config::Browser,
    ) -> Self {
        let mut request = request.to_owned();
        request.link_chain.push(response_url.to_owned());

        let content_representation = Arc::new(Mutex::new(ContentRepresentation::new(
            response_url,
            response_content,
        )));

        Self {
            request,
            request_start_time,

            content_representation,

            client,
            window_id,

            _config: config,
        }
    }

    pub fn get_window_id(&self) -> &str {
        self.window_id.as_str()
    }

    pub fn get_window_selection(&self) -> WindowSelect {
        WindowSelect::Id(self.window_id.to_owned())
    }

    pub fn list_window_ids(&self) -> Result<Vec<String>, ProductOSError> {
        self.client.get_windows()
    }

    pub async fn update_content(&self) -> Result<(), ProductOSError> {
        match self
            .client
            .update_content(&self.get_window_selection(), self.client.to_owned())
            .await
        {
            Ok(content) => {
                match self
                    .content_representation
                    .try_lock_for(core::time::Duration::new(10, 0))
                {
                    None => Err(ProductOSError::GenericError(String::from(
                        "Unable to lock content",
                    ))),
                    Some(mut content_locked) => {
                        match content
                            .content_representation
                            .try_lock_for(core::time::Duration::new(10, 0))
                        {
                            None => Err(ProductOSError::GenericError(String::from(
                                "Unable to lock content",
                            ))),
                            Some(content_to_copy_locked) => {
                                content_locked
                                    .update_content(content_to_copy_locked.content_raw.to_owned());
                                content_locked.update_response_url(
                                    content_to_copy_locked.response_url.to_owned(),
                                );

                                Ok(())
                            }
                        }
                    }
                }
            }
            Err(e) => Err(e),
        }
    }

    #[allow(dead_code)]
    async fn stale_content(&self) {
        match self
            .content_representation
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => {}
            Some(mut content_locked) => content_locked.fresh = false,
        }
    }

    /**
     * Obtain the raw html
     *
     * @return
     */
    pub fn raw_content(&self) -> Result<String, ProductOSError> {
        match self
            .content_representation
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Unable to lock content",
            ))),
            Some(content_locked) => Ok(content_locked.content_raw.to_owned()),
        }
    }

    pub fn get_client(&self) -> &Arc<dyn BrowserClient> {
        &self.client
    }

    pub fn set_client(&mut self, client: Arc<dyn BrowserClient>) {
        self.client = client;
    }

    pub fn set_request_start(&mut self, start_time: chrono::DateTime<chrono::Utc>) {
        self.request_start_time = start_time;
    }

    pub fn get_request_start(&self) -> chrono::DateTime<chrono::Utc> {
        self.request_start_time.to_owned()
    }

    pub async fn wait_for_actions(&self) {
        self.client
            .wait_for_actions(&self.get_window_selection())
            .await;
    }

    pub async fn wait_for_actions_for_time(&self, millis: Option<usize>) {
        self.client
            .wait_for_actions_for_time(&self.get_window_selection(), millis)
            .await;
    }

    pub async fn wait_for_time(&self, millis: Option<usize>) {
        self.client
            .wait_for_time(&self.get_window_selection(), millis)
            .await;
    }

    pub async fn wait_until_more_visible(
        &self,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        count: Option<i8>,
    ) -> Result<(), ProductOSError> {
        self.client
            .wait_until_more_visible(
                &self.get_window_selection(),
                search,
                search_kind,
                wait,
                timeout,
                count,
            )
            .await
    }

    pub async fn wait_until_less_visible(
        &self,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        count: Option<i8>,
    ) -> Result<(), ProductOSError> {
        self.client
            .wait_until_less_visible(
                &self.get_window_selection(),
                search,
                search_kind,
                wait,
                timeout,
                count,
            )
            .await
    }

    pub async fn wait_until_visible(
        &self,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        which: Option<i8>,
    ) -> Result<(), ProductOSError> {
        self.client
            .wait_until_visible(
                &self.get_window_selection(),
                search,
                search_kind,
                wait,
                timeout,
                which,
            )
            .await
    }

    pub async fn wait_until_invisible(
        &self,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        which: Option<i8>,
    ) -> Result<(), ProductOSError> {
        self.client
            .wait_until_invisible(
                &self.get_window_selection(),
                search,
                search_kind,
                wait,
                timeout,
                which,
            )
            .await
    }

    pub async fn wait_until_on_screen(
        &self,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        count: Option<i8>,
    ) -> Result<(), ProductOSError> {
        self.client
            .wait_until_on_screen(
                &self.get_window_selection(),
                search,
                search_kind,
                wait,
                timeout,
                count,
            )
            .await
    }

    pub async fn wait_until_match(
        &self,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        regex: Option<String>,
        which: i8,
        look_in: String,
    ) -> Result<(), ProductOSError> {
        self.client
            .wait_until_match(
                &self.get_window_selection(),
                search,
                search_kind,
                wait,
                timeout,
                regex,
                which,
                look_in,
            )
            .await
    }

    pub async fn wait_until_not_match(
        &self,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        regex: Option<String>,
        which: i8,
        look_in: String,
    ) -> Result<(), ProductOSError> {
        self.client
            .wait_until_not_match(
                &self.get_window_selection(),
                search,
                search_kind,
                wait,
                timeout,
                regex,
                which,
                look_in,
            )
            .await
    }

    pub async fn get_constructed_content(&self) -> Result<String, ProductOSError> {
        self.client
            .get_constructed_content(&self.get_window_selection())
            .await
    }

    pub fn get_request(&self) -> &Request {
        &self.request
    }

    /**
     * Method to obtain the original request Url
     *
     * @return
     */
    pub fn get_request_url(&self) -> Url {
        self.request.url.to_owned()
    }

    /**
     * Method to obtain the final response Url
     *
     * @return
     */
    pub fn get_response_url(&self) -> Result<Url, ProductOSError> {
        match self
            .content_representation
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Unable to lock content",
            ))),
            Some(content_locked) => Ok(content_locked.response_url.to_owned()),
        }
    }

    /** Search features */

    pub async fn search(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        result_format: SearchResultFormat,
    ) -> Result<ResultFormat, ProductOSError> {
        match self
            .search_all(search.to_owned(), search_kind, result_format)
            .await
        {
            Ok(results) => match results.get(which as usize) {
                Some(result) => Ok(result.clone()),
                None => Err(ProductOSError::GenericError(String::from(
                    "Index is invalid",
                ))),
            },
            Err(e) => Err(e),
        }
    }

    #[cfg(not(feature = "local_search"))]
    pub async fn search_all(
        &self,
        search: String,
        search_kind: SearchKind,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        self.find_all(search, search_kind, result_format).await
    }

    #[cfg(feature = "local_search")]
    pub async fn search_all(
        &self,
        search: String,
        search_kind: SearchKind,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        match search_kind {
            SearchKind::XPath => self.search_xpath(search, result_format).await,
            SearchKind::CSS => {
                self.search_selector(search, SearchKind::CSS, result_format)
                    .await
            }
            SearchKind::ID => self.search_id(search, result_format).await,
            SearchKind::Name => self.search_name(search, result_format).await,
            SearchKind::Variable => self.search_variable(search, result_format).await,
            SearchKind::Header => self.search_header(search, result_format).await,
            SearchKind::Location => self.search_location_as_string(search, result_format).await,
            SearchKind::None => Ok(Vec::new()),
        }
    }

    /**
     * Method to obtain the elements from a search query in XPath syntax
     *
     * @param query
     * @return
     */
    #[cfg(feature = "local_search")]
    async fn search_xpath(
        &self,
        xpath_query: String,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        let scope_present = xpath_query.split("%%").collect::<Vec<&str>>();

        let mut search_query = ElementSearchQuery {
            search_query: if scope_present.len() > 1 {
                scope_present.get(1).unwrap().to_string()
            } else {
                xpath_query.to_owned()
            },
            target: if scope_present.len() > 1 {
                Some(scope_present.get(0).unwrap().to_string())
            } else {
                None
            },
            search_kind: SearchKind::XPath,
            which: 0,
            result_format,
        };

        match search_query.result_format {
            SearchResultFormat::Element => match self.update_content().await {
                Ok(_) => {
                    match self
                        .content_representation
                        .try_lock_for(core::time::Duration::new(10, 0))
                    {
                        None => Err(ProductOSError::GenericError(String::from(
                            "Cannot lock content",
                        ))),
                        Some(content_locked) => {
                            let factory = sxd_xpath::Factory::new();
                            let xpath = factory.build(xpath_query.as_str()).unwrap().unwrap();

                            let context = sxd_xpath::Context::new();

                            let package = sxd_html::parse_html(&content_locked.content_raw);
                            let content_xpath = package.as_document();

                            match xpath.evaluate(&context, content_xpath.root()) {
                                Ok(result) => {
                                    let mut results = vec![];

                                    match result {
                                        sxd_xpath::Value::Boolean(_) => {
                                            return Err(ProductOSError::GenericError(
                                                "Boolean found - invalid error".to_string(),
                                            ))
                                        }
                                        sxd_xpath::Value::Number(_) => {
                                            return Err(ProductOSError::GenericError(
                                                "Number found - invalid error".to_string(),
                                            ))
                                        }
                                        sxd_xpath::Value::String(_s) => {
                                            return Err(ProductOSError::GenericError(
                                                "String found - invalid error".to_string(),
                                            ))
                                        }
                                        sxd_xpath::Value::Nodeset(nodes) => {
                                            let mut counter = 0;
                                            for node in nodes.iter() {
                                                search_query.which = counter;
                                                results.push(ResultFormat::Element(Element::new(
                                                    node.string_value(),
                                                    search_query.to_owned(),
                                                    Arc::new(Mutex::new(self.clone())),
                                                )));
                                                counter += 1;
                                            }
                                        }
                                    }

                                    Ok(results)
                                }
                                Err(e) => Err(ProductOSError::GenericError(e.to_string())),
                            }
                        }
                    }
                }
                Err(e) => Err(e),
            },
            SearchResultFormat::Location => {
                self.find_all(
                    search_query.search_query,
                    search_query.search_kind,
                    search_query.result_format,
                )
                .await
            }
            _ => Err(ProductOSError::GenericError(
                "Local search result format not yet implemented".into(),
            )),
        }
    }

    #[allow(dead_code)]
    #[cfg(feature = "local_search")]
    async fn search_xpath_raw(
        &self,
        xpath_query: String,
        _result_format: SearchResultFormat,
    ) -> Result<Vec<String>, ProductOSError> {
        match self.update_content().await {
            Ok(_) => {
                match self
                    .content_representation
                    .try_lock_for(core::time::Duration::new(10, 0))
                {
                    None => Err(ProductOSError::GenericError(String::from(
                        "Cannot lock content",
                    ))),
                    Some(content_locked) => {
                        let factory = sxd_xpath::Factory::new();
                        let xpath = factory.build(xpath_query.as_str()).unwrap().unwrap();

                        let context = sxd_xpath::Context::new();

                        let package = sxd_html::parse_html(&content_locked.content_raw);
                        let content_xpath = package.as_document();

                        match xpath.evaluate(&context, content_xpath.root()) {
                            Ok(result) => {
                                let mut results = vec![];

                                match result {
                                    sxd_xpath::Value::Boolean(b) => {
                                        results.push(b.to_string());
                                    }
                                    sxd_xpath::Value::Number(n) => {
                                        results.push(n.to_string());
                                    }
                                    sxd_xpath::Value::String(s) => {
                                        results.push(s);
                                    }
                                    sxd_xpath::Value::Nodeset(nodes) => {
                                        for node in nodes.iter() {
                                            results.push(node.string_value());
                                        }
                                    }
                                }

                                Ok(results)
                            }
                            Err(e) => Err(ProductOSError::GenericError(e.to_string())),
                        }
                    }
                }
            }
            Err(e) => Err(e),
        }
    }

    /**
     * Method to obtain the elements from a search query in CSS selector syntax
     *
     * @param selector
     * @return
     */
    #[cfg(feature = "local_search")]
    async fn search_selector(
        &self,
        selector_string: String,
        kind: SearchKind,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        let scope_present = selector_string.split("%%").collect::<Vec<&str>>();

        let mut search_query = ElementSearchQuery {
            search_query: if scope_present.len() > 1 {
                scope_present.get(1).unwrap().to_string()
            } else {
                selector_string.to_owned()
            },
            target: if scope_present.len() > 1 {
                Some(scope_present.get(0).unwrap().to_string())
            } else {
                None
            },
            search_kind: kind,
            which: 0,
            result_format,
        };

        match search_query.result_format {
            SearchResultFormat::Element => match self.update_content().await {
                Ok(_) => {
                    match self
                        .content_representation
                        .try_lock_for(core::time::Duration::new(10, 0))
                    {
                        None => Err(ProductOSError::GenericError(String::from(
                            "Cannot lock content",
                        ))),
                        Some(content_locked) => {
                            match scraper::Selector::parse(selector_string.as_str()) {
                                Ok(selector) => {
                                    let content_css = scraper::Html::parse_document(
                                        content_locked.content_raw.as_str(),
                                    );
                                    let mut results = vec![];
                                    let mut counter = 0;

                                    for element in content_css.select(&selector) {
                                        search_query.which = counter;
                                        results.push(ResultFormat::Element(Element::new(
                                            element.html(),
                                            search_query.to_owned(),
                                            Arc::new(Mutex::new(self.clone())),
                                        )));
                                        counter += 1;
                                    }

                                    Ok(results)
                                }

                                Err(e) => Err(ProductOSError::GenericError(e.to_string())),
                            }
                        }
                    }
                }
                Err(e) => Err(e),
            },
            SearchResultFormat::Location => {
                self.find_all(
                    search_query.search_query,
                    search_query.search_kind,
                    search_query.result_format,
                )
                .await
            }
            _ => Err(ProductOSError::GenericError(
                "Local search result format not yet implemented".into(),
            )),
        }
    }

    /**
     * Method to obtain the element from a search query by ID
     *
     * @param selector
     * @return
     */
    #[cfg(feature = "local_search")]
    async fn search_id(
        &self,
        id: String,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        let id_selector = format!("#{id}");
        self.search_selector(id_selector, SearchKind::CSS, result_format)
            .await
    }

    /**
     * Method to obtain the element from a search query by name
     *
     * @param selector
     * @return
     */
    #[cfg(feature = "local_search")]
    async fn search_name(
        &self,
        name: String,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        let name_selector = format!("[name=\"{name}\"]");
        self.search_selector(name_selector, SearchKind::CSS, result_format)
            .await
    }

    /**
     * Method to obtain a value from a search query by variable name
     *
     * @param selector
     * @return
     */
    #[allow(dead_code)]
    async fn search_variable(
        &self,
        variable_name: String,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        self.find_all(variable_name, SearchKind::Variable, result_format)
            .await
    }

    /**
     * Method to obtain a value from a search query by variable name
     *
     * @param selector
     * @return
     */
    #[allow(dead_code)]
    async fn search_header(
        &self,
        header_name: String,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        self.find_all(header_name, SearchKind::Header, result_format)
            .await
    }

    #[allow(dead_code)]
    async fn search_location(
        &self,
        x: usize,
        y: usize,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        let mut position = String::new();
        position.push_str(x.to_string().as_str());
        position.push(',');
        position.push_str(y.to_string().as_str());
        self.find_all(position, SearchKind::Location, result_format)
            .await
    }

    #[allow(dead_code)]
    async fn search_location_as_string(
        &self,
        position: String,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        self.find_all(position, SearchKind::Location, result_format)
            .await
    }

    #[cfg(feature = "local_search")]
    pub async fn search_links(&self) -> Result<Vec<String>, ProductOSError> {
        match self
            .search_xpath(format!("//a"), SearchResultFormat::Element)
            .await
        {
            Ok(results) => {
                let mut links = vec![];

                for result in results {
                    match result {
                        ResultFormat::Element(web_element) => {
                            match web_element.get_attribute("href".to_string()) {
                                Some(link) => {
                                    links.push(link);
                                }
                                None => {}
                            }
                        }
                        _ => {}
                    }
                }

                Ok(links)
            }
            Err(e) => Err(e),
        }
    }

    /** Actions */

    /**
     * Execute javascript in order to get a particular returned result
     *
     * @param script
     * @return
     */
    pub async fn execute_script_for_result(
        &self,
        script: String,
        args: Vec<serde_json::Value>,
    ) -> Result<serde_json::Value, ProductOSError> {
        self.client
            .execute_script_for_result(&self.get_window_selection(), script, args)
            .await
    }

    pub async fn page_snapshot_for_result(
        &self,
        options: serde_json::Value,
    ) -> Result<serde_json::Value, ProductOSError> {
        self.client
            .page_snapshot_for_result(&self.get_window_selection(), options)
            .await
    }

    /**
     * Execute javascript in order to get a resulting content
     *
     * @param script
     * @return
     */
    pub async fn execute_script_for_current_content(
        &self,
        script: String,
        args: Vec<serde_json::Value>,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .execute_script_for_current_content(&self.get_window_selection(), script, args)
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    // Convenience methods for performing actions
    pub async fn find(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        result_format: SearchResultFormat,
    ) -> Result<ResultFormat, ProductOSError> {
        self.client
            .find(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                result_format,
            )
            .await
    }

    pub async fn find_all(
        &self,
        search: String,
        search_kind: SearchKind,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        self.client
            .find_all(
                &self.get_window_selection(),
                search,
                search_kind,
                result_format,
            )
            .await
    }

    pub async fn focus(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .focus(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                behaviour,
            )
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn focus_on_iframe(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .focus_on_iframe(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                behaviour,
            )
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn alert(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .alert(&self.get_window_selection(), search, search_kind, which)
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn click(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
        click_strategy: crate::ClickStrategy,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .click(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                behaviour,
                click_strategy,
            )
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    /// Dispatch a click without refreshing this response's cached content.
    /// Callers that may switch tabs can fetch content from the newly active tab
    /// after the click completes instead of querying the original window twice.
    pub async fn click_without_refresh(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
        click_strategy: crate::ClickStrategy,
    ) -> Result<(), ProductOSError> {
        self.client
            .click(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                behaviour,
                click_strategy,
            )
            .await
    }

    pub async fn double_click(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .double_click(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                behaviour,
            )
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn right_click(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .right_click(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                behaviour,
            )
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn click_and_hold(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .click_and_hold(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                behaviour,
            )
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn release(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .release(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                behaviour,
            )
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn scroll_to(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .scroll_to(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                behaviour,
            )
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn type_text(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        text: String,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .type_text(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                text,
                behaviour,
            )
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    /// Type text through one browser transport action, replacing existing text when requested.
    pub async fn type_text_with_clear(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        text: String,
        clear: bool,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        self.client
            .type_text_with_clear(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                text,
                clear,
                behaviour,
            )
            .await?;
        self.update_content().await
    }

    pub async fn select_by_visible_text(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        text: String,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .select_by_visible_text(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                text,
                behaviour,
            )
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn select_by_value(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        value: String,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .select_by_value(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                value,
                behaviour,
            )
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn select_by_position(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        position: i64,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match self
            .client
            .select_by_position(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                position,
                behaviour,
            )
            .await
        {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn forward(&self) -> Result<(), ProductOSError> {
        match self.client.forward(&self.get_window_selection()).await {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn back(&self) -> Result<(), ProductOSError> {
        match self.client.back(&self.get_window_selection()).await {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn refresh(&self) -> Result<(), ProductOSError> {
        match self.client.refresh(&self.get_window_selection()).await {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn take_screenshot(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<Vec<u8>, ProductOSError> {
        self.client
            .take_screenshot(
                &self.get_window_selection(),
                search,
                search_kind,
                which,
                behaviour,
            )
            .await
    }

    pub async fn open_window(&self, url: String) -> Result<(), ProductOSError> {
        self.open_window_no_refresh(url).await?;
        self.update_content().await
    }

    /// Open a tab and switch the active browser target without fetching its page content.
    /// Callers that intentionally skip post-action observation should use this method so a
    /// newly opened document does not trigger an unrequested snapshot/navigation wait.
    pub async fn open_window_no_refresh(&self, url: String) -> Result<(), ProductOSError> {
        self.client.open(&self.get_window_selection(), url).await
    }

    pub async fn follow_newest_tab_after_click(
        &self,
        windows_before: &[String],
        timeout_ms: u64,
    ) -> Result<Option<String>, ProductOSError> {
        self.client
            .follow_newest_tab_after_click(windows_before, timeout_ms)
            .await
    }

    pub async fn switch_window(&self, window: &WindowSelect) -> Result<(), ProductOSError> {
        match self.client.switch(window).await {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }

    pub async fn close_window(&self) -> Result<(), ProductOSError> {
        match self.client.close(&self.get_window_selection()).await {
            Ok(_) => self.update_content().await,
            Err(e) => Err(e),
        }
    }
}

/*
async fn search_xpath_skyscraper(&self, query: String) -> Result<Vec<SearchResult>, ProductOSError> {
    match self.content_representation.try_lock_for(core::time::Duration::new(10, 0)) {
        None => Err(e),
        Some(content_locked) => {
            match skyscraper::xpath::parse(query.as_str()) {
                Ok(xpath) => {
                    match xpath.apply(&content_locked.content_xpath) {
                        Ok(result) => {
                            let mut elements = vec!();

                            for node in result {
                                node.

                                    elements.push(Element::new(node, content)),
                            }

                            Ok(elements)
                        }
                        Err(e) => Err(ProductOSError::GenericError(e.to_string()))
                    }
                }
                Err(e) => Err(ProductOSError::GenericError(format!("{e}")))
            }
        }
    }
}

async fn search_xpath_xsd(&self, query: String) -> Result<Vec<String>, ProductOSError> {
    let package = sxd_document::parser::parse(element.outer_html().await.unwrap().as_str()).unwrap();
    let document = package.as_document();

    let factory = sxd_xpath::Factory::new();
    let xpath = factory.build(query.as_str()).unwrap().unwrap();

    let context = sxd_xpath::Context::new();

    match xpath.evaluate(&context, document.root()) {
        Ok(result) => {
            let mut links = Vec::new();

            match result {
                sxd_xpath::Value::Boolean(_) => {
                    return Err(ProductOSError::GenericError("Boolean found - invalid error".to_string()))
                }
                sxd_xpath::Value::Number(_) => {
                    return Err(ProductOSError::GenericError("Number found - invalid error".to_string()))
                }
                sxd_xpath::Value::String(_s) => {
                    links.push(s);
                }
                sxd_xpath::Value::Nodeset(nodes) => {
                    for node in nodes.iter() {
                        match node {
                            Node::Attribute(a) => {
                                links.push(a.value().to_string())
                            }
                            _ => {
                                return Err(ProductOSError::GenericError("Other content found - invalid error".to_string()))
                            }
                            /*
                            Node::Root(_) => {}
                            Node::Element(_) => {}
                            Node::Text(_) => {}
                            Node::Comment(_) => {}
                            Node::Namespace(_) => {}
                            Node::ProcessingInstruction(_) => {}
                            */
                        }
                    }
                }
            }

            Ok(links)
        }
        Err(e) => {
            Err(ProductOSError::GenericError(e.to_string()))
        }
    }
}
*/

/// Type of response for intelligent response monitoring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum ResponseType {
    /// Response contains actual data (e.g., results, content)
    Data,
    /// Response is a redirect instruction
    Redirect,
    /// Response is a loading/intermediate state
    Loading,
}

/// Classify a response based on its URL and body content.
///
/// This function analyzes the response to determine if it's a redirect instruction,
/// actual data, or a loading state. Helps avoid capturing intermediate responses.
#[allow(dead_code)]
pub fn classify_response(url: &str, body: &str) -> ResponseType {
    // Try to parse as JSON
    if let Ok(json) = serde_json::from_str::<Value>(body) {
        // Check if this is a redirect instruction (common pattern)
        if let Some(array) = json.as_array() {
            if let Some(first) = array.first() {
                if let Some(action_type) = first.get("ActionType") {
                    if action_type == "GoToUrl" {
                        return ResponseType::Redirect;
                    }
                }
            }
        }

        // Check for actual data structures (common field names)
        if json.get("results").is_some()
            || json.get("data").is_some()
            || json.get("items").is_some()
            || json.get("content").is_some()
        {
            return ResponseType::Data;
        }

        // Check for redirect/navigation indicators
        if json.get("redirect").is_some()
            || json.get("redirectUrl").is_some()
            || json.get("location").is_some()
        {
            return ResponseType::Redirect;
        }
    }

    // Check URL patterns that might indicate redirects
    if url.contains("redirect") || url.contains("loading") || url.contains("wait") {
        return ResponseType::Loading;
    }

    ResponseType::Loading
}

/// Monitor for tracking and classifying network responses.
///
/// Helps distinguish between redirect instructions and actual data responses,
/// allowing the browser to wait for real data instead of capturing intermediate states.
#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct ResponseMonitor {
    /// Set of redirect URLs that have been seen
    seen_redirects: HashSet<String>,
    /// The URL of the endpoint that returned actual data (if found)
    data_endpoint: Option<String>,
}

#[allow(dead_code)]
impl ResponseMonitor {
    /// Create a new response monitor.
    pub fn new() -> Self {
        Self {
            seen_redirects: HashSet::new(),
            data_endpoint: None,
        }
    }

    /// Determine if a response should be captured or skipped.
    ///
    /// Returns true if the response should be captured (it's actual data),
    /// false if it should be skipped (it's a redirect or loading state).
    ///
    /// If `enabled` is false, all responses are captured (monitoring is disabled).
    pub fn should_capture(&mut self, url: &str, body: &str, enabled: bool) -> bool {
        if !enabled {
            return true; // Capture everything if monitoring is disabled
        }

        match classify_response(url, body) {
            ResponseType::Redirect => {
                self.seen_redirects.insert(url.to_string());
                false // Don't capture, wait for actual data
            }
            ResponseType::Data => {
                self.data_endpoint = Some(url.to_string());
                true // Capture this
            }
            ResponseType::Loading => {
                false // Don't capture, wait for completion
            }
        }
    }

    /// Get the number of redirect URLs that have been seen.
    pub fn redirect_count(&self) -> usize {
        self.seen_redirects.len()
    }

    /// Check if a URL was previously seen as a redirect.
    pub fn was_redirect(&self, url: &str) -> bool {
        self.seen_redirects.contains(url)
    }

    /// Get the data endpoint URL if one was found.
    pub fn get_data_endpoint(&self) -> Option<&String> {
        self.data_endpoint.as_ref()
    }

    /// Reset the monitor state (useful for new sessions or tests).
    pub fn reset(&mut self) {
        self.seen_redirects.clear();
        self.data_endpoint = None;
    }
}

#[cfg(test)]
impl ResponseContent {
    /// Build a minimal `ResponseContent` for unit tests (no live browser).
    pub fn new_test(html: &str) -> Arc<Mutex<Self>> {
        use crate::client::test_client::TestBrowserClient;
        use crate::config::Browser;
        use chrono::Utc;
        use std::sync::Arc;

        let url = url::Url::parse("http://test.example/").expect("test url");
        let mut request = crate::Request::new();
        request.url = url.clone();
        let client: Arc<dyn BrowserClient> = Arc::new(TestBrowserClient);
        Arc::new(Mutex::new(Self::new(
            request,
            Utc::now(),
            url,
            html,
            client,
            String::from("test-window"),
            Browser::default(),
        )))
    }
}

#[cfg(test)]
mod response_monitor_tests {
    use super::*;

    #[test]
    fn test_classify_redirect_response() {
        let body = r#"[{"ActionType": "GoToUrl", "url": "https://example.com"}]"#;
        assert_eq!(
            classify_response("https://api.example.com", body),
            ResponseType::Redirect
        );
    }

    #[test]
    fn test_classify_data_response() {
        let body = r#"{"results": [{"id": 1}, {"id": 2}]}"#;
        assert_eq!(
            classify_response("https://api.example.com", body),
            ResponseType::Data
        );

        let body2 = r#"{"data": {"items": []}}"#;
        assert_eq!(
            classify_response("https://api.example.com", body2),
            ResponseType::Data
        );
    }

    #[test]
    fn test_classify_loading_response() {
        let body = r#"{"status": "processing"}"#;
        assert_eq!(
            classify_response("https://api.example.com/loading", body),
            ResponseType::Loading
        );
    }

    #[test]
    fn test_response_monitor_should_capture() {
        let mut monitor = ResponseMonitor::new();

        // Redirect should not be captured
        let redirect_body = r#"[{"ActionType": "GoToUrl"}]"#;
        assert!(!monitor.should_capture("https://api.example.com/1", redirect_body, true));
        assert_eq!(monitor.redirect_count(), 1);

        // Data should be captured
        let data_body = r#"{"results": []}"#;
        assert!(monitor.should_capture("https://api.example.com/2", data_body, true));
        assert_eq!(
            monitor.get_data_endpoint(),
            Some(&"https://api.example.com/2".to_string())
        );
    }

    #[test]
    fn test_response_monitor_disabled() {
        let mut monitor = ResponseMonitor::new();

        // When disabled, all responses should be captured
        let redirect_body = r#"[{"ActionType": "GoToUrl"}]"#;
        assert!(monitor.should_capture("https://api.example.com", redirect_body, false));
    }
}
