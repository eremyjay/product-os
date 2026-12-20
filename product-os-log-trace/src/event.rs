use crate::{CodeLocation, Explanation};
use core::fmt;

/// Stable producer-owned event identifier. It must remain stable across
/// compatible releases; consumers use it to look up their own message policy.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct EventCode(&'static str);

impl EventCode {
    /// Creates a stable event code. Prefer the `product_os.<domain>.<action>`
    /// namespace and never include request-specific data in the code.
    pub const fn new(value: &'static str) -> Self {
        Self(value)
    }

    /// Returns the stable identifier string.
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for EventCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

/// A fixed-width opaque identifier, suitable for request, trace, or internal
/// entity correlation without carrying free-form user data.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Identifier(pub [u8; 16]);

/// Correlation metadata shared by an event and its consumer-side handler.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EventContext {
    /// Validated request identifier, if the event belongs to a request.
    pub request_id: Option<Identifier>,
    /// Trace identifier, if supplied by the host runtime.
    pub trace_id: Option<Identifier>,
}

/// Description of one supported field in an event schema.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FieldDescriptor {
    /// Stable field key.
    pub key: &'static str,
    /// The only permitted value variant for this field.
    pub kind: FieldKind,
    /// Whether every event using this descriptor must include the field.
    pub required: bool,
    /// Optional finite allowlist for categorical `Code` values.
    ///
    /// An empty slice leaves the producer-owned static category open.
    pub allowed_codes: &'static [&'static str],
    /// Meaning and safe-use guidance for this field.
    pub explanation: &'static str,
}

/// Constrained value kind permitted by an event field schema.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldKind {
    /// Reviewed crate-relative code pointer.
    CodeLocation,
    /// Bounded producer-reviewed human-readable diagnostic detail.
    Explanation,
    /// A bounded categorical value from producer-owned code.
    Code,
    /// An opaque internal numeric identifier.
    Id,
    /// An opaque fixed-width identifier.
    Identifier,
    /// Unsigned count or byte length.
    Count,
    /// Elapsed duration in milliseconds.
    DurationMs,
    /// HTTP or provider status code.
    StatusCode,
    /// Boolean state.
    Bool,
}

impl FieldDescriptor {
    /// Declares an explicitly allowlisted source-code pointer.
    pub const fn code_location(key: &'static str, guidance: &'static str) -> Self {
        Self::new(key, FieldKind::CodeLocation, guidance)
    }

    /// Declares a producer-reviewed explanation, exported only by consumer opt-in.
    pub const fn explanation(key: &'static str, guidance: &'static str) -> Self {
        Self::new(key, FieldKind::Explanation, guidance)
    }

    /// Creates a field descriptor with one permitted value kind.
    pub const fn new(key: &'static str, kind: FieldKind, explanation: &'static str) -> Self {
        Self {
            key,
            kind,
            required: false,
            allowed_codes: &[],
            explanation,
        }
    }

    /// Marks a field as required for every event that uses its descriptor.
    pub const fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Limits a categorical field to the listed producer-owned values.
    pub const fn code_with_values(
        key: &'static str,
        allowed_codes: &'static [&'static str],
        explanation: &'static str,
    ) -> Self {
        Self {
            key,
            kind: FieldKind::Code,
            required: false,
            allowed_codes,
            explanation,
        }
    }

    /// Creates a producer-owned categorical field without a finite allowlist.
    /// Prefer [`FieldDescriptor::code_with_values`] when the category domain
    /// is known and finite.
    pub const fn code(key: &'static str, explanation: &'static str) -> Self {
        Self::new(key, FieldKind::Code, explanation)
    }

    /// Creates an opaque numeric identifier field.
    pub const fn id(key: &'static str, explanation: &'static str) -> Self {
        Self::new(key, FieldKind::Id, explanation)
    }

    /// Creates a fixed-width identifier field.
    pub const fn identifier(key: &'static str, explanation: &'static str) -> Self {
        Self::new(key, FieldKind::Identifier, explanation)
    }

    /// Creates a count field.
    pub const fn count(key: &'static str, explanation: &'static str) -> Self {
        Self::new(key, FieldKind::Count, explanation)
    }

    /// Creates a duration-in-milliseconds field.
    pub const fn duration_ms(key: &'static str, explanation: &'static str) -> Self {
        Self::new(key, FieldKind::DurationMs, explanation)
    }

    /// Creates an HTTP or provider status-code field.
    pub const fn status_code(key: &'static str, explanation: &'static str) -> Self {
        Self::new(key, FieldKind::StatusCode, explanation)
    }

    /// Creates a boolean field.
    pub const fn boolean(key: &'static str, explanation: &'static str) -> Self {
        Self::new(key, FieldKind::Bool, explanation)
    }
}

