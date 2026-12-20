//! GA4 Measurement Protocol destination.

use crate::{AnalyticsDestination, AnalyticsEvent, DestinationError, EventName};
use product_os_log_trace::LogTrace;
use product_os_request::{
    Method, ProductOSClient, ProductOSRequestClient, ProductOSRequester, TlsProfile,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::time::Instant;

const GOOGLE_COLLECTION_ENDPOINT: &str = "https://www.google-analytics.com/mp/collect";
const GOOGLE_REGIONAL_COLLECTION_ENDPOINT: &str = "https://region1.google-analytics.com/mp/collect";

fn tls_profile(endpoint: &str) -> TlsProfile {
    if matches!(
        endpoint,
        GOOGLE_COLLECTION_ENDPOINT | GOOGLE_REGIONAL_COLLECTION_ENDPOINT
    ) {
        TlsProfile::PublicCa
    } else {
        TlsProfile::Quantum
    }
}

/// Server-side credentials for the GA4 Measurement Protocol.
///
/// Keep this object server-only. Its secret is never included in debug output.
pub struct Ga4Destination {
    measurement_id: String,
    api_secret: String,
    endpoint: String,
    validation_endpoint: String,
    requester: ProductOSRequestClient,
    log_trace: LogTrace,
}

/// Structured response from the GA4 Measurement Protocol validation endpoint.
/// Provider descriptions and field paths may reflect submitted data; ordinary logs
/// publish only the issue count, never these strings.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ga4ValidationReport {
    /// Validation issues reported for the submitted event.
    #[serde(default)]
    pub validation_messages: Vec<Ga4ValidationMessage>,
}

/// One structured GA4 validation issue.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ga4ValidationMessage {
    /// Event field or parameter associated with the issue.
    pub field_path: String,
    /// Human-readable explanation from GA4.
    pub description: String,
    /// Stable validation category from GA4.
    pub validation_code: String,
}

impl Ga4Destination {
    /// Create a GA4 destination using the official US collection endpoint.
    pub fn new(measurement_id: String, api_secret: String) -> Result<Self, DestinationError> {
        Self::with_endpoint(
            measurement_id,
            api_secret,
            GOOGLE_COLLECTION_ENDPOINT.into(),
        )
    }

    /// Create a GA4 destination with an explicit regional collection endpoint.
    ///
    /// The URL must end in `/mp/collect`; the corresponding `/debug/mp/collect`
    /// endpoint is derived for pre-production validation calls.
    pub fn with_endpoint(
        measurement_id: String,
        api_secret: String,
        endpoint: String,
    ) -> Result<Self, DestinationError> {
        Self::with_endpoint_and_log_trace(measurement_id, api_secret, endpoint, LogTrace::noop())
    }

    /// Construct with a hook available during configuration and request-client setup.
    /// Credentials and endpoint strings are excluded from configuration diagnostics.
    pub fn with_endpoint_and_log_trace(
        measurement_id: String,
        api_secret: String,
        endpoint: String,
        log_trace: LogTrace,
    ) -> Result<Self, DestinationError> {
        let started = Instant::now();
        let rejection = if measurement_id.trim().is_empty() {
            Some(("measurement_id_missing", "The measurement ID is empty; configure the server-side analytics destination before delivery."))
        } else if api_secret.trim().is_empty() {
            Some(("api_secret_missing", "The API secret is empty; configure the server-side credential without including it in operational logs."))
        } else if !endpoint.starts_with("https://") {
            Some(("https_required", "The collection endpoint must use HTTPS; check destination configuration without disabling TLS verification."))
        } else if !endpoint.ends_with("/mp/collect") {
            Some(("endpoint_path_invalid", "The collection endpoint must end in /mp/collect so the validation endpoint can be derived."))
        } else {
            None
        };
        if let Some((reason, explanation)) = rejection {
            crate::events::emit_configuration_rejected(
                &log_trace,
                reason,
                explanation,
                started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            );
            return Err(DestinationError {
                code: "configuration_invalid",
                retryable: false,
            });
        }
        let validation_base = endpoint
            .strip_suffix("/mp/collect")
            .expect("validated endpoint suffix");
        let validation_endpoint = format!("{validation_base}/debug/mp/collect");
        let mut requester = ProductOSRequester::new();
        requester.set_tls_profile(tls_profile(&endpoint));
        if matches!(tls_profile(&endpoint), TlsProfile::PublicCa) {
            requester.use_webpki_roots(true);
        }
        requester.set_log_trace(log_trace.clone());
        requester.set_timeout(5_000);
        requester.set_connect_timeout(2_000);
        let mut client = ProductOSRequestClient::new();
        requester.build(&mut client);
        Ok(Self {
            measurement_id,
            api_secret,
            endpoint,
            validation_endpoint,
            requester: client,
            log_trace,
        })
    }

