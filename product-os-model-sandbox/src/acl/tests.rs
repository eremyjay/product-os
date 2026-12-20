//! Unit tests for ACL rules.

use super::*;
use crate::acl::loader::ConfigFormat;
use crate::acl::port::{PortAcl, PortAclEvaluator, PortRange, PortVerdict};
use crate::config::environment::{EnvOverride, EnvironmentConfig};
use crate::executor::process::{build_env_filter, resolve_command_path};
use crate::state::{AuditCategory, AuditEntry, SandboxState};
use crate::workspace::session::{SessionDir, SessionDirConfig};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// 1. AclEvaluator tests
// ---------------------------------------------------------------------------

fn make_rule(pattern: &str, expires: Option<chrono::DateTime<Utc>>) -> AclRule {
    AclRule {
        pattern: parse_pattern(pattern).unwrap(),
        expires,
        active_hours: None,
        source_file: Some(pattern.to_string()),
    }
}

#[test]
fn acl_evaluator_empty_returns_default_deny() {
    let eval = AclEvaluator {
        allow_patterns: vec![],
        deny_patterns: vec![],
    };
    assert!(matches!(eval.evaluate("anything"), AclVerdict::DefaultDeny));
}

#[test]
fn acl_evaluator_deny_rule_matches_returns_deny() {
    let eval = AclEvaluator {
        allow_patterns: vec![],
        deny_patterns: vec![make_rule("/etc/shadow", None)],
    };
    let v = eval.evaluate("/etc/shadow");
    assert!(matches!(v, AclVerdict::Deny { .. }));
}

#[test]
fn acl_evaluator_allow_rule_matches_returns_allow() {
    let eval = AclEvaluator {
        allow_patterns: vec![make_rule("/tmp/foo", None)],
        deny_patterns: vec![],
    };
    let v = eval.evaluate("/tmp/foo");
    assert!(matches!(v, AclVerdict::Allow { .. }));
}

#[test]
fn acl_evaluator_deny_overrides_allow_same_pattern() {
    let rule = make_rule("/etc/passwd", None);
    let eval = AclEvaluator {
        allow_patterns: vec![rule.clone()],
        deny_patterns: vec![rule],
    };
    let v = eval.evaluate("/etc/passwd");
    assert!(matches!(v, AclVerdict::Deny { .. }));
}

#[test]
fn acl_evaluator_multiple_patterns_first_deny_wins() {
    let eval = AclEvaluator {
        allow_patterns: vec![make_rule("/tmp/*", None), make_rule("/var/*", None)],
        deny_patterns: vec![
            make_rule("/tmp/secret", None),
            make_rule("/var/secret", None),
        ],
    };
    assert!(matches!(
        eval.evaluate("/tmp/secret"),
        AclVerdict::Deny { .. }
    ));
    assert!(matches!(
        eval.evaluate("/var/secret"),
        AclVerdict::Deny { .. }
    ));
    assert!(matches!(
        eval.evaluate("/tmp/public"),
        AclVerdict::Allow { .. }
    ));
}

#[test]
fn acl_evaluator_expired_deny_rule_skipped() {
    let expired = Utc::now() - Duration::hours(1);
    let eval = AclEvaluator {
        allow_patterns: vec![],
        deny_patterns: vec![make_rule("/denied", Some(expired))],
    };
    assert!(matches!(eval.evaluate("/denied"), AclVerdict::DefaultDeny));
}

#[test]
fn acl_evaluator_expired_allow_rule_skipped() {
    let expired = Utc::now() - Duration::hours(1);
    let eval = AclEvaluator {
        allow_patterns: vec![make_rule("/allowed", Some(expired))],
        deny_patterns: vec![],
    };
    assert!(matches!(eval.evaluate("/allowed"), AclVerdict::DefaultDeny));
}

// ---------------------------------------------------------------------------
// 2. Pattern tests
// ---------------------------------------------------------------------------

#[test]
fn pattern_exact_matches_exactly() {
    let p = parse_pattern("exact").unwrap();
    assert!(p.matches("exact"));
}

#[test]
fn pattern_exact_does_not_match_partial() {
    let p = parse_pattern("exact").unwrap();
    assert!(!p.matches("exact_extra"));
    assert!(!p.matches("pre_exact"));
}

