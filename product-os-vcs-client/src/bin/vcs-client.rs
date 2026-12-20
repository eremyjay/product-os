use std::{ffi::OsString, path::PathBuf};

fn main() {
    if let Err(error) = run() {
        eprintln!("vcs-client: {error}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next();
    match command.as_deref().and_then(|s| s.to_str()) {
        Some("retry") => {
            let mut accepted = None;
            let mut directory = None;
            while let Some(arg) = args.next() {
                match arg.to_str() {
                    Some("--accept-head") if accepted.is_none() => {
                        accepted = Some(
                            args.next()
                                .and_then(|s| s.into_string().ok())
                                .ok_or_else(usage)?,
                        );
                    }
                    Some(value) if !value.starts_with('-') && directory.is_none() => {
                        directory = Some(PathBuf::from(arg))
                    }
                    _ => return Err(usage()),
                }
            }
            product_os_vcs_client::retry_remote(
                &directory.unwrap_or_else(|| ".".into()),
                accepted.as_deref(),
            )?;
            println!("Remote coordination recovered.");
        }
        Some("reconcile") => {
            let mut preview = false;
            let mut apply = false;
            let mut git_tip = None;
            let mut patchwork_tip = None;
            let mut expected = None;
            let mut directory = None;
            while let Some(arg) = args.next() {
                match arg.to_str() {
                    Some("--dry-run") if !preview && !apply && expected.is_none() => preview = true,
                    Some("--apply") if !preview && !apply && expected.is_none() => apply = true,
                    Some("--expect-git") if apply && git_tip.is_none() => {
                        git_tip = Some(
                            args.next()
                                .and_then(|s| s.into_string().ok())
                                .ok_or_else(usage)?,
                        );
                    }
                    Some("--expect-patchwork") if apply && patchwork_tip.is_none() => {
                        patchwork_tip = Some(
                            args.next()
                                .and_then(|s| s.into_string().ok())
                                .ok_or_else(usage)?,
                        );
                    }
                    Some("--abandon") if !preview && !apply && expected.is_none() => {
                        if args.next().as_deref()
                            != Some(std::ffi::OsStr::new("--expect-operation"))
                        {
                            return Err(usage());
                        }
                        expected = Some(
                            args.next()
                                .and_then(|s| s.into_string().ok())
                                .ok_or_else(usage)?,
                        );
                    }
                    Some(value) if !value.starts_with('-') && directory.is_none() => {
                        directory = Some(PathBuf::from(arg))
                    }
                    _ => return Err(usage()),
                }
            }
            let directory = directory.unwrap_or_else(|| ".".into());
            if apply {
                product_os_vcs_client::reconcile_apply(
                    &directory,
                    git_tip.as_deref().ok_or_else(usage)?,
                    patchwork_tip.as_deref().ok_or_else(usage)?,
                )?;
                println!("Matching remote histories reconciled.");
            } else if let Some(id) = expected {
                product_os_vcs_client::abandon_remote(&directory, &id)?;
                println!("Receipt retained; fetch both destinations before further dual writes.");
            } else if preview {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&product_os_vcs_client::reconcile_preview(
                        &directory
                    )?)
                    .map_err(|e| e.to_string())?
                );
            } else {
                return Err(usage());
            }
        }
        Some("bootstrap") => {
            let mut expected = None;
            let mut apply = false;
            let mut directory = None;
            while let Some(arg) = args.next() {
                match arg.to_str() {
                    Some("--apply") if !apply => apply = true,
                    Some("--expect") if expected.is_none() => {
                        expected = Some(
                            args.next()
                                .and_then(|s| s.into_string().ok())
                                .ok_or_else(usage)?,
                        );
                    }
                    Some(value) if !value.starts_with('-') && directory.is_none() => {
                        directory = Some(PathBuf::from(arg))
                    }
                    _ => return Err(usage()),
                }
            }
            if apply != expected.is_some() {
                return Err("bootstrap apply requires --expect from the preview".into());
            }
            let result = product_os_vcs_client::bootstrap_dual(
                &directory.unwrap_or_else(|| PathBuf::from(".")),
                expected.as_deref(),
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?
            );
        }
        Some(action @ ("coordination-status" | "sync" | "recover")) => {
            let mut accepted = None;
            let mut directory = None;
            while let Some(arg) = args.next() {
                match arg.to_str() {
                    Some("--accept-head") if action == "recover" && accepted.is_none() => {
                        accepted = Some(
                            args.next()
                                .and_then(|s| s.into_string().ok())
                                .ok_or_else(usage)?,
                        );
                    }
                    Some(value) if !value.starts_with('-') && directory.is_none() => {
                        directory = Some(PathBuf::from(arg))
                    }
                    _ => return Err(usage()),
                }
            }
            let directory = directory.unwrap_or_else(|| PathBuf::from("."));
            match action {
                "coordination-status" => println!(
                    "{}",
                    serde_json::to_string_pretty(&product_os_vcs_client::dual_status(&directory)?)
                        .map_err(|e| e.to_string())?
                ),
                "sync" => {
                    product_os_vcs_client::sync_dual_index(&directory)?;
                    println!("Git index projected.");
                }
                "recover" => {
                    product_os_vcs_client::recover_dual(&directory, accepted.as_deref())?;
                    println!("Coordination recovered.");
                }
                _ => unreachable!(),
            }
        }
        Some("explain") => {
            let mut git_args = Vec::<OsString>::new();
            if let Some(directory) = args.next() {
                git_args.push("-C".into());
                git_args.push(PathBuf::from(directory).into_os_string());
            }
            if args.next().is_some() {
                return Err(usage());
            }
            let route = product_os_vcs_client::discover(&git_args)?;
            println!(
                "{}",
                serde_json::json!({
                    "directory": route.directory,
                    "target_directory": route.target_directory,
                    "config_path": route.config_path,
                    "source": route.source,
                    "mode": route.mode(),
                })
            );
        }
        Some(action @ ("install" | "uninstall")) => {
            if args.next().as_deref() != Some(std::ffi::OsStr::new("--directory")) {
                return Err(usage());
            }
            let directory = PathBuf::from(args.next().ok_or_else(usage)?);
            if args.next().is_some() {
                return Err(usage());
            }
            if action == "install" {
                product_os_vcs_client::install(&directory)?;
                println!(
                    "Installed links in {}. Add this directory to PATH to enable the shim.",
                    directory.display()
                );
            } else {
                product_os_vcs_client::uninstall(&directory)?;
                println!("Removed client links from {}.", directory.display());
            }
        }
        _ => return Err(usage()),
    }
    Ok(())
}

fn usage() -> String {
    "usage: vcs-client explain [directory] | install --directory PATH | uninstall --directory PATH | bootstrap [--apply --expect ID] [directory] | coordination-status [directory] | sync [directory] | recover [--accept-head OID] [directory] | retry [--accept-head OID] [directory] | reconcile --dry-run [directory] | reconcile --apply --expect-git OID --expect-patchwork ID [directory] | reconcile --abandon --expect-operation ID [directory]"
        .into()
}
