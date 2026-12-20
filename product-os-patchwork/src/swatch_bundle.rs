use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const SWATCH_BUNDLE_FILE: &str = "patchwork-swatch-bundle.json";
const LEGACY_BUNDLE_FILE: &str = "patchwork-bundle.json";
const SHARED_LOOM_DIRS: [&str; 15] = [
    "swatches",
    "threads",
    "locks",
    "seams",
    "operations", // legacy swatch bundles may contain the former shared collection
    "loom-marks",
    "worklooms",
    "trial-looms",
    "stitch-checks",
    "stitch-runs",
    "loom-policy",
    "weave-workflows",
    "weave-runs",
    "weave-stitches",
    "loom-coordination",
];
const LEGACY_SHARED_LOOM_DIRS: [&str; 3] = ["checks", "check-runs", "local-policy"];

#[derive(Clone, Serialize, Deserialize)]
struct SwatchBundleEntry {
    path: String,
    kind: String,
    size: u64,
    sha256: String,
    executable: bool,
}

struct SwatchBundleInventoryEntry {
    path: String,
    is_file: bool,
    is_symlink: bool,
    executable: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct SwatchBundleWorkloom {
    id: String,
    name: String,
    state: String,
}

#[derive(Serialize, Deserialize)]
struct SwatchBundleManifest {
    #[serde(alias = "bundle_version")]
    swatch_bundle_version: u32,
    repository_format: u32,
    created_at: u64,
    #[serde(alias = "check_evidence_included")]
    stitch_evidence_included: bool,
    #[serde(default)]
    loom_coordination_included: bool,
    #[serde(default)]
    loom_coordination_thread: Option<String>,
    #[serde(default)]
    loom_coordination_omitted_records: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    loom_coordination_records: Option<Vec<super::loom_coordination::CoordinationExportRecord>>,
    worklooms: Vec<SwatchBundleWorkloom>,
    entries: Vec<SwatchBundleEntry>,
}

pub(super) fn command(cwd: &Path, args: &[String]) -> Result<(), String> {
    let action = args
        .first()
        .map(String::as_str)
        .ok_or("swatch bundle requires create, verify, or restore")?;
    match action {
        "create" => {
            let destination = args
                .get(1)
                .ok_or("swatch bundle create requires a swatch bundle directory")?;
            validate_create_flags(&args[2..])?;
            let include_coordination = args.iter().any(|arg| arg == "--include-loom-coordination");
            let coordination_thread = args
                .windows(2)
                .find(|pair| pair[0] == "--thread")
                .map(|pair| pair[1].clone());
            if coordination_thread.is_some() && !include_coordination {
                return Err("swatch bundle --thread requires --include-loom-coordination".into());
            }
            create(
                cwd,
                Path::new(destination),
                args.iter().any(|arg| arg == "--include-stitch-checks"),
                include_coordination,
                coordination_thread.as_deref(),
                args.iter().any(|arg| arg == "--preview"),
                args.iter().any(|arg| arg == "--json"),
            )
        }
        "verify" => {
            let swatch_bundle = args
                .get(1)
                .ok_or("swatch bundle verify requires a swatch bundle directory")?;
            validate_flags(&args[2..], &["--json"])?;
            let manifest = verify(Path::new(swatch_bundle))?;
            print_result(
                args.iter().any(|arg| arg == "--json"),
                serde_json::json!({
                    "schema_version": 1,
                    "verified": true,
                    "swatch_bundle_version": manifest.swatch_bundle_version,
                    "repository_format": manifest.repository_format,
                    "files": manifest.entries.len(),
                    "worklooms": manifest.worklooms.len(),
                    "stitch_evidence_included": manifest.stitch_evidence_included,
                    "loom_coordination_included": manifest.loom_coordination_included,
                    "loom_coordination_thread": manifest.loom_coordination_thread,
                    "loom_coordination_records": manifest.loom_coordination_records.as_ref().map_or(0, Vec::len),
                    "loom_coordination_omitted_records": manifest.loom_coordination_omitted_records,
                }),
                format!(
                    "Verified Patchwork swatch bundle: {} files, {} Worklooms",
                    manifest.entries.len(),
                    manifest.worklooms.len()
                ),
            );
            Ok(())
        }
        "restore" => {
            let swatch_bundle = args
                .get(1)
                .ok_or("swatch bundle restore requires a swatch bundle directory")?;
            validate_restore_flags(&args[2..])?;
            let destination = args
                .windows(2)
                .find(|pair| pair[0] == "--to")
                .map(|pair| pair[1].as_str())
                .ok_or("swatch bundle restore requires --to <new-destination-directory>")?;
            restore(
                Path::new(swatch_bundle),
                Path::new(destination),
                args.iter().any(|arg| arg == "--json"),
            )
        }
        other => Err(format!("unknown swatch bundle action '{other}'")),
    }
}

fn validate_flags(flags: &[String], allowed: &[&str]) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for flag in flags {
        if !allowed.contains(&flag.as_str()) {
            return Err(format!("unsupported swatch bundle option '{flag}'"));
        }
        if !seen.insert(flag.as_str()) {
            return Err(format!(
                "swatch bundle option '{flag}' was provided more than once"
            ));
        }
    }
    Ok(())
}

fn validate_create_flags(flags: &[String]) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    let mut index = 0;
    while index < flags.len() {
        match flags[index].as_str() {
            "--include-stitch-checks" | "--include-loom-coordination" | "--preview" | "--json" => {
                if !seen.insert(flags[index].as_str()) {
                    return Err(format!(
                        "swatch bundle option '{}' was provided more than once",
                        flags[index]
                    ));
                }
                index += 1;
            }
            "--thread" => {
                if !seen.insert("--thread") {
                    return Err(
                        "swatch bundle option '--thread' was provided more than once".into(),
                    );
                }
                let value = flags
                    .get(index + 1)
                    .filter(|value| !value.starts_with("--"))
                    .ok_or("swatch bundle --thread requires a thread name")?;
                if value.is_empty() {
                    return Err("swatch bundle --thread requires a thread name".into());
                }
                index += 2;
            }
            other => return Err(format!("unsupported swatch bundle option '{other}'")),
        }
    }
    Ok(())
}

fn validate_restore_flags(flags: &[String]) -> Result<(), String> {
    let mut seen_to = false;
    let mut seen_json = false;
    let mut index = 0;
    while index < flags.len() {
        match flags[index].as_str() {
            "--to" => {
                if seen_to || index + 1 == flags.len() || flags[index + 1].starts_with("--") {
                    return Err(
                        "swatch bundle restore requires one --to <new-container> option".into(),
                    );
                }
                seen_to = true;
                index += 2;
            }
            "--json" => {
                if seen_json {
                    return Err("swatch bundle restore accepts --json only once".into());
                }
                seen_json = true;
                index += 1;
            }
            other => {
                return Err(format!(
                    "unsupported swatch bundle restore option '{other}'"
                ))
            }
        }
    }
    if !seen_to {
        return Err("swatch bundle restore requires --to <new-container>".into());
    }
    Ok(())
}

