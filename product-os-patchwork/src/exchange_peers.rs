use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

const PEER_CONFIGURATION_SCHEMA: u32 = 1;
const EXCHANGE_TIPS_SCHEMA: u32 = 1;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExchangePeer {
    endpoint: String,
    repository: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExchangeDestination {
    peer: String,
    thread: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PeerConfiguration {
    schema_version: u32,
    #[serde(default)]
    peers: BTreeMap<String, ExchangePeer>,
    #[serde(default)]
    destinations: BTreeMap<String, ExchangeDestination>,
}

impl Default for PeerConfiguration {
    fn default() -> Self {
        Self {
            schema_version: PEER_CONFIGURATION_SCHEMA,
            peers: BTreeMap::new(),
            destinations: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExchangeTips {
    schema_version: u32,
    #[serde(default)]
    peers: BTreeMap<String, BTreeMap<String, Option<String>>>,
}

impl Default for ExchangeTips {
    fn default() -> Self {
        Self {
            schema_version: EXCHANGE_TIPS_SCHEMA,
            peers: BTreeMap::new(),
        }
    }
}

fn peer_config_path(root: &Path) -> std::path::PathBuf {
    root.join("exchange-peers.json")
}

fn exchange_tips_path(root: &Path) -> std::path::PathBuf {
    root.join("exchange-tips.json")
}

fn read_config(root: &Path) -> Result<PeerConfiguration, String> {
    let path = peer_config_path(root);
    if !path.exists() {
        return Ok(PeerConfiguration::default());
    }
    let config: PeerConfiguration =
        serde_json::from_slice(&fs::read(path).map_err(super::display)?)
            .map_err(|error| format!("invalid peer configuration: {error}"))?;
    if config.schema_version != PEER_CONFIGURATION_SCHEMA {
        return Err(format!(
            "unsupported peer configuration schema version {}",
            config.schema_version
        ));
    }
    for (name, peer) in &config.peers {
        validate_peer_name(name)?;
        validate_endpoint(&peer.endpoint)?;
        validate_repository(&peer.repository)?;
    }
    for (thread, destination) in &config.destinations {
        super::validate_thread_name(thread)?;
        validate_peer_name(&destination.peer)?;
        super::validate_thread_name(&destination.thread)?;
    }
    Ok(config)
}

fn write_config(root: &Path, config: &PeerConfiguration) -> Result<(), String> {
    super::atomic_write(
        &peer_config_path(root),
        &serde_json::to_vec_pretty(config).map_err(super::display)?,
    )
}

fn read_exchange_tips(root: &Path) -> Result<ExchangeTips, String> {
    let path = exchange_tips_path(root);
    if !path.exists() {
        return Ok(ExchangeTips::default());
    }
    let refs: ExchangeTips = serde_json::from_slice(&fs::read(path).map_err(super::display)?)
        .map_err(|error| format!("invalid exchange tips: {error}"))?;
    if refs.schema_version != EXCHANGE_TIPS_SCHEMA {
        return Err(format!(
            "unsupported exchange tips schema version {}",
            refs.schema_version
        ));
    }
    for (peer, threads) in &refs.peers {
        validate_peer_name(peer)?;
        for (thread, tip) in threads {
            super::validate_thread_name(thread)?;
            if let Some(tip) = tip {
                validate_revision_id(tip)?;
            }
        }
    }
    Ok(refs)
}

fn write_exchange_tips(root: &Path, refs: &ExchangeTips) -> Result<(), String> {
    super::atomic_write(
        &exchange_tips_path(root),
        &serde_json::to_vec_pretty(refs).map_err(super::display)?,
    )
}

fn validate_peer_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 64
        || !name.as_bytes()[0].is_ascii_alphanumeric()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err("peer name must start with a letter or digit and contain only letters, digits, '.', '_' or '-'".into());
    }
    Ok(())
}

fn validate_endpoint(endpoint: &str) -> Result<(), String> {
    if endpoint.is_empty()
        || endpoint.starts_with('-')
        || endpoint
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return Err(
            "SSH endpoint must be a non-empty host or SSH config alias without whitespace".into(),
        );
    }
    Ok(())
}

fn validate_repository(repository: &str) -> Result<(), String> {
    let path = Path::new(repository);
    if repository.is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Err(
            "peer repository selector must be a relative path without '.' or '..' components"
                .into(),
        );
    }
    Ok(())
}

fn validate_revision_id(value: &str) -> Result<(), String> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("exchange tip contains an invalid revision ID".into());
    }
    Ok(())
}

