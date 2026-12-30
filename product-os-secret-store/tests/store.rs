use product_os_secret_store::{Secret, SecretStore, StoreError};
use std::{fs, path::Path, sync::Arc, thread};

#[cfg(unix)]
fn private_file(path: &Path, bytes: &[u8]) {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap();
    file.write_all(bytes).unwrap();
}

#[cfg(unix)]
fn fixture() -> (tempfile::TempDir, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let secrets = dir.path().join("secrets");
    fs::create_dir(&secrets).unwrap();
    fs::set_permissions(&secrets, fs::Permissions::from_mode(0o700)).unwrap();
    let root = dir.path().join("root");
    private_file(&root, &[42; 32]);
    let config = dir.path().join("config.json");
    fs::write(
        &config,
        serde_json::to_vec(&serde_json::json!({
            "backend": "encrypted_file", "namespace": "test",
            "directory": secrets, "root_key_file": root, "keyring_file": dir.path().join("keyring")
        }))
        .unwrap(),
    )
    .unwrap();
    (dir, config)
}

#[cfg(unix)]
#[test]
fn encrypted_roundtrip_and_scope_binding() {
    let (dir, config) = fixture();
    let store = SecretStore::open(&config).unwrap();
    let value = b"synthetic credential for testing";
    store.put("first", &Secret::new(value.to_vec())).unwrap();
    let first = dir.path().join("secrets/first.json");
    let ciphertext = fs::read(&first).unwrap();
    assert!(!ciphertext.windows(value.len()).any(|w| w == value));
    assert_eq!(store.get("first").unwrap().expose(), value);
    fs::copy(&first, dir.path().join("secrets/second.json")).unwrap();
    assert!(store.get("second").is_err());
    assert!(matches!(store.get("../first"), Err(StoreError::Invalid)));
    store.delete("first").unwrap();
    assert!(matches!(store.get("first"), Err(StoreError::NotFound)));
}

#[cfg(unix)]
#[test]
fn wrong_root_and_insecure_root_fail_closed() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, config) = fixture();
    let store = SecretStore::open(&config).unwrap();
    store.put("first", &Secret::new(b"test".to_vec())).unwrap();
    fs::write(dir.path().join("root"), [43; 32]).unwrap();
    assert!(store.get("first").is_err());
    fs::set_permissions(dir.path().join("root"), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(SecretStore::open(&config).is_err());
}

