use product_os_utilities::ProductOSError;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::str::FromStr;

use crate::config::{
    BrowserMode, ShadowMode, BOOTSTRAP_HOST, DEFAULT_STARTUP_URL, SHADOW_OFFSCREEN_X,
    SHADOW_OFFSCREEN_Y,
};

pub struct BrowserPreferences {}

fn is_gecko_kind(config: &crate::config::Browser) -> bool {
    matches!(
        config.kind.trim().to_ascii_lowercase().as_str(),
        "firefox" | "gecko"
    )
}

impl BrowserPreferences {
    fn stealth_preferences(config: &crate::config::Browser) -> HashMap<String, serde_json::Value> {
        let mut prefs = HashMap::new();

        // Anti-automation
        prefs.insert(
            "dom.webdriver.enabled".to_string(),
            serde_json::Value::Bool(false),
        );

        // Fingerprint resistance also affects canvas, fonts, and timezone.
        if config.stealth_resist_fingerprinting.unwrap_or(false) {
            prefs.insert(
                "privacy.resistFingerprinting".to_string(),
                serde_json::Value::Bool(true),
            );
            prefs.insert(
                "privacy.resistFingerprinting.letterboxing".to_string(),
                serde_json::Value::Bool(false),
            );
        }

        // WebGL spoofing (native, belt-and-braces with JS layer)
        if let Some(ref vendor) = config.stealth_webgl_vendor {
            prefs.insert(
                "webgl.vendor-string-override".to_string(),
                serde_json::Value::String(vendor.to_owned()),
            );
        }
        if let Some(ref renderer) = config.stealth_webgl_renderer {
            prefs.insert(
                "webgl.renderer-string-override".to_string(),
                serde_json::Value::String(renderer.to_owned()),
            );
        }

        // Privacy/telemetry
        prefs.insert(
            "toolkit.telemetry.enabled".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "datareporting.policy.dataSubmissionEnabled".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "browser.newtabpage.activity-stream.feeds.telemetry".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "browser.ping-centre.telemetry".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "app.shield.optoutstudies.enabled".to_string(),
            serde_json::Value::Bool(false),
        );

        // Feature parity with Chromium flags
        prefs.insert(
            "dom.push.enabled".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "permissions.default.geo".to_string(),
            serde_json::Value::Number(serde_json::Number::from(2)),
        );
        prefs.insert(
            "media.navigator.enabled".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "media.peerconnection.enabled".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "browser.safebrowsing.enabled".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "extensions.pocket.enabled".to_string(),
            serde_json::Value::Bool(false),
        );

        // Certificate relaxation for MITM proxy
        prefs.insert(
            "security.enterprise_roots.enabled".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs.insert(
            "network.stricttransportsecurity.preloadlist".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "security.cert_pinning.enforcement_level".to_string(),
            serde_json::Value::Number(serde_json::Number::from(0)),
        );

        // HTTP/2 control (configurable)
        if config.stealth_http2_disabled.unwrap_or(false) {
            prefs.insert(
                "network.http.http2.enabled".to_string(),
                serde_json::Value::Bool(false),
            );
        }

        prefs
    }

    /// Certificate / TLS prefs for headed Gecko sessions behind the embedded MITM proxy.
    fn mitm_proxy_gecko_preferences() -> HashMap<String, serde_json::Value> {
        let mut prefs = HashMap::new();
        prefs.insert(
            "security.enterprise_roots.enabled".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs.insert(
            "security.certerrors.mitm.auto_enable_enterprise_roots".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs.insert(
            "network.stricttransportsecurity.preloadlist".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "security.cert_pinning.enforcement_level".to_string(),
            serde_json::Value::Number(serde_json::Number::from(0)),
        );
        prefs.insert(
            "security.ssl.enable_ocsp_stapling".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "dom.security.https_only_mode".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "network.proxy.allow_hijacking_localhost".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs
    }

    /// Gecko prefs for socket automation startup without duplicating the bootstrap navigation.
    ///
    /// Bootstrap loads once via the `-url` CLI arg in [`crate::engine::gecko::Gecko`]. Do not also set
    /// `browser.startup.homepage` / `browser.newtab.url` to the bootstrap URL — that double-loads
    /// bootstrap.local and (with `gather_windows`) can spawn extra tabs that keep navigating.
    fn gecko_socket_startup_preferences(
        config: &crate::config::Browser,
    ) -> HashMap<String, serde_json::Value> {
        let mut prefs = HashMap::new();
        if config.mode != BrowserMode::Socket {
            return prefs;
        }

        let startup_url = config.resolved_startup_url();
        if startup_url.is_empty()
            || startup_url.starts_with("about:")
            || (!startup_url.contains(BOOTSTRAP_HOST) && startup_url != DEFAULT_STARTUP_URL)
        {
            return prefs;
        }

        // Leave browser.startup.page at 0 (defaults.json) — `-url` opens bootstrap.local once.
        prefs.insert(
            "browser.startup.homepage_override.mstone".to_string(),
            serde_json::Value::String("ignore".to_string()),
        );
        prefs.insert(
            "browser.privatebrowsing.autostart".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs
    }

    /// Suppress Firefox first-run / welcome / privacy dialogs for automation profiles.
    fn shadow_gecko_preferences() -> HashMap<String, serde_json::Value> {
        let mut prefs = HashMap::new();
        prefs.insert(
            "browser.aboutwelcome.enabled".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "trailhead.firstrun.didSeeAboutWelcome".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs.insert(
            "trailhead.firstrun.branches".to_string(),
            serde_json::Value::String("nofirstrun-empty".to_string()),
        );
        prefs.insert(
            "browser.shell.didSkipDefaultBrowserCheckOnFirstRun".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs.insert(
            "browser.shell.checkDefaultBrowser".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "browser.startup.homepage_override.mstone".to_string(),
            serde_json::Value::String("ignore".to_string()),
        );
        prefs.insert(
            "startup.homepage_welcome_url".to_string(),
            serde_json::Value::String(String::new()),
        );
        prefs.insert(
            "startup.homepage_welcome_url.additional".to_string(),
            serde_json::Value::String(String::new()),
        );
        prefs.insert(
            "datareporting.policy.dataSubmissionPolicyAcceptedVersion".to_string(),
            serde_json::Value::Number(serde_json::Number::from(2)),
        );
        prefs.insert(
            "datareporting.policy.dataSubmissionPolicyNotifiedTime".to_string(),
            serde_json::Value::Number(serde_json::Number::from(2_000_000_000_000_i64)),
        );
        prefs.insert(
            "browser.rights.3.shown".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs.insert(
            "browser.messaging-system.whatsNewPanel.enabled".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "browser.firstrun.show.localepicker".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "termsOfUse.didShowScreen".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs.insert(
            "datareporting.policy.dataSubmissionPolicyAccepted".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs.insert(
            "datareporting.policy.dataSubmissionPolicyBypassNotification".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs.insert(
            "app.normandy.first_run".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "browser.privatebrowsing.autostart".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "browser.newtabpage.activity-stream.asrouter.userprefs.cfr.addons".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "browser.newtabpage.activity-stream.asrouter.userprefs.cfr.features".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs.insert(
            "browser.preferences.moreFromMozilla".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs
    }

    /// Place the initial Firefox window off-screen for Shadow Mode (no BiDi / Accessibility required).
    fn gecko_offscreen_window_preferences() -> HashMap<String, serde_json::Value> {
        let mut prefs = HashMap::new();
        prefs.insert(
            "browser.window.screenX".to_string(),
            serde_json::Value::Number(serde_json::Number::from(SHADOW_OFFSCREEN_X)),
        );
        prefs.insert(
            "browser.window.screenY".to_string(),
            serde_json::Value::Number(serde_json::Number::from(SHADOW_OFFSCREEN_Y)),
        );
        prefs.insert(
            "browser.window.left".to_string(),
            serde_json::Value::Number(serde_json::Number::from(SHADOW_OFFSCREEN_X)),
        );
        prefs.insert(
            "browser.window.top".to_string(),
            serde_json::Value::Number(serde_json::Number::from(SHADOW_OFFSCREEN_Y)),
        );
        prefs
    }

    /// Enterprise-style policies.json for ephemeral Gecko automation profiles.
    pub fn write_gecko_shadow_distribution_policies(
        profile_path: &str,
    ) -> Result<(), ProductOSError> {
        let dir = format!("{profile_path}/distribution");
        std::fs::create_dir_all(&dir)
            .map_err(|e| ProductOSError::GenericError(format!("failed to create {dir}: {e}")))?;
        let policies = r#"{
  "policies": {
    "DisableAppUpdate": true,
    "OverrideFirstRunPage": "",
    "OverridePostUpdatePage": "",
    "UserMessaging": {
      "SkipOnboarding": true,
      "ExtensionRecommendations": false,
      "FeatureRecommendations": false,
      "UrlbarInterventions": false
    }
  }
}
"#;
        std::fs::write(format!("{dir}/policies.json"), policies).map_err(|e| {
            ProductOSError::GenericError(format!("failed to write distribution/policies.json: {e}"))
        })
    }

    /// Firefox / Gecko prefs required for Screen Capture API automation.
    fn screenshot_display_media_preferences() -> HashMap<String, serde_json::Value> {
        let mut prefs = HashMap::new();
        prefs.insert(
            "media.navigator.enabled".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs.insert(
            "media.getdisplaymedia.browser.enabled".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs.insert(
            "media.getdisplaymedia.window.enabled".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs.insert(
            "media.getdisplaymedia.screen.enabled".to_string(),
            serde_json::Value::Bool(true),
        );
        prefs.insert(
            "media.getdisplaymedia.previews.enabled".to_string(),
            serde_json::Value::Bool(false),
        );
        prefs
    }

    pub fn generate_preferences_map(
        config: crate::config::Browser,
        proxy_config: Option<crate::config::NetworkProxy>,
        agent: Option<String>,
    ) -> Result<HashMap<String, serde_json::Value>, ProductOSError> {
        let relative_path_root = crate::engine::paths::relative_path_root()?;

        let options_path = if config.default_preferences_path.starts_with('/')
            || config.default_preferences_path.starts_with('~')
        {
            config.default_preferences_path.to_owned()
        } else {
            let mut path = relative_path_root.clone();
            path.push('/');
            path.push_str(config.default_preferences_path.as_str());
            path
        };

        let mut preferences = HashMap::new();
        if let Some(ref options) = &config.browser_options {
            for (key, value) in options {
                if preferences
                    .insert(key.to_owned(), value.to_owned())
                    .is_some()
                {};
            }
        };

        // Set proxy preferences
        // HTTP settings
        match proxy_config {
            Some(proxy_config) if proxy_config.enable => {
                for (key, value) in BrowserPreferences::mitm_proxy_gecko_preferences() {
                    preferences.insert(key, value);
                }
                if preferences
                    .insert(
                        "network.proxy.type".to_string(),
                        serde_json::Value::Number(serde_json::Number::from(1)),
                    )
                    .is_some()
                {}; // Manual proxy settings
                if preferences
                    .insert(
                        "network.proxy.http".to_string(),
                        serde_json::Value::String(proxy_config.network.host.to_owned()),
                    )
                    .is_some()
                {};
                let port = if proxy_config.network.secure {
                    proxy_config.network.insecure_port
                } else {
                    proxy_config.network.port
                };
                if preferences
                    .insert(
                        "network.proxy.http_port".to_string(),
                        serde_json::Value::Number(serde_json::Number::from(port)),
                    )
                    .is_some()
                {};

                // HTTPS settings
                if proxy_config.network.secure {
                    if preferences
                        .insert(
                            "network.proxy.ssl".to_string(),
                            serde_json::Value::String(proxy_config.network.host.to_owned()),
                        )
                        .is_some()
                    {};
                    if preferences
                        .insert(
                            "network.proxy.ssl_port".to_string(),
                            serde_json::Value::Number(serde_json::Number::from(
                                proxy_config.network.port,
                            )),
                        )
                        .is_some()
                    {};
                } else {
                    if preferences
                        .insert(
                            "network.proxy.share_proxy_settings".to_string(),
                            serde_json::Value::Bool(true),
                        )
                        .is_some()
                    {};
                    if preferences
                        .insert(
                            "network.proxy.ssl".to_string(),
                            serde_json::Value::String(proxy_config.network.host.to_owned()),
                        )
                        .is_some()
                    {};
                    if preferences
                        .insert(
                            "network.proxy.ssl_port".to_string(),
                            serde_json::Value::Number(serde_json::Number::from(
                                proxy_config.network.port,
                            )),
                        )
                        .is_some()
                    {};
                }
            }
            Some(_) | None => {
                if preferences
                    .insert(
                        "network.proxy.type".to_string(),
                        serde_json::Value::Number(serde_json::Number::from(0)),
                    )
                    .is_some()
                {}; // Manual proxy settings
            }
        }

        match File::open(options_path.clone()) {
            Ok(mut file) => {
                let mut content = String::new();
                match file.read_to_string(&mut content) {
                    Ok(_) => {
                        match serde_json::Value::from_str(content.as_str()) {
                            Ok(json_object) => match json_object {
                                serde_json::Value::Object(map) => {
                                    for (key, value) in map {
                                        preferences.insert(key.to_owned(), value);
                                    }
                                }
                                _ => {
                                    return Err(ProductOSError::GenericError(format!(
                                        "Invalid json object in default_preferences_file: {}.",
                                        options_path
                                    )))
                                }
                            },
                            Err(e) => {
                                return Err(ProductOSError::GenericError(format!(
                                    "Unable to parse default_preferences_file: {}. Error: {:?}",
                                    options_path, e
                                )))
                            }
                        };
                    }
                    Err(e) => {
                        return Err(ProductOSError::GenericError(format!(
                            "Unable to read default_preferences_file: {}. Error: {:?}",
                            options_path, e
                        )))
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(ProductOSError::GenericError(format!(
                    "Unable to open default_preferences_file: {}. Error: {:?}",
                    options_path, e
                )))
            }
        };

        /*
        let logging_driver = match config.browser_logging.level {
            LogLevel::ERROR => thirtyfour::common::capabilities::firefox::FirefoxProfileLogDriver::Error,
            LogLevel::WARN => thirtyfour::common::capabilities::firefox::FirefoxProfileLogDriver::Warning,
            LogLevel::INFO => thirtyfour::common::capabilities::firefox::FirefoxProfileLogDriver::Info,
            LogLevel::DEBUG => thirtyfour::common::capabilities::firefox::FirefoxProfileLogDriver::Debug,
            LogLevel::TRACE => thirtyfour::common::capabilities::firefox::FirefoxProfileLogDriver::Debug,
            LogLevel::OFF => thirtyfour::common::capabilities::firefox::FirefoxProfileLogDriver::Off
        };
        match preferences.set_log_driver(logging_driver) {
            Ok(_) => {}
            Err(_) => {}
        };

        let mut file = config.browser_logging.path;
        file.push_str(config.browser_logging.filename.as_str());
        match preferences.set_log_file(file) {
            Ok(_) => {}
            Err(_) => {}
        };
        */

        let browser_name = match agent {
            Some(name) => name,
            None => config.browser_name.to_owned(),
        };

        if preferences
            .insert(
                "general.useragent.override".to_string(),
                serde_json::Value::String(browser_name),
            )
            .is_some()
        {};

        if config.stealth_gecko_preferences.unwrap_or(false) {
            for (key, value) in BrowserPreferences::stealth_preferences(&config) {
                preferences.entry(key).or_insert(value);
            }
        }

        if is_gecko_kind(&config) {
            for (key, value) in BrowserPreferences::shadow_gecko_preferences() {
                preferences.insert(key, value);
            }
            if config.shadow_mode == ShadowMode::OffScreen && !config.headless {
                for (key, value) in BrowserPreferences::gecko_offscreen_window_preferences() {
                    preferences.insert(key, value);
                }
            }
        }

        for (key, value) in BrowserPreferences::gecko_socket_startup_preferences(&config) {
            preferences.insert(key, value);
        }

        if config.media_capture_automation_enabled() {
            for (key, value) in BrowserPreferences::screenshot_display_media_preferences() {
                preferences.insert(key, value);
            }
        }

        /*
        match capabilities.set_page_load_strategy(match config.render_mode {
            crate::config::BrowserRenderMode::Software => thirtyfour::common::capabilities::desiredcapabilities::PageLoadStrategy::None,
            crate::config::BrowserRenderMode::Accelerated => thirtyfour::common::capabilities::desiredcapabilities::PageLoadStrategy::Eager,
            crate::config::BrowserRenderMode::Standard => thirtyfour::common::capabilities::desiredcapabilities::PageLoadStrategy::Normal
        }) {
            Ok(_) => {}
            Err(_) => {}
        };
        */

        Ok(preferences)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Browser, BrowserMode, NetworkProxy};

    #[test]
    fn gecko_firstrun_suppression_applies_for_visible_mode() {
        let mut config = Browser::default();
        config.kind = "firefox".into();
        config.shadow_mode = crate::config::ShadowMode::Visible;

        let prefs =
            BrowserPreferences::generate_preferences_map(config, None, None).expect("preferences");

        assert_eq!(
            prefs.get("browser.aboutwelcome.enabled"),
            Some(&serde_json::Value::Bool(false))
        );
    }

    #[test]
    fn gecko_socket_startup_prefs_do_not_duplicate_bootstrap_navigation() {
        let mut config = Browser::default();
        config.mode = BrowserMode::Socket;
        config.startup_url = Some("https://bootstrap.local/c-abc123/".into());

        let prefs = BrowserPreferences::generate_preferences_map(
            config,
            Some(NetworkProxy::default()),
            None,
        )
        .expect("preferences");

        assert!(prefs.get("browser.startup.page").is_none());
        assert!(prefs.get("browser.startup.homepage").is_none());
        assert!(prefs.get("browser.newtab.url").is_none());
        assert_eq!(
            prefs.get("browser.privatebrowsing.autostart"),
            Some(&serde_json::Value::Bool(false))
        );
    }

    #[test]
    fn gecko_collect_startup_omits_display_media_prefs() {
        let mut config = Browser::default();
        config.kind = "firefox".into();
        config.startup_url = Some("https://collect.local/form/abc".into());

        let prefs =
            BrowserPreferences::generate_preferences_map(config, None, None).expect("preferences");

        assert!(prefs.get("media.getdisplaymedia.browser.enabled").is_none());
        assert!(prefs.get("media.navigator.enabled").is_none());
    }

    #[test]
    fn gecko_login_startup_omits_display_media_prefs() {
        let mut config = Browser::default();
        config.kind = "firefox".into();
        config.startup_url = Some("https://login.local/session/abc".into());

        let prefs =
            BrowserPreferences::generate_preferences_map(config, None, None).expect("preferences");

        assert!(prefs.get("media.getdisplaymedia.browser.enabled").is_none());
    }

    #[test]
    fn gecko_automation_startup_includes_display_media_prefs() {
        let mut config = Browser::default();
        config.kind = "firefox".into();

        let prefs =
            BrowserPreferences::generate_preferences_map(config, None, None).expect("preferences");

        assert_eq!(
            prefs.get("media.getdisplaymedia.browser.enabled"),
            Some(&serde_json::Value::Bool(true))
        );
    }
}