fn create(
    cwd: &Path,
    requested: &Path,
    include_stitch_checks: bool,
    include_loom_coordination: bool,
    requested_coordination_thread: Option<&str>,
    preview: bool,
    json: bool,
) -> Result<(), String> {
    let selected = super::repo(cwd)?;
    let root = super::workloom_control_root(&selected)?;
    super::recover_repo(&root)?;
    super::verify_root(&root)?;
    let _swatch_bundle_lifecycle = super::acquire_thread_lock(&root, "swatch-bundle-lifecycle")?;
    super::stitch_checks::recover_log_prune(&root)?;

    // Lock repository lifecycle changes, every Workloom, then each thread while taking
    // the snapshot. This uses the same lock order as normal Workloom mutations.
    let _trial_loom_lifecycle = super::acquire_thread_lock(&root, "trial-loom-lifecycle")?;
    let _workloom_lifecycle = super::acquire_thread_lock(&root, "workloom-lifecycle")?;
    if !super::pending_workloom_creates(&root)?.is_empty() {
        return Err("cannot create a swatch bundle while Workloom creation is in progress".into());
    }
    let mut records = read_workloom_records(&root)?;
    records.sort_by(|left, right| left.path.cmp(&right.path));
    let mut workloom_locks = Vec::new();
    let mut locked_paths = BTreeSet::new();
    let primary = root.parent().ok_or("invalid Patchwork repository path")?;
    let primary = fs::canonicalize(primary).map_err(super::display)?;
    locked_paths.insert(primary);
    for record in &records {
        if record.pruned {
            continue;
        }
        let path = if record.archived {
            record.archive_path.as_deref().ok_or_else(|| {
                format!("archived Workloom '{}' has no recovery path", record.name)
            })?
        } else {
            record.path.as_str()
        };
        let path = fs::canonicalize(path).map_err(|error| {
            format!(
                "cannot include Workloom in swatch bundle '{}': {}",
                record.name,
                super::display(error)
            )
        })?;
        locked_paths.insert(path);
    }
    for path in locked_paths {
        let workloom_root = super::repo(&path)?;
        workloom_locks.push(super::acquire_workloom_lock(&workloom_root)?);
    }
    let mut thread_names = Vec::new();
    for entry in fs::read_dir(root.join("threads")).map_err(super::display)? {
        let entry = entry.map_err(super::display)?;
        if entry.file_type().map_err(super::display)?.is_file() {
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "thread name is not UTF-8")?;
            super::validate_thread_name(&name)?;
            thread_names.push(name);
        }
    }
    thread_names.sort();
    let mut thread_locks = Vec::new();
    for thread in thread_names {
        thread_locks.push(super::acquire_thread_lock(&root, &thread)?);
    }
    super::verify_root(&root)?;

    let selected_coordination_thread = if include_loom_coordination {
        let thread = match requested_coordination_thread {
            Some(thread) => thread.to_owned(),
            None => super::active_thread(&selected)?,
        };
        super::validate_thread_name(&thread)?;
        if !root.join("threads").join(&thread).is_file() {
            return Err(format!(
                "cannot include loom coordination for unknown thread '{thread}'"
            ));
        }
        Some(thread)
    } else {
        None
    };
    let (exportable_coordination, mut omitted_coordination_records) =
        super::loom_coordination::export_inventory(&root, selected_coordination_thread.as_deref())?;
    let coordination_records = if include_loom_coordination {
        Some(exportable_coordination)
    } else {
        omitted_coordination_records += exportable_coordination.len();
        None
    };

    let project = root.parent().ok_or("invalid Patchwork repository path")?;
    let project = fs::canonicalize(project).map_err(super::display)?;
    let (destination_parent, destination) = canonical_destination(requested)?;
    if destination.starts_with(&project) || project.starts_with(&destination) {
        return Err("swatch bundle must be outside the source project directory".into());
    }
    if path_exists(&destination) {
        return Err(format!(
            "swatch bundle destination already exists: {}",
            destination.display()
        ));
    }
    if preview {
        let coordination_count = coordination_records.as_ref().map_or(0, Vec::len);
        print_result(
            json,
            serde_json::json!({
                "schema_version": 1,
                "preview": true,
                "would_create": true,
                "swatch_bundle": destination,
                "loom_coordination_included": include_loom_coordination,
                "loom_coordination_thread": selected_coordination_thread,
                "loom_coordination_records": coordination_count,
                "loom_coordination_omitted_records": omitted_coordination_records,
            }),
            format!(
                "Swatch bundle preview: {} coordination records included, {} omitted",
                coordination_count, omitted_coordination_records
            ),
        );
        return Ok(());
    }
    let source_id = super::swatch_id("swatch-bundle-source", project.to_string_lossy().as_bytes())
        [..16]
        .to_owned();
    let temp_prefix = format!(".patchwork-swatch-bundle-{source_id}-");
    cleanup_swatch_bundle_staging(&destination_parent, &temp_prefix)?;
    let temp = destination_parent.join(format!("{temp_prefix}{}.tmp", nonce("swatch-bundle")));
    fs::create_dir(&temp).map_err(super::display)?;
    super::crashpoint("swatch-bundle-create-staging-created");
    let result = (|| {
        fs::create_dir(temp.join("repository")).map_err(super::display)?;
        fs::create_dir(temp.join("worklooms")).map_err(super::display)?;
        let mut copy_jobs = Vec::new();
        collect_copy_jobs(
            &project,
            &project,
            &temp,
            "repository",
            &mut copy_jobs,
            CopyMode::Repository {
                include_stitch_checks,
            },
        )?;
        let mut worklooms = Vec::new();
        let mut workloom_sources = BTreeMap::new();
        for record in records.iter().filter(|record| !record.pruned) {
            let (state, source) = if record.archived {
                (
                    "archived",
                    record.archive_path.as_deref().ok_or_else(|| {
                        format!("archived Workloom '{}' has no recovery path", record.name)
                    })?,
                )
            } else {
                ("active", record.path.as_str())
            };
            let source = Path::new(source);
            if !source.join(".patchwork/workloom.json").is_file() {
                return Err(format!(
                    "Workloom '{}' is missing its local Patchwork metadata",
                    record.name
                ));
            }
            let swatch_bundle_prefix = format!("worklooms/{}", record.id);
            workloom_sources.insert(
                record.id.clone(),
                fs::canonicalize(source).map_err(super::display)?,
            );
            collect_copy_jobs(
                source,
                source,
                &temp,
                &swatch_bundle_prefix,
                &mut copy_jobs,
                CopyMode::Workloom,
            )?;
            worklooms.push(SwatchBundleWorkloom {
                id: record.id.clone(),
                name: record.name.clone(),
                state: state.into(),
            });
        }
        let mut entries = copy_swatch_bundle_jobs(&copy_jobs)?;
        super::crashpoint("swatch-bundle-create-snapshot-copied");
        entries.sort_by(|left, right| left.path.cmp(&right.path));
        let manifest = SwatchBundleManifest {
            swatch_bundle_version: 2,
            repository_format: super::FORMAT,
            created_at: super::unix_time()?,
            stitch_evidence_included: include_stitch_checks,
            loom_coordination_included: include_loom_coordination,
            loom_coordination_thread: selected_coordination_thread.clone(),
            loom_coordination_omitted_records: omitted_coordination_records,
            loom_coordination_records: coordination_records,
            worklooms,
            entries,
        };
        verify_source_snapshot(&project, &workloom_sources, &manifest.entries)?;
        let bytes = serde_json::to_vec_pretty(&manifest).map_err(super::display)?;
        super::atomic_write(&temp.join(SWATCH_BUNDLE_FILE), &bytes)?;
        super::crashpoint("swatch-bundle-create-manifest-written");
        verify(&temp)?;
        super::crashpoint("swatch-bundle-create-verified");
        filesystem_faultpoint("swatch-bundle-create-before-publish")?;
        fs::rename(&temp, &destination).map_err(super::display)?;
        super::crashpoint("swatch-bundle-create-published");
        if let Err(error) = filesystem_faultpoint("swatch-bundle-create-parent-sync")
            .and_then(|()| super::sync_directory(&destination_parent))
        {
            return Err(format!(
                "Patchwork swatch bundle was published and verified at {} but syncing its parent failed: {error}",
                destination.display()
            ));
        }
        print_result(
            json,
            serde_json::json!({
                "schema_version": 1,
                "created": true,
                "swatch_bundle": destination,
                "files": manifest.entries.len(),
                "worklooms": manifest.worklooms.len(),
                "stitch_evidence_included": include_stitch_checks,
                "loom_coordination_included": include_loom_coordination,
                "loom_coordination_thread": selected_coordination_thread,
                "loom_coordination_records": manifest.loom_coordination_records.as_ref().map_or(0, Vec::len),
                "loom_coordination_omitted_records": omitted_coordination_records,
            }),
            format!(
                "Created and verified Patchwork swatch bundle at {}",
                destination.display()
            ),
        );
        Ok(())
    })();
    drop(thread_locks);
    drop(workloom_locks);
    if result.is_err() {
        let _ = fs::remove_dir_all(&temp);
    }
    result
}

fn cleanup_swatch_bundle_staging(parent: &Path, prefix: &str) -> Result<(), String> {
    for entry in fs::read_dir(parent).map_err(super::display)? {
        let entry = entry.map_err(super::display)?;
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with(prefix) || !name.to_string_lossy().ends_with(".tmp")
        {
            continue;
        }
        let kind = entry.file_type().map_err(super::display)?;
        if kind.is_dir() {
            fs::remove_dir_all(entry.path()).map_err(super::display)?;
        }
    }
    Ok(())
}

