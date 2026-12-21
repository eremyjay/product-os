//! Command-line daemon and client for temporary service access.

use clap::{Parser, Subcommand};
use product_os_port_knock::{
    auth::{load_secret, AuthVerifier, KnockAck, KnockPacket},
    config::Config,
    firewall::{pf_sweep_interval, FirewallAdapter},
    leases::LeaseJournal,
    replay::ReplayStore,
    Error, InstanceLock, MacPf, Result,
};
use rand::{rngs::OsRng, RngCore};
use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::Write,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    net::UdpSocket,
    time::{interval, timeout, Instant},
};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

#[cfg(target_os = "linux")]
use product_os_port_knock::LinuxNftables;

const KNOCK_ACK_TIMEOUT: Duration = Duration::from_secs(5);
const KNOCK_ACK_BUFFER_LEN: usize = 64;

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum KeyKind {
    Hmac,
}

#[derive(Debug, Parser)]
#[command(
    name = "pos-port-knock",
    version,
    about = "Temporary access leases for protected TCP and UDP services"
)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Validate the configuration and all referenced credential keys.
    Validate {
        /// Configuration path.
        #[arg(short, long)]
        config: PathBuf,
    },
    /// Run the UDP authorization daemon.
    Serve {
        /// Configuration path.
        #[arg(short, long)]
        config: PathBuf,
    },
    /// Generate a private HMAC-SHA-256 key.
    Keygen {
        /// Authentication method.
        #[arg(long, value_enum, default_value = "hmac")]
        method: KeyKind,
        /// Destination file; it must not already exist.
        #[arg(long)]
        output: PathBuf,
    },
    /// Send a single-packet authorization message.
    Knock {
        /// Daemon's UDP control endpoint.
        #[arg(long)]
        server: SocketAddr,
        /// Credential ID configured on the daemon.
        #[arg(long)]
        credential: String,
        /// Service ID configured on the daemon.
        #[arg(long)]
        service: String,
        /// Client-side key file.
        #[arg(long)]
        key: PathBuf,
        /// Authentication method configured for this credential.
        #[arg(long, value_enum, default_value = "hmac")]
        method: KeyKind,
        /// Client's externally visible address.
        #[arg(long)]
        source_ip: IpAddr,
    },
    /// Print the PF anchor instructions and rules for a macOS host.
    PfRules {
        /// Configuration path.
        #[arg(short, long)]
        config: PathBuf,
        /// Write only the anchor rules to a new file.
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Check generated PF rules without loading them.
    CheckPf {
        /// Configuration path.
        #[arg(short, long)]
        config: PathBuf,
    },
    /// Reconcile expired PF leases. Schedule this independently from the daemon.
    Expire {
        /// Configuration path.
        #[arg(short, long)]
        config: PathBuf,
    },
    /// Revoke active leases for one credential.
    Revoke {
        /// Configuration path.
        #[arg(short, long)]
        config: PathBuf,
        /// Credential ID whose leases will be removed.
        #[arg(long)]
        credential: String,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    init_logging();
    match run(Args::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("pos-port-knock: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> Result<()> {
    match args.command {
        Command::Validate { config } => {
            let config = Config::from_file(config)?;
            for credential in &config.credentials {
                if credential.enabled {
                    match credential.method.as_str() {
                        "hmac_spa_v1" => {
                            load_secret(credential.secret_file.as_ref().ok_or_else(|| {
                                Error::InvalidConfig(format!(
                                    "credential {} is missing secret_file",
                                    credential.id
                                ))
                            })?)?;
                        }
                        _ => {
                            return Err(Error::InvalidConfig(format!(
                                "unsupported method {}",
                                credential.method
                            )))
                        }
                    }
                }
            }
            println!("configuration and credential files are valid");
        }
        Command::Serve { config } => serve(config).await?,
        Command::Keygen { method, output } => keygen(method, &output)?,
        Command::Knock {
            server,
            credential,
            service,
            key,
            method,
            source_ip,
        } => send_knock(server, credential, service, key, method, source_ip).await?,
        Command::PfRules { config, output } => {
            let config = Config::from_file(config)?;
            if let Some(output) = output {
                write_new_file(&output, MacPf::render_policy(&config).as_bytes())?;
                println!("created {}", output.display());
            } else {
                print!("{}", MacPf::setup_instructions(&config));
            }
        }
        Command::CheckPf { config } => {
            let config = Config::from_file(config)?;
            MacPf::new().check_policy(&config)?;
            println!("generated PF rules pass the local pfctl parser");
        }
        Command::Expire { config } => expire(config)?,
        Command::Revoke { config, credential } => revoke(config, &credential)?,
    }
    Ok(())
}

async fn serve(path: PathBuf) -> Result<()> {
    let config = Arc::new(Config::from_file(&path)?);
    let state_dir = &config.daemon.state_dir;
    let replay = Arc::new(
        open_replay_store(
            &state_dir.join("replay.json"),
            config.daemon.replay_capacity,
        )
        .await?,
    );
    let journal = Arc::new(LeaseJournal::open(state_dir.join("leases.json"))?);
    let verifier = Arc::new(AuthVerifier::load(
        Arc::clone(&config),
        Arc::clone(&replay),
    )?);
    let backend = platform_backend()?;
    let now = unix_seconds()?;
    let active = journal.prune_and_effective(now)?;
    if cfg!(target_os = "macos") {
        MacPf::new().check_expiry_supervisor()?;
        backend.install_policy(&config)?;
    }
    backend.reconcile(&config, &active, now)?;

    let socket = UdpSocket::bind(config.daemon.control_bind)
        .await
        .map_err(|error| Error::Unavailable(format!("cannot bind control endpoint: {error}")))?;
    info!(bind = %config.daemon.control_bind, "port-knock daemon started");

    let mut packet = vec![0_u8; config.daemon.max_packet_bytes];
    let mut sweeper = interval(pf_sweep_interval());
    let mut rates = RateLimiter::default();
    loop {
        tokio::select! {
            received = socket.recv_from(&mut packet) => {
                let (length, peer) = received.map_err(|error| Error::Unavailable(format!("UDP receive failed: {error}")))?;
                let now = unix_seconds()?;
                if !rates.allow_source(peer.ip(), now, config.daemon.source_rate_limit_per_minute) {
                    continue;
                }
                let (attempt, _, _) = match KnockPacket::decode(&packet[..length]) {
                    Ok(decoded) => decoded,
                    Err(_) => continue,
                };
                let credential_limit = config
                    .credential(&attempt.credential_id)
                    .map(|credential| credential.rate_limit_per_minute)
                    .unwrap_or(5);
                if !rates.allow_credential(peer.ip(), &attempt.credential_id, now, credential_limit) {
                    continue;
                }
                let grant = match verifier.verify(&packet[..length], peer.ip(), now) {
                    Ok(grant) => grant,
                    Err(_) => continue,
                };
                let change = match journal.grant(&grant, now) {
                    Ok(change) => change,
                    Err(error) => {
                        warn!(service = %grant.service_id, source = %peer.ip(), error = %error, "could not persist access lease");
                        continue;
                    }
                };
                let effective = journal.effective(now)?;
                let expiry = effective
                    .iter()
                    .find(|lease| lease.service_id == grant.service_id && lease.source_ip == grant.source_ip)
                    .map(|lease| lease.expires_at)
                    .unwrap_or(change.lease.expires_at);
                let service = config
                    .service(&grant.service_id)
                    .ok_or_else(|| Error::InvalidConfig("verified service disappeared".to_owned()))?;
                if let Err(error) = backend.grant(service, grant.source_ip, expiry, now) {
                    if let Err(rollback_error) = journal.rollback(&change) {
                        warn!(error = %rollback_error, "failed to roll back journal after firewall update failure");
                    }
                    warn!(service = %grant.service_id, source = %peer.ip(), error = %error, "firewall denied lease installation");
                    continue;
                }
                info!(credential = %grant.credential_id, service = %grant.service_id, source = %peer.ip(), expires_at = expiry, "access lease granted");
                let acknowledgement = KnockAck { nonce: attempt.nonce }.encode();
                if let Err(error) = socket.send_to(&acknowledgement, peer).await {
                    warn!(source = %peer.ip(), error = %error, "could not send lease readiness acknowledgement");
                }
            }
            _ = sweeper.tick() => {
                let now = unix_seconds()?;
                journal.prune_expired(now)?;
                if cfg!(target_os = "macos") {
                    let active = journal.effective(now)?;
                    if let Err(error) = backend.reconcile(&config, &active, now) {
                        warn!(error = %error, "PF lease reconciliation failed");
                    }
                }
                rates.prune(now);
            }
            signal = shutdown_signal() => {
                signal.map_err(|error| Error::Unavailable(format!("shutdown signal failed: {error}")))?;
                info!("port-knock daemon stopping; active leases remain until expiry");
                break;
            }
        }
    }
    drop(replay);
    Ok(())
}

async fn open_replay_store(path: &Path, capacity: usize) -> Result<ReplayStore> {
    // The independent expiry job can briefly hold the process lock during
    // startup. Wait for it to finish while still rejecting a second daemon.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match ReplayStore::open(path, capacity) {
            Err(Error::AlreadyRunning) if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            result => return result,
        }
    }
}

fn expire(path: PathBuf) -> Result<()> {
    let config = Config::from_file(path)?;
    let _lock = match InstanceLock::acquire(config.daemon.state_dir.join("daemon.lock")) {
        Ok(lock) => lock,
        Err(Error::AlreadyRunning) => {
            println!("daemon is running; expiry reconciliation will be retried later");
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    let now = unix_seconds()?;
    let journal = match LeaseJournal::open(config.daemon.state_dir.join("leases.json")) {
        Ok(journal) => journal,
        Err(error) => {
            if cfg!(target_os = "macos") {
                if let Err(clear_error) = MacPf::new().reconcile(&config, &[], now) {
                    warn!(error = %clear_error, "could not fail closed with corrupted lease journal");
                }
            }
            return Err(error);
        }
    };
    journal.prune_expired(now)?;
    if cfg!(target_os = "macos") {
        let backend = platform_backend()?;
        let active = journal.effective(now)?;
        backend.reconcile(&config, &active, now)?;
    }
    Ok(())
}

fn revoke(path: PathBuf, credential_id: &str) -> Result<()> {
    let config = Config::from_file(path)?;
    let _lock = InstanceLock::acquire(config.daemon.state_dir.join("daemon.lock"))?;
    let journal = LeaseJournal::open(config.daemon.state_dir.join("leases.json"))?;
    let removed = journal.revoke_credential(credential_id)?;
    let active = journal.effective(unix_seconds()?)?;
    platform_backend()?.reconcile(&config, &active, unix_seconds()?)?;
    println!("removed {removed} lease(s); set enabled = false in the config to prevent new grants");
    Ok(())
}

fn platform_backend() -> Result<Box<dyn FirewallAdapter>> {
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(LinuxNftables::new()))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(MacPf::new()))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Err(Error::Unavailable(
            "only Linux and macOS firewall adapters are implemented".to_owned(),
        ))
    }
}