    /// Sets the consumer-owned event hook for destination and HTTP request diagnostics.
    /// Use `with_endpoint_and_log_trace` to also observe configuration rejection.
    pub fn with_log_trace(mut self, log_trace: LogTrace) -> Self {
        self.requester.set_log_trace(log_trace.clone());
        self.log_trace = log_trace;
        self
    }

    fn measurement_payload(event: &AnalyticsEvent) -> Value {
        let mut params = Map::new();
        let client_id = event
            .anonymous_id
            .clone()
            .unwrap_or_else(|| fallback_client_id(event.user_id.unwrap_or(event.event_id)));
        params.insert("engagement_time_msec".into(), json!(1));
        if let Some(session_id) = event
            .session_id
            .as_deref()
            .and_then(|value| value.parse::<u64>().ok())
        {
            params.insert("session_id".into(), json!(session_id));
        }
        if let Some(screen) = event.context.screen {
            params.insert("page_title".into(), json!(screen_name(screen)));
        }
        for (key, value) in &event.properties {
            params.insert(key.clone(), value.clone());
        }
        let mut payload = json!({
            "client_id": client_id,
            "timestamp_micros": event.occurred_at.timestamp_micros(),
            "events": [{
                "name": ga4_event_name(event.event_name),
                "params": Value::Object(params)
            }]
        });
        if let Some(user_id) = event.user_id {
            payload["user_id"] = json!(user_id.to_string());
        }
        payload
    }

    fn validation_payload(event: &AnalyticsEvent) -> Value {
        let mut payload = Self::measurement_payload(event);
        payload["validation_behavior"] = json!("ENFORCE_RECOMMENDATIONS");
        payload
    }

    /// Validate an event without sending it to GA4 reports.
    ///
    /// Call this in CI or a pre-production integration check. The Measurement
    /// Protocol validation endpoint does not verify that `api_secret` is valid.
    pub async fn validate_event(
        &self,
        event: &AnalyticsEvent,
    ) -> Result<Ga4ValidationReport, DestinationError> {
        let started = Instant::now();
        if let Err(error) = event.validate() {
            crate::events::emit_event_invalid(
                &self.log_trace,
                "validation",
                &error,
                started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            );
            return Err(DestinationError {
                code: "event_invalid",
                retryable: false,
            });
        }
        let mut request = self
            .requester
            .new_request(Method::POST, &self.validation_endpoint);
        request.add_param("measurement_id".into(), self.measurement_id.clone());
        request.add_param("api_secret".into(), self.api_secret.clone());
        self.requester
            .set_body_json(&mut request, Self::validation_payload(event))
            .await;
        let response = match self.requester.request(request).await {
            Ok(response) => response,
            Err(error) => {
                crate::events::emit_request_failed(
                    &self.log_trace,
                    "validation",
                    &error,
                    started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                );
                return Err(DestinationError {
                    code: "validation_transport_error",
                    retryable: true,
                });
            }
        };
        let status = response.status_code();
        if !(200..300).contains(&status) {
            crate::events::emit_provider_response(
                &self.log_trace,
                "validation",
                status,
                started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            );
            return Err(DestinationError {
                code: "validation_provider_rejected",
                retryable: status == 429 || status >= 500,
            });
        }
        let body = match response.into_body() {
            Some(body) => body,
            None => {
                crate::events::emit_failed(
                    &self.log_trace,
                    "validation",
                    "response_missing",
                    status_class(status),
                    started.elapsed().as_millis() as u64,
                );
                return Err(DestinationError {
                    code: "validation_response_missing",
                    retryable: false,
                });
            }
        };
        let bytes = body.convert_to_bytes().await.map_err(|_| DestinationError {
            code: "validation_response_invalid",
            retryable: false,
        });
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(error) => {
                crate::events::emit_failed(
                    &self.log_trace,
                    "validation",
                    "response_read_failed",
                    status_class(status),
                    started.elapsed().as_millis() as u64,
                );
                return Err(error);
            }
        };
        decode_validation_report(
            &self.log_trace,
            &bytes,
            status,
            started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        )
    }
}