fn verify(swatch_bundle: &Path) -> Result<SwatchBundleManifest, String> {
    let input_metadata = fs::symlink_metadata(swatch_bundle).map_err(super::display)?;
    if !input_metadata.is_dir() || input_metadata.file_type().is_symlink() {
        return Err("Patchwork swatch bundle must be a regular directory".into());
    }
    let swatch_bundle = fs::canonicalize(swatch_bundle).map_err(super::display)?;
    let swatch_bundle_metadata = fs::symlink_metadata(&swatch_bundle).map_err(super::display)?;
    if !swatch_bundle_metadata.is_dir() || swatch_bundle_metadata.file_type().is_symlink() {
        return Err("Patchwork swatch bundle must be a regular directory".into());
    }
    let current_manifest = swatch_bundle.join(SWATCH_BUNDLE_FILE);
    let legacy_manifest = swatch_bundle.join(LEGACY_BUNDLE_FILE);
    let current_exists = path_exists(&current_manifest);
    let legacy_exists = path_exists(&legacy_manifest);
    if current_exists && legacy_exists {
        return Err("Patchwork swatch bundle contains both current and legacy manifests".into());
    }
    let manifest_path = if current_exists {
        current_manifest
    } else {
        legacy_manifest
    };
    if !fs::symlink_metadata(&manifest_path)
        .map_err(super::display)?
        .is_file()
    {
        return Err("Patchwork swatch bundle manifest must be a regular file".into());
    }
    let manifest: SwatchBundleManifest =
        serde_json::from_slice(&fs::read(&manifest_path).map_err(super::display)?)
            .map_err(|error| format!("invalid Patchwork swatch bundle manifest: {error}"))?;
    if !matches!(manifest.swatch_bundle_version, 1 | 2) {
        return Err(format!(
            "unsupported Patchwork swatch bundle version {}",
            manifest.swatch_bundle_version
        ));
    }
    if manifest.repository_format != super::FORMAT {
        return Err(format!(
            "swatch bundle contains repository format {}; this build supports {}",
            manifest.repository_format,
            super::FORMAT
        ));
    }
    validate_manifest(&manifest)?;
    let mut sorted_entries: Vec<&SwatchBundleEntry> = manifest.entries.iter().collect();
    sorted_entries.sort_unstable_by_key(|entry| entry.path.as_str());
    let expected: Vec<&str> = sorted_entries
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    let mut actual = inventory_entries(&swatch_bundle)?;
    actual.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    if !expected
        .iter()
        .copied()
        .eq(actual.iter().map(|entry| entry.path.as_str()))
    {
        let (missing, extra) = inventory_difference(&expected, &actual);
        return Err(format!(
            "Patchwork swatch bundle inventory mismatch (expected {} paths, found {}; missing: {}; extra: {})",
            expected.len(),
            actual.len(),
            missing,
            extra
        ));
    }
    let checksum_jobs: Vec<_> = sorted_entries.iter().zip(&actual).collect();
    run_swatch_bundle_workers(&checksum_jobs, |(entry, inventory_entry)| {
        let path = swatch_bundle.join(&entry.path);
        let (kind, size, sha256) = if inventory_entry.is_symlink {
            if entry.path.starts_with("repository/.patchwork/") {
                return Err(format!(
                    "native Patchwork storage cannot contain swatch bundle symlinks: {}",
                    entry.path
                ));
            }
            let bytes = super::path_bytes(&fs::read_link(&path).map_err(super::display)?);
            ("symlink", bytes.len() as u64, digest(&bytes))
        } else if inventory_entry.is_file {
            let (size, sha256) = digest_file(&path)?;
            ("file", size, sha256)
        } else {
            return Err(format!("invalid swatch bundle entry type: {}", entry.path));
        };
        if kind != entry.kind || size != entry.size || sha256 != entry.sha256 {
            return Err(format!(
                "Patchwork swatch bundle checksum mismatch: {}",
                entry.path
            ));
        }
        if kind == "file" && inventory_entry.executable != entry.executable {
            return Err(format!(
                "Patchwork swatch bundle executable flag mismatch: {}",
                entry.path
            ));
        }
        Ok(())
    })?;
    let registered = read_workloom_records(&swatch_bundle.join("repository/.patchwork"))?;
    let expected_worklooms: BTreeMap<_, _> = manifest
        .worklooms
        .iter()
        .map(|item| (item.id.as_str(), (item.name.as_str(), item.state.as_str())))
        .collect();
    let actual_worklooms: BTreeMap<_, _> = registered
        .iter()
        .filter(|item| !item.pruned)
        .map(|item| {
            (
                item.id.as_str(),
                (
                    item.name.as_str(),
                    if item.archived { "archived" } else { "active" },
                ),
            )
        })
        .collect();
    if expected_worklooms != actual_worklooms {
        return Err(
            "Patchwork swatch bundle Workloom manifest does not match its repository registry"
                .into(),
        );
    }
    super::verify_root(&swatch_bundle.join("repository/.patchwork")).map_err(|error| {
        format!("Patchwork swatch bundle repository verification failed: {error}")
    })?;
    Ok(manifest)
}

