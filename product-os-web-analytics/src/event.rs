use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use thiserror::Error;
use uuid::Uuid;

/// Event names accepted by the first wedding planning integration.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventName {
    /// Initial document load or normalized SPA screen transition.
    PageViewed,
    /// A new account completed the existing magic-code onboarding flow.
    SignUp,
    /// An existing account completed the existing magic-code login flow.
    Login,
    /// An event planning workspace was created successfully.
    EventCreated,
    /// The public invite site was published successfully.
    WebsitePublished,
    /// A public RSVP was saved successfully.
    RsvpSubmitted,
    /// A guest broadcast was accepted and persisted successfully.
    BroadcastSent,
}

impl EventName {
    /// Canonical wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PageViewed => "page_viewed",
            Self::SignUp => "sign_up",
            Self::Login => "login",
            Self::EventCreated => "event_created",
            Self::WebsitePublished => "website_published",
            Self::RsvpSubmitted => "rsvp_submitted",
            Self::BroadcastSent => "broadcast_sent",
        }
    }

    /// Parse a canonical event name, rejecting unknown names.
    pub fn parse(value: &str) -> Result<Self, EventValidationError> {
        match value {
            "page_viewed" => Ok(Self::PageViewed),
            "sign_up" => Ok(Self::SignUp),
            "login" => Ok(Self::Login),
            "event_created" => Ok(Self::EventCreated),
            "website_published" => Ok(Self::WebsitePublished),
            "rsvp_submitted" => Ok(Self::RsvpSubmitted),
            "broadcast_sent" => Ok(Self::BroadcastSent),
            _ => Err(EventValidationError::UnknownEvent),
        }
    }

    fn is_browser_only(self) -> bool {
        matches!(self, Self::PageViewed)
    }
}

/// Trusted origin that produced an event.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventSource {
    /// Browser-observed navigation.
    Web,
    /// Server-confirmed application outcome.
    Api,
    /// Internal maintenance or replay process.
    System,
}

/// Deployment partition for analytics delivery.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Environment {
    /// Production deployment.
    Production,
    /// Preview deployment isolated from the production GA4 property.
    Preview,
    /// Local development.
    Development,
}

/// Normalized app screen. It never contains a raw URL, slug, or query value.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    /// Public landing experience.
    Home,
    /// Public event-type selection.
    ChooseEvent,
    /// Public product information.
    Features,
    /// Public planner introduction.
    Planner,
    /// Authentication email/code flow.
    Authentication,
    /// Event selection/dashboard.
    Events,
    /// Event setup form.
    CreateEvent,
    /// Event planning dashboard.
    Dashboard,
    /// Budget workspace.
    Budget,
    /// Guest management workspace.
    Guests,
    /// Invite-site editor.
    InviteSite,
    /// Guest broadcast composer and history.
    Broadcasts,
    /// Public invite page, with its path identifier removed.
    PublicInvite,
    /// Public event website, with its path identifier removed.
    PublicWebsite,
    /// Account or workspace preferences.
    Preferences,
    /// Account profile.
    Profile,
    /// Other allowlisted low-sensitivity app screen.
    Other,
}

impl Screen {
    /// Resolve a frontend route ID into the fixed analytics screen catalog.
    pub fn from_route(value: &str) -> Self {
        match value {
            "home" => Self::Home,
            "choose-event" | "choose_event" => Self::ChooseEvent,
            "features" => Self::Features,
            "planner" => Self::Planner,
            "email" | "login" | "code" | "authentication" => Self::Authentication,
            "events" | "choose-workspace" | "choose_workspace" => Self::Events,
            "create-event" | "create_event" => Self::CreateEvent,
            "dashboard" => Self::Dashboard,
            "budget" => Self::Budget,
            "guests" => Self::Guests,
            "invite-site" | "invite_site" | "invite-builder" | "invite_builder" => Self::InviteSite,
            "broadcasts" => Self::Broadcasts,
            "public-invite-site" | "public_invite_site" => Self::PublicInvite,
            "public-wedding-website" | "public_website" => Self::PublicWebsite,
            "preferences" => Self::Preferences,
            "account-profile" | "account_profile" => Self::Profile,
            "about" | "faq" | "other" => Self::Other,
            _ => Self::Other,
        }
    }
}

/// Bounded first-party metadata that does not contain the current URL.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct EventContext {
    /// Product identifier, fixed to the integrating application.
    pub app: String,
    /// Trusted deployment environment, set by the collector/server.
    pub environment: Environment,
    /// Normalized screen, absent for non-navigation events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen: Option<Screen>,
    /// Consent state at capture time. Only `true` events are accepted.
    pub analytics_consent: bool,
}

