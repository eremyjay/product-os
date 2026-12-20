use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const EXCHANGE_SCHEMA_VERSION: u32 = 1;
const EXCHANGE_PROTOCOL_VERSION: u32 = 1;
const EXCHANGE_DELTA_PROTOCOL_VERSION: u32 = 2;
const EXCHANGE_WANTS_HAVES_PROTOCOL_VERSION: u32 = 3;
const EXCHANGE_COORDINATION_PROTOCOL_VERSION: u32 = 4;
const EXCHANGE_WIRE_PROTOCOL_VERSION: u32 = 3;
const MANIFEST_LIMIT: u64 = 16 * 1024 * 1024;
const RECEIVE_CHUNK_BYTES: u64 = 4 * 1024 * 1024;
const WIRE_HEADER_LIMIT: u32 = 1024 * 1024;
const REMOTE_PACK_LIMIT: u64 = 4 * 1024 * 1024 * 1024;
const EXCHANGE_PROGRESS_INTERVAL: u64 = 4 * 1024 * 1024;
const EXCHANGE_INVENTORY_PAGE_SIZE: usize = 4000;
const EXCHANGE_NETWORK_CHUNK_BYTES: u64 = 4 * 1024 * 1024;

fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExchangeWireRequest {
    schema_version: u32,
    protocol_version: u32,
    operation: String,
    repository: String,
    #[serde(default)]
    thread: Option<String>,
    #[serde(default)]
    expected_tip: Option<String>,
    #[serde(default)]
    source_tip: Option<String>,
    #[serde(default)]
    manifest_length: u64,
    #[serde(default)]
    pack_length: u64,
    #[serde(default)]
    wants_length: u64,
    #[serde(default)]
    inventory_kind: Option<String>,
    #[serde(default)]
    inventory_offset: usize,
    #[serde(default)]
    inventory_limit: usize,
    #[serde(default)]
    transfer_id: Option<String>,
    #[serde(default)]
    pack_offset: u64,
    #[serde(default)]
    pack_chunk_length: u64,
    #[serde(default)]
    include_loom_coordination: bool,
}

#[derive(Debug, Deserialize, Serialize)]
struct ExchangeWireResponse {
    schema_version: u32,
    protocol_version: u32,
    ok: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    thread: Option<String>,
    #[serde(default)]
    thread_tip: Option<String>,
    #[serde(default)]
    protected: bool,
    #[serde(default)]
    report: Option<ExchangeReport>,
    #[serde(default)]
    manifest_length: u64,
    #[serde(default)]
    pack_length: u64,
    #[serde(default)]
    transferred_swatches: usize,
    #[serde(default)]
    threads: Vec<RemoteThreadInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inventory: Option<ExchangeInventoryPage>,
    #[serde(default)]
    next_offset: u64,
    #[serde(default)]
    transfer_complete: bool,
    #[serde(default)]
    pack_offset: u64,
    #[serde(default)]
    pack_chunk_length: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExchangeWants {
    revision_ids: Vec<String>,
    swatches: Vec<ExchangeSwatch>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct ExchangeInventoryPage {
    kind: String,
    offset: usize,
    total: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    revision_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    swatches: Vec<ExchangeSwatch>,
}

struct ExchangeInventory {
    revision_ids: BTreeSet<String>,
    swatches: BTreeMap<String, String>,
}

struct ExchangeTransferPlan {
    required: BTreeMap<String, String>,
    transfer: BTreeMap<String, String>,
    general_wants_haves: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExchangeUploadState {
    schema_version: u32,
    transfer_id: String,
    thread: String,
    expected_tip: Option<String>,
    manifest_sha256: String,
    manifest_length: u64,
    pack_length: u64,
    next_offset: u64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExchangeDownloadState {
    schema_version: u32,
    transfer_id: String,
    manifest_sha256: String,
    manifest_length: u64,
    pack_id: Option<String>,
    pack_length: u64,
    next_offset: u64,
}

#[derive(Clone, Copy)]
struct ExchangeExportChunk {
    offset: u64,
    length: u64,
    pack_length: u64,
}

#[derive(Serialize)]
struct ExchangeProgress {
    schema_version: u32,
    event: &'static str,
    operation: String,
    phase: &'static str,
    thread: Option<String>,
    observed_tip: Option<String>,
    package_tip: Option<String>,
    bytes_sent: u64,
    bytes_received: u64,
    bytes_total: Option<u64>,
}

struct ExchangeProgressContext {
    operation: String,
    thread: Option<String>,
    observed_tip: Option<String>,
    package_tip: Option<String>,
}

impl ExchangeProgressContext {
    fn emit(
        &self,
        phase: &'static str,
        bytes_sent: u64,
        bytes_received: u64,
        bytes_total: Option<u64>,
    ) {
        let event = ExchangeProgress {
            schema_version: 1,
            event: "thread_exchange_progress",
            operation: self.operation.clone(),
            phase,
            thread: self.thread.clone(),
            observed_tip: self.observed_tip.clone(),
            package_tip: self.package_tip.clone(),
            bytes_sent,
            bytes_received,
            bytes_total,
        };
        if let Ok(json) = serde_json::to_string(&event) {
            eprintln!("{json}");
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RemoteThreadInfo {
    name: String,
    revision: Option<String>,
    protected: bool,
}

struct ExchangeWireReply {
    response: ExchangeWireResponse,
    package: Option<TemporaryExchangePackage>,
}

struct TemporaryExchangePackage(PathBuf);

impl TemporaryExchangePackage {
    fn create() -> Result<Self, String> {
        let path = env::temp_dir().join(format!(
            "patchwork-exchange-{}-{}",
            std::process::id(),
            super::temporary_file_nonce()
        ));
        fs::create_dir(&path).map_err(super::display)?;
        Ok(Self(path))
    }
}

impl Drop for TemporaryExchangePackage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct ExchangeSwatch {
    id: String,
    kind: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExchangeManifest {
    schema_version: u32,
    protocol_version: u32,
    source_thread: String,
    tip: Option<String>,
    revision_ids: Vec<String>,
    swatches: Vec<ExchangeSwatch>,
    swatch_pack_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transfer_swatches: Option<Vec<ExchangeSwatch>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    coordination_records: Option<Vec<super::loom_coordination::CoordinationExportRecord>>,
    #[serde(default, skip_serializing_if = "is_zero")]
    coordination_omitted_records: usize,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PendingExchangeReceive {
    source_thread: String,
    target_thread: String,
    #[serde(default, alias = "target_remote")]
    target_peer: Option<String>,
    target_tip: Option<String>,
    #[serde(default)]
    previous_tip: Option<String>,
    #[serde(default)]
    update_existing: bool,
    swatch_pack_id: Option<String>,
    #[serde(default)]
    package_path: Option<String>,
    #[serde(default)]
    manifest_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    coordination_records: Option<Vec<super::loom_coordination::CoordinationExportRecord>>,
    #[serde(default)]
    pack_bytes: u64,
    #[serde(default)]
    copied_bytes: u64,
    timestamp: u64,
}

pub(super) fn command(cwd: &Path, args: &[String]) -> Result<(), String> {
    let action = args
        .first()
        .map(String::as_str)
        .ok_or("thread exchange requires prepare, verify, receive, publish, peer, prefetch, serve, or discard")?;
    match action {
        "prepare" => prepare(cwd, &args[1..]),
        "verify" => verify_command(&args[1..]),
        "receive" => receive(cwd, &args[1..]),
        "publish" => publish(cwd, &args[1..]),
        "peer" => super::exchange_peers::command(cwd, &args[1..]),
        "prefetch" => super::exchange_peers::prefetch(cwd, &args[1..]),
        "list" => list_remote_threads(&args[1..]),
        "serve" => serve(),
        "discard" => discard(cwd, &args[1..]),
        _ => Err(
            "thread exchange supports prepare, verify, receive, publish, peer, prefetch, list, serve, and discard"
                .into(),
        ),
    }
}

fn list_remote_threads(args: &[String]) -> Result<(), String> {
    let mut endpoint = None;
    let mut repository = None;
    let mut json = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--from" => {
                if endpoint.is_some() {
                    return Err("thread exchange list accepts --from only once".into());
                }
                endpoint = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("thread exchange list --from requires an SSH target")?
                        .clone(),
                );
                index += 2;
            }
            "--repository" => {
                if repository.is_some() {
                    return Err("thread exchange list accepts --repository only once".into());
                }
                repository = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("thread exchange list --repository requires a remote selector")?
                        .clone(),
                );
                index += 2;
            }
            "--json" => {
                json = true;
                index += 1;
            }
            argument => {
                return Err(format!(
                    "unsupported thread exchange list argument '{argument}'"
                ))
            }
        }
    }
    let endpoint = endpoint.ok_or("thread exchange list requires --from <user@host>")?;
    let repository = repository.ok_or("thread exchange list requires --repository <selector>")?;
    validate_repository_selector(&repository)?;
    let threads = remote_thread_infos(&endpoint, &repository)?;
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"operation":"thread_exchange_remote_list","endpoint":endpoint,"repository":repository,"threads":threads})
        );
    } else {
        for thread in threads {
            println!(
                "{} {}{}",
                thread.name,
                thread.revision.as_deref().unwrap_or("<empty>"),
                if thread.protected { " [protected]" } else { "" }
            );
        }
    }
    Ok(())
}

fn remote_thread_infos(endpoint: &str, repository: &str) -> Result<Vec<RemoteThreadInfo>, String> {
    let request = ExchangeWireRequest {
        schema_version: EXCHANGE_SCHEMA_VERSION,
        protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
        operation: "list".into(),
        repository: repository.to_owned(),
        thread: None,
        expected_tip: None,
        source_tip: None,
        manifest_length: 0,
        pack_length: 0,
        wants_length: 0,
        inventory_kind: None,
        inventory_offset: 0,
        inventory_limit: 0,
        transfer_id: None,
        pack_offset: 0,
        pack_chunk_length: 0,
        include_loom_coordination: false,
    };
    let response = run_ssh_exchange(endpoint, &request, None, None, None, false)?;
    if !response.ok {
        return Err(response
            .error
            .unwrap_or_else(|| "remote exchange list failed".into()));
    }
    Ok(response.threads)
}

pub(super) fn inspect_peer_thread(
    endpoint: &str,
    repository: &str,
    thread: &str,
) -> Result<(Option<String>, bool, bool), String> {
    super::validate_thread_name(thread)?;
    let threads = remote_thread_infos(endpoint, repository)?;
    Ok(threads
        .into_iter()
        .find(|entry| entry.name == thread)
        .map(|entry| (entry.revision, entry.protected, true))
        .unwrap_or((None, false, false)))
}

fn publish(cwd: &Path, args: &[String]) -> Result<(), String> {
    let explicit_thread = args
        .first()
        .filter(|value| !value.starts_with('-'))
        .cloned();
    let root = super::repo(cwd)?;
    let thread = explicit_thread
        .clone()
        .unwrap_or(super::active_thread(&root)?);
    super::validate_thread_name(&thread)?;

    let mut peer_name = None;
    let mut peer_thread = None;
    let mut set_destination = false;
    let mut preview = false;
    let mut json = false;
    let mut has_direct_endpoint = false;
    let mut include_loom_coordination = false;
    let mut index = usize::from(explicit_thread.is_some());
    while index < args.len() {
        match args[index].as_str() {
            "--peer" => {
                if peer_name.is_some() {
                    return Err("thread exchange publish accepts --peer only once".into());
                }
                peer_name = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("thread exchange publish --peer requires a configured peer name")?
                        .clone(),
                );
                index += 2;
            }
            "--as" => {
                if peer_thread.is_some() {
                    return Err("thread exchange publish accepts --as only once".into());
                }
                peer_thread = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("thread exchange publish --as requires a peer thread name")?
                        .clone(),
                );
                index += 2;
            }
            "--set-destination" => {
                if set_destination {
                    return Err(
                        "thread exchange publish accepts --set-destination only once".into(),
                    );
                }
                set_destination = true;
                index += 1;
            }
            "--to" | "--repository" => {
                has_direct_endpoint = true;
                index += 2;
            }
            "--preview" | "--dry-run" => {
                preview = true;
                index += 1;
            }
            "--json" => {
                json = true;
                index += 1;
            }
            "--include-loom-coordination" => {
                if include_loom_coordination {
                    return Err(
                        "thread exchange publish accepts --include-loom-coordination only once"
                            .into(),
                    );
                }
                include_loom_coordination = true;
                index += 1;
            }
            argument => {
                return Err(format!(
                    "unsupported thread exchange publish argument '{argument}'"
                ))
            }
        }
    }
    if peer_name.is_some() {
        if has_direct_endpoint {
            return Err(
                "thread exchange publish cannot combine --peer with --to or --repository".into(),
            );
        }
        if preview && set_destination {
            return Err("--set-destination requires a completed publication and cannot be combined with --preview".into());
        }
        let peer_thread = peer_thread.unwrap_or_else(|| thread.clone());
        return super::exchange_peers::publish_to_peer(
            cwd,
            peer_name.as_deref().expect("peer name was set"),
            &thread,
            &peer_thread,
            set_destination,
            preview,
            json,
            include_loom_coordination,
        );
    }
    if !has_direct_endpoint {
        if set_destination {
            return Err("--set-destination requires --peer <name>".into());
        }
        if let Some((peer_name, saved_thread)) =
            super::exchange_peers::saved_destination(&root, &thread)?
        {
            let peer_thread = peer_thread.unwrap_or(saved_thread);
            return super::exchange_peers::publish_to_peer(
                cwd,
                &peer_name,
                &thread,
                &peer_thread,
                false,
                preview,
                json,
                include_loom_coordination,
            );
        }
        if explicit_thread.is_none() {
            return Err("thread exchange publish requires a thread and endpoint, a configured peer, or a saved exchange destination".into());
        }
    }
    publish_direct(cwd, args, None, None, None)
}

pub(super) fn publish_direct(
    cwd: &Path,
    args: &[String],
    receipt: Option<&mut super::workloom::ExchangeReceipt>,
    expected_tip: Option<Option<&str>>,
    expected_remote: Option<Option<&str>>,
) -> Result<(), String> {
    let thread = args
        .first()
        .ok_or("thread exchange publish requires a thread")?;
    super::validate_thread_name(thread)?;
    let mut endpoint = None;
    let mut repository = None;
    let mut target_thread = None;
    let mut preview = false;
    let mut json = false;
    let mut include_loom_coordination = false;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--to" => {
                if endpoint.is_some() {
                    return Err("thread exchange publish accepts --to only once".into());
                }
                endpoint = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("thread exchange publish --to requires an SSH target")?
                        .clone(),
                );
                index += 2;
            }
            "--repository" => {
                if repository.is_some() {
                    return Err("thread exchange publish accepts --repository only once".into());
                }
                repository = Some(args.get(index + 1).filter(|value| !value.starts_with('-')).ok_or("thread exchange publish --repository requires a remote repository selector")?.clone());
                index += 2;
            }
            "--as" => {
                if target_thread.is_some() {
                    return Err("thread exchange publish accepts --as only once".into());
                }
                target_thread = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("thread exchange publish --as requires a target thread")?
                        .clone(),
                );
                index += 2;
            }
            "--preview" | "--dry-run" => {
                preview = true;
                index += 1;
            }
            "--json" => {
                json = true;
                index += 1;
            }
            "--include-loom-coordination" => {
                if include_loom_coordination {
                    return Err(
                        "thread exchange publish accepts --include-loom-coordination only once"
                            .into(),
                    );
                }
                include_loom_coordination = true;
                index += 1;
            }
            argument => {
                return Err(format!(
                    "unsupported thread exchange publish argument '{argument}'"
                ))
            }
        }
    }
    let endpoint = endpoint.ok_or("thread exchange publish requires --to <user@host>")?;
    let repository =
        repository.ok_or("thread exchange publish requires --repository <selector>")?;
    validate_repository_selector(&repository)?;
    let target_thread = target_thread.unwrap_or_else(|| thread.clone());
    super::validate_thread_name(&target_thread)?;

    let temporary = TemporaryExchangePackage::create()?;
    let package_path = temporary.0.join("package");
    let root = super::repo(cwd)?;
    super::recover_repo(&root)?;
    let inspect = ExchangeWireRequest {
        schema_version: EXCHANGE_SCHEMA_VERSION,
        protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
        operation: "inspect".into(),
        repository: repository.clone(),
        thread: Some(target_thread.clone()),
        expected_tip: None,
        source_tip: None,
        manifest_length: 0,
        pack_length: 0,
        wants_length: 0,
        inventory_kind: None,
        inventory_offset: 0,
        inventory_limit: 0,
        transfer_id: None,
        pack_offset: 0,
        pack_chunk_length: 0,
        include_loom_coordination: false,
    };
    let observed = run_ssh_exchange(&endpoint, &inspect, None, None, None, false)?;
    if !observed.ok {
        return Err(observed
            .error
            .unwrap_or_else(|| "remote exchange inspect failed".into()));
    }
    if expected_remote.is_some_and(|tip| tip != observed.thread_tip.as_deref()) {
        return Err("remote exchange tip changed before publication".into());
    }
    if observed.protected {
        return Err(format!("remote thread '{target_thread}' is protected"));
    }
    let remote_haves = remote_inventory(&endpoint, &repository, None)?;
    let (tip, network_report) = {
        let _thread_lock = super::acquire_thread_lock(&root, thread)?;
        if !root.join("threads").join(thread).is_file() {
            return Err(format!("unknown thread '{thread}'"));
        }
        let tip = super::revision_for_thread(&root, thread)?;
        if expected_tip.is_some_and(|expected| expected != tip.as_deref()) {
            return Err("local thread tip changed before publication".into());
        }
        let required = required_swatches(&root, tip.as_deref())?;
        let revisions = reachable_revisions(&root, tip.as_deref())?;
        if let Some(remote_tip) = observed.thread_tip.as_deref() {
            if revisions.binary_search(&remote_tip.to_owned()).is_err() {
                return Err(format!("remote thread '{target_thread}' diverges at {remote_tip}; receive/fetch its history and weave explicitly"));
            }
        }
        let transfer = required
            .iter()
            .filter(|(id, kind)| remote_haves.swatches.get(*id) != Some(*kind))
            .map(|(id, kind)| (id.clone(), kind.clone()))
            .collect::<BTreeMap<_, _>>();
        let (coordination_records, coordination_omitted_records) = if include_loom_coordination {
            let control = super::workloom_control_root(&root)?;
            let (records, omitted) =
                super::loom_coordination::export_inventory(&control, Some(thread))?;
            (Some(records), omitted)
        } else {
            (None, 0)
        };
        let report = prepare_transfer_package(
            &root,
            thread,
            tip.clone(),
            revisions,
            ExchangeTransferPlan {
                required,
                transfer,
                general_wants_haves: true,
            },
            coordination_records,
            coordination_omitted_records,
            &package_path,
        )?;
        (tip, report)
    };
    let network_package = package_path;
    let manifest = fs::read(network_package.join("manifest.json")).map_err(super::display)?;
    let network_manifest: ExchangeManifest =
        serde_json::from_slice(&manifest).map_err(super::display)?;
    let transferred_swatches = network_manifest
        .transfer_swatches
        .as_ref()
        .unwrap_or(&network_manifest.swatches)
        .len();
    let pack = network_report
        .swatch_pack_id
        .as_ref()
        .map(|id| network_package.join("swatches").join(format!("{id}.pws")));
    let pack_length = pack
        .as_ref()
        .map(|path| fs::metadata(path).map(|m| m.len()).map_err(super::display))
        .transpose()?
        .unwrap_or(0);
    if pack_length > REMOTE_PACK_LIMIT {
        return Err(format!(
            "thread exchange pack exceeds the {} GiB remote transfer limit",
            REMOTE_PACK_LIMIT / 1024 / 1024 / 1024
        ));
    }
    if preview {
        if json {
            println!(
                "{}",
                serde_json::json!({"schema_version":1,"operation":"thread_exchange_publish_preview","endpoint":endpoint,"repository":repository,"thread":target_thread,"previous_tip":observed.thread_tip,"tip":tip,"revisions":network_report.revisions,"swatches":network_report.swatches,"transferred_swatches":transferred_swatches,"coordination_records":network_report.coordination_records,"coordination_omitted_records":network_report.coordination_omitted_records,"bytes":manifest.len() as u64 + pack_length,"would_change":observed.thread_tip != tip})
            );
        } else {
            println!(
                "Would publish '{}' to {}:{} ({} revisions, {} swatches, {} transferred, {} bytes)",
                target_thread,
                endpoint,
                repository,
                network_report.revisions,
                network_report.swatches,
                transferred_swatches,
                manifest.len() as u64 + pack_length
            );
        }
        return Ok(());
    }
    let request = ExchangeWireRequest {
        schema_version: EXCHANGE_SCHEMA_VERSION,
        protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
        operation: "publish".into(),
        repository: repository.clone(),
        thread: Some(target_thread.clone()),
        expected_tip: observed.thread_tip.clone(),
        source_tip: None,
        manifest_length: manifest.len() as u64,
        pack_length,
        wants_length: 0,
        inventory_kind: None,
        inventory_offset: 0,
        inventory_limit: 0,
        transfer_id: None,
        pack_offset: 0,
        pack_chunk_length: 0,
        include_loom_coordination,
    };
    let response = run_ssh_exchange(
        &endpoint,
        &request,
        None,
        Some((&manifest, pack.as_deref())),
        None,
        receipt.is_none() && !json && env::var_os("PATCHWORK_API_CHILD").is_none(),
    )?;
    if !response.ok {
        return Err(response
            .error
            .unwrap_or_else(|| "remote exchange publish failed".into()));
    }
    if let Some(receipt) = receipt {
        *receipt = super::workloom::ExchangeReceipt {
            thread: target_thread,
            previous_tip: observed.thread_tip,
            tip,
        };
    } else if json {
        println!(
            "{}",
            serde_json::to_string(&response).map_err(super::display)?
        );
    } else {
        println!(
            "Published '{}' to {} ({} revisions, {} swatches, {} transferred)",
            target_thread,
            endpoint,
            network_report.revisions,
            network_report.swatches,
            response.transferred_swatches
        );
    }
    Ok(())
}

