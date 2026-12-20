use crate::config::{Browser, NetworkProxy, ShadowMode};
use crate::engine::gecko_nss::install_mitm_ca_in_profile;
use crate::engine::shadow_window::{
    gecko_shadow_launch_args, hide_after_spawn, is_offscreen, spawn_shadow_hide_maintainer,
};
use crate::engine::{
    configure_engine_stdio, paths, preferences, should_suppress_engine_output, Engine,
    EngineProcess,
};
use product_os_utilities::ProductOSError;
use std::fs::File;
use std::io::Write;

pub struct Gecko {
    #[allow(dead_code)]
    agent: String,
    command: String,
    args: Vec<String>,
    suppress_engine_output: bool,
    shadow_mode: ShadowMode,
    headless: bool,
    profile_path: Option<String>,
    #[allow(dead_code)]
    process: Option<tokio::process::Child>,
}

impl Engine for Gecko {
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
            None => relative_path_root.clone() + "/firefox",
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

        if let Err(_e) = std::fs::create_dir_all(&profile_path) {}

        if let Err(_e) =
            preferences::BrowserPreferences::write_gecko_shadow_distribution_policies(&profile_path)
        {
        }

        match preferences::BrowserPreferences::generate_preferences_map(
            config.to_owned(),
            proxy_config.to_owned(),
            Some(agent.to_owned()),
        ) {
            Ok(preferences) => {
                let user_js_preferences_path = profile_path.to_owned() + "/user.js";

                let mut preferences_output = String::new();

                for (key, value) in preferences.iter() {
                    preferences_output.push_str(format!("user_pref(\"{key}\",").as_str());
                    match value {
                        serde_json::Value::Null => {}
                        serde_json::Value::Bool(b) => {
                            preferences_output.push_str(format!("{b}").as_str());
                        }
                        serde_json::Value::Number(n) => {
                            preferences_output.push_str(format!("{n}").as_str());
                        }
                        serde_json::Value::String(s) => {
                            preferences_output.push_str(format!("\"{s}\"").as_str());
                        }
                        _ => {}
                    }
                    preferences_output.push_str(");\n".to_string().as_str());
                }

                match File::create(user_js_preferences_path) {
                    Ok(mut file) => match file.write_all(preferences_output.as_bytes()) {
                        Ok(_) => {}
                        Err(_e) => {}
                    },
                    Err(_e) => {}
                }
            }
            Err(_e) => {}
        }

        if proxy_config.as_ref().is_some_and(|p| p.enable) {
            install_mitm_ca_in_profile(&profile_path, proxy_config);
        }

        // https://wiki.mozilla.org/Firefox/CommandLineOptions
        let mut string_command = String::new();

        let command = binary_path.to_string();

        let mut args = vec![];

        args.push(r###"--profile"###.to_string());
        args.push(profile_path.to_string());
        string_command.push_str(format!(r###"{binary_path} --profile {profile_path}"###).as_str());

        if config.headless {
            args.push(r###"--headless"###.to_string());
            string_command.push_str(r###"--headless"###.to_string().as_str());
        }

        if is_offscreen(config) {
            args.extend(gecko_shadow_launch_args());
            string_command.push_str(" --no-remote");
        }

        args.push(r###"-url"###.to_string());
        let startup_url = config.resolved_startup_url();
        args.push(startup_url.clone());
        string_command.push_str(&format!(" -url {startup_url} "));

        if config.enable_dev_tools {
            args.push(r###"--devtools"###.to_string());
            string_command.push_str(r###"--devtools"###.to_string().as_str());
        }

        if !is_offscreen(config) {
            args.push(r###"--foreground"###.to_string());
            string_command.push_str(r###"--foreground"###.to_string().as_str());
        }
        Self {
            agent,
            command,
            args,
            suppress_engine_output: should_suppress_engine_output(config),
            shadow_mode: config.shadow_mode,
            headless: config.headless,
            profile_path: Some(profile_path),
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

        match super::spawn_engine(&mut execute_command, trace, "firefox") {
            Ok(child) => {
                let pid = child.id();
                let process = EngineProcess::new_from_process(child);
                if self.shadow_mode == ShadowMode::OffScreen && !self.headless {
                    if let Some(pid) = pid {
                        let profile = self.profile_path.as_deref();
                        hide_after_spawn("firefox", pid, profile).await;
                        spawn_shadow_hide_maintainer("firefox", pid, self.profile_path.clone());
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
        match process.terminate_with_log_trace(trace, "firefox").await {
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod native_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, LogTrace};
    use std::sync::Mutex;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[tokio::test]
    #[ignore = "requires a local Firefox executable and permission to launch it"]
    async fn native_firefox_launch_and_stop_with_isolated_profile() {
        struct Capture(Mutex<Vec<&'static str>>);
        impl EventHook for Capture {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                self.0.lock().unwrap().push(event.descriptor.code.as_str());
                Ok(())
            }
        }
        let binary = std::env::var("PRODUCT_OS_TEST_FIREFOX").expect("set local Firefox path");
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let profile = std::env::temp_dir().join(format!(
            "product-os-firefox-test-{}-{unique}",
            std::process::id()
        ));
        let config = Browser {
            kind: "firefox".into(),
            binary_path: Some(binary),
            profile_path: Some(profile.to_str().unwrap().into()),
            headless: true,
            startup_url: Some("about:blank".into()),
            ..Browser::default()
        };
        let mut engine = Gecko::generate("test".into(), &config, &None);
        engine.args.push("--no-remote".into());
        // Keep the isolated test profile offline before Firefox starts.
        let mut preferences = std::fs::OpenOptions::new()
            .append(true)
            .open(profile.join("user.js"))
            .unwrap();
        preferences
            .write_all(b"\nuser_pref(\"network.offline\", true);\nuser_pref(\"app.update.enabled\", false);\nuser_pref(\"network.captive-portal-service.enabled\", false);\n")
            .unwrap();
        drop(preferences);
        let capture = Box::leak(Box::new(Capture(Mutex::new(Vec::new()))));
        let trace = LogTrace::from_static(capture);
        let mut process = match engine.start_with_log_trace(&trace).await {
            Ok(process) => process,
            Err(error) => {
                let _ = std::fs::remove_dir_all(&profile);
                panic!("local Firefox launch failed: {error}");
            }
        };
        tokio::time::sleep(Duration::from_millis(500)).await;
        let alive = process.is_process_alive();
        let stopped = engine.stop_with_log_trace(process, &trace).await;
        let _ = std::fs::remove_dir_all(&profile);
        assert!(alive, "Firefox exited during startup");
        stopped.unwrap();
        assert!(capture
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|code| *code == "product_os.browser.engine.termination_returned"));
    }
}