fn peer<'a>(config: &'a PeerConfiguration, name: &str) -> Result<&'a ExchangePeer, String> {
    config.peers.get(name).ok_or_else(|| {
        format!("unknown exchange peer '{name}'; add it with 'patchwork thread exchange peer add'")
    })
}

pub(super) fn command(cwd: &Path, args: &[String]) -> Result<(), String> {
    let action = args
        .first()
        .map(String::as_str)
        .ok_or("thread exchange peer requires add, list, show, or remove")?;
    let root = super::repo(cwd)?;
    match action {
        "list" if args.len() == 1 => {
            let config = read_config(&root)?;
            for (name, peer) in config.peers {
                println!("{name}\t{}\t{}", peer.endpoint, peer.repository);
            }
            Ok(())
        }
        "show" if args.len() == 2 => {
            let config = read_config(&root)?;
            let value = peer(&config, &args[1])?;
            let refs = read_exchange_tips(&root)?;
            println!("name: {}\nendpoint: {}\nrepository: {}", args[1], value.endpoint, value.repository);
            if let Some(threads) = refs.peers.get(&args[1]) {
                for (thread, tip) in threads {
                    println!("exchange tip: {thread} {}", tip.as_deref().unwrap_or("<empty>"));
                }
            }
            Ok(())
        }
        "add" => add_peer(&root, &args[1..]),
        "remove" if args.len() == 2 => remove_peer(&root, &args[1]),
        _ => Err("usage: patchwork thread exchange peer add <name> --to <ssh-host> --repository <selector> | list | show <name> | remove <name>".into()),
    }
}

fn add_peer(root: &Path, args: &[String]) -> Result<(), String> {
    let name = args
        .first()
        .ok_or("thread exchange peer add requires a name")?;
    validate_peer_name(name)?;
    let mut endpoint = None;
    let mut repository = None;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--to" if endpoint.is_none() => {
                endpoint = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("peer add --to requires an SSH endpoint")?
                        .clone(),
                );
                index += 2;
            }
            "--repository" if repository.is_none() => {
                repository = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("peer add --repository requires a selector")?
                        .clone(),
                );
                index += 2;
            }
            _ => {
                return Err(
                    "usage: patchwork thread exchange peer add <name> --to <ssh-host> --repository <selector>"
                        .into(),
                )
            }
        }
    }
    let endpoint = endpoint.ok_or("peer add requires --to <ssh-host>")?;
    let repository = repository.ok_or("peer add requires --repository <selector>")?;
    validate_endpoint(&endpoint)?;
    validate_repository(&repository)?;
    let _lock = super::acquire_thread_lock(root, "exchange-peer-config")?;
    let mut config = read_config(root)?;
    if config.peers.contains_key(name) {
        return Err(format!("peer '{name}' already exists"));
    }
    config.peers.insert(
        name.clone(),
        ExchangePeer {
            endpoint,
            repository,
        },
    );
    write_config(root, &config)?;
    println!("Added peer {name}");
    Ok(())
}

fn remove_peer(root: &Path, name: &str) -> Result<(), String> {
    validate_peer_name(name)?;
    let _lock = super::acquire_thread_lock(root, "exchange-peer-config")?;
    let mut config = read_config(root)?;
    if !config.peers.contains_key(name) {
        return Err(format!("unknown peer '{name}'"));
    }
    config
        .destinations
        .retain(|_, destination| destination.peer != name);
    config.peers.remove(name);
    write_config(root, &config)?;
    println!("Removed exchange peer {name}; received history remains available in exchange tips");
    Ok(())
}

pub(super) fn exchange_tip(
    root: &Path,
    peer: &str,
    thread: &str,
) -> Result<Option<Option<String>>, String> {
    let refs = read_exchange_tips(root)?;
    Ok(refs
        .peers
        .get(peer)
        .and_then(|threads| threads.get(thread))
        .cloned())
}

