//! Integration tests for bot detection avoidance features.
//!
//! These tests verify the functionality of popup handling, response monitoring,
//! and other anti-detection features.

use product_os_browser::response::{classify_response, ResponseMonitor, ResponseType};
use product_os_browser::{Behaviour, BehaviourKind, PopupDismissalState};
use product_os_browser::{BotDetectionFeatures, HumanBehavior, PopupSelectors};

/// Test popup dismissal state tracking and frequency reduction.
#[test]
fn test_popup_dismissal_state() {
    let mut state = PopupDismissalState::new();

    // Initially should check every time
    assert!(state.should_check(true));
    assert!(state.should_check(true));
    assert!(state.should_check(true));

    // Mark a selector as dismissed
    state.mark_dismissed("button.close".to_string());
    assert!(state.was_dismissed("button.close"));
    assert_eq!(state.dismissed_count(), 1);

    // After dismissal and 3+ checks, frequency should reduce
    let mut check_count = 0;
    for _ in 0..12 {
        if state.should_check(true) {
            check_count += 1;
        }
    }

    // Should not check every time after dismissals
    assert!(check_count < 12);
    assert!(check_count > 0);
}

/// Test that popup checking can be disabled via configuration.
#[test]
fn test_popup_dismissal_disabled() {
    let mut state = PopupDismissalState::new();

    // When disabled, should never check
    assert!(!state.should_check(false));
    assert!(!state.should_check(false));

    state.mark_dismissed("button.close".to_string());
    assert!(!state.should_check(false));
}

/// Test popup selector configuration defaults.
#[test]
fn test_popup_selectors_defaults() {
    let selectors = PopupSelectors::default();

    // Should have some common selectors
    assert!(!selectors.common.is_empty());
    assert!(selectors.common.iter().any(|s| s.contains("Accept")));
    assert!(selectors.common.iter().any(|s| s.contains("Close")));

    // Site-specific should be empty by default
    assert!(selectors.site_specific.is_empty());
}

/// Test response type classification for redirect detection.
#[test]
fn test_response_classification() {
    // Test redirect response
    let redirect_body = r#"[{"ActionType": "GoToUrl", "url": "https://example.com"}]"#;
    assert_eq!(
        classify_response("https://api.example.com", redirect_body),
        ResponseType::Redirect
    );

    // Test data response with "results" field
    let data_body1 = r#"{"results": [{"id": 1}, {"id": 2}]}"#;
    assert_eq!(
        classify_response("https://api.example.com", data_body1),
        ResponseType::Data
    );

    // Test data response with "data" field
    let data_body2 = r#"{"data": {"items": [], "total": 0}}"#;
    assert_eq!(
        classify_response("https://api.example.com", data_body2),
        ResponseType::Data
    );

    // Test loading/unknown response
    let loading_body = r#"{"status": "processing", "message": "Please wait"}"#;
    assert_eq!(
        classify_response("https://api.example.com/loading", loading_body),
        ResponseType::Loading
    );
}

/// Test response monitor for tracking redirects and data endpoints.
#[test]
fn test_response_monitor() {
    let mut monitor = ResponseMonitor::new();

    // First response is a redirect
    let redirect_body = r#"[{"ActionType": "GoToUrl"}]"#;
    assert!(!monitor.should_capture("https://api.example.com/step1", redirect_body, true));
    assert_eq!(monitor.redirect_count(), 1);
    assert!(monitor.was_redirect("https://api.example.com/step1"));

    // Second response has actual data
    let data_body = r#"{"results": [{"name": "Product 1"}, {"name": "Product 2"}]}"#;
    assert!(monitor.should_capture("https://api.example.com/data", data_body, true));
    assert_eq!(
        monitor.get_data_endpoint(),
        Some(&"https://api.example.com/data".to_string())
    );
}

