use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const MANIFEST: &str = ".product-os-vcs-client-install.json";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Installation {
    version: u32,
    git: PathBuf,
    client: PathBuf,
}

fn absent(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

/// Install links to the sibling shim and management binaries in a user-selected directory.
/// Existing files are never replaced.
#[cfg(unix)]
pub fn install(directory: &Path) -> Result<(), String> {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let client = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|e| e.to_string())?;
    if client.file_name().is_none_or(|name| name != "vcs-client") {
        return Err("installation must be invoked from the vcs-client binary".into());
    }
    let git = client
        .parent()
        .ok_or("cannot locate client directory")?
        .join("git")
        .canonicalize()
        .map_err(|e| format!("cannot locate sibling git shim: {e}"))?;
    for path in [&client, &git] {
        let metadata = fs::metadata(path).map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
            return Err(format!("{} is not an executable file", path.display()));
        }
    }
    if client == git {
        return Err("shim and management binaries must be distinct".into());
    }
    fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let directory = directory.canonicalize().map_err(|e| e.to_string())?;
    let manifest = directory.join(MANIFEST);
    let links = [
        (directory.join("git"), &git),
        (directory.join("vcs-client"), &client),
    ];
    for path in [&manifest, &links[0].0, &links[1].0] {
        if !absent(path)? {
            return Err(format!("refusing to replace {}", path.display()));
        }
    }
    let data = serde_json::to_vec_pretty(&Installation {
        version: 1,
        git: git.clone(),
        client: client.clone(),
    })
    .map_err(|e| e.to_string())?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&manifest)
        .map_err(|e| e.to_string())?;
    if let Err(error) = file.write_all(&data).and_then(|_| file.sync_all()) {
        let _ = fs::remove_file(&manifest);
        return Err(error.to_string());
    }
    let mut created = Vec::new();
    for (link, target) in links {
        if let Err(error) = symlink(target, &link) {
            for path in created {
                let _ = fs::remove_file(path);
            }
            let _ = fs::remove_file(&manifest);
            return Err(format!("{}: {error}", link.display()));
        }
        created.push(link);
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn install(_: &Path) -> Result<(), String> {
    Err("installation is currently supported on Unix only".into())
}

/// Remove only the links recorded by this installation, after validating them.
pub fn uninstall(directory: &Path) -> Result<(), String> {
    let manifest = directory.join(MANIFEST);
    let metadata = fs::symlink_metadata(&manifest).map_err(|e| e.to_string())?;
    if !metadata.file_type().is_file() {
        return Err("installation manifest must be a regular file".into());
    }
    let installation: Installation =
        serde_json::from_slice(&fs::read(&manifest).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if installation.version != 1 {
        return Err("unsupported installation manifest".into());
    }
    let links = [
        (directory.join("git"), installation.git),
        (directory.join("vcs-client"), installation.client),
    ];
    for (link, target) in &links {
        if !absent(link)? && fs::read_link(link).ok().as_ref() != Some(target) {
            return Err(format!(
                "refusing to remove changed file {}",
                link.display()
            ));
        }
    }
    for (link, _) in links {
        if !absent(&link)? {
            fs::remove_file(link).map_err(|e| e.to_string())?;
        }
    }
    fs::remove_file(manifest).map_err(|e| e.to_string())
}
