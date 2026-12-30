//! Integration tests for packet, policy, lease, and firewall-rendering behavior.

#![allow(clippy::expect_used)]

use ipnet::IpNet;
use product_os_port_knock::{
    auth::{AuthVerifier, KnockAck, KnockPacket, VerifiedLease},
    config::{Config, CredentialConfig, DaemonConfig, ServiceConfig, Transport},
    firewall::{LinuxNftables, MacPf},
    leases::LeaseJournal,
    replay::ReplayStore,
    Error,
};
use std::{
    fs,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tempfile::tempdir;

fn test_config(secret_file: std::path::PathBuf, state_dir: std::path::PathBuf) -> Config {
    Config {
        daemon: DaemonConfig {
            control_bind: "0.0.0.0:40500"
                .parse::<SocketAddr>()
                .expect("valid address"),
            state_dir,
            max_message_age_seconds: 30,
            max_clock_skew_seconds: 5,
            replay_capacity: 100,
            lease_default_seconds: 300,
            max_packet_bytes: 1024,
            source_rate_limit_per_minute: 120,
        },
        services: vec![
            ServiceConfig {
                id: "ssh".to_owned(),
                transport: Transport::Tcp,
                port: 22,
                max_lease_seconds: 900,
            },
            ServiceConfig {
                id: "wireguard".to_owned(),
                transport: Transport::Udp,
                port: 51820,
                max_lease_seconds: 900,
            },
        ],
        credentials: vec![CredentialConfig {
            id: "laptop".to_owned(),
            enabled: true,
            method: "hmac_spa_v1".to_owned(),
            secret_file: Some(secret_file),
            services: vec!["ssh".to_owned(), "wireguard".to_owned()],
            source_cidrs: vec!["203.0.113.0/24".parse::<IpNet>().expect("valid CIDR")],
            max_lease_seconds: 600,
            rate_limit_per_minute: 30,
        }],
    }
}

fn write_key(directory: &std::path::Path) -> std::path::PathBuf {
    let path = directory.join("laptop.key");
    fs::write(&path, hex::encode([0x42_u8; 32])).expect("write key");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("protect key");
    }
    path
}

fn verifier(directory: &std::path::Path) -> (AuthVerifier, Vec<u8>, IpAddr) {
    let secret = write_key(directory);
    let config = Arc::new(test_config(secret, directory.join("state")));
    let replay = Arc::new(
        ReplayStore::open(directory.join("state/replay.json"), 100).expect("open replay store"),
    );
    let auth = AuthVerifier::load(config, replay).expect("load verifier");
    (auth, vec![0x42; 32], "203.0.113.8".parse().expect("IP"))
}

#[test]
fn spa_packet_round_trips_for_ipv4_and_ipv6() {
    for source in [
        IpAddr::V4(Ipv4Addr::new(203, 0, 113, 8)),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
    ] {
        let packet = KnockPacket {
            credential_id: "laptop".to_owned(),
            service_id: "ssh".to_owned(),
            issued_at: 1_800_000_000,
            nonce: [0xA5; 16],
            source_ip: source,
        };
        let wire = packet.encode(&[0x42; 32]).expect("encode packet");
        let (decoded, signed, signature) = KnockPacket::decode(&wire).expect("decode packet");
        assert_eq!(decoded, packet);
        assert_eq!(signed.len() + signature.len(), wire.len());
        assert_eq!(signature.len(), 32);
    }
}

#[test]
fn knock_ack_round_trips_and_rejects_malformed_responses() {
    let acknowledgement = KnockAck { nonce: [0x5A; 16] };
    let wire = acknowledgement.encode();
    assert_eq!(
        KnockAck::decode(&wire).expect("decode acknowledgement"),
        acknowledgement
    );
    assert!(KnockAck::decode(&wire[..wire.len() - 1]).is_err());

    let mut wrong_magic = wire;
    wrong_magic[0] ^= 1;
    assert!(KnockAck::decode(&wrong_magic).is_err());
}

#[test]
fn hmac_spa_v1_matches_the_published_wire_vector() {
    let packet = KnockPacket {
        credential_id: "laptop".to_owned(),
        service_id: "ssh".to_owned(),
        issued_at: 1_800_000_000,
        nonce: [0xA5; 16],
        source_ip: "203.0.113.8".parse().expect("IP"),
    };
    let encoded = packet.encode(&[0x42; 32]).expect("encode packet");
    assert_eq!(
        hex::encode(encoded),
        "504f534b010603000000006b49d200a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a504cb0071086c6170746f70737368c7f3c346f60177f1249c3db0c724567e00d426677bef1b7e82b11242bfde403a"
    );
}

