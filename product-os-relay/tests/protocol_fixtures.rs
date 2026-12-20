//! Regression coverage for versioned protocol fixtures.

use product_os_relay::error::RelayErrorCode;
use product_os_relay::protocol::{RelayMessage, DEFAULT_MAX_FRAME_BYTES};

#[test]
fn decodes_version_one_fixtures() {
    for fixture in [
        include_bytes!("fixtures/v1-heartbeat.json").as_slice(),
        include_bytes!("fixtures/v1-hello-web.json").as_slice(),
        include_bytes!("fixtures/v1-websocket-frame.json").as_slice(),
    ] {
        RelayMessage::decode(fixture, DEFAULT_MAX_FRAME_BYTES).unwrap();
    }
}

#[test]
fn rejects_unknown_version_fixture() {
    assert_eq!(
        RelayMessage::decode(
            include_bytes!("fixtures/unknown-version.json"),
            DEFAULT_MAX_FRAME_BYTES,
        )
        .unwrap_err()
        .code,
        RelayErrorCode::UnsupportedVersion,
    );
}