fn restore(swatch_bundle: &Path, requested: &Path, json: bool) -> Result<(), String> {
    let manifest = verify(swatch_bundle)
        .map_err(|error| format!("swatch bundle verification failed: {error}"))?;
    let swatch_bundle_path = fs::canonicalize(swatch_bundle).map_err(super::display)?;
    let (parent, destination) = canonical_destination(requested)
        .map_err(|error| format!("invalid restore destination: {error}"))?;
    if destination.starts_with(&swatch_bundle_path) || swatch_bundle_path.starts_with(&destination)
    {
        return Err("restore destination and swatch bundle must not overlap".into());
    }
    let restore_key = super::swatch_id(
        "patchwork-restore",
        format!(
            "{}\0{}",
            swatch_bundle_path.display(),
            destination.display()
        )
        .as_bytes(),
    )[..16]
        .to_owned();
    let _restore_lock =
        super::acquire_file_lock(&parent.join(format!(".patchwork-restore-{restore_key}.lock")))?;
    if path_exists(&destination) {
        return Err(format!(
            "restore destination already exists: {}",
            destination.display()
        ));
    }
    let temp = parent.join(format!(".patchwork-restore-{restore_key}.tmp"));
    if path_exists(&temp) {
        let metadata = fs::symlink_metadata(&temp).map_err(super::display)?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(format!(
                "restore staging path is not a regular directory: {}",
                temp.display()
            ));
        }
        fs::remove_dir_all(&temp).map_err(super::display)?;
    }
    fs::create_dir(&temp).map_err(|error| {
        format!(
            "could not create restore staging directory: {}",
            super::display(error)
        )
    })?;
    super::crashpoint("patchwork-restore-staging-created");
    let result = (|| {
        extract_payloads(swatch_bundle, &temp, &manifest.entries)
            .map_err(|error| format!("could not unpack Patchwork swatch bundle: {error}"))?;
        super::crashpoint("patchwork-restore-payloads-extracted");
        let repository = temp.join("repository");
        let store = repository.join(".patchwork");
        for directory in [
            "swatches/singles",
            "threads",
            "locks",
            "seams",
            "loom-marks",
            "worklooms",
            "stitch-checks",
            "stitch-runs",
            "loom-policy",
            "weave-workflows",
            "weave-runs",
            "weave-stitches",
            "loom-coordination",
        ] {
            fs::create_dir_all(store.join(directory)).map_err(|error| {
                format!(
                    "could not prepare restored Patchwork directory {directory}: {}",
                    super::display(error)
                )
            })?;
        }
        if !store.join("seams").exists() && !store.join("operations").exists() {
            fs::create_dir(store.join("seams")).map_err(super::display)?;
        }
        super::migrate_trial_loom_layout(&store)?;
        fs::create_dir_all(store.join("trial-looms")).map_err(super::display)?;
        let final_repository = destination.join("repository");
        let final_worklooms = destination.join("worklooms");
        fs::create_dir_all(temp.join("worklooms")).map_err(super::display)?;

        let mut path_by_name = BTreeMap::new();
        let swatch_bundled_by_id: BTreeMap<_, _> = manifest
            .worklooms
            .iter()
            .map(|workloom| (workloom.id.as_str(), workloom))
            .collect();
        for mut record in read_workloom_records(&store)? {
            let new_path = final_worklooms.join(&record.name);
            match swatch_bundled_by_id
                .get(record.id.as_str())
                .map(|item| item.state.as_str())
            {
                Some("active") => {
                    let loom_temp = temp.join("worklooms").join(&record.name);
                    move_swatch_bundle_loom(&temp, &record.id, &loom_temp)?;
                    record.path = new_path.display().to_string();
                    record.archive_path = None;
                    let overlay = loom_temp.join(".patchwork");
                    write_loom_manifest(&overlay, &record)?;
                    link_shared_store(&overlay, &final_repository.join(".patchwork"), &store)?;
                }
                Some("archived") => {
                    let archive = temp
                        .join("worklooms/.patchwork-loom-archive")
                        .join(&record.id);
                    fs::create_dir_all(archive.parent().ok_or("invalid Workloom archive path")?)
                        .map_err(super::display)?;
                    move_swatch_bundle_loom(&temp, &record.id, &archive)?;
                    record.path = new_path.display().to_string();
                    let archive_final = final_worklooms
                        .join(".patchwork-loom-archive")
                        .join(&record.id);
                    record.archive_path = Some(archive_final.display().to_string());
                    let overlay = archive.join(".patchwork");
                    write_loom_manifest(&overlay, &record)?;
                    link_shared_store(&overlay, &final_repository.join(".patchwork"), &store)?;
                }
                None => {
                    record.path = new_path.display().to_string();
                    record.archive_path = None;
                }
                Some(other) => {
                    return Err(format!("invalid Workloom swatch-bundle state: {other}"))
                }
            }
            path_by_name.insert(record.name.clone(), record.path.clone());
            super::write_workloom_record(&store, &record)?;
        }
        rewrite_trial_loom_paths(&store, &path_by_name)?;
        let swatch_bundle_id = super::swatch_id(
            "swatch-bundle",
            &serde_json::to_vec(&manifest).map_err(super::display)?,
        );
        if let Some(coordination_records) = manifest.loom_coordination_records.as_ref() {
            super::loom_coordination::ensure_store(&store)?;
            super::loom_coordination::import_records(
                &store,
                coordination_records,
                &format!("swatch-bundle:{swatch_bundle_id}"),
            )?;
        }
        let mut restore_event = serde_json::json!({
            "schema_version": 1,
            "operation": "patchwork-restore",
            "swatch_bundle_id": swatch_bundle_id,
            "restore_id": restore_key,
            "repository_format": manifest.repository_format,
            "workloom_count": manifest.worklooms.len(),
            "timestamp": super::unix_time()?,
        });
        super::add_workloom_identity(&store, &mut restore_event)?;
        super::write_seam_event(&store, &restore_event)?;
        super::crashpoint("patchwork-restore-seam");
        super::repo(&repository)?;
        super::verify_root(&store).map_err(|error| {
            format!("restored Patchwork repository verification failed: {error}")
        })?;
        super::crashpoint("patchwork-restore-verified");
        filesystem_faultpoint("swatch-bundle-restore-before-publish")?;
        fs::rename(&temp, &destination).map_err(|error| {
            format!(
                "could not publish restored swatch bundle {} to {}: {}",
                temp.display(),
                destination.display(),
                super::display(error)
            )
        })?;
        super::crashpoint("patchwork-restore-published");
        filesystem_faultpoint("swatch-bundle-restore-parent-sync")
            .and_then(|()| super::sync_directory(&parent))
            .map_err(|error| {
            format!(
                "restored Patchwork repository was published and verified at {} but syncing its parent {} failed: {error}",
                destination.display(), parent.display()
            )
        })?;
        print_result(
            json,
            serde_json::json!({
                "schema_version": 1,
                "restored": true,
                "destination": destination,
                "repository": final_repository,
                "worklooms": final_worklooms,
                "files": manifest.entries.len(),
                "workloom_count": manifest.worklooms.len(),
                "verified": true,
            }),
            format!(
                "Restored and verified Patchwork repository at {}",
                final_repository.display()
            ),
        );
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&temp);
    }
    result
}

#[derive(Clone, Copy)]
enum CopyMode {
    Repository { include_stitch_checks: bool },
    Workloom,
}

struct SwatchBundleCopyJob {
    source: PathBuf,
    destination: PathBuf,
    destination_relative: String,
    payload: SwatchBundleCopyPayload,
}

enum SwatchBundleCopyPayload {
    File,
    Symlink { target: PathBuf, is_directory: bool },
}

fn collect_copy_jobs(
    source_root: &Path,
    at: &Path,
    swatch_bundle: &Path,
    prefix: &str,
    jobs: &mut Vec<SwatchBundleCopyJob>,
    mode: CopyMode,
) -> Result<(), String> {
    for item in fs::read_dir(at).map_err(super::display)? {
        let item = item.map_err(super::display)?;
        let source_path = item.path();
        let relative_path = source_path
            .strip_prefix(source_root)
            .map_err(super::display)?;
        let relative = relative_path
            .to_str()
            .ok_or("swatch bundle contains a path that is not UTF-8")?
            .replace('\\', "/");
        let file_type = item.file_type().map_err(super::display)?;
        if should_skip(&relative, file_type.is_symlink(), mode) {
            continue;
        }
        let destination_relative = format!("{prefix}/{relative}");
        let destination = swatch_bundle.join(&destination_relative);
        if file_type.is_dir() {
            fs::create_dir_all(&destination).map_err(super::display)?;
            collect_copy_jobs(source_root, &source_path, swatch_bundle, prefix, jobs, mode)?;
        } else if file_type.is_symlink() {
            let target = fs::read_link(&source_path).map_err(super::display)?;
            let parent = destination
                .parent()
                .ok_or("swatch bundle path has no parent")?;
            fs::create_dir_all(parent).map_err(super::display)?;
            jobs.push(SwatchBundleCopyJob {
                source: source_path.clone(),
                destination,
                destination_relative,
                payload: SwatchBundleCopyPayload::Symlink {
                    target,
                    is_directory: fs::metadata(&source_path)
                        .map(|metadata| metadata.is_dir())
                        .unwrap_or(false),
                },
            });
        } else if file_type.is_file() {
            let parent = destination
                .parent()
                .ok_or("swatch bundle path has no parent")?;
            fs::create_dir_all(parent).map_err(super::display)?;
            jobs.push(SwatchBundleCopyJob {
                source: source_path,
                destination,
                destination_relative,
                payload: SwatchBundleCopyPayload::File,
            });
        } else {
            return Err(format!(
                "swatch bundle cannot capture filesystem entry: {}",
                source_path.display()
            ));
        }
    }
    Ok(())
}

fn copy_swatch_bundle_jobs(jobs: &[SwatchBundleCopyJob]) -> Result<Vec<SwatchBundleEntry>, String> {
    run_swatch_bundle_workers(jobs, copy_swatch_bundle_job)
}

fn run_swatch_bundle_workers<T, U, F>(items: &[T], operation: F) -> Result<Vec<U>, String>
where
    T: Sync,
    U: Send,
    F: Fn(&T) -> Result<U, String> + Sync,
{
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let available_workers = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1);
    let requested_workers = std::env::var("PATCHWORK_SWATCH_BUNDLE_WORKERS").ok();
    let workers =
        swatch_bundle_worker_count(items.len(), requested_workers.as_deref(), available_workers)?;
    let next_job = AtomicUsize::new(0);
    let cancelled = AtomicBool::new(false);
    let mut results = Vec::with_capacity(items.len());
    let mut first_error = None;
    std::thread::scope(|scope| {
        let handles = (0..workers)
            .map(|_| {
                let operation = &operation;
                let next_job = &next_job;
                let cancelled = &cancelled;
                scope.spawn(move || -> Result<Vec<U>, String> {
                    let mut completed = Vec::new();
                    while !cancelled.load(Ordering::Relaxed) {
                        let index = next_job.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(index) else {
                            break;
                        };
                        match operation(item) {
                            Ok(result) => completed.push(result),
                            Err(error) => {
                                cancelled.store(true, Ordering::Relaxed);
                                return Err(error);
                            }
                        }
                    }
                    Ok(completed)
                })
            })
            .collect::<Vec<_>>();
        for handle in handles {
            match handle.join() {
                Ok(Ok(mut completed)) => results.append(&mut completed),
                Ok(Err(error)) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
                Err(_) => {
                    cancelled.store(true, Ordering::Relaxed);
                    if first_error.is_none() {
                        first_error = Some("swatch bundle worker stopped unexpectedly".into());
                    }
                }
            }
        }
    });
    if let Some(error) = first_error {
        return Err(error);
    }
    if results.len() != items.len() {
        return Err("swatch bundle worker pool stopped before all entries were processed".into());
    }
    Ok(results)
}

