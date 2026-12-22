use crate::protocols::openvpn::OpenVPN;
use crate::protocols::{Protocol, Status};
use crate::providers::Provider;

use product_os_log_trace::LogTrace;
use product_os_security::RandomGeneratorTemplate;
use product_os_utilities::ProductOSError;
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as TokioMutex;

use crate::{events, logging};
use crate::{ConfigurationSource, NetworkProtocol};

pub struct NordVPN {
    protocol: Arc<TokioMutex<OpenVPN>>,
    status: Status,

    config_base_path: std::path::PathBuf,
    configs_source: ConfigurationSource,
    random_generator: Arc<Mutex<product_os_security::RandomGenerator>>,
    network_protocol: NetworkProtocol,
    log_trace: LogTrace,
}

impl NordVPN {
    pub fn new_with_log_trace(
        config: String,
        creds: String,
        bind_host: Option<String>,
        configs_source: ConfigurationSource,
        network_protocol: NetworkProtocol,
        log_trace: LogTrace,
    ) -> Self {
        let mut generator =
            product_os_security::RandomGenerator::new(None::<product_os_security::RNG>);

        let port = u16::try_from(generator.get_random_usize(1025, 65535)).unwrap_or(1025);

        let config_base_path = crate::protocols::openvpn::resolve_path(&config);
        let protocol = Arc::new(TokioMutex::new(OpenVPN::new_with_log_trace(
            config,
            creds,
            bind_host,
            port,
            network_protocol,
            log_trace.clone(),
        )));
        let random_generator = Arc::new(Mutex::new(generator));

        Self {
            protocol,
            status: Status::DISCONNECTED,

            config_base_path,
            configs_source,
            random_generator,
            network_protocol,
            log_trace,
        }
    }
}

/// Deprecated extraction helper preserved for reference.
/// The old implementation used `zip_extract::extract()` from the deprecated `zip-extract` crate.
/// The new implementation uses `zip::ZipArchive` from the `zip` crate directly.
#[deprecated(
    since = "0.0.4",
    note = "Use zip::ZipArchive::extract() directly instead of zip_extract"
)]
#[allow(dead_code)]
fn extract_zip_legacy_reference(_data: &[u8], _target: &std::path::Path) -> Result<(), String> {
    Err("Legacy extraction removed. Use zip::ZipArchive::extract() instead.".to_string())
}

impl Provider for NordVPN {
    async fn refresh_config(
        &mut self,
        download: bool,
        extract: bool,
    ) -> Result<(), ProductOSError> {
        crate::refresh::run(
            &self.config_base_path,
            self.configs_source.archive.as_deref(),
            download,
            extract,
            &self.log_trace,
        )
        .await
    }

    async fn connect(&mut self) -> Status {
        let mut protocol = self.protocol.lock().await;
        if let Some(status) = protocol.reuse_owned_process() {
            self.status = status;
            return self.status.clone();
        }
        let mut attempt = logging::ConnectionAttempt::new(&self.log_trace);
        let trace = attempt.trace.clone();
        protocol.set_log_trace(trace.clone());
        let status = async {
            let subdirectory = match self.network_protocol {
                NetworkProtocol::UDP => "ovpn_udp",
                NetworkProtocol::TCP => "ovpn_tcp",
                NetworkProtocol::ANY => {
                    logging::emit(&trace, &events::PROTOCOL_FALLBACK);
                    "ovpn_tcp"
                }
            };
            let candidates = match configuration_candidates(
                &self.config_base_path.join(subdirectory),
                &trace,
            ) {
                Ok(candidates) => candidates,
                Err(error) => {
                    self.status = Status::ERROR(error);
                    return self.status.clone();
                }
            };
            let (index, port) = match self.random_generator.lock() {
                Ok(mut generator) => (
                    generator.get_random_usize(0, candidates.len() - 1),
                    u16::try_from(generator.get_random_usize(1025, 65535)).unwrap_or(1025),
                ),
                Err(_) => {
                    logging::detail(&trace,&events::CONNECTION_FAILED,"configuration_select","random_state_poisoned","failed","The configuration-selection random state is poisoned after a prior panic. No client was launched; inspect the earlier failure before retrying.",None,&[]);
                    self.status = Status::ERROR(ProductOSError::GenericError(
                        "VPN selection random state is poisoned".into(),
                    ));
                    return self.status.clone();
                }
            };
            let selected = match candidates[index].to_str() {
                Some(path) => path,
                None => {
                    logging::detail(&trace,&events::CONNECTION_FAILED,"configuration_select","configuration_path_encoding","failed","The selected configuration path cannot be represented by the protocol's UTF-8 path interface. No client was launched; rename the file or provide a compatible path.",None,&[]);
                    self.status = Status::ERROR(ProductOSError::GenericError(
                        "VPN configuration path is not UTF-8".into(),
                    ));
                    return self.status.clone();
                }
            };
            logging::detail(&trace,&events::CONFIGURATION_STAGE,"configuration_select","configuration_selected","selected","A local OpenVPN configuration was selected. File selection does not establish that the configuration, credentials, or network are valid; path and port values are excluded.",None,&[]);
            protocol.set_configuration_path(selected);
            protocol.set_port(port);
            self.status = protocol.connect().await;
            self.status.clone()
        }
        .await;
        attempt.finish(&status);
        status
    }

    async fn disconnect(&mut self) -> Status {
        let mut protocol = self.protocol.lock().await;

        self.status = protocol.disconnect().await;
        self.status.clone()
    }

    fn get_status(&self) -> Status {
        self.status.clone()
    }