impl EventContext {
    /// Construct the context for the initial event planning app integration.
    pub fn wedding_planning(environment: Environment, screen: Option<Screen>) -> Self {
        Self {
            app: "wedding_planning".into(),
            environment,
            screen,
            analytics_consent: true,
        }
    }
}

/// Canonical analytics envelope.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct AnalyticsEvent {
    /// Stable event ID used for internal idempotency.
    pub event_id: Uuid,
    /// Provider-neutral event name.
    pub event_name: EventName,
    /// Envelope/property schema version.
    pub schema_version: u16,
    /// Time the action occurred at the source.
    pub occurred_at: DateTime<Utc>,
    /// Time the Product OS collector accepted the event.
    pub received_at: DateTime<Utc>,
    /// Trusted event source, set by the collector/server.
    pub source: EventSource,
    /// Opaque account UUID supplied by the trusted server after authentication.
    /// Never accepted from a browser payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<Uuid>,
    /// Random first-party browser identifier, only created after consent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anonymous_id: Option<String>,
    /// Browser-session identifier, only created after consent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Allowlisted context; raw paths/referrers are intentionally not represented.
    pub context: EventContext,
    /// Small, event-specific allowlisted properties.
    pub properties: BTreeMap<String, Value>,
}

impl AnalyticsEvent {
    /// Construct and validate a server or system event.
    pub fn new(
        event_name: EventName,
        source: EventSource,
        environment: Environment,
        occurred_at: DateTime<Utc>,
        received_at: DateTime<Utc>,
        screen: Option<Screen>,
        properties: BTreeMap<String, Value>,
    ) -> Result<Self, EventValidationError> {
        if event_name.is_browser_only() {
            return Err(EventValidationError::SourceNotAllowed);
        }
        let event = Self {
            event_id: Uuid::new_v4(),
            event_name,
            schema_version: 1,
            occurred_at,
            received_at,
            source,
            user_id: None,
            anonymous_id: None,
            session_id: None,
            context: EventContext::wedding_planning(environment, screen),
            properties,
        };
        event.validate()?;
        Ok(event)
    }

    /// Convert a browser payload using trusted collector-owned source and environment.
    pub fn from_browser(
        payload: BrowserEvent,
        environment: Environment,
        received_at: DateTime<Utc>,
    ) -> Result<Self, EventValidationError> {
        if !payload.analytics_consent {
            return Err(EventValidationError::ConsentRequired);
        }
        let event_name = EventName::parse(&payload.event_name)?;
        if !event_name.is_browser_only() {
            return Err(EventValidationError::SourceNotAllowed);
        }
        let screen = payload.screen.as_deref().map(Screen::from_route);
        let event = Self {
            event_id: payload.event_id,
            event_name,
            schema_version: 1,
            occurred_at: payload.occurred_at,
            received_at,
            source: EventSource::Web,
            user_id: None,
            anonymous_id: Some(validate_identifier(payload.anonymous_id, "anonymous_id")?),
            session_id: Some(validate_identifier(payload.session_id, "session_id")?),
            context: EventContext::wedding_planning(environment, screen),
            properties: payload.properties,
        };
        event.validate()?;
        Ok(event)
    }

    /// Attach first-party browser identifiers to a server-confirmed event.
    ///
    /// The integrating server must call this only after verifying its consent
    /// signal. Invalid or absent identifiers are omitted independently.
    pub fn set_browser_identity(
        &mut self,
        anonymous_id: Option<&str>,
        session_id: Option<&str>,
    ) -> Result<(), EventValidationError> {
        let anonymous_id = anonymous_id
            .map(|value| validate_identifier(value.to_owned(), "anonymous_id"))
            .transpose()?;
        let session_id = session_id
            .map(|value| validate_identifier(value.to_owned(), "session_id"))
            .transpose()?;
        self.anonymous_id = anonymous_id;
        self.session_id = session_id;
        Ok(())
    }

    /// Attach an opaque, verified account ID after checking consent and authentication.
    /// The caller must obtain this ID from its own trusted identity system.
    pub fn set_authenticated_user(&mut self, user_id: Uuid) -> Result<(), EventValidationError> {
        if user_id.is_nil() {
            return Err(EventValidationError::Identifier);
        }
        self.user_id = Some(user_id);
        Ok(())
    }

