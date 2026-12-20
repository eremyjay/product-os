#![cfg(feature = "web")]

use product_os_models::web::{
    select_variant, validate_manifest, WebModelManifest, WEB_MANIFEST_SCHEMA_VERSION,
};

#[test]
fn checked_in_runtime_manifests_parse_and_validate() {
    for json in [
        include_str!("../examples/web/manifest-webllm.json"),
        include_str!("../examples/web/manifest-transformers-js.json"),
        include_str!("../examples/web/manifest-onnx-runtime-web.json"),
    ] {
        let manifest: WebModelManifest = serde_json::from_str(json).expect("manifest parses");
        validate_manifest(&manifest).expect("manifest validates");
        let serialized = serde_json::to_value(&manifest).expect("manifest serializes");
        let reparsed: WebModelManifest = serde_json::from_value(serialized).expect("round trip");
        assert_eq!(manifest, reparsed);
    }
}

#[test]
fn validation_collects_schema_and_variant_errors() {
    let mut manifest: WebModelManifest =
        serde_json::from_str(include_str!("../examples/web/manifest-webllm.json")).unwrap();
    manifest.schema_version = WEB_MANIFEST_SCHEMA_VERSION + 1;
    manifest.variants[0].id.clear();
    manifest.variants[0].assets.clear();
    let error = validate_manifest(&manifest).unwrap_err();
    assert!(error
        .issues
        .iter()
        .any(|issue| issue.path == "schema_version"));
    assert!(error
        .issues
        .iter()
        .any(|issue| issue.path == "variants[0].id"));
    assert!(error
        .issues
        .iter()
        .any(|issue| issue.path == "variants[0].assets"));
}

#[test]
fn unknown_runtime_ids_round_trip_for_forward_compatibility() {
    let mut manifest: WebModelManifest =
        serde_json::from_str(include_str!("../examples/web/manifest-webllm.json")).unwrap();
    manifest.variants[0].runtime = "future-runtime".into();
    validate_manifest(&manifest).unwrap();
    let json = serde_json::to_string(&manifest).unwrap();
    assert!(json.contains("future-runtime"));
}

#[test]
fn validation_rejects_secret_asset_urls_and_parent_paths() {
    let mut manifest: WebModelManifest =
        serde_json::from_str(include_str!("../examples/web/manifest-webllm.json")).unwrap();
    manifest.variants[0].assets[0].location =
        "https://user:pass@example.test/model?access_token=secret".into();
    let error = validate_manifest(&manifest).unwrap_err();
    assert!(error
        .issues
        .iter()
        .any(|issue| issue.path == "variants[0].assets[0].location"));

    manifest.variants[0].assets[0].location = "../outside/model.onnx".into();
    let error = validate_manifest(&manifest).unwrap_err();
    assert!(error
        .issues
        .iter()
        .any(|issue| issue.path == "variants[0].assets[0].location"));
}

#[test]
fn variant_selection_respects_runtime_and_declared_providers() {
    let manifest: WebModelManifest =
        serde_json::from_str(include_str!("../examples/web/manifest-webllm.json")).unwrap();
    assert_eq!(
        select_variant(&manifest, "webllm", &["webgpu"]).unwrap().id,
        "webllm-qwen2.5-0.5b-q4f16"
    );
    assert!(select_variant(&manifest, "webllm", &["wasm"]).is_none());
    assert!(select_variant(&manifest, "future-runtime", &["webgpu"]).is_none());
}