#[test]
fn pattern_glob_matches_wildcards() {
    let p = parse_pattern("/tmp/*").unwrap();
    assert!(p.matches("/tmp/foo"));
    assert!(p.matches("/tmp/bar"));
    assert!(!p.matches("/tmp"));
}

#[test]
fn pattern_glob_question_mark() {
    let p = parse_pattern("file?.txt").unwrap();
    assert!(p.matches("file1.txt"));
    assert!(p.matches("fileA.txt"));
    assert!(!p.matches("file.txt"));
}

#[test]
fn pattern_regex_matches() {
    let p = parse_pattern("/^foo[0-9]+$/").unwrap();
    assert!(p.matches("foo123"));
    assert!(p.matches("foo0"));
}

#[test]
fn pattern_regex_does_not_match_non_matching() {
    let p = parse_pattern("/^foo[0-9]+$/").unwrap();
    assert!(!p.matches("foo"));
    assert!(!p.matches("bar123"));
}

#[test]
fn parse_pattern_detects_exact_glob_regex() {
    let exact = parse_pattern("plain").unwrap();
    assert!(matches!(exact, Pattern::Exact(_)));

    let glob = parse_pattern("/tmp/*").unwrap();
    assert!(matches!(glob, Pattern::Glob(_)));

    let regex = parse_pattern("/^a+$/").unwrap();
    assert!(matches!(regex, Pattern::Regex(_)));
}

// ---------------------------------------------------------------------------
// 3. PortAcl tests
// ---------------------------------------------------------------------------

#[test]
fn port_range_single_contains_exact_port() {
    let r = PortRange::Single(8080);
    assert!(r.contains(8080));
}

#[test]
fn port_range_single_does_not_contain_other() {
    let r = PortRange::Single(8080);
    assert!(!r.contains(8081));
}

#[test]
fn port_range_range_contains_within_bounds() {
    let r = PortRange::Range {
        from: 8000,
        to: 9000,
    };
    assert!(r.contains(8000));
    assert!(r.contains(8500));
    assert!(r.contains(9000));
}

#[test]
fn port_range_range_does_not_contain_outside() {
    let r = PortRange::Range {
        from: 8000,
        to: 9000,
    };
    assert!(!r.contains(7999));
    assert!(!r.contains(9001));
}

#[test]
fn port_acl_evaluator_deny_overrides_allow() {
    let acl = PortAcl {
        allow: Some(vec![PortRange::Range { from: 80, to: 443 }]),
        deny: Some(vec![PortRange::Single(443)]),
    };
    let eval = PortAclEvaluator::new(&acl);
    assert_eq!(eval.evaluate(443), PortVerdict::Deny);
    assert_eq!(eval.evaluate(80), PortVerdict::Allow);
}

#[test]
fn port_acl_evaluator_empty_whitelist_default_deny() {
    let acl = PortAcl {
        allow: None,
        deny: None,
    };
    let eval = PortAclEvaluator::new(&acl);
    assert_eq!(eval.evaluate(80), PortVerdict::DefaultDeny);
}

#[test]
fn port_acl_merge_concatenates_vecs() {
    let a = PortAcl {
        allow: Some(vec![PortRange::Single(80)]),
        deny: Some(vec![PortRange::Single(22)]),
    };
    let b = PortAcl {
        allow: Some(vec![PortRange::Single(443)]),
        deny: Some(vec![PortRange::Single(23)]),
    };
    let merged = a.merge(b);
    let allow = merged.allow.unwrap();
    assert_eq!(allow.len(), 2);
    assert!(allow.iter().any(|r| matches!(r, PortRange::Single(80))));
    assert!(allow.iter().any(|r| matches!(r, PortRange::Single(443))));
    let deny = merged.deny.unwrap();
    assert_eq!(deny.len(), 2);
}

// ---------------------------------------------------------------------------
// 4. AccessControlList tests
// ---------------------------------------------------------------------------

