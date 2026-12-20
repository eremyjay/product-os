#[async_trait]

impl BrowserClient for SocketClient {
    fn page_transport_state(
        &self,
        window: &WindowSelect,
    ) -> Option<crate::client::PageTransportState> {
        let socket_server = self.socket_server.as_ref()?;
        let window_id = self.get_window_id(window).ok()?;
        Some(crate::client::PageTransportState {
            generation: socket_server.get_session_generation(&window_id),
            ready: socket_server.is_session_ready(&window_id),
        })
    }

    // --- Window lifecycle and registry ---
    fn get_windows(&self) -> Result<Vec<String>, ProductOSError> {
        match self.windows.try_lock_for(Duration::new(10, 0)) {
            None => Err(ProductOSError::GenericError(String::from(
                "Unable to get windows",
            ))),
            Some(w) => Ok(w.to_owned()),
        }
    }

    fn has_window(&self, window: &WindowSelect) -> Result<bool, ProductOSError> {
        match self.windows.try_lock_for(Duration::new(10, 0)) {
            None => Err(ProductOSError::GenericError(String::from(
                "Unable to get windows",
            ))),
            Some(w) => match window {
                WindowSelect::Visible => {
                    match self.active_window.try_lock_for(Duration::new(10, 0)) {
                        None => Err(ProductOSError::GenericError(format!(
                            "Unable to lock and get active window: {:?}",
                            window
                        ))),
                        Some(w) => match &*w {
                            None => Err(ProductOSError::GenericError(
                                "No active window defined when checking for has window".to_string(),
                            )),
                            Some(_w) => Ok(true),
                        },
                    }
                }
                WindowSelect::Id(id) => {
                    if w.contains(id) {
                        Ok(true)
                    } else {
                        Ok(false)
                    }
                }
                WindowSelect::Count(n) => {
                    if w.len() <= n.to_owned() as usize {
                        Ok(true)
                    } else {
                        Ok(false)
                    }
                }
            },
        }
    }

    fn get_client_id(&self) -> &str {
        self.client_id.as_str()
    }

    fn socket_origin(&self) -> Option<&str> {
        self.config.socket_identifier.as_deref()
    }

    fn socket_port(&self) -> Option<u16> {
        self.config.socket_port
    }

    fn bootstrap_host_alias(&self) -> Option<&str> {
        self.config.bootstrap_host_alias.as_deref()
    }

    fn get_window_id(&self, window: &WindowSelect) -> Result<String, ProductOSError> {
        match window {
            WindowSelect::Visible => match self.active_window.try_lock_for(Duration::new(10, 0)) {
                None => Err(ProductOSError::GenericError(format!(
                    "Unable to lock and get active window: {:?}",
                    window
                ))),
                Some(w) => match &*w {
                    None => Err(ProductOSError::GenericError(
                        "No active window defined".to_string(),
                    )),
                    Some(w) => Ok(w.to_owned()),
                },
            },
            WindowSelect::Id(w) => Ok(w.to_owned()),
            WindowSelect::Count(n) => match self.windows.try_lock_for(Duration::new(10, 0)) {
                None => Err(ProductOSError::GenericError(format!(
                    "Unable to lock and get window list: {:?}",
                    window
                ))),
                Some(ws) => match ws.get(*n as usize) {
                    None => Err(ProductOSError::GenericError(format!(
                        "No window defined with name: {:?}",
                        window
                    ))),
                    Some(w) => Ok(w.to_owned()),
                },
            },
        }
    }

    async fn generate_instance(&mut self) -> Result<(), ProductOSError> {
        if self.engine.is_none() {
            let agent = match self.helpers.try_lock_for(Duration::from_secs(10)) {
                None => {
                    return Err(ProductOSError::GenericError(String::from(
                        "Unable to get helpers",
                    )))
                }
                Some(helpers) => {
                    let mut agent = String::new();
                    for helper in helpers.iter() {
                        match helper.set_user_agent(self.config.browser_name.as_str()) {
                            Some(ag) => agent = ag,
                            None => agent = self.config.browser_name.to_owned(),
                        }
                    }

                    agent
                }
            };

            let engine = BrowserEngine::new(agent, &self.config, &self.proxy_config)?;
            self.engine = Some(Arc::new(engine));
        }

        Ok(())
    }

    async fn start_client(&self) -> Result<EngineProcess, ProductOSError> {
        match &self.engine {
            None => {
                crate::events::initialization_failed(
                    &self.log_trace,
                    "client",
                    "engine_setup",
                    "operation_failed",
                );
                Err(ProductOSError::GenericError(
                    "No engine available engine".to_string(),
                ))
            }
            Some(browser_engine) => {
                let _client_id = self.get_client_id();
                match self.browser_status.try_lock_for(Duration::from_secs(10)) {
                    None => {
                        crate::events::initialization_failed(
                            &self.log_trace,
                            "client",
                            "status_update",
                            "lock_timeout",
                        );
                        Err(ProductOSError::GenericError(String::from(
                            "Unable to get browser status to start client",
                        )))
                    }
                    Some(mut status) => {
                        *status = BrowserClientStatus::Started;

                        match browser_engine.start_with_log_trace(&self.log_trace).await {
                            Err(e) => {
                                logging::log_engine_start_failed(
                                    &self.log_trace,
                                    &self.config.kind,
                                );
                                Err(ProductOSError::GenericError(format!(
                                    "Unable to start engine: {:?}", e
                                )))
                            }
                            Ok(process) => {
                                crate::events::engine_started(&self.log_trace, &self.config.kind);
                                Ok(process)
                            }
                        }
                    }
                }
            }
        }
    }

    async fn stop_client(&self, process: EngineProcess) -> Result<(), ProductOSError> {
        if let Some(socket_server) = &self.socket_server {
            if let Some(windows) = self.windows.try_lock_for(Duration::from_secs(5)) {
                for window in windows.iter() {
                    socket_server.remove_window_socket(window);
                }
            }
        }

        match &self.engine {
            None => {
                crate::events::initialization_failed(
                    &self.log_trace,
                    "client",
                    "engine_setup",
                    "operation_failed",
                );
                Err(ProductOSError::GenericError(
                    "No engine available engine".to_string(),
                ))
            }
            Some(browser_engine) => {
                let _client_id = self.get_client_id();
                match browser_engine.stop_with_log_trace(process, &self.log_trace).await {
                    Err(e) => {
                        crate::events::engine_stop_failed(&self.log_trace, &self.config.kind);
                        Err(ProductOSError::GenericError(format!(
                            "Unable to stop engine: {:?}", e
                        )))
                    }
                    Ok(_) => {
                        match self.browser_status.try_lock_for(Duration::from_secs(10)) {
                            None => crate::events::initialization_failed(
                                &self.log_trace,
                                "client",
                                "status_update",
                                "lock_timeout",
                            ),
                            Some(mut status) => {
                                *status = BrowserClientStatus::Stopped;
                            }
                        }
                        logging::log_engine_stop(&self.log_trace, &self.config.kind);
                        Ok(())
                    }
                }
            }
        }
    }

    fn add_helper(&self, helper: Arc<dyn BrowserHelper>) {
        match self.helpers.try_lock_for(Duration::from_secs(10)) {
            None => crate::events::initialization_failed(
                &self.log_trace,
                "client",
                "helper_registration",
                "lock_timeout",
            ),
            Some(mut helpers) => helpers.push(helper.clone()),
        }
    }

    fn get_window_status(
        &self,
        window: &WindowSelect,
    ) -> Result<BrowserWindowStatus, ProductOSError> {
        match self.get_window_id(window) {
            Ok(window) => match self.window_statuses.try_lock_for(Duration::new(10, 0)) {
                None => Err(ProductOSError::GenericError(format!(
                    "Unable to get lock for status: {:?}",
                    window
                ))),
                Some(status) => match status.get(window.as_str()) {
                    None => {
                        Ok(BrowserWindowStatus::Idle)
                    }
                    Some(s) => Ok(s.to_owned()),
                },
            },
            Err(e) => Err(e),
        }
    }

    fn set_window_status(
        &self,
        window: &WindowSelect,
        status: BrowserWindowStatus,
    ) -> Result<(), ProductOSError> {
        match self.get_window_id(window) {
            Ok(window) => match self.window_statuses.try_lock_for(Duration::new(10, 0)) {
                None => Err(ProductOSError::GenericError(format!(
                    "Unable to get lock for status: {:?}",
                    window
                ))),
                Some(mut statuses) => {
                    statuses.insert(window, status);
                    Ok(())
                }
            },
            Err(e) => Err(e),
        }
    }

    fn get_last_request(&self, window: &WindowSelect) -> Result<Option<Request>, ProductOSError> {
        match self.get_window_id(window) {
            Ok(window) => match self.last_request.try_lock_for(Duration::new(10, 0)) {
                None => Err(ProductOSError::GenericError(format!(
                    "Unable to get lock for status: {:?}",
                    window
                ))),
                Some(requests) => match requests.get(window.as_str()) {
                    None => Ok(None),
                    Some(r) => Ok(r.last_request.to_owned()),
                },
            },
            Err(e) => Err(e),
        }
    }

    fn set_last_request(
        &self,
        window: &WindowSelect,
        last_request: Request,
    ) -> Result<(), ProductOSError> {
        match self.get_window_id(window) {
            Ok(window) => match self.last_request.try_lock_for(Duration::new(10, 0)) {
                None => Err(ProductOSError::GenericError(format!(
                    "Unable to get lock for status: {:?}",
                    window
                ))),
                Some(mut requests) => {
                    requests.insert(window, WindowLastRequest::new(last_request));
                    Ok(())
                }
            },
            Err(e) => Err(e),
        }
    }

    async fn init_client(&mut self) -> Result<(), ProductOSError> {
        match self.generate_socket_connector().await {
            Ok((s, _engine)) => {
                match self.helpers.try_lock_for(Duration::from_secs(10)) {
                    None => crate::events::initialization_failed(
                        &self.log_trace,
                        "client",
                        "helper_registration",
                        "lock_timeout",
                    ),
                    Some(mut helpers) => helpers.push(s.clone()),
                }

                let mut config = product_os_server::ServerConfig::new();
                config.network.host = match &self.config.socket_host {
                    None => String::from("localhost"),
                    Some(h) => h.to_owned(),
                };
                let socket_endpoint = match &self.config.socket_endpoint {
                    None => String::from("/socket_endpoint"),
                    Some(p) => p.to_owned(),
                };
                config.network.port = match self.config.socket_port {
                    None => u16::try_from(
                        product_os_random::RandomGenerator::get_random_usize_one_time(
                            1025,
                            65535,
                            &mut None::<product_os_random::RNG>,
                        ),
                    )
                    .unwrap(),
                    Some(p) => p,
                };
                config.network.protocol = if self.config.socket_use_http {
                    "http".into()
                } else {
                    "https".into()
                };
                config.network.secure = !self.config.socket_use_http;
                let listen_all_interfaces = config.network.listen_all_interfaces;
                let port = config.network.port;
                let mut socket_server = ProductOSServer::new_with_state_with_config_and_log_trace(
                    config,
                    s.clone(),
                    self.log_trace.clone(),
                );

                socket_server.add_ws_handler(socket_endpoint.as_str(), socket_server_handler);
                socket_server.add_handler(
                    "/",
                    product_os_server::Method::GET,
                    SocketClient::websocket_status,
                );

                let server_result = if self.config.socket_use_http {
                    socket_server
                        .create_http_server(false, listen_all_interfaces, Some(port), None, true)
                        .await
                } else {
                    socket_server
                        .create_https_server(false, listen_all_interfaces, Some(port), None, true)
                        .await
                };
                match server_result {
                    Ok(()) => {
                        self.automation_ws_port = Some(port);
                        logging::log_ws_server_listening(
                            &self.log_trace,
                            port,
                            !self.config.socket_use_http,
                        );
                    }
                    Err(e) => {
                        crate::events::initialization_failed(
                            &self.log_trace,
                            "socket",
                            "listener_start",
                            "operation_failed",
                        );
                        return Err(ProductOSError::GenericError(format!(
                            "Problem starting automation WebSocket server: {e:?}"
                        )));
                    }
                }

                match self.browser_status.try_lock_for(Duration::from_secs(10)) {
                    None => crate::events::initialization_failed(
                        &self.log_trace,
                        "client",
                        "status_update",
                        "lock_timeout",
                    ),
                    Some(mut status) => {
                        *status = BrowserClientStatus::Initialized;
                    }
                }
                Ok(())
            }
            Err(e) => {
                crate::events::initialization_failed(
                    &self.log_trace,
                    "client",
                    "engine_setup",
                    "operation_failed",
                );
                Err(e)
            }
        }
    }

