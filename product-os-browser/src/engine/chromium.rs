use crate::config::{Browser, NetworkProxy, ShadowMode};
use crate::engine::shadow_window::{
    hide_after_spawn, is_offscreen, shadow_launch_args, spawn_shadow_hide_maintainer,
    user_data_dir_from_launch_args,
};
use crate::engine::{
    chromium_quiet_args, configure_engine_stdio, paths, profile_cleanup,
    should_suppress_engine_output,
};
use crate::engine::{Engine, EngineProcess};
use product_os_utilities::ProductOSError;

pub struct Chromium {
    #[allow(dead_code)]
    agent: String,
    command: String,
    args: Vec<String>,
    suppress_engine_output: bool,
    shadow_mode: ShadowMode,
    headless: bool,
    #[allow(dead_code)]
    process: Option<tokio::process::Child>,
}

impl Chromium {
    fn stealth_args(config: &Browser) -> Vec<String> {
        let mut args = vec![];

        // Consolidated --disable-features (Chromium only supports one; later values override earlier ones).
        // DiceWebSigninInterception/sync-promo features suppress the "use this account in Chrome" /
        // "turn on sync" bubbles that otherwise appear after a Google web sign-in.
        args.push("--disable-features=IsolateOrigins,site-per-process,AutofillServerCommunication,AutofillAssistant,AutofillEnableAccountWalletStorage,DiceWebSigninInterception,SigninInterceptionForChromeProfileCreation,AccountConsistency".to_string());

        // Sandbox/resource stability (headless CI); headed macOS needs GPU compositing.
        if config.headless {
            args.push("--no-sandbox".to_string());
            args.push("--disable-setuid-sandbox".to_string());
            args.push("--disable-dev-shm-usage".to_string());
            args.push("--disable-gpu".to_string());
        }

        // Window/rendering realism
        let offscreen = is_offscreen(config);
        let width = if offscreen {
            config.stealth_window_width.unwrap_or(1280)
        } else {
            config.stealth_window_width.unwrap_or(1920)
        };
        let height = if offscreen {
            config.stealth_window_height.unwrap_or(720)
        } else {
            config.stealth_window_height.unwrap_or(1080)
        };
        args.push(format!("--window-size={width},{height}"));
        if offscreen {
            args.extend(shadow_launch_args());
        } else {
            args.push("--start-maximized".to_string());
        }
        args.push("--hide-scrollbars".to_string());

        // Feature disablement (reduces fingerprint surface and prevents info leaks)
        args.push("--disable-notifications".to_string());
        args.push("--disable-permissions-api".to_string());
        args.push("--deny-permission-prompts".to_string());
        args.push("--disable-popup-blocking".to_string());
        args.push("--disable-translate".to_string());
        args.push("--disable-extensions".to_string());
        args.push("--disable-component-extensions-with-background-pages".to_string());
        args.push("--disable-background-networking".to_string());
        args.push("--disable-backgrounding-occluded-windows".to_string());
        args.push("--disable-renderer-backgrounding".to_string());
        args.push("--disable-background-timer-throttling".to_string());
        args.push("--disable-sync".to_string());
        args.push("--disable-component-update".to_string());
        args.push("--disable-domain-reliability".to_string());
        args.push("--disable-client-side-phishing-detection".to_string());
        args.push("--disable-hang-monitor".to_string());

        // Media (fake devices prevent enumeration fingerprinting; fake-ui skips capture prompts)
        if config.media_capture_automation_enabled() {
            args.push("--use-fake-ui-for-media-stream".to_string());
            args.push("--use-fake-device-for-media-stream".to_string());
            args.push("--mute-audio".to_string());
        }

        // WebRTC leak prevention
        args.push("--force-webrtc-ip-handling-policy=disable_non_proxied_udp".to_string());

        // Autofill/misc
        args.push("--autoplay-policy=no-user-gesture-required".to_string());

        // HTTP/2 control (configurable)
        if config.stealth_http2_disabled.unwrap_or(false) {
            args.push("--disable-http2".to_string());
        }

        args
    }
}