/// Producer-owned operational meaning of an event. Consumers retain severity control.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EventOutcome {
    /// A legacy descriptor has no explicit classification.
    Unclassified,
    /// A measurement or observation that makes no completion claim.
    Observed,
    /// A lifecycle or operation has begun.
    Started,
    /// A lifecycle has ended or an operation returned.
    Completed,
    /// A specific operation succeeded.
    Succeeded,
    /// A request or decision was rejected.
    Rejected,
    /// Another attempt is planned or in progress.
    Retrying,
    /// A fallback or partial result reduced the available capability.
    Degraded,
    /// A previously impaired operation returned to normal.
    Recovered,
    /// An operation failed or unwound.
    Failed,
    /// A bounded wait expired.
    TimedOut,
    /// Observation ended before a result was established.
    Interrupted,
    /// The descriptor covers multiple outcomes selected by its event fields.
    Contextual,
}

impl EventOutcome {
    /// Stable lowercase representation for consumer policy and inspection.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unclassified => "unclassified",
            Self::Observed => "observed",
            Self::Started => "started",
            Self::Completed => "completed",
            Self::Succeeded => "succeeded",
            Self::Rejected => "rejected",
            Self::Retrying => "retrying",
            Self::Degraded => "degraded",
            Self::Recovered => "recovered",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
            Self::Interrupted => "interrupted",
            Self::Contextual => "contextual",
        }
    }
}

/// Producer-owned documentation for an event code and its allowed fields.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EventDescriptor {
    /// Stable code used by the consuming application registry.
    pub code: EventCode,
    /// Short statement of the event's meaning.
    pub explanation: &'static str,
    /// Exact point in the producer lifecycle at which this event is emitted.
    pub emitted_when: &'static str,
    /// Producer classification, independent of consumer severity.
    pub outcome: EventOutcome,
    /// Allowlisted event-specific fields.
    pub fields: &'static [FieldDescriptor],
}

impl EventDescriptor {
    /// Creates an event descriptor.
    pub const fn new(
        code: EventCode,
        explanation: &'static str,
        emitted_when: &'static str,
        fields: &'static [FieldDescriptor],
    ) -> Self {
        Self {
            code,
            explanation,
            emitted_when,
            outcome: EventOutcome::Unclassified,
            fields,
        }
    }

    /// Assigns the operational outcome of this descriptor.
    pub const fn with_outcome(mut self, outcome: EventOutcome) -> Self {
        self.outcome = outcome;
        self
    }
}

/// Constrained value types supported by the event contract.
///
/// Arbitrary strings, request bodies, credentials, and provider error messages
/// are intentionally not representable. Categorical strings must be static
/// literals owned by producer code. Reviewed dynamic explanations use the bounded
/// [`Explanation`] type and require an explicitly declared explanation field.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldValue<'a> {
    /// Reviewed crate-relative source-code pointer.
    CodeLocation(CodeLocation),
    /// Bounded text reviewed by the producer; consumers must explicitly allow it.
    Explanation(Explanation<'a>),
    /// A bounded categorical value from producer-owned code.
    Code(&'static str),
    /// An opaque internal numeric identifier.
    Id(u128),
    /// An opaque fixed-width identifier.
    Identifier(Identifier),
    /// Unsigned count or byte length.
    Count(u64),
    /// Elapsed duration in milliseconds.
    DurationMs(u64),
    /// HTTP or provider status code.
    StatusCode(u16),
    /// Boolean state.
    Bool(bool),
}

/// One allowlisted typed field attached to an event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EventField<'a> {
    /// Stable field key declared by the event descriptor.
    pub key: &'static str,
    /// Constrained field value.
    pub value: FieldValue<'a>,
}

impl<'a> EventField<'a> {
    /// Creates one event field.
    pub const fn new(key: &'static str, value: FieldValue<'a>) -> Self {
        Self { key, value }
    }
}

impl FieldValue<'_> {
    pub(crate) const fn kind(self) -> FieldKind {
        match self {
            Self::Explanation(_) => FieldKind::Explanation,
            Self::CodeLocation(_) => FieldKind::CodeLocation,
            Self::Code(_) => FieldKind::Code,
            Self::Id(_) => FieldKind::Id,
            Self::Identifier(_) => FieldKind::Identifier,
            Self::Count(_) => FieldKind::Count,
            Self::DurationMs(_) => FieldKind::DurationMs,
            Self::StatusCode(_) => FieldKind::StatusCode,
            Self::Bool(_) => FieldKind::Bool,
        }
    }
}

