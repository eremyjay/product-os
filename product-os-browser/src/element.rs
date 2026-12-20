use crate::actor::Behaviour;
use crate::client::ResultFormat;
use crate::response::{ResponseContent, SearchKind, SearchResultFormat};
use html_parser::Node;
use parking_lot::Mutex;
use product_os_utilities::ProductOSError;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ElementSearchQuery {
    pub search_query: String,
    pub search_kind: SearchKind,
    pub target: Option<String>,
    pub which: i8,
    pub result_format: SearchResultFormat,
}

#[derive(Clone, Debug)]
pub struct Element {
    fragment_raw: String,
    query: ElementSearchQuery,
    owner_page: Arc<Mutex<ResponseContent>>,
}

impl Element {
    fn first_element<'a>(dom: &'a html_parser::Dom) -> Option<&'a html_parser::Element> {
        fn visit(nodes: &[Node]) -> Option<&html_parser::Element> {
            for node in nodes {
                if let Node::Element(el) = node {
                    if let Some(inner) = visit(&el.children) {
                        return Some(inner);
                    }
                    return Some(el);
                }
            }
            None
        }
        visit(&dom.children)
    }

    pub fn new(
        element: String,
        query: ElementSearchQuery,
        owner_page: Arc<Mutex<ResponseContent>>,
    ) -> Self {
        Self {
            fragment_raw: element,
            query,
            owner_page,
        }
    }

    pub fn get_element_search_query(&self) -> &ElementSearchQuery {
        &self.query
    }

    /**
     * Determine whether the element has a specific attribute
     *
     * @param name
     * @return
     */
    pub fn has_attribute(&self, name: String) -> bool {
        if let Ok(dom) = html_parser::Dom::parse(self.fragment_raw.as_str()) {
            if let Some(element) = Self::first_element(&dom) {
                match name.as_str() {
                    "id" => return element.id.is_some(),
                    "class" => return !element.classes.is_empty(),
                    _ => {
                        for (key, value) in &element.attributes {
                            if key.as_str() == name.as_str() {
                                return matches!(value, Some(v) if !v.is_empty());
                            }
                        }
                    }
                }
            }
        }

        false
    }

    /**
     * Get the attribute of an element, if it exists
     *
     * @param name
     * @return
     */
    pub fn get_attribute(&self, name: String) -> Option<String> {
        if let Ok(dom) = html_parser::Dom::parse(self.fragment_raw.as_str()) {
            if let Some(element) = Self::first_element(&dom) {
                match name.as_str() {
                    "id" => return element.id.clone(),
                    "class" => {
                        if element.classes.is_empty() {
                            return None;
                        }
                        return Some(element.classes.join(" "));
                    }
                    _ => {
                        for (key, value) in &element.attributes {
                            if key.as_str() == name.as_str() {
                                return value.as_ref().map(|v| v.to_owned());
                            }
                        }
                    }
                }
            }
        }

        None
    }

    /**
     * Get the property of an element, if it exists
     *
     * @param name
     * @return
     */
    pub fn get_property(&self, name: String) -> Option<String> {
        self.get_attribute(name)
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

    #[cfg(feature = "local_search")]
    pub async fn search_all(
        &self,
        search: String,
        search_kind: SearchKind,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        match search_kind {
            SearchKind::XPath => self.search_xpath(search, result_format).await,
            SearchKind::CSS => self.search_selector(search, result_format).await,
            SearchKind::ID => self.search_id(search, result_format).await,
            SearchKind::Name => self.search_name(search, result_format).await,
            SearchKind::Variable => Ok(Vec::new()),
            SearchKind::Header => Ok(Vec::new()),
            SearchKind::Location => Ok(Vec::new()),
            SearchKind::None => Ok(Vec::new()),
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
            SearchResultFormat::Element => {
                let fragment = scraper::html::Html::parse_fragment(self.fragment_raw.as_str());
                let package = sxd_html::parse_html(&fragment.html().as_str());

                let fragment_xsd = package.as_document();

                let factory = sxd_xpath::Factory::new();
                let xpath = factory
                    .build(search_query.search_query.as_str())
                    .unwrap()
                    .unwrap();

                let context = sxd_xpath::Context::new();

                match xpath.evaluate(&context, fragment_xsd.root()) {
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
                                for (counter, node) in nodes.iter().enumerate() {
                                    search_query.which = counter as i8;
                                    results.push(ResultFormat::Element(Element::new(
                                        node.string_value(),
                                        search_query.to_owned(),
                                        self.owner_page.clone(),
                                    )));
                                }
                            }
                        }

                        Ok(results)
                    }
                    Err(e) => Err(ProductOSError::GenericError(e.to_string())),
                }
            }
            _ => {
                self.find_all(
                    search_query.search_query,
                    search_query.search_kind,
                    search_query.result_format,
                )
                .await
            }
        }
    }

    #[cfg(feature = "local_search")]
    #[allow(dead_code)]
    async fn search_xpath_raw(&self, xpath_query: String) -> Result<Vec<String>, ProductOSError> {
        let fragment = scraper::html::Html::parse_fragment(self.fragment_raw.as_str());
        let package = sxd_html::parse_html(&fragment.html().as_str());

        let fragment_xsd = package.as_document();

        let factory = sxd_xpath::Factory::new();
        let xpath = factory.build(xpath_query.as_str()).unwrap().unwrap();

        let context = sxd_xpath::Context::new();

        match xpath.evaluate(&context, fragment_xsd.root()) {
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
            search_kind: SearchKind::CSS,
            which: 0,
            result_format,
        };

        match search_query.result_format {
            SearchResultFormat::Element => {
                match scraper::Selector::parse(search_query.search_query.as_str()) {
                    Ok(selector) => {
                        let mut results = vec![];
                        let mut counter = 0;

                        let fragment =
                            scraper::html::Html::parse_fragment(self.fragment_raw.as_str());
                        for element in fragment.select(&selector) {
                            search_query.which = counter;
                            results.push(ResultFormat::Element(Element::new(
                                element.html(),
                                search_query.to_owned(),
                                self.owner_page.clone(),
                            )));
                            counter += 1;
                        }

                        Ok(results)
                    }
                    Err(e) => Err(ProductOSError::GenericError(e.to_string())),
                }
            }
            _ => {
                self.find_all(
                    search_query.search_query,
                    search_query.search_kind,
                    search_query.result_format,
                )
                .await
            }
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
        self.search_selector(id_selector, result_format).await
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
        self.search_selector(name_selector, result_format).await
    }

    /**
     * Obtain the raw html
     *
     * @return
     */
    pub fn raw_html(&self) -> String {
        self.fragment_raw.to_owned()
    }

    pub fn outer_html(&self) -> String {
        if let Ok(dom) = html_parser::Dom::parse(self.fragment_raw.as_str()) {
            match dom.children.first() {
                None => {}
                Some(node) => {
                    if let Node::Element(element) = node {
                        return element.source_span.text.to_owned();
                    }
                }
            }
        }

        String::new()
    }

    /**
     * Obtain the raw inner html
     *
     * @return
     */
    pub fn inner_html(&self) -> String {
        if let Ok(dom) = html_parser::Dom::parse(self.fragment_raw.as_str()) {
            match dom.children.first() {
                None => {}
                Some(node) => {
                    if let Node::Element(element) = node {
                        let mut span = String::new();

                        for child in &element.children {
                            match child {
                                Node::Text(t) => span.push_str(t.as_str()),
                                Node::Element(e) => span.push_str(e.source_span.text.as_str()),
                                Node::Comment(c) => span.push_str(c.as_str()),
                            }
                        }

                        return span;
                    }
                }
            }
        }

        String::new()
    }

    pub fn text(&self) -> Option<String> {
        if let Ok(dom) = html_parser::Dom::parse(self.fragment_raw.as_str()) {
            match dom.children.first() {
                None => {}
                Some(node) => {
                    if let Node::Element(element) = node {
                        let mut span = String::new();

                        for child in &element.children {
                            if let Node::Text(t) = child {
                                span.push_str(t.as_str());
                                span.push(' ');
                            }
                        }

                        return Some(span);
                    }
                }
            }
        }

        None
    }

    pub fn value(&self) -> Option<String> {
        self.get_attribute("value".to_string())
    }

    /** Actions */
    pub async fn find(
        &self,
        search: String,
        search_kind: SearchKind,
        which: i8,
        result_format: SearchResultFormat,
    ) -> Result<ResultFormat, ProductOSError> {
        match self
            .owner_page
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock page",
            ))),
            Some(page_locked) => {
                let window = page_locked.get_window_selection();
                page_locked
                    .get_client()
                    .find(&window, search, search_kind, which, result_format)
                    .await
            }
        }
    }
    pub async fn find_all(
        &self,
        search: String,
        search_kind: SearchKind,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        match self
            .owner_page
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock page",
            ))),
            Some(page_locked) => {
                let window = page_locked.get_window_selection();
                page_locked
                    .get_client()
                    .find_all(&window, search, search_kind, result_format)
                    .await
            }
        }
    }

    pub async fn click(&self, behaviour: Behaviour) -> Result<(), ProductOSError> {
        let search = self.query.search_query.to_owned();
        let search_kind = self.query.search_kind.to_owned();
        let which = self.query.which;

        match self
            .owner_page
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock page",
            ))),
            Some(page_locked) => {
                let window = page_locked.get_window_selection();
                match page_locked
                    .get_client()
                    .click(
                        &window,
                        search,
                        search_kind,
                        which,
                        behaviour,
                        crate::ClickStrategy::Auto,
                    )
                    .await
                {
                    Ok(_) => Ok(()),
                    Err(e) => Err(e),
                }
            }
        }
    }

    pub async fn take_screenshot(
        &self,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        behaviour: Behaviour,
    ) -> Result<Vec<u8>, ProductOSError> {
        let search = self.query.search_query.to_owned();
        let search_kind = self.query.search_kind.to_owned();
        let which = self.query.which;

        match self
            .owner_page
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock page",
            ))),
            Some(page_locked) => {
                let window = page_locked.get_window_selection();
                match page_locked
                    .get_client()
                    .take_screenshot(&window, search, search_kind, which, behaviour)
                    .await
                {
                    Ok(result) => Ok(result),
                    Err(e) => Err(e),
                }
            }
        }
    }

    pub async fn scroll_to(&self, behaviour: Behaviour) -> Result<(), ProductOSError> {
        let search = self.query.search_query.to_owned();
        let search_kind = self.query.search_kind.to_owned();
        let which = self.query.which;

        match self
            .owner_page
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock page",
            ))),
            Some(page_locked) => {
                match page_locked
                    .scroll_to(search, search_kind, which, behaviour)
                    .await
                {
                    Ok(_) => Ok(()),
                    Err(e) => Err(e),
                }
            }
        }
    }

    pub async fn focus_on_iframe(&self, behaviour: Behaviour) -> Result<(), ProductOSError> {
        let search = self.query.search_query.to_owned();
        let search_kind = self.query.search_kind.to_owned();
        let which = self.query.which;

        match self
            .owner_page
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock page",
            ))),
            Some(page_locked) => {
                match page_locked
                    .focus_on_iframe(search, search_kind, which, behaviour)
                    .await
                {
                    Ok(_) => Ok(()),
                    Err(e) => Err(e),
                }
            }
        }
    }

    /** Status */

    pub async fn is_visible(&self, behaviour: Behaviour) -> Result<bool, ProductOSError> {
        let mut search = self.query.search_query.to_owned();
        let search_kind = self.query.search_kind.to_owned();
        let which = self.query.which;
        let target = self.query.target.to_owned();

        match self
            .owner_page
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock page",
            ))),
            Some(page_locked) => {
                if target.is_some() {
                    search = target.unwrap() + "%%" + search.as_str()
                };

                let window = page_locked.get_window_selection();
                match page_locked
                    .get_client()
                    .is_visible(&window, search, search_kind, which, behaviour)
                    .await
                {
                    Ok(result) => Ok(result),
                    Err(e) => Err(e),
                }
            }
        }
    }

    pub async fn is_on_screen(&self, behaviour: Behaviour) -> Result<bool, ProductOSError> {
        let mut search = self.query.search_query.to_owned();
        let search_kind = self.query.search_kind.to_owned();
        let which = self.query.which;
        let target = self.query.target.to_owned();

        match self
            .owner_page
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock page",
            ))),
            Some(page_locked) => {
                if target.is_some() {
                    search = target.unwrap() + "%%" + search.as_str()
                };

                let window = page_locked.get_window_selection();
                match page_locked
                    .get_client()
                    .is_on_screen(&window, search, search_kind, which, behaviour)
                    .await
                {
                    Ok(result) => Ok(result),
                    Err(e) => Err(e),
                }
            }
        }
    }

    pub async fn is_selected(&self, behaviour: Behaviour) -> Result<bool, ProductOSError> {
        let mut search = self.query.search_query.to_owned();
        let search_kind = self.query.search_kind.to_owned();
        let which = self.query.which;
        let target = self.query.target.to_owned();

        match self
            .owner_page
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock page",
            ))),
            Some(page_locked) => {
                if target.is_some() {
                    search = target.unwrap() + "%%" + search.as_str()
                };

                let window = page_locked.get_window_selection();
                match page_locked
                    .get_client()
                    .is_selected(&window, search, search_kind, which, behaviour)
                    .await
                {
                    Ok(result) => Ok(result),
                    Err(e) => Err(e),
                }
            }
        }
    }

    pub async fn is_clickable(&self, behaviour: Behaviour) -> Result<bool, ProductOSError> {
        let mut search = self.query.search_query.to_owned();
        let search_kind = self.query.search_kind.to_owned();
        let which = self.query.which;
        let target = self.query.target.to_owned();

        match self
            .owner_page
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock page",
            ))),
            Some(page_locked) => {
                if target.is_some() {
                    search = target.unwrap() + "%%" + search.as_str()
                };

                let window = page_locked.get_window_selection();
                match page_locked
                    .get_client()
                    .is_clickable(&window, search, search_kind, which, behaviour)
                    .await
                {
                    Ok(result) => Ok(result),
                    Err(e) => Err(e),
                }
            }
        }
    }

    pub async fn is_enabled(&self, behaviour: Behaviour) -> Result<bool, ProductOSError> {
        let mut search = self.query.search_query.to_owned();
        let search_kind = self.query.search_kind.to_owned();
        let which = self.query.which;
        let target = self.query.target.to_owned();

        match self
            .owner_page
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock page",
            ))),
            Some(page_locked) => {
                if target.is_some() {
                    search = target.unwrap() + "%%" + search.as_str()
                };

                let window = page_locked.get_window_selection();
                match page_locked
                    .get_client()
                    .is_enabled(&window, search, search_kind, which, behaviour)
                    .await
                {
                    Ok(result) => Ok(result),
                    Err(e) => Err(e),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_element(html: &str) -> Element {
        let query = ElementSearchQuery {
            search_query: "test".to_string(),
            search_kind: SearchKind::ID,
            target: None,
            which: 0,
            result_format: SearchResultFormat::Element,
        };

        let response = ResponseContent::new_test(html);

        Element::new(html.to_string(), query, response)
    }

    #[test]
    fn test_element_has_attribute() {
        let html = r#"<div id="test" class="container"></div>"#;
        let element = create_test_element(html);

        assert_eq!(element.has_attribute("id".to_string()), true);
        assert_eq!(element.has_attribute("class".to_string()), true);
        assert_eq!(element.has_attribute("nonexistent".to_string()), false);
    }

    #[test]
    fn test_element_get_attribute() {
        let html = r#"<div id="test-id" class="my-class"></div>"#;
        let element = create_test_element(html);

        assert_eq!(
            element.get_attribute("id".to_string()),
            Some("test-id".to_string())
        );
        assert_eq!(
            element.get_attribute("class".to_string()),
            Some("my-class".to_string())
        );
        assert_eq!(element.get_attribute("nonexistent".to_string()), None);
    }

    #[test]
    fn test_element_get_attribute_no_value() {
        let html = r#"<input type="checkbox" checked />"#;
        let element = create_test_element(html);

        assert_eq!(element.has_attribute("checked".to_string()), false); // No value means false
    }

    #[test]
    fn test_element_get_property() {
        let html = r#"<input type="text" value="test-value" />"#;
        let element = create_test_element(html);

        assert_eq!(
            element.get_property("type".to_string()),
            Some("text".to_string())
        );
        assert_eq!(
            element.get_property("value".to_string()),
            Some("test-value".to_string())
        );
    }

    #[test]
    fn test_element_parse_malformed() {
        let html = r#"<div id="test" class="container">"#; // Missing closing tag
        let element = create_test_element(html);

        // Parser may or may not recover; ensure attribute helpers do not panic.
        let _ = element.has_attribute("id".to_string());
        let _ = element.get_attribute("id".to_string());
    }

    #[test]
    fn test_element_get_element_search_query() {
        let html = r#"<div id="test"></div>"#;
        let element = create_test_element(html);

        let query = element.get_element_search_query();
        assert_eq!(query.search_query, "test");
        assert_eq!(query.which, 0);
    }

    #[test]
    fn test_element_new() {
        let html = r#"<button id="submit">Submit</button>"#;
        let query = ElementSearchQuery {
            search_query: "submit".to_string(),
            search_kind: SearchKind::ID,
            target: None,
            which: 0,
            result_format: SearchResultFormat::Element,
        };

        let response = ResponseContent::new_test(html);

        let element = Element::new(html.to_string(), query, response);

        assert_eq!(element.has_attribute("id".to_string()), true);
        assert_eq!(
            element.get_attribute("id".to_string()),
            Some("submit".to_string())
        );
    }

    #[test]
    fn test_element_with_multiple_attributes() {
        let html = r#"<a href="http://example.com" target="_blank" rel="noopener">Link</a>"#;
        let element = create_test_element(html);

        assert_eq!(
            element.get_attribute("href".to_string()),
            Some("http://example.com".to_string())
        );
        assert_eq!(
            element.get_attribute("target".to_string()),
            Some("_blank".to_string())
        );
        assert_eq!(
            element.get_attribute("rel".to_string()),
            Some("noopener".to_string())
        );
    }

    #[test]
    fn test_element_serialization() {
        let query = ElementSearchQuery {
            search_query: "test".to_string(),
            search_kind: SearchKind::CSS,
            target: Some("shadow:2".to_string()),
            which: 1,
            result_format: SearchResultFormat::Text,
        };

        let json = serde_json::to_string(&query).unwrap();
        let deserialized: ElementSearchQuery = serde_json::from_str(&json).unwrap();

        assert_eq!(query.search_query, deserialized.search_query);
        assert_eq!(query.target, deserialized.target);
        assert_eq!(query.which, deserialized.which);
    }
}