#[test]
fn spa_decoder_rejects_every_truncated_prefix() {
    let packet = KnockPacket {
        credential_id: "laptop".to_owned(),
        service_id: "ssh".to_owned(),
        issued_at: 1_800_000_000,
        nonce: [7; 16],
        source_ip: "203.0.113.8".parse().expect("IP"),
    }
    .encode(&[0x42; 32])
    .expect("encode packet");
    for length in 0..packet.len() {
        assert!(KnockPacket::decode(&packet[..length]).is_err());
    }
}

#[test]
fn verifier_checks_mac_source_scope_freshness_and_replay() {
    let directory = tempdir().expect("tempdir");
    let (auth, key, source) = verifier(directory.path());
    let packet = KnockPacket {
        credential_id: "laptop".to_owned(),
        service_id: "ssh".to_owned(),
        issued_at: 1_800_000_000,
        nonce: [9; 16],
        source_ip: source,
    }
    .encode(&key)
    .expect("encode");
    let grant = auth.verify(&packet, source, 1_800_000_005).expect("verify");
    assert_eq!(grant.service_id, "ssh");
    assert_eq!(grant.duration, Duration::from_secs(300));
    assert!(matches!(
        auth.verify(&packet, source, 1_800_000_005),
        Err(Error::Authentication)
    ));

    let mut bad_mac = KnockPacket {
        credential_id: "laptop".to_owned(),
        service_id: "ssh".to_owned(),
        issued_at: 1_800_000_000,
        nonce: [10; 16],
        source_ip: source,
    }
    .encode(&key)
    .expect("encode");
    *bad_mac.last_mut().expect("MAC byte") ^= 1;
    assert!(matches!(
        auth.verify(&bad_mac, source, 1_800_000_005),
        Err(Error::Authentication)
    ));

    let wrong_source = auth.verify(&packet, "203.0.113.9".parse().expect("IP"), 1_800_000_005);
    assert!(matches!(wrong_source, Err(Error::Authentication)));
}

#[test]
fn verifier_rejects_expired_future_and_out_of_scope_requests() {
    let directory = tempdir().expect("tempdir");
    let (auth, key, source) = verifier(directory.path());
    let packet = |issued_at, service_id: &str, source_ip| {
        KnockPacket {
            credential_id: "laptop".to_owned(),
            service_id: service_id.to_owned(),
            issued_at,
            nonce: [issued_at as u8; 16],
            source_ip,
        }
        .encode(&key)
        .expect("encode")
    };
    assert!(matches!(
        auth.verify(&packet(1_800_000_000, "ssh", source), source, 1_800_000_031),
        Err(Error::Authentication)
    ));
    assert!(matches!(
        auth.verify(&packet(1_800_000_010, "ssh", source), source, 1_800_000_000),
        Err(Error::Authentication)
    ));
    assert!(matches!(
        auth.verify(
            &packet(1_800_000_000, "missing", source),
            source,
            1_800_000_000
        ),
        Err(Error::Authentication)
    ));
    assert!(matches!(
        auth.verify(
            &packet(1_800_000_000, "ssh", "198.51.100.9".parse().expect("IP")),
            "198.51.100.9".parse().expect("IP"),
            1_800_000_000
        ),
        Err(Error::Authentication)
    ));
}

#[test]
fn replay_store_persists_consumed_nonce_and_expires_entries() {
    let directory = tempdir().expect("tempdir");
    let path = directory.path().join("replay.json");
    {
        let store = ReplayStore::open(&path, 2).expect("open store");
        store
            .consume("credential:nonce", 110, 100)
            .expect("consume");
        assert!(matches!(
            store.consume("credential:nonce", 110, 100),
            Err(Error::Authentication)
        ));
    }
    let store = ReplayStore::open(&path, 2).expect("reopen store");
    assert!(matches!(
        store.consume("credential:nonce", 110, 105),
        Err(Error::Authentication)
    ));
    store
        .consume("credential:nonce", 120, 110)
        .expect("expired value can be reused");
}

#[test]
fn replay_store_serializes_concurrent_consumption() {
    let directory = tempdir().expect("tempdir");
    let store =
        Arc::new(ReplayStore::open(directory.path().join("replay.json"), 10).expect("store"));
    let mut workers = Vec::new();
    for _ in 0..8 {
        let store = Arc::clone(&store);
        workers.push(std::thread::spawn(move || {
            store.consume("same", 500, 100).is_ok()
        }));
    }
    let successes = workers
        .into_iter()
        .map(|worker| worker.join().expect("join"))
        .filter(|success| *success)
        .count();
    assert_eq!(successes, 1);
}

