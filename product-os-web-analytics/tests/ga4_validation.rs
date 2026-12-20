#![cfg(feature = "ga4")]

use chrono::Utc;
use product_os_web_analytics::{
    ga4::Ga4Destination, AnalyticsEvent, Environment, EventName, EventSource,
};
use std::collections::BTreeMap;

#[tokio::test]
async fn ga4_validation_endpoint_accepts_canonical_event_when_configured() {
    let (Ok(measurement_id), Ok(api_secret)) = (
        std::env::var("GA4_MEASUREMENT_ID"),
        std::env::var("GA4_API_SECRET"),
    ) else {
        eprintln!("skipping live GA4 validation: credentials are not configured");
        return;
    };
    let destination = Ga4Destination::new(measurement_id, api_secret).unwrap();
    let now = Utc::now();
    let event = AnalyticsEvent::new(
        EventName::SignUp,
        EventSource::Api,
        Environment::Production,
        now,
        now,
        None,
        BTreeMap::new(),
    )
    .unwrap();

    let report = destination.validate_event(&event).await.unwrap();
    assert!(
        report.validation_messages.is_empty(),
        "GA4 reported validation issues: {:?}",
        report.validation_messages
    );
}
