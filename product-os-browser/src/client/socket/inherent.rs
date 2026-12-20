impl SocketClient {
    #[allow(dead_code)] // retained for internal/source compatibility; launch paths use observer-aware construction.
    pub fn new(
        config: crate::config::Browser,
        proxy_config: Option<NetworkProxy>,
        _vpn_config: Option<VPN>,
        helpers: Arc<Mutex<Vec<Arc<dyn BrowserHelper>>>>,
    ) -> Self {
        Self::new_with_diagnostic_observer(config, proxy_config, _vpn_config, helpers, None)
    }

    pub fn new_with_diagnostic_observer(
        config: crate::config::Browser,
        proxy_config: Option<NetworkProxy>,
        _vpn_config: Option<VPN>,
        helpers: Arc<Mutex<Vec<Arc<dyn BrowserHelper>>>>,
        diagnostic_observer: Option<Arc<dyn crate::helper::BrowserNetworkObserver>>,
    ) -> Self {
        Self::new_with_local_file_registry(
            config,
            proxy_config,
            _vpn_config,
            helpers,
            diagnostic_observer,
            crate::local_file_registry::LocalFileRegistry::default(),
        )
    }

    pub(crate) fn new_with_local_file_registry(
        config: crate::config::Browser,
        proxy_config: Option<NetworkProxy>,
        _vpn_config: Option<VPN>,
        helpers: Arc<Mutex<Vec<Arc<dyn BrowserHelper>>>>,
        diagnostic_observer: Option<Arc<dyn crate::helper::BrowserNetworkObserver>>,
        local_file_registry: crate::local_file_registry::LocalFileRegistry,
    ) -> Self {
        Self::new_with_local_file_registry_and_log_trace(
            config,
            proxy_config,
            _vpn_config,
            helpers,
            diagnostic_observer,
            local_file_registry,
            LogTrace::noop(),
        )
    }

    pub(crate) fn new_with_local_file_registry_and_log_trace(
        config: crate::config::Browser,
        proxy_config: Option<NetworkProxy>,
        _vpn_config: Option<VPN>,
        helpers: Arc<Mutex<Vec<Arc<dyn BrowserHelper>>>>,
        diagnostic_observer: Option<Arc<dyn crate::helper::BrowserNetworkObserver>>,
        local_file_registry: crate::local_file_registry::LocalFileRegistry,
        log_trace: LogTrace,
    ) -> Self {
        Self {
            client_id: RandomGenerator::get_random_alphanumeric_one_time(10, &mut None::<RNG>),
            socket_server: None,

            windows: Arc::new(Mutex::new(vec![])),
            active_window: Arc::new(Mutex::new(None)),

            config,

            proxy_config,

            browser_status: Arc::new(Mutex::new(BrowserClientStatus::default())),
            window_statuses: Arc::new(Mutex::new(BTreeMap::new())),
            last_request: Arc::new(Mutex::new(BTreeMap::new())),
            cached_content: Arc::new(Mutex::new(BTreeMap::new())),

            engine: None,
            helpers: helpers.to_owned(),
            diagnostic_observer,
            automation_ws_port: None,
            local_file_registry,
            log_trace,
        }
    }

    /// Automation WebSocket listener port for this client, when [`init_client`] succeeded.
    #[allow(dead_code)]
    pub fn automation_ws_port(&self) -> Option<u16> {
        self.automation_ws_port
    }

    async fn generate_socket_connector(
        &mut self,
    ) -> Result<(Arc<SocketConnectionServer>, Arc<BrowserEngine>), ProductOSError> {
        let socket_server = match self.generate_instance().await {
            Ok(_) => {
                let socket_server = Arc::new(
                    SocketConnectionServer::new_with_diagnostic_observer_and_log_trace(
                        self.config.socket_identifier.to_owned(),
                        self.config.is_script_masking_enabled(),
                        self.client_id.clone(),
                        self.diagnostic_observer.clone(),
                        self.log_trace.clone(),
                    ),
                );
                self.socket_server = Some(socket_server.clone());

                socket_server
            }
            Err(e) => {
                return Err(ProductOSError::GenericError(format!(
                    "Failed to start server: {:?}",
                    format!("{}", e)
                )))
            }
        };

        match self.engine.to_owned() {
            Some(engine) => Ok((socket_server, engine)),
            None => Err(ProductOSError::GenericError(String::from(
                "Engine not initialized",
            ))),
        }
    }

    /** Search features */
    async fn search(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        result_format: SearchResultFormat,
    ) -> Result<ResultFormat, ProductOSError> {
        match self
            .search_all(window, search.to_owned(), search_kind, result_format)
            .await
        {
            Ok(results) => {
                match results.get(which as usize) {
                    Some(result) => Ok(result.clone()),
                    None => {
                        Err(ProductOSError::GenericError(String::from(
                            "Index is invalid",
                        )))
                    }
                }
            }
            Err(e) => Err(e),
        }
    }

    async fn search_all(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        match search_kind {
            SearchKind::XPath => self.search_xpath(window, search, result_format).await,
            SearchKind::CSS => self.search_selector(window, search, result_format).await,
            SearchKind::ID => self.search_id(window, search, result_format).await,
            SearchKind::Name => self.search_name(window, search, result_format).await,
            SearchKind::Variable => self.search_variable(window, search, result_format).await,
            SearchKind::Header => self.search_header(window, search, result_format).await,
            SearchKind::Location => {
                self.search_location_as_string(window, search, result_format)
                    .await
            }
            SearchKind::None => Ok(Vec::new()),
        }
    }

    /**
     * Method to obtain the elements from a search query in XPath syntax
     *
     * @param query
     * @return
     */
    async fn search_xpath(
        &self,
        window: &WindowSelect,
        query: String,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        self.underlying_search(window, query, SearchKind::XPath, result_format)
            .await
    }

    /**
     * Method to obtain the elements from a search query in CSS selector syntax
     *
     * @param selector
     * @return
     */
    async fn search_selector(
        &self,
        window: &WindowSelect,
        selector: String,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        self.underlying_search(window, selector, SearchKind::CSS, result_format)
            .await
    }

    /**
     * Method to obtain the element from a search query by ID
     *
     * @param selector
     * @return
     */
    async fn search_id(
        &self,
        window: &WindowSelect,
        id: String,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        self.underlying_search(window, id, SearchKind::ID, result_format)
            .await
    }

    /**
     * Method to obtain the element from a search query by name
     *
     * @param selector
     * @return
     */
    async fn search_name(
        &self,
        window: &WindowSelect,
        name: String,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        self.underlying_search(window, name, SearchKind::Name, result_format)
            .await
    }

    /**
     * Method to obtain value from a search query by variable name
     *
     * @param selector
     * @return
     */
    async fn search_variable(
        &self,
        window: &WindowSelect,
        variable_name: String,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        self.underlying_search(window, variable_name, SearchKind::Variable, result_format)
            .await
    }

    /**
     * Method to obtain value from a search query by header name
     *
     * @param selector
     * @return
     */
    async fn search_header(
        &self,
        window: &WindowSelect,
        header_name: String,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        self.underlying_search(window, header_name, SearchKind::Header, result_format)
            .await
    }

    async fn search_location_as_string(
        &self,
        window: &WindowSelect,
        position: String,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        self.underlying_search(window, position, SearchKind::Location, result_format)
            .await
    }

    async fn underlying_search(
        &self,
        window: &WindowSelect,
        query: String,
        kind: SearchKind,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        let (target, search_query_str) = crate::client::scope::parse_scoped_query(query);

        let search_query = ElementSearchQuery {
            search_query: search_query_str,
            target,
            search_kind: kind,
            which: -1,
            result_format: result_format.to_owned(),
        };

        match serde_json::value::to_value(search_query.to_owned()) {
            Ok(search_query_json) => {
                match self
                    .send_message_to_window_socket_and_get_result(
                        window,
                        "search",
                        "server_action",
                        search_query_json,
                        "application/json",
                        None,
                        None,
                        "search_result",
                    )
                    .await
                {
                    Ok(result) => {
                        let current_content = match self.get_cached_content_arc(window) {
                            Ok(p) => p,
                            Err(e) => return Err(e),
                        };

                        let mut result_list = vec![];

                        match result.data {
                            Value::Array(elements) => {
                                for el in elements {
                                    match result_format {
                                        SearchResultFormat::Element => match el {
                                            Value::String(element_string) => {
                                                result_list.push(ResultFormat::Element(
                                                    Element::new(
                                                        element_string,
                                                        search_query.to_owned(),
                                                        Arc::new(Mutex::new(
                                                            (*current_content).clone(),
                                                        )),
                                                    ),
                                                ));
                                            }
                                            _ => {
                                                return Err(ProductOSError::GenericError(
                                                    String::from("Invalid element result"),
                                                ))
                                            }
                                        },
                                        SearchResultFormat::Location => match el {
                                            Value::Object(map) => {
                                                let x = match map.get("x") {
                                                        None => return Err(ProductOSError::GenericError(String::from("Missing x position"))),
                                                        Some(x) => {
                                                            match x {
                                                                Value::String(s) => match f64::from_str(s.as_str()) {
                                                                    Ok(u) => u,
                                                                    Err(e) => return Err(ProductOSError::GenericError(format!("Convert from string failure for x position: {:?}", e))),
                                                                },
                                                                Value::Number(n) => {
                                                                    match n.as_f64() {
                                                                        None => return Err(ProductOSError::GenericError(String::from("Convert from number failure for x position"))),
                                                                        Some(f) => f
                                                                    }
                                                                }
                                                                _ => return Err(ProductOSError::GenericError(String::from("Invalid type for x position"))),
                                                            }
                                                        }
                                                    };

                                                let y = match map.get("y") {
                                                        None => return Err(ProductOSError::GenericError(String::from("Missing y position"))),
                                                        Some(x) => {
                                                            match x {
                                                                Value::String(s) => match f64::from_str(s.as_str()) {
                                                                    Ok(u) => u,
                                                                    Err(e) => return Err(ProductOSError::GenericError(format!("Convert from string failure for x position: {:?}", e))),
                                                                },
                                                                Value::Number(n) => {
                                                                    match n.as_f64() {
                                                                        None => return Err(ProductOSError::GenericError(String::from("Convert from number failure for x position"))),
                                                                        Some(f) => f
                                                                    }
                                                                }
                                                                _ => return Err(ProductOSError::GenericError(String::from("Invalid type for x position"))),
                                                            }
                                                        }
                                                    };

                                                result_list.push(ResultFormat::Location(x, y));
                                            }
                                            _ => {
                                                return Err(ProductOSError::GenericError(
                                                    String::from("Invalid element result"),
                                                ))
                                            }
                                        },
                                        SearchResultFormat::Object | SearchResultFormat::Raw => {
                                            match &el {
                                                Value::Object(_) => {
                                                    result_list.push(ResultFormat::Object(el));
                                                }
                                                _ => {
                                                    return Err(ProductOSError::GenericError(
                                                        String::from("Invalid element result"),
                                                    ))
                                                }
                                            }
                                        }
                                        SearchResultFormat::Text | SearchResultFormat::Value => {
                                            match el {
                                                Value::String(element_string) => {
                                                    result_list.push(ResultFormat::Element(
                                                        Element::new(
                                                            element_string,
                                                            search_query.to_owned(),
                                                            Arc::new(Mutex::new(
                                                                (*current_content).clone(),
                                                            )),
                                                        ),
                                                    ));
                                                }
                                                _ => {
                                                    return Err(ProductOSError::GenericError(
                                                        String::from("Invalid element result"),
                                                    ))
                                                }
                                            }
                                        }
                                        #[allow(unreachable_patterns)]
                                        _ => {
                                            return Err(ProductOSError::GenericError(String::from(
                                                "Invalid element kind",
                                            )))
                                        }
                                    }
                                }
                            }
                            Value::String(element_string) => match result_format {
                                SearchResultFormat::Element
                                | SearchResultFormat::Text
                                | SearchResultFormat::Value => {
                                    result_list.push(ResultFormat::Element(Element::new(
                                        element_string,
                                        search_query.to_owned(),
                                        Arc::new(Mutex::new((*current_content).clone())),
                                    )));
                                }
                                _ => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "Invalid element kind",
                                    )))
                                }
                            },
                            Value::Object(map) => match result_format {
                                SearchResultFormat::Location => {
                                    let x = match map.get("x") {
                                            None => return Err(ProductOSError::GenericError(String::from("Missing x position"))),
                                            Some(x) => {
                                                match x {
                                                    Value::String(s) => match f64::from_str(s.as_str()) {
                                                        Ok(u) => u,
                                                        Err(e) => return Err(ProductOSError::GenericError(format!("Convert from string failure for x position: {:?}", e))),
                                                    },
                                                    Value::Number(n) => {
                                                        match n.as_f64() {
                                                            None => return Err(ProductOSError::GenericError(String::from("Convert from number failure for x position"))),
                                                            Some(f) => f
                                                        }
                                                    }
                                                    _ => return Err(ProductOSError::GenericError(String::from("Invalid type for x position"))),
                                                }
                                            }
                                        };

                                    let y = match map.get("y") {
                                            None => return Err(ProductOSError::GenericError(String::from("Missing y position"))),
                                            Some(x) => {
                                                match x {
                                                    Value::String(s) => match f64::from_str(s.as_str()) {
                                                        Ok(u) => u,
                                                        Err(e) => return Err(ProductOSError::GenericError(format!("Convert from string failure for x position: {:?}", e))),
                                                    },
                                                    Value::Number(n) => {
                                                        match n.as_f64() {
                                                            None => return Err(ProductOSError::GenericError(String::from("Convert from number failure for x position"))),
                                                            Some(f) => f
                                                        }
                                                    }
                                                    _ => return Err(ProductOSError::GenericError(String::from("Invalid type for x position"))),
                                                }
                                            }
                                        };

                                    result_list.push(ResultFormat::Location(x, y));
                                }
                                SearchResultFormat::Object => {
                                    result_list.push(ResultFormat::Object(Value::Object(map)));
                                }
                                SearchResultFormat::Raw => {
                                    result_list.push(ResultFormat::Raw(Value::Object(map)));
                                }
                                _ => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "Invalid element kind",
                                    )))
                                }
                            },
                            value => match result_format {
                                SearchResultFormat::Object => {
                                    result_list.push(ResultFormat::Object(value));
                                }
                                SearchResultFormat::Raw => {
                                    result_list.push(ResultFormat::Raw(value));
                                }
                                _ => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "Invalid search list result",
                                    )))
                                }
                            },
                        };

                        Ok(result_list)
                    }
                    Err(e) => Err(e),
                }
            }
            Err(e) => Err(ProductOSError::GenericError(format!("{}", e))),
        }
    }

    fn set_current_cached_content(
        &self,
        window: &WindowSelect,
        current_content: Arc<ResponseContent>,
    ) -> Result<(), ProductOSError> {
        match self.get_window_id(window) {
            Err(e) => Err(e),
            Ok(w) => match self.cached_content.try_lock_for(Duration::new(10, 0)) {
                None => Err(ProductOSError::GenericError(format!(
                    "Unable to get lock for cached current_contents: {:?}",
                    w
                ))),
                Some(mut cached_contents) => {
                    cached_contents.insert(w.to_owned(), CachedContent::from_arc(current_content));
                    Ok(())
                }
            },
        }
    }

    fn get_cached_content_arc(
        &self,
        window: &WindowSelect,
    ) -> Result<Arc<ResponseContent>, ProductOSError> {
        match self.get_window_id(window) {
            Err(e) => Err(e),
            Ok(w) => match self.cached_content.try_lock_for(Duration::new(10, 0)) {
                None => Err(ProductOSError::GenericError(format!(
                    "Unable to get cached current_content lock: {:?}",
                    w
                ))),
                Some(cached_contents) => match cached_contents.get(w.as_str()) {
                    None => Err(ProductOSError::GenericError(format!(
                        "No cached current_content exists for window: {:?}",
                        w
                    ))),
                    Some(c) => c.get_content().ok_or_else(|| {
                        ProductOSError::GenericError(format!(
                            "No current_content cached for window: {:?}",
                            w
                        ))
                    }),
                },
            },
        }
    }

    fn get_position_data(result: serde_json::Map<String, Value>) -> BoundingBoxPosition {
        let top = match result.get("top") {
            None => 0.0,
            Some(v) => match v {
                Value::Number(n) => n.as_f64().unwrap_or(0.0),
                _ => 0.0,
            },
        };

        let bottom = match result.get("bottom") {
            None => 0.0,
            Some(v) => match v {
                Value::Number(n) => n.as_f64().unwrap_or(0.0),
                _ => 0.0,
            },
        };

        let left = match result.get("left") {
            None => 0.0,
            Some(v) => match v {
                Value::Number(n) => n.as_f64().unwrap_or(0.0),
                _ => 0.0,
            },
        };

        let right = match result.get("right") {
            None => 0.0,
            Some(v) => match v {
                Value::Number(n) => n.as_f64().unwrap_or(0.0),
                _ => 0.0,
            },
        };

        let width = match result.get("width") {
            None => 0.0,
            Some(v) => match v {
                Value::Number(n) => n.as_f64().unwrap_or(0.0),
                _ => 0.0,
            },
        };

        let height = match result.get("height") {
            None => 0.0,
            Some(v) => match v {
                Value::Number(n) => n.as_f64().unwrap_or(0.0),
                _ => 0.0,
            },
        };

        let x = match result.get("x") {
            None => 0.0,
            Some(v) => match v {
                Value::Number(n) => n.as_f64().unwrap_or(0.0),
                _ => 0.0,
            },
        };

        let y = match result.get("y") {
            None => 0.0,
            Some(v) => match v {
                Value::Number(n) => n.as_f64().unwrap_or(0.0),
                _ => 0.0,
            },
        };

        BoundingBoxPosition {
            _top: top,
            _bottom: bottom,
            _left: left,
            _right: right,
            _width: width,
            _height: height,
            x,
            y,
        }
    }

    async fn websocket_status() -> String {
        String::from("Websocket service running")
    }

    async fn send_message_to_window_socket_and_get_result(
        &self,
        window: &WindowSelect,
        instruction_type: &str,
        instruction_kind: &str,
        data: Value,
        content_type: &str,
        related_identifier: Option<String>,
        next_identifier: Option<String>,
        _result_type: &str,
    ) -> Result<SocketPayload, ProductOSError> {
        const MAX_ATTEMPTS: usize = 15;
        let mut operation = crate::events::SocketOperation::new(
            &self.log_trace,
            instruction_type,
            MAX_ATTEMPTS as u64,
        );
        if let Ok(window_id) = self.get_window_id(window) {
            if let Some(helpers) = self.helpers.try_lock_for(Duration::from_secs(2)) {
                for helper in helpers.iter() {
                    helper.refresh_navigation_owner(window_id.as_str());
                }
            }
        }
        let mut last_error =
            ProductOSError::GenericError(String::from("window_socket disconnected"));

        for attempt in 1..=MAX_ATTEMPTS {
            operation.attempt();
            match self
                .send_message_to_window_socket_and_get_result_once(
                    window,
                    instruction_type,
                    instruction_kind,
                    data.clone(),
                    content_type,
                    related_identifier.clone(),
                    next_identifier.clone(),
                    _result_type,
                )
                .await
            {
                Ok(result) => {
                    operation.finish("response_received");
                    return Ok(result);
                }
                Err(error) if Self::is_navigation_recoverable(&error) && attempt < MAX_ATTEMPTS => {
                    logging::log_operation_retry(
                        &self.log_trace,
                        instruction_type,
                        u32::try_from(attempt).unwrap_or(1),
                        u32::try_from(MAX_ATTEMPTS).unwrap_or(10),
                        SocketConnectionServer::transient_websocket_reason(&error)
                            .unwrap_or("transport_unavailable"),
                    );
                    last_error = error;
                    let wait_secs = 15u64.saturating_add(u64::try_from(attempt * 3).unwrap_or(0));
                    operation.stage("recovery_wait");
                    if !self
                        .wait_for_window_socket(window, Duration::from_secs(wait_secs))
                        .await
                    {
                        operation.finish("recovery_wait_expired");
                        break;
                    }
                    let backoff_ms = (100u64 * u64::try_from(attempt).unwrap_or(1)).min(1000);
                    operation.stage("backoff");
                    tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                }
                Err(error) => {
                    operation.finish(if Self::is_navigation_recoverable(&error) {
                        "attempts_exhausted"
                    } else {
                        "non_retryable_error"
                    });
                    return Err(error);
                }
            }
        }
        Err(last_error)
    }

    fn is_navigation_recoverable(error: &ProductOSError) -> bool {
        SocketConnectionServer::is_transient_websocket_error(error)
    }

    fn session_recovered_during_operation() -> ProductOSError {
        ProductOSError::GenericError(String::from(
            "operation outcome unknown: automation session recovered while request was in flight; not retrying automatically to avoid duplicate actions. Inspect the current page before retrying.",
        ))
    }

    async fn send_message_to_window_socket_and_get_result_once(
        &self,
        window: &WindowSelect,
        instruction_type: &str,
        instruction_kind: &str,
        data: Value,
        content_type: &str,
        related_identifier: Option<String>,
        next_identifier: Option<String>,
        _result_type: &str,
    ) -> Result<SocketPayload, ProductOSError> {
        let poll_timeout_secs = ws_poll_timeout_secs(instruction_type);
        let operation_deadline = std::time::Instant::now() + Duration::from_secs(poll_timeout_secs);
        let trace_request = crate::socket_connection_server::browser_socket_diagnostics_enabled()
            && matches!(instruction_type, "page_snapshot" | "action");

        match self.get_window_id(window) {
            Err(e) => Err(e),
            Ok(window_string) => match &self.socket_server {
                None => {
                    Err(ProductOSError::GenericError(String::from(
                        "Failed to get socket server",
                    )))
                }
                Some(socket_server) => {
                    // Capture the generation before enqueueing. Sampling after send races a
                    // fast cross-origin navigation: the replacement socket could register
                    // before this read, making an old-document request look current forever.
                    let generation_at_send =
                        socket_server.get_session_generation(window_string.as_str());
                    if trace_request {
                    }
                    match socket_server
                        .send_message_to_window_socket(
                            window_string.to_owned(),
                            instruction_type,
                            instruction_kind,
                            data,
                            content_type,
                            related_identifier,
                            next_identifier,
                        )
                        .await
                    {
                        Ok(identifier) => {
                            if trace_request {
                            }
                            while std::time::Instant::now() < operation_deadline {
                                let event = socket_server
                                    .wait_for_message_or_window_event(
                                        identifier.as_str(),
                                        window_string.as_str(),
                                        generation_at_send,
                                        operation_deadline,
                                    )
                                    .await;
                                match event {
                                    Ok(crate::socket_connection_server::WindowWaitEvent::Message(result)) => {
                                        if trace_request {
                                        }
                                        match result.instruction_type.as_str() {
                                            "search" => {
                                                let data: ElementSearchQuery =
                                                    serde_json::from_value(result.data.to_owned())
                                                        .map_err(|e| ProductOSError::GenericError(e.to_string()))?;
                                                if data.search_kind != SearchKind::Header {
                                                    return Err(ProductOSError::GenericError(String::from(
                                                        "Problem with query - danger of infinite recursion",
                                                    )));
                                                }
                                                let cached_content = self.get_cached_content_arc(window)?;
                                                let uri = cached_content.get_request_url();
                                                let result_list = socket_server
                                                    .get_header(uri.as_str(), data.search_query.as_str())
                                                    .into_iter()
                                                    .map(Value::String)
                                                    .collect();
                                                socket_server
                                                    .send_message_to_window_socket(
                                                        window_string.to_owned(),
                                                        "search_result",
                                                        "server_result",
                                                        Value::Array(result_list),
                                                        "application/json",
                                                        Some(result.instruction_identifier),
                                                        result.next_identifier,
                                                    )
                                                    .await?;
                                                continue;
                                            }
                                            "error" => {
                                                return Err(ProductOSError::GenericError(format!(
                                                    "Error encountered on client side: {:?}",
                                                    result
                                                )));
                                            }
                                            _ => return Ok(result),
                                        }
                                    }
                                    Ok(crate::socket_connection_server::WindowWaitEvent::SessionChanged) => {
                                        if trace_request {
                                    }
                                    if instruction_retries_after_session_recovery(instruction_type)
                                    {
                                        return Err(ProductOSError::Io(
                                            "automation session recovered; retry operation".into(),
                                        ));
                                    }
                                    if instruction_type == "screenshot" {
                                        return Err(ProductOSError::GenericError(
                                            "screenshot capture invalidated by automation session change".into(),
                                        ));
                                    }
                                    return Err(Self::session_recovered_during_operation());
                                    }
                                    Ok(crate::socket_connection_server::WindowWaitEvent::Disconnected) => {
                                    if crate::socket_connection_server::browser_socket_diagnostics_enabled()
                                        && instruction_type == "page_snapshot"
                                    {
                                    }
                                    if instruction_type == "screenshot" {
                                        return Err(ProductOSError::GenericError(
                                            "screenshot capture invalidated by automation disconnect".into(),
                                        ));
                                    }
                                    let remaining = operation_deadline
                                        .saturating_duration_since(std::time::Instant::now());
                                    if remaining.is_zero() {
                                    return Err(Self::session_recovered_during_operation());
                                    }
                                    let wait_budget = remaining.min(Duration::from_secs(45));
                                    if socket_server
                                        .wait_for_session_ready(window_string.as_str(), wait_budget)
                                        .await
                                    {
                                        if instruction_retries_after_session_recovery(
                                            instruction_type,
                                        ) {
                                            return Err(ProductOSError::Io(
                                                "automation session recovered; retry operation".into(),
                                            ));
                                        } else {
                                            return Err(Self::session_recovered_during_operation());
                                        }
                                    }
                                    continue;
                                }
                                    Err(_) => {
                                        if trace_request {
                                        }
                                        break
                                    },
                                }
                            }

                            Err(Self::session_recovered_during_operation())
                        }
                        Err(e) => Err(e),
                    }
                }
            },
        }
    }

    async fn send_message_to_window_socket(
        &self,
        window: &WindowSelect,
        instruction_type: &str,
        instruction_kind: &str,
        data: Value,
        content_type: &str,
        related_identifier: Option<String>,
        next_identifier: Option<String>,
    ) -> Result<(), ProductOSError> {
        match self.get_window_id(window) {
            Err(e) => Err(e),
            Ok(window_string) => match &self.socket_server {
                None => {
                    Err(ProductOSError::GenericError(String::from(
                        "Failed to get socket server",
                    )))
                }
                Some(socket_server) => {
                    match socket_server
                        .send_message_to_window_socket(
                            window_string.to_owned(),
                            instruction_type,
                            instruction_kind,
                            data,
                            content_type,
                            related_identifier,
                            next_identifier,
                        )
                        .await
                    {
                        Ok(_) => Ok(()),
                        Err(e) => Err(e),
                    }
                }
            },
        }
    }

    fn remove_status(&self, window: &WindowSelect) -> Result<(), ProductOSError> {
        match self.get_window_id(window) {
            Ok(window) => match self.window_statuses.try_lock_for(Duration::new(10, 0)) {
                None => Err(ProductOSError::GenericError(format!(
                    "Unable to get lock for status: {:?}",
                    window
                ))),
                Some(mut statuses) => {
                    statuses.remove(window.as_str());
                    Ok(())
                }
            },
            Err(e) => Err(e),
        }
    }

    async fn eval_script_for_result_internal(
        &self,
        window: &WindowSelect,
        script: String,
        args: Vec<serde_json::Value>,
    ) -> Result<serde_json::Value, ProductOSError> {
        let script = self.mask_automation_script_via_helpers(script);
        let mut action_map = serde_json::Map::new();
        action_map.insert("script".to_string(), serde_json::Value::String(script));
        action_map.insert("args".to_string(), serde_json::Value::Array(args));
        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "eval_result",
                "server_action",
                serde_json::Value::Object(action_map),
                "application/json",
                None,
                None,
                "eval_result",
            )
            .await
        {
            Ok(payload) => match payload.instruction_type.as_str() {
                "eval_result" => Ok(payload.data),
                "error" => Err(ProductOSError::GenericError(format!(
                    "eval_result failed: {:?}",
                    payload.data
                ))),
                other => Err(ProductOSError::GenericError(format!(
                    "unexpected eval_result response: {other}"
                ))),
            },
            Err(e) => Err(e),
        }
    }

    async fn page_snapshot_for_result_internal(
        &self,
        window: &WindowSelect,
        options: serde_json::Value,
    ) -> Result<serde_json::Value, ProductOSError> {
        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "page_snapshot",
                "server_action",
                options,
                "application/json",
                None,
                None,
                "page_snapshot",
            )
            .await
        {
            Ok(payload) => match payload.instruction_type.as_str() {
                "page_snapshot" => Ok(payload.data),
                "error" => Err(ProductOSError::GenericError(format!(
                    "page_snapshot failed: {:?}",
                    payload.data
                ))),
                other => Err(ProductOSError::GenericError(format!(
                    "unexpected page_snapshot response: {other}"
                ))),
            },
            Err(e) => Err(e),
        }
    }

    async fn run_script_no_result(
        &self,
        window: &WindowSelect,
        script: String,
    ) -> Result<(), ProductOSError> {
        let script = self.mask_automation_script_via_helpers(script);
        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "action",
                "server_action",
                serde_json::Value::String(script),
                "text/plain",
                None,
                None,
                "action_done",
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        }
    }

    async fn capture_screenshot_ws(
        &self,
        window: &WindowSelect,
        mode: crate::screenshot::ScreenshotMode,
        search: String,
        search_kind: SearchKind,
        which: i8,
        slice_opts: Option<(bool, bool, u64)>,
    ) -> Result<crate::screenshot::ScreenshotCapture, ProductOSError> {
        let is_slice = mode == crate::screenshot::ScreenshotMode::Full;
        let mut payload = serde_json::json!({
            "mode": mode.ws_mode_str(),
            "restore_native_canvas": self.config.screenshot_restore_native_canvas,
            "settle_ms": if is_slice {
                slice_opts.map(|(_, _, ms)| ms).unwrap_or(0)
            } else {
                300u64
            },
            "skip_image_settle": mode != crate::screenshot::ScreenshotMode::Element,
            "skip_page_settle": is_slice,
        });
        if mode == crate::screenshot::ScreenshotMode::Viewport {
            if let Some(map) = payload.as_object_mut() {
                // Keep the tab capture stream alive so the next remote-preview
                // refresh can draw its frame without starting getDisplayMedia again.
                map.insert("reuse_display_media".to_string(), Value::Bool(true));
                map.insert("keep_display_media".to_string(), Value::Bool(true));
            }
        }
        if let Some((reuse, keep, _)) = slice_opts {
            if let Some(map) = payload.as_object_mut() {
                map.insert("reuse_display_media".to_string(), Value::Bool(reuse));
                map.insert("keep_display_media".to_string(), Value::Bool(keep));
            }
        }
        if mode == crate::screenshot::ScreenshotMode::Element {
            if let Some(map) = payload.as_object_mut() {
                map.insert("search".to_string(), Value::String(search));
                map.insert(
                    "search_kind".to_string(),
                    Value::String(search_kind.to_string().to_lowercase()),
                );
                map.insert("which".to_string(), Value::Number(which.into()));
            }
        }
        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "screenshot",
                "server_action",
                payload,
                "application/json",
                None,
                None,
                "screenshot_result",
            )
            .await
        {
            Ok(result) => match result.instruction_type.as_str() {
                "screenshot_result" => crate::screenshot::parse_screenshot_payload(&result.data),
                "error" => Err(ProductOSError::GenericError(format!(
                    "screenshot failed: {:?}",
                    result.data
                ))),
                other => Err(ProductOSError::GenericError(format!(
                    "unexpected screenshot response: {other}"
                ))),
            },
            Err(e) => Err(e),
        }
    }

    async fn screenshot_scroll_metrics(
        &self,
        window: &WindowSelect,
    ) -> Result<serde_json::Value, ProductOSError> {
        let payload = serde_json::json!({ "mode": "scroll_metrics" });
        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "screenshot",
                "server_action",
                payload,
                "application/json",
                None,
                None,
                "screenshot_result",
            )
            .await
        {
            Ok(result) => match result.instruction_type.as_str() {
                "screenshot_result" => result.data.get("metrics").cloned().ok_or_else(|| {
                    ProductOSError::GenericError(
                        "scroll_metrics screenshot_result missing metrics".into(),
                    )
                }),
                "error" => Err(ProductOSError::GenericError(format!(
                    "scroll_metrics failed: {:?}",
                    result.data
                ))),
                other => Err(ProductOSError::GenericError(format!(
                    "unexpected scroll_metrics response: {other}"
                ))),
            },
            Err(e) => Err(e),
        }
    }

    async fn capture_screenshot_full(
        &self,
        window: &WindowSelect,
    ) -> Result<crate::screenshot::ScreenshotCapture, ProductOSError> {
        let metrics = self.screenshot_scroll_metrics(window).await?;

        let scroll_height_raw = metrics
            .get("scrollHeight")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        let client_height = metrics
            .get("clientHeight")
            .and_then(|v| v.as_u64())
            .unwrap_or(800)
            .max(1) as u32;
        let original_scroll = metrics
            .get("scrollTop")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let scroll_root = metrics
            .get("scrollRoot")
            .and_then(|v| v.as_str())
            .unwrap_or("window")
            .to_string();

        let max_height = self.config.screenshot_max_document_height;
        let scroll_height = scroll_height_raw.min(max_height);
        let overlap = self
            .config
            .screenshot_chunk_overlap_px
            .min(client_height.saturating_sub(1));
        let step = client_height.saturating_sub(overlap).max(1);
        let settle_ms = self.config.screenshot_slice_settle_ms;
        let max_chunks = self.config.screenshot_max_chunks;

        let mut warnings: Vec<String> = Vec::new();
        if scroll_height_raw > max_height {
            warnings.push(format!(
                "full page height truncated: captured {scroll_height}px of {scroll_height_raw}px (max {max_height})"
            ));
        }
        if scroll_root != "window" {
            warnings.push(format!("full page scroll root: {scroll_root}"));
        }
        if scroll_height == 0 || scroll_height <= client_height {
            let capture = self
                .capture_screenshot_ws(
                    window,
                    crate::screenshot::ScreenshotMode::Viewport,
                    String::new(),
                    SearchKind::None,
                    0,
                    None,
                )
                .await?;
            return Ok(crate::screenshot::ScreenshotCapture {
                png: capture.png,
                width: capture.width,
                height: capture.height,
                mode: "full".to_string(),
                warnings: {
                    let mut w = warnings;
                    w.extend(capture.warnings);
                    w
                },
                capture_diagnostics: capture.capture_diagnostics,
                chunks: Vec::new(),
            });
        }

        let estimated_chunks = scroll_height
            .saturating_sub(client_height)
            .div_ceil(step)
            .saturating_add(1);
        let run_lazy_load = self.config.screenshot_lazy_load_pass && estimated_chunks > 2;

        if run_lazy_load {
            let mut lazy_y: u32 = 0;
            let mut lazy_height = scroll_height;
            while lazy_y < lazy_height {
                self.run_script_no_result(
                    window,
                    format!("window.___screenshotScrollTo({lazy_y})"),
                )
                .await?;
                tokio::time::sleep(Duration::from_millis(80)).await;
                if let Ok(updated) = self.screenshot_scroll_metrics(window).await {
                    let new_height = updated
                        .get("scrollHeight")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(lazy_height as u64) as u32;
                    lazy_height = new_height.min(max_height);
                }
                if lazy_y + client_height >= lazy_height {
                    break;
                }
                lazy_y = lazy_y.saturating_add(step);
            }
            self.run_script_no_result(window, "window.___screenshotScrollTo(0)".to_string())
                .await?;
            tokio::time::sleep(Duration::from_millis(settle_ms)).await;
        }

        let effective_scroll_height = if run_lazy_load {
            self.screenshot_scroll_metrics(window)
                .await
                .ok()
                .and_then(|m| m.get("scrollHeight").and_then(|v| v.as_u64()))
                .unwrap_or(scroll_height as u64) as u32
        } else {
            scroll_height
        }
        .min(max_height);

        let mut slice_pngs: Vec<Vec<u8>> = Vec::new();
        let mut slice_width: u32 = 0;
        let mut y: u32 = 0;
        let mut chunk_count: u32 = 0;
        let mut capture_diagnostics = None;

        while y < effective_scroll_height && chunk_count < max_chunks {
            self.run_script_no_result(window, format!("window.___screenshotScrollTo({y})"))
                .await?;
            tokio::time::sleep(Duration::from_millis(settle_ms)).await;
            let is_last = y + client_height >= effective_scroll_height;
            let reuse = chunk_count > 0;
            let keep = !is_last;
            let capture = match self
                .capture_screenshot_ws(
                    window,
                    crate::screenshot::ScreenshotMode::Full,
                    String::new(),
                    SearchKind::None,
                    0,
                    Some((reuse, keep, 0)),
                )
                .await
            {
                Ok(capture) => capture,
                Err(e) => {
                    let _ = self
                        .run_script_no_result(
                            window,
                            "window.___releaseDisplayMediaCapture && window.___releaseDisplayMediaCapture()"
                                .to_string(),
                        )
                        .await;
                    return Err(e);
                }
            };

            for w in capture.warnings {
                if !warnings.iter().any(|existing| existing == &w) {
                    warnings.push(w);
                }
            }
            capture_diagnostics = capture.capture_diagnostics;
            if slice_width == 0 {
                slice_width = capture.width;
            }
            slice_pngs.push(capture.png);
            chunk_count += 1;
            if is_last {
                break;
            }
            y = y.saturating_add(step);
        }

        let _ = self
            .run_script_no_result(
                window,
                "window.___releaseDisplayMediaCapture && window.___releaseDisplayMediaCapture()"
                    .to_string(),
            )
            .await;

        if chunk_count >= max_chunks && y + client_height < effective_scroll_height {
            warnings.push(format!(
                "full page truncated at {max_chunks} chunks (max screenshot_max_chunks)"
            ));
        }

        self.run_script_no_result(
            window,
            format!(
                "window.___screenshotScrollTo({})",
                original_scroll.round() as u32
            ),
        )
        .await?;

        if slice_pngs.is_empty() {
            return self
                .capture_screenshot_ws(
                    window,
                    crate::screenshot::ScreenshotMode::Viewport,
                    String::new(),
                    SearchKind::None,
                    0,
                    None,
                )
                .await
                .map(|capture| crate::screenshot::ScreenshotCapture {
                    png: capture.png,
                    width: capture.width,
                    height: capture.height,
                    mode: "full".to_string(),
                    warnings,
                    capture_diagnostics: capture.capture_diagnostics,
                    chunks: Vec::new(),
                });
        }

        if slice_pngs.len() == 1 {
            let png = slice_pngs[0].clone();
            return Ok(crate::screenshot::ScreenshotCapture {
                png,
                width: slice_width,
                height: slice_pngs
                    .first()
                    .and_then(|p| image::load_from_memory(p).ok())
                    .map(|img| img.height())
                    .unwrap_or(0),
                mode: "full".to_string(),
                warnings,
                capture_diagnostics,
                chunks: Vec::new(),
            });
        }

        let chunks: Vec<crate::screenshot::ScreenshotChunkCapture> = slice_pngs
            .into_iter()
            .map(|png| {
                let (width, height) = image::load_from_memory(&png)
                    .map(|img| (img.width(), img.height()))
                    .unwrap_or((slice_width, 0));
                crate::screenshot::ScreenshotChunkCapture { png, width, height }
            })
            .collect();

        Ok(crate::screenshot::ScreenshotCapture {
            png: Vec::new(),
            width: 0,
            height: 0,
            mode: "full".to_string(),
            warnings,
            capture_diagnostics,
            chunks,
        })
    }

    async fn download_content_inner(
        &self,
        window: &WindowSelect,
        request: Request,
        client_reference: Arc<dyn BrowserClient>,
        browser_window_id: String,
    ) -> Result<ResponseContent, ProductOSError> {
        match self.set_last_request(window, request.to_owned()) {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        let session_ready_before_nav = match (&self.socket_server, self.get_window_id(window)) {
            (Some(socket_server), Ok(window_id)) => {
                socket_server.is_session_ready(window_id.as_str())
            }
            _ => false,
        };

        if !session_ready_before_nav {
            let _active_window = self.gather_windows().await;
        } else {
        }

        match &self.socket_server {
            None => {
                let error = "No browser ready or available".to_string();
                Err(ProductOSError::GenericError(error))
            }
            Some(socket_server) => {
                logging::log_navigate_start(
                    &self.log_trace,
                    request.method.clone(),
                );
                let started = std::time::Instant::now();

                match request.method {
                    Method::GET => {
                        let mut request_url = request.url.to_owned();
                        append_window_id_query_if_allowed(
                            &mut request_url,
                            browser_window_id.as_str(),
                        );

                        let request_url_string = request_url.to_string();

                        if !request.headers.is_empty() {
                            match socket_server
                                .add_headers_on_url_match(request.url.as_str(), request.headers)
                            {
                                Ok(_) => {}
                                Err(e) => return Err(e),
                            }
                        }

                        let navigation_generation =
                            socket_server.get_session_generation(browser_window_id.as_str());

                        if session_ready_before_nav && !request.reload {
                            let current_url = match self.get_last_live_window_url(window) {
                                Some(url_str) => Url::parse(url_str.as_str()).ok(),
                                None => self.get_window_url(window).await.ok(),
                            };
                            if let Some(current) = current_url {
                                if urls_match_for_navigation(&request.url, &current) {
                                    match self
                                        .update_content(window, client_reference.to_owned())
                                        .await
                                    {
                                        Ok(content) => {
                                            logging::log_navigate_complete(
                                                &self.log_trace,
                                                started.elapsed().as_millis(),
                                            );
                                            return Ok(content);
                                        }
                                        Err(_e) => {
                                        }
                                    }
                                }
                            }
                        }
                        match self
                            .send_message_to_window_socket_and_get_result(
                                window,
                                "goto",
                                "server_action",
                                serde_json::Value::String(request_url_string.to_owned()),
                                "application/json",
                                None,
                                None,
                                "confirm_gone",
                            )
                            .await
                        {
                            Ok(_) => {
                                if let Ok(window_id) = self.get_window_id(window) {
                                    socket_server.invalidate_session_ready_if_generation(
                                        window_id.as_str(),
                                        navigation_generation,
                                    );
                                }

                                let _readiness_started = std::time::Instant::now();
                                if !self
                                    .wait_for_window_socket(window, Duration::from_secs(25))
                                    .await
                                {
                                    let detail = self
                                        .get_window_id(window)
                                        .map(|window_id| {
                                            socket_server
                                                .transport_unavailable_message(window_id.as_str())
                                        })
                                        .unwrap_or_else(|_| {
                                            "automation transport unavailable: window id missing"
                                                .into()
                                        });
                                    return Err(ProductOSError::GenericError(detail));
                                }
                                match self
                                    .update_content(window, client_reference.to_owned())
                                    .await
                                {
                                    Ok(_) => {
                                        let content = self
                                            .get_current_content(
                                                window,
                                                client_reference.to_owned(),
                                            )
                                            .await?;
                                        logging::log_navigate_complete(
                                            &self.log_trace,
                                            started.elapsed().as_millis(),
                                        );
                                        Ok(content)
                                    }
                                    Err(e) => Err(e),
                                }
                            }
                            Err(e) => Err(ProductOSError::GenericError(format!("{e}"))),
                        }
                    }
                    _ => Err(ProductOSError::GenericError(
                        "Method not supported".to_string(),
                    )),
                }
            }
        }
    }

    fn resolve_window_url_fallback(
        &self,
        window: &WindowSelect,
        _window_id: &str,
        error: ProductOSError,
    ) -> Result<Url, ProductOSError> {
        if let Some(url) = self.get_last_live_window_url(window) {
            return Url::parse(url.as_str())
                .map_err(|e| ProductOSError::GenericError(format!("{e}")));
        }
        Err(error)
    }

    fn merge_window_id(&self, id: &str) -> Result<(), ProductOSError> {
        if id.is_empty() {
            return Ok(());
        }
        match self.windows.try_lock_for(Duration::new(10, 0)) {
            None => Err(ProductOSError::GenericError(String::from(
                "Unable to lock windows for merge",
            ))),
            Some(mut windows) => {
                if !windows.iter().any(|w| w == id) {
                    windows.push(id.to_string());
                    let _ = self.set_window_status(
                        &WindowSelect::Id(id.to_string()),
                        BrowserWindowStatus::Idle,
                    );
                }
                Ok(())
            }
        }
    }

    fn mask_automation_script_via_helpers(&self, script: String) -> String {
        match self.helpers.try_lock_for(Duration::from_secs(10)) {
            None => script,
            Some(helpers) => {
                let mut masked = script;
                for helper in helpers.iter() {
                    masked = helper.mask_automation_script(masked.as_str());
                }
                masked
            }
        }
    }
}
