#![cfg(feature = "core_authentication")]

//! Tests for ephemeral code configuration and verification.

use product_os_authentication::ephemeral_code::{
    activation_payload, generate_activation_code, generate_code, store_ephemeral_code,
    verify_activation_code, verify_and_consume_ephemeral_code,
};
use product_os_authentication::{
    ActivationCodeSettings, Authentication, EphemeralCodeFlowSettings, ProductOSUser,
    ProductOSUserStatusType, PROVIDER_ONE_TIME_CODE,
};
use product_os_security::{RandomGenerator, RandomGeneratorTemplate, SeedableRng, StdRng, RNG};

#[test]
fn authentication_config_defaults_are_distinct() {
    let config = Authentication::default();
    assert_eq!(config.one_time_code.length, 6);
    assert_eq!(config.email_code.length, 32);
    assert_eq!(config.activation.length, 32);
}

#[test]
fn flow_settings_validation_rejects_invalid_length() {
    let settings = EphemeralCodeFlowSettings {
        length: 0,
        ..EphemeralCodeFlowSettings::one_time_code_defaults()
    };
    assert!(settings.validate("one_time_code").is_err());
}

#[test]
fn activation_settings_validation_rejects_empty_characters() {
    let settings = ActivationCodeSettings {
        characters: String::new(),
        ..ActivationCodeSettings::default()
    };
    assert!(settings.validate().is_err());
}

#[test]
fn verify_and_consume_accepts_valid_code_once() {
    let mut user = ProductOSUser::new(
        "user@example.com".to_string(),
        String::new(),
        serde_json::json!({}),
    );
    let expires_at = chrono::Utc::now() + chrono::Duration::minutes(8);
    store_ephemeral_code(
        &mut user,
        PROVIDER_ONE_TIME_CODE,
        "user@example.com",
        "123456",
        expires_at,
    );

    verify_and_consume_ephemeral_code(&mut user, PROVIDER_ONE_TIME_CODE, "123456")
        .expect("first verify succeeds");
    let err = verify_and_consume_ephemeral_code(&mut user, PROVIDER_ONE_TIME_CODE, "123456");
    assert!(err.is_err());
}

#[test]
fn activation_legacy_plain_code_is_rejected() {
    assert!(verify_activation_code("plain-token", "plain-token").is_err());
}

#[test]
fn activation_json_payload_round_trip() {
    let mut gen = RandomGenerator::new(Some(RNG::Std(StdRng::from_entropy())));
    let stored = generate_activation_code(&ActivationCodeSettings::default(), &mut gen);
    let payload = activation_payload(&stored).expect("hash activation code");
    verify_activation_code(&payload, &stored.code).expect("json activation accepted");
}

#[test]
fn created_user_promoted_after_ephemeral_complete() {
    let mut user = ProductOSUser::new(
        "user@example.com".to_string(),
        "activation".to_string(),
        serde_json::json!({}),
    );
    assert!(matches!(
        user.get_status().status,
        ProductOSUserStatusType::Created(_)
    ));

    product_os_authentication::ephemeral_code::promote_after_ephemeral_complete(&mut user);
    assert!(matches!(
        user.get_status().status,
        ProductOSUserStatusType::Provisioned
    ));
}

#[test]
fn generate_code_honors_charset() {
    let settings = EphemeralCodeFlowSettings {
        length: 8,
        characters: "AB".to_string(),
        ..EphemeralCodeFlowSettings::one_time_code_defaults()
    };
    let mut gen = RandomGenerator::new(Some(RNG::Std(StdRng::from_entropy())));
    let code = generate_code(&settings, &mut gen);
    assert_eq!(code.len(), 8);
    assert!(code.chars().all(|ch| ch == 'A' || ch == 'B'));
}

#[test]
fn weak_or_biased_code_configuration_is_rejected() {
    for (length, characters) in [(1, "0123456789"), (32, "A"), (32, "AAAAAAAAAB"), (32, "éA")] {
        let settings = EphemeralCodeFlowSettings {
            length,
            characters: characters.into(),
            ..Default::default()
        };
        assert!(settings.validate("login").is_err());
    }
    assert!(EphemeralCodeFlowSettings::default()
        .validate("login")
        .is_ok());
    assert!(ActivationCodeSettings::default().validate().is_ok());
    assert!(EphemeralCodeFlowSettings {
        expiry_minutes: 11,
        ..Default::default()
    }
    .validate("login")
    .is_err());
}

#[test]
fn passwordless_activation_drops_attacker_preregistered_password() {
    let mut user = ProductOSUser::new_with_password(
        "victim@example.test".into(),
        "activation".into(),
        serde_json::json!({}),
        "attacker-selected-password".into(),
    )
    .unwrap();
    assert!(user.check_password("attacker-selected-password").unwrap());
    product_os_authentication::ephemeral_code::promote_after_ephemeral_complete(&mut user);
    assert!(user.check_password("attacker-selected-password").is_err());
}