fn run_ssh_exchange(
    endpoint: &str,
    request: &ExchangeWireRequest,
    request_payload: Option<&[u8]>,
    package: Option<(&[u8], Option<&Path>)>,
    download_package: Option<&Path>,
    show_progress: bool,
) -> Result<ExchangeWireResponse, String> {
    if let ("export", Some(wants_payload)) = (request.operation.as_str(), request_payload) {
        let directory = download_package
            .ok_or("resumable remote receive requires a persistent package directory")?;
        return run_ssh_exchange_download(
            endpoint,
            request,
            wants_payload,
            directory,
            show_progress,
        );
    }
    let Some((manifest, pack_path)) = package else {
        return run_ssh_exchange_once(
            endpoint,
            request,
            request_payload,
            package,
            download_package,
            show_progress,
        );
    };
    if request.operation != "publish" {
        return run_ssh_exchange_once(
            endpoint,
            request,
            request_payload,
            Some((manifest, pack_path)),
            download_package,
            show_progress,
        );
    }

    let pack_length = pack_path
        .map(|path| {
            fs::metadata(path)
                .map(|metadata| metadata.len())
                .map_err(super::display)
        })
        .transpose()?
        .unwrap_or(0);
    let transfer_id = upload_transfer_id(request, manifest);
    let mut status_request = request.clone();
    status_request.operation = "publish_status".into();
    status_request.transfer_id = Some(transfer_id.clone());
    status_request.pack_length = pack_length;
    status_request.pack_offset = 0;
    status_request.pack_chunk_length = 0;
    let status = run_ssh_exchange_once(endpoint, &status_request, None, None, None, false)?;
    if !status.ok {
        return Ok(status);
    }
    if status.next_offset > pack_length {
        return Err("remote exchange resume offset exceeds the upload size".into());
    }
    let mut offset = status.next_offset;
    loop {
        let chunk_length = pack_length
            .saturating_sub(offset)
            .min(EXCHANGE_NETWORK_CHUNK_BYTES);
        let mut chunk_request = request.clone();
        chunk_request.transfer_id = Some(transfer_id.clone());
        chunk_request.pack_length = pack_length;
        chunk_request.pack_offset = offset;
        chunk_request.pack_chunk_length = chunk_length;
        let response = run_ssh_exchange_once(
            endpoint,
            &chunk_request,
            None,
            Some((manifest, pack_path)),
            None,
            show_progress,
        )?;
        if !response.ok {
            return Ok(response);
        }
        if response.next_offset < offset || response.next_offset > pack_length {
            return Err("remote exchange returned an invalid upload resume offset".into());
        }
        if response.transfer_complete {
            if response.next_offset != pack_length {
                return Err(
                    "remote exchange completed before all upload bytes were acknowledged".into(),
                );
            }
            return Ok(response);
        }
        if response.next_offset == offset {
            return Err("remote exchange upload made no resume progress".into());
        }
        offset = response.next_offset;
    }
}

fn run_ssh_exchange_download(
    endpoint: &str,
    request: &ExchangeWireRequest,
    wants_payload: &[u8],
    package_directory: &Path,
    show_progress: bool,
) -> Result<ExchangeWireResponse, String> {
    let transfer_id = request
        .transfer_id
        .as_deref()
        .ok_or("resumable remote receive requires a transfer ID")?;
    validate_id(transfer_id, "transfer")?;
    let state_path = download_state_path(package_directory)?;
    let (mut offset, mut pack_length) = match fs::symlink_metadata(&state_path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (0, 0),
        Err(error) => return Err(super::display(error)),
        Ok(metadata) if !metadata.file_type().is_file() => {
            return Err("local remote-exchange resume state is not a regular file".into());
        }
        Ok(_) => {
            let state: ExchangeDownloadState = serde_json::from_slice(
                &fs::read(&state_path).map_err(super::display)?,
            )
            .map_err(|error| format!("invalid local remote-exchange resume state: {error}"))?;
            if state.transfer_id != transfer_id {
                return Err("local remote-exchange staging belongs to another transfer".into());
            }
            (state.next_offset, state.pack_length)
        }
    };
    loop {
        let chunk_length = if pack_length == 0 {
            EXCHANGE_NETWORK_CHUNK_BYTES
        } else {
            pack_length
                .saturating_sub(offset)
                .min(EXCHANGE_NETWORK_CHUNK_BYTES)
        };
        let mut chunk_request = request.clone();
        chunk_request.pack_length = pack_length;
        chunk_request.pack_offset = offset;
        chunk_request.pack_chunk_length = chunk_length;
        let response = run_ssh_exchange_once(
            endpoint,
            &chunk_request,
            Some(wants_payload),
            None,
            Some(package_directory),
            show_progress,
        )?;
        if !response.ok {
            return Ok(response);
        }
        if response.pack_offset != offset
            || response.pack_chunk_length > EXCHANGE_NETWORK_CHUNK_BYTES
            || response.next_offset < offset
            || response.next_offset > response.pack_length
        {
            return Err("remote exchange returned an invalid download chunk range".into());
        }
        if pack_length != 0 && response.pack_length != pack_length {
            return Err("remote exchange pack length changed while resuming".into());
        }
        pack_length = response.pack_length;
        if response.transfer_complete {
            if response.next_offset != pack_length {
                return Err(
                    "remote exchange completed before the pack was fully downloaded".into(),
                );
            }
            return Ok(response);
        }
        if response.next_offset == offset {
            return Err("remote exchange download made no resume progress".into());
        }
        offset = response.next_offset;
    }
}

fn download_state_path(package_directory: &Path) -> Result<PathBuf, String> {
    package_directory
        .parent()
        .map(|parent| parent.join("state.json"))
        .ok_or("remote exchange package directory has no staging parent".into())
}

fn ensure_network_stage_directory(root: &Path, stage: &Path) -> Result<(), String> {
    let network = root.join("network-exchange");
    let direction = stage
        .parent()
        .ok_or("network staging directory has no parent")?;
    if direction.parent() != Some(network.as_path()) {
        return Err("remote exchange staging path is outside its network root".into());
    }
    for directory in [&network, direction] {
        match fs::symlink_metadata(directory) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(directory).map_err(super::display)?;
                super::sync_directory(
                    directory
                        .parent()
                        .ok_or("network staging directory has no parent")?,
                )?;
            }
            Err(error) => return Err(super::display(error)),
            Ok(metadata) if !metadata.file_type().is_dir() => {
                return Err("remote exchange staging path contains a non-directory".into());
            }
            Ok(_) => {}
        }
    }
    match fs::symlink_metadata(stage) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(super::display(error)),
        Ok(metadata) if !metadata.file_type().is_dir() => {
            return Err("remote exchange staging path is not a directory".into());
        }
        Ok(_) => {}
    }
    Ok(())
}

fn run_ssh_exchange_once(
    endpoint: &str,
    request: &ExchangeWireRequest,
    request_payload: Option<&[u8]>,
    package: Option<(&[u8], Option<&Path>)>,
    download_package: Option<&Path>,
    show_progress: bool,
) -> Result<ExchangeWireResponse, String> {
    let progress = show_progress.then(|| ExchangeProgressContext {
        operation: if request.operation == "export" {
            "receive".into()
        } else {
            request.operation.clone()
        },
        thread: request.thread.clone(),
        observed_tip: request.expected_tip.clone(),
        package_tip: package.and_then(|(manifest, _)| {
            serde_json::from_slice::<ExchangeManifest>(manifest)
                .ok()
                .and_then(|document| document.tip)
        }),
    });
    let upload_pack_length = package
        .and_then(|(_, pack)| pack)
        .map(|path| {
            fs::metadata(path)
                .map(|metadata| metadata.len())
                .map_err(super::display)
        })
        .transpose()?
        .unwrap_or(0);
    let upload_total = package.map(|(manifest, _)| manifest.len() as u64 + upload_pack_length);
    if let Some(progress) = &progress {
        progress.emit("connecting", 0, 0, upload_total);
    }
    let mut command = Command::new("ssh");
    let mut child = super::remove_agent_credentials(&mut command)
        .args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ConnectTimeout=30",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=3",
            endpoint,
            "patchwork thread exchange serve",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot start OpenSSH client: {error}"))?;
    if let Some(progress) = &progress {
        progress.emit("connected", 0, 0, upload_total);
    }
    let mut bytes_sent = 0u64;
    let mut transfer_total = upload_total;
    {
        let mut input = child.stdin.take().ok_or("OpenSSH stdin is unavailable")?;
        write_wire_frame(&mut input, request)?;
        if let Some(payload) = request_payload {
            if payload.len() as u64 != request.wants_length {
                return Err("remote exchange request payload length changed".into());
            }
            input.write_all(payload).map_err(super::display)?;
        } else if request.wants_length != 0 {
            return Err("remote exchange request omitted its declared wants payload".into());
        }
        if let Some((manifest, pack)) = package {
            if let Some(progress) = &progress {
                progress.emit("uploading", bytes_sent, 0, upload_total);
            }
            input.write_all(manifest).map_err(super::display)?;
            bytes_sent = manifest.len() as u64 + request.pack_offset;
            if let Some(path) = pack {
                let mut file = fs::File::open(path).map_err(super::display)?;
                let full_length = file.metadata().map_err(super::display)?.len();
                let chunk_length = if request.transfer_id.is_some() {
                    request.pack_chunk_length
                } else {
                    full_length
                };
                if request.pack_offset > full_length
                    || chunk_length > full_length.saturating_sub(request.pack_offset)
                    || chunk_length > EXCHANGE_NETWORK_CHUNK_BYTES
                {
                    return Err("remote exchange upload chunk is outside its pack bounds".into());
                }
                file.seek(SeekFrom::Start(request.pack_offset))
                    .map_err(super::display)?;
                let mut buffer = [0u8; 64 * 1024];
                let mut remaining = chunk_length;
                let mut next_report = bytes_sent.saturating_add(EXCHANGE_PROGRESS_INTERVAL);
                while remaining > 0 {
                    let read_limit = remaining.min(buffer.len() as u64) as usize;
                    let read = file
                        .read(&mut buffer[..read_limit])
                        .map_err(super::display)?;
                    if read == 0 {
                        return Err("remote exchange upload pack ended before its chunk".into());
                    }
                    input.write_all(&buffer[..read]).map_err(super::display)?;
                    bytes_sent = bytes_sent.saturating_add(read as u64);
                    remaining -= read as u64;
                    if let Some(progress) = &progress {
                        if bytes_sent >= next_report {
                            progress.emit("uploading", bytes_sent, 0, upload_total);
                            next_report = bytes_sent.saturating_add(EXCHANGE_PROGRESS_INTERVAL);
                        }
                    }
                }
            }
            if let Some(progress) = &progress {
                progress.emit("uploading", bytes_sent, 0, upload_total);
            }
        }
    }
    if let Some(progress) = &progress {
        progress.emit("awaiting_response", bytes_sent, 0, upload_total);
    }
    let mut output = child.stdout.take().ok_or("OpenSSH stdout is unavailable")?;
    let response_bytes = match read_wire_frame(&mut output) {
        Ok(response) => response,
        Err(frame_error) => {
            let status = child.wait().map_err(super::display)?;
            if !status.success() {
                return Err(format!(
                    "OpenSSH exchange endpoint exited before replying with status {status}"
                ));
            }
            return Err(frame_error);
        }
    };
    if response_bytes.len() > WIRE_HEADER_LIMIT as usize {
        return Err("remote exchange response exceeds the 1 MiB limit".into());
    }
    let response: ExchangeWireResponse = serde_json::from_slice(&response_bytes)
        .map_err(|error| format!("invalid remote exchange response: {error}"))?;
    if response.schema_version != EXCHANGE_SCHEMA_VERSION
        || response.protocol_version != EXCHANGE_WIRE_PROTOCOL_VERSION
    {
        return Err(format!(
            "unsupported remote exchange response schema/protocol {}/{}",
            response.schema_version, response.protocol_version
        ));
    }
    let mut bytes_received = 0u64;
    if response.ok {
        if let Some(directory) = download_package {
            transfer_total = Some(
                response
                    .manifest_length
                    .saturating_add(response.pack_length),
            );
            let mut download_progress = progress;
            if let Some(context) = download_progress.as_mut() {
                context.package_tip = response.thread_tip.clone();
                context.emit(
                    "downloading",
                    0,
                    0,
                    Some(
                        response
                            .manifest_length
                            .saturating_add(response.pack_length),
                    ),
                );
            }
            bytes_received = receive_wire_package(
                &mut output,
                directory,
                &response,
                request
                    .transfer_id
                    .as_deref()
                    .ok_or("resumable remote receive omitted its transfer ID")?,
                download_progress.as_ref(),
            )?;
            if let Some(context) = download_progress.as_ref() {
                context.emit(
                    "downloading",
                    0,
                    bytes_received,
                    Some(
                        response
                            .manifest_length
                            .saturating_add(response.pack_length),
                    ),
                );
            }
        }
    }
    let mut trailing = [0u8; 1];
    if output.read(&mut trailing).map_err(super::display)? != 0 {
        return Err("remote exchange endpoint sent unexpected trailing bytes".into());
    }
    let status = child.wait().map_err(super::display)?;
    if !status.success() {
        return Err(format!(
            "OpenSSH exchange endpoint exited with status {status}"
        ));
    }
    if show_progress {
        let context = ExchangeProgressContext {
            operation: if request.operation == "export" {
                "receive".into()
            } else {
                request.operation.clone()
            },
            thread: response.thread.clone().or_else(|| request.thread.clone()),
            observed_tip: request.expected_tip.clone(),
            package_tip: response.thread_tip.clone().or_else(|| {
                package.and_then(|(manifest, _)| {
                    serde_json::from_slice::<ExchangeManifest>(manifest)
                        .ok()
                        .and_then(|document| document.tip)
                })
            }),
        };
        let phase = if !response.ok {
            "failed"
        } else if request.transfer_id.is_some() && !response.transfer_complete {
            if request.operation == "export" {
                "downloading"
            } else {
                "uploading"
            }
        } else {
            "complete"
        };
        context.emit(phase, bytes_sent, bytes_received, transfer_total);
    }
    Ok(response)
}

fn remote_inventory(
    endpoint: &str,
    repository: &str,
    thread: Option<&str>,
) -> Result<ExchangeInventory, String> {
    let mut inventory = ExchangeInventory {
        revision_ids: BTreeSet::new(),
        swatches: BTreeMap::new(),
    };
    for kind in ["revisions", "swatches"] {
        let mut offset = 0usize;
        let mut expected_total = None;
        loop {
            let request = ExchangeWireRequest {
                schema_version: EXCHANGE_SCHEMA_VERSION,
                protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
                operation: "inventory".into(),
                repository: repository.into(),
                thread: thread.map(str::to_owned),
                expected_tip: None,
                source_tip: None,
                manifest_length: 0,
                pack_length: 0,
                wants_length: 0,
                inventory_kind: Some(kind.into()),
                inventory_offset: offset,
                inventory_limit: EXCHANGE_INVENTORY_PAGE_SIZE,
                transfer_id: None,
                pack_offset: 0,
                pack_chunk_length: 0,
                include_loom_coordination: false,
            };
            let response = run_ssh_exchange(endpoint, &request, None, None, None, false)?;
            if !response.ok {
                return Err(response
                    .error
                    .unwrap_or_else(|| "remote inventory request failed".into()));
            }
            let page = response
                .inventory
                .ok_or("remote exchange inventory response omitted its page")?;
            if page.kind != kind || page.offset != offset {
                return Err("remote exchange inventory page does not match its request".into());
            }
            if expected_total
                .replace(page.total)
                .is_some_and(|total| total != page.total)
            {
                return Err("remote exchange inventory changed during pagination".into());
            }
            let page_count = page.revision_ids.len() + page.swatches.len();
            match kind {
                "revisions" => {
                    validate_sorted_ids(&page.revision_ids, "revision inventory")?;
                    if !page.swatches.is_empty() {
                        return Err("remote revision inventory contained swatches".into());
                    }
                    for id in &page.revision_ids {
                        if !inventory.revision_ids.insert(id.clone()) {
                            return Err(format!("remote revision inventory repeated {id}"));
                        }
                    }
                }
                "swatches" => {
                    validate_sorted_swatches(&page.swatches)?;
                    if !page.revision_ids.is_empty() {
                        return Err("remote swatch inventory contained revision IDs".into());
                    }
                    for swatch in page.swatches {
                        if inventory
                            .swatches
                            .insert(swatch.id.clone(), swatch.kind)
                            .is_some()
                        {
                            return Err(format!("remote swatch inventory repeated {}", swatch.id));
                        }
                    }
                }
                _ => unreachable!(),
            }
            offset = offset.saturating_add(page_count);
            let total = expected_total.unwrap_or(0);
            if offset > total {
                return Err("remote exchange inventory exceeded its declared count".into());
            }
            if offset >= total {
                let collected = match kind {
                    "revisions" => inventory.revision_ids.len(),
                    "swatches" => inventory.swatches.len(),
                    _ => unreachable!(),
                };
                if collected != total {
                    return Err("remote exchange inventory ended before its declared count".into());
                }
                break;
            }
            if page_count == 0 {
                return Err("remote exchange inventory made no pagination progress".into());
            }
        }
    }
    Ok(inventory)
}