    /// Validate the envelope and event-specific allowlist before persistence.
    pub fn validate(&self) -> Result<(), EventValidationError> {
        if self.user_id.is_some_and(|id| id.is_nil()) {
            return Err(EventValidationError::Identifier);
        }
        if self.schema_version != 1 {
            return Err(EventValidationError::SchemaVersion);
        }
        if !self.context.analytics_consent {
            return Err(EventValidationError::ConsentRequired);
        }
        if self.context.app != "wedding_planning" {
            return Err(EventValidationError::Context);
        }
        if self.event_name.is_browser_only() {
            if self.source != EventSource::Web || self.context.screen.is_none() {
                return Err(EventValidationError::SourceNotAllowed);
            }
        } else if self.source == EventSource::Web {
            return Err(EventValidationError::SourceNotAllowed);
        }
        if self.properties.len() > 8 {
            return Err(EventValidationError::PropertyLimit);
        }
        for (key, value) in &self.properties {
            if key.len() > 40
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                return Err(EventValidationError::PropertyKey);
            }
            validate_value(value, 0)?;
        }
        match self.event_name {
            EventName::PageViewed => {
                if !self.properties.is_empty() {
                    return Err(EventValidationError::PropertyNotAllowed);
                }
            }
            EventName::EventCreated => {
                if self.properties.len() > 1
                    || self.properties.keys().any(|key| key != "event_type")
                    || self.properties.get("event_type").is_some_and(|value| {
                        !matches!(
                            value.as_str(),
                            Some("wedding" | "birthday" | "corporate" | "other")
                        )
                    })
                {
                    return Err(EventValidationError::PropertyNotAllowed);
                }
            }
            EventName::SignUp
            | EventName::Login
            | EventName::WebsitePublished
            | EventName::RsvpSubmitted
            | EventName::BroadcastSent => {
                if !self.properties.is_empty() {
                    return Err(EventValidationError::PropertyNotAllowed);
                }
            }
        }
        Ok(())
    }
}

/// Client-owned fields accepted by the first-party collector.
///
/// Source, environment, user identity, URL, referrer, and destination fields
/// are deliberately absent; the server supplies trusted envelope values.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserEvent {
    /// Stable event ID assigned by the browser wrapper.
    pub event_id: Uuid,
    /// Canonical event name. Browser collection currently accepts only `page_viewed`.
    pub event_name: String,
    /// Browser-observed time in UTC.
    pub occurred_at: DateTime<Utc>,
    /// Random first-party ID created only after analytics consent.
    pub anonymous_id: String,
    /// Per-tab/session ID created only after analytics consent.
    pub session_id: String,
    /// App route token normalized by the client; never a raw URL.
    pub screen: Option<String>,
    /// Explicit consent gate; `false` payloads are rejected.
    pub analytics_consent: bool,
    /// Event-specific allowlisted properties.
    #[serde(default)]
    pub properties: BTreeMap<String, Value>,
}

/// Analytics contract validation errors.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum EventValidationError {
    /// The event name is not in the current catalog.
    #[error("unknown analytics event")]
    UnknownEvent,
    /// The source is not permitted for this event.
    #[error("event source is not allowed")]
    SourceNotAllowed,
    /// Analytics consent is required for browser collection.
    #[error("analytics consent is required")]
    ConsentRequired,
    /// The envelope schema version is unsupported.
    #[error("unsupported analytics schema version")]
    SchemaVersion,
    /// Context values failed the app/environment allowlist.
    #[error("analytics context is invalid")]
    Context,
    /// The event has too many properties.
    #[error("analytics property limit exceeded")]
    PropertyLimit,
    /// A property key is malformed or too long.
    #[error("analytics property key is invalid")]
    PropertyKey,
    /// A property value is unsupported, too deep, or too large.
    #[error("analytics property value is invalid")]
    PropertyValue,
    /// A property is not permitted for this event.
    #[error("analytics property is not allowed for this event")]
    PropertyNotAllowed,
    /// A pseudonymous identifier is malformed or too long.
    #[error("analytics identifier is invalid")]
    Identifier,
}

impl EventValidationError {
    /// Stable diagnostic category without event values or identifiers.
    pub fn diagnostic_reason(&self) -> &'static str {
        match self {
            Self::UnknownEvent => "unknown_event",
            Self::SourceNotAllowed => "source_not_allowed",
            Self::ConsentRequired => "consent_required",
            Self::SchemaVersion => "schema_version",
            Self::Context => "context_invalid",
            Self::PropertyLimit => "property_limit",
            Self::PropertyKey => "property_key",
            Self::PropertyValue => "property_value",
            Self::PropertyNotAllowed => "property_not_allowed",
            Self::Identifier => "identifier_invalid",
        }
    }
}