pub(super) fn set_exchange_tip(
    root: &Path,
    peer: &str,
    thread: &str,
    expected_exists: bool,
    expected_tip: Option<&str>,
    new_tip: Option<&str>,
) -> Result<(), String> {
    validate_peer_name(peer)?;
    super::validate_thread_name(thread)?;
    if let Some(tip) = new_tip {
        validate_revision_id(tip)?;
    }
    let mut refs = read_exchange_tips(root)?;
    let current = refs.peers.get(peer).and_then(|threads| threads.get(thread));
    if current.is_some_and(|tip| tip.as_deref() == new_tip) {
        return Ok(());
    }
    if current.is_some() != expected_exists || current.and_then(Option::as_deref) != expected_tip {
        return Err(format!(
            "exchange tip '{peer}/{thread}' changed during prefetch; retry prefetch"
        ));
    }
    refs.peers
        .entry(peer.to_owned())
        .or_default()
        .insert(thread.to_owned(), new_tip.map(str::to_owned));
    write_exchange_tips(root, &refs)
}

pub(super) fn all_exchange_tips(root: &Path) -> Result<Vec<String>, String> {
    Ok(read_exchange_tips(root)?
        .peers
        .into_values()
        .flat_map(|threads| threads.into_values().flatten())
        .collect())
}

pub(super) fn exchange_tip_lines(
    root: &Path,
) -> Result<Vec<(String, String, Option<String>)>, String> {
    Ok(read_exchange_tips(root)?
        .peers
        .into_iter()
        .flat_map(|(peer, threads)| {
            threads
                .into_iter()
                .map(move |(thread, tip)| (peer.clone(), thread, tip))
        })
        .collect())
}

pub(super) fn prefetch(cwd: &Path, args: &[String]) -> Result<(), String> {
    let name = args.first().ok_or("usage: patchwork thread exchange prefetch <peer> [thread] [--include-loom-coordination]")?.as_str();
    let mut thread = None;
    let mut include_coordination = false;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--include-loom-coordination" if !include_coordination => {
                include_coordination = true;
                index += 1;
            }
            value if !value.starts_with('-') && thread.is_none() => {
                thread = Some(value);
                index += 1;
            }
            value => {
                return Err(format!(
                    "unsupported thread exchange prefetch argument '{value}'"
                ))
            }
        }
    }
    let root = super::repo(cwd)?;
    let config = read_config(&root)?;
    let peer = peer(&config, name)?;
    if let Some(thread) = thread {
        super::validate_thread_name(thread)?;
    }
    super::thread_exchange::prefetch_peer(
        cwd,
        name,
        &peer.endpoint,
        &peer.repository,
        thread,
        include_coordination,
    )
}

pub(super) fn library_peer(cwd: &Path, name: &str) -> Result<(String, String), String> {
    let root = super::repo(cwd)?;
    let config = read_config(&root)?;
    let selected = peer(&config, name)?;
    Ok((selected.endpoint.clone(), selected.repository.clone()))
}

pub(super) fn peer_configuration_rows(cwd: &Path) -> Result<Vec<(String, String, String)>, String> {
    let root = super::repo(cwd)?;
    Ok(read_config(&root)?
        .peers
        .into_iter()
        .map(|(name, peer)| (name, peer.endpoint, peer.repository))
        .collect())
}

pub(super) fn saved_destination(
    root: &Path,
    thread: &str,
) -> Result<Option<(String, String)>, String> {
    let config = read_config(root)?;
    Ok(config
        .destinations
        .get(thread)
        .map(|destination| (destination.peer.clone(), destination.thread.clone())))
}