    fn get_host(&self) -> String {
        match self.protocol.try_lock() {
            Ok(protocol) => protocol.get_host(),
            Err(_) => "0.0.0.0".to_string(),
        }
    }

    fn get_port(&self) -> u16 {
        match self.protocol.try_lock() {
            Ok(protocol) => protocol.get_port(),
            Err(_) => 0,
        }
    }
}

fn configuration_candidates(
    base: &std::path::Path,
    trace: &LogTrace,
) -> Result<Vec<std::path::PathBuf>, ProductOSError> {
    logging::emit_stage(trace, "configuration_select");
    let mut candidates = Vec::new();
    for entry in walkdir::WalkDir::new(base)
        .min_depth(1)
        .max_depth(5)
        .follow_links(true)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0 || !entry.file_name().to_string_lossy().starts_with('.')
        })
    {
        let entry=entry.map_err(|error| {
            if let Some(io)=error.io_error() { logging::io_failure(trace,&events::CONNECTION_FAILED,"configuration_select",io,None); }
            else { logging::detail(trace,&events::CONNECTION_FAILED,"configuration_select","traversal_failed","failed","Configuration traversal failed, possibly due to a symbolic-link loop. Check directory structure; no client was launched.",None,&[]); }
            ProductOSError::GenericError("VPN configuration selection traversal failed".into())
        })?;
        if entry.file_type().is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("ovpn"))
        {
            candidates.push(entry.into_path());
        }
    }
    candidates.sort();
    logging::emit_file_count(trace, candidates.len());
    if candidates.is_empty() {
        logging::detail(trace,&events::CONNECTION_FAILED,"configuration_select","configuration_candidates_empty","failed","No non-hidden .ovpn files were found within the configured search depth for this protocol. Refresh configurations and verify protocol-specific directories; no client was launched.",None,&[]);
        return Err(ProductOSError::GenericError(
            "No VPN configuration candidates found".into(),
        ));
    }
    Ok(candidates)
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use std::{fs, path::PathBuf};
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "vpn-selection-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&path).unwrap();
            fs::create_dir(path.join("ovpn_tcp")).unwrap();
            Self(path)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn trace() -> (&'static logging::tests::Capture, LogTrace) {
        let capture = Box::leak(Box::new(logging::tests::Capture::default()));
        (capture, LogTrace::from_static(capture))
    }
    fn provider(base: &std::path::Path, trace: LogTrace) -> NordVPN {
        NordVPN::new_with_log_trace(
            base.to_str().unwrap().into(),
            "PRIVATE_CREDENTIAL_PATH".into(),
            Some("127.0.0.1".into()),
            ConfigurationSource { archive: None },
            NetworkProtocol::TCP,
            trace,
        )
    }
    #[test]
    fn diagnostic_configuration_candidates_exclude_unrelated_and_hidden_files() {
        let fixture = Fixture::new();
        let root = fixture.0.join("ovpn_tcp");
        for name in [
            "b_PRIVATE.OVPN",
            "a_PRIVATE.ovpn",
            "PRIVATE_README.txt",
            ".PRIVATE_hidden.ovpn",
        ] {
            fs::write(root.join(name), b"PRIVATE_CONFIG").unwrap();
        }
        let (capture, trace) = trace();
        let candidates = configuration_candidates(&root, &trace).unwrap();
        assert_eq!(
            candidates,
            vec![root.join("a_PRIVATE.ovpn"), root.join("b_PRIVATE.OVPN")]
        );
        let records = capture.0.lock().unwrap();
        assert!(records.iter().any(|(_, fields)| fields
            .iter()
            .any(|(key, value)| key == "file_count" && value == "2")));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[tokio::test]
    async fn diagnostic_empty_candidates_and_poisoned_state_fail_before_launch() {
        let fixture = Fixture::new();
        let (capture, trace) = trace();
        let mut vpn = provider(&fixture.0, trace);
        assert!(matches!(vpn.connect().await, Status::ERROR(_)));
        fs::write(fixture.0.join("ovpn_tcp/server.ovpn"), b"PRIVATE_CONFIG").unwrap();
        let random = vpn.random_generator.clone();
        let _ = std::thread::spawn(move || {
            let _lock = random.lock().unwrap();
            panic!("fixture poison");
        })
        .join();
        assert!(matches!(vpn.connect().await, Status::ERROR(_)));
        let records = capture.0.lock().unwrap();
        for reason in ["configuration_candidates_empty", "random_state_poisoned"] {
            assert!(records.iter().any(|(_, fields)| fields
                .iter()
                .any(|(key, value)| key == "reason" && value == reason)));
        }
        assert!(!records
            .iter()
            .any(|(code, _)| code == events::CONNECTION_STARTED.code.as_str()));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[tokio::test]
    async fn diagnostic_refresh_keeps_base_directory_after_configuration_selection() {
        let fixture = Fixture::new();
        let selected = fixture.0.join("ovpn_tcp/server.ovpn");
        fs::write(&selected, b"nobind\nremote PRIVATE_SERVER\n").unwrap();
        let (capture, trace) = trace();
        let mut vpn = provider(&fixture.0, trace);
        vpn.protocol
            .lock()
            .await
            .set_configuration_path(selected.to_str().unwrap());
        vpn.refresh_config(false, false).await.unwrap();
        assert_eq!(fs::read(selected).unwrap(), b"remote PRIVATE_SERVER\n");
        assert_eq!(vpn.config_base_path, fixture.0);
        let records = capture.0.lock().unwrap();
        assert_eq!(
            records.last().unwrap().0,
            events::REFRESH_COMPLETED.code.as_str()
        );
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
}
