use crate::config::{Browser, NetworkProxy};
use crate::config::{ShadowMode, SHADOW_OFFSCREEN_X, SHADOW_OFFSCREEN_Y};
use crate::engine::shadow_window::is_offscreen;
use crate::engine::{Engine, EngineProcess};
use product_os_utilities::ProductOSError;
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::{Window, WindowBuilder};
use wry::{ProxyConfig, ProxyEndpoint, WebViewBuilder};

#[derive(Default)]
pub struct WebView {
    agent: String,
    proxy: Option<ProxyConfig>,
    window: Option<Window>,
}

impl WebView {
    pub fn run_browser(
        agent: String,
        proxy_config: Option<ProxyConfig>,
        config: Option<crate::config::Browser>,
    ) {
        let config = match config {
            None => crate::config::Browser::default(),
            Some(config) => config,
        };

        let event_loop = EventLoop::new();
        let offscreen = is_offscreen(&config);
        let mut builder = WindowBuilder::new()
            .with_inner_size(LogicalSize::new(1280.0, 720.0))
            .with_maximized(false);
        if offscreen {
            builder = builder
                .with_visible(false)
                .with_position(PhysicalPosition::new(
                    SHADOW_OFFSCREEN_X,
                    SHADOW_OFFSCREEN_Y,
                ));
        }
        let window = builder.build(&event_loop).unwrap();

        if !offscreen {
            window.set_maximized(true);
        }

        let mut webview_builder = WebViewBuilder::new()
            .with_url(config.resolved_startup_url())
            .with_user_agent(agent.to_owned());

        match &proxy_config {
            None => {}
            Some(proxy_config) => {
                webview_builder = webview_builder.with_proxy_config(proxy_config.to_owned());
            }
        }

        #[cfg(any(
            target_os = "windows",
            target_os = "macos",
            target_os = "ios",
            target_os = "android"
        ))]
        let webview = webview_builder.build(&window).unwrap();
        #[cfg(not(any(
            target_os = "windows",
            target_os = "macos",
            target_os = "ios",
            target_os = "android"
        )))]
        let webview = {
            use tao::platform::unix::WindowExtUnix;
            use wry::WebViewBuilderExtUnix;
            let vbox = window.default_vbox().unwrap();
            webview_builder.build_gtk(vbox).unwrap()
        };

        if config.debug && config.shadow_mode == ShadowMode::Visible {
            webview.open_devtools();
        }

        event_loop.run(move |event, _, control_flow| {
            *control_flow = ControlFlow::Wait;

            if let Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } = event
            {
                *control_flow = ControlFlow::Exit;
            }
        });
    }
}

impl Engine for WebView {
    fn generate(agent: String, _config: &Browser, proxy_config: &Option<NetworkProxy>) -> Self {
        let proxy_config = match proxy_config {
            None => None,
            Some(proxy_config) => {
                let proxy_endpoint = ProxyEndpoint {
                    host: proxy_config.network.host.to_owned(),
                    port: proxy_config.network.port.to_string(),
                };
                Some(ProxyConfig::Http(proxy_endpoint))
            }
        };

        Self {
            agent,
            proxy: proxy_config,
            window: None,
        }
    }

    async fn start(&self) -> Result<EngineProcess, ProductOSError> {
        Ok(EngineProcess::new_from_webview(
            self.agent.clone(),
            self.proxy.to_owned(),
        ))
    }

    async fn stop(&self, _process: EngineProcess) -> Result<(), ProductOSError> {
        // Known limitation: self.window is always None (set in generate()), so this always returns Err.
        // Fixing this would require refactoring how WebView stores/uses the window reference.
        match &self.window {
            None => Err(ProductOSError::GenericError(String::from(
                "No window available",
            ))),
            Some(_window) => Ok(()),
        }
    }
}