fn repository_inventory(
    root: &Path,
    selected_thread: Option<&str>,
) -> Result<ExchangeInventory, String> {
    let mut revision_ids = BTreeSet::new();
    let mut swatches = BTreeMap::new();
    for item in fs::read_dir(root.join("threads")).map_err(super::display)? {
        let item = item.map_err(super::display)?;
        if !item.file_type().map_err(super::display)?.is_file() {
            continue;
        }
        let thread = item
            .file_name()
            .into_string()
            .map_err(|_| "repository contains a non-UTF-8 thread name")?;
        if selected_thread.is_some_and(|selected| selected != thread) {
            continue;
        }
        super::validate_thread_name(&thread)?;
        let tip = super::revision_for_thread(root, &thread)?;
        revision_ids.extend(reachable_revisions(root, tip.as_deref())?);
        swatches.extend(required_swatches(root, tip.as_deref())?);
    }
    if selected_thread.is_none() {
        for tip in super::exchange_peers::all_exchange_tips(root)? {
            revision_ids.extend(reachable_revisions(root, Some(&tip))?);
            swatches.extend(required_swatches(root, Some(&tip))?);
        }
    }
    Ok(ExchangeInventory {
        revision_ids,
        swatches,
    })
}

fn receive_wire_package(
    reader: &mut impl Read,
    directory: &Path,
    response: &ExchangeWireResponse,
    transfer_id: &str,
    progress: Option<&ExchangeProgressContext>,
) -> Result<u64, String> {
    if response.manifest_length == 0 || response.manifest_length > MANIFEST_LIMIT {
        return Err("remote exchange response has an invalid manifest length".into());
    }
    if response.pack_length > REMOTE_PACK_LIMIT {
        return Err("remote exchange response pack exceeds the 4 GiB limit".into());
    }
    if response.pack_offset > response.pack_length
        || response.pack_chunk_length > response.pack_length - response.pack_offset
        || response.pack_chunk_length > EXCHANGE_NETWORK_CHUNK_BYTES
        || response.next_offset != response.pack_offset + response.pack_chunk_length
        || response.transfer_complete != (response.next_offset == response.pack_length)
    {
        return Err("remote exchange response has an invalid chunk range".into());
    }
    match fs::symlink_metadata(directory) {
        Ok(metadata) if metadata.file_type().is_dir() => {}
        Ok(_) => return Err("remote exchange package destination is not a directory".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(directory).map_err(super::display)?;
            super::sync_directory(
                directory
                    .parent()
                    .ok_or("remote exchange package directory has no parent")?,
            )?;
        }
        Err(error) => return Err(super::display(error)),
    }
    let swatches_directory = directory.join("swatches");
    match fs::symlink_metadata(&swatches_directory) {
        Ok(metadata) if metadata.file_type().is_dir() => {}
        Ok(_) => return Err("remote exchange swatches destination is not a directory".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&swatches_directory).map_err(super::display)?;
            super::sync_directory(directory)?;
        }
        Err(error) => return Err(super::display(error)),
    }
    let mut manifest = vec![0; response.manifest_length as usize];
    input_read_exact(reader, &mut manifest)?;
    let manifest_sha256 = super::hex(&Sha256::digest(&manifest));
    let document: ExchangeManifest = serde_json::from_slice(&manifest)
        .map_err(|error| format!("invalid remote exchange manifest: {error}"))?;
    let pack_id = document.swatch_pack_id.clone();
    if pack_id.is_some() != (response.pack_length > 0) {
        return Err("remote exchange manifest and declared pack length disagree".into());
    }
    let manifest_path = directory.join("manifest.json");
    let saved_manifest = match fs::symlink_metadata(&manifest_path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(super::display(error)),
        Ok(metadata) if !metadata.file_type().is_file() => {
            return Err("remote exchange staged manifest is not a regular file".into());
        }
        Ok(_) => Some(fs::read(&manifest_path).map_err(super::display)?),
    };
    if saved_manifest
        .as_deref()
        .is_some_and(|saved| saved != manifest)
    {
        return Err("remote exchange manifest changed while resuming".into());
    }
    if saved_manifest.is_none() {
        super::atomic_write(&manifest_path, &manifest)?;
    }
    let state_path = download_state_path(directory)?;
    let mut state = match fs::symlink_metadata(&state_path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => ExchangeDownloadState {
            schema_version: 1,
            transfer_id: transfer_id.into(),
            manifest_sha256: manifest_sha256.clone(),
            manifest_length: response.manifest_length,
            pack_id: pack_id.clone(),
            pack_length: response.pack_length,
            next_offset: 0,
        },
        Err(error) => return Err(super::display(error)),
        Ok(metadata) if !metadata.file_type().is_file() => {
            return Err("local remote-exchange resume state is not a regular file".into());
        }
        Ok(_) => {
            let state: ExchangeDownloadState = serde_json::from_slice(
                &fs::read(&state_path).map_err(super::display)?,
            )
            .map_err(|error| format!("invalid local remote-exchange resume state: {error}"))?;
            if state.transfer_id != transfer_id
                || state.manifest_sha256 != manifest_sha256
                || state.manifest_length != response.manifest_length
                || state.pack_id != pack_id
                || state.pack_length != response.pack_length
            {
                return Err("local remote-exchange resume identity changed".into());
            }
            state
        }
    };
    if response.pack_offset != state.next_offset {
        return Err("remote exchange download offset does not match durable local state".into());
    }
    let partial_path = directory.join("swatches/pack.partial");
    let complete_path = pack_id
        .as_deref()
        .map(|id| directory.join("swatches").join(format!("{id}.pws")));
    if response.pack_length > 0 {
        if let Some(complete_path) = &complete_path {
            if complete_path.exists() && state.next_offset == response.pack_length {
                if response.pack_chunk_length != 0 {
                    return Err("completed local remote-exchange pack received more bytes".into());
                }
            } else {
                match fs::symlink_metadata(&partial_path) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        if state.next_offset != 0 {
                            return Err("local remote-exchange partial pack is missing".into());
                        }
                        let file = fs::File::create(&partial_path).map_err(super::display)?;
                        file.sync_all().map_err(super::display)?;
                    }
                    Err(error) => return Err(super::display(error)),
                    Ok(metadata) if !metadata.file_type().is_file() => {
                        return Err(
                            "local remote-exchange partial pack is not a regular file".into()
                        );
                    }
                    Ok(_) => {
                        let actual_length =
                            fs::metadata(&partial_path).map_err(super::display)?.len();
                        if actual_length < state.next_offset {
                            return Err("local remote-exchange partial pack is shorter than its durable offset".into());
                        }
                        if actual_length > state.next_offset {
                            let file = fs::OpenOptions::new()
                                .write(true)
                                .open(&partial_path)
                                .map_err(super::display)?;
                            file.set_len(state.next_offset).map_err(super::display)?;
                            file.sync_all().map_err(super::display)?;
                        }
                    }
                }
            }
        }
    }
    let mut chunk = vec![0; response.pack_chunk_length as usize];
    input_read_exact(reader, &mut chunk)?;
    if response.pack_chunk_length > 0 {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .open(&partial_path)
            .map_err(super::display)?;
        file.seek(SeekFrom::Start(response.pack_offset))
            .map_err(super::display)?;
        file.write_all(&chunk).map_err(super::display)?;
        file.sync_all().map_err(super::display)?;
    }
    state.next_offset = response.next_offset;
    super::atomic_write(
        &state_path,
        &serde_json::to_vec(&state).map_err(super::display)?,
    )?;
    super::sync_directory(directory)?;
    if response.transfer_complete && response.pack_length > 0 {
        if let Some(complete_path) = complete_path {
            if partial_path.exists() {
                fs::rename(&partial_path, complete_path).map_err(super::display)?;
                super::sync_directory(&directory.join("swatches"))?;
            }
        }
    }
    let bytes_received = response
        .manifest_length
        .saturating_add(response.next_offset);
    if let Some(progress) = progress {
        progress.emit(
            "downloading",
            0,
            bytes_received,
            Some(
                response
                    .manifest_length
                    .saturating_add(response.pack_length),
            ),
        );
    }
    Ok(bytes_received)
}

fn serve() -> Result<(), String> {
    let result = serve_request();
    match result {
        Ok(reply) => {
            let stdout = std::io::stdout();
            let mut output = stdout.lock();
            write_wire_frame(&mut output, &reply.response)?;
            if let Some(package) = reply.package {
                write_wire_package(&mut output, &package.0.join("package"), &reply.response)?;
            }
            Ok(())
        }
        Err(error) => {
            let response = ExchangeWireResponse {
                schema_version: EXCHANGE_SCHEMA_VERSION,
                protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
                ok: false,
                error: Some(error),
                thread: None,
                thread_tip: None,
                protected: false,
                report: None,
                manifest_length: 0,
                pack_length: 0,
                transferred_swatches: 0,
                threads: Vec::new(),
                inventory: None,
                next_offset: 0,
                transfer_complete: false,
                pack_offset: 0,
                pack_chunk_length: 0,
            };
            let stdout = std::io::stdout();
            write_wire_frame(&mut stdout.lock(), &response)
        }
    }
}

fn serve_request() -> Result<ExchangeWireReply, String> {
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let frame = read_wire_frame(&mut input)?;
    if frame.len() > WIRE_HEADER_LIMIT as usize {
        return Err("remote exchange request header exceeds the 1 MiB limit".into());
    }
    let request: ExchangeWireRequest = serde_json::from_slice(&frame)
        .map_err(|error| format!("invalid remote exchange request: {error}"))?;
    if request.schema_version != EXCHANGE_SCHEMA_VERSION
        || request.protocol_version != EXCHANGE_WIRE_PROTOCOL_VERSION
    {
        return Err("unsupported remote exchange schema or protocol version".into());
    }
    if request.wants_length > MANIFEST_LIMIT {
        return Err("remote exchange wants payload exceeds the 16 MiB limit".into());
    }
    let wants = if request.wants_length == 0 {
        None
    } else {
        let mut bytes = vec![0; request.wants_length as usize];
        input_read_exact(&mut input, &mut bytes)?;
        Some(
            serde_json::from_slice::<ExchangeWants>(&bytes)
                .map_err(|error| format!("invalid remote exchange wants: {error}"))?,
        )
    };
    if wants.is_some() && request.operation != "export" {
        return Err("remote exchange wants payload is valid only for export".into());
    }
    let allowed_root = env::var_os("PATCHWORK_EXCHANGE_ROOT")
        .ok_or("server must configure PATCHWORK_EXCHANGE_ROOT")?;
    let allowed_root = fs::canonicalize(allowed_root)
        .map_err(|error| format!("cannot open configured exchange root: {error}"))?;
    let selected = allowed_root.join(&request.repository);
    let repository = fs::canonicalize(&selected)
        .map_err(|error| format!("remote repository selector is unavailable: {error}"))?;
    if !repository.starts_with(&allowed_root) || !repository.is_dir() {
        return Err("remote repository is outside the configured exchange root".into());
    }
    match request.operation.as_str() {
        "inspect" => {
            let thread = request.thread.ok_or("inspect request requires a thread")?;
            super::validate_thread_name(&thread)?;
            let root = super::repo(&repository)?;
            let protected = super::protected_threads::read(&root, &thread)?.is_some();
            let tip = if root.join("threads").join(&thread).is_file() {
                super::revision_for_thread(&root, &thread)?
            } else {
                None
            };
            Ok(ExchangeWireReply {
                response: ExchangeWireResponse {
                    schema_version: EXCHANGE_SCHEMA_VERSION,
                    protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
                    ok: true,
                    error: None,
                    thread: Some(thread),
                    thread_tip: tip,
                    protected,
                    report: None,
                    manifest_length: 0,
                    pack_length: 0,
                    transferred_swatches: 0,
                    threads: Vec::new(),
                    inventory: None,
                    next_offset: 0,
                    transfer_complete: false,
                    pack_offset: 0,
                    pack_chunk_length: 0,
                },
                package: None,
            })
        }
        "inventory" => {
            let kind = request
                .inventory_kind
                .as_deref()
                .ok_or("inventory request requires an inventory kind")?;
            if !matches!(kind, "revisions" | "swatches") {
                return Err("inventory kind must be revisions or swatches".into());
            }
            if request.inventory_limit == 0
                || request.inventory_limit > EXCHANGE_INVENTORY_PAGE_SIZE
            {
                return Err("inventory page size is outside the supported range".into());
            }
            let selected_thread = request.thread.as_deref();
            if let Some(thread) = selected_thread {
                super::validate_thread_name(thread)?;
            }
            let root = super::repo(&repository)?;
            super::recover_repo(&root)?;
            let inventory = repository_inventory(&root, selected_thread)?;
            let (total, page) = match kind {
                "revisions" => {
                    let ids = inventory.revision_ids.iter().collect::<Vec<_>>();
                    let total = ids.len();
                    let page = ids
                        .get(request.inventory_offset..)
                        .unwrap_or_default()
                        .iter()
                        .take(request.inventory_limit)
                        .map(|id| (*id).clone())
                        .collect::<Vec<_>>();
                    (
                        total,
                        ExchangeInventoryPage {
                            kind: kind.into(),
                            offset: request.inventory_offset,
                            total,
                            revision_ids: page,
                            swatches: Vec::new(),
                        },
                    )
                }
                "swatches" => {
                    let entries = inventory.swatches.iter().collect::<Vec<_>>();
                    let total = entries.len();
                    let page = entries
                        .get(request.inventory_offset..)
                        .unwrap_or_default()
                        .iter()
                        .take(request.inventory_limit)
                        .map(|(id, kind)| ExchangeSwatch {
                            id: (*id).clone(),
                            kind: (*kind).clone(),
                        })
                        .collect::<Vec<_>>();
                    (
                        total,
                        ExchangeInventoryPage {
                            kind: kind.into(),
                            offset: request.inventory_offset,
                            total,
                            revision_ids: Vec::new(),
                            swatches: page,
                        },
                    )
                }
                _ => unreachable!(),
            };
            if request.inventory_offset > total {
                return Err("inventory offset is beyond the end of the inventory".into());
            }
            Ok(ExchangeWireReply {
                response: ExchangeWireResponse {
                    schema_version: EXCHANGE_SCHEMA_VERSION,
                    protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
                    ok: true,
                    error: None,
                    thread: None,
                    thread_tip: None,
                    protected: false,
                    report: None,
                    manifest_length: 0,
                    pack_length: 0,
                    transferred_swatches: 0,
                    threads: Vec::new(),
                    inventory: Some(page),
                    next_offset: 0,
                    transfer_complete: false,
                    pack_offset: 0,
                    pack_chunk_length: 0,
                },
                package: None,
            })
        }
        "list" => {
            let root = super::repo(&repository)?;
            let mut threads = Vec::new();
            let mut serialized_entry_bytes = 2usize;
            for item in fs::read_dir(root.join("threads")).map_err(super::display)? {
                let item = item.map_err(super::display)?;
                if !item.file_type().map_err(super::display)?.is_file() {
                    continue;
                }
                let name = item
                    .file_name()
                    .into_string()
                    .map_err(|_| "remote repository contains a non-UTF-8 thread name")?;
                super::validate_thread_name(&name)?;
                let info = RemoteThreadInfo {
                    revision: super::revision_for_thread(&root, &name)?,
                    protected: super::protected_threads::read(&root, &name)?.is_some(),
                    name,
                };
                let entry_bytes = serde_json::to_vec(&info).map_err(super::display)?.len();
                serialized_entry_bytes = serialized_entry_bytes.saturating_add(entry_bytes + 1);
                if serialized_entry_bytes > WIRE_HEADER_LIMIT as usize - 1024 {
                    return Err("remote thread list exceeds the 1 MiB response limit".into());
                }
                threads.push(info);
                if threads.len() > 10_000 {
                    return Err("remote thread list exceeds the 10,000-entry limit".into());
                }
            }
            threads.sort_by(|left, right| left.name.cmp(&right.name));
            Ok(ExchangeWireReply {
                response: ExchangeWireResponse {
                    schema_version: EXCHANGE_SCHEMA_VERSION,
                    protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
                    ok: true,
                    error: None,
                    thread: None,
                    thread_tip: None,
                    protected: false,
                    report: None,
                    manifest_length: 0,
                    pack_length: 0,
                    transferred_swatches: 0,
                    threads,
                    inventory: None,
                    next_offset: 0,
                    transfer_complete: false,
                    pack_offset: 0,
                    pack_chunk_length: 0,
                },
                package: None,
            })
        }
        "publish_status" => {
            let thread = request
                .thread
                .as_deref()
                .ok_or("publish resume status requires a thread")?;
            super::validate_thread_name(thread)?;
            let transfer_id = request
                .transfer_id
                .as_deref()
                .ok_or("publish resume status requires a transfer ID")?;
            validate_id(transfer_id, "transfer")?;
            let root = super::repo(&repository)?;
            let stage = upload_stage_path(&root, transfer_id);
            let next_offset = match fs::symlink_metadata(&stage) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
                Err(error) => return Err(super::display(error)),
                Ok(metadata) if !metadata.file_type().is_dir() => {
                    return Err("remote exchange staging path is not a directory".into());
                }
                Ok(_) => {
                    let state = read_upload_state(&stage)?;
                    if state.transfer_id != transfer_id
                        || state.thread != thread
                        || state.expected_tip != request.expected_tip
                        || state.manifest_length != request.manifest_length
                        || state.pack_length != request.pack_length
                    {
                        return Err(
                            "remote exchange resume identity does not match staged upload".into(),
                        );
                    }
                    state.next_offset
                }
            };
            Ok(ExchangeWireReply {
                response: ExchangeWireResponse {
                    schema_version: EXCHANGE_SCHEMA_VERSION,
                    protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
                    ok: true,
                    error: None,
                    thread: Some(thread.into()),
                    thread_tip: None,
                    protected: false,
                    report: None,
                    manifest_length: 0,
                    pack_length: 0,
                    transferred_swatches: 0,
                    threads: Vec::new(),
                    inventory: None,
                    next_offset,
                    transfer_complete: false,
                    pack_offset: 0,
                    pack_chunk_length: 0,
                },
                package: None,
            })
        }
        "publish" => {
            if request.manifest_length > MANIFEST_LIMIT || request.pack_length > REMOTE_PACK_LIMIT {
                return Err("remote exchange payload exceeds configured size limits".into());
            }
            let thread = request
                .thread
                .clone()
                .ok_or("publish request requires a thread")?;
            super::validate_thread_name(&thread)?;
            if request.transfer_id.is_some() {
                return receive_resumable_publish(&repository, &thread, &request, &mut input);
            }
            let temporary = TemporaryExchangePackage::create()?;
            let package = temporary.0.join("package");
            fs::create_dir(&package).map_err(super::display)?;
            fs::create_dir(package.join("swatches")).map_err(super::display)?;
            let mut manifest = vec![0; request.manifest_length as usize];
            input_read_exact(&mut input, &mut manifest)?;
            let document: ExchangeManifest = serde_json::from_slice(&manifest)
                .map_err(|error| format!("invalid exchange manifest: {error}"))?;
            if request.include_loom_coordination != document.coordination_records.is_some() {
                return Err(
                    "publish request coordination option does not match its manifest".into(),
                );
            }
            let transferred_swatches = document
                .transfer_swatches
                .as_ref()
                .unwrap_or(&document.swatches)
                .len();
            if let Some(id) = document.swatch_pack_id.as_deref() {
                if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return Err("invalid swatch pack ID".into());
                }
                if request.pack_length == 0 {
                    return Err("remote exchange pack is missing its declared payload".into());
                }
                let mut file = fs::File::create(package.join("swatches").join(format!("{id}.pws")))
                    .map_err(super::display)?;
                let mut remaining = request.pack_length;
                let mut buffer = [0u8; 64 * 1024];
                while remaining > 0 {
                    let amount = remaining.min(buffer.len() as u64) as usize;
                    input_read_exact(&mut input, &mut buffer[..amount])?;
                    file.write_all(&buffer[..amount]).map_err(super::display)?;
                    remaining -= amount as u64;
                }
                file.sync_all().map_err(super::display)?;
            } else if request.pack_length != 0 {
                return Err("exchange request has pack bytes without a pack ID".into());
            }
            super::atomic_write(&package.join("manifest.json"), &manifest)?;
            let base_tip = request.expected_tip.clone();
            let control_root = super::repo(&repository)?;
            {
                let _thread_lock = super::acquire_thread_lock(&control_root, &thread)?;
                let current_tip = if control_root.join("threads").join(&thread).is_file() {
                    super::revision_for_thread(&control_root, &thread)?
                } else {
                    None
                };
                if current_tip != request.expected_tip {
                    return Err(format!(
                        "thread '{thread}' changed before receipt: expected {}, found {}",
                        request.expected_tip.as_deref().unwrap_or("empty"),
                        current_tip.as_deref().unwrap_or("empty")
                    ));
                }
            }
            let completed =
                expand_incremental_package(&control_root, &package, base_tip.as_deref())?;
            let receive_path = completed
                .as_ref()
                .map(|temporary| temporary.0.join("package"))
                .unwrap_or(package);
            let (report, target, _) = receive_package(
                &repository,
                &receive_path,
                Some(thread),
                Some(request.expected_tip),
                None,
                None,
            )?;
            Ok(ExchangeWireReply {
                response: ExchangeWireResponse {
                    schema_version: EXCHANGE_SCHEMA_VERSION,
                    protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
                    ok: true,
                    error: None,
                    thread: Some(target),
                    thread_tip: report.tip.clone(),
                    protected: false,
                    report: Some(report),
                    manifest_length: 0,
                    pack_length: 0,
                    transferred_swatches,
                    threads: Vec::new(),
                    inventory: None,
                    next_offset: 0,
                    transfer_complete: false,
                    pack_offset: 0,
                    pack_chunk_length: 0,
                },
                package: None,
            })
        }
        "export" => {
            let thread = request
                .thread
                .as_deref()
                .ok_or("export request requires a thread")?;
            let wants = wants
                .as_ref()
                .ok_or("remote export requires explicit wants/haves")?;
            if request.pack_chunk_length > EXCHANGE_NETWORK_CHUNK_BYTES
                || request.pack_offset > REMOTE_PACK_LIMIT
            {
                return Err("remote export chunk exceeds its configured bounds".into());
            }
            let wants_payload = serde_json::to_vec(wants).map_err(super::display)?;
            let transfer_id = request
                .transfer_id
                .as_deref()
                .ok_or("remote export requires a transfer ID")?;
            validate_id(transfer_id, "transfer")?;
            if download_transfer_id(&request, &wants_payload) != transfer_id {
                return Err("remote export transfer ID does not match its wants".into());
            }
            export_exchange(
                &repository,
                thread,
                request.expected_tip.as_deref(),
                request.source_tip.as_deref(),
                Some(wants),
                ExchangeExportChunk {
                    offset: request.pack_offset,
                    length: request.pack_chunk_length,
                    pack_length: request.pack_length,
                },
                request.include_loom_coordination,
            )
        }
        _ => Err("unsupported remote exchange operation".into()),
    }
}