/// Event schema validation failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchemaError {
    /// A field key is not in the descriptor.
    UnknownField,
    /// A field key appears more than once.
    DuplicateField,
    /// A field value does not match its declared value kind.
    InvalidValueKind,
    /// A categorical value is outside its descriptor's finite allowlist.
    InvalidCodeValue,
    /// A required field was not supplied.
    MissingRequiredField,
}

/// Structured event with producer schema and correlation metadata.
#[derive(Clone, Copy, Debug)]
pub struct Event<'a> {
    /// Producer-owned event descriptor.
    pub descriptor: &'static EventDescriptor,
    /// Correlation context supplied by the producer/host.
    pub context: EventContext,
    /// Typed event fields.
    pub fields: &'a [EventField<'a>],
}

impl<'a> Event<'a> {
    /// Creates an event with empty correlation context.
    pub const fn new(descriptor: &'static EventDescriptor, fields: &'a [EventField<'a>]) -> Self {
        Self {
            descriptor,
            context: EventContext {
                request_id: None,
                trace_id: None,
            },
            fields,
        }
    }

    /// Returns a copy of this event with correlation context attached.
    pub const fn with_context(mut self, context: EventContext) -> Self {
        self.context = context;
        self
    }

    /// Checks declared keys, unique fields, value kinds, finite code domains,
    /// and required-field presence.
    pub fn validate(&self) -> Result<(), SchemaError> {
        for (index, field) in self.fields.iter().enumerate() {
            let Some(allowed) = self
                .descriptor
                .fields
                .iter()
                .find(|allowed| allowed.key == field.key)
            else {
                return Err(SchemaError::UnknownField);
            };
            if self.fields[..index]
                .iter()
                .any(|previous| previous.key == field.key)
            {
                return Err(SchemaError::DuplicateField);
            }
            if field.value.kind() != allowed.kind {
                return Err(SchemaError::InvalidValueKind);
            }
            if let FieldValue::Code(value) = field.value {
                if !allowed.allowed_codes.is_empty()
                    && !allowed.allowed_codes.iter().any(|code| *code == value)
                {
                    return Err(SchemaError::InvalidCodeValue);
                }
            }
        }
        for allowed in self.descriptor.fields {
            if allowed.required && !self.fields.iter().any(|field| field.key == allowed.key) {
                return Err(SchemaError::MissingRequiredField);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcome_is_explicit_and_legacy_descriptors_remain_unclassified() {
        let descriptor =
            EventDescriptor::new(EventCode::new("product_os.test"), "Test", "On test", &[]);
        assert_eq!(descriptor.outcome, EventOutcome::Unclassified);
        let classified = descriptor.with_outcome(EventOutcome::TimedOut);
        assert_eq!(classified.outcome.as_str(), "timed_out");
        assert_eq!(descriptor.outcome.as_str(), "unclassified");
    }

    static FIELDS: &[FieldDescriptor] = &[FieldDescriptor::count("count", "Safe item count")];
    static DESCRIPTOR: EventDescriptor = EventDescriptor::new(
        EventCode::new("product_os.test.completed"),
        "Test event",
        "After completion",
        FIELDS,
    )
    .with_outcome(crate::EventOutcome::Completed);

    #[test]
    fn event_accepts_declared_typed_fields() {
        let fields = [EventField::new("count", FieldValue::Count(3))];
        assert!(Event::new(&DESCRIPTOR, &fields).validate().is_ok());
    }

    #[test]
    fn event_rejects_unknown_and_duplicate_fields() {
        let unknown = [EventField::new(
            "raw_email",
            FieldValue::Code("not-safe-to-use"),
        )];
        assert_eq!(
            Event::new(&DESCRIPTOR, &unknown).validate(),
            Err(SchemaError::UnknownField)
        );
        let duplicate = [
            EventField::new("count", FieldValue::Count(1)),
            EventField::new("count", FieldValue::Count(2)),
        ];
        assert_eq!(
            Event::new(&DESCRIPTOR, &duplicate).validate(),
            Err(SchemaError::DuplicateField)
        );
    }

    #[test]
    fn event_rejects_a_value_kind_mismatch() {
        let mismatch = [EventField::new("count", FieldValue::Code("three"))];
        assert_eq!(
            Event::new(&DESCRIPTOR, &mismatch).validate(),
            Err(SchemaError::InvalidValueKind)
        );
    }
}
