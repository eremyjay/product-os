// Test suite for RedirectPolicy
#![cfg(any(feature = "request", feature = "request_std"))]

use product_os_request::RedirectPolicy;

#[test]
fn test_redirect_policy_none() {
    let policy = RedirectPolicy::None;
    assert_eq!(policy, RedirectPolicy::None);
}

#[test]
fn test_redirect_policy_default() {
    let policy = RedirectPolicy::Default;
    assert_eq!(policy, RedirectPolicy::Default);
}

#[test]
fn test_redirect_policy_limit() {
    let policy = RedirectPolicy::Limit(5);

    match policy {
        RedirectPolicy::Limit(n) => assert_eq!(n, 5),
        _ => panic!("Expected Limit variant"),
    }
}

#[test]
fn test_redirect_policy_clone() {
    let policy = RedirectPolicy::Limit(10);
    let cloned = policy.clone();
    assert_eq!(policy, cloned);
}

#[test]
fn test_redirect_policy_debug() {
    let policy = RedirectPolicy::None;
    let debug_str = format!("{:?}", policy);
    assert_eq!(debug_str, "None");

    let policy = RedirectPolicy::Limit(3);
    let debug_str = format!("{:?}", policy);
    assert!(debug_str.contains("Limit"));
}

#[test]
fn test_redirect_policy_equality() {
    assert_eq!(RedirectPolicy::None, RedirectPolicy::None);
    assert_eq!(RedirectPolicy::Default, RedirectPolicy::Default);
    assert_eq!(RedirectPolicy::Limit(5), RedirectPolicy::Limit(5));

    assert_ne!(RedirectPolicy::None, RedirectPolicy::Default);
    assert_ne!(RedirectPolicy::Limit(5), RedirectPolicy::Limit(10));
}

#[test]
fn test_all_redirect_policies() {
    let policies = vec![
        RedirectPolicy::None,
        RedirectPolicy::Default,
        RedirectPolicy::Limit(0),
        RedirectPolicy::Limit(1),
        RedirectPolicy::Limit(10),
        RedirectPolicy::Limit(100),
    ];

    for policy in policies {
        let _ = policy.clone();
        let _ = format!("{:?}", policy);
        assert_eq!(policy, policy);
    }
}