fn export_exchange(
    repository: &Path,
    thread: &str,
    known_tip: Option<&str>,
    expected_source_tip: Option<&str>,
    wants: Option<&ExchangeWants>,
    chunk: ExchangeExportChunk,
    include_loom_coordination: bool,
) -> Result<ExchangeWireReply, String> {
    super::validate_thread_name(thread)?;
    let root = super::repo(repository)?;
    super::recover_repo(&root)?;
    let temporary = TemporaryExchangePackage::create()?;
    let package = temporary.0.join("package");
    let report = {
        let _thread_lock = super::acquire_thread_lock(&root, thread)?;
        if !root.join("threads").join(thread).is_file() {
            return Err(format!("unknown remote thread '{thread}'"));
        }
        let tip = super::revision_for_thread(&root, thread)?;
        if wants.is_some() && tip.as_deref() != expected_source_tip {
            return Err("remote source thread changed after inventory; retry the receive".into());
        }
        let required = required_swatches(&root, tip.as_deref())?;
        let revisions = reachable_revisions(&root, tip.as_deref())?;
        let transfer = if let Some(wants) = wants {
            validate_sorted_ids(&wants.revision_ids, "wanted revision")?;
            validate_sorted_swatches(&wants.swatches)?;
            if wants
                .revision_ids
                .iter()
                .any(|id| revisions.binary_search(id).is_err())
            {
                return Err(
                    "remote exchange wants contain a revision outside the selected thread".into(),
                );
            }
            let transfer = wants
                .swatches
                .iter()
                .map(|swatch| (swatch.id.clone(), swatch.kind.clone()))
                .collect::<BTreeMap<_, _>>();
            if transfer
                .iter()
                .any(|(id, kind)| required.get(id) != Some(kind))
            {
                return Err(
                    "remote exchange wants contain a swatch outside the selected thread".into(),
                );
            }
            for revision in &wants.revision_ids {
                if transfer.get(revision).map(String::as_str) != Some("revision") {
                    return Err(format!(
                        "wanted revision {revision} must include its revision swatch"
                    ));
                }
            }
            transfer
        } else {
            match known_tip {
                Some(base) if revisions.binary_search(&base.to_owned()).is_ok() => {
                    let base_swatches = required_swatches(&root, Some(base))?;
                    required
                        .iter()
                        .filter(|(id, _)| !base_swatches.contains_key(*id))
                        .map(|(id, kind)| (id.clone(), kind.clone()))
                        .collect::<BTreeMap<_, _>>()
                }
                _ => required.clone(),
            }
        };
        let (coordination_records, coordination_omitted_records) = if include_loom_coordination {
            let control = super::workloom_control_root(&root)?;
            super::loom_coordination::export_inventory(&control, Some(thread))?
        } else {
            let control = super::workloom_control_root(&root)?;
            let (records, omitted) =
                super::loom_coordination::export_inventory(&control, Some(thread))?;
            (Vec::new(), omitted + records.len())
        };
        prepare_transfer_package(
            &root,
            thread,
            tip,
            revisions,
            ExchangeTransferPlan {
                required,
                transfer,
                general_wants_haves: wants.is_some(),
            },
            include_loom_coordination.then_some(coordination_records),
            coordination_omitted_records,
            &package,
        )?
    };
    let manifest_length = fs::metadata(package.join("manifest.json"))
        .map_err(super::display)?
        .len();
    if manifest_length > MANIFEST_LIMIT {
        return Err("remote exchange manifest exceeds the 16 MiB limit".into());
    }
    let pack_length = report
        .swatch_pack_id
        .as_deref()
        .map(|id| {
            fs::metadata(package.join("swatches").join(format!("{id}.pws")))
                .map(|metadata| metadata.len())
                .map_err(super::display)
        })
        .transpose()?
        .unwrap_or(0);
    if chunk.pack_length != 0 && chunk.pack_length != pack_length {
        return Err("remote export pack length changed while resuming".into());
    }
    if chunk.offset > pack_length {
        return Err("remote export offset is beyond the end of the pack".into());
    }
    let pack_chunk_length = chunk.length.min(pack_length - chunk.offset);
    if pack_chunk_length > EXCHANGE_NETWORK_CHUNK_BYTES {
        return Err("remote export chunk exceeds the 4 MiB limit".into());
    }
    let transfer_manifest: ExchangeManifest =
        serde_json::from_slice(&fs::read(package.join("manifest.json")).map_err(super::display)?)
            .map_err(super::display)?;
    let transferred_swatches = transfer_manifest
        .transfer_swatches
        .as_ref()
        .unwrap_or(&transfer_manifest.swatches)
        .len();
    if pack_length > REMOTE_PACK_LIMIT {
        return Err("remote thread exchange pack exceeds the 4 GiB limit".into());
    }
    Ok(ExchangeWireReply {
        response: ExchangeWireResponse {
            schema_version: EXCHANGE_SCHEMA_VERSION,
            protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
            ok: true,
            error: None,
            thread: Some(thread.into()),
            thread_tip: report.tip.clone(),
            protected: false,
            report: Some(report),
            manifest_length,
            pack_length,
            transferred_swatches,
            threads: Vec::new(),
            inventory: None,
            next_offset: chunk.offset + pack_chunk_length,
            transfer_complete: chunk.offset + pack_chunk_length == pack_length,
            pack_offset: chunk.offset,
            pack_chunk_length,
        },
        package: Some(temporary),
    })
}

fn upload_stage_path(root: &Path, transfer_id: &str) -> PathBuf {
    root.join("network-exchange")
        .join("uploads")
        .join(transfer_id)
}

fn read_upload_state(stage: &Path) -> Result<ExchangeUploadState, String> {
    let metadata = fs::symlink_metadata(stage.join("state.json")).map_err(super::display)?;
    if !metadata.file_type().is_file() {
        return Err("remote exchange upload state is not a regular file".into());
    }
    serde_json::from_slice(&fs::read(stage.join("state.json")).map_err(super::display)?)
        .map_err(|error| format!("invalid remote exchange upload state: {error}"))
}

fn receive_resumable_publish(
    repository: &Path,
    thread: &str,
    request: &ExchangeWireRequest,
    input: &mut impl Read,
) -> Result<ExchangeWireReply, String> {
    if request.manifest_length == 0 || request.manifest_length > MANIFEST_LIMIT {
        return Err("remote exchange upload has an invalid manifest length".into());
    }
    if request.pack_length > REMOTE_PACK_LIMIT
        || request.pack_chunk_length > EXCHANGE_NETWORK_CHUNK_BYTES
        || request.pack_offset > request.pack_length
        || request.pack_chunk_length > request.pack_length.saturating_sub(request.pack_offset)
    {
        return Err("remote exchange upload chunk exceeds its configured bounds".into());
    }
    let transfer_id = request
        .transfer_id
        .as_deref()
        .ok_or("resumable upload requires a transfer ID")?;
    validate_id(transfer_id, "transfer")?;
    let mut manifest = vec![0; request.manifest_length as usize];
    input_read_exact(input, &mut manifest)?;
    if upload_transfer_id(request, &manifest) != transfer_id {
        return Err("remote exchange upload transfer ID does not match its manifest".into());
    }
    let document: ExchangeManifest = serde_json::from_slice(&manifest)
        .map_err(|error| format!("invalid exchange manifest: {error}"))?;
    if request.include_loom_coordination != document.coordination_records.is_some() {
        return Err("publish request coordination option does not match its manifest".into());
    }
    if !matches!(
        document.protocol_version,
        EXCHANGE_WANTS_HAVES_PROTOCOL_VERSION | EXCHANGE_COORDINATION_PROTOCOL_VERSION
    ) || document.source_thread.is_empty()
    {
        return Err("resumable remote exchange requires a wants/haves manifest".into());
    }
    if document.protocol_version == EXCHANGE_COORDINATION_PROTOCOL_VERSION {
        if document.coordination_records.is_none() && document.coordination_omitted_records == 0 {
            return Err(
                "thread exchange coordination segment does not match its protocol version".into(),
            );
        }
        if let Some(records) = document.coordination_records.as_ref() {
            super::loom_coordination::validate_export_records_for_thread(
                records,
                &document.source_thread,
            )?;
        }
    } else if document.coordination_records.is_some() || document.coordination_omitted_records != 0
    {
        return Err(
            "thread exchange coordination segment does not match its protocol version".into(),
        );
    }
    if document.swatch_pack_id.is_some() != (request.pack_length > 0) {
        return Err("remote exchange pack length does not match its manifest".into());
    }
    let control_root = super::repo(repository)?;
    let stage = upload_stage_path(&control_root, transfer_id);
    let stage_parent = stage
        .parent()
        .ok_or("remote exchange staging path has no parent")?;
    ensure_network_stage_directory(&control_root, &stage)?;
    let manifest_sha256 = super::hex(&Sha256::digest(&manifest));
    let mut state = match fs::symlink_metadata(&stage) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&stage).map_err(super::display)?;
            super::atomic_write(&stage.join("manifest.json"), &manifest)?;
            if request.pack_length > 0 {
                let pack = fs::File::create(stage.join("pack.partial")).map_err(super::display)?;
                pack.sync_all().map_err(super::display)?;
            }
            let state = ExchangeUploadState {
                schema_version: 1,
                transfer_id: transfer_id.into(),
                thread: thread.into(),
                expected_tip: request.expected_tip.clone(),
                manifest_sha256: manifest_sha256.clone(),
                manifest_length: request.manifest_length,
                pack_length: request.pack_length,
                next_offset: 0,
            };
            super::atomic_write(
                &stage.join("state.json"),
                &serde_json::to_vec(&state).map_err(super::display)?,
            )?;
            super::sync_directory(&stage)?;
            state
        }
        Err(error) => return Err(super::display(error)),
        Ok(metadata) if !metadata.file_type().is_dir() => {
            return Err("remote exchange upload staging path is not a directory".into());
        }
        Ok(_) => {
            let manifest_path = stage.join("manifest.json");
            let manifest_metadata = fs::symlink_metadata(&manifest_path).map_err(super::display)?;
            if !manifest_metadata.file_type().is_file() {
                return Err("remote exchange staged manifest is not a regular file".into());
            }
            let saved = fs::read(manifest_path).map_err(super::display)?;
            let state = read_upload_state(&stage)?;
            if saved != manifest
                || state.transfer_id != transfer_id
                || state.thread != thread
                || state.expected_tip != request.expected_tip
                || state.manifest_sha256 != manifest_sha256
                || state.manifest_length != request.manifest_length
                || state.pack_length != request.pack_length
            {
                return Err(
                    "remote exchange upload does not match its durable staging state".into(),
                );
            }
            state
        }
    };
    let mut chunk = vec![0; request.pack_chunk_length as usize];
    input_read_exact(input, &mut chunk)?;
    if request.pack_offset > state.next_offset {
        return Err(format!(
            "remote exchange upload is missing bytes before offset {}",
            state.next_offset
        ));
    }
    if request.pack_offset < state.next_offset {
        if request
            .pack_offset
            .saturating_add(request.pack_chunk_length)
            > state.next_offset
        {
            return Err("remote exchange retry overlaps the durable upload boundary".into());
        }
        if request.pack_chunk_length > 0 {
            let partial_path = stage.join("pack.partial");
            let metadata = fs::symlink_metadata(&partial_path).map_err(super::display)?;
            if !metadata.file_type().is_file() {
                return Err("remote exchange staged pack is not a regular file".into());
            }
            let mut file = fs::File::open(partial_path).map_err(super::display)?;
            file.seek(SeekFrom::Start(request.pack_offset))
                .map_err(super::display)?;
            let mut existing = vec![0; chunk.len()];
            file.read_exact(&mut existing).map_err(super::display)?;
            if existing != chunk {
                return Err("remote exchange retry chunk differs from durable bytes".into());
            }
        }
    } else {
        if request.pack_chunk_length > 0 {
            let partial_path = stage.join("pack.partial");
            let metadata = fs::symlink_metadata(&partial_path).map_err(super::display)?;
            if !metadata.file_type().is_file() {
                return Err("remote exchange staged pack is not a regular file".into());
            }
            let mut file = fs::OpenOptions::new()
                .write(true)
                .open(partial_path)
                .map_err(super::display)?;
            file.seek(SeekFrom::Start(request.pack_offset))
                .map_err(super::display)?;
            file.write_all(&chunk).map_err(super::display)?;
            file.sync_all().map_err(super::display)?;
        }
        state.next_offset = state
            .next_offset
            .checked_add(request.pack_chunk_length)
            .ok_or("remote exchange upload offset overflow")?;
        super::atomic_write(
            &stage.join("state.json"),
            &serde_json::to_vec(&state).map_err(super::display)?,
        )?;
        super::sync_directory(&stage)?;
    }
    if state.next_offset < request.pack_length {
        return Ok(ExchangeWireReply {
            response: ExchangeWireResponse {
                schema_version: EXCHANGE_SCHEMA_VERSION,
                protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
                ok: true,
                error: None,
                thread: Some(thread.into()),
                thread_tip: None,
                protected: false,
                report: None,
                manifest_length: 0,
                pack_length: 0,
                transferred_swatches: 0,
                threads: Vec::new(),
                inventory: None,
                next_offset: state.next_offset,
                transfer_complete: false,
                pack_offset: 0,
                pack_chunk_length: 0,
            },
            package: None,
        });
    }

    let current_tip = {
        let _thread_lock = super::acquire_thread_lock(&control_root, thread)?;
        if control_root.join("threads").join(thread).is_file() {
            super::revision_for_thread(&control_root, thread)?
        } else {
            None
        }
    };
    if current_tip == document.tip {
        if let Some(records) = document.coordination_records.as_ref() {
            let digest = super::hex(&Sha256::digest(&manifest));
            import_coordination_records(
                &control_root,
                records,
                &format!("thread-exchange:{digest}"),
            )?;
        }
        let report = ExchangeReport {
            schema_version: document.schema_version,
            protocol_version: document.protocol_version,
            source_thread: document.source_thread.clone(),
            tip: document.tip.clone(),
            revisions: document.revision_ids.len(),
            swatches: document.swatches.len(),
            swatch_pack_id: document.swatch_pack_id.clone(),
            coordination_records: document.coordination_records.as_ref().map_or(0, Vec::len),
            coordination_omitted_records: document.coordination_omitted_records,
            verified: true,
        };
        fs::remove_dir_all(&stage).map_err(super::display)?;
        super::sync_directory(stage_parent)?;
        return Ok(ExchangeWireReply {
            response: ExchangeWireResponse {
                schema_version: EXCHANGE_SCHEMA_VERSION,
                protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
                ok: true,
                error: None,
                thread: Some(thread.into()),
                thread_tip: current_tip,
                protected: false,
                report: Some(report),
                manifest_length: 0,
                pack_length: 0,
                transferred_swatches: document.transfer_swatches.as_ref().map_or(0, Vec::len),
                threads: Vec::new(),
                inventory: None,
                next_offset: state.next_offset,
                transfer_complete: true,
                pack_offset: 0,
                pack_chunk_length: 0,
            },
            package: None,
        });
    }
    if current_tip != request.expected_tip {
        return Err(format!(
            "thread '{thread}' changed before receipt: expected {}, found {}",
            request.expected_tip.as_deref().unwrap_or("empty"),
            current_tip.as_deref().unwrap_or("empty")
        ));
    }

    let package = stage.join("package");
    match fs::symlink_metadata(&package) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&package).map_err(super::display)?;
            fs::create_dir(package.join("swatches")).map_err(super::display)?;
            super::atomic_write(&package.join("manifest.json"), &manifest)?;
            if request.pack_length > 0 {
                fs::rename(
                    stage.join("pack.partial"),
                    package.join("swatches").join(format!(
                        "{}.pws",
                        document.swatch_pack_id.as_deref().unwrap()
                    )),
                )
                .map_err(super::display)?;
            }
            super::sync_directory(&package.join("swatches"))?;
            super::sync_directory(&package)?;
            super::sync_directory(&stage)?;
        }
        Err(error) => return Err(super::display(error)),
        Ok(metadata) if !metadata.file_type().is_dir() => {
            return Err("remote exchange staged package is not a directory".into());
        }
        Ok(_) => {}
    }
    let completed =
        expand_incremental_package(&control_root, &package, request.expected_tip.as_deref())?;
    let receive_path = completed
        .as_ref()
        .map(|temporary| temporary.0.join("package"))
        .unwrap_or(package);
    let (report, target, _) = receive_package(
        repository,
        &receive_path,
        Some(thread.to_owned()),
        Some(request.expected_tip.clone()),
        None,
        None,
    )?;
    fs::remove_dir_all(&stage).map_err(super::display)?;
    super::sync_directory(stage_parent)?;
    Ok(ExchangeWireReply {
        response: ExchangeWireResponse {
            schema_version: EXCHANGE_SCHEMA_VERSION,
            protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
            ok: true,
            error: None,
            thread: Some(target),
            thread_tip: report.tip.clone(),
            protected: false,
            report: Some(report),
            manifest_length: 0,
            pack_length: 0,
            transferred_swatches: document.transfer_swatches.as_ref().map_or(0, Vec::len),
            threads: Vec::new(),
            inventory: None,
            next_offset: request.pack_length,
            transfer_complete: true,
            pack_offset: 0,
            pack_chunk_length: 0,
        },
        package: None,
    })
}

