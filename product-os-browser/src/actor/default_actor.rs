use crate::action::{Action, ActionMemory};
use crate::actor::{Behaviour, BehaviourKind};
use crate::client::{BrowserWindowStatus, ResultFormat};
use crate::response::SearchResultFormat;
use crate::{Actor, ActorScript, Request, ResponseContent, SearchKind};
use async_trait::async_trait;
use product_os_request::Method;
use product_os_routing::{BeforeResult, RequestData};
use product_os_server::{HeaderMap, StatusCode};
use product_os_store::ProductOSKeyValueStore;
use product_os_utilities::ProductOSError;
use regex::Regex;
use std::collections::HashMap;
use std::sync::Arc;
use url::Url;
use uuid::{uuid, Uuid};

pub const DEFAULT_ACTOR_UUID: Uuid = uuid!("be1c8b0b-f72e-4a46-98fd-025f35e20c4c");

#[derive(Clone, Default)]
pub struct DefaultActor {
    identifier: String,
    #[allow(dead_code)]
    specification: ActorScript,
}

impl DefaultActor {
    pub fn new() -> Self {
        Self {
            identifier: Uuid::new_v4().to_string(),
            specification: ActorScript::default(),
        }
    }
    /**
     * Method for handling scrolling case where content is capable of infinite scrolling
     *
     * @param content
     * @param urlChain
     */
    pub async fn handle_scrolling(
        content: ResponseContent,
        config: crate::config::Browser,
        key_value_store: Arc<ProductOSKeyValueStore>,
    ) -> Result<(), ProductOSError> {
        let maximum_scrolls = config.max_scrolls;
        let window = content.get_window_selection();

        let _url = match content.get_response_url() {
            Ok(url) => url,
            Err(_) => Url::parse("http://nowhere").unwrap(),
        };

        let window_id = content.get_window_id();

        match content
            .get_client()
            .set_window_status(&window, BrowserWindowStatus::Scrolling)
        {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        let downloader_statistics_group = String::from("downloader_statistics");
        if let Ok(stats) =
            key_value_store.group_specific_get(window_id, downloader_statistics_group.as_str())
        {
            let mut statistics: serde_json::Map<String, serde_json::Value> =
                match serde_json::from_str(stats.as_str()) {
                    Ok(value) => value,
                    Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                };

            statistics.insert(
                "action".to_string(),
                serde_json::Value::String("scrolling".to_string()),
            );

            if key_value_store
                .group_specific_set(
                    window_id,
                    serde_json::to_string(&statistics).unwrap().as_str(),
                    downloader_statistics_group.as_str(),
                )
                .is_ok()
            {}
        }

        // Handle situations where content changes based on scrolling to the bottom
        let height_script = r###"return Math.max(document.documentElement.clientHeight, document.body.scrollHeight,
            document.documentElement.scrollHeight, document.body.offsetHeight, document.documentElement.offsetHeight)"###;
        let position_script = r###"return Math.max(document.body.scrollTop, window.contentYOffset, document.documentElement.scrollTop)"###;

        // let mut previous_position = current_position;
        let mut scrolls = 0;

        loop {
            // Establish baseline positions for scrolling
            let mut current_height = match content
                .execute_script_for_result(height_script.to_string(), vec![])
                .await
            {
                Ok(result) => match result {
                    serde_json::Value::Number(n) => n.as_f64().unwrap(),
                    _ => 1.0,
                },
                Err(_) => 1.0,
            };

            let previous_height = current_height;
            // previous_position = current_position;

            // Perform a scroll attempt
            if let Ok(_) = content
                .execute_script_for_current_content(
                    format!("window.scrollTo(0,{current_height})"),
                    vec![],
                )
                .await
            {}
            scrolls += 1;

            // Perform a wait to allow any ajax calls to take place
            content.wait_for_actions().await;

            // Determine position of browser following scroll attempt
            current_height = match content
                .execute_script_for_result(height_script.to_string(), vec![])
                .await
            {
                Ok(result) => match result {
                    serde_json::Value::Number(n) => n.as_f64().unwrap(),
                    _ => 1.0,
                },
                Err(_) => 1.0,
            };

            let current_position = match content
                .execute_script_for_result(position_script.to_string(), vec![])
                .await
            {
                Ok(result) => match result {
                    serde_json::Value::Number(n) => n.as_f64().unwrap(),
                    _ => 1.0,
                },
                Err(_) => 1.0,
            };
            // Where the content has provided new content, obtain the new content
            if scrolls >= 2 && current_position != 0.0 && current_position != current_height {
                ()
                // getLinkFollowRouter(urlChain) ! ProcessLinks(crawlMethod, urlChain, scrollCompressedXmlPage)
            }

            // Perform check to see if the content has provided new content based on adjusted height
            if !(previous_height < current_height && scrolls <= maximum_scrolls) {
                break;
            }
        }

        match content
            .get_client()
            .set_window_status(&window, BrowserWindowStatus::Idle)
        {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        Ok(())
    }

    /**
     * Method for handling button click case to access hidden Urls due to buttons being used
     *
     * @param content
     * @param urlChain
     */
    pub async fn handle_button_clicks(
        content: ResponseContent,
        config: crate::config::Browser,
        key_value_store: Arc<ProductOSKeyValueStore>,
    ) -> Result<(), ProductOSError> {
        let on_click_matcher = Regex::new(config.on_click_matcher.as_str()).unwrap();
        let window = content.get_window_selection();

        let maximum_click_attempts = config.max_click_attempts;
        let maximum_success_clicks = config.max_success_clicks;

        let url = match content.get_response_url() {
            Ok(url) => url,
            Err(_) => Url::parse("http://unknown").unwrap(),
        };

        let window_id = content.get_window_id();

        match content
            .get_client()
            .set_window_status(&window, BrowserWindowStatus::Clicking)
        {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        let downloader_statistics_group = String::from("downloader_statistics");
        if let Ok(stats) =
            key_value_store.group_specific_get(window_id, downloader_statistics_group.as_str())
        {
            let mut statistics: serde_json::Map<String, serde_json::Value> =
                match serde_json::from_str(stats.as_str()) {
                    Ok(value) => value,
                    Err(e) => return Err(ProductOSError::GenericError(e.to_string())),
                };

            statistics.insert(
                "action".to_string(),
                serde_json::Value::String("clicking".to_string()),
            );

            if key_value_store
                .group_specific_set(
                    window_id,
                    serde_json::to_string(&statistics).unwrap().as_str(),
                    downloader_statistics_group.as_str(),
                )
                .is_ok()
            {}
        }

        // Establish base data for handling clicks
        let mut clicks = 0;
        let mut button_links = vec![];
        let mut button_matchers = HashMap::new();

        // Prevent GETs while clicking buttons
        // client.disableGET

        let buttons = match content
            .search_all(
                config.button_x_path_search.clone(),
                SearchKind::XPath,
                SearchResultFormat::Element,
            )
            .await
        {
            Ok(b) => b,
            Err(_e) => {
                vec![]
            }
        };
        let _buttons_number = buttons.len();
        let original_response_url = match content.get_response_url() {
            Ok(url) => url,
            Err(_) => Url::parse("http://nowhere").unwrap(),
        };

        // Find all elements with button class and try clicking
        for button_counter in 0..buttons.len() {
            if button_counter < buttons.len() && button_counter < maximum_click_attempts {
                match buttons.get(button_counter) {
                    Some(result) => {
                        match result {
                            ResultFormat::Element(button) => {
                                let button = button.clone();

                                // Capture button element for manipulation ensuring the button list is refreshed in case of content changes
                                let button_raw_html_hash =
                                    product_os_security::create_string_hash_hex(
                                        button.raw_html().as_str(),
                                    );

                                // Case where button has onClick identifier contains window instruction
                                match button
                                    .get_attribute(config.identifiers.on_click_identifier.clone())
                                {
                                    Some(attribute) => {
                                        if attribute
                                            .contains(&config.identifiers.window_identifier.clone())
                                        {
                                            // Obtain Urls to follow in button
                                            let results =
                                                on_click_matcher.captures_iter(attribute.as_str());

                                            for result in results {
                                                let button_click_text = &result[1];

                                                match Url::parse(button_click_text) {
                                                    Ok(button_click_url) => {
                                                        if url != button_click_url {
                                                            button_links.push(button_click_url);
                                                        }
                                                    }
                                                    Err(_e) => {}
                                                }
                                            }
                                        }
                                    }
                                    None => {
                                        if maximum_success_clicks > 0
                                            && clicks <= maximum_success_clicks
                                        {
                                            if button_matchers
                                                .contains_key(button_raw_html_hash.as_str())
                                            {
                                                ()
                                            } else {
                                                // Perform click and capture resulting content and url
                                                if let Ok(_) = button
                                                    .click(Behaviour {
                                                        kind: BehaviourKind::Human,
                                                        typing_range: Default::default(),
                                                        waiting_range: Default::default(),
                                                    })
                                                    .await
                                                {
                                                    if let Ok(_) = content.update_content().await {
                                                        let button_url = match content
                                                            .get_response_url()
                                                        {
                                                            Ok(url) => url,
                                                            Err(_) => Url::parse("http://unknown")
                                                                .unwrap(),
                                                        };
                                                        // Obtain status code for the content following button click
                                                        let url_status_tracker_group =
                                                            String::from("url_status_tracker");
                                                        if let Ok(status_string) = key_value_store
                                                            .group_specific_get(
                                                                button_url.as_str(),
                                                                url_status_tracker_group.as_str(),
                                                            )
                                                        {
                                                            let status: u16 =
                                                                match serde_json::from_str(
                                                                    status_string.as_str(),
                                                                ) {
                                                                    Ok(s) => s,
                                                                    Err(_) => 0,
                                                                };

                                                            if (200..=399).contains(&status) {
                                                                // Perform actions for the downloaded content if it is indeed different
                                                                let same_host = button_url
                                                                    .host_str()
                                                                    .and_then(|bh| {
                                                                        original_response_url
                                                                            .host_str()
                                                                            .map(|oh| bh == oh)
                                                                    })
                                                                    .unwrap_or(false);
                                                                if !button_url.to_string().contains(
                                                                    &config
                                                                        .identifiers
                                                                        .anchor_reference
                                                                        .clone(),
                                                                ) && button_url != url
                                                                    && same_host
                                                                {
                                                                    // Add button url to chain, ensuring not longer than defined depth - not dealing with chains for now

                                                                    // Evaluate the new content and prepare for analysis
                                                                    // Classify content and follow links and increment click counter
                                                                    // getLinkFollowRouter(urlChain) ! ProcessLinks(crawlMethod, urlChain, scrollCompressedXmlPage)

                                                                    clicks += 1;
                                                                }
                                                            }

                                                            // Determine whether the content has changed its path or query string from the click action
                                                            if button_url != original_response_url {
                                                                // If content has changed path, go back and refresh
                                                                if let Ok(_) = content.back().await
                                                                {
                                                                }
                                                            } else {
                                                                button_matchers.insert(
                                                                    button_raw_html_hash,
                                                                    1,
                                                                );
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                // getLinkFollowRouter(urlChain) ! ProcessLinksList(crawlMethod, urlChain, buttonLinks.toList)

                                // client.enableGET
                            }
                            _ => {
                                return Err(ProductOSError::GenericError(
                                    "Button click handling not yet implemented".into(),
                                ));
                            }
                        }
                    }
                    None => {}
                }
            }
        }

        match content
            .get_client()
            .set_window_status(&window, BrowserWindowStatus::Idle)
        {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        Ok(())
    }
}

#[async_trait]
impl Actor for DefaultActor {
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
        _uri: &mut String,
        _method: &mut Method,
        _headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn act_on_http_response(
        &self,
        _status: &mut StatusCode,
        _headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
        _request_data: &RequestData,
    ) -> Result<(), ProductOSError> {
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
        DEFAULT_ACTOR_UUID
    }

    fn get_identifier(&self) -> String {
        self.identifier.to_string()
    }
}