#[test]
fn access_control_list_merge_concatenates_allow_deny() {
    let a = AccessControlList {
        allow: Some(vec!["a".into()]),
        deny: Some(vec!["x".into()]),
        default: None,
    };
    let b = AccessControlList {
        allow: Some(vec!["b".into()]),
        deny: Some(vec!["y".into()]),
        default: None,
    };
    let merged = a.merge(b);
    assert_eq!(merged.allow.as_ref().unwrap(), &["a", "b"]);
    assert_eq!(merged.deny.as_ref().unwrap(), &["x", "y"]);
}

#[test]
fn access_control_list_default_override_works() {
    let a = AccessControlList {
        allow: None,
        deny: None,
        default: Some(AclDefault::Allow),
    };
    let b = AccessControlList {
        allow: None,
        deny: None,
        default: Some(AclDefault::Deny),
    };
    let merged = a.merge(b);
    assert_eq!(merged.default, Some(AclDefault::Deny));
}

// ---------------------------------------------------------------------------
// 5. AclEvaluator evaluate_path tests (symlink protection)
// ---------------------------------------------------------------------------

#[test]
fn evaluate_path_resolve_symlinks_false_does_not_resolve() {
    let eval = AclEvaluator {
        allow_patterns: vec![make_rule("/allowed/path", None)],
        deny_patterns: vec![make_rule("/denied/path", None)],
    };
    let v = eval.evaluate_path("/some/nonexistent/path", false);
    assert!(matches!(v, AclVerdict::DefaultDeny));
}

#[cfg(unix)]
#[test]
fn evaluate_path_resolve_symlinks_true_checks_canonical_path() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let real_path = dir.path().join("real");
    std::fs::write(&real_path, "content").unwrap();
    let link_path = dir.path().join("link");
    symlink(&real_path, &link_path).unwrap();

    let canonical_real = std::fs::canonicalize(&real_path).unwrap();
    let canonical_real_str = canonical_real.to_string_lossy();
    let link_str = link_path.to_string_lossy();

    let eval = AclEvaluator {
        allow_patterns: vec![],
        deny_patterns: vec![make_rule(&canonical_real_str, None)],
    };

    let v = eval.evaluate_path(&link_str, true);
    assert!(matches!(v, AclVerdict::Deny { .. }));
}

// ---------------------------------------------------------------------------
// 6. ConfigFormat tests (from loader.rs)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct SimpleConfig {
    name: String,
    count: u32,
}

#[test]
fn config_format_from_extension_maps_correctly() {
    assert_eq!(
        ConfigFormat::from_extension("toml"),
        Some(ConfigFormat::Toml)
    );
    assert_eq!(
        ConfigFormat::from_extension("yaml"),
        Some(ConfigFormat::Yaml)
    );
    assert_eq!(
        ConfigFormat::from_extension("yml"),
        Some(ConfigFormat::Yaml)
    );
    assert_eq!(
        ConfigFormat::from_extension("json"),
        Some(ConfigFormat::Json)
    );
    assert_eq!(ConfigFormat::from_extension("xml"), None);
}

#[test]
fn config_format_serialize_deserialize_roundtrip_toml() {
    let cfg = SimpleConfig {
        name: "test".into(),
        count: 42,
    };
    let s = ConfigFormat::Toml.serialize(&cfg).unwrap();
    let parsed: SimpleConfig = ConfigFormat::Toml.deserialize(&s).unwrap();
    assert_eq!(parsed, cfg);
}

#[test]
fn config_format_serialize_deserialize_roundtrip_yaml() {
    let cfg = SimpleConfig {
        name: "test".into(),
        count: 42,
    };
    let s = ConfigFormat::Yaml.serialize(&cfg).unwrap();
    let parsed: SimpleConfig = ConfigFormat::Yaml.deserialize(&s).unwrap();
    assert_eq!(parsed, cfg);
}

#[test]
fn config_format_serialize_deserialize_roundtrip_json() {
    let cfg = SimpleConfig {
        name: "test".into(),
        count: 42,
    };
    let s = ConfigFormat::Json.serialize(&cfg).unwrap();
    let parsed: SimpleConfig = ConfigFormat::Json.deserialize(&s).unwrap();
    assert_eq!(parsed, cfg);
}