fn upload_transfer_id(request: &ExchangeWireRequest, manifest: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(b"patchwork-network-upload-v1\0");
    digest.update(request.repository.as_bytes());
    digest.update([0]);
    digest.update(request.thread.as_deref().unwrap_or("").as_bytes());
    digest.update([0]);
    digest.update(
        request
            .expected_tip
            .as_deref()
            .unwrap_or("empty")
            .as_bytes(),
    );
    digest.update([0]);
    digest.update(manifest);
    super::hex(&digest.finalize())
}

fn download_transfer_id(request: &ExchangeWireRequest, wants: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(b"patchwork-network-download-v1\0");
    digest.update(request.repository.as_bytes());
    digest.update([0]);
    digest.update(request.thread.as_deref().unwrap_or("").as_bytes());
    digest.update([0]);
    digest.update(request.source_tip.as_deref().unwrap_or("empty").as_bytes());
    digest.update([0]);
    digest.update(wants);
    super::hex(&digest.finalize())
}

fn write_wire_package(
    writer: &mut impl Write,
    package: &Path,
    response: &ExchangeWireResponse,
) -> Result<(), String> {
    let manifest_path = package.join("manifest.json");
    let manifest_metadata = fs::metadata(&manifest_path).map_err(super::display)?;
    if manifest_metadata.len() != response.manifest_length
        || response.manifest_length > MANIFEST_LIMIT
    {
        return Err("prepared remote exchange manifest length changed".into());
    }
    let mut manifest = fs::File::open(&manifest_path).map_err(super::display)?;
    let copied = std::io::copy(&mut manifest, writer).map_err(super::display)?;
    if copied != response.manifest_length {
        return Err("prepared remote exchange manifest ended early".into());
    }
    let manifest: ExchangeManifest =
        serde_json::from_slice(&fs::read(&manifest_path).map_err(super::display)?)
            .map_err(|error| format!("prepared remote exchange manifest is invalid: {error}"))?;
    if let Some(id) = manifest.swatch_pack_id {
        let pack_path = package.join("swatches").join(format!("{id}.pws"));
        let pack_metadata = fs::metadata(&pack_path).map_err(super::display)?;
        if pack_metadata.len() != response.pack_length || response.pack_length > REMOTE_PACK_LIMIT {
            return Err("prepared remote exchange pack length changed".into());
        }
        let mut pack = fs::File::open(pack_path).map_err(super::display)?;
        if response.pack_offset > response.pack_length
            || response.pack_chunk_length > response.pack_length - response.pack_offset
            || response.pack_chunk_length > EXCHANGE_NETWORK_CHUNK_BYTES
        {
            return Err("prepared remote exchange chunk range is invalid".into());
        }
        pack.seek(SeekFrom::Start(response.pack_offset))
            .map_err(super::display)?;
        let copied = std::io::copy(&mut pack.take(response.pack_chunk_length), writer)
            .map_err(super::display)?;
        if copied != response.pack_chunk_length {
            return Err("prepared remote exchange pack chunk ended early".into());
        }
    } else if response.pack_length != 0
        || response.pack_chunk_length != 0
        || response.pack_offset != 0
    {
        return Err("prepared remote exchange has pack bytes without a pack ID".into());
    }
    Ok(())
}

fn validate_repository_selector(selector: &str) -> Result<(), String> {
    let path = Path::new(selector);
    if selector.is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(
            "remote repository selector must be a relative path without '.' or '..' components"
                .into(),
        );
    }
    Ok(())
}

fn write_wire_frame(writer: &mut impl Write, value: &impl Serialize) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(super::display)?;
    if bytes.len() > WIRE_HEADER_LIMIT as usize {
        return Err("thread exchange wire header exceeds the 1 MiB limit".into());
    }
    writer
        .write_all(&(bytes.len() as u32).to_be_bytes())
        .and_then(|_| writer.write_all(&bytes))
        .map_err(super::display)
}

fn read_wire_frame(reader: &mut impl Read) -> Result<Vec<u8>, String> {
    let mut length = [0u8; 4];
    reader
        .read_exact(&mut length)
        .map_err(|error| format!("cannot read thread exchange frame: {error}"))?;
    let length = u32::from_be_bytes(length);
    if length > WIRE_HEADER_LIMIT {
        return Err("thread exchange wire header exceeds the 1 MiB limit".into());
    }
    let mut bytes = vec![0; length as usize];
    reader.read_exact(&mut bytes).map_err(super::display)?;
    Ok(bytes)
}

fn input_read_exact(reader: &mut impl Read, bytes: &mut [u8]) -> Result<(), String> {
    reader
        .read_exact(bytes)
        .map_err(|error| format!("remote exchange payload ended early: {error}"))
}

fn receive(cwd: &Path, args: &[String]) -> Result<(), String> {
    if args.first().is_some_and(|argument| argument == "--from") {
        return receive_remote(cwd, args);
    }
    let package_arg = args
        .first()
        .ok_or("thread exchange receive requires a package directory")?;
    let mut target_thread = None;
    let mut expected_tip = None;
    let mut json = false;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--as" => {
                if target_thread.is_some() {
                    return Err("thread exchange receive accepts --as only once".into());
                }
                target_thread = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("thread exchange receive --as requires a thread name")?
                        .as_str(),
                );
                index += 2;
            }
            "--json" => {
                json = true;
                index += 1;
            }
            "--expect-current-revision" => {
                if expected_tip.is_some() {
                    return Err(
                        "thread exchange receive accepts --expect-current-revision only once"
                            .into(),
                    );
                }
                let value = args
                    .get(index + 1)
                    .filter(|value| !value.starts_with('-'))
                    .ok_or("thread exchange receive --expect-current-revision requires <revision-id|empty>")?;
                expected_tip = Some(if value == "empty" {
                    None
                } else {
                    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                        return Err("thread exchange receive --expect-current-revision requires a revision ID or 'empty'".into());
                    }
                    Some(value.to_ascii_lowercase())
                });
                index += 2;
            }
            _ => {
                return Err(format!(
                    "unsupported thread exchange receive argument '{}'",
                    args[index]
                ))
            }
        }
    }

    let (report, target_thread, no_op) = receive_package(
        cwd,
        Path::new(package_arg),
        target_thread.map(str::to_owned),
        expected_tip,
        None,
        None,
    )?;
    print_receive_report(&report, &target_thread, json, no_op, None);
    Ok(())
}

pub(super) fn prefetch_peer(
    cwd: &Path,
    peer_name: &str,
    endpoint: &str,
    repository: &str,
    selected_thread: Option<&str>,
    include_loom_coordination: bool,
) -> Result<(), String> {
    let threads = remote_thread_infos(endpoint, repository)?;
    let selected: Vec<String> = if let Some(name) = selected_thread {
        if !threads.iter().any(|thread| thread.name == name) {
            return Err(format!("exchange peer thread '{name}' does not exist"));
        }
        vec![name.to_owned()]
    } else {
        threads.into_iter().map(|thread| thread.name).collect()
    };
    if selected.is_empty() {
        println!("No exchange peer threads to prefetch");
        return Ok(());
    }
    for thread in selected {
        let args = vec![
            "--from".to_owned(),
            endpoint.to_owned(),
            "--repository".to_owned(),
            repository.to_owned(),
            "--thread".to_owned(),
            thread.clone(),
        ];
        let mut args = args;
        if include_loom_coordination {
            args.push("--include-loom-coordination".into());
        }
        receive_remote_to(cwd, &args, Some(peer_name), None)?;
    }
    Ok(())
}

fn receive_remote(cwd: &Path, args: &[String]) -> Result<(), String> {
    receive_remote_to(cwd, args, None, None)
}

pub(super) fn receive_remote_to(
    cwd: &Path,
    args: &[String],
    exchange_peer: Option<&str>,
    receipt: Option<&mut super::workloom::ExchangeReceipt>,
) -> Result<(), String> {
    let mut endpoint = None;
    let mut repository = None;
    let mut source_thread = None;
    let mut target_thread = None;
    let mut expected_tip = None;
    let mut json = false;
    let mut preview = false;
    let mut include_loom_coordination = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--from" => {
                if endpoint.is_some() {
                    return Err("thread exchange receive accepts --from only once".into());
                }
                endpoint = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("thread exchange receive --from requires an SSH target")?
                        .clone(),
                );
                index += 2;
            }
            "--repository" => {
                if repository.is_some() {
                    return Err("thread exchange receive accepts --repository only once".into());
                }
                repository = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("thread exchange receive --repository requires a remote selector")?
                        .clone(),
                );
                index += 2;
            }
            "--thread" => {
                if source_thread.is_some() {
                    return Err("thread exchange receive accepts --thread only once".into());
                }
                source_thread = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("thread exchange receive --thread requires a remote thread name")?
                        .clone(),
                );
                index += 2;
            }
            "--as" => {
                if target_thread.is_some() {
                    return Err("thread exchange receive accepts --as only once".into());
                }
                target_thread = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("thread exchange receive --as requires a local thread name")?
                        .clone(),
                );
                index += 2;
            }
            "--expect-current-revision" => {
                if expected_tip.is_some() {
                    return Err(
                        "thread exchange receive accepts --expect-current-revision only once"
                            .into(),
                    );
                }
                let value = args
                    .get(index + 1)
                    .filter(|value| !value.starts_with('-'))
                    .ok_or("thread exchange receive --expect-current-revision requires <revision-id|empty>")?;
                expected_tip = Some(if value == "empty" {
                    None
                } else {
                    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                        return Err("thread exchange receive --expect-current-revision requires a revision ID or 'empty'".into());
                    }
                    Some(value.to_ascii_lowercase())
                });
                index += 2;
            }
            "--json" => {
                json = true;
                index += 1;
            }
            "--preview" | "--dry-run" => {
                preview = true;
                index += 1;
            }
            "--include-loom-coordination" => {
                if include_loom_coordination {
                    return Err(
                        "thread exchange receive accepts --include-loom-coordination only once"
                            .into(),
                    );
                }
                include_loom_coordination = true;
                index += 1;
            }
            argument => {
                return Err(format!(
                    "unsupported remote thread exchange receive argument '{argument}'"
                ))
            }
        }
    }
    let endpoint = endpoint.ok_or("thread exchange receive --from requires <user@host>")?;
    let repository =
        repository.ok_or("thread exchange receive --from requires --repository <selector>")?;
    validate_repository_selector(&repository)?;
    let source_thread =
        source_thread.ok_or("thread exchange receive --from requires --thread <remote-thread>")?;
    super::validate_thread_name(&source_thread)?;
    let target_thread = target_thread.unwrap_or_else(|| source_thread.clone());
    super::validate_thread_name(&target_thread)?;
    let local_root = super::repo(cwd)?;
    super::recover_repo(&local_root)?;
    let exchange_tip_state = if let Some(peer_name) = exchange_peer {
        super::exchange_peers::exchange_tip(&local_root, peer_name, &target_thread)?
    } else {
        None
    };
    let exchange_tip_exists = exchange_peer.is_some() && exchange_tip_state.is_some();
    if exchange_peer.is_some() {
        expected_tip = Some(exchange_tip_state.clone().flatten());
    }

    let inspect = ExchangeWireRequest {
        schema_version: EXCHANGE_SCHEMA_VERSION,
        protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
        operation: "inspect".into(),
        repository: repository.clone(),
        thread: Some(source_thread.clone()),
        expected_tip: None,
        source_tip: None,
        manifest_length: 0,
        pack_length: 0,
        wants_length: 0,
        inventory_kind: None,
        inventory_offset: 0,
        inventory_limit: 0,
        transfer_id: None,
        pack_offset: 0,
        pack_chunk_length: 0,
        include_loom_coordination,
    };
    let inspected = run_ssh_exchange(&endpoint, &inspect, None, None, None, false)?;
    if !inspected.ok {
        return Err(inspected
            .error
            .unwrap_or_else(|| "remote exchange inspect failed".into()));
    }
    let source_tip = inspected.thread_tip;
    let remote_haves = remote_inventory(&endpoint, &repository, Some(&source_thread))?;
    let local_haves = repository_inventory(&local_root, None)?;
    let wants = ExchangeWants {
        revision_ids: remote_haves
            .revision_ids
            .difference(&local_haves.revision_ids)
            .cloned()
            .collect(),
        swatches: remote_haves
            .swatches
            .iter()
            .filter(|(id, kind)| local_haves.swatches.get(*id) != Some(*kind))
            .map(|(id, kind)| ExchangeSwatch {
                id: id.clone(),
                kind: kind.clone(),
            })
            .collect(),
    };
    let wants_payload = serde_json::to_vec(&wants).map_err(super::display)?;
    let mut request = ExchangeWireRequest {
        schema_version: EXCHANGE_SCHEMA_VERSION,
        protocol_version: EXCHANGE_WIRE_PROTOCOL_VERSION,
        operation: "export".into(),
        repository: repository.clone(),
        thread: Some(source_thread.clone()),
        expected_tip: expected_tip.clone().flatten(),
        source_tip,
        manifest_length: 0,
        pack_length: 0,
        wants_length: wants_payload.len() as u64,
        inventory_kind: None,
        inventory_offset: 0,
        inventory_limit: 0,
        transfer_id: None,
        pack_offset: 0,
        pack_chunk_length: 0,
        include_loom_coordination,
    };
    let transfer_id = download_transfer_id(&request, &wants_payload);
    request.transfer_id = Some(transfer_id.clone());
    let stage = local_root
        .join("network-exchange")
        .join("downloads")
        .join(transfer_id);
    ensure_network_stage_directory(&local_root, &stage)?;
    if fs::symlink_metadata(&stage).is_err() {
        fs::create_dir(&stage).map_err(super::display)?;
        super::sync_directory(
            stage
                .parent()
                .ok_or("remote exchange staging directory has no parent")?,
        )?;
    }
    let package_path = stage.join("package");
    let response = run_ssh_exchange(
        &endpoint,
        &request,
        Some(&wants_payload),
        None,
        Some(&package_path),
        !json && env::var_os("PATCHWORK_API_CHILD").is_none(),
    )?;
    if !response.ok {
        return Err(response
            .error
            .unwrap_or_else(|| "remote thread exchange receive failed".into()));
    }
    let expanded = expand_incremental_package(
        &local_root,
        &package_path,
        expected_tip.as_ref().and_then(Option::as_deref),
    )?;
    let complete_package = expanded
        .as_ref()
        .map(|temporary| temporary.0.join("package"))
        .unwrap_or(package_path);
    if preview {
        let report = verify_package(&complete_package)?;
        let (previous_tip, no_op) =
            preview_receive_target(cwd, &complete_package, &target_thread, expected_tip.clone())?;
        let transfer_bytes = response.manifest_length + response.pack_length;
        if json {
            println!(
                "{}",
                serde_json::json!({"schema_version":1,"operation":"thread_exchange_receive_preview","endpoint":endpoint,"repository":repository,"source_thread":source_thread,"thread":target_thread,"previous_tip":previous_tip,"tip":report.tip,"revisions":report.revisions,"swatches":report.swatches,"transferred_swatches":response.transferred_swatches,"bytes":transfer_bytes,"would_change":!no_op})
            );
        } else {
            println!(
                "Would receive '{}' as '{}' ({} revisions, {} swatches, {} transferred, {} bytes)",
                source_thread,
                target_thread,
                report.revisions,
                report.swatches,
                response.transferred_swatches,
                transfer_bytes
            );
        }
        let _ = fs::remove_dir_all(&stage);
        if let Some(parent) = stage.parent() {
            let _ = super::sync_directory(parent);
        }
        return Ok(());
    }
    let (report, received_thread, no_op) = receive_package(
        cwd,
        &complete_package,
        Some(target_thread),
        expected_tip,
        exchange_peer.map(str::to_owned),
        exchange_peer.map(|_| exchange_tip_exists),
    )?;
    if let Some(receipt) = receipt {
        *receipt = super::workloom::ExchangeReceipt {
            thread: received_thread.clone(),
            previous_tip: exchange_tip_state.clone().flatten(),
            tip: report.tip.clone(),
        };
    } else if exchange_peer.is_some() {
        let previous_tip = exchange_tip_state.clone().flatten();
        let movement = if !exchange_tip_exists {
            "created"
        } else if previous_tip.is_none() {
            if report.tip.is_some() {
                "advanced from empty"
            } else {
                "created empty ref"
            }
        } else if report.tip.is_none() {
            "rewound to empty"
        } else {
            let previous = previous_tip.as_deref().expect("checked above");
            let new_history = reachable_revision_ids(&local_root, report.tip.as_deref())?;
            if new_history.contains(previous) {
                "advanced"
            } else if reachable_revision_ids(&local_root, Some(previous)).is_ok_and(|old_history| {
                old_history.contains(report.tip.as_deref().unwrap_or_default())
            }) {
                "rewound"
            } else {
                "diverged"
            }
        };
        if no_op {
            println!(
                "Up to date: {}/{} at {}",
                exchange_peer.unwrap_or_default(),
                received_thread,
                report.tip.as_deref().unwrap_or("<empty>")
            );
        } else {
            println!(
                "Prefetched {}/{} ({movement}) at {}",
                exchange_peer.unwrap_or_default(),
                received_thread,
                report.tip.as_deref().unwrap_or("<empty>")
            );
        }
    } else {
        print_receive_report(
            &report,
            &received_thread,
            json,
            no_op,
            Some(response.transferred_swatches),
        );
    }
    let _ = fs::remove_dir_all(&stage);
    if let Some(parent) = stage.parent() {
        let _ = super::sync_directory(parent);
    }
    Ok(())
}