fn swatch_bundle_worker_count(
    job_count: usize,
    requested: Option<&str>,
    available: usize,
) -> Result<usize, String> {
    const MAX_WORKERS: usize = 8;
    if job_count == 0 {
        return Ok(0);
    }
    let configured = match requested {
        Some(value) => {
            let parsed = value.parse::<usize>().map_err(|_| {
                "PATCHWORK_SWATCH_BUNDLE_WORKERS must be an integer from 1 to 8".to_owned()
            })?;
            if !(1..=MAX_WORKERS).contains(&parsed) {
                return Err(
                    "PATCHWORK_SWATCH_BUNDLE_WORKERS must be an integer from 1 to 8".into(),
                );
            }
            parsed
        }
        None if job_count < 32 => 1,
        None => available.clamp(1, MAX_WORKERS),
    };
    Ok(configured.min(job_count))
}

fn copy_swatch_bundle_job(job: &SwatchBundleCopyJob) -> Result<SwatchBundleEntry, String> {
    match &job.payload {
        SwatchBundleCopyPayload::File => {
            copy_file_with_failure(
                &job.source,
                &job.destination,
                "swatch-bundle-create-file-write",
            )?;
            let (size, sha256) = digest_file(&job.destination)?;
            Ok(SwatchBundleEntry {
                path: job.destination_relative.clone(),
                kind: "file".into(),
                size,
                sha256,
                executable: super::is_executable(&job.source),
            })
        }
        SwatchBundleCopyPayload::Symlink {
            target,
            is_directory,
        } => {
            create_symlink(target, &job.destination, *is_directory)?;
            let bytes = super::path_bytes(target);
            Ok(SwatchBundleEntry {
                path: job.destination_relative.clone(),
                kind: "symlink".into(),
                size: bytes.len() as u64,
                sha256: digest(&bytes),
                executable: false,
            })
        }
    }
}

fn verify_source_snapshot(
    project: &Path,
    workloom_sources: &BTreeMap<String, PathBuf>,
    entries: &[SwatchBundleEntry],
) -> Result<(), String> {
    let mut expected: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
    expected.sort_unstable();
    run_swatch_bundle_workers(entries, |entry| {
        let source = if let Some(relative) = entry.path.strip_prefix("repository/") {
            project.join(relative)
        } else if let Some(relative) = entry.path.strip_prefix("worklooms/") {
            let (id, relative) = relative
                .split_once('/')
                .ok_or_else(|| format!("invalid Workloom swatch-bundle path: {}", entry.path))?;
            workloom_sources
                .get(id)
                .ok_or_else(|| {
                    format!(
                        "missing source Workloom for swatch-bundle entry: {}",
                        entry.path
                    )
                })?
                .join(relative)
        } else {
            return Err(format!(
                "invalid Patchwork swatch bundle entry: {}",
                entry.path
            ));
        };
        let metadata = fs::symlink_metadata(&source).map_err(|error| {
            format!(
                "source changed while backing up {}: {}",
                entry.path,
                super::display(error)
            )
        })?;
        let (kind, size, sha256) = if metadata.file_type().is_symlink() {
            let bytes = super::path_bytes(&fs::read_link(&source).map_err(super::display)?);
            ("symlink", bytes.len() as u64, digest(&bytes))
        } else if metadata.is_file() {
            let (size, sha256) = digest_file(&source)?;
            ("file", size, sha256)
        } else {
            return Err(format!("source changed while backing up {}", entry.path));
        };
        if kind != entry.kind
            || size != entry.size
            || sha256 != entry.sha256
            || (kind == "file" && super::is_executable_metadata(&metadata) != entry.executable)
        {
            return Err(format!(
                "source changed while backing up {}; retry after writes finish",
                entry.path
            ));
        }
        Ok(())
    })?;

    let mut actual = Vec::new();
    collect_source_paths(
        project,
        project,
        "repository",
        CopyMode::Repository {
            include_stitch_checks: entries.iter().any(|entry| {
                [
                    "repository/.patchwork/stitch-checks/",
                    "repository/.patchwork/stitch-runs/",
                    "repository/.patchwork/loom-policy/",
                    "repository/.patchwork/weave-workflows/",
                    "repository/.patchwork/weave-runs/",
                    "repository/.patchwork/weave-stitches/",
                    "repository/.patchwork/checks/",
                    "repository/.patchwork/check-runs/",
                    "repository/.patchwork/local-policy/",
                ]
                .iter()
                .any(|prefix| entry.path.starts_with(prefix))
            }),
        },
        &mut actual,
    )?;
    for (id, source) in workloom_sources {
        collect_source_paths(
            source,
            source,
            &format!("worklooms/{id}"),
            CopyMode::Workloom,
            &mut actual,
        )?;
    }
    actual.sort_unstable();
    if !expected
        .iter()
        .copied()
        .eq(actual.iter().map(String::as_str))
    {
        return Err("source files changed while backing up; retry after writes finish".into());
    }
    Ok(())
}

fn collect_source_paths(
    source_root: &Path,
    at: &Path,
    prefix: &str,
    mode: CopyMode,
    paths: &mut Vec<String>,
) -> Result<(), String> {
    for item in fs::read_dir(at).map_err(super::display)? {
        let item = item.map_err(super::display)?;
        let source = item.path();
        let relative = source
            .strip_prefix(source_root)
            .map_err(super::display)?
            .to_str()
            .ok_or("swatch bundle contains a path that is not UTF-8")?
            .replace('\\', "/");
        let file_type = item.file_type().map_err(super::display)?;
        if should_skip(&relative, file_type.is_symlink(), mode) {
            continue;
        }
        if file_type.is_dir() {
            collect_source_paths(source_root, &source, prefix, mode, paths)?;
        } else if file_type.is_file() || file_type.is_symlink() {
            paths.push(format!("{prefix}/{relative}"));
        } else {
            return Err(format!(
                "unsupported source entry while creating a swatch bundle: {}",
                source.display()
            ));
        }
    }
    Ok(())
}

fn should_skip(relative: &str, is_symlink: bool, mode: CopyMode) -> bool {
    if relative == ".patchwork/loom-coordination"
        || relative.starts_with(".patchwork/loom-coordination/")
    {
        // Coordination is copied only as its explicit, redacted manifest segment.
        return true;
    }
    if [
        ".patchwork/loom-policy/trusted-checks",
        ".patchwork/loom-policy/trusted-stitch-checks",
        ".patchwork/local-policy/trusted-checks",
        ".patchwork/local-policy/trusted-stitch-checks",
    ]
    .iter()
    .any(|path| {
        relative == *path
            || relative
                .strip_prefix(*path)
                .is_some_and(|suffix| suffix.starts_with('/'))
    }) {
        // Trust is local approval, not portable check evidence.
        return true;
    }
    match mode {
        CopyMode::Repository {
            include_stitch_checks,
        } => {
            if relative.split('/').any(|component| component == ".git") {
                return true;
            }
            if relative == ".patchwork/locks" || relative.starts_with(".patchwork/locks/") {
                return true;
            }
            if ["swatch-map.sqlite", "index.sqlite"].iter().any(|name| {
                relative == format!(".patchwork/swatches/{name}")
                    || relative.starts_with(format!(".patchwork/swatches/{name}-").as_str())
            }) {
                return true;
            }
            if !include_stitch_checks
                && [
                    ".patchwork/stitch-checks",
                    ".patchwork/stitch-runs",
                    ".patchwork/loom-policy",
                    ".patchwork/weave-workflows",
                    ".patchwork/weave-runs",
                    ".patchwork/weave-stitches",
                    ".patchwork/checks",
                    ".patchwork/check-runs",
                    ".patchwork/local-policy",
                    ".patchwork/artifacts",
                ]
                .iter()
                .any(|path| relative == *path || relative.starts_with(&format!("{path}/")))
            {
                return true;
            }
            false
        }
        CopyMode::Workloom => {
            if is_symlink
                && SHARED_LOOM_DIRS
                    .iter()
                    .chain(LEGACY_SHARED_LOOM_DIRS.iter())
                    .chain(std::iter::once(&"objects"))
                    .any(|name| relative == format!(".patchwork/{name}"))
            {
                return true;
            }
            false
        }
    }
}

fn read_workloom_records(root: &Path) -> Result<Vec<super::WorkloomRecord>, String> {
    let mut records = Vec::new();
    for item in fs::read_dir(root.join("worklooms")).map_err(super::display)? {
        let item = item.map_err(super::display)?;
        if item.file_type().map_err(super::display)?.is_file() {
            records.push(
                serde_json::from_slice(&fs::read(item.path()).map_err(super::display)?)
                    .map_err(super::display)?,
            );
        }
    }
    Ok(records)
}