pub(super) fn publish_to_peer(
    cwd: &Path,
    peer_name: &str,
    local_thread: &str,
    peer_thread: &str,
    set_destination: bool,
    preview: bool,
    json: bool,
    include_loom_coordination: bool,
) -> Result<(), String> {
    super::validate_thread_name(local_thread)?;
    super::validate_thread_name(peer_thread)?;
    let root = super::repo(cwd)?;
    let config = read_config(&root)?;
    let selected_peer = peer(&config, peer_name)?.clone();
    let mut command = vec![
        "publish".to_owned(),
        local_thread.to_owned(),
        "--to".to_owned(),
        selected_peer.endpoint.clone(),
        "--repository".to_owned(),
        selected_peer.repository.clone(),
        "--as".to_owned(),
        peer_thread.to_owned(),
    ];
    if preview {
        command.push("--preview".into());
    }
    if json {
        command.push("--json".into());
    }
    if include_loom_coordination {
        command.push("--include-loom-coordination".into());
    }
    super::thread_exchange::command(cwd, &command)?;
    if set_destination && !preview {
        let _lock = super::acquire_thread_lock(&root, "exchange-peer-config")?;
        let mut updated = read_config(&root)?;
        if !updated.peers.get(peer_name).is_some_and(|configured| {
            configured.endpoint == selected_peer.endpoint
                && configured.repository == selected_peer.repository
        }) {
            return Err("publication succeeded, but the exchange peer changed before the destination could be saved; inspect the exchange peer and retry with --set-destination".into());
        }
        updated.destinations.insert(
            local_thread.to_owned(),
            ExchangeDestination {
                peer: peer_name.to_owned(),
                thread: peer_thread.to_owned(),
            },
        );
        write_config(&root, &updated)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn peer_names_endpoints_and_repository_selectors_are_constrained() {
        for name in ["", ".", "../origin", "origin/other", "-origin"] {
            assert!(validate_peer_name(name).is_err(), "accepted {name:?}");
        }
        for name in ["origin", "nas-1", "peer.local", "peer_2"] {
            assert!(validate_peer_name(name).is_ok(), "rejected {name:?}");
        }

        for endpoint in ["", "-oProxyCommand=malicious", "user@host\ncommand"] {
            assert!(
                validate_endpoint(endpoint).is_err(),
                "accepted {endpoint:?}"
            );
        }
        assert!(validate_endpoint("patchwork-nas").is_ok());
        assert!(validate_endpoint("operator@nas.local").is_ok());

        for repository in [
            "",
            ".",
            "..",
            "../outside",
            "repo/../../outside",
            "/srv/repo",
        ] {
            assert!(
                validate_repository(repository).is_err(),
                "accepted {repository:?}"
            );
        }
        for repository in ["demo", "projects/demo"] {
            assert!(
                validate_repository(repository).is_ok(),
                "rejected {repository:?}"
            );
        }
    }

    #[test]
    fn exchange_tip_updates_use_compare_and_swap() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let first = "a".repeat(64);
        let second = "b".repeat(64);

        set_exchange_tip(root, "origin", "weft", false, None, Some(&first)).unwrap();
        assert_eq!(
            exchange_tip(root, "origin", "weft").unwrap(),
            Some(Some(first.clone()))
        );

        let stale = set_exchange_tip(root, "origin", "weft", false, None, Some(&second));
        assert!(stale.unwrap_err().contains("changed during prefetch"));
        assert_eq!(
            exchange_tip(root, "origin", "weft").unwrap(),
            Some(Some(first.clone()))
        );

        set_exchange_tip(root, "origin", "weft", true, Some(&first), Some(&second)).unwrap();
        assert_eq!(
            exchange_tip(root, "origin", "weft").unwrap(),
            Some(Some(second))
        );
    }

    #[test]
    fn removing_exchange_peer_configuration_preserves_received_tips() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let mut config = PeerConfiguration::default();
        config.peers.insert(
            "home".into(),
            ExchangePeer {
                endpoint: "patchwork-nas".into(),
                repository: "demo".into(),
            },
        );
        config.destinations.insert(
            "weft".into(),
            ExchangeDestination {
                peer: "home".into(),
                thread: "main".into(),
            },
        );
        write_config(root, &config).unwrap();
        let tip = "c".repeat(64);
        set_exchange_tip(root, "home", "main", false, None, Some(&tip)).unwrap();

        remove_peer(root, "home").unwrap();

        let config = read_config(root).unwrap();
        assert!(!config.peers.contains_key("home"));
        assert!(config.destinations.is_empty());
        assert_eq!(exchange_tip(root, "home", "main").unwrap(), Some(Some(tip)));
    }
}