fn preview_receive_target(
    cwd: &Path,
    package: &Path,
    target_thread: &str,
    expected_tip: Option<Option<String>>,
) -> Result<(Option<String>, bool), String> {
    let manifest: ExchangeManifest =
        serde_json::from_slice(&fs::read(package.join("manifest.json")).map_err(super::display)?)
            .map_err(|error| format!("invalid thread exchange manifest: {error}"))?;
    let root = super::repo(cwd)?;
    super::recover_repo(&root)?;
    let _workloom_lock = super::acquire_thread_lock(&root, "workloom-lifecycle")?;
    let _thread_lock = super::acquire_thread_lock(&root, target_thread)?;
    if super::protected_threads::read(&root, target_thread)?.is_some() {
        return Err(format!(
            "thread exchange cannot publish to protected thread '{target_thread}'"
        ));
    }
    let thread_path = root.join("threads").join(target_thread);
    if thread_path.is_file() {
        let current = super::revision_for_thread(&root, target_thread)?;
        if current == manifest.tip {
            return Ok((current, true));
        }
        let expected = expected_tip.as_ref().ok_or_else(|| {
            format!("thread '{target_thread}' already exists at a different revision; pass --expect-current-revision from thread list --json to preview a guarded advance")
        })?;
        if expected != &current {
            return Err(format!(
                "thread '{target_thread}' changed before receipt: expected {}, found {}",
                expected.as_deref().unwrap_or("<empty>"),
                current.as_deref().unwrap_or("<empty>")
            ));
        }
        if current
            .as_ref()
            .is_some_and(|tip| manifest.revision_ids.binary_search(tip).is_err())
        {
            return Err(format!(
                "incoming history diverges from thread '{target_thread}'; receive it with --as <new-thread> and weave explicitly"
            ));
        }
        Ok((current, false))
    } else if expected_tip.as_ref().is_some_and(Option::is_some) {
        Err(format!(
            "thread '{target_thread}' does not exist at the expected revision; expected {}",
            expected_tip
                .as_ref()
                .and_then(Option::as_deref)
                .unwrap_or("<empty>")
        ))
    } else {
        Ok((None, false))
    }
}

fn receive_package(
    cwd: &Path,
    package_path: &Path,
    target_thread: Option<String>,
    expected_tip: Option<Option<String>>,
    target_peer: Option<String>,
    expected_tip_exists: Option<bool>,
) -> Result<(ExchangeReport, String, bool), String> {
    let package = fs::canonicalize(package_path)
        .map_err(|error| format!("invalid thread exchange package: {error}"))?;
    let report = verify_package(&package)?;
    let manifest: ExchangeManifest =
        serde_json::from_slice(&fs::read(package.join("manifest.json")).map_err(super::display)?)
            .map_err(|error| format!("invalid thread exchange manifest: {error}"))?;
    let target_thread = target_thread.unwrap_or_else(|| manifest.source_thread.clone());
    super::validate_thread_name(&target_thread)?;

    let root = super::repo(cwd)?;
    super::recover_repo(&root)?;
    let _workloom_lock = super::acquire_thread_lock(&root, "workloom-lifecycle")?;
    let lock_name = if target_peer.is_some() {
        "exchange-tips"
    } else {
        &target_thread
    };
    let _thread_lock = super::acquire_thread_lock(&root, lock_name)?;
    if target_peer.is_none() && super::protected_threads::read(&root, &target_thread)?.is_some() {
        return Err(format!(
            "thread exchange cannot publish to protected thread '{target_thread}'; run its required blocking weave workflows through a local weave"
        ));
    }
    let mut previous_tip = None;
    let mut update_existing = false;
    if let Some(peer_name) = target_peer.as_deref() {
        let current_ref = super::exchange_peers::exchange_tip(&root, peer_name, &target_thread)?;
        let current = current_ref.as_ref().and_then(|tip| tip.clone());
        if current_ref.is_some() && current == manifest.tip {
            if let Some(tip) = current.as_deref() {
                super::verify_revision_pattern(&root, tip)?;
            }
            import_package_coordination(&root, &package, None)?;
            return Ok((report, target_thread, true));
        }
        let expected = expected_tip
            .as_ref()
            .ok_or("prefetch is missing its observed exchange tip")?;
        if current_ref.is_some() != expected_tip_exists.unwrap_or(false) || &current != expected {
            return Err(format!(
                "exchange tip '{peer_name}/{target_thread}' changed during prefetch; retry prefetch"
            ));
        }
        previous_tip = current;
        update_existing = current_ref.is_some();
    } else {
        let thread_path = root.join("threads").join(&target_thread);
        if thread_path.is_file() {
            let current = super::revision_for_thread(&root, &target_thread)?;
            if current == manifest.tip {
                if let Some(tip) = current.as_deref() {
                    super::verify_revision_pattern(&root, tip)?;
                }
                import_package_coordination(&root, &package, None)?;
                return Ok((report, target_thread, true));
            }
            let expected = expected_tip
            .as_ref()
            .ok_or_else(|| format!("thread '{target_thread}' already exists at a different revision; pass --expect-current-revision from thread list --json to request a guarded advance"))?;
            if expected != &current {
                return Err(format!(
                    "thread '{target_thread}' changed before receipt: expected {}, found {}",
                    expected.as_deref().unwrap_or("<empty>"),
                    current.as_deref().unwrap_or("<empty>")
                ));
            }
            if current
                .as_ref()
                .is_some_and(|tip| manifest.revision_ids.binary_search(tip).is_err())
            {
                return Err(format!(
                "incoming history diverges from thread '{target_thread}'; receive it with --as <new-thread> and weave explicitly"
            ));
            }
            previous_tip = current;
            update_existing = true;
        } else if expected_tip.as_ref().is_some_and(Option::is_some) {
            return Err(format!(
                "thread '{target_thread}' does not exist at the expected revision; expected {}",
                expected_tip
                    .as_ref()
                    .and_then(Option::as_deref)
                    .unwrap_or("<empty>")
            ));
        }
    }

    let manifest_bytes = fs::read(package.join("manifest.json")).map_err(super::display)?;
    let manifest_digest = super::hex(&Sha256::digest(&manifest_bytes));
    let pack_bytes = manifest
        .swatch_pack_id
        .as_deref()
        .map(|pack_id| {
            fs::metadata(package.join("swatches").join(format!("{pack_id}.pws")))
                .map(|metadata| metadata.len())
                .map_err(super::display)
        })
        .transpose()?
        .unwrap_or(0);
    let pending = PendingExchangeReceive {
        source_thread: manifest.source_thread,
        target_thread: target_thread.clone(),
        target_peer,
        target_tip: manifest.tip,
        previous_tip,
        update_existing,
        swatch_pack_id: manifest.swatch_pack_id,
        package_path: Some(package.to_string_lossy().into_owned()),
        manifest_digest: Some(manifest_digest),
        coordination_records: manifest.coordination_records.clone(),
        pack_bytes,
        copied_bytes: 0,
        timestamp: super::unix_time()?,
    };
    let pending_path = root.join("pending-thread-exchange-receive.json");
    if pending_path.exists() {
        return Err("another thread exchange receive is awaiting recovery".into());
    }
    super::atomic_write_with_io_fault(
        &pending_path,
        &serde_json::to_vec(&pending).map_err(super::display)?,
        "thread-exchange-receive-intent",
    )?;
    super::crashpoint("thread-exchange-receive-intent");
    let mut pending = pending;
    complete_pending_receive(&root, &mut pending)?;
    Ok((report, target_thread, false))
}

fn print_receive_report(
    report: &ExchangeReport,
    target_thread: &str,
    json: bool,
    no_op: bool,
    transferred_swatches: Option<usize>,
) {
    if json {
        println!(
            "{}",
            serde_json::json!({
                "schema_version": 1,
                "protocol_version": report.protocol_version,
                "source_thread": report.source_thread,
                "thread": target_thread,
                "tip": report.tip,
                "revisions": report.revisions,
                "swatches": report.swatches,
                "transferred_swatches": transferred_swatches.unwrap_or(report.swatches),
                "swatch_pack_id": report.swatch_pack_id,
                "coordination_records": report.coordination_records,
                "coordination_omitted_records": report.coordination_omitted_records,
                "received": true,
                "no_op": no_op,
            })
        );
    } else if no_op {
        println!("Thread {target_thread} already has the received history");
    } else {
        println!(
            "Received {} revisions into thread {target_thread} ({} swatches transferred, {} coordination records included, {} omitted)",
            report.revisions,
            transferred_swatches.unwrap_or(report.swatches),
            report.coordination_records,
            report.coordination_omitted_records
        );
    }
}

fn prepare_exchange_pack(root: &Path, pending: &mut PendingExchangeReceive) -> Result<(), String> {
    let pack_id = pending
        .swatch_pack_id
        .clone()
        .ok_or("thread exchange is missing its swatch pack ID")?;
    let swatches = root.join("swatches");
    let destination = swatches.join(format!("{pack_id}.pws"));
    if destination.exists() {
        super::swatches::inspect_pack(&destination, &pack_id)?;
        return Ok(());
    }
    let prepared = swatches.join(format!(".swatch-prepared-{pack_id}.tmp"));
    if prepared.exists() {
        super::swatches::inspect_pack(&prepared, &pack_id)?;
        return Ok(());
    }

    let package = PathBuf::from(
        pending
            .package_path
            .as_deref()
            .ok_or("interrupted thread exchange has no source package path")?,
    );
    let manifest_path = package.join("manifest.json");
    let manifest_metadata = fs::symlink_metadata(&manifest_path)
        .map_err(|error| format!("thread exchange source manifest is unavailable: {error}"))?;
    if !manifest_metadata.file_type().is_file() || manifest_metadata.len() > MANIFEST_LIMIT {
        return Err("thread exchange source manifest changed during receipt".into());
    }
    let manifest_bytes = fs::read(&manifest_path).map_err(super::display)?;
    let actual_digest = super::hex(&Sha256::digest(&manifest_bytes));
    if pending.manifest_digest.as_deref() != Some(actual_digest.as_str()) {
        return Err("thread exchange source manifest changed during receipt".into());
    }
    let source = package.join("swatches").join(format!("{pack_id}.pws"));
    let source_metadata = fs::symlink_metadata(&source)
        .map_err(|error| format!("thread exchange source pack is unavailable: {error}"))?;
    if !source_metadata.file_type().is_file() || source_metadata.len() != pending.pack_bytes {
        return Err("thread exchange source pack changed during receipt".into());
    }
    let receiving_path = swatches.join(format!(".swatch-receiving-{pack_id}.part"));
    let result = (|| {
        let mut input = fs::File::open(&source).map_err(super::display)?;
        let output_metadata = match fs::symlink_metadata(&receiving_path) {
            Ok(metadata) if metadata.file_type().is_file() => Some(metadata),
            Ok(_) => return Err("thread exchange partial pack is not a regular file".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(super::display(error)),
        };
        let mut output = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(output_metadata.is_none())
            .open(&receiving_path)
            .map_err(super::display)?;
        let actual_bytes = output_metadata.map(|metadata| metadata.len()).unwrap_or(0);
        if actual_bytes > pending.pack_bytes {
            return Err("thread exchange partial pack exceeds the declared size".into());
        }
        pending.copied_bytes = pending.copied_bytes.min(actual_bytes);
        output
            .set_len(pending.copied_bytes)
            .map_err(super::display)?;
        input
            .seek(SeekFrom::Start(pending.copied_bytes))
            .map_err(super::display)?;
        output
            .seek(SeekFrom::Start(pending.copied_bytes))
            .map_err(super::display)?;
        let mut buffer = vec![0u8; RECEIVE_CHUNK_BYTES as usize];
        while pending.copied_bytes < pending.pack_bytes {
            let remaining = pending.pack_bytes - pending.copied_bytes;
            let chunk_length =
                usize::try_from(remaining.min(RECEIVE_CHUNK_BYTES)).map_err(super::display)?;
            let mut read = 0;
            while read < chunk_length {
                let count = input
                    .read(&mut buffer[read..chunk_length])
                    .map_err(super::display)?;
                if count == 0 {
                    return Err("thread exchange source pack ended before its declared size".into());
                }
                read += count;
            }
            if super::io_fault_matches(Some("thread-exchange-receive-pack"), "write") {
                return Err(super::injected_io_failure(
                    "thread-exchange-receive-pack",
                    "write",
                    "injected filesystem write failure",
                ));
            }
            output
                .write_all(&buffer[..chunk_length])
                .map_err(super::display)?;
            if super::io_fault_matches(Some("thread-exchange-receive-pack"), "file-sync") {
                return Err(super::injected_io_failure(
                    "thread-exchange-receive-pack",
                    "file-sync",
                    "injected filesystem file-sync failure",
                ));
            }
            output.sync_all().map_err(super::display)?;
            pending.copied_bytes += chunk_length as u64;
            super::atomic_write(
                &root.join("pending-thread-exchange-receive.json"),
                &serde_json::to_vec(pending).map_err(super::display)?,
            )?;
            super::crashpoint("thread-exchange-receive-copy-chunk");
        }
        if input.read(&mut [0u8; 1]).map_err(super::display)? != 0 {
            return Err("thread exchange source pack grew during receipt".into());
        }
        output.sync_all().map_err(super::display)?;
        super::swatches::inspect_pack(&receiving_path, &pack_id)?;
        verify_receiving_reachable_graph(&receiving_path, &pack_id, pending.target_tip.as_deref())?;
        if prepared.exists() {
            super::swatches::inspect_pack(&prepared, &pack_id)?;
            fs::remove_file(&receiving_path).map_err(super::display)?;
        } else {
            fs::rename(&receiving_path, &prepared).map_err(super::display)?;
        }
        if super::io_fault_matches(Some("thread-exchange-receive-pack"), "parent-sync") {
            return Err(super::injected_post_publication_io_failure(
                "thread-exchange-receive-pack",
                "parent-sync",
            ));
        }
        super::sync_directory(&swatches)
    })();
    result
}

pub(super) fn recover_pending(root: &Path) -> Result<bool, String> {
    let path = root.join("pending-thread-exchange-receive.json");
    if !path.exists() {
        return Ok(false);
    }
    let mut pending: PendingExchangeReceive =
        serde_json::from_slice(&fs::read(&path).map_err(super::display)?)
            .map_err(super::display)?;
    complete_pending_receive(root, &mut pending)?;
    Ok(true)
}

pub(super) fn pending_thread(root: &Path) -> Result<Option<String>, String> {
    let path = root.join("pending-thread-exchange-receive.json");
    if !path.exists() {
        return Ok(None);
    }
    let pending: PendingExchangeReceive =
        serde_json::from_slice(&fs::read(&path).map_err(super::display)?)
            .map_err(super::display)?;
    Ok(Some(if pending.target_peer.is_some() {
        "exchange-tips".to_owned()
    } else {
        pending.target_thread
    }))
}

fn discard(cwd: &Path, args: &[String]) -> Result<(), String> {
    let mut json = false;
    for argument in args {
        if argument == "--json" {
            json = true;
        } else {
            return Err(format!(
                "unsupported thread exchange discard argument '{argument}'"
            ));
        }
    }
    let root = super::repo(cwd)?;
    let path = root.join("pending-thread-exchange-receive.json");
    let journal_metadata = fs::symlink_metadata(&path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "there is no interrupted thread exchange receive to discard".to_owned()
        } else {
            super::display(error)
        }
    })?;
    if !journal_metadata.file_type().is_file() {
        return Err("interrupted thread exchange journal is not a regular file".into());
    }
    let mut pending: PendingExchangeReceive =
        serde_json::from_slice(&fs::read(&path).map_err(super::display)?)
            .map_err(super::display)?;
    let _workloom_lock = super::acquire_thread_lock(&root, "workloom-lifecycle")?;
    let lock_name = if pending.target_peer.is_some() {
        "exchange-tips"
    } else {
        &pending.target_thread
    };
    let _thread_lock = super::acquire_thread_lock(&root, lock_name)?;
    let current_target = if let Some(peer_name) = pending.target_peer.as_deref() {
        super::exchange_peers::exchange_tip(&root, peer_name, &pending.target_thread)?
    } else {
        let target_path = root.join("threads").join(&pending.target_thread);
        if target_path.exists() {
            Some(super::revision_for_thread(&root, &pending.target_thread)?)
        } else {
            None
        }
    };
    if current_target.is_some() {
        let current = current_target.as_ref().and_then(|tip| tip.clone());
        if current == pending.target_tip {
            complete_pending_receive(&root, &mut pending)?;
            if json {
                println!("{{\"schema_version\":1,\"discarded\":false,\"recovered\":true}}");
            } else {
                println!("Completed the interrupted thread exchange receive");
            }
            return Ok(());
        }
        return Err(
            "cannot discard interrupted thread exchange: target thread has unexpected content"
                .into(),
        );
    }
    if let Some(pack_id) = pending.swatch_pack_id.as_deref() {
        let partial = root
            .join("swatches")
            .join(format!(".swatch-receiving-{pack_id}.part"));
        match fs::symlink_metadata(&partial) {
            Ok(metadata) if metadata.file_type().is_file() => {
                fs::remove_file(partial).map_err(super::display)?
            }
            Ok(_) => return Err("cannot discard a non-regular partial swatch pack".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(super::display(error)),
        }
    }
    fs::remove_file(path).map_err(super::display)?;
    super::sync_directory(&root)?;
    if json {
        println!("{{\"schema_version\":1,\"discarded\":true,\"recovered\":false}}");
    } else {
        println!("Discarded the interrupted thread exchange receive");
    }
    Ok(())
}