#[test]
fn config_format_deserialize_from_toml_string() {
    let s = r#"name = "foo"
count = 10"#;
    let parsed: SimpleConfig = ConfigFormat::Toml.deserialize(s).unwrap();
    assert_eq!(parsed.name, "foo");
    assert_eq!(parsed.count, 10);
}

#[test]
fn config_format_deserialize_from_yaml_string() {
    let s = "name: foo\ncount: 10";
    let parsed: SimpleConfig = ConfigFormat::Yaml.deserialize(s).unwrap();
    assert_eq!(parsed.name, "foo");
    assert_eq!(parsed.count, 10);
}

#[test]
fn config_format_deserialize_from_json_string() {
    let s = r#"{"name":"foo","count":10}"#;
    let parsed: SimpleConfig = ConfigFormat::Json.deserialize(s).unwrap();
    assert_eq!(parsed.name, "foo");
    assert_eq!(parsed.count, 10);
}

// ---------------------------------------------------------------------------
// 7. SessionDir tests
// ---------------------------------------------------------------------------

#[test]
fn session_dir_create_with_default_config_creates_temp_dir() {
    let config = SessionDirConfig::default();
    let session = SessionDir::new(&config).unwrap();
    assert!(session.path().exists());
    assert!(session.path().is_dir());
}

#[test]
fn session_dir_write_and_read_file_roundtrip() {
    let config = SessionDirConfig::default();
    let session = SessionDir::new(&config).unwrap();
    session.write_file("test.txt", "hello world").unwrap();
    let content = session.read_file("test.txt").unwrap();
    assert_eq!(content, "hello world");
}

#[test]
fn session_dir_path_traversal_rejected() {
    let config = SessionDirConfig::default();
    let session = SessionDir::new(&config).unwrap();
    let err = session.write_file("../escape", "x").unwrap_err();
    assert!(matches!(err, crate::error::SandboxError::Execution(_)));
}

#[test]
fn session_dir_size_limit_enforcement() {
    let config = SessionDirConfig {
        root_path: None,
        temp_base: None,
        prefix: None,
        persist: None,
        max_size_mb: Some(1), // 1 MB
    };
    let session = SessionDir::new(&config).unwrap();
    let large = "x".repeat(2 * 1024 * 1024); // 2 MB
    let err = session.write_file("big.txt", &large).unwrap_err();
    assert!(matches!(
        err,
        crate::error::SandboxError::ConfigValidation(_)
    ));
}

#[test]
fn session_dir_persist_prevents_cleanup() {
    let config = SessionDirConfig {
        root_path: None,
        temp_base: None,
        prefix: Some("sandbox-persist-test-".into()),
        persist: Some(true),
        max_size_mb: None,
    };
    let session = SessionDir::new(&config).unwrap();
    let path = session.path().to_path_buf();
    session.write_file("keep.txt", "data").unwrap();
    drop(session);
    assert!(path.exists());
    assert!(path.join("keep.txt").exists());
}

#[test]
fn session_dir_list_files_works() {
    let config = SessionDirConfig::default();
    let session = SessionDir::new(&config).unwrap();
    session.write_file("a.txt", "a").unwrap();
    session.write_file("b.txt", "b").unwrap();
    std::fs::create_dir_all(session.path().join("sub")).unwrap();
    session.write_file("sub/c.txt", "c").unwrap();
    let files = session.list_files().unwrap();
    assert!(files.contains(&"a.txt".to_string()));
    assert!(files.contains(&"b.txt".to_string()));
    assert!(files.contains(&"sub/c.txt".to_string()));
}

// ---------------------------------------------------------------------------
// 8. SandboxState tests
// ---------------------------------------------------------------------------

#[test]
fn sandbox_state_new_has_unique_uuid() {
    let a = SandboxState::new();
    let b = SandboxState::new();
    assert_ne!(a.id, b.id);
}

#[test]
fn sandbox_state_log_entry_appends() {
    let mut state = SandboxState::new();
    state.log_entry(AuditEntry {
        timestamp: Utc::now(),
        category: AuditCategory::Command,
        target: "echo".into(),
        verdict: "allow".into(),
        detail: None,
        source_file: None,
    });
    assert_eq!(state.audit_log.len(), 1);
    state.log_entry(AuditEntry {
        timestamp: Utc::now(),
        category: AuditCategory::FileRead,
        target: "/tmp/x".into(),
        verdict: "allow".into(),
        detail: None,
        source_file: None,
    });
    assert_eq!(state.audit_log.len(), 2);
}