#[test]
fn leases_aggregate_credentials_and_roll_back_failed_grants() {
    let directory = tempdir().expect("tempdir");
    let journal = LeaseJournal::open(directory.path().join("leases.json")).expect("journal");
    let ip: IpAddr = "203.0.113.8".parse().expect("IP");
    let first = VerifiedLease {
        credential_id: "laptop".to_owned(),
        service_id: "ssh".to_owned(),
        source_ip: ip,
        duration: Duration::from_secs(300),
    };
    let initial = journal.grant(&first, 100).expect("grant");
    let extended = VerifiedLease {
        duration: Duration::from_secs(600),
        ..first.clone()
    };
    let change = journal.grant(&extended, 110).expect("extend");
    assert_eq!(
        change.previous.as_ref().map(|lease| lease.expires_at),
        Some(400)
    );
    journal.rollback(&change).expect("rollback");
    assert_eq!(
        journal.effective(110).expect("effective")[0].expires_at,
        400
    );

    let second = VerifiedLease {
        credential_id: "ops".to_owned(),
        duration: Duration::from_secs(500),
        ..first
    };
    journal.grant(&second, 110).expect("second credential");
    assert_eq!(
        journal.effective(110).expect("effective")[0].expires_at,
        610
    );
    journal.revoke_credential("ops").expect("revoke second");
    assert_eq!(
        journal.effective(110).expect("effective")[0].expires_at,
        400
    );
    journal.revoke_credential("laptop").expect("revoke first");
    assert!(journal.effective(110).expect("effective").is_empty());

    let expired = journal.grant(&second, 100).expect("grant expired sample");
    assert_eq!(expired.lease.expires_at, 600);
    assert_eq!(journal.prune_expired(600).expect("prune"), 1);
    assert!(journal.active(600).expect("active").is_empty());
    let _ = initial;
}

#[test]
fn configuration_rejects_duplicate_protected_ports() {
    let directory = tempdir().expect("tempdir");
    let key = write_key(directory.path());
    let mut config = test_config(key, directory.path().join("state"));
    config.services.push(ServiceConfig {
        id: "ssh_other".to_owned(),
        transport: Transport::Tcp,
        port: 22,
        max_lease_seconds: 10,
    });
    assert!(config.validate().is_err());
}

#[test]
fn state_lock_prevents_a_second_daemon_process() {
    let directory = tempdir().expect("tempdir");
    let path = directory.path().join("daemon.lock");
    let _first = product_os_port_knock::InstanceLock::acquire(&path).expect("first lock");
    assert!(matches!(
        product_os_port_knock::InstanceLock::acquire(&path),
        Err(Error::AlreadyRunning)
    ));
}

#[test]
fn repository_example_configuration_parses() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/port-knock.toml");
    let config = Config::from_file(path).expect("parse example config");
    assert_eq!(config.services.len(), 2);
    assert_eq!(config.credentials.len(), 2);
    assert_eq!(config.credentials[1].services, vec!["ssh"]);
}

#[test]
fn firewall_renderers_guard_ports_and_scope_leases_to_source() {
    let directory = tempdir().expect("tempdir");
    let config = test_config(write_key(directory.path()), directory.path().join("state"));
    let nft = LinuxNftables::render_policy(&config);
    assert!(nft.contains("ip saddr . tcp dport @allow_tcp4 accept"));
    assert!(nft.contains("ip6 saddr . tcp dport @allow_tcp6 accept"));
    assert!(nft.contains("reject with tcp reset"));
    assert!(nft.contains("reject with icmpx type port-unreachable"));

    let tcp = &config.services[0];
    let element = LinuxNftables::render_grant(tcp, "203.0.113.8".parse().expect("IP"), 130, 100)
        .expect("nft element");
    assert!(element.contains("203.0.113.8 . 22 timeout 30s"));
    assert!(
        LinuxNftables::render_grant(tcp, "203.0.113.8".parse().expect("IP"), 100, 100).is_err()
    );

    let pf = MacPf::render_policy(&config);
    assert!(pf.starts_with("# product-os-port-knock:v1"));
    assert!(pf.contains("block return-rst in quick proto tcp"));
    assert!(pf.contains("block return-icmp in quick proto udp"));
    assert!(pf.contains("port = 22"));
    assert!(pf.contains("port = 51820"));
}