fn complete_pending_receive(
    root: &Path,
    pending: &mut PendingExchangeReceive,
) -> Result<(), String> {
    super::validate_thread_name(&pending.source_thread)?;
    super::validate_thread_name(&pending.target_thread)?;
    if let Some(pack_id) = pending.swatch_pack_id.clone() {
        if !root
            .join("swatches")
            .join(format!("{pack_id}.pws"))
            .exists()
            && !root
                .join("swatches")
                .join(format!(".swatch-prepared-{pack_id}.tmp"))
                .exists()
        {
            prepare_exchange_pack(root, pending)?;
        }
        super::swatches::publish_prepared_pack(root, &pack_id)?;
    }
    if let Some(tip) = pending.target_tip.as_deref() {
        let required = required_swatches(root, Some(tip))?;
        for (id, kind) in &required {
            super::verify_swatch(root, id, kind)?;
        }
        let revisions = reachable_revisions(root, Some(tip))?;
        if revisions.is_empty() {
            return Err("received thread tip has no reachable revisions".into());
        }
    } else if pending.swatch_pack_id.is_some() {
        return Err("empty thread exchange unexpectedly contains a swatch pack".into());
    }

    if let Some(peer_name) = pending.target_peer.as_deref() {
        let current = super::exchange_peers::exchange_tip(root, peer_name, &pending.target_thread)?;
        let already_updated = current
            .as_ref()
            .is_some_and(|tip| tip == &pending.target_tip);
        if !already_updated {
            let precondition_matches = current.is_some() == pending.update_existing
                && current.as_ref().and_then(|tip| tip.clone()) == pending.previous_tip;
            if !precondition_matches {
                return Err(format!("thread exchange recovery stopped: exchange tip '{peer_name}/{}' has an unexpected revision", pending.target_thread));
            }
            super::exchange_peers::set_exchange_tip(
                root,
                peer_name,
                &pending.target_thread,
                pending.update_existing,
                pending.previous_tip.as_deref(),
                pending.target_tip.as_deref(),
            )?;
        }
    } else {
        let thread_path = root.join("threads").join(&pending.target_thread);
        let current = if thread_path.is_file() {
            super::revision_for_thread(root, &pending.target_thread)?
        } else {
            None
        };
        if current != pending.target_tip {
            let pointer_matches_precondition = if pending.update_existing {
                current == pending.previous_tip && thread_path.is_file()
            } else {
                current.is_none() && !thread_path.exists()
            };
            if !pointer_matches_precondition {
                return Err(format!(
                    "thread exchange recovery stopped: thread '{}' has an unexpected revision",
                    pending.target_thread
                ));
            }
            super::atomic_write_with_io_fault(
                &thread_path,
                pending.target_tip.as_deref().unwrap_or_default().as_bytes(),
                "thread-exchange-receive-pointer",
            )?;
        }
    }
    super::crashpoint("thread-exchange-receive-pointer");

    if let (Some(records), Some(manifest_digest)) = (
        pending.coordination_records.as_ref(),
        pending.manifest_digest.as_deref(),
    ) {
        super::loom_coordination::validate_export_records_for_thread(
            records,
            &pending.source_thread,
        )?;
        let control = super::workloom_control_root(root)?;
        import_coordination_records(
            &control,
            records,
            &format!("thread-exchange:{manifest_digest}"),
        )?;
    }

    let event = serde_json::json!({
        "schema_version": 2,
        "seam_kind": if pending.target_peer.is_some() { "thread-exchange-prefetch" } else { "thread-exchange-receive" },
        "source_thread": pending.source_thread,
        "thread": pending.target_thread,
        "previous_revision": pending.previous_tip,
        "revision": pending.target_tip,
        "swatch_pack_id": pending.swatch_pack_id,
        "timestamp": pending.timestamp,
    });
    super::write_seam_event_with_io_fault(root, &event, "thread-exchange-receive-seam")?;
    super::crashpoint("thread-exchange-receive-seam");
    let journal = root.join("pending-thread-exchange-receive.json");
    if journal.exists() {
        fs::remove_file(journal).map_err(super::display)?;
        super::sync_directory(root)?;
    }
    super::crashpoint("thread-exchange-receive-cleanup");
    Ok(())
}

fn import_package_coordination(
    root: &Path,
    package: &Path,
    expected_digest: Option<&str>,
) -> Result<(), String> {
    let manifest_path = package.join("manifest.json");
    require_regular_file(&manifest_path, "exchange manifest")?;
    let manifest_bytes = fs::read(&manifest_path).map_err(super::display)?;
    let digest = super::hex(&Sha256::digest(&manifest_bytes));
    if expected_digest.is_some_and(|expected| expected != digest) {
        return Err("pending thread exchange manifest changed before coordination import".into());
    }
    let manifest: ExchangeManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|error| format!("invalid thread exchange manifest: {error}"))?;
    if let Some(records) = manifest.coordination_records.as_ref() {
        let control = super::workloom_control_root(root)?;
        import_coordination_records(&control, records, &format!("thread-exchange:{digest}"))?;
    }
    Ok(())
}

fn import_coordination_records(
    control_root: &Path,
    records: &[super::loom_coordination::CoordinationExportRecord],
    origin: &str,
) -> Result<(), String> {
    super::loom_coordination::validate_export_records(records)?;
    super::loom_coordination::import_records(control_root, records, origin)?;
    Ok(())
}

fn prepare(cwd: &Path, args: &[String]) -> Result<(), String> {
    let thread = args
        .first()
        .ok_or("thread exchange prepare requires a thread")?;
    super::validate_thread_name(thread)?;
    let mut destination = None;
    let mut json = false;
    let mut include_loom_coordination = false;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--to" => {
                if destination.is_some() {
                    return Err("thread exchange prepare accepts --to only once".into());
                }
                destination = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("thread exchange prepare --to requires a directory")?
                        .as_str(),
                );
                index += 2;
            }
            "--json" => {
                json = true;
                index += 1;
            }
            "--include-loom-coordination" => {
                if include_loom_coordination {
                    return Err(
                        "thread exchange prepare accepts --include-loom-coordination only once"
                            .into(),
                    );
                }
                include_loom_coordination = true;
                index += 1;
            }
            _ => {
                return Err(format!(
                    "unsupported thread exchange prepare argument '{}'",
                    args[index]
                ))
            }
        }
    }
    let destination = destination.ok_or("thread exchange prepare requires --to <directory>")?;
    let root = super::repo(cwd)?;
    super::recover_repo(&root)?;
    let _thread_lock = super::acquire_thread_lock(&root, thread)?;
    if !root.join("threads").join(thread).is_file() {
        return Err(format!("unknown thread '{thread}'"));
    }
    let tip = super::revision_for_thread(&root, thread)?;
    let required = required_swatches(&root, tip.as_deref())?;
    let revision_ids = reachable_revisions(&root, tip.as_deref())?;
    let (coordination_records, coordination_omitted_records) = if include_loom_coordination {
        let (records, omitted) = super::loom_coordination::export_inventory(
            &super::workloom_control_root(&root)?,
            Some(thread),
        )?;
        (Some(records), omitted)
    } else {
        let (records, omitted) = super::loom_coordination::export_inventory(
            &super::workloom_control_root(&root)?,
            Some(thread),
        )?;
        (None, omitted + records.len())
    };
    let report = prepare_package(
        &root,
        thread,
        tip,
        revision_ids,
        required,
        coordination_records,
        coordination_omitted_records,
        Path::new(destination),
    )?;
    print_report(&report, json, "Prepared");
    Ok(())
}

/// Export one pinned local thread without writing to stdout.
pub(super) fn export_local_thread(
    root: &Path,
    thread: &str,
    destination: &Path,
) -> Result<(), String> {
    super::validate_thread_name(thread)?;
    let _lock = super::acquire_thread_lock(root, thread)?;
    if !root.join("threads").join(thread).is_file() {
        return Err(format!("unknown thread '{thread}'"));
    }
    let tip = super::revision_for_thread(root, thread)?;
    let required = required_swatches(root, tip.as_deref())?;
    let revisions = reachable_revisions(root, tip.as_deref())?;
    prepare_package(root, thread, tip, revisions, required, None, 0, destination)?;
    Ok(())
}

pub(super) fn import_local_thread(root: &Path, package: &Path, target: &str) -> Result<(), String> {
    let cwd = root.parent().ok_or("invalid Workloom root")?;
    receive_package(cwd, package, Some(target.into()), Some(None), None, None)?;
    Ok(())
}