    async fn init_windows(&self) {
        let initial_window = product_os_random::RandomGenerator::get_random_string_one_time(
            10,
            &mut None::<product_os_random::RNG>,
        );
        match self.windows.try_lock_for(Duration::new(10, 0)) {
            None => {
                crate::events::initialization_failed(
                    &self.log_trace,
                    "window",
                    "window_registry",
                    "lock_timeout",
                );
                return;
            }
            Some(mut windows) => {
                windows.push(initial_window.to_owned());
            }
        }
        match self.active_window.try_lock_for(Duration::new(10, 0)) {
            None => {
                crate::events::initialization_failed(
                    &self.log_trace,
                    "window",
                    "active_window",
                    "lock_timeout",
                );
                return;
            }
            Some(mut active_window) => {
                active_window.replace(initial_window.to_owned());
            }
        }
        match self.set_window_status(
            &WindowSelect::Id(initial_window.to_owned()),
            BrowserWindowStatus::Idle,
        ) {
            Ok(_) => {}
            Err(_e) => {
                crate::events::initialization_failed(
                    &self.log_trace,
                    "window",
                    "status_update",
                    "operation_failed",
                );
                return;
            }
        }
        logging::log_window_initialized(&self.log_trace);

        let mut current_try = 0;
        let retries = 5;
        let mut wait = 1usize;
        let mut backoff = 1usize;
        let backoff_factor = 1.5;
        loop {
            current_try += 1;

            let failure = match &self.socket_server {
                None => Some(("window_socket", "missing_server")),
                Some(socket_server) => {
                    let socket_instance = RandomGenerator::get_random_string_one_time(
                        10,
                        &mut None::<product_os_random::RNG>,
                    );

                    match socket_server.add_window_socket(
                        initial_window.as_str(),
                        socket_instance.as_str(),
                        None,
                        crate::socket_connection_server::WindowTransportRole::Primary,
                    ) {
                        Ok(_) => {
                            match socket_server.set_visible_window_socket(initial_window.as_str()) {
                                Ok(_) => {
                                    break;
                                }
                                Err(_) => Some(("visible_window", "operation_failed")),
                            }
                        }
                        Err(_) => Some(("window_socket", "operation_failed")),
                    }
                }
            };

            if current_try == retries {
                let (failure_stage, failure_reason) =
                    failure.unwrap_or(("window_socket", "retry_exhausted"));
                crate::events::initialization_failed(
                    &self.log_trace,
                    "window",
                    failure_stage,
                    failure_reason,
                );
                return;
            } else {
                tokio::time::sleep(Duration::from_secs(wait as u64)).await;
                backoff = (backoff as f32 * backoff_factor).round() as usize;
                wait *= backoff;
            }
        }

        let active_window_locked = self.active_window.try_lock_for(Duration::new(10, 0));

        match active_window_locked {
            None => {
                crate::events::initialization_failed(
                    &self.log_trace,
                    "window",
                    "active_window",
                    "lock_timeout",
                );
            }
            Some(mut active_window) => {
                active_window.replace(initial_window);
            }
        }
    }

    async fn wait_for_window_socket(&self, window: &WindowSelect, timeout: Duration) -> bool {
        let window_id = match self.get_window_id(window) {
            Ok(id) => id,
            Err(_e) => {
                crate::events::initialization_failed(
                    &self.log_trace,
                    "window",
                    "window_registry",
                    "window_lookup_failed",
                );
                return false;
            }
        };

        let wait_started = std::time::Instant::now();
        let Some(socket_server) = &self.socket_server else {
            crate::events::initialization_failed(
                &self.log_trace,
                "socket",
                "window_socket",
                "missing_server",
            );
            return false;
        };

        if socket_server
            .wait_for_session_ready(window_id.as_str(), timeout)
            .await
        {
            logging::log_session_ready(
                &self.log_trace,
                wait_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            );
            return true;
        }

        logging::log_session_ready_timeout(
            &self.log_trace,
            wait_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        );
        false
    }