impl Engine for Chromium {
    fn generate(agent: String, config: &Browser, proxy_config: &Option<NetworkProxy>) -> Self {
        let relative_path_root = paths::relative_path_root_or_dot();

        let binary_path = match config.binary_path.as_ref() {
            Some(bp) if std::path::Path::new(bp).is_absolute() || bp.starts_with('~') => bp.clone(),
            Some(bp) => {
                let mut path = relative_path_root.clone();
                path.push('/');
                path.push_str(bp.as_str());
                path
            }
            None => relative_path_root.clone() + "/chromium",
        };

        let profile_path = match config.profile_path.as_ref() {
            Some(pp) if std::path::Path::new(pp).is_absolute() || pp.starts_with('~') => pp.clone(),
            Some(pp) => {
                let mut path = relative_path_root.clone();
                path.push('/');
                path.push_str(pp.as_str());
                path
            }
            None => relative_path_root.clone() + "/profile",
        };

        let command = binary_path.to_string();

        let mut args = vec![];
        let relay_only_route = proxy_config
            .as_ref()
            .is_some_and(|proxy| proxy.enable && proxy.relay_route.is_some());

        if config.headless {
            args.push(String::from("--headless=new"));
        }

        if config.enable_dev_tools {
            args.push(String::from("--auto-open-devtools-for-tabs"));
        }

        if let Some(proxy_config) = proxy_config {
            let host = proxy_config.network.host.to_owned();
            let port = proxy_config.network.port.to_owned();
            args.push(format!(r###"--proxy-server={host}:{port}"###));
            // Route loopback (localhost / 127.0.0.1) through the MITM proxy so automation
            // scripts inject on dev servers like http://localhost:5173/.
            args.push(String::from("--proxy-bypass-list=<-loopback>"));
        }

        args.push(format!(r###"--user-data-dir={profile_path}"###));
        args.push(String::from("--no-default-browser-check"));
        args.push(String::from("--no-first-run"));
        args.push(String::from("--disable-fre"));
        args.push(String::from("--disable-restore-session-state"));
        args.push(String::from("--disable-session-crashed-bubble"));
        // Belt-and-suspenders with mark_profile_exit_clean(): suppress the "Chrome didn't shut
        // down correctly" / restore-pages bubble even if a prior run was force-killed.
        args.push(String::from("--hide-crash-restore-bubble"));

        // Suppress Chrome account/sign-in UI triggered by signing into a Google site
        // ("use this account in Chrome", "turn on sync", etc.). Chromium only honors one
        // --disable-features flag — stealth_args below replaces this when enabled, and its
        // consolidated list includes the same sign-in interception features.
        args.push(String::from("--disable-sync"));
        args.push(String::from("--no-service-autorun"));
        args.push(String::from(
            "--disable-features=DiceWebSigninInterception,SigninInterceptionForChromeProfileCreation,AccountConsistency",
        ));

        // Optional: --test-type skips Chromium's kBadFlags infobar (e.g. fake-ui-for-media-stream).
        // Off by default — can interfere with Google account sign-in on some builds.
        if std::env::var("AGENT_BROWSER_SUPPRESS_FLAG_WARNINGS")
            .map(|v| {
                matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                )
            })
            .unwrap_or(false)
        {
            args.push(String::from("--test-type"));
        }

        // MITM proxy serves forged certs for bootstrap/collect vhosts. Bypass only when CA trust
        // is not enforced (`trust_proxy_ca=false`); trusted installs use the real MITM root CA.
        let via_mitm_proxy = proxy_config.is_some();
        let bypass_cert_errors = if via_mitm_proxy {
            !config.automation.trust_proxy_ca
        } else {
            config.automation.ignore_certificate_errors && !config.automation.trust_proxy_ca
        };
        if bypass_cert_errors {
            args.push(String::from("--ignore-certificate-errors"));
        }
        // The worker's own automation WSS endpoint uses a local self-signed
        // certificate. Chromium's localhost-only exception keeps that private
        // loopback socket usable without disabling certificate checks elsewhere.
        args.push(String::from("--allow-insecure-localhost"));

        // Chromium flags must precede the startup URL; flags after the URL are ignored.
        if config.stealth_chromium_flags.unwrap_or(false) {
            for stealth_arg in Chromium::stealth_args(config) {
                args.push(stealth_arg);
            }
        }

        // Screen Capture API automation (getDisplayMedia + preferCurrentTab).
        if config.media_capture_automation_enabled() {
            args.push(String::from("--this-tab-capture-auto-accept"));
            if !args
                .iter()
                .any(|arg| arg == "--use-fake-ui-for-media-stream")
            {
                args.push(String::from("--use-fake-ui-for-media-stream"));
            }
        }

        let suppress_engine_output = should_suppress_engine_output(config);

        if suppress_engine_output {
            for arg in chromium_quiet_args() {
                args.push((*arg).to_string());
            }
        }

        // User-supplied args before the positional startup URL.
        for arg in &config.args {
            if !args.iter().any(|existing| existing == arg) {
                args.push(arg.clone());
            }
        }

        if relay_only_route {
            // The relay runtime currently carries browser destinations over
            // grant-bound TCP streams. Strip conflicting browser arguments,
            // then force QUIC and non-proxied WebRTC UDP off so traffic cannot
            // escape around the phone-egress route.
            let is_switch = |arg: &str, switch: &str| {
                arg == switch
                    || arg
                        .strip_prefix(switch)
                        .is_some_and(|value| value.starts_with('='))
            };
            let controlled_switches = [
                ("--enable-quic", false),
                ("--disable-quic", false),
                ("--force-webrtc-ip-handling-policy", true),
                ("--host-resolver-rules", true),
            ];
            let mut sanitized = Vec::with_capacity(args.len());
            let mut existing_args = std::mem::take(&mut args).into_iter().peekable();
            while let Some(arg) = existing_args.next() {
                if let Some((switch, takes_value)) = controlled_switches
                    .iter()
                    .find(|(switch, _)| is_switch(&arg, switch))
                {
                    if *takes_value
                        && arg == *switch
                        && existing_args
                            .peek()
                            .is_some_and(|value| !value.starts_with("--"))
                    {
                        existing_args.next();
                    }
                    continue;
                }
                sanitized.push(arg);
            }
            args = sanitized;
            args.push(String::from("--disable-quic"));
            args.push(String::from(
                "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            ));
            // SOCKS5 keeps URL connection DNS on the proxy, but Chromium's DNS
            // prefetcher can still resolve target names directly. Fail those
            // lookups closed while exempting only the loopback proxy endpoints.
            args.push(String::from(
                "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1, EXCLUDE ::1",
            ));
        }

        // Load an HTTPS page through the proxy so automation scripts inject and the socket connects.
        // about:blank is internal to Chromium and never passes through the MITM proxy.
        args.push(config.resolved_startup_url());
        Self {
            agent,
            command,
            args,
            suppress_engine_output,
            shadow_mode: config.shadow_mode,
            headless: config.headless,
            process: None,
        }
    }

    async fn start(&self) -> Result<EngineProcess, ProductOSError> {
        self.start_with_log_trace(&product_os_log_trace::LogTrace::noop())
            .await
    }

    async fn start_with_log_trace(
        &self,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<EngineProcess, ProductOSError> {
        let mut execute_command = tokio::process::Command::new(self.command.as_str());

        for arg in &self.args {
            execute_command.arg(arg.as_str());
        }

        configure_engine_stdio(&mut execute_command, self.suppress_engine_output);

        if let Some(profile) = user_data_dir_from_launch_args(&self.args) {
            profile_cleanup::prepare_profile_for_launch(profile.as_str(), trace);
        }

        match super::spawn_engine(&mut execute_command, trace, "chromium") {
            Ok(child) => {
                let pid = child.id();
                if let Some(pid) = pid {
                    EngineProcess::spawn_process_exit_poll(
                        pid,
                        "chromium",
                        user_data_dir_from_launch_args(&self.args),
                    );
                }
                let process = EngineProcess::new_from_process(child);
                if self.shadow_mode == ShadowMode::OffScreen && !self.headless {
                    if let Some(pid) = pid {
                        let profile = user_data_dir_from_launch_args(&self.args);
                        hide_after_spawn("chromium", pid, profile.as_deref()).await;
                        spawn_shadow_hide_maintainer("chromium", pid, profile);
                    }
                }
                Ok(process)
            }
            Err(e) => Err(ProductOSError::GenericError(e.to_string())),
        }
    }

    async fn stop(&self, process: EngineProcess) -> Result<(), ProductOSError> {
        self.stop_with_log_trace(process, &product_os_log_trace::LogTrace::noop())
            .await
    }

    async fn stop_with_log_trace(
        &self,
        process: EngineProcess,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<(), ProductOSError> {
        if let Some(profile) = user_data_dir_from_launch_args(&self.args) {
            profile_cleanup::terminate_processes_for_profile(profile.as_str(), trace);
        }
        match process.terminate_with_log_trace(trace, "chromium").await {
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Browser, NetworkProxy, ShadowMode};
    use crate::engine::Engine;
    use product_os_proxy::NetworkProxyRelayRoute;

    #[tokio::test]
    #[ignore = "requires a local Chromium executable and permission to launch it"]
    async fn native_chromium_launch_and_stop_with_isolated_profile() {
        use product_os_log_trace::{EmitError, Event, EventHook, LogTrace};
        use std::sync::Mutex;
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        struct Capture(Mutex<Vec<&'static str>>);
        impl EventHook for Capture {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                self.0.lock().unwrap().push(event.descriptor.code.as_str());
                Ok(())
            }
        }
        let binary = std::env::var("PRODUCT_OS_TEST_CHROMIUM").expect("set local Chromium path");
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let profile = std::env::temp_dir().join(format!(
            "product-os-chromium-test-{}-{unique}",
            std::process::id()
        ));
        let config = Browser {
            binary_path: Some(binary),
            profile_path: Some(profile.to_str().unwrap().into()),
            headless: true,
            startup_url: Some("about:blank".into()),
            ..Browser::default()
        };
        let mut engine = Chromium::generate("test".into(), &config, &None);
        engine.args.push("--disable-background-networking".into());
        engine.args.push("--host-resolver-rules=MAP * ~NOTFOUND".into());
        let capture = Box::leak(Box::new(Capture(Mutex::new(Vec::new()))));
        let trace = LogTrace::from_static(capture);
        let mut process = match engine.start_with_log_trace(&trace).await {
            Ok(process) => process,
            Err(error) => {
                let _ = std::fs::remove_dir_all(&profile);
                panic!("local Chromium launch failed: {error}");
            }
        };
        tokio::time::sleep(Duration::from_millis(500)).await;
        let alive = process.is_process_alive();
        let stopped = engine.stop_with_log_trace(process, &trace).await;
        let _ = std::fs::remove_dir_all(&profile);
        assert!(alive, "Chromium exited during startup");
        stopped.unwrap();
        assert!(capture
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|code| *code == "product_os.browser.engine.termination_returned"));
    }

    #[test]
    fn mitm_proxy_routes_loopback_through_proxy() {
        let config = Browser::default();
        let proxy = NetworkProxy {
            enable: true,
            ..NetworkProxy::default()
        };
        let engine = Chromium::generate("test".into(), &config, &Some(proxy));
        assert!(
            engine.args.iter().any(|a| a.starts_with("--proxy-server=")),
            "expected --proxy-server, got: {:?}",
            engine.args
        );
        assert!(
            engine
                .args
                .iter()
                .any(|a| a == "--proxy-bypass-list=<-loopback>"),
            "loopback should route through MITM proxy, got: {:?}",
            engine.args
        );
    }

    #[test]
    fn relay_only_proxy_disables_direct_quic_and_non_proxied_webrtc_udp() {
        let mut config = Browser::default();
        config.args = vec![
            "--enable-quic=true".into(),
            "--disable-quic=false".into(),
            "--force-webrtc-ip-handling-policy".into(),
            "default_public_interface_only".into(),
            "--host-resolver-rules".into(),
            "MAP * ~NOTFOUND".into(),
        ];
        let mut proxy = NetworkProxy {
            enable: true,
            ..NetworkProxy::default()
        };
        proxy.relay_route = Some(NetworkProxyRelayRoute {
            tenant_id: "tenant".into(),
            test_run_id: None,
            required_capabilities: vec!["native_http".into(), "native_tcp".into()],
            egress_labels: vec!["browser".into()],
            affinity_client_id: Some("phone-relay".into()),
        });
        let engine = Chromium::generate("test".into(), &config, &Some(proxy));
        assert_eq!(
            engine
                .args
                .iter()
                .filter(|arg| arg.as_str() == "--disable-quic")
                .count(),
            1
        );
        assert_eq!(
            engine
                .args
                .iter()
                .filter(|arg| arg.as_str()
                    == "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1, EXCLUDE ::1")
                .count(),
            1
        );
        assert!(!engine
            .args
            .iter()
            .any(|arg| arg.starts_with("--enable-quic")));
        assert!(!engine
            .args
            .iter()
            .any(|arg| { arg == "default_public_interface_only" || arg == "MAP * ~NOTFOUND" }));
        assert_eq!(
            engine
                .args
                .iter()
                .filter(|arg| {
                    arg.as_str() == "--force-webrtc-ip-handling-policy=disable_non_proxied_udp"
                })
                .count(),
            1
        );
    }

    #[test]
    fn ordinary_proxy_does_not_change_chromium_udp_policy() {
        let config = Browser::default();
        let proxy = NetworkProxy {
            enable: true,
            ..NetworkProxy::default()
        };
        let engine = Chromium::generate("test".into(), &config, &Some(proxy));
        assert!(!engine.args.iter().any(|arg| arg == "--disable-quic"));
        assert!(!engine
            .args
            .iter()
            .any(|arg| arg.starts_with("--host-resolver-rules=")));
    }

    #[test]
    fn shadow_flags_precede_startup_url() {
        let mut config = Browser::default();
        config.shadow_mode = ShadowMode::OffScreen;
        config.headless = false;
        config.stealth_chromium_flags = Some(true);

        let engine = Chromium::generate("test".into(), &config, &None);
        let url_idx = engine
            .args
            .iter()
            .position(|a| a.starts_with("http://") || a.starts_with("https://"))
            .expect("startup URL");
        assert!(
            !engine
                .args
                .iter()
                .any(|a| a.starts_with("--window-position=")),
            "offscreen uses platform hide, not launch position, got args: {:?}",
            engine.args
        );
        assert!(
            url_idx > 0,
            "startup URL must be present, got args: {:?}",
            engine.args
        );
        assert!(
            !engine.args.iter().any(|a| a == "--remote-debugging-port=0"),
            "offscreen must not enable DevTools port, got args: {:?}",
            engine.args
        );
        assert!(
            !engine.args.iter().any(|a| a == "--enable-automation"),
            "offscreen must not enable automation mode, got args: {:?}",
            engine.args
        );
    }

    #[test]
    fn collect_startup_omits_media_capture_chromium_flags() {
        let mut config = Browser::default();
        config.startup_url = Some("https://collect.local/form/abc".into());
        let engine = Chromium::generate("test".into(), &config, &None);
        assert!(
            !engine
                .args
                .iter()
                .any(|a| a == "--use-fake-ui-for-media-stream"),
            "collect browser should not use fake media UI flags, got: {:?}",
            engine.args
        );
        assert!(
            !engine
                .args
                .iter()
                .any(|a| a == "--this-tab-capture-auto-accept"),
            "collect browser should not auto-accept tab capture, got: {:?}",
            engine.args
        );
    }
}