fn prepare_package(
    source_root: &Path,
    source_thread: &str,
    tip: Option<String>,
    revision_ids: Vec<String>,
    required: BTreeMap<String, String>,
    coordination_records: Option<Vec<super::loom_coordination::CoordinationExportRecord>>,
    coordination_omitted_records: usize,
    destination: &Path,
) -> Result<ExchangeReport, String> {
    let destination = absolute_destination(destination)?;
    match fs::symlink_metadata(&destination) {
        Ok(_) => {
            return Err(format!(
                "thread exchange destination already exists: {}",
                destination.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(super::display(error)),
    }
    let parent = destination
        .parent()
        .ok_or("thread exchange destination has no parent directory")?;
    let nonce = super::temporary_file_nonce();
    let assembly_dir = parent.join(format!(
        ".patchwork-thread-exchange-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&assembly_dir).map_err(super::display)?;
    fs::create_dir(assembly_dir.join("swatches")).map_err(super::display)?;
    let result = (|| {
        let mut pack_id = None;
        if !required.is_empty() {
            let mut writer = super::swatches::Writer::new_prepared(&assembly_dir)?;
            for (id, kind) in &required {
                let bytes = super::get_swatch(source_root, id)?;
                super::verify_swatch(source_root, id, kind)?;
                writer.put_at(kind, id, &bytes)?;
            }
            let id = writer.finish_prepared()?;
            super::swatches::forget_swatch_map(&assembly_dir)?;
            let prepared = assembly_dir
                .join("swatches")
                .join(format!(".swatch-prepared-{id}.tmp"));
            let packed = assembly_dir.join("swatches").join(format!("{id}.pws"));
            fs::rename(prepared, packed).map_err(super::display)?;
            let map = assembly_dir.join("swatches/swatch-map.sqlite");
            if map.exists() {
                fs::remove_file(map).map_err(super::display)?;
            }
            let locks = assembly_dir.join("locks");
            if locks.exists() {
                fs::remove_dir_all(locks).map_err(super::display)?;
            }
            pack_id = Some(id);
        }
        let protocol_version = if coordination_records.is_some() || coordination_omitted_records > 0
        {
            EXCHANGE_COORDINATION_PROTOCOL_VERSION
        } else {
            EXCHANGE_PROTOCOL_VERSION
        };
        let manifest = ExchangeManifest {
            schema_version: EXCHANGE_SCHEMA_VERSION,
            protocol_version,
            source_thread: source_thread.into(),
            tip,
            revision_ids,
            swatches: required
                .iter()
                .map(|(id, kind)| ExchangeSwatch {
                    id: id.clone(),
                    kind: kind.clone(),
                })
                .collect(),
            swatch_pack_id: pack_id,
            transfer_swatches: None,
            coordination_records,
            coordination_omitted_records,
        };
        super::atomic_write(
            &assembly_dir.join("manifest.json"),
            &serde_json::to_vec(&manifest).map_err(super::display)?,
        )?;
        super::sync_directory(&assembly_dir.join("swatches"))?;
        let report = verify_package(&assembly_dir)?;
        fs::rename(&assembly_dir, &destination).map_err(super::display)?;
        super::sync_directory(parent)?;
        Ok(report)
    })();
    if result.is_err() && assembly_dir.exists() {
        let _ = fs::remove_dir_all(&assembly_dir);
    }
    result
}

fn prepare_transfer_package(
    source_root: &Path,
    source_thread: &str,
    tip: Option<String>,
    revision_ids: Vec<String>,
    plan: ExchangeTransferPlan,
    coordination_records: Option<Vec<super::loom_coordination::CoordinationExportRecord>>,
    coordination_omitted_records: usize,
    destination: &Path,
) -> Result<ExchangeReport, String> {
    let ExchangeTransferPlan {
        required,
        transfer,
        general_wants_haves,
    } = plan;
    for (id, kind) in &transfer {
        if required.get(id) != Some(kind) {
            return Err(format!(
                "incremental thread exchange selected an unrelated swatch: {id}"
            ));
        }
    }
    let is_delta = transfer != required;
    let protocol_version = if coordination_records.is_some() || coordination_omitted_records > 0 {
        EXCHANGE_COORDINATION_PROTOCOL_VERSION
    } else if general_wants_haves {
        EXCHANGE_WANTS_HAVES_PROTOCOL_VERSION
    } else if is_delta {
        EXCHANGE_DELTA_PROTOCOL_VERSION
    } else {
        EXCHANGE_PROTOCOL_VERSION
    };
    let destination = absolute_destination(destination)?;
    match fs::symlink_metadata(&destination) {
        Ok(_) => {
            return Err(format!(
                "thread exchange destination already exists: {}",
                destination.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(super::display(error)),
    }
    let parent = destination
        .parent()
        .ok_or("thread exchange destination has no parent directory")?;
    let nonce = super::temporary_file_nonce();
    let assembly_dir = parent.join(format!(
        ".patchwork-thread-exchange-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&assembly_dir).map_err(super::display)?;
    fs::create_dir(assembly_dir.join("swatches")).map_err(super::display)?;
    let result = (|| {
        let pack_id = if transfer.is_empty() {
            None
        } else {
            let mut writer = super::swatches::Writer::new_prepared(&assembly_dir)?;
            for (id, kind) in &transfer {
                let bytes = super::get_swatch(source_root, id)?;
                super::verify_swatch(source_root, id, kind)?;
                writer.put_at(kind, id, &bytes)?;
            }
            let id = writer.finish_prepared()?;
            super::swatches::forget_swatch_map(&assembly_dir)?;
            let prepared = assembly_dir
                .join("swatches")
                .join(format!(".swatch-prepared-{id}.tmp"));
            let packed = assembly_dir.join("swatches").join(format!("{id}.pws"));
            fs::rename(prepared, packed).map_err(super::display)?;
            let map = assembly_dir.join("swatches/swatch-map.sqlite");
            if map.exists() {
                fs::remove_file(map).map_err(super::display)?;
            }
            let locks = assembly_dir.join("locks");
            if locks.exists() {
                fs::remove_dir_all(locks).map_err(super::display)?;
            }
            Some(id)
        };
        let manifest = ExchangeManifest {
            schema_version: EXCHANGE_SCHEMA_VERSION,
            protocol_version,
            source_thread: source_thread.into(),
            tip,
            revision_ids,
            swatches: required
                .iter()
                .map(|(id, kind)| ExchangeSwatch {
                    id: id.clone(),
                    kind: kind.clone(),
                })
                .collect(),
            swatch_pack_id: pack_id.clone(),
            transfer_swatches: (is_delta || general_wants_haves).then(|| {
                transfer
                    .iter()
                    .map(|(id, kind)| ExchangeSwatch {
                        id: id.clone(),
                        kind: kind.clone(),
                    })
                    .collect()
            }),
            coordination_records,
            coordination_omitted_records,
        };
        super::atomic_write(
            &assembly_dir.join("manifest.json"),
            &serde_json::to_vec(&manifest).map_err(super::display)?,
        )?;
        super::sync_directory(&assembly_dir.join("swatches"))?;
        fs::rename(&assembly_dir, &destination).map_err(super::display)?;
        super::sync_directory(parent)?;
        Ok(ExchangeReport {
            schema_version: EXCHANGE_SCHEMA_VERSION,
            protocol_version: manifest.protocol_version,
            source_thread: source_thread.into(),
            tip: manifest.tip,
            revisions: manifest.revision_ids.len(),
            swatches: manifest.swatches.len(),
            swatch_pack_id: pack_id,
            coordination_records: manifest.coordination_records.as_ref().map_or(0, Vec::len),
            coordination_omitted_records: manifest.coordination_omitted_records,
            verified: true,
        })
    })();
    if result.is_err() && assembly_dir.exists() {
        let _ = fs::remove_dir_all(&assembly_dir);
    }
    result
}

fn expand_incremental_package(
    base_root: &Path,
    package_path: &Path,
    base_tip: Option<&str>,
) -> Result<Option<TemporaryExchangePackage>, String> {
    let manifest_path = package_path.join("manifest.json");
    let manifest_bytes = fs::read(&manifest_path)
        .map_err(|error| format!("invalid thread exchange manifest: {error}"))?;
    let manifest: ExchangeManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|error| format!("invalid thread exchange manifest: {error}"))?;
    let Some(transfer_swatches) = manifest.transfer_swatches.as_ref() else {
        return Ok(None);
    };
    if !matches!(
        manifest.protocol_version,
        EXCHANGE_DELTA_PROTOCOL_VERSION
            | EXCHANGE_WANTS_HAVES_PROTOCOL_VERSION
            | EXCHANGE_COORDINATION_PROTOCOL_VERSION
    ) {
        return Err("incremental thread exchange uses an unsupported manifest version".into());
    }
    validate_sorted_ids(&manifest.revision_ids, "revision")?;
    validate_sorted_swatches(&manifest.swatches)?;
    validate_sorted_swatches(transfer_swatches)?;
    if manifest
        .tip
        .as_ref()
        .is_some_and(|tip| manifest.revision_ids.binary_search(tip).is_err())
    {
        return Err("thread exchange tip is absent from its revision list".into());
    }
    let full = manifest
        .swatches
        .iter()
        .map(|swatch| (swatch.id.clone(), swatch.kind.clone()))
        .collect::<BTreeMap<_, _>>();
    let transfer = transfer_swatches
        .iter()
        .map(|swatch| (swatch.id.clone(), swatch.kind.clone()))
        .collect::<BTreeMap<_, _>>();
    if transfer.iter().any(|(id, kind)| full.get(id) != Some(kind)) {
        return Err("incremental thread exchange contains an unrelated swatch".into());
    }
    let pack_entries = if let Some(pack_id) = manifest.swatch_pack_id.as_deref() {
        validate_id(pack_id, "swatch pack")?;
        let pack = package_path.join("swatches").join(format!("{pack_id}.pws"));
        require_regular_file(&pack, "swatch pack")?;
        super::swatches::inspect_pack(&pack, pack_id)?
    } else {
        Vec::new()
    };
    let expected_transfer = transfer
        .iter()
        .map(|(id, kind)| (id.clone(), kind.clone()))
        .collect::<Vec<_>>();
    if pack_entries != expected_transfer {
        return Err("incremental thread exchange pack entries do not match its manifest".into());
    }
    if transfer.is_empty() != manifest.swatch_pack_id.is_none() {
        return Err("incremental thread exchange pack is missing or unexpected".into());
    }
    let local_inventory = if matches!(
        manifest.protocol_version,
        EXCHANGE_WANTS_HAVES_PROTOCOL_VERSION | EXCHANGE_COORDINATION_PROTOCOL_VERSION
    ) {
        Some(repository_inventory(base_root, None)?)
    } else {
        None
    };
    let base_required = if manifest.protocol_version == EXCHANGE_DELTA_PROTOCOL_VERSION
        && transfer != full
    {
        let base_tip = base_tip.ok_or(
            "incremental thread exchange package requires the expected local base revision",
        )?;
        if manifest
            .revision_ids
            .binary_search(&base_tip.to_owned())
            .is_err()
        {
            return Err(format!(
                "incremental thread exchange base revision {base_tip} is not in the incoming history"
            ));
        }
        required_swatches(base_root, Some(base_tip))?
    } else {
        BTreeMap::new()
    };
    for (id, kind) in &full {
        let (source, expected_kind) = if let Some(kind) = transfer.get(id) {
            (package_path, kind)
        } else if matches!(
            manifest.protocol_version,
            EXCHANGE_WANTS_HAVES_PROTOCOL_VERSION | EXCHANGE_COORDINATION_PROTOCOL_VERSION
        ) {
            let local_kind = local_inventory
                .as_ref()
                .and_then(|inventory| inventory.swatches.get(id))
                .ok_or_else(|| format!("wants/haves exchange is missing local swatch {id}"))?;
            (base_root, local_kind)
        } else {
            (
                base_root,
                base_required.get(id).ok_or_else(|| {
                    format!("incremental thread exchange is missing base swatch {id}")
                })?,
            )
        };
        if expected_kind != kind {
            return Err(format!(
                "incremental thread exchange swatch kind mismatch: {id}"
            ));
        }
        if kind == "pattern" {
            verify_pattern_swatch_content(source, id)?;
        } else {
            super::verify_swatch(source, id, kind).map_err(|error| {
                format!("incremental exchange could not verify {kind} swatch {id}: {error}")
            })?;
        }
    }

    let temporary = TemporaryExchangePackage::create()?;
    let expanded = temporary.0.join("package");
    fs::create_dir(&expanded).map_err(super::display)?;
    fs::create_dir(expanded.join("swatches")).map_err(super::display)?;
    let pack_id = if full.is_empty() {
        None
    } else {
        let mut writer = super::swatches::Writer::new_prepared(&expanded)?;
        for (id, kind) in &full {
            let source = if transfer.contains_key(id) {
                package_path
            } else {
                base_root
            };
            writer.put_at(kind, id, &super::get_swatch(source, id)?)?;
        }
        let id = writer.finish_prepared()?;
        super::swatches::forget_swatch_map(&expanded)?;
        let prepared = expanded
            .join("swatches")
            .join(format!(".swatch-prepared-{id}.tmp"));
        fs::rename(
            prepared,
            expanded.join("swatches").join(format!("{id}.pws")),
        )
        .map_err(super::display)?;
        let map = expanded.join("swatches/swatch-map.sqlite");
        if map.exists() {
            fs::remove_file(map).map_err(super::display)?;
        }
        let locks = expanded.join("locks");
        if locks.exists() {
            fs::remove_dir_all(locks).map_err(super::display)?;
        }
        Some(id)
    };
    let complete_manifest = ExchangeManifest {
        protocol_version: if manifest.coordination_records.is_some()
            || manifest.coordination_omitted_records > 0
        {
            EXCHANGE_COORDINATION_PROTOCOL_VERSION
        } else {
            EXCHANGE_PROTOCOL_VERSION
        },
        swatch_pack_id: pack_id,
        transfer_swatches: None,
        ..manifest
    };
    super::atomic_write(
        &expanded.join("manifest.json"),
        &serde_json::to_vec(&complete_manifest).map_err(super::display)?,
    )?;
    verify_package(&expanded)?;
    Ok(Some(temporary))
}

fn verify_pattern_swatch_content(root: &Path, id: &str) -> Result<(), String> {
    let bytes = super::get_swatch(root, id)?;
    if super::swatch_id("pattern", &bytes) != id {
        return Err(format!("pattern hash mismatch: {id}"));
    }
    super::decode_pattern_swatch(&bytes)?;
    Ok(())
}

fn verify_command(args: &[String]) -> Result<(), String> {
    let mut directory = None;
    let mut json = false;
    for argument in args {
        if argument == "--json" {
            json = true;
        } else if directory.replace(argument.as_str()).is_some() {
            return Err("thread exchange verify accepts one package directory".into());
        }
    }
    let directory = directory.ok_or("thread exchange verify requires a package directory")?;
    let package = absolute_destination(Path::new(directory))?;
    let report = verify_package(&package)?;
    print_report(&report, json, "Verified");
    Ok(())
}

#[derive(Debug, Deserialize, Serialize)]
struct ExchangeReport {
    schema_version: u32,
    protocol_version: u32,
    source_thread: String,
    tip: Option<String>,
    revisions: usize,
    swatches: usize,
    swatch_pack_id: Option<String>,
    #[serde(default)]
    coordination_records: usize,
    #[serde(default)]
    coordination_omitted_records: usize,
    verified: bool,
}

fn print_report(report: &ExchangeReport, json: bool, verb: &str) {
    if json {
        println!("{}", serde_json::to_string(report).unwrap_or_default());
    } else {
        println!(
            "{verb} thread exchange for '{}' ({} revisions, {} swatches, {} coordination records included, {} omitted){}",
            report.source_thread,
            report.revisions,
            report.swatches,
            report.coordination_records,
            report.coordination_omitted_records,
            report
                .tip
                .as_deref()
                .map(|tip| format!(" at {tip}"))
                .unwrap_or_default()
        );
    }
}

fn verify_package(directory: &Path) -> Result<ExchangeReport, String> {
    let directory_metadata = fs::symlink_metadata(directory)
        .map_err(|error| format!("invalid thread exchange directory: {error}"))?;
    if !directory_metadata.file_type().is_dir() {
        return Err("thread exchange package must be a real directory".into());
    }
    require_regular_file(&directory.join("manifest.json"), "exchange manifest")?;
    let manifest_path = directory.join("manifest.json");
    let metadata = fs::metadata(&manifest_path).map_err(super::display)?;
    if metadata.len() > MANIFEST_LIMIT {
        return Err("thread exchange manifest exceeds the 16 MiB limit".into());
    }
    let manifest: ExchangeManifest =
        serde_json::from_slice(&fs::read(&manifest_path).map_err(super::display)?)
            .map_err(|error| format!("invalid thread exchange manifest: {error}"))?;
    if manifest.schema_version != EXCHANGE_SCHEMA_VERSION
        || !matches!(
            manifest.protocol_version,
            EXCHANGE_PROTOCOL_VERSION
                | EXCHANGE_DELTA_PROTOCOL_VERSION
                | EXCHANGE_WANTS_HAVES_PROTOCOL_VERSION
                | EXCHANGE_COORDINATION_PROTOCOL_VERSION
        )
    {
        return Err(format!(
            "unsupported thread exchange schema/protocol {}/{}",
            manifest.schema_version, manifest.protocol_version
        ));
    }
    if (manifest.protocol_version == EXCHANGE_COORDINATION_PROTOCOL_VERSION
        && manifest.coordination_records.is_none()
        && manifest.coordination_omitted_records == 0)
        || (manifest.protocol_version != EXCHANGE_COORDINATION_PROTOCOL_VERSION
            && (manifest.coordination_records.is_some()
                || manifest.coordination_omitted_records != 0))
    {
        return Err(
            "thread exchange coordination segment does not match its protocol version".into(),
        );
    }
    if let Some(records) = manifest.coordination_records.as_ref() {
        super::loom_coordination::validate_export_records_for_thread(
            records,
            &manifest.source_thread,
        )?;
    }
    super::validate_thread_name(&manifest.source_thread)?;
    validate_sorted_ids(&manifest.revision_ids, "revision")?;
    validate_sorted_swatches(&manifest.swatches)?;
    if manifest.tip.is_none()
        && (!manifest.revision_ids.is_empty() || !manifest.swatches.is_empty())
    {
        return Err("empty thread exchange cannot contain revisions or swatches".into());
    }
    if manifest
        .tip
        .as_ref()
        .is_some_and(|tip| manifest.revision_ids.binary_search(tip).is_err())
    {
        return Err("thread exchange tip is absent from its revision list".into());
    }

    let transfer_swatches = manifest
        .transfer_swatches
        .as_ref()
        .unwrap_or(&manifest.swatches);
    validate_sorted_swatches(transfer_swatches)?;
    if transfer_swatches != &manifest.swatches {
        return Err(
            "incremental thread exchange package requires its declared base repository".into(),
        );
    }
    if let Some(pack_id) = &manifest.swatch_pack_id {
        validate_id(pack_id, "swatch pack")?;
        let pack_path = directory.join("swatches").join(format!("{pack_id}.pws"));
        require_regular_file(&pack_path, "swatch pack")?;
        let pack_entries = super::swatches::inspect_pack(&pack_path, pack_id)?;
        let expected_transfer = transfer_swatches
            .iter()
            .map(|swatch| (swatch.id.clone(), swatch.kind.clone()))
            .collect::<Vec<_>>();
        if pack_entries != expected_transfer {
            return Err("thread exchange pack entries do not match its manifest".into());
        }
        verify_reachable_graph(directory, pack_id, &manifest)?;
    } else if !transfer_swatches.is_empty() || !manifest.revision_ids.is_empty() {
        return Err("thread exchange is missing its swatch pack".into());
    }
    Ok(ExchangeReport {
        schema_version: manifest.schema_version,
        protocol_version: manifest.protocol_version,
        source_thread: manifest.source_thread,
        tip: manifest.tip,
        revisions: manifest.revision_ids.len(),
        swatches: manifest.swatches.len(),
        swatch_pack_id: manifest.swatch_pack_id,
        coordination_records: manifest.coordination_records.as_ref().map_or(0, Vec::len),
        coordination_omitted_records: manifest.coordination_omitted_records,
        verified: true,
    })
}

fn verify_reachable_graph(
    package: &Path,
    pack_id: &str,
    manifest: &ExchangeManifest,
) -> Result<(), String> {
    let store = TemporaryStore::create()?;
    let prepared_pack = store
        .0
        .join("swatches")
        .join(format!(".swatch-prepared-{pack_id}.tmp"));
    fs::copy(
        package.join("swatches").join(format!("{pack_id}.pws")),
        &prepared_pack,
    )
    .map_err(super::display)?;
    super::swatches::publish_prepared_pack(&store.0, pack_id)?;
    let actual = required_swatches(&store.0, manifest.tip.as_deref())?;
    let expected = manifest
        .swatches
        .iter()
        .map(|swatch| (swatch.id.clone(), swatch.kind.clone()))
        .collect::<BTreeMap<_, _>>();
    if actual != expected {
        return Err(
            "thread exchange does not contain exactly the swatches reachable from its tip".into(),
        );
    }
    let revisions = reachable_revisions(&store.0, manifest.tip.as_deref())?;
    if revisions != manifest.revision_ids {
        return Err("thread exchange revision list does not match the reachable history".into());
    }
    Ok(())
}

fn verify_receiving_reachable_graph(
    receiving_pack: &Path,
    pack_id: &str,
    tip: Option<&str>,
) -> Result<(), String> {
    let store = TemporaryStore::create()?;
    let temporary_pack = store
        .0
        .join("swatches")
        .join(format!(".swatch-prepared-{pack_id}.tmp"));
    fs::copy(receiving_pack, &temporary_pack).map_err(super::display)?;
    super::swatches::publish_prepared_pack(&store.0, pack_id)?;
    let actual = required_swatches(&store.0, tip)?;
    let expected = super::swatches::inspect_pack(receiving_pack, pack_id)?
        .into_iter()
        .collect::<BTreeMap<_, _>>();
    if actual != expected {
        return Err(
            "thread exchange does not contain exactly the swatches reachable from its tip".into(),
        );
    }
    let expected_revisions = expected
        .iter()
        .filter_map(|(id, kind)| (kind == "revision").then_some(id.clone()))
        .collect::<Vec<_>>();
    if reachable_revisions(&store.0, tip)? != expected_revisions {
        return Err("thread exchange revision list does not match the reachable history".into());
    }
    Ok(())
}

fn required_swatches(root: &Path, tip: Option<&str>) -> Result<BTreeMap<String, String>, String> {
    let mut required = BTreeMap::new();
    let Some(tip) = tip else {
        return Ok(required);
    };
    let mut pending = vec![tip.to_owned()];
    let mut visited = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        let (revision, pattern) = super::revision_and_pattern(root, &id)?;
        insert_kind(&mut required, &id, "revision")?;
        insert_kind(&mut required, &revision.pattern_id, "pattern")?;
        for entry in pattern.values() {
            insert_kind(&mut required, &entry.file_id, &entry.kind)?;
        }
        pending.extend(revision.parents);
    }
    Ok(required)
}

fn reachable_revisions(root: &Path, tip: Option<&str>) -> Result<Vec<String>, String> {
    let Some(tip) = tip else {
        return Ok(Vec::new());
    };
    let mut pending = vec![tip.to_owned()];
    let mut visited = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        let (revision, _) = super::revision_and_pattern(root, &id)?;
        pending.extend(revision.parents);
    }
    Ok(visited.into_iter().collect())
}

pub(super) fn reachable_revision_ids(
    root: &Path,
    tip: Option<&str>,
) -> Result<BTreeSet<String>, String> {
    Ok(reachable_revisions(root, tip)?.into_iter().collect())
}

fn insert_kind(
    swatches: &mut BTreeMap<String, String>,
    id: &str,
    kind: &str,
) -> Result<(), String> {
    validate_id(id, "swatch")?;
    if let Some(previous) = swatches.insert(id.to_owned(), kind.to_owned()) {
        if previous != kind {
            return Err(format!(
                "swatch {id} is referenced as both {previous} and {kind}"
            ));
        }
    }
    Ok(())
}

fn validate_sorted_ids(ids: &[String], label: &str) -> Result<(), String> {
    for id in ids {
        validate_id(id, label)?;
    }
    if ids.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(format!(
            "thread exchange {label} IDs must be unique and sorted"
        ));
    }
    Ok(())
}

fn validate_sorted_swatches(swatches: &[ExchangeSwatch]) -> Result<(), String> {
    let mut previous: Option<&str> = None;
    for swatch in swatches {
        validate_id(&swatch.id, "swatch")?;
        if !matches!(
            swatch.kind.as_str(),
            "file" | "symlink" | "pattern" | "revision" | "fragment" | "file-fragment-list-v1"
        ) {
            return Err(format!(
                "unsupported thread exchange swatch kind '{}'",
                swatch.kind
            ));
        }
        if previous.is_some_and(|id| id >= swatch.id.as_str()) {
            return Err("thread exchange swatches must be unique and sorted".into());
        }
        previous = Some(&swatch.id);
    }
    Ok(())
}

fn validate_id(id: &str, label: &str) -> Result<(), String> {
    if id.len() != 64
        || !id.bytes().all(|byte| byte.is_ascii_hexdigit())
        || id.bytes().any(|byte| byte.is_ascii_uppercase())
    {
        return Err(format!("invalid {label} ID in thread exchange"));
    }
    Ok(())
}

fn require_regular_file(path: &Path, label: &str) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("missing thread exchange {label}: {error}"))?;
    if !metadata.file_type().is_file() {
        return Err(format!("thread exchange {label} must be a regular file"));
    }
    Ok(())
}

fn absolute_destination(path: &Path) -> Result<PathBuf, String> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir().map_err(super::display)?.join(path)
    };
    let name = absolute
        .file_name()
        .ok_or("thread exchange path must name a directory")?;
    let parent = absolute
        .parent()
        .ok_or("thread exchange path has no parent directory")?;
    Ok(fs::canonicalize(parent).map_err(super::display)?.join(name))
}

struct TemporaryStore(PathBuf);

impl TemporaryStore {
    fn create() -> Result<Self, String> {
        let path = env::temp_dir().join(format!(
            "patchwork-exchange-verify-{}-{}",
            std::process::id(),
            super::temporary_file_nonce()
        ));
        fs::create_dir_all(path.join("swatches")).map_err(super::display)?;
        Ok(Self(path))
    }
}

impl Drop for TemporaryStore {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        required_swatches, validate_sorted_ids, validate_sorted_swatches, verify_package,
        ExchangeManifest, ExchangeSwatch, EXCHANGE_COORDINATION_PROTOCOL_VERSION,
        EXCHANGE_SCHEMA_VERSION,
    };

    #[test]
    fn exchange_id_lists_require_canonical_sorted_unique_ids() {
        let first = "0".repeat(64);
        let second = "1".repeat(64);
        assert!(validate_sorted_ids(&[first.clone(), second.clone()], "revision").is_ok());
        assert!(validate_sorted_ids(&[second.clone(), first.clone()], "revision").is_err());
        assert!(validate_sorted_ids(&[first.clone(), first], "revision").is_err());
    }

    #[test]
    fn exchange_swatch_names_are_native_and_canonical() {
        let swatches = vec![ExchangeSwatch {
            id: "a".repeat(64),
            kind: "file".into(),
        }];
        assert!(validate_sorted_swatches(&swatches).is_ok());
        let mut invalid = swatches;
        invalid[0].kind = "blob".into();
        assert!(validate_sorted_swatches(&invalid).is_err());
    }

    #[test]
    fn empty_thread_has_no_exchange_swatches() {
        let temporary = tempfile::tempdir().unwrap();
        assert!(required_swatches(temporary.path(), None)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn omission_metadata_requires_the_coordination_manifest_version() {
        let temporary = tempfile::tempdir().unwrap();
        let package = temporary.path().join("package");
        std::fs::create_dir(&package).unwrap();
        std::fs::create_dir(package.join("swatches")).unwrap();
        let manifest = ExchangeManifest {
            schema_version: EXCHANGE_SCHEMA_VERSION,
            protocol_version: EXCHANGE_COORDINATION_PROTOCOL_VERSION,
            source_thread: "weft".into(),
            tip: None,
            revision_ids: Vec::new(),
            swatches: Vec::new(),
            swatch_pack_id: None,
            transfer_swatches: None,
            coordination_records: None,
            coordination_omitted_records: 3,
        };
        std::fs::write(
            package.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let report = verify_package(&package).unwrap();
        assert_eq!(report.coordination_records, 0);
        assert_eq!(report.coordination_omitted_records, 3);

        let mut invalid = manifest;
        invalid.protocol_version = 3;
        std::fs::write(
            package.join("manifest.json"),
            serde_json::to_vec(&invalid).unwrap(),
        )
        .unwrap();
        assert!(verify_package(&package)
            .unwrap_err()
            .contains("coordination segment does not match"));
    }
}