async fn send_knock(
    server: SocketAddr,
    credential_id: String,
    service_id: String,
    key_path: PathBuf,
    method: KeyKind,
    source_ip: IpAddr,
) -> Result<()> {
    let now = unix_seconds()?;
    let packet = KnockPacket::fresh(credential_id, service_id, source_ip, now);
    let _ = method;
    let encoded = packet.encode(&load_secret(&key_path)?)?;
    let bind_addr = if server.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let socket = UdpSocket::bind(bind_addr)
        .await
        .map_err(|error| Error::Unavailable(format!("cannot bind client socket: {error}")))?;
    socket.connect(server).await.map_err(|error| {
        Error::Unavailable(format!("cannot connect to daemon at {server}: {error}"))
    })?;
    socket.send(&encoded).await.map_err(|error| {
        Error::Unavailable(format!("cannot send authorization packet: {error}"))
    })?;
    wait_for_ack(&socket, packet.nonce, server).await?;
    println!("access lease installed; connect to the protected service before it expires");
    Ok(())
}

async fn wait_for_ack(socket: &UdpSocket, nonce: [u8; 16], server: SocketAddr) -> Result<()> {
    let deadline = Instant::now() + KNOCK_ACK_TIMEOUT;
    let mut response = [0_u8; KNOCK_ACK_BUFFER_LEN];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match timeout(remaining, socket.recv(&mut response)).await {
            Ok(Ok(length)) => {
                if let Ok(acknowledgement) = KnockAck::decode(&response[..length]) {
                    if acknowledgement.nonce == nonce {
                        return Ok(());
                    }
                }
            }
            Ok(Err(error)) => {
                return Err(Error::Unavailable(format!(
                    "failed while waiting for lease confirmation from {server}: {error}"
                )))
            }
            Err(_) => break,
        }
    }
    Err(Error::Unavailable(format!(
        "daemon at {server} did not confirm lease installation within {} seconds; the lease may still be active",
        KNOCK_ACK_TIMEOUT.as_secs()
    )))
}