fn decode_validation_report(
    trace: &LogTrace,
    bytes: &[u8],
    status: u16,
    duration: u64,
) -> Result<Ga4ValidationReport, DestinationError> {
    match serde_json::from_slice::<Ga4ValidationReport>(bytes) {
        Ok(report) => {
            crate::events::emit_validation_report(
                trace,
                report.validation_messages.len(),
                duration,
            );
            Ok(report)
        }
        Err(_) => {
            crate::events::emit_failed(
                trace,
                "validation",
                "response_invalid",
                status_class(status),
                duration,
            );
            Err(DestinationError {
                code: "validation_response_invalid",
                retryable: false,
            })
        }
    }
}

fn fallback_client_id(id: uuid::Uuid) -> String {
    let bytes = id.as_bytes();
    let mut first = 0_u64;
    let mut second = 0_u64;
    for byte in &bytes[..6] {
        first = (first << 8) | u64::from(*byte);
    }
    for byte in &bytes[6..12] {
        second = (second << 8) | u64::from(*byte);
    }
    format!("{}.{}", first.max(1), second.max(1))
}

#[async_trait::async_trait]
impl AnalyticsDestination for Ga4Destination {
    fn name(&self) -> &'static str {
        "ga4"
    }

    async fn deliver(&self, event: &AnalyticsEvent) -> Result<(), DestinationError> {
        let started = Instant::now();
        if let Err(error) = event.validate() {
            crate::events::emit_event_invalid(
                &self.log_trace,
                "delivery",
                &error,
                started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            );
            return Err(DestinationError {
                code: "event_invalid",
                retryable: false,
            });
        }
        let mut request = self.requester.new_request(Method::POST, &self.endpoint);
        request.add_param("measurement_id".into(), self.measurement_id.clone());
        request.add_param("api_secret".into(), self.api_secret.clone());
        self.requester
            .set_body_json(&mut request, Self::measurement_payload(event))
            .await;
        let response = match self.requester.request(request).await {
            Ok(response) => response,
            Err(error) => {
                crate::events::emit_request_failed(
                    &self.log_trace,
                    "delivery",
                    &error,
                    started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                );
                return Err(DestinationError {
                    code: "transport_error",
                    retryable: true,
                });
            }
        };
        let status = response.status_code();
        if (200..300).contains(&status) {
            crate::events::emit_provider_response(
                &self.log_trace,
                "delivery",
                status,
                started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            );
            Ok(())
        } else {
            crate::events::emit_provider_response(
                &self.log_trace,
                "delivery",
                status,
                started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            );
            Err(DestinationError {
                code: "provider_rejected",
                retryable: status == 429 || status >= 500,
            })
        }
    }
}

fn status_class(status: u16) -> &'static str {
    if (200..300).contains(&status) {
        "success"
    } else if status == 429 {
        "rate_limited"
    } else if status >= 500 {
        "server_error"
    } else if status >= 400 {
        "client_error"
    } else {
        "other"
    }
}