#[test]
fn sandbox_state_stats_default_to_zero() {
    let state = SandboxState::new();
    assert_eq!(state.stats.commands_allowed, 0);
    assert_eq!(state.stats.commands_denied, 0);
    assert_eq!(state.stats.files_read, 0);
    assert_eq!(state.stats.files_written, 0);
}

// ---------------------------------------------------------------------------
// 9. Environment config tests (build_env_filter)
// ---------------------------------------------------------------------------

#[test]
fn build_env_filter_with_allow_patterns() {
    unsafe {
        std::env::set_var("__ACL_TEST_ALLOW_FOO", "foo_val");
        std::env::set_var("__ACL_TEST_ALLOW_BAR", "bar_val");
        std::env::set_var("__ACL_TEST_ALLOW_OTHER", "other_val");
    }

    let config = EnvironmentConfig {
        default: None,
        allow: Some(vec![
            "__ACL_TEST_ALLOW_FOO".into(),
            "__ACL_TEST_ALLOW_BAR".into(),
        ]),
        deny: None,
        set: None,
    };

    let result = build_env_filter(&config);
    assert_eq!(
        result.get("__ACL_TEST_ALLOW_FOO"),
        Some(&"foo_val".to_string())
    );
    assert_eq!(
        result.get("__ACL_TEST_ALLOW_BAR"),
        Some(&"bar_val".to_string())
    );
    assert!(!result.contains_key("__ACL_TEST_ALLOW_OTHER"));

    unsafe {
        std::env::remove_var("__ACL_TEST_ALLOW_FOO");
        std::env::remove_var("__ACL_TEST_ALLOW_BAR");
        std::env::remove_var("__ACL_TEST_ALLOW_OTHER");
    }
}

#[test]
fn build_env_filter_with_deny_patterns() {
    unsafe {
        std::env::set_var("__ACL_TEST_DENY_SECRET", "secret_val");
        std::env::set_var("__ACL_TEST_DENY_PUBLIC", "public_val");
    }

    let config = EnvironmentConfig {
        default: None,
        allow: None,
        deny: Some(vec!["__ACL_TEST_DENY_SECRET".into()]),
        set: None,
    };

    let result = build_env_filter(&config);
    assert!(!result.contains_key("__ACL_TEST_DENY_SECRET"));
    assert_eq!(
        result.get("__ACL_TEST_DENY_PUBLIC"),
        Some(&"public_val".to_string())
    );

    unsafe {
        std::env::remove_var("__ACL_TEST_DENY_SECRET");
        std::env::remove_var("__ACL_TEST_DENY_PUBLIC");
    }
}

#[test]
fn build_env_filter_with_set_overrides() {
    unsafe {
        std::env::set_var("__ACL_TEST_OVERRIDE_ORIG", "original");
    }

    let config = EnvironmentConfig {
        default: None,
        allow: None,
        deny: None,
        set: Some(vec![EnvOverride {
            name: "__ACL_TEST_OVERRIDE_ORIG".into(),
            value: "overridden".into(),
        }]),
    };

    let result = build_env_filter(&config);
    assert_eq!(
        result.get("__ACL_TEST_OVERRIDE_ORIG"),
        Some(&"overridden".to_string())
    );

    unsafe {
        std::env::remove_var("__ACL_TEST_OVERRIDE_ORIG");
    }
}

// ---------------------------------------------------------------------------
// 10. Command path resolution tests
// ---------------------------------------------------------------------------

#[test]
fn resolve_command_path_returns_at_least_bare_command() {
    let paths = resolve_command_path("__nonexistent_cmd_xyz__");
    assert!(!paths.is_empty());
    assert_eq!(paths[0], "__nonexistent_cmd_xyz__");
}

#[test]
fn resolve_command_path_for_echo_includes_bare_name() {
    let paths = resolve_command_path("echo");
    assert!(!paths.is_empty());
    assert_eq!(paths[0], "echo");
}