    async fn gather_windows(&self) -> Result<String, ProductOSError> {
        match &self.socket_server {
            None => {
                Err(ProductOSError::GenericError(
                    "Failed to get socket server".to_string(),
                ))
            }
            Some(socket_server) => {
                if let Ok(visible_id) = self.get_window_id(&WindowSelect::Visible) {
                    if socket_server.is_session_ready(visible_id.as_str()) {
                        let mut configured_window_count_reached = !self.config.multi_window;
                        match self.windows.try_lock_for(Duration::new(10, 0)) {
                            None => {}
                            Some(mut windows) => {
                                if !windows.iter().any(|w| w == &visible_id) {
                                    windows.push(visible_id.clone());
                                }
                                configured_window_count_reached =
                                    windows.len() >= self.config.windows.max(1);
                                if let Some(mut active) =
                                    self.active_window.try_lock_for(Duration::new(10, 0))
                                {
                                    active.replace(visible_id.clone());
                                }
                            }
                        }
                        if configured_window_count_reached {
                            return Ok(visible_id);
                        }
                    }
                }

                match self
                    .send_message_to_window_socket_and_get_result(
                        &WindowSelect::Visible,
                        "get_windows",
                        "server_action",
                        Value::Null,
                        "application/json",
                        None,
                        None,
                        "confirm_windows",
                    )
                    .await
                {
                    Ok(result) => {
                        let socket_windows = match result.data {
                            Value::Array(wins) => {
                                let mut windows = vec![];

                                for win in wins {
                                    if let Value::String(w) = win {
                                        windows.push(w);
                                    }
                                }

                                windows
                            }
                            _ => {
                                vec![]
                            }
                        };
                        let server_registered: std::collections::HashSet<String> = socket_server
                            .list_registered_window_ids()
                            .into_iter()
                            .collect();

                        match self.windows.try_lock_for(Duration::new(10, 0)) {
                            None => {
                                Err(ProductOSError::GenericError(
                                    "Failed to lock windows list".to_string(),
                                ))
                            }
                            Some(mut windows) => {
                                for id in &server_registered {
                                    if !windows.iter().any(|w| w == id) {
                                        windows.push(id.clone());
                                        let _ = self.set_window_status(
                                            &WindowSelect::Id(id.clone()),
                                            BrowserWindowStatus::Idle,
                                        );
                                    }
                                }

                                for socket_window in &socket_windows {
                                    if !windows.iter().any(|w| w == socket_window) {
                                        windows.push(socket_window.clone());
                                        let _ = self.set_window_status(
                                            &WindowSelect::Id(socket_window.clone()),
                                            BrowserWindowStatus::Idle,
                                        );
                                    }
                                }

                                let mut idx = 0;
                                while idx < windows.len() {
                                    let window = windows[idx].clone();
                                    if !socket_windows.contains(&window)
                                        && !server_registered.contains(&window)
                                        && !socket_server
                                            .has_connected_window_socket(window.as_str())
                                    {
                                        let _ = self.remove_status(&WindowSelect::Id(window));
                                        windows.remove(idx);
                                    } else {
                                        idx += 1;
                                    }
                                }
                                let window_count = if self.config.multi_window {
                                    self.config.windows.max(1).saturating_sub(windows.len())
                                } else {
                                    1usize.saturating_sub(windows.len())
                                };
                                for _ in 0..window_count {
                                    let window_id = RandomGenerator::get_random_string_one_time(
                                        10,
                                        &mut None::<product_os_random::RNG>,
                                    );

                                    match socket_server
                                        .get_socket_instance_identifier(window_id.as_str())
                                    {
                                        Ok(socket_instance) => {
                                            match socket_server.add_window_socket(
                                                window_id.as_str(),
                                                socket_instance.as_str(),
                                                None,
                                                crate::socket_connection_server::WindowTransportRole::Primary,
                                            ) {
                                                Ok(_) => {
                                                    // TODO: revisit approach re foregrounding
                                                    match self.send_message_to_window_socket_and_get_result(&WindowSelect::Visible, "open_window", "server_action", serde_json::Value::String(window_id.to_owned()), "text/plain", None, None, "confirm_window_opened").await {
                                                        Ok(result) if result.data.as_str() == Some(window_id.as_str()) => {
                                                            match socket_server.set_visible_window_socket(window_id.as_str()) {
                                                                Ok(_) => {
                                                                    windows.push(window_id.to_owned());
                                                                    match self.set_window_status(&WindowSelect::Id(window_id.to_owned()), BrowserWindowStatus::Idle) {
                                                                        Ok(_) => {}
                                                                        Err(e) => {
                                                                            return Err(e)
                                                                        }
                                                                    }
                                                                }
                                                                Err(e) => {
                                                                    return Err(e)
                                                                }
                                                            }
                                                        }
                                                        Ok(result) if result.data.get("opened").and_then(Value::as_bool) == Some(false) => {
                                                            return Err(ProductOSError::GenericError("browser denied opening a new tab".into()));
                                                        }
                                                        Ok(_) => {
                                                            return Err(ProductOSError::GenericError("browser opened a tab with an unexpected identity".into()));
                                                        }
                                                        Err(e) => {
                                                            return Err(e)
                                                        }
                                                    }
                                                }
                                                Err(e) => {
                                                    return Err(e)
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            return Err(e);
                                        }
                                    }
                                }

                                if let Ok(_) = self
                                    .send_message_to_window_socket(
                                        &WindowSelect::Visible,
                                        "maximize_window",
                                        "server_action",
                                        serde_json::Value::Null,
                                        "text/plain",
                                        None,
                                        None,
                                    )
                                    .await
                                {}

                                match windows.first() {
                                    None => Err(ProductOSError::GenericError(
                                        "No windows current available".to_string(),
                                    )),
                                    Some(first) => {
                                        let active_window_locked =
                                            self.active_window.try_lock_for(Duration::new(10, 0));

                                        match active_window_locked {
                                            None => {
                                                Err(ProductOSError::GenericError(
                                                    "Failed to lock active window".to_string(),
                                                ))
                                            }
                                            Some(mut active_window) => {
                                                active_window.replace(first.to_owned());
                                                Ok(format!("{:?}", first))
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => {
                        Err(e)
                    }
                }
            }
        }
    }

    fn get_active_window_id(&self) -> Result<String, ProductOSError> {
        let active_window_locked = self.active_window.try_lock_for(Duration::new(10, 0));

        match active_window_locked {
            None => Err(ProductOSError::GenericError(String::from(
                "Unable to get windows",
            ))),
            Some(active_window) => match active_window.deref() {
                Some(window) => Ok(window.to_owned()),
                None => Err(ProductOSError::GenericError(String::from(
                    "Problem with window ID",
                ))),
            },
        }
    }
    // --- Navigation and content ---
    async fn download_content(
        &self,
        window: &WindowSelect,
        request: Request,
        client_reference: Arc<dyn BrowserClient>,
    ) -> Result<ResponseContent, ProductOSError> {
        let browser_window_id = self.get_window_id(window).unwrap_or_else(|_| String::new());

        match self.set_window_status(window, BrowserWindowStatus::Downloading) {
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        let result = self
            .download_content_inner(window, request, client_reference, browser_window_id)
            .await;

        let _ = self.set_window_status(window, BrowserWindowStatus::Idle);
        result
    }

    async fn goto_url(&self, window: &WindowSelect, url: &Url) -> Result<(), ProductOSError> {
        let _navigation_started = std::time::Instant::now();
        let browser_window_id = self.get_window_id(window).unwrap_or_else(|_| String::new());
        if self.socket_server.is_none() {
            return Err(ProductOSError::GenericError(
                "No browser ready or available".into(),
            ));
        }

        let is_local_file = url.scheme() == "file";
        let (mut request_url, local_file_is_html) = if is_local_file {
            let local_file_url = crate::validate_local_file_url(url)?;
            let local_file_path = local_file_url.to_file_path().map_err(|_| {
                ProductOSError::GenericError(
                    "file:// URL does not contain a valid local path".into(),
                )
            })?;
            let extension = local_file_path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let is_html = matches!(extension.as_str(), "html" | "htm" | "xhtml");
            (
                self.local_file_registry
                    .register(&local_file_url, browser_window_id.as_str())?,
                is_html,
            )
        } else {
            (url.clone(), true)
        };
        append_window_id_query_if_allowed(&mut request_url, browser_window_id.as_str());
        let request_url_string = request_url.to_string();
        let navigation_generation = self
            .socket_server
            .as_ref()
            .map(|server| server.get_session_generation(browser_window_id.as_str()))
            .unwrap_or(0);
        self.send_message_to_window_socket_and_get_result(
            window,
            "goto",
            "server_action",
            serde_json::Value::String(request_url_string),
            "application/json",
            None,
            None,
            "confirm_gone",
        )
        .await?;

        if let (Some(socket_server), Ok(window_id)) =
            (&self.socket_server, self.get_window_id(window))
        {
            socket_server
                .invalidate_session_ready_if_generation(window_id.as_str(), navigation_generation);
        }

        if is_local_file && !local_file_is_html {
            return Ok(());
        }

        let readiness_started = std::time::Instant::now();
        if !self
            .wait_for_window_socket(window, Duration::from_secs(25))
            .await
        {
            let detail = match (&self.socket_server, self.get_window_id(window)) {
                (Some(server), Ok(window_id)) => {
                    server.transport_unavailable_message(window_id.as_str())
                }
                _ => "automation transport unavailable: socket server or window id missing".into(),
            };
            return Err(ProductOSError::GenericError(detail));
        }
        let _readiness_wait_ms = readiness_started.elapsed().as_millis() as u64;
        Ok(())
    }

    async fn get_window_url(&self, window: &WindowSelect) -> Result<Url, ProductOSError> {
        let window_id = self.get_window_id(window)?;
        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "get_url",
                "server_action",
                serde_json::Value::Null,
                "text/plain",
                None,
                None,
                "confirm_url",
            )
            .await
        {
            Ok(result) => match result.data {
                Value::String(url) => {
                    if let Some(socket_server) = &self.socket_server {
                        socket_server.set_last_window_url(window_id.as_str(), url.as_str());
                    }
                    Url::parse(url.as_str())
                        .map_err(|e| ProductOSError::GenericError(format!("{e}")))
                }
                _ => Err(ProductOSError::GenericError(String::from(
                    "Response url invalid",
                ))),
            },
            Err(e) => self.resolve_window_url_fallback(window, window_id.as_str(), e),
        }
    }

    fn get_last_live_window_url(&self, window: &WindowSelect) -> Option<String> {
        let window_id = self.get_window_id(window).ok()?;
        if let Some(socket_server) = &self.socket_server {
            if let Some(url) = socket_server.get_last_window_url(window_id.as_str()) {
                return Some(url);
            }
        }
        self.get_cached_content_arc(window)
            .ok()
            .and_then(|content| content.get_response_url().ok().map(|u| u.to_string()))
    }

    fn get_last_live_window_title(&self, window: &WindowSelect) -> Option<String> {
        let window_id = self.get_window_id(window).ok()?;
        self.socket_server
            .as_ref()?
            .get_last_window_title(window_id.as_str())
    }

    async fn get_current_content(
        &self,
        window: &WindowSelect,
        client_reference: Arc<dyn BrowserClient>,
    ) -> Result<ResponseContent, ProductOSError> {
        match self.get_window_url(window).await {
            Ok(response_url) => {
                match self
                    .send_message_to_window_socket_and_get_result(
                        window,
                        "get_constructed_content",
                        "server_action",
                        serde_json::Value::Null,
                        "text/plain",
                        None,
                        None,
                        "confirm_constructed_content",
                    )
                    .await
                {
                    Ok(result) => {
                        // Create current_content element and return
                        let config = self.config.clone();

                        let request = match self.get_last_request(window) {
                            Ok(Some(r)) => r,
                            Ok(None) => {
                                let mut req = Request::new();
                                req.url = response_url.clone();
                                req
                            }
                            Err(e) => return Err(e),
                        };

                        let html_string = match result.data {
                            Value::String(current_content) => current_content,
                            _ => {
                                return Err(ProductOSError::GenericError(String::from(
                                    "Response url invalid",
                                )))
                            }
                        };

                        let window_id = match self.get_window_id(window) {
                            Ok(w) => w,
                            Err(e) => return Err(e),
                        };

                        let current_content = Arc::new(ResponseContent::new(
                            request,
                            chrono::Utc::now(),
                            response_url.clone(),
                            html_string.as_str(),
                            client_reference,
                            window_id,
                            config,
                        ));

                        match self.set_current_cached_content(window, current_content.clone()) {
                            Ok(_) => {
                                Ok(Arc::try_unwrap(current_content)
                                    .unwrap_or_else(|arc| (*arc).clone()))
                            }
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(e),
                }
            }
            Err(e) => Err(e),
        }
    }

    fn get_cached_content(&self, window: &WindowSelect) -> Result<ResponseContent, ProductOSError> {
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
                    Some(c) => match c.get_content() {
                        None => Err(ProductOSError::GenericError(format!(
                            "No current_content cached for window: {:?}",
                            w
                        ))),
                        Some(current_content) => Ok(current_content.as_ref().clone()),
                    },
                },
            },
        }
    }

    async fn update_content(
        &self,
        window: &WindowSelect,
        client_reference: Arc<dyn BrowserClient>,
    ) -> Result<ResponseContent, ProductOSError> {
        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "get_url",
                "server_action",
                serde_json::Value::Null,
                "text/plain",
                None,
                None,
                "confirm_url",
            )
            .await
        {
            Ok(result) => {
                let current_url = match result.data {
                    Value::String(url) => match Url::parse(url.as_str()) {
                        Ok(url) => url,
                        Err(e) => return Err(ProductOSError::GenericError(format!("{}", e))),
                    },
                    _ => {
                        return Err(ProductOSError::GenericError(String::from(
                            "Response url invalid",
                        )))
                    }
                };

                match self
                    .send_message_to_window_socket_and_get_result(
                        window,
                        "get_constructed_content",
                        "server_action",
                        serde_json::Value::Null,
                        "text/plain",
                        None,
                        None,
                        "confirm_constructed_content",
                    )
                    .await
                {
                    Ok(result) => {
                        // Create current_content element and return
                        let config = self.config.clone();

                        let request = match self.get_last_request(window) {
                            Ok(Some(r)) => r,
                            Ok(None) => {
                                let mut req = Request::new();
                                req.url = current_url.clone();
                                req
                            }
                            Err(e) => return Err(e),
                        };

                        let html_string = match result.data {
                            Value::String(current_content) => current_content,
                            _ => {
                                return Err(ProductOSError::GenericError(String::from(
                                    "Response url invalid",
                                )))
                            }
                        };

                        let window_id = match self.get_window_id(window) {
                            Ok(w) => w,
                            Err(e) => return Err(e),
                        };
                        let current_content = Arc::new(ResponseContent::new(
                            request,
                            chrono::Utc::now(),
                            current_url.clone(),
                            html_string.as_str(),
                            client_reference,
                            window_id,
                            config,
                        ));

                        match self.set_current_cached_content(window, current_content.clone()) {
                            Ok(_) => {
                                Ok(Arc::try_unwrap(current_content)
                                    .unwrap_or_else(|arc| (*arc).clone()))
                            }
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(e),
                }
            }
            Err(e) => Err(e),
        }
    }

    async fn get_constructed_content(
        &self,
        window: &WindowSelect,
    ) -> Result<String, ProductOSError> {
        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "get_constructed_content",
                "server_action",
                serde_json::Value::Null,
                "text/plain",
                None,
                None,
                "confirm_constructed_content",
            )
            .await
        {
            Ok(result) => {
                // Create current_content element and return
                let html_string = match result.data {
                    Value::String(current_content) => current_content,
                    _ => {
                        return Err(ProductOSError::GenericError(String::from(
                            "Response url invalid",
                        )))
                    }
                };

                Ok(html_string)
            }
            Err(e) => Err(e),
        }
    }

    /** Waiting Features */
    async fn wait_for_actions(&self, _window: &WindowSelect) {
        if self.config.wait_for_actions {
            // Wait 1 second for first time processing to allow an Ajax request to be made or other current_content behaviour
            tokio::time::sleep(core::time::Duration::from_millis(1000)).await;
        }
    }
    // --- Wait conditions ---
    async fn wait_for_actions_for_time(&self, _window: &WindowSelect, millis: Option<usize>) {
        if self.config.wait_for_actions {
            let millis: usize = millis.unwrap_or_default();
            tokio::time::sleep(core::time::Duration::from_millis(
                u64::try_from(millis).unwrap(),
            ))
            .await;
        }
    }

    async fn wait_for_time(&self, _window: &WindowSelect, millis: Option<usize>) {
        // Wait 1 second for first time processing to allow an Ajax request to be made or other current_content behaviour
        let millis: usize = millis.unwrap_or(1000);
        tokio::time::sleep(core::time::Duration::from_millis(
            u64::try_from(millis).unwrap(),
        ))
        .await;
    }

    async fn wait_until_visible(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        which: Option<i8>,
    ) -> Result<(), ProductOSError> {
        let wait: usize = wait.unwrap_or(1000);
        let timeout: usize = timeout.unwrap_or(60000);
        let which: i8 = match which {
            None => 0,
            Some(c) => c - 1,
        };
        let mut total_time = 0;
        loop {
            match self
                .search_all(
                    window,
                    search.to_owned(),
                    search_kind.to_owned(),
                    SearchResultFormat::Element,
                )
                .await
            {
                Ok(results) => {
                    let mut visible_counter = 0;
                    for res in &results {
                        match res {
                            ResultFormat::Element(el) => {
                                if visible_counter == which {
                                    match el.is_visible(Behaviour::default()).await {
                                        Ok(result) => {
                                            if result {
                                                return Ok(());
                                            } else {
                                                total_time += wait;

                                                if total_time > timeout {
                                                    return Err(ProductOSError::GenericError(format!("Timed out waiting for element to appear: {}", search)));
                                                } else {
                                                    tokio::time::sleep(
                                                        core::time::Duration::from_millis(
                                                            u64::try_from(wait).unwrap(),
                                                        ),
                                                    )
                                                    .await;
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            return Err(ProductOSError::GenericError(format!(
                                                "{}",
                                                e
                                            )));
                                        }
                                    }
                                }

                                visible_counter += 1;
                            }
                            _ => {
                                return Err(ProductOSError::GenericError(
                                    "unsupported search result format for wait_until".into(),
                                ))
                            }
                        }
                    }
                }
                Err(e) => {
                    return Err(e);
                }
            }
        }
    }

    async fn wait_until_invisible(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        which: Option<i8>,
    ) -> Result<(), ProductOSError> {
        let wait: usize = wait.unwrap_or(1000);
        let timeout: usize = timeout.unwrap_or(60000);
        let which: i8 = match which {
            None => 0,
            Some(c) => c - 1,
        };
        let mut total_time = 0;
        loop {
            match self
                .search_all(
                    window,
                    search.to_owned(),
                    search_kind.to_owned(),
                    SearchResultFormat::Element,
                )
                .await
            {
                Ok(results) => {
                    let visible_counter = 0;
                    for res in &results {
                        match res {
                            ResultFormat::Element(el) => {
                                if visible_counter == which {
                                    match el.is_visible(Behaviour::default()).await {
                                        Ok(result) => {
                                            if !result {
                                                return Ok(());
                                            } else {
                                                total_time += wait;

                                                if total_time > timeout {
                                                    return Err(ProductOSError::GenericError(format!("Timed out waiting for element to disappear: {}", search)));
                                                } else {
                                                    tokio::time::sleep(
                                                        core::time::Duration::from_millis(
                                                            u64::try_from(wait).unwrap(),
                                                        ),
                                                    )
                                                    .await;
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            return Err(ProductOSError::GenericError(format!(
                                                "{}",
                                                e
                                            )))
                                        }
                                    }
                                }
                            }
                            _ => {
                                return Err(ProductOSError::GenericError(
                                    "unsupported search result format for wait_until".into(),
                                ))
                            }
                        }
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn wait_until_more_visible(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        count: Option<i8>,
    ) -> Result<(), ProductOSError> {
        let wait: usize = wait.unwrap_or(1000);
        let timeout: usize = timeout.unwrap_or(60000);
        let count: i8 = count.unwrap_or(1);
        let mut total_time = 0;
        loop {
            match self
                .search_all(
                    window,
                    search.to_owned(),
                    search_kind.to_owned(),
                    SearchResultFormat::Element,
                )
                .await
            {
                Ok(results) => {
                    let mut is_visible = true;
                    for res in &results {
                        match res {
                            ResultFormat::Element(el) => {
                                match el.is_visible(Behaviour::default()).await {
                                    Ok(result) => {
                                        if !result {
                                            is_visible = false;
                                        }
                                    }
                                    Err(e) => {
                                        return Err(ProductOSError::GenericError(format!("{}", e)));
                                    }
                                }
                            }
                            _ => {
                                return Err(ProductOSError::GenericError(
                                    "unsupported search result format for wait_until".into(),
                                ))
                            }
                        }
                    }
                    if results.len() < count as usize || !is_visible {
                        total_time += wait;

                        if total_time > timeout {
                            return Err(ProductOSError::GenericError(format!(
                                "Timed out waiting for element to appear: {}",
                                search
                            )));
                        } else {
                            tokio::time::sleep(core::time::Duration::from_millis(
                                u64::try_from(wait).unwrap(),
                            ))
                            .await;
                        }
                    } else {
                        return Ok(());
                    }
                }
                Err(e) => {
                    return Err(e);
                }
            }
        }
    }

    async fn wait_until_less_visible(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        count: Option<i8>,
    ) -> Result<(), ProductOSError> {
        let wait: usize = wait.unwrap_or(1000);
        let timeout: usize = timeout.unwrap_or(60000);
        let count: i8 = count.unwrap_or_default();
        let mut total_time = 0;
        loop {
            match self
                .search_all(
                    window,
                    search.to_owned(),
                    search_kind.to_owned(),
                    SearchResultFormat::Element,
                )
                .await
            {
                Ok(results) => {
                    let mut is_visible = false;

                    let check_counter = 1;
                    for res in &results {
                        match res {
                            ResultFormat::Element(el) => {
                                match el.is_visible(Behaviour::default()).await {
                                    Ok(result) => {
                                        if result && check_counter >= count {
                                            is_visible = true;
                                        }
                                    }
                                    Err(e) => {
                                        return Err(ProductOSError::GenericError(format!("{}", e)))
                                    }
                                }
                            }
                            _ => {
                                return Err(ProductOSError::GenericError(
                                    "unsupported search result format for wait_until".into(),
                                ))
                            }
                        }
                    }
                    if results.len() > count as usize && is_visible {
                        total_time += wait;

                        if total_time > timeout {
                            return Err(ProductOSError::GenericError(format!(
                                "Timed out waiting for element to disappear: {}",
                                search
                            )));
                        } else {
                            tokio::time::sleep(core::time::Duration::from_millis(
                                u64::try_from(wait).unwrap(),
                            ))
                            .await;
                        }
                    } else {
                        return Ok(());
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn wait_until_on_screen(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        count: Option<i8>,
    ) -> Result<(), ProductOSError> {
        let wait: usize = wait.unwrap_or(1000);
        let timeout: usize = timeout.unwrap_or(60000);
        let count: i8 = count.unwrap_or(1);
        let mut total_time = 0;
        loop {
            match self
                .search_all(
                    window,
                    search.to_owned(),
                    search_kind.to_owned(),
                    SearchResultFormat::Element,
                )
                .await
            {
                Ok(results) => {
                    let mut is_on_screen = true;
                    for res in &results {
                        match res {
                            ResultFormat::Element(el) => {
                                match el.is_on_screen(Behaviour::default()).await {
                                    Ok(result) => {
                                        if !result {
                                            is_on_screen = false;
                                        }
                                    }
                                    Err(e) => {
                                        return Err(ProductOSError::GenericError(format!("{}", e)));
                                    }
                                }
                            }
                            _ => {
                                return Err(ProductOSError::GenericError(
                                    "unsupported search result format for wait_until".into(),
                                ))
                            }
                        }
                    }
                    if results.len() < count as usize || !is_on_screen {
                        total_time += wait;

                        if total_time > timeout {
                            return Err(ProductOSError::GenericError(format!(
                                "Timed out waiting for element to appear: {}",
                                search
                            )));
                        } else {
                            tokio::time::sleep(core::time::Duration::from_millis(
                                u64::try_from(wait).unwrap(),
                            ))
                            .await;
                        }
                    } else {
                        return Ok(());
                    }
                }
                Err(e) => {
                    return Err(e);
                }
            }
        }
    }

    async fn wait_until_match(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        regex: Option<String>,
        which: i8,
        look_in: String,
    ) -> Result<(), ProductOSError> {
        let wait: usize = wait.unwrap_or(1000);
        let timeout: usize = timeout.unwrap_or(60000);
        let regex: Regex = match regex {
            None => {
                return Err(ProductOSError::GenericError(
                    "Regex not provided - cannot do match".to_string(),
                ))
            }
            Some(rx) => match Regex::new(rx.as_str()) {
                Ok(r) => r,
                Err(e) => {
                    return Err(ProductOSError::GenericError(format!(
                        "Regex not valid {} - {}",
                        rx, e
                    )))
                }
            },
        };
        let mut total_time = 0;
        loop {
            match self
                .search_all(
                    window,
                    search.to_owned(),
                    search_kind.to_owned(),
                    SearchResultFormat::Element,
                )
                .await
            {
                Ok(results) => {
                    total_time += wait;

                    if results.len() <= which as usize {
                        if total_time > timeout {
                            return Err(ProductOSError::GenericError(format!(
                                "Timed out waiting for element to appear: {}",
                                search
                            )));
                        } else {
                            tokio::time::sleep(core::time::Duration::from_millis(
                                u64::try_from(wait).unwrap(),
                            ))
                            .await;
                        }
                    } else {
                        match results.get(which as usize) {
                            None => {
                                return Err(ProductOSError::GenericError(format!(
                                    "Unable to find element at position: {}",
                                    which
                                )))
                            }
                            Some(result) => {
                                match result {
                                    ResultFormat::Element(element) => {
                                        match look_in.as_str() {
                                            "text" => {
                                                let val = element.raw_html();

                                                if regex.is_match(val.as_str()) {
                                                    return Ok(());
                                                } else {
                                                    if total_time > timeout {
                                                        return Err(ProductOSError::GenericError(format!("Timed out waiting for element to appear: {}", search)));
                                                    } else {
                                                        tokio::time::sleep(
                                                            core::time::Duration::from_millis(
                                                                u64::try_from(wait).unwrap(),
                                                            ),
                                                        )
                                                        .await;
                                                    }
                                                }
                                            }
                                            "value" | _ => {
                                                let val =
                                                    element.get_attribute(String::from("value"));

                                                match val {
                                                    None => {
                                                        if total_time > timeout {
                                                            return Err(ProductOSError::GenericError(format!("Timed out waiting for element to appear: {}", search)));
                                                        } else {
                                                            tokio::time::sleep(
                                                                core::time::Duration::from_millis(
                                                                    u64::try_from(wait).unwrap(),
                                                                ),
                                                            )
                                                            .await;
                                                        }
                                                    }
                                                    Some(v) => {
                                                        if regex.is_match(v.as_str()) {
                                                            return Ok(());
                                                        } else {
                                                            if total_time > timeout {
                                                                return Err(ProductOSError::GenericError(format!("Timed out waiting for element to appear: {}", search)));
                                                            } else {
                                                                tokio::time::sleep(core::time::Duration::from_millis(u64::try_from(wait).unwrap())).await;
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    _ => {
                                        return Err(ProductOSError::GenericError(
                                            "unsupported search result format for wait_until"
                                                .into(),
                                        ))
                                    }
                                }
                            }
                        }
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn wait_until_not_match(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        regex: Option<String>,
        which: i8,
        look_in: String,
    ) -> Result<(), ProductOSError> {
        let wait: usize = wait.unwrap_or(1000);
        let timeout: usize = timeout.unwrap_or(60000);
        let regex: Regex = match regex {
            None => {
                return Err(ProductOSError::GenericError(
                    "Regex not provided - cannot do match".to_string(),
                ))
            }
            Some(rx) => match Regex::new(rx.as_str()) {
                Ok(r) => r,
                Err(e) => {
                    return Err(ProductOSError::GenericError(format!(
                        "Regex not valid {:?} - {}",
                        rx, e
                    )))
                }
            },
        };
        let mut total_time = 0;
        loop {
            match self
                .search_all(
                    window,
                    search.to_owned(),
                    search_kind.to_owned(),
                    SearchResultFormat::Element,
                )
                .await
            {
                Ok(results) => {
                    total_time += wait;

                    if results.len() <= which as usize {
                        if total_time > timeout {
                            return Err(ProductOSError::GenericError(format!(
                                "Timed out waiting for element to appear: {}",
                                search
                            )));
                        } else {
                            tokio::time::sleep(core::time::Duration::from_millis(
                                u64::try_from(wait).unwrap(),
                            ))
                            .await;
                        }
                    } else {
                        match results.get(which as usize) {
                            None => {
                                return Err(ProductOSError::GenericError(format!(
                                    "Unable to find element at position: {}",
                                    which
                                )))
                            }
                            Some(result) => match result {
                                ResultFormat::Element(element) => {
                                    match look_in.as_str() {
                                        "text" => {
                                            let val = element.raw_html();

                                            if !regex.is_match(val.as_str()) {
                                                return Ok(());
                                            } else {
                                                if total_time > timeout {
                                                    return Err(ProductOSError::GenericError(format!("Timed out waiting for element to appear: {}", search)));
                                                } else {
                                                    tokio::time::sleep(
                                                        core::time::Duration::from_millis(
                                                            u64::try_from(wait).unwrap(),
                                                        ),
                                                    )
                                                    .await;
                                                }
                                            }
                                        }
                                        "value" | _ => {
                                            let val = element.get_attribute(String::from("value"));

                                            match val {
                                                None => {
                                                    if total_time > timeout {
                                                        return Err(ProductOSError::GenericError(format!("Timed out waiting for element to appear: {}", search)));
                                                    } else {
                                                        tokio::time::sleep(
                                                            core::time::Duration::from_millis(
                                                                u64::try_from(wait).unwrap(),
                                                            ),
                                                        )
                                                        .await;
                                                    }
                                                }
                                                Some(v) => {
                                                    if !regex.is_match(v.as_str()) {
                                                        return Ok(());
                                                    } else {
                                                        if total_time > timeout {
                                                            return Err(ProductOSError::GenericError(format!("Timed out waiting for element to appear: {}", search)));
                                                        } else {
                                                            tokio::time::sleep(
                                                                core::time::Duration::from_millis(
                                                                    u64::try_from(wait).unwrap(),
                                                                ),
                                                            )
                                                            .await;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                _ => {
                                    return Err(ProductOSError::GenericError(
                                        "unsupported search result format for wait_until".into(),
                                    ))
                                }
                            },
                        }
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    /** Actions */
    async fn execute_script_for_result(
        &self,
        window: &WindowSelect,
        script: String,
        args: Vec<serde_json::Value>,
    ) -> Result<serde_json::Value, ProductOSError> {
        logging::log_script_eval(&self.log_trace, script.len());
        self.eval_script_for_result_internal(window, script, args)
            .await
    }
    // --- Scripts and screenshots ---
    async fn page_snapshot_for_result(
        &self,
        window: &WindowSelect,
        options: serde_json::Value,
    ) -> Result<serde_json::Value, ProductOSError> {
        self.page_snapshot_for_result_internal(window, options)
            .await
    }

    async fn execute_script_for_current_content(
        &self,
        window: &WindowSelect,
        script: String,
        _args: Vec<serde_json::Value>,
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

    /// Inject stealth scripts to mask automation signals.
    ///
    /// This method injects JavaScript to override common automation detection points:
    /// - navigator.webdriver
    /// - window.chrome object
    /// - navigator.plugins
    /// - navigator.languages
    ///
    /// These injections supplement the browser launch flags with runtime script patching.
    async fn inject_stealth_scripts(&self, window: &WindowSelect) -> Result<(), ProductOSError> {
        // Check if stealth script injection is enabled in config
        // Note: This assumes BotDetectionFeatures is added to the Browser config
        // For now, we'll inject unconditionally. Integration with config will happen
        // when the Browser config is updated to include bot_detection_features.

        let script = r#"
            (function() {
                'use strict';
                
                // Override webdriver detection
                try {
                    Object.defineProperty(navigator, 'webdriver', {
                        get: () => undefined,
                        configurable: true,
                        enumerable: false
                    });
                } catch (e) {
                    // Silently fail if property is already defined
                }
                
                // Add chrome object if missing (common in headless browsers)
                if (!window.chrome) {
                    try {
                        Object.defineProperty(window, 'chrome', {
                            value: {
                                app: { 
                                    isInstalled: false,
                                    InstallState: {
                                        DISABLED: 'disabled',
                                        INSTALLED: 'installed',
                                        NOT_INSTALLED: 'not_installed'
                                    }
                                },
                                runtime: {
                                    OnInstalledReason: {
                                        CHROME_UPDATE: 'chrome_update',
                                        INSTALL: 'install',
                                        SHARED_MODULE_UPDATE: 'shared_module_update',
                                        UPDATE: 'update'
                                    },
                                    OnRestartRequiredReason: {
                                        APP_UPDATE: 'app_update',
                                        OS_UPDATE: 'os_update',
                                        PERIODIC: 'periodic'
                                    },
                                    PlatformArch: {
                                        ARM: 'arm',
                                        ARM64: 'arm64',
                                        MIPS: 'mips',
                                        MIPS64: 'mips64',
                                        X86_32: 'x86-32',
                                        X86_64: 'x86-64'
                                    },
                                    PlatformNaclArch: {
                                        ARM: 'arm',
                                        MIPS: 'mips',
                                        MIPS64: 'mips64',
                                        X86_32: 'x86-32',
                                        X86_64: 'x86-64'
                                    },
                                    PlatformOs: {
                                        ANDROID: 'android',
                                        CROS: 'cros',
                                        LINUX: 'linux',
                                        MAC: 'mac',
                                        OPENBSD: 'openbsd',
                                        WIN: 'win'
                                    },
                                    RequestUpdateCheckStatus: {
                                        NO_UPDATE: 'no_update',
                                        THROTTLED: 'throttled',
                                        UPDATE_AVAILABLE: 'update_available'
                                    }
                                },
                                csi: () => {},
                                loadTimes: () => {}
                            },
                            writable: false,
                            enumerable: false,
                            configurable: true
                        });
                    } catch (e) {
                        // Silently fail
                    }
                }
                
                // Override plugins to appear more like a real browser
                try {
                    Object.defineProperty(navigator, 'plugins', {
                        get: () => {
                            // Return a realistic plugin array
                            return [
                                { name: 'Chrome PDF Plugin', description: 'Portable Document Format', filename: 'internal-pdf-viewer' },
                                { name: 'Chrome PDF Viewer', description: '', filename: 'mhjfbmdgcfjbbpaeojofohoefgiehjai' },
                                { name: 'Native Client', description: '', filename: 'internal-nacl-plugin' }
                            ];
                        },
                        enumerable: false,
                        configurable: true
                    });
                } catch (e) {
                    // Silently fail
                }
                
                // Override languages to appear more realistic
                try {
                    Object.defineProperty(navigator, 'languages', {
                        get: () => ['en-US', 'en'],
                        enumerable: false,
                        configurable: true
                    });
                } catch (e) {
                    // Silently fail
                }
                
                // Override permissions
                if (navigator.permissions && navigator.permissions.query) {
                    const originalQuery = navigator.permissions.query.bind(navigator.permissions);
                    navigator.permissions.query = (parameters) => {
                        if (parameters.name === 'notifications') {
                            return Promise.resolve({ state: Notification.permission });
                        }
                        return originalQuery(parameters);
                    };
                }
                
                // Hide automation in Error stacks
                try {
                    Error.stackTraceLimit = 10;
                } catch (e) {
                    // Silently fail
                }
            })();
        "#;
        self.execute_script_for_current_content(window, script.to_string(), vec![])
            .await
    }

    async fn alert(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
    ) -> Result<(), ProductOSError> {
        let (target, search) = crate::client::scope::resolve_scoped_search(search);

        let mut action_map = serde_json::Map::new();

        action_map.insert(
            String::from("search_query"),
            serde_json::Value::String(search),
        );
        action_map.insert(
            String::from("search_kind"),
            serde_json::Value::String(search_kind.to_string()),
        );

        action_map.insert(String::from("target"), serde_json::Value::String(target));
        action_map.insert(
            String::from("which"),
            serde_json::Value::Number(serde_json::Number::from(which)),
        );

        let action = serde_json::Value::Object(action_map);

        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "alert",
                "server_action",
                action,
                "application/json",
                None,
                None,
                "alert_result",
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        }
    }

    async fn focus(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        let (target, search_query_str) = crate::client::scope::parse_scoped_query(search);

        let search_query = ElementSearchQuery {
            search_query: search_query_str,
            target,
            search_kind,
            which,
            result_format: SearchResultFormat::Element,
        };

        match self
            .scroll_to(
                window,
                search_query.search_query.to_owned(),
                search_query.search_kind.to_owned(),
                search_query.which.to_owned(),
                behaviour.to_owned(),
            )
            .await
        {
            Ok(_) => {
                let search_query_json = match serde_json::value::to_value(search_query.to_owned()) {
                    Ok(result) => result,
                    Err(e) => return Err(ProductOSError::GenericError(format!("{}", e))),
                };

                let behaviour_kind_json =
                    match serde_json::value::to_value(behaviour.kind.to_owned()) {
                        Ok(result) => result,
                        Err(e) => return Err(ProductOSError::GenericError(format!("{}", e))),
                    };

                let wait_time = product_os_random::RandomGenerator::get_random_usize_one_time(
                    behaviour.waiting_range.start,
                    behaviour.waiting_range.end,
                    &mut None::<product_os_random::RNG>,
                );

                let mut action_map = serde_json::Map::new();

                action_map.insert(String::from("search"), search_query_json);
                action_map.insert(String::from("behaviour_kind"), behaviour_kind_json);
                action_map.insert(
                    String::from("wait_time"),
                    serde_json::Value::Number(serde_json::Number::from(wait_time)),
                );

                let action = serde_json::Value::Object(action_map);

                match self
                    .send_message_to_window_socket_and_get_result(
                        window,
                        "focus",
                        "server_action",
                        action,
                        "application/json",
                        None,
                        None,
                        "focus_done",
                    )
                    .await
                {
                    Ok(_) => Ok(()),
                    Err(e) => Err(e),
                }
            }
            Err(e) => Err(e),
        }
    }

    async fn scroll_to(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        let (target, search_query_str) = crate::client::scope::parse_scoped_query(search);

        let search_query = ElementSearchQuery {
            search_query: search_query_str,
            target,
            search_kind,
            which,
            result_format: SearchResultFormat::Element,
        };

        let search_query_json = match serde_json::value::to_value(search_query.to_owned()) {
            Ok(result) => result,
            Err(e) => return Err(ProductOSError::GenericError(format!("{}", e))),
        };

        let behaviour_kind_json = match serde_json::value::to_value(behaviour.kind.to_owned()) {
            Ok(result) => result,
            Err(e) => return Err(ProductOSError::GenericError(format!("{}", e))),
        };

        let wait_time = product_os_random::RandomGenerator::get_random_usize_one_time(
            behaviour.waiting_range.start,
            behaviour.waiting_range.end,
            &mut None::<product_os_random::RNG>,
        );

        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "position",
                "server_action",
                search_query_json.to_owned(),
                "application/json",
                None,
                None,
                "position_result",
            )
            .await
        {
            Ok(result) => {
                let position = match result.data {
                    Value::Object(map) => SocketClient::get_position_data(map),
                    _ => {
                        return Err(ProductOSError::GenericError(String::from(
                            "Invalid response for is visible check",
                        )))
                    }
                };

                let mut action_map = serde_json::Map::new();

                action_map.insert(
                    String::from("x"),
                    serde_json::Value::Number(serde_json::Number::from_f64(position.x).unwrap()),
                );
                action_map.insert(
                    String::from("y"),
                    serde_json::Value::Number(serde_json::Number::from_f64(position.y).unwrap()),
                );
                action_map.insert(String::from("behaviour_kind"), behaviour_kind_json);
                action_map.insert(
                    String::from("wait_time"),
                    serde_json::Value::Number(serde_json::Number::from(wait_time)),
                );

                let action = serde_json::Value::Object(action_map);

                match self
                    .send_message_to_window_socket_and_get_result(
                        window,
                        "scroll_to",
                        "server_action",
                        action,
                        "application/json",
                        None,
                        None,
                        "scroll_result",
                    )
                    .await
                {
                    Ok(_) => Ok(()),
                    Err(e) => Err(e),
                }
            }
            Err(e) => Err(e),
        }
    }

    async fn focus_on_iframe(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Err(ProductOSError::GenericError(
            "focus_on_iframe not yet implemented".into(),
        ))
    }

    async fn take_screenshot(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        _behaviour: Behaviour,
    ) -> Result<Vec<u8>, ProductOSError> {
        if self.config.kind.eq_ignore_ascii_case("webview") {
            return Err(ProductOSError::GenericError(
                "screenshot_unsupported_engine: webview".into(),
            ));
        }

        let mode = crate::screenshot::ScreenshotMode::from_search_token(search.as_str());

        match mode {
            crate::screenshot::ScreenshotMode::Full => {
                self.capture_screenshot_full(window).await.map(|c| c.png)
            }
            _ => self
                .capture_screenshot_ws(window, mode, search, search_kind, which, None)
                .await
                .map(|c| c.png),
        }
    }

    async fn take_screenshot_capture(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        _behaviour: Behaviour,
    ) -> Result<crate::screenshot::ScreenshotCapture, ProductOSError> {
        if self.config.kind.eq_ignore_ascii_case("webview") {
            return Err(ProductOSError::GenericError(
                "screenshot_unsupported_engine: webview".into(),
            ));
        }

        let mode = crate::screenshot::ScreenshotMode::from_search_token(search.as_str());

        match mode {
            crate::screenshot::ScreenshotMode::Full => self.capture_screenshot_full(window).await,
            _ => {
                self.capture_screenshot_ws(window, mode, search, search_kind, which, None)
                    .await
            }
        }
        .map(|capture| {
            let bytes = if capture.chunks.is_empty() {
                capture.png.len()
            } else {
                capture.chunks.iter().map(|c| c.png.len()).sum()
            };
            logging::log_screenshot(
                &self.log_trace,
                &capture.mode,
                bytes,
            );
            capture
        })
    }
    // --- Element interactions ---
    async fn find(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        result_format: SearchResultFormat,
    ) -> Result<ResultFormat, ProductOSError> {
        self.search(window, search, search_kind, which, result_format)
            .await
    }

    async fn find_all(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        self.search_all(window, search, search_kind, result_format)
            .await
    }

    async fn click(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
        click_strategy: crate::ClickStrategy,
    ) -> Result<(), ProductOSError> {
        logging::log_browser_action(
            &self.log_trace,
            "click",
        );
        let wait_time = product_os_random::RandomGenerator::get_random_usize_one_time(
            behaviour.waiting_range.start,
            behaviour.waiting_range.end,
            &mut None::<product_os_random::RNG>,
        );
        self.wait_for_time(window, Some(wait_time)).await;

        let (target, search) = crate::client::scope::resolve_scoped_search(search);

        let mut action_map = serde_json::Map::new();

        action_map.insert(
            String::from("search_query"),
            serde_json::Value::String(search),
        );
        action_map.insert(
            String::from("search_kind"),
            serde_json::Value::String(search_kind.to_string()),
        );

        action_map.insert(String::from("target"), serde_json::Value::String(target));
        action_map.insert(
            String::from("which"),
            serde_json::Value::Number(serde_json::Number::from(which)),
        );
        action_map.insert(
            String::from("click_strategy"),
            serde_json::Value::String(click_strategy.as_wire_str().to_string()),
        );

        let action = serde_json::Value::Object(action_map);

        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "click",
                "server_action",
                action,
                "application/json",
                None,
                None,
                "click_result",
            )
            .await
        {
            Ok(_result) => {
                // The page helper returns the DOM event dispatch result. For
                // synthetic mouse events, `false` can mean that page code
                // called preventDefault; it does not necessarily mean that
                // the handler failed. Keep the action semantics unchanged, but
                // retain the result so sign-in/navigation issues can be
                // diagnosed without logging selectors or page data.
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    async fn double_click(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        let wait_time = product_os_random::RandomGenerator::get_random_usize_one_time(
            behaviour.waiting_range.start,
            behaviour.waiting_range.end,
            &mut None::<product_os_random::RNG>,
        );
        self.wait_for_time(window, Some(wait_time)).await;

        let (target, search) = crate::client::scope::resolve_scoped_search(search);

        let mut action_map = serde_json::Map::new();

        action_map.insert(
            String::from("search_query"),
            serde_json::Value::String(search),
        );
        action_map.insert(
            String::from("search_kind"),
            serde_json::Value::String(search_kind.to_string()),
        );

        action_map.insert(String::from("target"), serde_json::Value::String(target));
        action_map.insert(
            String::from("which"),
            serde_json::Value::Number(serde_json::Number::from(which)),
        );

        let action = serde_json::Value::Object(action_map);

        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "double_click",
                "server_action",
                action,
                "application/json",
                None,
                None,
                "double_click_result",
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        }
    }

    async fn right_click(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        let wait_time = product_os_random::RandomGenerator::get_random_usize_one_time(
            behaviour.waiting_range.start,
            behaviour.waiting_range.end,
            &mut None::<product_os_random::RNG>,
        );
        self.wait_for_time(window, Some(wait_time)).await;

        let (target, search) = crate::client::scope::resolve_scoped_search(search);

        let mut action_map = serde_json::Map::new();

        action_map.insert(
            String::from("search_query"),
            serde_json::Value::String(search),
        );
        action_map.insert(
            String::from("search_kind"),
            serde_json::Value::String(search_kind.to_string()),
        );

        action_map.insert(String::from("target"), serde_json::Value::String(target));
        action_map.insert(
            String::from("which"),
            serde_json::Value::Number(serde_json::Number::from(which)),
        );

        let action = serde_json::Value::Object(action_map);

        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "right_click",
                "server_action",
                action,
                "application/json",
                None,
                None,
                "right_click_result",
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        }
    }

    async fn click_and_hold(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Err(ProductOSError::GenericError(
            "click_and_hold not yet implemented".into(),
        ))
    }

    async fn release(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Err(ProductOSError::GenericError(
            "release not yet implemented".into(),
        ))
    }

    async fn type_text(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        text: String,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        self.type_text_with_clear(window, search, search_kind, which, text, false, behaviour)
            .await
    }

    async fn type_text_with_clear(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        text: String,
        clear: bool,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        logging::log_type_action(
            &self.log_trace,
            text.len(),
        );

        let (target, search) = crate::client::scope::resolve_scoped_search(search);

        match &behaviour.kind {
            BehaviourKind::Robot => {
                let wait_time = product_os_random::RandomGenerator::get_random_usize_one_time(
                    behaviour.waiting_range.start,
                    behaviour.waiting_range.end,
                    &mut None::<product_os_random::RNG>,
                );
                self.wait_for_time(window, Some(wait_time)).await;
            }
            BehaviourKind::Human => {
                self.click(
                    window,
                    search.to_owned(),
                    search_kind.to_owned(),
                    which,
                    behaviour.to_owned(),
                    crate::ClickStrategy::Auto,
                )
                .await?;
            }
        }

        let behaviour_kind_json = match serde_json::value::to_value(behaviour.kind.to_owned()) {
            Ok(result) => result,
            Err(e) => return Err(ProductOSError::GenericError(format!("{}", e))),
        };

        let mut action_map = serde_json::Map::new();
        action_map.insert(
            String::from("search_query"),
            serde_json::Value::String(search),
        );
        action_map.insert(
            String::from("search_kind"),
            serde_json::Value::String(search_kind.to_string()),
        );
        action_map.insert(String::from("target"), serde_json::Value::String(target));
        action_map.insert(
            String::from("which"),
            serde_json::Value::Number(serde_json::Number::from(which)),
        );
        let text_is_empty = text.is_empty();
        action_map.insert(String::from("text"), serde_json::Value::String(text));
        action_map.insert(String::from("clear"), serde_json::Value::Bool(clear));
        action_map.insert(String::from("behaviour_kind"), behaviour_kind_json);

        let action = serde_json::Value::Object(action_map);

        match self
            .send_message_to_window_socket_and_get_result(
                window,
                "type_text",
                "server_action",
                action,
                "application/json",
                None,
                None,
                "type_text_result",
            )
            .await
        {
            Ok(result)
                if result.instruction_type == "type_text_result"
                    && result
                        .data
                        .as_str()
                        .is_some_and(|value| text_is_empty || !value.is_empty()) =>
            {
                Ok(())
            }
            Ok(_) => Err(ProductOSError::GenericError(
                "browser did not confirm text entry".into(),
            )),
            Err(e) => Err(e),
        }
    }

    async fn select_by_visible_text(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        text: String,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match &behaviour.kind {
            BehaviourKind::Robot => {
                match self
                    .search(
                        window,
                        search.to_owned(),
                        search_kind.to_owned(),
                        which,
                        SearchResultFormat::Element,
                    )
                    .await
                {
                    Ok(select_result) => match select_result {
                        ResultFormat::Element(select_result) => {
                            match select_result
                                .search_all(
                                    search.to_owned() + " " + "option",
                                    search_kind.to_owned(),
                                    SearchResultFormat::Element,
                                )
                                .await
                            {
                                Ok(results) => {
                                    let child_counter = 1;

                                    for result in results {
                                        match result {
                                                ResultFormat::Element(option) => {
                                                    match option.text() {
                                                        None => {}
                                                        Some(option_text) => {
                                                            if option_text == text {
                                                                let (target, search) = crate::client::scope::resolve_scoped_search(search);

                                                                let search_option = search.to_owned() + " option:nth-child(" + child_counter.to_string().as_str() + ")";

                                                                let mut action_map = serde_json::Map::new();

                                                                action_map.insert(String::from("search_query"), serde_json::Value::String(search_option.to_owned()));
                                                                action_map.insert(String::from("search_kind"), serde_json::Value::String(search_kind.to_string()));

                                                                action_map.insert(String::from("target"), serde_json::Value::String(target.to_owned()));
                                                                action_map.insert(String::from("which"), serde_json::Value::Number(serde_json::Number::from(which)));

                                                                let action = serde_json::Value::Object(action_map);

                                                                return match self.send_message_to_window_socket_and_get_result(window, "select_set", "server_action", action, "application/json", None, None, "select_set_result").await {
                                                                    Ok(_) => Ok(()),
                                                                    Err(e) => Err(e)
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                                _ => return Err(ProductOSError::GenericError(String::from("Different result format for option received and unexpected")))
                                            }
                                    }

                                    Err(ProductOSError::GenericError(String::from(
                                        "Select option not found",
                                    )))
                                }
                                Err(e) => Err(e),
                            }
                        }
                        _ => Err(ProductOSError::GenericError(String::from(
                            "Different result format received and unexpected",
                        ))),
                    },
                    Err(e) => Err(e),
                }
            }
            BehaviourKind::Human => {
                match self
                    .click(
                        window,
                        search.to_owned(),
                        search_kind.to_owned(),
                        which,
                        behaviour.to_owned(),
                        crate::ClickStrategy::Auto,
                    )
                    .await
                {
                    Ok(_) => {
                        let wait_time =
                            product_os_random::RandomGenerator::get_random_usize_one_time(
                                behaviour.typing_range.start,
                                behaviour.typing_range.end,
                                &mut None::<product_os_random::RNG>,
                            );
                        self.wait_for_time(window, Some(wait_time)).await;
                        match self
                            .search(
                                window,
                                search.to_owned(),
                                search_kind.to_owned(),
                                which,
                                SearchResultFormat::Element,
                            )
                            .await
                        {
                            Ok(select_result) => match select_result {
                                ResultFormat::Element(select_result) => {
                                    match select_result
                                        .search_all(
                                            search.to_owned() + " " + "option",
                                            search_kind.to_owned(),
                                            SearchResultFormat::Element,
                                        )
                                        .await
                                    {
                                        Ok(results) => {
                                            let child_counter = 1;

                                            for result in results {
                                                match result {
                                                        ResultFormat::Element(option) => {
                                                            match option.text() {
                                                                None => {}
                                                                Some(option_text) => {
                                                                    if option_text == text {
                                                                        let (target, search) = crate::client::scope::resolve_scoped_search(search);

                                                                        let search_option = search.to_owned() + " option:nth-child(" + child_counter.to_string().as_str() + ")";

                                                                        let mut action_map = serde_json::Map::new();

                                                                        action_map.insert(String::from("search_query"), serde_json::Value::String(search_option.to_owned()));
                                                                        action_map.insert(String::from("search_kind"), serde_json::Value::String(search_kind.to_string()));

                                                                        action_map.insert(String::from("target"), serde_json::Value::String(target.to_owned()));
                                                                        action_map.insert(String::from("which"), serde_json::Value::Number(serde_json::Number::from(which)));

                                                                        let action = serde_json::Value::Object(action_map);

                                                                        return match self.send_message_to_window_socket_and_get_result(window, "select_click", "server_action", action, "application/json", None, None, "select_click_result").await {
                                                                            Ok(_) => Ok(()),
                                                                            Err(e) => Err(e)
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        _ => return Err(ProductOSError::GenericError(String::from("Different result format for option received and unexpected")))
                                                    }
                                            }

                                            Err(ProductOSError::GenericError(String::from(
                                                "Select option not found",
                                            )))
                                        }
                                        Err(e) => Err(e),
                                    }
                                }
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Different result format received and unexpected",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(e),
                }
            }
        }
    }

    async fn select_by_value(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        value: String,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match &behaviour.kind {
            BehaviourKind::Robot => {
                match self
                    .search(
                        window,
                        search.to_owned(),
                        search_kind.to_owned(),
                        which,
                        SearchResultFormat::Element,
                    )
                    .await
                {
                    Ok(select_result) => match select_result {
                        ResultFormat::Element(select_result) => {
                            match select_result
                                .search_all(
                                    search.to_owned() + " " + "option",
                                    search_kind.to_owned(),
                                    SearchResultFormat::Element,
                                )
                                .await
                            {
                                Ok(results) => {
                                    let child_counter = 1;

                                    for result in results {
                                        match result {
                                                ResultFormat::Element(option) => {
                                                    match option.value() {
                                                        None => {}
                                                        Some(option_value) => {
                                                            if option_value == value {
                                                                let (target, search) = crate::client::scope::resolve_scoped_search(search);

                                                                let search_option = search.to_owned() + " option:nth-child(" + child_counter.to_string().as_str() + ")";

                                                                let mut action_map = serde_json::Map::new();

                                                                action_map.insert(String::from("search_query"), serde_json::Value::String(search_option.to_owned()));
                                                                action_map.insert(String::from("search_kind"), serde_json::Value::String(search_kind.to_string()));

                                                                action_map.insert(String::from("target"), serde_json::Value::String(target.to_owned()));
                                                                action_map.insert(String::from("which"), serde_json::Value::Number(serde_json::Number::from(which)));

                                                                let action = serde_json::Value::Object(action_map);

                                                                return match self.send_message_to_window_socket_and_get_result(window, "select_set", "server_action", action, "application/json", None, None, "select_set_result").await {
                                                                    Ok(_) => Ok(()),
                                                                    Err(e) => Err(e)
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                                _ => return Err(ProductOSError::GenericError(String::from("Different result format for option received and unexpected")))
                                            }
                                    }

                                    Err(ProductOSError::GenericError(String::from(
                                        "Select option not found",
                                    )))
                                }
                                Err(e) => Err(e),
                            }
                        }
                        _ => Err(ProductOSError::GenericError(String::from(
                            "Different result format received and unexpected",
                        ))),
                    },
                    Err(e) => Err(e),
                }
            }
            BehaviourKind::Human => {
                match self
                    .click(
                        window,
                        search.to_owned(),
                        search_kind.to_owned(),
                        which,
                        behaviour.to_owned(),
                        crate::ClickStrategy::Auto,
                    )
                    .await
                {
                    Ok(_) => {
                        let wait_time =
                            product_os_random::RandomGenerator::get_random_usize_one_time(
                                behaviour.typing_range.start,
                                behaviour.typing_range.end,
                                &mut None::<product_os_random::RNG>,
                            );
                        self.wait_for_time(window, Some(wait_time)).await;
                        match self
                            .search(
                                window,
                                search.to_owned(),
                                search_kind.to_owned(),
                                which,
                                SearchResultFormat::Element,
                            )
                            .await
                        {
                            Ok(select_result) => match select_result {
                                ResultFormat::Element(select_result) => {
                                    match select_result
                                        .search_all(
                                            search.to_owned() + " " + "option",
                                            search_kind.to_owned(),
                                            SearchResultFormat::Element,
                                        )
                                        .await
                                    {
                                        Ok(results) => {
                                            let child_counter = 1;

                                            for result in results {
                                                match result {
                                                        ResultFormat::Element(option) => {
                                                            match option.value() {
                                                                None => {}
                                                                Some(option_value) => {
                                                                    if option_value == value {
                                                                        let (target, search) = crate::client::scope::resolve_scoped_search(search);

                                                                        let search_option = search.to_owned() + " option:nth-child(" + child_counter.to_string().as_str() + ")";

                                                                        let mut action_map = serde_json::Map::new();

                                                                        action_map.insert(String::from("search_query"), serde_json::Value::String(search_option.to_owned()));
                                                                        action_map.insert(String::from("search_kind"), serde_json::Value::String(search_kind.to_string()));

                                                                        action_map.insert(String::from("target"), serde_json::Value::String(target.to_owned()));
                                                                        action_map.insert(String::from("which"), serde_json::Value::Number(serde_json::Number::from(which)));

                                                                        let action = serde_json::Value::Object(action_map);

                                                                        return match self.send_message_to_window_socket_and_get_result(window, "select_click", "server_action", action, "application/json", None, None, "select_click_result").await {
                                                                            Ok(_) => Ok(()),
                                                                            Err(e) => Err(e)
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        _ => return Err(ProductOSError::GenericError(String::from("Different result format for option received and unexpected")))
                                                    }
                                            }

                                            Err(ProductOSError::GenericError(String::from(
                                                "Select option not found",
                                            )))
                                        }
                                        Err(e) => Err(e),
                                    }
                                }
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Different result format received and unexpected",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(e),
                }
            }
        }
    }

    async fn select_by_position(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        position: i64,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        match &behaviour.kind {
            BehaviourKind::Robot => {
                match self
                    .search(
                        window,
                        search.to_owned(),
                        search_kind.to_owned(),
                        which,
                        SearchResultFormat::Element,
                    )
                    .await
                {
                    Ok(select_result) => match select_result {
                        ResultFormat::Element(select_result) => match i8::try_from(position) {
                            Ok(pos) => {
                                match select_result
                                    .search(
                                        search.to_owned() + " " + "option",
                                        search_kind.to_owned(),
                                        pos.to_owned(),
                                        SearchResultFormat::Element,
                                    )
                                    .await
                                {
                                    Ok(_) => {
                                        let (target, search) =
                                            crate::client::scope::resolve_scoped_search(search);

                                        let search_option = search.to_owned()
                                            + " option:nth-child("
                                            + pos.to_string().as_str()
                                            + ")";

                                        let mut action_map = serde_json::Map::new();

                                        action_map.insert(
                                            String::from("search_query"),
                                            serde_json::Value::String(search_option.to_owned()),
                                        );
                                        action_map.insert(
                                            String::from("search_kind"),
                                            serde_json::Value::String(search_kind.to_string()),
                                        );

                                        action_map.insert(
                                            String::from("target"),
                                            serde_json::Value::String(target.to_owned()),
                                        );
                                        action_map.insert(
                                            String::from("which"),
                                            serde_json::Value::Number(serde_json::Number::from(
                                                which,
                                            )),
                                        );

                                        let action = serde_json::Value::Object(action_map);

                                        return match self
                                            .send_message_to_window_socket_and_get_result(
                                                window,
                                                "select_set",
                                                "server_action",
                                                action,
                                                "application/json",
                                                None,
                                                None,
                                                "select_set_result",
                                            )
                                            .await
                                        {
                                            Ok(_) => Ok(()),
                                            Err(e) => Err(e),
                                        };
                                    }
                                    Err(e) => Err(e),
                                }
                            }
                            Err(e) => Err(ProductOSError::GenericError(format!("{}", e))),
                        },
                        _ => Err(ProductOSError::GenericError(String::from(
                            "Different result format received and unexpected",
                        ))),
                    },
                    Err(e) => Err(e),
                }
            }
            BehaviourKind::Human => {
                match self
                    .click(
                        window,
                        search.to_owned(),
                        search_kind.to_owned(),
                        which,
                        behaviour.to_owned(),
                        crate::ClickStrategy::Auto,
                    )
                    .await
                {
                    Ok(_) => {
                        let wait_time =
                            product_os_random::RandomGenerator::get_random_usize_one_time(
                                behaviour.typing_range.start,
                                behaviour.typing_range.end,
                                &mut None::<product_os_random::RNG>,
                            );
                        self.wait_for_time(window, Some(wait_time)).await;
                        match self
                            .search(
                                window,
                                search.to_owned(),
                                search_kind.to_owned(),
                                which,
                                SearchResultFormat::Element,
                            )
                            .await
                        {
                            Ok(select_result) => match select_result {
                                ResultFormat::Element(select_result) => {
                                    match i8::try_from(position) {
                                        Ok(pos) => {
                                            match select_result
                                                .search(
                                                    search.to_owned() + " " + "option",
                                                    search_kind.to_owned(),
                                                    pos.to_owned(),
                                                    SearchResultFormat::Element,
                                                )
                                                .await
                                            {
                                                Ok(_) => {
                                                    let (target, search) =
                                                        crate::client::scope::resolve_scoped_search(
                                                            search,
                                                        );

                                                    let search_option = search.to_owned()
                                                        + " option:nth-child("
                                                        + pos.to_string().as_str()
                                                        + ")";

                                                    let mut action_map = serde_json::Map::new();

                                                    action_map.insert(
                                                        String::from("search_query"),
                                                        serde_json::Value::String(
                                                            search_option.to_owned(),
                                                        ),
                                                    );
                                                    action_map.insert(
                                                        String::from("search_kind"),
                                                        serde_json::Value::String(
                                                            search_kind.to_string(),
                                                        ),
                                                    );

                                                    action_map.insert(
                                                        String::from("target"),
                                                        serde_json::Value::String(
                                                            target.to_owned(),
                                                        ),
                                                    );
                                                    action_map.insert(
                                                        String::from("which"),
                                                        serde_json::Value::Number(
                                                            serde_json::Number::from(which),
                                                        ),
                                                    );

                                                    let action =
                                                        serde_json::Value::Object(action_map);

                                                    return match self.send_message_to_window_socket_and_get_result(window, "select_click", "server_action", action, "application/json", None, None, "select_click_result").await {
                                                            Ok(_) => Ok(()),
                                                            Err(e) => Err(e)
                                                        };
                                                }
                                                Err(e) => Err(e),
                                            }
                                        }
                                        Err(e) => {
                                            Err(ProductOSError::GenericError(format!("{}", e)))
                                        }
                                    }
                                }
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Different result format received and unexpected",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(e),
                }
            }
        }
    }

    async fn select_by_xpath(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _xpath_bracket_query: String,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Err(ProductOSError::GenericError(
            "select_by_xpath not yet implemented".into(),
        ))
    }

    async fn forward(&self, window: &WindowSelect) -> Result<(), ProductOSError> {
        match &self.socket_server {
            None => {
                let error = "No browser ready or available".to_string();
                return Err(ProductOSError::GenericError(error));
            }
            Some(socket_server) => {
                let window_id = match self.get_window_id(window) {
                    Ok(w) => w,
                    Err(e) => return Err(e),
                };
                match socket_server
                    .send_message_to_window_socket(
                        window_id.clone(),
                        "forward",
                        "server_action",
                        serde_json::Value::Null,
                        "text/plain",
                        None,
                        None,
                    )
                    .await
                {
                    Ok(_) => Ok(()),
                    Err(e) => Err(e),
                }
            }
        }
    }

    async fn back(&self, window: &WindowSelect) -> Result<(), ProductOSError> {
        match &self.socket_server {
            None => {
                let error = "No browser ready or available".to_string();
                return Err(ProductOSError::GenericError(error));
            }
            Some(socket_server) => {
                let window_id = match self.get_window_id(window) {
                    Ok(w) => w,
                    Err(e) => return Err(e),
                };
                match socket_server
                    .send_message_to_window_socket(
                        window_id.clone(),
                        "back",
                        "server_action",
                        serde_json::Value::Null,
                        "text/plain",
                        None,
                        None,
                    )
                    .await
                {
                    Ok(_) => Ok(()),
                    Err(e) => Err(e),
                }
            }
        }
    }

    async fn refresh(&self, window: &WindowSelect) -> Result<(), ProductOSError> {
        match &self.socket_server {
            None => {
                let error = "No browser ready or available".to_string();
                return Err(ProductOSError::GenericError(error));
            }
            Some(socket_server) => {
                let window_id = match self.get_window_id(window) {
                    Ok(w) => w,
                    Err(e) => return Err(e),
                };
                match socket_server
                    .send_message_to_window_socket(
                        window_id.clone(),
                        "refresh",
                        "server_action",
                        serde_json::Value::Null,
                        "text/plain",
                        None,
                        None,
                    )
                    .await
                {
                    Ok(_) => {}
                    Err(e) => return Err(e),
                }
                if !self
                    .wait_for_window_socket(window, Duration::from_secs(25))
                    .await
                {
                    let detail = self
                        .socket_server
                        .as_ref()
                        .map(|server| server.transport_unavailable_message(window_id.as_str()))
                        .unwrap_or_else(|| {
                            "automation transport unavailable: socket server missing".into()
                        });
                    return Err(ProductOSError::GenericError(detail));
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
                Ok(())
            }
        }
    }

    async fn open(&self, window: &WindowSelect, url: String) -> Result<(), ProductOSError> {
        match &self.socket_server {
            None => {
                let error = "No browser ready or available".to_string();
                return Err(ProductOSError::GenericError(error));
            }
            Some(socket_server) => {
                match self
                    .send_message_to_window_socket_and_get_result(
                        window,
                        "open_url",
                        "server_action",
                        serde_json::Value::String(url),
                        "text/plain",
                        None,
                        None,
                        "open_url_result",
                    )
                    .await
                {
                    Ok(result) => match result.data {
                        Value::String(new_window) => {
                            match self.active_window.try_lock_for(Duration::from_secs(10)) {
                                None => {
                                    return Err(ProductOSError::GenericError(String::from(
                                        "Problem locking active window",
                                    )))
                                }
                                Some(mut active_window) => {
                                    active_window.replace(new_window.to_owned());
                                    socket_server.set_visible_window_socket(new_window.as_str())?;
                                }
                            }
                            // `get_windows()` reads the client's local registry. Track the
                            // returned tab name immediately so callers can authorize it even
                            // before its first page transport has registered with the server.
                            self.merge_window_id(new_window.as_str())?;
                            // `open_url_result` confirms that a page requested a new tab, but
                            // that tab's injected automation socket registers asynchronously.
                            // Wait for its transport before Response::open_window asks it for
                            // page content, avoiding a race with socket registration.
                            let new_window_select = WindowSelect::Id(new_window.clone());
                            if !self
                                .wait_for_window_socket(&new_window_select, Duration::from_secs(25))
                                .await
                            {
                                let detail = socket_server
                                    .transport_unavailable_message(new_window.as_str());
                                return Err(ProductOSError::GenericError(format!(
                                    "new tab opened but its automation transport did not become ready: {detail}"
                                )));
                            }
                            tokio::time::sleep(Duration::from_millis(500)).await;
                            Ok(())
                        }
                        Value::Object(result)
                            if result.get("opened").and_then(Value::as_bool) == Some(false) =>
                        {
                            Err(ProductOSError::GenericError(
                                "browser denied opening a new tab".into(),
                            ))
                        }
                        _ => Err(ProductOSError::GenericError(String::from(
                            "Not a valid window option",
                        ))),
                    },
                    Err(e) => Err(e),
                }
            }
        }
    }

    async fn close(&self, window: &WindowSelect) -> Result<(), ProductOSError> {
        match &self.socket_server {
            None => {
                let error = "No browser ready or available".to_string();
                return Err(ProductOSError::GenericError(error));
            }
            Some(socket_server) => {
                match self
                    .send_message_to_window_socket_and_get_result(
                        window,
                        "close_window",
                        "server_action",
                        serde_json::Value::Null,
                        "text/plain",
                        None,
                        None,
                        "confirm_closed_window",
                    )
                    .await
                {
                    Ok(result) => match self.active_window.try_lock_for(Duration::new(10, 0)) {
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Unable to get lock on active window",
                            )))
                        }
                        Some(active_window) => {
                            let window = match self.get_window_id(window) {
                                Ok(w) => w,
                                Err(_) => String::from("no_window_id"),
                            };

                            let active_window = match &*active_window {
                                None => String::from("no_active_window_id"),
                                Some(w) => w.to_owned(),
                            };

                            if window == *active_window {
                                match result.data {
                                    Value::String(parent_window) => {
                                        match self
                                            .active_window
                                            .try_lock_for(Duration::from_secs(10))
                                        {
                                            None => Err(ProductOSError::GenericError(
                                                String::from("Problem locking active window"),
                                            )),
                                            Some(mut active_window) => {
                                                active_window.replace(parent_window.to_owned());
                                                match socket_server.set_visible_window_socket(
                                                    parent_window.as_str(),
                                                ) {
                                                    Ok(_) => Ok(()),
                                                    Err(e) => Err(e),
                                                }
                                            }
                                        }
                                    }
                                    _ => Err(ProductOSError::GenericError(String::from(
                                        "Not a valid window option",
                                    ))),
                                }
                            } else {
                                Ok(())
                            }
                        }
                    },
                    Err(e) => Err(e),
                }
            }
        }
    }

    async fn switch(&self, window: &WindowSelect) -> Result<(), ProductOSError> {
        match self.has_window(window) {
            Ok(has_window) => {
                if has_window {
                    let resolved_id = match window {
                        WindowSelect::Visible => self.get_window_id(window)?,
                        WindowSelect::Id(id) => id.clone(),
                        WindowSelect::Count(position) => self
                            .get_windows()?
                            .get(*position as usize)
                            .cloned()
                            .ok_or_else(|| {
                                ProductOSError::GenericError(format!(
                                    "Window for switch not found from position: {:?}",
                                    window
                                ))
                            })?,
                    };
                    match self.active_window.try_lock_for(Duration::new(10, 0)) {
                        None => Err(ProductOSError::GenericError(format!(
                            "Unable to lock and get active window: {:?}",
                            window
                        ))),
                        Some(mut active_window) => {
                            active_window.replace(resolved_id.clone());
                            if let Some(socket_server) = &self.socket_server {
                                socket_server.set_visible_window_socket(resolved_id.as_str())?;
                            }
                            Ok(())
                        }
                    }
                } else {
                    Err(ProductOSError::GenericError(format!(
                        "Window for switch not found: {:?}",
                        window
                    )))
                }
            }
            Err(e) => Err(e),
        }
    }

    async fn is_visible(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        _behaviour: Behaviour,
    ) -> Result<bool, ProductOSError> {
        match &self.socket_server {
            None => {
                let error = "No browser ready or available".to_string();
                return Err(ProductOSError::GenericError(error));
            }
            Some(_socket_server) => {
                let (target, search_query_str) = crate::client::scope::parse_scoped_query(search);

                let search_query = ElementSearchQuery {
                    search_query: search_query_str,
                    target,
                    search_kind,
                    which,
                    result_format: SearchResultFormat::Element,
                };

                match serde_json::value::to_value(search_query.to_owned()) {
                    Ok(search_query_json) => {
                        match self
                            .send_message_to_window_socket_and_get_result(
                                window,
                                "is_visible",
                                "server_action",
                                search_query_json,
                                "application/json",
                                None,
                                None,
                                "visible_result",
                            )
                            .await
                        {
                            Ok(result) => match result.data {
                                Value::Bool(b) => Ok(b),
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Invalid response for is visible check",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(ProductOSError::GenericError(format!("{}", e))),
                }
            }
        }
    }

    async fn is_on_screen(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        _behaviour: Behaviour,
    ) -> Result<bool, ProductOSError> {
        match &self.socket_server {
            None => {
                let error = "No browser ready or available".to_string();
                return Err(ProductOSError::GenericError(error));
            }
            Some(_socket_server) => {
                let (target, search_query_str) = crate::client::scope::parse_scoped_query(search);

                let search_query = ElementSearchQuery {
                    search_query: search_query_str,
                    target,
                    search_kind,
                    which,
                    result_format: SearchResultFormat::Element,
                };

                match serde_json::value::to_value(search_query.to_owned()) {
                    Ok(search_query_json) => {
                        match self
                            .send_message_to_window_socket_and_get_result(
                                window,
                                "is_on_screen",
                                "server_action",
                                search_query_json,
                                "application/json",
                                None,
                                None,
                                "on_screen_result",
                            )
                            .await
                        {
                            Ok(result) => match result.data {
                                Value::Bool(b) => Ok(b),
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Invalid response for is visible check",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(ProductOSError::GenericError(format!("{}", e))),
                }
            }
        }
    }

    async fn is_selected(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        _behaviour: Behaviour,
    ) -> Result<bool, ProductOSError> {
        match &self.socket_server {
            None => {
                let error = "No browser ready or available".to_string();
                return Err(ProductOSError::GenericError(error));
            }
            Some(_socket_server) => {
                let (target, search_query_str) = crate::client::scope::parse_scoped_query(search);

                let search_query = ElementSearchQuery {
                    search_query: search_query_str,
                    target,
                    search_kind,
                    which,
                    result_format: SearchResultFormat::Element,
                };

                match serde_json::value::to_value(search_query.to_owned()) {
                    Ok(search_query_json) => {
                        match self
                            .send_message_to_window_socket_and_get_result(
                                window,
                                "is_selected",
                                "server_action",
                                search_query_json,
                                "application/json",
                                None,
                                None,
                                "selected_result",
                            )
                            .await
                        {
                            Ok(result) => match result.data {
                                Value::Bool(b) => Ok(b),
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Invalid response for is visible check",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(ProductOSError::GenericError(format!("{}", e))),
                }
            }
        }
    }

    async fn is_clickable(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        _behaviour: Behaviour,
    ) -> Result<bool, ProductOSError> {
        match &self.socket_server {
            None => {
                let error = "No browser ready or available".to_string();
                return Err(ProductOSError::GenericError(error));
            }
            Some(_socket_server) => {
                let (target, search_query_str) = crate::client::scope::parse_scoped_query(search);

                let search_query = ElementSearchQuery {
                    search_query: search_query_str,
                    target,
                    search_kind,
                    which,
                    result_format: SearchResultFormat::Element,
                };

                match serde_json::value::to_value(search_query.to_owned()) {
                    Ok(search_query_json) => {
                        match self
                            .send_message_to_window_socket_and_get_result(
                                window,
                                "is_clickable",
                                "server_action",
                                search_query_json,
                                "application/json",
                                None,
                                None,
                                "clickable_result",
                            )
                            .await
                        {
                            Ok(result) => match result.data {
                                Value::Bool(b) => Ok(b),
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Invalid response for is visible check",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(ProductOSError::GenericError(format!("{}", e))),
                }
            }
        }
    }

    async fn is_enabled(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        _behaviour: Behaviour,
    ) -> Result<bool, ProductOSError> {
        match &self.socket_server {
            None => {
                let error = "No browser ready or available".to_string();
                return Err(ProductOSError::GenericError(error));
            }
            Some(_socket_server) => {
                let (target, search_query_str) = crate::client::scope::parse_scoped_query(search);

                let search_query = ElementSearchQuery {
                    search_query: search_query_str,
                    target,
                    search_kind,
                    which,
                    result_format: SearchResultFormat::Element,
                };

                match serde_json::value::to_value(search_query.to_owned()) {
                    Ok(search_query_json) => {
                        match self
                            .send_message_to_window_socket_and_get_result(
                                window,
                                "is_enabled",
                                "server_action",
                                search_query_json,
                                "application/json",
                                None,
                                None,
                                "enabled_result",
                            )
                            .await
                        {
                            Ok(result) => match result.data {
                                Value::Bool(b) => Ok(b),
                                _ => Err(ProductOSError::GenericError(String::from(
                                    "Invalid response for is visible check",
                                ))),
                            },
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(ProductOSError::GenericError(format!("{}", e))),
                }
            }
        }
    }
    // --- Tab sync and status ---
    async fn sync_tab_registry(&self) -> Result<Vec<String>, ProductOSError> {
        let visible_session_ready = self
            .socket_server
            .as_ref()
            .and_then(|socket_server| {
                self.get_window_id(&WindowSelect::Visible)
                    .ok()
                    .map(|window_id| socket_server.is_session_ready(window_id.as_str()))
            })
            .unwrap_or(false);

        // A just-opened tab can become the visible window before its automation
        // socket has registered. Querying it in that gap sends a request without
        // a socket instance/message counter. Use the browser client's local tab
        // registry until the new window reaches the normal ready state.
        if visible_session_ready {
            if let Ok(result) = self
                .send_message_to_window_socket_and_get_result(
                    &WindowSelect::Visible,
                    "get_windows",
                    "server_action",
                    Value::Null,
                    "application/json",
                    None,
                    None,
                    "confirm_windows",
                )
                .await
            {
                if let Value::Array(wins) = result.data {
                    for win in wins {
                        if let Value::String(w) = win {
                            self.merge_window_id(&w)?;
                        }
                    }
                }
            }
        }

        if let Some(socket_server) = &self.socket_server {
            for id in socket_server.list_registered_window_ids() {
                self.merge_window_id(&id)?;
            }
        }

        self.get_windows()
    }

    async fn follow_newest_tab_after_click(
        &self,
        windows_before: &[String],
        timeout_ms: u64,
    ) -> Result<Option<String>, ProductOSError> {
        use std::collections::HashSet;

        let deadline =
            std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms.max(500));
        let before_set: HashSet<String> = windows_before.iter().cloned().collect();

        while std::time::Instant::now() < deadline {
            let current = self.sync_tab_registry().await.unwrap_or_default();
            let new_ids: Vec<String> = current
                .iter()
                .filter(|id| !before_set.contains(*id))
                .cloned()
                .collect();

            let target = if !new_ids.is_empty() {
                new_ids.last().cloned()
            } else if current.len() > windows_before.len() {
                current.last().cloned()
            } else {
                None
            };

            if let Some(ref id) = target {
                self.switch(&WindowSelect::Id(id.clone())).await?;
                let _ = self
                    .wait_for_window_socket(
                        &WindowSelect::Visible,
                        std::time::Duration::from_secs(30),
                    )
                    .await;
                return Ok(target);
            }

            if self
                .wait_for_window_socket(
                    &WindowSelect::Visible,
                    std::time::Duration::from_millis(400),
                )
                .await
            {
                if let Ok(visible_id) = self.get_window_id(&WindowSelect::Visible) {
                    if self
                        .get_last_live_window_url(&WindowSelect::Visible)
                        .is_some()
                    {
                        return Ok(Some(visible_id));
                    }
                }
            }

            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }

        Ok(None)
    }

    fn get_client_status(&self) -> Result<BrowserClientStatus, ProductOSError> {
        match self.browser_status.try_lock_for(Duration::from_secs(10)) {
            None => Err(ProductOSError::GenericError(String::from(
                "Unable to get client status",
            ))),
            Some(status) => Ok(status.to_owned()),
        }
    }
}
