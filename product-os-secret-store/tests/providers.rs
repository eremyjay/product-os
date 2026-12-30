#![cfg(unix)]
use product_os_secret_store::{Secret, SecretStore, StoreError};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

fn executable(path: &Path, source: &str) {
    fs::write(path, source).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}
fn config(path: &Path, value: serde_json::Value) {
    fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
}

#[test]
fn hardware_root_is_wrapped_and_unwrap_failure_is_closed() {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let secrets = dir.path().join("secrets");
    fs::create_dir(&secrets).unwrap();
    fs::set_permissions(&secrets, fs::Permissions::from_mode(0o700)).unwrap();
    let openssl = dir.path().join("mock-openssl");
    // This reversible test double exercises the subprocess boundary only.
    executable(&openssl, "#!/usr/bin/env python3\nimport sys\ndata=sys.stdin.buffer.read()\nsys.stdout.buffer.write(bytes(x ^ 0x5a for x in data))\n");
    let cfg = dir.path().join("config.json");
    config(
        &cfg,
        serde_json::json!({
            "backend":"hardware_file", "namespace":"test", "directory":secrets,
            "keyring_file":dir.path().join("keyring"),
            "hardware": {"wrapped_root_file":dir.path().join("wrapped"),
              "public_key_uri":"pkcs11:object=public;type=public",
              "private_key_uri":"pkcs11:object=private;type=private",
              "openssl":openssl, "provider":"pkcs11"}
        }),
    );
    SecretStore::initialize_hardware(&cfg).unwrap();
    assert!(SecretStore::initialize_hardware(&cfg).is_err());
    let store = SecretStore::open(&cfg).unwrap();
    store
        .put_new("token", &Secret::new(b"synthetic".to_vec()))
        .unwrap();
    assert_eq!(store.get("token").unwrap().expose(), b"synthetic");
    executable(&openssl, "#!/bin/sh\nexit 1\n");
    assert!(store.get("token").is_err());
}

#[test]
fn desktop_provider_works_with_managed_versions() {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let entries = dir.path().join("entries");
    let meta = dir.path().join("metadata");
    fs::create_dir(&entries).unwrap();
    fs::create_dir(&meta).unwrap();
    fs::set_permissions(&meta, fs::Permissions::from_mode(0o700)).unwrap();
    let tool = dir.path().join("secret-tool");
    let entries_literal = serde_json::to_string(entries.to_str().unwrap()).unwrap();
    executable(
        &tool,
        &format!(
            r#"#!/usr/bin/env python3
import sys, pathlib
root=pathlib.Path({entries_literal})
op=sys.argv[1]
name=sys.argv[-1]
path=root/name
if op=='store':
    path.write_bytes(sys.stdin.buffer.read())
elif op=='lookup':
    if not path.exists(): sys.exit(1)
    sys.stdout.buffer.write(path.read_bytes()+b'\n')
elif op=='clear':
    if not path.exists(): sys.exit(1)
    path.unlink()
else: sys.exit(1)
"#
        ),
    );
    let cfg = dir.path().join("config.json");
    config(
        &cfg,
        serde_json::json!({
            "backend":"linux_secret_service",
            "service":{"executable":tool,"service":"test","lock_directory":dir.path()},
            "lifecycle":{"directory":meta}
        }),
    );
    let store = SecretStore::open(&cfg).unwrap();
    store
        .put_new("token", &Secret::new(vec![0, 10, 255]))
        .unwrap();
    store.put("token", &Secret::new(b"next".to_vec())).unwrap();
    assert_eq!(
        store.get_version("token", 1).unwrap().expose(),
        &[0, 10, 255]
    );
    assert_eq!(store.get("token").unwrap().expose(), b"next");
    store.delete("token").unwrap();
    assert!(matches!(store.get("token"), Err(StoreError::NotFound)));
}

#[test]
fn remote_providers_require_https_and_private_token_files() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("config.json");
    for backend in [
        serde_json::json!({"backend":"hashicorp_vault","vault":{"address":"http://localhost:8200","mount":"secret","prefix":"test","token_file":"/tmp/token"}}),
        serde_json::json!({"backend":"azure_key_vault","vault":{"address":"http://localhost:8200","namespace":"test","token_file":"/tmp/token"}}),
    ] {
        config(&cfg, backend);
        assert!(matches!(SecretStore::open(&cfg), Err(StoreError::Invalid)));
    }
}