fn ga4_event_name(name: EventName) -> &'static str {
    match name {
        EventName::PageViewed => "page_view",
        EventName::SignUp => "sign_up",
        EventName::Login => "login",
        EventName::EventCreated => "event_created",
        EventName::WebsitePublished => "website_published",
        EventName::RsvpSubmitted => "rsvp_submitted",
        EventName::BroadcastSent => "broadcast_sent",
    }
}

fn screen_name(screen: crate::Screen) -> &'static str {
    match screen {
        crate::Screen::Home => "Home",
        crate::Screen::ChooseEvent => "Choose event",
        crate::Screen::Features => "Features",
        crate::Screen::Planner => "Planner",
        crate::Screen::Authentication => "Authentication",
        crate::Screen::Events => "Events",
        crate::Screen::CreateEvent => "Create event",
        crate::Screen::Dashboard => "Dashboard",
        crate::Screen::Budget => "Budget",
        crate::Screen::Guests => "Guests",
        crate::Screen::InviteSite => "Invite site",
        crate::Screen::Broadcasts => "Broadcasts",
        crate::Screen::PublicInvite => "Public invite",
        crate::Screen::PublicWebsite => "Public website",
        crate::Screen::Preferences => "Preferences",
        crate::Screen::Profile => "Profile",
        crate::Screen::Other => "Other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Environment, EventSource, Screen};
    use chrono::Utc;
    use std::collections::BTreeMap;
    use uuid::Uuid;

    #[test]
    fn google_collection_uses_public_ca_and_custom_endpoints_keep_quantum_authentication() {
        assert!(matches!(
            tls_profile(GOOGLE_COLLECTION_ENDPOINT),
            TlsProfile::PublicCa
        ));
        assert!(matches!(
            tls_profile(GOOGLE_REGIONAL_COLLECTION_ENDPOINT),
            TlsProfile::PublicCa
        ));
        assert!(matches!(
            tls_profile("https://www.google-analytics.com.example.org/mp/collect"),
            TlsProfile::Quantum
        ));
    }

    #[tokio::test]
    #[ignore = "requires outbound HTTPS to Google"]
    async fn google_public_ca_tls() {
        let destination = Ga4Destination::new("test".into(), "test".into()).unwrap();
        let request = destination
            .requester
            .new_request(Method::GET, "https://www.google-analytics.com/");
        assert!(destination.requester.request(request).await.is_ok());
    }

    #[test]
    fn measurement_payload_uses_normalized_context_and_approved_properties_only() {
        let now = Utc::now();
        let event = AnalyticsEvent::new(
            EventName::PageViewed,
            EventSource::System,
            Environment::Production,
            now,
            now,
            Some(Screen::PublicInvite),
            BTreeMap::new(),
        )
        .unwrap_err();
        assert_eq!(event, crate::EventValidationError::SourceNotAllowed);

        let event = AnalyticsEvent {
            event_id: Uuid::new_v4(),
            event_name: EventName::PageViewed,
            schema_version: 1,
            occurred_at: now,
            received_at: now,
            source: EventSource::Web,
            user_id: None,
            anonymous_id: Some("1767323045000.952357260120".into()),
            session_id: Some("1767323045000".into()),
            context: crate::EventContext::wedding_planning(
                Environment::Production,
                Some(Screen::PublicInvite),
            ),
            properties: BTreeMap::new(),
        };
        let payload = Ga4Destination::measurement_payload(&event);

        assert_eq!(payload["client_id"], "1767323045000.952357260120");
        assert_eq!(payload["events"][0]["name"], "page_view");
        assert_eq!(
            payload["events"][0]["params"]["session_id"],
            1767323045000_u64
        );
        assert_eq!(
            payload["events"][0]["params"]["page_title"],
            "Public invite"
        );
        assert!(payload["events"][0]["params"]["page_location"].is_null());
        assert!(payload["events"][0]["params"]["page_referrer"].is_null());

        let validation_payload = Ga4Destination::validation_payload(&event);
        assert_eq!(
            validation_payload["validation_behavior"],
            "ENFORCE_RECOMMENDATIONS"
        );
    }

    #[test]
    fn server_events_without_browser_identity_get_a_fallback_client_id() {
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
        let payload = Ga4Destination::measurement_payload(&event);

        let client_id = payload["client_id"].as_str().unwrap();
        let (first, second) = client_id.split_once('.').unwrap();
        assert!(first.parse::<u64>().unwrap() > 0);
        assert!(second.parse::<u64>().unwrap() > 0);
        assert_eq!(payload["events"][0]["name"], "sign_up");
    }

    #[test]
    fn authenticated_user_is_top_level_and_stable_across_events() {
        let now = Utc::now();
        let mut event = AnalyticsEvent::new(
            EventName::Login,
            EventSource::Api,
            Environment::Production,
            now,
            now,
            None,
            BTreeMap::new(),
        )
        .unwrap();
        let user_id = Uuid::new_v4();
        assert!(event.set_authenticated_user(Uuid::nil()).is_err());
        event.set_authenticated_user(user_id).unwrap();
        let first = Ga4Destination::measurement_payload(&event);
        event.event_id = Uuid::new_v4();
        let second = Ga4Destination::measurement_payload(&event);
        assert_eq!(first["user_id"], json!(user_id.to_string()));
        assert_eq!(first["client_id"], second["client_id"]);
        assert!(first["events"][0]["params"].get("user_id").is_none());
        event
            .set_browser_identity(Some("123.456"), Some("789"))
            .unwrap();
        let browser = Ga4Destination::measurement_payload(&event);
        assert_eq!(browser["client_id"], "123.456");
        assert_eq!(browser["user_id"], json!(user_id.to_string()));
        event.user_id = None;
        assert!(Ga4Destination::measurement_payload(&event)
            .get("user_id")
            .is_none());
    }

    #[test]
    fn validation_report_decodes_structured_messages() {
        let report: Ga4ValidationReport = serde_json::from_value(json!({
            "validationMessages": [{
                "fieldPath": "events[0].name",
                "description": "Unknown event name",
                "validationCode": "NAME_INVALID"
            }]
        }))
        .unwrap();
        assert_eq!(report.validation_messages.len(), 1);
        assert_eq!(
            report.validation_messages[0].validation_code,
            "NAME_INVALID"
        );
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|f| {
                    (
                        f.key.into(),
                        match f.value {
                            FieldValue::Code(v) => v.into(),
                            FieldValue::Explanation(v) => v.as_str().into(),
                            FieldValue::Count(v) | FieldValue::DurationMs(v) => v.to_string(),
                            FieldValue::StatusCode(v) => v.to_string(),
                            FieldValue::CodeLocation(v) => {
                                format!("{}:{}", v.component(), v.path())
                            }
                            _ => panic!("unexpected value"),
                        },
                    )
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), fields));
            Ok(())
        }
    }
    fn capture() -> (LogTrace, Arc<Capture>) {
        let capture = Arc::new(Capture::default());
        (LogTrace::from_arc(capture.clone()), capture)
    }
    fn has(fields: &[(String, String)], key: &str, value: &str) -> bool {
        fields.iter().any(|(k, v)| k == key && v == value)
    }
    #[test]
    fn diagnostic_validation_reports_findings_without_provider_text() {
        let (trace, capture) = capture();
        let report = decode_validation_report(&trace, br#"{"validationMessages":[{"fieldPath":"PRIVATE_FIELD","description":"PRIVATE_PAYLOAD","validationCode":"PRIVATE_CODE"}]}"#, 200, 8).unwrap();
        assert_eq!(report.validation_messages.len(), 1);
        decode_validation_report(&trace, br#"{"validationMessages":[]}"#, 200, 10).unwrap();
        assert!(decode_validation_report(&trace, b"PRIVATE_INVALID_RESPONSE", 200, 12).is_err());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 3);
        assert!(has(&records[0].1, "reason", "validation_findings"));
        assert!(has(&records[0].1, "issue_count", "1"));
        assert!(has(&records[1].1, "reason", "validation_clear"));
        assert!(has(&records[2].1, "stage", "response_decode"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[test]
    fn diagnostic_request_and_provider_causes_and_policy() {
        let (trace, capture) = capture();
        crate::events::emit_request_failed(
            &trace,
            "delivery",
            &product_os_request::ProductOSRequestError::Tls("PRIVATE_URL".into()),
            7,
        );
        for status in [204, 401, 429, 503] {
            crate::events::emit_provider_response(&trace, "delivery", status, 10);
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 5);
        assert!(has(&records[0].1, "reason", "tls_failed"));
        assert!(has(&records[1].1, "reason", "http_accepted"));
        assert!(has(&records[2].1, "reason", "provider_authorization"));
        assert!(has(&records[3].1, "reason", "provider_rate_limited"));
        assert!(has(&records[4].1, "status", "503"));
        assert!(has(&records[4].1, "outcome", "failed"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
        for descriptor in crate::events::ALL {
            assert_eq!(
                product_os_log_trace::tracing::validate_policy_coverage(
                    descriptor,
                    product_os_log_trace::tracing::product_os_server_default_policy(
                        descriptor.code.as_str()
                    ),
                    &[]
                ),
                Ok(())
            );
        }
    }
    #[tokio::test]
    async fn diagnostic_invalid_event_is_rejected_before_network_request() {
        let (trace, capture) = capture();
        let destination =
            Ga4Destination::new("PRIVATE_MEASUREMENT".into(), "PRIVATE_SECRET".into())
                .unwrap()
                .with_log_trace(trace);
        let now = chrono::Utc::now();
        let event = AnalyticsEvent {
            event_id: uuid::Uuid::new_v4(),
            event_name: EventName::PageViewed,
            schema_version: 999,
            occurred_at: now,
            received_at: now,
            source: crate::EventSource::Web,
            user_id: None,
            anonymous_id: Some("PRIVATE_ID".into()),
            session_id: None,
            context: crate::EventContext::wedding_planning(
                crate::Environment::Production,
                Some(crate::Screen::PublicInvite),
            ),
            properties: Default::default(),
        };
        assert_eq!(
            destination.validate_event(&event).await.unwrap_err().code,
            "event_invalid"
        );
        assert_eq!(
            destination.deliver(&event).await.unwrap_err().code,
            "event_invalid"
        );
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert!(records
            .iter()
            .all(|(_, fields)| has(fields, "reason", "schema_version")));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }

    #[tokio::test]
    async fn consent_rejection_and_real_tls_failure_preserve_private_data() {
        use std::time::Duration;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("https://{}/mp/collect", listener.local_addr().unwrap());
        let (trace, capture) = capture();
        let destination = Ga4Destination::with_endpoint_and_log_trace(
            "PRIVATE_MEASUREMENT".into(),
            "PRIVATE_SECRET".into(),
            endpoint,
            trace,
        )
        .unwrap();
        let now = chrono::Utc::now();
        let mut event = AnalyticsEvent::new(
            EventName::SignUp,
            crate::EventSource::Api,
            crate::Environment::Production,
            now,
            now,
            None,
            Default::default(),
        )
        .unwrap();
        event.context.analytics_consent = false;
        assert_eq!(
            destination.deliver(&event).await.unwrap_err().code,
            "event_invalid"
        );
        assert_eq!(
            destination.validate_event(&event).await.unwrap_err().code,
            "event_invalid"
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err()
        );

        event.context.analytics_consent = true;
        // Accept and close each connection during the TLS handshake. No trust
        // settings are weakened and no analytics payload reaches the peer.
        let peer = tokio::spawn(async move {
            for _ in 0..2 {
                let (stream, _) = listener.accept().await.unwrap();
                drop(stream);
            }
        });
        let delivery = destination.deliver(&event).await.unwrap_err();
        let validation = destination.validate_event(&event).await.unwrap_err();
        assert_eq!(delivery.code, "transport_error");
        assert_eq!(validation.code, "validation_transport_error");
        assert!(delivery.retryable && validation.retryable);
        tokio::time::timeout(Duration::from_secs(5), peer)
            .await
            .unwrap()
            .unwrap();
        let records = capture.0.lock().unwrap();
        assert_eq!(
            records
                .iter()
                .filter(|(code, fields)| code
                    == "product_os.analytics.destination.operation.rejected"
                    && has(fields, "reason", "consent_required"))
                .count(),
            2
        );
        assert_eq!(
            records
                .iter()
                .filter(|(code, fields)| code
                    == "product_os.analytics.destination.operation.failed"
                    && (has(fields, "reason", "tls_failed")
                        || has(fields, "reason", "transport_failed")))
                .count(),
            2
        );
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[test]
    fn diagnostic_configuration_rejection_preserves_reason_without_credentials() {
        for (measurement, secret, endpoint, reason) in [
            (
                " ",
                "PRIVATE_SECRET",
                "https://example.invalid/mp/collect",
                "measurement_id_missing",
            ),
            (
                "PRIVATE_MEASUREMENT",
                " ",
                "https://example.invalid/mp/collect",
                "api_secret_missing",
            ),
            (
                "PRIVATE_MEASUREMENT",
                "PRIVATE_SECRET",
                "http://PRIVATE_ENDPOINT/mp/collect",
                "https_required",
            ),
            (
                "PRIVATE_MEASUREMENT",
                "PRIVATE_SECRET",
                "https://PRIVATE_ENDPOINT/invalid",
                "endpoint_path_invalid",
            ),
        ] {
            let (trace, events) = capture();
            let result = Ga4Destination::with_endpoint_and_log_trace(
                measurement.into(),
                secret.into(),
                endpoint.into(),
                trace,
            );
            assert_eq!(result.err().unwrap().code, "configuration_invalid");
            let records = events.0.lock().unwrap();
            assert_eq!(records.len(), 1);
            assert!(has(&records[0].1, "reason", reason));
            assert!(has(&records[0].1, "stage", "configuration"));
            assert!(has(&records[0].1, "outcome", "rejected"));
            assert!(!format!("{records:?}").contains("PRIVATE_"));
        }
    }

    #[tokio::test]
    async fn diagnostic_http_hook_propagates_and_replacement_preserves_clone_hook() {
        async fn reject_without_network(client: &ProductOSRequestClient) {
            let mut request =
                client.new_request(Method::POST, "https://example.invalid/mp/collect");
            request.add_header("PRIVATE_INVALID_HEADER\n", "PRIVATE_SECRET", false);
            assert!(client.request(request).await.is_err());
        }
        let (original_trace, original) = capture();
        let (replacement_trace, replacement) = capture();
        let destination = Ga4Destination::with_endpoint_and_log_trace(
            "PRIVATE_MEASUREMENT".into(),
            "PRIVATE_SECRET".into(),
            "https://example.invalid/mp/collect".into(),
            original_trace,
        )
        .unwrap();
        reject_without_network(&destination.requester).await;
        let original_client = destination.requester.clone();
        let destination = destination.with_log_trace(replacement_trace);
        reject_without_network(&destination.requester).await;
        reject_without_network(&original_client).await;
        for (capture, expected) in [(original, 2), (replacement, 1)] {
            let records = capture.0.lock().unwrap();
            let failures: Vec<_> = records
                .iter()
                .filter(|(code, _)| code == "product_os.request.operation.failed")
                .collect();
            assert_eq!(failures.len(), expected, "{records:?}");
            assert!(
                failures
                    .iter()
                    .all(|(_, fields)| has(fields, "reason", "invalid_request")),
                "{records:?}"
            );
            assert!(!format!("{records:?}").contains("PRIVATE_"));
        }
    }
}