fn validate_manifest(manifest: &SwatchBundleManifest) -> Result<(), String> {
    if manifest.loom_coordination_included != manifest.loom_coordination_records.is_some() {
        return Err(
            "swatch bundle loom coordination inclusion flag does not match its segment".into(),
        );
    }
    if manifest.loom_coordination_included != manifest.loom_coordination_thread.is_some() {
        return Err(
            "swatch bundle loom coordination segment is missing its selected thread".into(),
        );
    }
    if let Some(thread) = manifest.loom_coordination_thread.as_deref() {
        super::validate_thread_name(thread)?;
    }
    if let Some(records) = manifest.loom_coordination_records.as_ref() {
        super::loom_coordination::validate_export_records_for_thread(
            records,
            manifest
                .loom_coordination_thread
                .as_deref()
                .ok_or("swatch bundle coordination segment is missing its thread")?,
        )?;
    }
    let mut seen = BTreeSet::new();
    let mut symlinks = BTreeSet::new();
    for entry in &manifest.entries {
        let path = Path::new(&entry.path);
        if entry.path.contains('\\')
            || path.is_absolute()
            || path
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(format!(
                "unsafe path in Patchwork swatch bundle: {}",
                entry.path
            ));
        }
        if !entry.path.starts_with("repository/") && !entry.path.starts_with("worklooms/") {
            return Err(format!(
                "unexpected path in Patchwork swatch bundle: {}",
                entry.path
            ));
        }
        if entry.kind != "file" && entry.kind != "symlink" {
            return Err(format!(
                "unsupported Patchwork swatch bundle entry kind: {}",
                entry.kind
            ));
        }
        if !seen.insert(entry.path.as_str()) {
            return Err(format!(
                "duplicate path in Patchwork swatch bundle: {}",
                entry.path
            ));
        }
        if entry.kind == "symlink" {
            symlinks.insert(entry.path.as_str());
        }
    }
    for path in &seen {
        let mut parent = Path::new(path).parent();
        while let Some(current) = parent {
            let current_name = current.to_string_lossy().replace('\\', "/");
            if symlinks.contains(current_name.as_str()) {
                return Err(format!("swatch bundle path traverses a symlink: {path}"));
            }
            parent = current.parent();
        }
    }
    let workloom_ids: BTreeSet<_> = manifest
        .worklooms
        .iter()
        .map(|record| record.id.as_str())
        .collect();
    if workloom_ids.len() != manifest.worklooms.len() {
        return Err("duplicate Workloom identity in Patchwork swatch bundle".into());
    }
    let workloom_names: BTreeSet<_> = manifest
        .worklooms
        .iter()
        .map(|record| record.name.as_str())
        .collect();
    if workloom_names.len() != manifest.worklooms.len() {
        return Err("duplicate Workloom name in Patchwork swatch bundle".into());
    }
    for entry in &manifest.entries {
        if let Some(rest) = entry.path.strip_prefix("worklooms/") {
            let id = rest.split('/').next().unwrap_or_default();
            if !workloom_ids.contains(id) {
                return Err(format!(
                    "unregistered Workloom data in Patchwork swatch bundle: {}",
                    entry.path
                ));
            }
        }
    }
    for record in &manifest.worklooms {
        super::validate_thread_name(&record.name)?;
        if record.id.len() != 64 || !record.id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!(
                "invalid Workloom identity in Patchwork swatch bundle: {}",
                record.id
            ));
        }
        if record.state != "active" && record.state != "archived" {
            return Err(format!(
                "invalid Workloom state in Patchwork swatch bundle: {}",
                record.state
            ));
        }
        let prefix = format!("worklooms/{}/", record.id);
        if !manifest
            .entries
            .iter()
            .any(|entry| entry.path.starts_with(&prefix))
        {
            return Err(format!(
                "Patchwork swatch bundle is missing Workloom data for {}",
                record.name
            ));
        }
    }
    Ok(())
}

fn safe_path(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = Path::new(relative);
    if path.is_absolute()
        || relative.contains('\\')
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(format!(
            "unsafe path in Patchwork swatch bundle: {relative}"
        ));
    }
    let result = root.join(path);
    let mut parent = result.parent();
    while let Some(at) = parent {
        if at == root {
            break;
        }
        if let Ok(metadata) = fs::symlink_metadata(at) {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(format!(
                    "swatch bundle path traverses a non-directory: {relative}"
                ));
            }
        }
        parent = at.parent();
    }
    Ok(result)
}

fn portable_relative_path(path: &Path) -> Result<String, String> {
    let mut components = Vec::new();
    for component in path.components() {
        let Component::Normal(name) = component else {
            return Err("Patchwork swatch bundle paths must be relative and portable".into());
        };
        let name = name.to_str().ok_or_else(|| {
            "Patchwork swatch bundle paths must contain only valid UTF-8".to_owned()
        })?;
        if name.contains('\\') {
            return Err("Patchwork swatch bundle paths cannot contain backslashes".into());
        }
        components.push(name);
    }
    if components.is_empty() {
        return Err("Patchwork swatch bundle path cannot be empty".into());
    }
    Ok(components.join("/"))
}

fn inventory_entries(root: &Path) -> Result<Vec<SwatchBundleInventoryEntry>, String> {
    // Kept separate from manifest parsing so unexpected payload files are rejected.
    fn walk(
        root: &Path,
        at: &Path,
        paths: &mut Vec<SwatchBundleInventoryEntry>,
    ) -> Result<(), String> {
        for item in fs::read_dir(at).map_err(super::display)? {
            let item = item.map_err(super::display)?;
            let path = item.path();
            let metadata = fs::symlink_metadata(&path).map_err(super::display)?;
            let kind = metadata.file_type();
            let relative =
                portable_relative_path(path.strip_prefix(root).map_err(super::display)?)?;
            if relative == "repository/.patchwork/locks"
                || relative.starts_with("repository/.patchwork/locks/")
                || ["swatch-map.sqlite", "index.sqlite"].iter().any(|name| {
                    relative == format!("repository/.patchwork/swatches/{name}")
                        || relative
                            .starts_with(format!("repository/.patchwork/swatches/{name}-").as_str())
                })
            {
                continue;
            }
            if kind.is_dir() {
                walk(root, &path, paths)?;
            } else if path == root.join(SWATCH_BUNDLE_FILE) || path == root.join(LEGACY_BUNDLE_FILE)
            {
                continue;
            } else if kind.is_file() || kind.is_symlink() {
                paths.push(SwatchBundleInventoryEntry {
                    path: relative,
                    is_file: kind.is_file(),
                    is_symlink: kind.is_symlink(),
                    executable: super::is_executable_metadata(&metadata),
                });
            } else {
                return Err(format!(
                    "invalid filesystem entry in swatch bundle: {}",
                    path.display()
                ));
            }
        }
        Ok(())
    }
    let mut paths = Vec::new();
    walk(root, root, &mut paths)?;
    Ok(paths)
}

fn inventory_difference(
    expected: &[&str],
    actual: &[SwatchBundleInventoryEntry],
) -> (String, String) {
    const SAMPLE_LIMIT: usize = 5;
    let mut expected_index = 0;
    let mut actual_index = 0;
    let mut missing_count = 0;
    let mut extra_count = 0;
    let mut missing_sample = Vec::new();
    let mut extra_sample = Vec::new();
    while expected_index < expected.len() || actual_index < actual.len() {
        match (
            expected.get(expected_index),
            actual.get(actual_index).map(|entry| entry.path.as_str()),
        ) {
            (Some(expected_path), Some(actual_path)) if expected_path == &actual_path => {
                expected_index += 1;
                actual_index += 1;
            }
            (Some(expected_path), Some(actual_path)) if expected_path < &actual_path => {
                missing_count += 1;
                if missing_sample.len() < SAMPLE_LIMIT {
                    missing_sample.push(*expected_path);
                }
                expected_index += 1;
            }
            (Some(_), Some(actual_path)) => {
                extra_count += 1;
                if extra_sample.len() < SAMPLE_LIMIT {
                    extra_sample.push(actual_path);
                }
                actual_index += 1;
            }
            (Some(expected_path), None) => {
                missing_count += 1;
                if missing_sample.len() < SAMPLE_LIMIT {
                    missing_sample.push(*expected_path);
                }
                expected_index += 1;
            }
            (None, Some(actual_path)) => {
                extra_count += 1;
                if extra_sample.len() < SAMPLE_LIMIT {
                    extra_sample.push(actual_path);
                }
                actual_index += 1;
            }
            (None, None) => break,
        }
    }
    let render = |count: usize, sample: Vec<&str>| {
        if count == 0 {
            "none".to_owned()
        } else {
            format!("{count} [{}]", sample.join(", "))
        }
    };
    (
        render(missing_count, missing_sample),
        render(extra_count, extra_sample),
    )
}