/// Test response monitor when monitoring is disabled.
#[test]
fn test_response_monitor_disabled() {
    let mut monitor = ResponseMonitor::new();

    // When disabled, all responses should be captured
    let redirect_body = r#"[{"ActionType": "GoToUrl"}]"#;
    assert!(monitor.should_capture("https://api.example.com", redirect_body, false));

    let loading_body = r#"{"status": "loading"}"#;
    assert!(monitor.should_capture("https://api.example.com", loading_body, false));
}

/// Test bot detection features configuration defaults.
#[test]
fn test_bot_detection_features_defaults() {
    let features = BotDetectionFeatures::default();

    // All features should be enabled by default
    assert!(features.adaptive_popup_handling);
    assert!(features.verified_input_retry);
    assert!(features.enhanced_random_delays);
    assert!(features.response_monitoring);
    assert!(features.stealth_script_injection);
}

/// Test human behavior configuration.
#[test]
fn test_human_behavior_config() {
    let behavior = HumanBehavior::default();

    assert_eq!(behavior.typing_min_ms, 80);
    assert_eq!(behavior.typing_max_ms, 180);
    assert_eq!(behavior.action_delay_min_ms, 500);
    assert_eq!(behavior.action_delay_max_ms, 1500);
    assert!(behavior.gaussian_noise);
}

/// Test behaviour delay generation without gaussian noise.
#[test]
fn test_behaviour_delay_generation() {
    let behaviour = Behaviour {
        kind: BehaviourKind::Human,
        typing_range: 50..150,
        waiting_range: 500..1500,
    };

    // Test multiple delays to ensure they're within range
    for _ in 0..10 {
        let delay = behaviour.generate_delay(false);
        assert!(delay.as_millis() >= 500);
        assert!(delay.as_millis() <= 1500);

        let typing_delay = behaviour.generate_typing_delay();
        assert!(typing_delay.as_millis() >= 50);
        assert!(typing_delay.as_millis() <= 150);
    }
}

/// Test behaviour delay generation with gaussian noise.
#[test]
fn test_behaviour_delay_with_gaussian_noise() {
    let behaviour = Behaviour {
        kind: BehaviourKind::Human,
        typing_range: 50..150,
        waiting_range: 500..1500,
    };

    // Test multiple delays with gaussian noise
    let mut delays = Vec::new();
    for _ in 0..100 {
        let delay = behaviour.generate_delay(true);
        delays.push(delay.as_millis());
    }

    // Should have some variation
    let min_delay = delays.iter().min().unwrap();
    let max_delay = delays.iter().max().unwrap();

    // With gaussian noise, we expect wider variation
    // but still reasonable (not wildly outside the base range)
    assert!(*min_delay < 500 || *max_delay > 1500); // Some values outside base range
    assert!(*max_delay < 5000); // But not absurdly high
}

/// Test JSON serialization and deserialization of configuration.
#[test]
fn test_config_serialization() {
    let features = BotDetectionFeatures {
        adaptive_popup_handling: true,
        verified_input_retry: false,
        enhanced_random_delays: true,
        response_monitoring: false,
        stealth_script_injection: true,
    };

    // Serialize to JSON
    let json = serde_json::to_string(&features).unwrap();

    // Deserialize back
    let deserialized: BotDetectionFeatures = serde_json::from_str(&json).unwrap();

    assert_eq!(
        features.adaptive_popup_handling,
        deserialized.adaptive_popup_handling
    );
    assert_eq!(
        features.verified_input_retry,
        deserialized.verified_input_retry
    );
    assert_eq!(
        features.enhanced_random_delays,
        deserialized.enhanced_random_delays
    );
    assert_eq!(
        features.response_monitoring,
        deserialized.response_monitoring
    );
    assert_eq!(
        features.stealth_script_injection,
        deserialized.stealth_script_injection
    );
}

// Note: End-to-end integration tests that interact with real websites
// would require a running browser instance and network access.
// Those tests should be run separately in a controlled environment.