fn keygen(method: KeyKind, path: &Path) -> Result<()> {
    match method {
        KeyKind::Hmac => {
            let mut key = [0_u8; 32];
            OsRng.fill_bytes(&mut key);
            write_new_file(path, format!("{}\n", hex::encode(key)).as_bytes())?;
            println!("created {}", path.display());
        }
    }
    Ok(())
}

fn write_new_file(path: &Path, contents: &[u8]) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|error| Error::io(path, error))?;
    file.write_all(contents)
        .and_then(|()| file.sync_all())
        .map_err(|error| Error::io(path, error))
}

fn unix_seconds() -> Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|error| Error::Unavailable(format!("system clock precedes Unix epoch: {error}")))
}

async fn shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await
    }
}

#[derive(Default)]
struct RateLimiter {
    source: HashMap<IpAddr, (u64, u32)>,
    credential: HashMap<(IpAddr, String), (u64, u32)>,
}

impl RateLimiter {
    fn allow_source(&mut self, source: IpAddr, now: u64, limit: u32) -> bool {
        if self.source.len() > 65_536 && !self.source.contains_key(&source) {
            return false;
        }
        allow_in_window(&mut self.source, source, now, limit)
    }

    fn allow_credential(&mut self, source: IpAddr, credential: &str, now: u64, limit: u32) -> bool {
        let key = (source, credential.to_owned());
        if self.credential.len() > 65_536 && !self.credential.contains_key(&key) {
            return false;
        }
        allow_in_window(&mut self.credential, key, now, limit)
    }

    fn prune(&mut self, now: u64) {
        self.source
            .retain(|_, (window, _)| now.saturating_sub(*window) < 60);
        self.credential
            .retain(|_, (window, _)| now.saturating_sub(*window) < 60);
    }
}

fn allow_in_window<K: Eq + std::hash::Hash>(
    entries: &mut HashMap<K, (u64, u32)>,
    key: K,
    now: u64,
    limit: u32,
) -> bool {
    let window = now / 60 * 60;
    let entry = entries.entry(key).or_insert((window, 0));
    if entry.0 != window {
        *entry = (window, 0);
    }
    if entry.1 >= limit {
        false
    } else {
        entry.1 += 1;
        true
    }
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
}

#[cfg(test)]
mod tests {
    use super::{open_replay_store, Duration, InstanceLock};

    #[tokio::test]
    async fn startup_waits_for_expiry_job_lock() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let lock = InstanceLock::acquire(directory.path().join("daemon.lock")).expect("lock");
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            drop(lock);
        });
        let store = open_replay_store(&directory.path().join("replay.json"), 10)
            .await
            .expect("open after expiry job releases the lock");
        release.await.expect("release task");
        drop(store);
    }
}