#[cfg(unix)]
#[test]
fn concurrent_writers_preserve_keyring() {
    let (_dir, config) = fixture();
    let store = Arc::new(SecretStore::open(&config).unwrap());
    let threads: Vec<_> = (0..8)
        .map(|n| {
            let store = Arc::clone(&store);
            thread::spawn(move || {
                store
                    .put(&format!("item-{n}"), &Secret::new(vec![n]))
                    .unwrap()
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let reopened = SecretStore::open(&config).unwrap();
    for n in 0..8 {
        assert_eq!(reopened.get(&format!("item-{n}")).unwrap().expose(), &[n]);
    }
}

#[cfg(unix)]
#[test]
fn systemd_credentials_are_read_only() {
    let dir = tempfile::tempdir().unwrap();
    private_file(&dir.path().join("token"), b"synthetic");
    let config = dir.path().join("config.json");
    fs::write(
        &config,
        serde_json::to_vec(&serde_json::json!({
            "backend": "systemd_credentials", "directory": dir.path()
        }))
        .unwrap(),
    )
    .unwrap();
    let store = SecretStore::open(&config).unwrap();
    assert_eq!(store.get("token").unwrap().expose(), b"synthetic");
    assert!(matches!(
        store.put("token", &Secret::new(vec![1])),
        Err(StoreError::ReadOnly)
    ));
    assert!(matches!(store.delete("token"), Err(StoreError::ReadOnly)));
}

#[cfg(unix)]
#[test]
fn missing_keyring_cannot_be_reinitialized_over_existing_secrets() {
    let (dir, config) = fixture();
    let store = SecretStore::open(&config).unwrap();
    store.put("first", &Secret::new(b"test".to_vec())).unwrap();
    fs::remove_file(dir.path().join("keyring")).unwrap();
    assert!(store.get("first").is_err());
    assert!(store.put("second", &Secret::new(b"test".to_vec())).is_err());
    assert!(!dir.path().join("keyring").exists());
}

#[cfg(unix)]
#[test]
fn concurrent_create_never_replaces_an_existing_secret() {
    let (_dir, config) = fixture();
    let store = Arc::new(SecretStore::open(&config).unwrap());
    let threads: Vec<_> = (0..8)
        .map(|n| {
            let store = Arc::clone(&store);
            thread::spawn(move || (n, store.put_new("shared", &Secret::new(vec![n]))))
        })
        .collect();
    let mut winner = None;
    for thread in threads {
        let (n, result) = thread.join().unwrap();
        match result {
            Ok(()) => assert!(winner.replace(n).is_none()),
            Err(StoreError::Exists) => {}
            Err(error) => panic!("Unexpected error: {error}"),
        }
    }
    assert_eq!(store.get("shared").unwrap().expose(), &[winner.unwrap()]);
}

#[cfg(unix)]
fn lifecycle_fixture() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let (dir, raw_config) = fixture();
    let meta = dir.path().join("lifecycle");
    fs::create_dir(&meta).unwrap();
    fs::set_permissions(&meta, fs::Permissions::from_mode(0o700)).unwrap();
    let mut config: serde_json::Value =
        serde_json::from_slice(&fs::read(&raw_config).unwrap()).unwrap();
    config["lifecycle"] = serde_json::json!({"directory": meta});
    let managed = dir.path().join("managed.json");
    fs::write(&managed, serde_json::to_vec(&config).unwrap()).unwrap();
    (dir, raw_config, managed)
}

#[cfg(unix)]
#[test]
fn lifecycle_versions_rollback_expiry_and_audit() {
    use product_os_secret_store::SecretPolicy;
    let (dir, raw, managed) = lifecycle_fixture();
    let original = SecretStore::open(&raw).unwrap();
    original
        .put_new("token", &Secret::new(b"first".to_vec()))
        .unwrap();
    let store = SecretStore::open(&managed).unwrap();
    store.adopt("token").unwrap();
    store
        .put("token", &Secret::new(b"second".to_vec()))
        .unwrap();
    assert_eq!(store.get_version("token", 1).unwrap().expose(), b"first");
    store.rollback("token", 1).unwrap();
    assert_eq!(store.get("token").unwrap().expose(), b"first");
    assert_eq!(store.list().unwrap()[0].current_version, 3);
    store
        .set_policy(
            "token",
            SecretPolicy {
                ttl_seconds: Some(3600),
                ..Default::default()
            },
        )
        .unwrap();
    let metadata = dir.path().join("lifecycle/meta-token.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&fs::read(&metadata).unwrap()).unwrap();
    data["versions"][2]["expires_at"] = 1.into();
    fs::write(&metadata, serde_json::to_vec(&data).unwrap()).unwrap();
    assert!(matches!(store.get("token"), Err(StoreError::Expired)));
    store
        .rotate_with("token", |_| Ok(Secret::new(b"third".to_vec())))
        .unwrap();
    assert_eq!(store.get("token").unwrap().expose(), b"third");
    store.delete("token").unwrap();
    assert!(store.list().unwrap().is_empty());
    assert_eq!(original.get("token").unwrap().expose(), b"first");
    let audit = fs::read_to_string(dir.path().join("lifecycle/.audit.jsonl")).unwrap();
    assert!(audit.contains("rollback") && audit.contains("failure"));
    assert!(!audit.contains("first") && !audit.contains("second") && !audit.contains("third"));
}

#[cfg(unix)]
#[test]
fn automatic_rotation_is_explicit_and_idempotent() {
    use product_os_secret_store::SecretPolicy;
    let (dir, _, managed) = lifecycle_fixture();
    let store = SecretStore::open(&managed).unwrap();
    store
        .put_new("token", &Secret::new(b"old".to_vec()))
        .unwrap();
    assert!(store.rotate_due().unwrap().is_empty());
    store
        .set_policy(
            "token",
            SecretPolicy {
                ttl_seconds: Some(100),
                rotation_seconds: Some(10),
                generate_token: true,
                ..Default::default()
            },
        )
        .unwrap();
    let metadata = dir.path().join("lifecycle/meta-token.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&fs::read(&metadata).unwrap()).unwrap();
    data["versions"][0]["created_at"] = 1.into();
    fs::write(metadata, serde_json::to_vec(&data).unwrap()).unwrap();
    assert_eq!(store.rotate_due().unwrap(), vec!["token"]);
    assert_eq!(store.get("token").unwrap().expose().len(), 64);
    assert!(store.rotate_due().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn recovery_removes_orphans_but_preserves_committed_versions() {
    let (dir, raw, managed) = lifecycle_fixture();
    let original = SecretStore::open(&raw).unwrap();
    let store = SecretStore::open(&managed).unwrap();
    store
        .put_new("token", &Secret::new(b"current".to_vec()))
        .unwrap();
    let meta_path = dir.path().join("lifecycle/meta-token.json");
    let meta: serde_json::Value = serde_json::from_slice(&fs::read(meta_path).unwrap()).unwrap();
    let committed = meta["versions"][0]["reference"].as_str().unwrap();
    let orphan = format!("__posv_{}", "a".repeat(48));
    original
        .put_new(&orphan, &Secret::new(b"orphan".to_vec()))
        .unwrap();
    for reference in [committed, &orphan] {
        fs::write(
            dir.path()
                .join(format!("lifecycle/.pending-{reference}.json")),
            serde_json::to_vec(&serde_json::json!({"name":"token", "reference":reference}))
                .unwrap(),
        )
        .unwrap();
    }
    assert_eq!(store.recover().unwrap(), 2);
    assert_eq!(store.get("token").unwrap().expose(), b"current");
    assert!(matches!(original.get(&orphan), Err(StoreError::NotFound)));
    assert_eq!(store.recover().unwrap(), 0);
}

#[cfg(unix)]
#[test]
fn recovery_finishes_an_interrupted_delete() {
    let (dir, _, managed) = lifecycle_fixture();
    let store = SecretStore::open(&managed).unwrap();
    store
        .put_new("token", &Secret::new(b"first".to_vec()))
        .unwrap();
    store
        .put("token", &Secret::new(b"second".to_vec()))
        .unwrap();
    let metadata: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.path().join("lifecycle/meta-token.json")).unwrap())
            .unwrap();
    let reference = metadata["versions"][1]["reference"].as_str().unwrap();
    let path = dir.path().join(format!("secrets/{reference}.json"));
    let saved = dir.path().join("saved-version");
    fs::rename(&path, &saved).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(matches!(
        store.delete("token"),
        Err(StoreError::Unavailable)
    ));
    assert!(matches!(store.get("token"), Err(StoreError::NotFound)));
    fs::remove_dir(&path).unwrap();
    fs::rename(&saved, &path).unwrap();
    assert_eq!(store.recover().unwrap(), 1);
    assert_eq!(store.recover().unwrap(), 0);
    assert!(store.list().unwrap().is_empty());
    assert!(!path.exists());
}

#[cfg(unix)]
#[test]
fn read_only_provider_does_not_change_lifecycle_metadata() {
    let (dir, _, managed) = lifecycle_fixture();
    let store = SecretStore::open(&managed).unwrap();
    store
        .put_new("token", &Secret::new(b"current".to_vec()))
        .unwrap();
    let mut config: serde_json::Value =
        serde_json::from_slice(&fs::read(&managed).unwrap()).unwrap();
    config = serde_json::json!({
        "backend": "systemd_credentials",
        "directory": dir.path(),
        "lifecycle": config["lifecycle"],
    });
    let read_only = dir.path().join("read-only.json");
    fs::write(&read_only, serde_json::to_vec(&config).unwrap()).unwrap();
    let read_only = SecretStore::open(&read_only).unwrap();
    assert!(matches!(
        read_only.delete("token"),
        Err(StoreError::ReadOnly)
    ));
    assert!(matches!(
        read_only.put_new("new", &Secret::new(b"value".to_vec())),
        Err(StoreError::ReadOnly)
    ));
    assert_eq!(store.get("token").unwrap().expose(), b"current");
    assert_eq!(store.recover().unwrap(), 0);
}

#[cfg(unix)]
#[test]
fn scheduled_external_issuer_preserves_current_on_failure() {
    use product_os_secret_store::SecretPolicy;
    use std::os::unix::fs::PermissionsExt;
    let (dir, _, managed) = lifecycle_fixture();
    let store = SecretStore::open(&managed).unwrap();
    store
        .put_new("credential", &Secret::new(b"old".to_vec()))
        .unwrap();
    let issuer = dir.path().join("issuer");
    fs::write(&issuer, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&issuer, fs::Permissions::from_mode(0o700)).unwrap();
    store
        .set_policy(
            "credential",
            SecretPolicy {
                rotation_seconds: Some(1),
                issuer: Some(issuer.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    let metadata = dir.path().join("lifecycle/meta-credential.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&fs::read(&metadata).unwrap()).unwrap();
    data["versions"][0]["created_at"] = 1.into();
    fs::write(metadata, serde_json::to_vec(&data).unwrap()).unwrap();
    assert!(store.rotate_due().is_err());
    assert_eq!(store.get("credential").unwrap().expose(), b"old");
    fs::write(
        &issuer,
        r#"#!/usr/bin/env python3
import sys, json, base64
value=base64.b64decode(json.load(sys.stdin)["current"])
print(json.dumps({"value":base64.b64encode(value+b"-new").decode()}))
"#,
    )
    .unwrap();
    assert_eq!(store.rotate_due().unwrap(), vec!["credential"]);
    assert_eq!(store.get("credential").unwrap().expose(), b"old-new");
}