fn validate_identifier(value: String, field: &str) -> Result<String, EventValidationError> {
    let valid = match field {
        "anonymous_id" => value.split_once('.').is_some_and(|(first, second)| {
            !first.is_empty()
                && !second.is_empty()
                && !second.contains('.')
                && first.bytes().all(|byte| byte.is_ascii_digit())
                && second.bytes().all(|byte| byte.is_ascii_digit())
                && first.parse::<u64>().is_ok_and(|number| number > 0)
                && second.parse::<u64>().is_ok_and(|number| number > 0)
        }),
        "session_id" => {
            value.bytes().all(|byte| byte.is_ascii_digit())
                && value.parse::<u64>().is_ok_and(|number| number > 0)
        }
        _ => false,
    };
    if value.len() > 64 || !valid {
        return Err(EventValidationError::Identifier);
    }
    Ok(value)
}

fn validate_value(value: &Value, depth: usize) -> Result<(), EventValidationError> {
    if depth > 2 {
        return Err(EventValidationError::PropertyValue);
    }
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => Ok(()),
        Value::String(value) if value.len() <= 80 => Ok(()),
        Value::String(_) => Err(EventValidationError::PropertyValue),
        Value::Array(values) if values.len() <= 8 => values
            .iter()
            .try_for_each(|value| validate_value(value, depth + 1)),
        Value::Object(values) if values.len() <= 8 => values
            .values()
            .try_for_each(|value| validate_value(value, depth + 1)),
        Value::Array(_) | Value::Object(_) => Err(EventValidationError::PropertyValue),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use serde_json::json;

    fn browser_event() -> BrowserEvent {
        BrowserEvent {
            event_id: Uuid::new_v4(),
            event_name: "page_viewed".into(),
            occurred_at: Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap(),
            anonymous_id: "1767323045000.952357260120".into(),
            session_id: "1767323045000".into(),
            screen: Some("public-invite-site".into()),
            analytics_consent: true,
            properties: BTreeMap::new(),
        }
    }

    #[test]
    fn browser_event_uses_server_context_and_normalized_screen() {
        let event = AnalyticsEvent::from_browser(
            browser_event(),
            Environment::Preview,
            Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 6).unwrap(),
        )
        .unwrap();

        assert_eq!(event.event_name, EventName::PageViewed);
        assert_eq!(event.source, EventSource::Web);
        assert_eq!(event.context.environment, Environment::Preview);
        assert_eq!(event.context.screen, Some(Screen::PublicInvite));
        let encoded = serde_json::to_string(&event).unwrap();
        assert!(!encoded.contains("referrer"));
        assert!(!encoded.contains("url"));
        assert!(!encoded.contains("user_id"));
    }

    #[test]
    fn consent_and_browser_event_name_are_enforced() {
        let mut event = browser_event();
        event.analytics_consent = false;
        assert_eq!(
            AnalyticsEvent::from_browser(event, Environment::Production, Utc::now()).unwrap_err(),
            EventValidationError::ConsentRequired
        );

        let mut event = browser_event();
        event.event_name = "sign_up".into();
        assert_eq!(
            AnalyticsEvent::from_browser(event, Environment::Production, Utc::now()).unwrap_err(),
            EventValidationError::SourceNotAllowed
        );
    }

    #[test]
    fn strict_browser_shape_rejects_identity_and_raw_location_fields() {
        let mut value = serde_json::to_value(browser_event()).unwrap();
        value["user_id"] = json!("someone@example.test");
        value["page_location"] = json!("https://example.test/invite/secret");
        assert!(serde_json::from_value::<BrowserEvent>(value).is_err());
    }

    #[test]
    fn server_events_enforce_event_specific_properties_and_value_limits() {
        let now = Utc::now();
        let invalid = BTreeMap::from([("event_type".into(), json!("not-a-real-type"))]);
        assert_eq!(
            AnalyticsEvent::new(
                EventName::EventCreated,
                EventSource::Api,
                Environment::Production,
                now,
                now,
                None,
                invalid,
            )
            .unwrap_err(),
            EventValidationError::PropertyNotAllowed
        );

        let valid = BTreeMap::from([("event_type".into(), json!("wedding"))]);
        assert!(AnalyticsEvent::new(
            EventName::EventCreated,
            EventSource::Api,
            Environment::Production,
            now,
            now,
            None,
            valid,
        )
        .is_ok());
    }

    #[test]
    fn server_event_identity_rejects_raw_or_oversized_values() {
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
        assert_eq!(
            event.set_browser_identity(Some("person@example.test"), None),
            Err(EventValidationError::Identifier)
        );
        assert_eq!(
            event.set_browser_identity(Some("44b8a550-d245-4f4d-bb97-f777d15acdf0"), None),
            Err(EventValidationError::Identifier)
        );
        assert_eq!(
            event.set_browser_identity(Some(&"x".repeat(65)), None),
            Err(EventValidationError::Identifier)
        );
    }
}