fn extract_payloads(
    swatch_bundle: &Path,
    temp: &Path,
    entries: &[SwatchBundleEntry],
) -> Result<(), String> {
    let mut parent_directories = BTreeSet::new();
    for entry in entries {
        let relative = safe_path(Path::new(""), &entry.path)?;
        let destination = temp.join(relative);
        let parent = destination.parent().ok_or("restore path has no parent")?;
        parent_directories.insert(parent.to_path_buf());
    }
    for parent in parent_directories {
        fs::create_dir_all(parent).map_err(super::display)?;
    }
    run_swatch_bundle_workers(entries, |entry| {
        let source = safe_path(swatch_bundle, &entry.path)?;
        let relative = safe_path(Path::new(""), &entry.path)?;
        let destination = temp.join(relative);
        if entry.path.starts_with("repository/") || entry.path.starts_with("worklooms/") {
            extract_entry(&source, &destination, entry)?;
        }
        Ok(())
    })?;
    Ok(())
}

fn extract_entry(
    source: &Path,
    destination: &Path,
    entry: &SwatchBundleEntry,
) -> Result<(), String> {
    let metadata = fs::symlink_metadata(source).map_err(super::display)?;
    if metadata.file_type().is_symlink() {
        create_symlink(
            &fs::read_link(source).map_err(super::display)?,
            destination,
            fs::metadata(source)
                .map(|metadata| metadata.is_dir())
                .unwrap_or(false),
        )?;
    } else {
        copy_file_with_failure(source, destination, "swatch-bundle-restore-file-write")?;
        super::set_executable(destination, entry.executable)?;
    }
    Ok(())
}

fn copy_file_with_failure(source: &Path, destination: &Path, fail_at: &str) -> Result<u64, String> {
    if std::env::var("PATCHWORK_IO_FAIL_AT").ok().as_deref() == Some(fail_at) {
        let mut input = fs::File::open(source).map_err(super::display)?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .map_err(super::display)?;
        let partial_size = input.metadata().map_err(super::display)?.len() / 2;
        let mut partial = Read::by_ref(&mut input).take(partial_size);
        let copied = std::io::copy(&mut partial, &mut output).map_err(super::display)?;
        output.flush().map_err(super::display)?;
        return Err(format!(
            "{} after {copied} bytes",
            super::injected_io_failure(fail_at, "write", "injected filesystem write failure")
        ));
    }
    fs::copy(source, destination).map_err(super::display)
}

fn filesystem_faultpoint(name: &str) -> Result<(), String> {
    if std::env::var("PATCHWORK_IO_FAIL_AT").ok().as_deref() == Some(name) {
        if std::env::var("PATCHWORK_IO_FAIL_KIND").ok().as_deref() == Some("storage-full") {
            Err(format!(
                "injected filesystem storage-full failure at {name}: {}",
                super::display(super::injected_storage_full_error())
            ))
        } else {
            Err(format!("injected filesystem failure at {name}"))
        }
    } else {
        Ok(())
    }
}

fn move_swatch_bundle_loom(temp: &Path, id: &str, destination: &Path) -> Result<(), String> {
    let source = temp.join("worklooms").join(id);
    if source.exists() {
        return fs::rename(source, destination).map_err(super::display);
    }
    // Archived Worklooms are moved into a different in-container path.
    let source = temp.join("worklooms").join(id);
    Err(format!(
        "Workloom swatch-bundle data is missing: {}",
        source.display()
    ))
}

fn write_loom_manifest(overlay: &Path, record: &super::WorkloomRecord) -> Result<(), String> {
    fs::create_dir_all(overlay).map_err(super::display)?;
    super::atomic_write(
        &overlay.join("workloom.json"),
        &serde_json::to_vec_pretty(record).map_err(super::display)?,
    )
}

fn link_shared_store(
    overlay: &Path,
    final_store: &Path,
    staging_store: &Path,
) -> Result<(), String> {
    for name in SHARED_LOOM_DIRS {
        let target = final_store.join(name);
        let staging_target = staging_store.join(name);
        fs::create_dir_all(&staging_target).map_err(super::display)?;
        let link = overlay.join(name);
        if let Ok(metadata) = fs::symlink_metadata(&link) {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                fs::remove_file(&link).map_err(super::display)?;
            } else {
                super::combine_legacy_workloom_directory(&link, &staging_target)?;
                fs::remove_dir(&link).map_err(super::display)?;
            }
        }
        super::create_dir_symlink(&target, &link)?;
    }
    let objects = final_store.join("objects");
    if objects.is_dir() {
        super::create_dir_symlink(&objects, &overlay.join("objects"))?;
    }
    Ok(())
}

fn rewrite_trial_loom_paths(store: &Path, paths: &BTreeMap<String, String>) -> Result<(), String> {
    for item in fs::read_dir(store.join("trial-looms")).map_err(super::display)? {
        let item = item.map_err(super::display)?;
        if !item.file_type().map_err(super::display)?.is_file() {
            continue;
        }
        let mut record: serde_json::Value =
            serde_json::from_slice(&fs::read(item.path()).map_err(super::display)?)
                .map_err(super::display)?;
        if let Some(name) = record.get("workloom").and_then(serde_json::Value::as_str) {
            if let Some(path) = paths.get(name) {
                record["path"] = serde_json::Value::String(path.clone());
                super::atomic_write(
                    &item.path(),
                    &serde_json::to_vec_pretty(&record).map_err(super::display)?,
                )?;
            }
        }
    }
    Ok(())
}

fn canonical_destination(requested: &Path) -> Result<(PathBuf, PathBuf), String> {
    let requested = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(super::display)?
            .join(requested)
    };
    let name = requested
        .file_name()
        .ok_or("destination must name a directory")?;
    if name == "." || name == ".." {
        return Err("destination must name a new directory".into());
    }
    let parent = requested
        .parent()
        .ok_or("destination has no parent directory")?;
    fs::create_dir_all(parent).map_err(super::display)?;
    let parent = fs::canonicalize(parent).map_err(super::display)?;
    Ok((parent.clone(), parent.join(name)))
}

fn path_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn digest(bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(b"patchwork-bundle\0v1\0");
    hash.update(bytes);
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn digest_file(path: &Path) -> Result<(u64, String), String> {
    let mut file = fs::File::open(path).map_err(super::display)?;
    let mut hash = Sha256::new();
    hash.update(b"patchwork-bundle\0v1\0");
    let mut size = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(super::display)?;
        if read == 0 {
            break;
        }
        size = size
            .checked_add(read as u64)
            .ok_or("swatch bundle file size exceeds supported range")?;
        hash.update(&buffer[..read]);
    }
    let sha256 = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((size, sha256))
}

fn nonce(domain: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    super::swatch_id(domain, format!("{nanos}-{}", std::process::id()).as_bytes())[..16].to_owned()
}

fn print_result(json: bool, value: serde_json::Value, text: String) {
    if json {
        println!("{}", value);
    } else {
        println!("{text}");
    }
}

#[cfg(unix)]
fn create_symlink(target: &Path, link: &Path, _is_dir: bool) -> Result<(), String> {
    std::os::unix::fs::symlink(target, link).map_err(super::display)
}

#[cfg(windows)]
fn create_symlink(target: &Path, link: &Path, is_dir: bool) -> Result<(), String> {
    if is_dir {
        std::os::windows::fs::symlink_dir(target, link).map_err(super::display)
    } else {
        std::os::windows::fs::symlink_file(target, link).map_err(super::display)
    }
}

#[cfg(not(any(unix, windows)))]
fn create_symlink(_: &Path, _: &Path, _: bool) -> Result<(), String> {
    Err("Patchwork swatch bundle requires symbolic-link support".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest_with_paths(entries: &[(&str, &str)]) -> SwatchBundleManifest {
        SwatchBundleManifest {
            swatch_bundle_version: 2,
            repository_format: super::super::FORMAT,
            created_at: 0,
            stitch_evidence_included: false,
            loom_coordination_included: false,
            loom_coordination_thread: None,
            loom_coordination_omitted_records: 0,
            loom_coordination_records: None,
            worklooms: Vec::new(),
            entries: entries
                .iter()
                .map(|(path, kind)| SwatchBundleEntry {
                    path: (*path).to_owned(),
                    kind: (*kind).to_owned(),
                    size: 0,
                    sha256: String::new(),
                    executable: false,
                })
                .collect(),
        }
    }

    #[test]
    fn bundle_manifest_rejects_path_escape_and_duplicate_entries() {
        for path in [
            "repository/../escape",
            "/outside/file",
            "repository\\..\\escape",
        ] {
            let error = validate_manifest(&manifest_with_paths(&[(path, "file")])).unwrap_err();
            assert!(error.contains("unsafe path"), "{path}: {error}");
        }

        let duplicate = manifest_with_paths(&[
            ("repository/file.txt", "file"),
            ("repository/file.txt", "file"),
        ]);
        assert!(validate_manifest(&duplicate)
            .unwrap_err()
            .contains("duplicate path"));
    }

    #[test]
    fn bundle_manifest_rejects_entries_nested_under_symlinks() {
        let manifest = manifest_with_paths(&[
            ("repository/link", "symlink"),
            ("repository/link/payload", "file"),
        ]);
        assert!(validate_manifest(&manifest)
            .unwrap_err()
            .contains("traverses a symlink"));
    }

    #[test]
    fn swatch_bundle_records_use_patchwork_native_fields() {
        let manifest = SwatchBundleManifest {
            swatch_bundle_version: 2,
            repository_format: 1,
            created_at: 0,
            stitch_evidence_included: false,
            loom_coordination_included: false,
            loom_coordination_thread: None,
            loom_coordination_omitted_records: 0,
            loom_coordination_records: None,
            worklooms: vec![SwatchBundleWorkloom {
                id: "workloom-id".into(),
                name: "task".into(),
                state: "active".into(),
            }],
            entries: vec![SwatchBundleEntry {
                path: ".patchwork/threads/weft".into(),
                kind: "file".into(),
                size: 0,
                sha256: String::new(),
                executable: false,
            }],
        };
        let value = serde_json::to_value(manifest).unwrap();
        assert_eq!(value["swatch_bundle_version"], 2);
        assert!(value.get("bundle_version").is_none());
        assert_eq!(value["stitch_evidence_included"], false);
        assert!(value.get("check_evidence_included").is_none());
        let reserved = [
            "branch",
            "commit",
            "worktree",
            "checkout",
            "merge",
            "rebase",
            "stash",
            "ref",
            "head",
            "tree",
            "blob",
            "object",
            "index",
            "tag",
            "clone",
            "fetch",
            "pull",
            "push",
            "reset",
            "cherry-pick",
            "fast-forward",
        ];
        fn check_fields(value: &serde_json::Value, reserved: &[&str]) {
            match value {
                serde_json::Value::Object(fields) => {
                    for (field, nested) in fields {
                        let tokens = field
                            .split(|character: char| !character.is_ascii_alphanumeric())
                            .map(str::to_ascii_lowercase)
                            .collect::<Vec<_>>();
                        assert!(
                            !reserved.iter().any(|term| {
                                if term.contains('-') {
                                    tokens
                                        .windows(2)
                                        .any(|pair| format!("{}-{}", pair[0], pair[1]) == *term)
                                } else {
                                    tokens.iter().any(|token| token == term)
                                }
                            }),
                            "Git-derived native swatch-bundle field: {field}"
                        );
                        check_fields(nested, reserved);
                    }
                }
                serde_json::Value::Array(values) => {
                    for nested in values {
                        check_fields(nested, reserved);
                    }
                }
                _ => {}
            }
        }
        check_fields(&value, &reserved);
    }

    #[test]
    fn streamed_file_digest_matches_swatch_bundle_v1_byte_digest() {
        let bytes = (0..300_000)
            .map(|value| (value % 251) as u8)
            .collect::<Vec<_>>();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("large payload.bin");
        fs::write(&path, &bytes).unwrap();

        assert_eq!(
            digest_file(&path).unwrap(),
            (bytes.len() as u64, digest(&bytes))
        );
    }

    #[test]
    fn swatch_bundle_worker_count_is_bounded_and_configurable() {
        assert_eq!(swatch_bundle_worker_count(0, None, 8).unwrap(), 0);
        assert_eq!(swatch_bundle_worker_count(10, None, 8).unwrap(), 1);
        assert_eq!(swatch_bundle_worker_count(100, None, 16).unwrap(), 8);
        assert_eq!(swatch_bundle_worker_count(100, Some("4"), 16).unwrap(), 4);
        assert_eq!(swatch_bundle_worker_count(2, Some("4"), 16).unwrap(), 2);
        assert!(swatch_bundle_worker_count(100, Some("0"), 8).is_err());
        assert!(swatch_bundle_worker_count(100, Some("9"), 8).is_err());
        assert!(swatch_bundle_worker_count(100, Some("many"), 8).is_err());
    }

    #[test]
    fn bundle_inventory_mismatch_reports_bounded_path_samples() {
        let expected = ["a", "b", "c", "d", "e", "f", "g", "h"];
        let actual = ["a", "c", "z"]
            .into_iter()
            .map(|path| SwatchBundleInventoryEntry {
                path: path.to_owned(),
                is_file: true,
                is_symlink: false,
                executable: false,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            inventory_difference(&expected, &actual),
            ("6 [b, d, e, f, g]".into(), "1 [z]".into())
        );
    }

    #[cfg(unix)]
    #[test]
    fn bundle_inventory_does_not_follow_symlink_directories() {
        let directory = tempfile::tempdir().unwrap();
        let bundle = directory.path().join("bundle");
        let outside = directory.path().join("outside");
        fs::create_dir_all(&bundle).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("file"), b"outside").unwrap();
        std::os::unix::fs::symlink(&outside, bundle.join("linked")).unwrap();

        let entries = inventory_entries(&bundle).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "linked");
        assert!(entries[0].is_symlink);
        assert!(!entries[0].is_file);
    }

    #[test]
    fn swatch_bundle_refuses_a_live_workloom_creation_journal() {
        let directory = tempfile::tempdir().unwrap();
        let control = directory.path().join(".patchwork");
        super::super::initialize_repository(&control).unwrap();
        let id = "a".repeat(64);
        let destination = directory.path().join("worker");
        let pending = super::super::PendingWorkloomCreate {
            record: super::super::WorkloomRecord {
                schema_version: 1,
                id: id.clone(),
                name: "worker".into(),
                path: destination.display().to_string(),
                thread: "weft".into(),
                base_revision: None,
                created_at: 0,
                task_id: None,
                actor_id: None,
                archived: false,
                archive_path: None,
                archive_loom_mark: None,
                archived_at: None,
                pruned: false,
                pruned_at: None,
                last_workloom_lifecycle_seam_id: None,
            },
            base_revision: None,
            temporary_path: directory
                .path()
                .join(format!(".patchwork-workloom-{id}.tmp"))
                .display()
                .to_string(),
        };
        let _creation_lock =
            super::super::acquire_thread_lock(&control, &format!("workloom-create-{id}")).unwrap();
        let journal = super::super::workloom_create_journal_path(&control, &id);
        super::super::atomic_write(&journal, &serde_json::to_vec(&pending).unwrap()).unwrap();

        let swatch_bundle = directory.path().join("swatch-bundle");
        let error = create(
            directory.path(),
            &swatch_bundle,
            false,
            false,
            None,
            false,
            false,
        )
        .unwrap_err();
        assert!(error.contains("Workloom creation is in progress"));
        assert!(!swatch_bundle.exists());
        assert!(journal.is_file());
    }

    #[cfg(unix)]
    #[test]
    fn swatch_bundle_paths_reject_lossy_and_backslash_names() {
        use std::os::unix::ffi::OsStrExt;

        let invalid_utf8 = Path::new(std::ffi::OsStr::from_bytes(b"worklooms/worker/bad-\xff"));
        assert!(portable_relative_path(invalid_utf8)
            .unwrap_err()
            .contains("valid UTF-8"));
        assert!(
            portable_relative_path(Path::new("worklooms/worker/bad\\name"))
                .unwrap_err()
                .contains("backslashes")
        );
    }
}
