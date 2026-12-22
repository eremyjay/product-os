//! Opt-in exception diagnostics: bounded raw intake, host processing, then storage.
//!
//! Bounds are not redaction. Hosts must authenticate/rate-limit intake and provide
//! a processor that removes secrets and personal data. No default processor or
//! persistence is installed. Neither raw nor sanitized reports implement Debug,
//! Display, or serialization. Only the sanitized type can reach a sink.

use crate::{
    DispatchError, Event, EventCode, EventContext, EventDescriptor, EventField, FieldDescriptor,
    FieldValue, Identifier, LogTrace,
};
use alloc::{string::String, vec::Vec};

/// Current diagnostic envelope version.
pub const SCHEMA_VERSION: u16 = 1;
/// Aggregate UTF-8 bytes accepted across all raw textual fields.
pub const MAX_REPORT_BYTES: usize = 64 * 1024;
/// Maximum exception or cause message bytes.
pub const MAX_MESSAGE_BYTES: usize = 4 * 1024;
/// Maximum stack rendering bytes.
pub const MAX_STACK_BYTES: usize = 32 * 1024;
/// Maximum flattened cause-chain length (nested input must be flattened by the host).
pub const MAX_CAUSES: usize = 8;
/// Maximum processed stack frames.
pub const MAX_FRAMES: usize = 64;

/// Finite diagnostic severity; intake values are claims until processed by the host.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiagnosticLevel {
    /// Error diagnostic.
    Error,
    /// Warning diagnostic.
    Warning,
}
impl DiagnosticLevel {
    /// Strict V1 wire-value conversion.
    pub fn parse(value: &str) -> Result<Self, DiagnosticError> {
        match value {
            "error" => Ok(Self::Error),
            "warning" => Ok(Self::Warning),
            _ => Err(DiagnosticError::UnknownLevel),
        }
    }
    /// Stable summary category.
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// Finite reporting source, independent of host identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiagnosticSource {
    /// Vue exception callback.
    VueErrorHandler,
    /// Browser window error callback.
    WindowError,
    /// Unhandled promise rejection.
    UnhandledRejection,
    /// Vue warning callback.
    VueWarning,
    /// Explicit application report, including Rust errors.
    ExplicitReport,
}
impl DiagnosticSource {
    /// Strict V1 wire-value conversion.
    pub fn parse(value: &str) -> Result<Self, DiagnosticError> {
        match value {
            "vue_error_handler" => Ok(Self::VueErrorHandler),
            "window_error" => Ok(Self::WindowError),
            "unhandled_rejection" => Ok(Self::UnhandledRejection),
            "vue_warning" => Ok(Self::VueWarning),
            "explicit_report" => Ok(Self::ExplicitReport),
            _ => Err(DiagnosticError::UnknownSource),
        }
    }
    /// Stable summary category.
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::VueErrorHandler => "vue_error_handler",
            Self::WindowError => "window_error",
            Self::UnhandledRejection => "unhandled_rejection",
            Self::VueWarning => "vue_warning",
            Self::ExplicitReport => "explicit_report",
        }
    }
}

/// Bounded failure codes; never carry intake text, processor messages, or sink errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiagnosticError {
    /// Unsupported wire schema.
    UnsupportedVersion,
    /// Unknown wire severity.
    UnknownLevel,
    /// Unknown wire reporting source.
    UnknownSource,
    /// A field exceeded its byte limit.
    FieldTooLarge,
    /// Aggregate report text exceeded its limit.
    ReportTooLarge,
    /// Too many causes.
    TooManyCauses,
    /// Too many sanitized frames.
    TooManyFrames,
    /// Claimed occurrence time is outside the host's accepted skew window.
    TimestampOutOfRange,
    /// Invalid sanitized text or frame shape.
    InvalidProcessedShape,
    /// Host processor rejected the report or could not safely process it.
    ProcessingRejected,
    /// Host sink failed; no retry is implied (a write may already have occurred).
    SinkFailed,
}

/// Untrusted exception/cause text. Intentionally has no Debug, Display, or serde implementation.
pub struct RawException {
    /// Untrusted exception type/name.
    pub name: String,
    /// Untrusted exception message.
    pub message: String,
    /// Optional untrusted stack rendering.
    pub stack_trace: Option<String>,
}

/// Intake claims only. Authenticated identity and authoritative correlation come from the host.
pub struct RawDiagnosticInput {
    /// Wire version, validated before processing.
    pub schema_version: u16,
    /// Claimed severity, subject to host processing.
    pub level: DiagnosticLevel,
    /// Claimed source, subject to endpoint policy.
    pub source: DiagnosticSource,
    /// Optional claimed Unix timestamp in milliseconds, parsed by the HTTP host.
    pub occurred_at_ms: Option<u64>,
    /// Optional untrusted route (including potential personal data).
    pub route: Option<String>,
    /// Client instance hint; not authentication.
    pub client_instance_id: Option<Identifier>,
    /// Client request hint; not authoritative request correlation.
    pub related_request_id: Option<Identifier>,
    /// Root exception.
    pub exception: RawException,
    /// Flattened cause chain, nearest cause first.
    pub causes: Vec<RawException>,
}

/// Explicit host decision about Rust backtrace capture. No capture occurs by default.
#[cfg(feature = "std")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BacktraceCapture {
    /// Leave the input unchanged and do not capture a backtrace.
    Disabled,
    /// Respect the runtime's RUST_BACKTRACE/RUST_LIB_BACKTRACE setting.
    Environment,
    /// Capture regardless of environment, for an explicitly authorized investigation.
    Force,
}

/// Metadata only; captured paths and symbols remain untrusted inside the input.
#[cfg(feature = "std")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StackCaptureOutcome {
    /// Whether a backtrace was captured (platform/environment may disable it).
    pub captured: bool,
    /// Whether rendering exceeded the stack byte bound.
    pub truncated: bool,
}

#[cfg(feature = "std")]
impl RawDiagnosticInput {
    /// Capture at this call site, not at the original error site. Invoke near the failure.
    /// Captured symbols/paths remain raw and must pass host processing before storage.
    pub fn capture_rust_backtrace(&mut self, policy: BacktraceCapture) -> StackCaptureOutcome {
        use core::fmt::Write;
        let backtrace = match policy {
            BacktraceCapture::Disabled => {
                return StackCaptureOutcome {
                    captured: false,
                    truncated: false,
                }
            }
            BacktraceCapture::Environment => std::backtrace::Backtrace::capture(),
            BacktraceCapture::Force => std::backtrace::Backtrace::force_capture(),
        };
        if backtrace.status() != std::backtrace::BacktraceStatus::Captured {
            return StackCaptureOutcome {
                captured: false,
                truncated: false,
            };
        }
        let mut output = BoundedStack {
            text: String::new(),
            truncated: false,
        };
        let _ = write!(&mut output, "{backtrace}");
        let truncated = output.truncated;
        self.exception.stack_trace = Some(output.text);
        StackCaptureOutcome {
            captured: true,
            truncated,
        }
    }
}

#[cfg(feature = "std")]
struct BoundedStack {
    text: String,
    truncated: bool,
}
#[cfg(feature = "std")]
impl core::fmt::Write for BoundedStack {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        let remaining = MAX_STACK_BYTES.saturating_sub(self.text.len());
        let mut end = remaining.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        self.text.push_str(&text[..end]);
        self.truncated |= end != text.len();
        Ok(())
    }
}

/// Validated bounds with still-untrusted contents. Never pass its text to ordinary logging.
///
/// ```compile_fail
/// # use product_os_log_trace::diagnostics::RawDiagnosticReport;
/// fn log_raw(raw: &RawDiagnosticReport) { println!("{raw:?}"); }
/// ```
pub struct RawDiagnosticReport {
    input: RawDiagnosticInput,
}
impl RawDiagnosticReport {
    /// Validate text/count bounds and timestamps before a host processor sees the report.
    /// The host must enforce the encoded HTTP body limit before decoding/allocating this input.
    pub fn validate(
        input: RawDiagnosticInput,
        received_at_ms: u64,
        max_clock_skew_ms: u64,
    ) -> Result<Self, DiagnosticError> {
        if input.schema_version != SCHEMA_VERSION {
            return Err(DiagnosticError::UnsupportedVersion);
        }
        if input.causes.len() > MAX_CAUSES {
            return Err(DiagnosticError::TooManyCauses);
        }
        if let Some(time) = input.occurred_at_ms {
            if time.abs_diff(received_at_ms) > max_clock_skew_ms {
                return Err(DiagnosticError::TimestampOutOfRange);
            }
        }
        let mut bytes = 0;
        if let Some(route) = &input.route {
            add_field(route, 2048, &mut bytes)?;
        }
        for exception in core::iter::once(&input.exception).chain(input.causes.iter()) {
            add_field(&exception.name, 256, &mut bytes)?;
            add_field(&exception.message, MAX_MESSAGE_BYTES, &mut bytes)?;
            if let Some(stack) = &exception.stack_trace {
                add_field(stack, MAX_STACK_BYTES, &mut bytes)?;
            }
        }
        Ok(Self { input })
    }
    /// Access untrusted claims inside the host processing boundary.
    pub fn input(&self) -> &RawDiagnosticInput {
        &self.input
    }
}

fn add_field(value: &str, max: usize, total: &mut usize) -> Result<(), DiagnosticError> {
    if value.len() > max {
        return Err(DiagnosticError::FieldTooLarge);
    }
    *total = total
        .checked_add(value.len())
        .ok_or(DiagnosticError::ReportTooLarge)?;
    if *total > MAX_REPORT_BYTES {
        return Err(DiagnosticError::ReportTooLarge);
    }
    Ok(())
}

/// Host-owned metadata. Never populate this directly from untrusted report claims.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DiagnosticContext {
    /// Host-selected application category.
    pub app: &'static str,
    /// Host-selected environment category.
    pub environment: &'static str,
    /// Host-selected release identifier.
    pub release_id: Option<Identifier>,
    /// Trusted receive time in Unix milliseconds.
    pub received_at_ms: u64,
    /// Authoritative request/trace context from the host.
    pub event_context: EventContext,
}

/// Host-reviewed first-party source frame. Fields are validated again before storage.
pub struct ProcessedFrame {
    /// Relative source path without URLs, credentials, query strings, or traversal.
    pub source: String,
    /// Host-reviewed function label.
    pub function: Option<String>,
    /// One-based source line, when known.
    pub line: Option<u32>,
    /// One-based source column, when known (requires a line).
    pub column: Option<u32>,
}

/// Host-processed exception text; the host is responsible for actual redaction.
pub struct ProcessedException {
    /// Sanitized exception name.
    pub name: String,
    /// Sanitized, useful explanation.
    pub message: String,
    /// Optional sanitized rendering for an explicitly enabled investigation.
    pub stack_trace: Option<String>,
}

/// Processor output. This is not a sink-accepted report until the pipeline validates it.
/// No constructor or validator can prove that a host policy removed every secret.
pub struct ProcessedDiagnostic {
    /// Host-selected severity, independent of the client's claimed severity.
    pub level: DiagnosticLevel,
    /// Host-approved source category.
    pub source: DiagnosticSource,
    /// Processed root exception.
    pub exception: ProcessedException,
    /// Processed flattened causes.
    pub causes: Vec<ProcessedException>,
    /// Normalized, approved first-party source frames.
    pub frames: Vec<ProcessedFrame>,
    /// Optional host-computed keyed fingerprint. Never use a plain hash of low-entropy text.
    pub fingerprint: Option<Identifier>,
}

/// Host policy responsible for validation, normalization, redaction, and severity selection.
pub trait DiagnosticProcessor {
    /// Reject when processing cannot establish the host's privacy policy.
    fn process(
        &self,
        raw: &RawDiagnosticReport,
        context: &DiagnosticContext,
    ) -> Result<ProcessedDiagnostic, DiagnosticError>;
}

/// Only the pipeline can construct this sink-accepted type; text remains private by default.
///
/// ```compile_fail
/// # use product_os_log_trace::diagnostics::{DiagnosticSink, RawDiagnosticReport};
/// fn persist_raw(sink: &dyn DiagnosticSink, raw: &RawDiagnosticReport) { sink.store(raw); }
/// ```
pub struct SanitizedDiagnosticReport {
    context: DiagnosticContext,
    processed: ProcessedDiagnostic,
}
impl SanitizedDiagnosticReport {
    /// Host-owned metadata for restricted storage.
    pub fn context(&self) -> &DiagnosticContext {
        &self.context
    }
    /// Sanitized values for explicit sink serialization, never ordinary event export.
    pub fn processed(&self) -> &ProcessedDiagnostic {
        &self.processed
    }
}

/// Restricted host storage. Implement retention/access controls in the host; never log raw errors.
pub trait DiagnosticSink {
    /// Store processed data and return a host-generated opaque record identifier.
    fn store(&self, report: &SanitizedDiagnosticReport) -> Result<Identifier, DiagnosticError>;
}

/// Result after successful storage; summary delivery failure must not trigger a duplicate store retry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StoredDiagnostic {
    /// Sink-owned diagnostic record identifier.
    pub report_id: Identifier,
    /// Independent ordinary-event dispatch result.
    pub summary_delivery: Result<(), DispatchError>,
}

/// Process once, validate output, store once, and emit one payload-free summary.
/// Processor/sink failures do not recurse or enter ordinary event hooks. Hosts can count them.
pub fn submit(
    raw: &RawDiagnosticReport,
    context: DiagnosticContext,
    processor: &dyn DiagnosticProcessor,
    sink: &dyn DiagnosticSink,
    log_trace: &LogTrace,
) -> Result<StoredDiagnostic, DiagnosticError> {
    let report = process_report(raw, context, processor)?;
    let report_id = sink
        .store(&report)
        .map_err(|_| DiagnosticError::SinkFailed)?;
    Ok(StoredDiagnostic {
        report_id,
        summary_delivery: emit_stored_summary(&report, report_id, log_trace),
    })
}

/// Process and validate a report before an asynchronous host storage operation.
/// The returned value contains only host-processed data. The host must persist it
/// successfully before calling `emit_stored_summary`.
pub fn process_report(
    raw: &RawDiagnosticReport,
    context: DiagnosticContext,
    processor: &dyn DiagnosticProcessor,
) -> Result<SanitizedDiagnosticReport, DiagnosticError> {
    let processed = processor
        .process(raw, &context)
        .map_err(|_| DiagnosticError::ProcessingRejected)?;
    validate_processed(&processed)?;
    Ok(SanitizedDiagnosticReport { context, processed })
}

/// Emit a payload-free summary after the host has successfully stored the report.
/// A dispatch failure does not undo the write and must not trigger a duplicate write.
pub fn emit_stored_summary(
    report: &SanitizedDiagnosticReport,
    report_id: Identifier,
    log_trace: &LogTrace,
) -> Result<(), DispatchError> {
    let mut fields = alloc::vec![
        EventField::new("report_id", FieldValue::Identifier(report_id)),
        EventField::new("level", FieldValue::Code(report.processed.level.as_code())),
        EventField::new(
            "source",
            FieldValue::Code(report.processed.source.as_code()),
        ),
        EventField::new(
            "cause_count",
            FieldValue::Count(report.processed.causes.len() as u64),
        ),
        EventField::new(
            "frame_count",
            FieldValue::Count(report.processed.frames.len() as u64),
        ),
    ];
    if let Some(fingerprint) = report.processed.fingerprint {
        fields.push(EventField::new(
            "fingerprint",
            FieldValue::Identifier(fingerprint),
        ));
    }
    log_trace
        .emit(&Event::new(&EXCEPTION_ACCEPTED, &fields).with_context(report.context.event_context))
}

fn safe_text(value: &str, multiline: bool) -> bool {
    !value.chars().any(|ch| (ch.is_control() && !(multiline && matches!(ch, '\n' | '\t')))
        || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}'))
}
fn validate_processed(value: &ProcessedDiagnostic) -> Result<(), DiagnosticError> {
    if value.causes.len() > MAX_CAUSES {
        return Err(DiagnosticError::TooManyCauses);
    }
    if value.frames.len() > MAX_FRAMES {
        return Err(DiagnosticError::TooManyFrames);
    }
    let mut total = 0;
    for exception in core::iter::once(&value.exception).chain(value.causes.iter()) {
        add_field(&exception.name, 256, &mut total)?;
        add_field(&exception.message, MAX_MESSAGE_BYTES, &mut total)?;
        if exception.name.is_empty()
            || exception.message.is_empty()
            || !safe_text(&exception.name, false)
            || !safe_text(&exception.message, true)
        {
            return Err(DiagnosticError::InvalidProcessedShape);
        }
        if let Some(stack) = &exception.stack_trace {
            add_field(stack, MAX_STACK_BYTES, &mut total)?;
            if !safe_text(stack, true) {
                return Err(DiagnosticError::InvalidProcessedShape);
            }
        }
    }
    for frame in &value.frames {
        add_field(&frame.source, 256, &mut total)?;
        if frame.source.is_empty()
            || frame.source.starts_with('/')
            || !frame
                .source
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.'))
            || frame
                .source
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
            || frame.line == Some(0)
            || frame.column == Some(0)
            || (frame.column.is_some() && frame.line.is_none())
        {
            return Err(DiagnosticError::InvalidProcessedShape);
        }
        if let Some(function) = &frame.function {
            add_field(function, 256, &mut total)?;
            if !safe_text(function, false) {
                return Err(DiagnosticError::InvalidProcessedShape);
            }
        }
    }
    Ok(())
}

static SUMMARY_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::identifier("report_id", "Host-owned stored diagnostic identifier.").required(),
    FieldDescriptor::code("level", "Host-approved severity.").required(),
    FieldDescriptor::code("source", "Host-approved source category.").required(),
    FieldDescriptor::count("cause_count", "Sanitized cause count.").required(),
    FieldDescriptor::count("frame_count", "Sanitized first-party frame count.").required(),
    FieldDescriptor::identifier("fingerprint", "Optional host-computed keyed fingerprint."),
];
/// Payload-free summary emitted only after successful processing and persistence.
pub static EXCEPTION_ACCEPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.diagnostics.exception.accepted"), "A sanitized diagnostic was stored.",
    "After host processing and successful sink storage; never includes exception text or stack contents.", SUMMARY_FIELDS,
)
    .with_outcome(crate::EventOutcome::Succeeded);
/// Diagnostic event manifest for consumer policy validation.
pub static ALL: &[&EventDescriptor] = &[&EXCEPTION_ACCEPTED];

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{format, vec};
    use core::cell::{Cell, RefCell};

    fn input() -> RawDiagnosticInput {
        RawDiagnosticInput {
            schema_version: 1,
            level: DiagnosticLevel::Error,
            source: DiagnosticSource::ExplicitReport,
            occurred_at_ms: Some(100),
            route: None,
            client_instance_id: None,
            related_request_id: None,
            exception: RawException {
                name: "Error".into(),
                message: "failure".into(),
                stack_trace: None,
            },
            causes: vec![],
        }
    }
    fn context() -> DiagnosticContext {
        DiagnosticContext {
            app: "test",
            environment: "test",
            release_id: None,
            received_at_ms: 100,
            event_context: EventContext {
                request_id: Some(Identifier([9; 16])),
                trace_id: None,
                span_id: None,
                operation_id: None,
            },
        }
    }
    fn processed() -> ProcessedDiagnostic {
        ProcessedDiagnostic {
            level: DiagnosticLevel::Warning,
            source: DiagnosticSource::ExplicitReport,
            exception: ProcessedException {
                name: "DependencyError".into(),
                message: "Dependency request failed; inspect the service handler.".into(),
                stack_trace: Some("at service_handler (src/service.rs:42:3)".into()),
            },
            causes: vec![ProcessedException {
                name: "TransportError".into(),
                message: "Connection ended before completion.".into(),
                stack_trace: None,
            }],
            frames: vec![ProcessedFrame {
                source: "src/service.rs".into(),
                function: Some("service_handler".into()),
                line: Some(42),
                column: Some(3),
            }],
            fingerprint: Some(Identifier([7; 16])),
        }
    }
    // This deliberately restrictive fixture policy maps known failures to reviewed
    // text. It is not a generic redactor and must not be deployed as one.
    struct FixtureProcessor;
    impl DiagnosticProcessor for FixtureProcessor {
        fn process(
            &self,
            _: &RawDiagnosticReport,
            _: &DiagnosticContext,
        ) -> Result<ProcessedDiagnostic, DiagnosticError> {
            Ok(processed())
        }
    }
    #[derive(Default)]
    struct Sink {
        calls: Cell<usize>,
        text: RefCell<String>,
        fail: bool,
    }
    impl DiagnosticSink for Sink {
        fn store(&self, report: &SanitizedDiagnosticReport) -> Result<Identifier, DiagnosticError> {
            self.calls.set(self.calls.get() + 1);
            assert_eq!(
                report.context().event_context.request_id,
                Some(Identifier([9; 16]))
            );
            let data = report.processed();
            let mut text = self.text.borrow_mut();
            text.push_str(&data.exception.message);
            text.push_str(data.exception.stack_trace.as_deref().unwrap_or(""));
            for cause in &data.causes {
                text.push_str(&cause.message);
            }
            for frame in &data.frames {
                text.push_str(&frame.source);
            }
            if self.fail {
                Err(DiagnosticError::SinkFailed)
            } else {
                Ok(Identifier([3; 16]))
            }
        }
    }

    #[test]
    fn validates_version_enums_clock_and_each_raw_bound() {
        assert_eq!(
            DiagnosticLevel::parse("ERROR"),
            Err(DiagnosticError::UnknownLevel)
        );
        assert_eq!(
            DiagnosticSource::parse("unknown"),
            Err(DiagnosticError::UnknownSource)
        );
        assert_eq!(
            DiagnosticLevel::parse("warning"),
            Ok(DiagnosticLevel::Warning)
        );
        assert_eq!(
            DiagnosticSource::parse("window_error"),
            Ok(DiagnosticSource::WindowError)
        );
        let mut raw = input();
        raw.schema_version = 2;
        assert!(matches!(
            RawDiagnosticReport::validate(raw, 100, 5),
            Err(DiagnosticError::UnsupportedVersion)
        ));
        let mut raw = input();
        raw.occurred_at_ms = Some(u64::MAX);
        assert!(matches!(
            RawDiagnosticReport::validate(raw, 100, 5),
            Err(DiagnosticError::TimestampOutOfRange)
        ));
        for field in 0..4 {
            let mut raw = input();
            match field {
                0 => raw.exception.name = "x".repeat(257),
                1 => raw.exception.message = "x".repeat(MAX_MESSAGE_BYTES + 1),
                2 => raw.exception.stack_trace = Some("x".repeat(MAX_STACK_BYTES + 1)),
                _ => raw.route = Some("x".repeat(2049)),
            }
            assert!(matches!(
                RawDiagnosticReport::validate(raw, 100, 5),
                Err(DiagnosticError::FieldTooLarge)
            ));
        }
        let mut raw = input();
        raw.causes = (0..9)
            .map(|_| RawException {
                name: "x".into(),
                message: "x".into(),
                stack_trace: None,
            })
            .collect();
        assert!(matches!(
            RawDiagnosticReport::validate(raw, 100, 5),
            Err(DiagnosticError::TooManyCauses)
        ));
        let mut raw = input();
        raw.exception.stack_trace = Some("x".repeat(MAX_STACK_BYTES));
        raw.causes.push(RawException {
            name: "x".into(),
            message: "x".into(),
            stack_trace: Some("x".repeat(MAX_STACK_BYTES)),
        });
        assert!(matches!(
            RawDiagnosticReport::validate(raw, 100, 5),
            Err(DiagnosticError::ReportTooLarge)
        ));
        let mut raw = input();
        raw.exception.message = "é".repeat(MAX_MESSAGE_BYTES / 2);
        assert!(RawDiagnosticReport::validate(raw, 105, 5).is_ok());
    }

    #[test]
    fn rejects_unsafe_processed_frames_controls_and_output_limits() {
        for path in [
            "/private/file.rs",
            "../file.rs",
            "src/../file.rs",
            "https://host/file.js?token=x",
            "src\\file.rs",
            "src//file.rs",
        ] {
            let mut output = processed();
            output.frames[0].source = path.into();
            assert_eq!(
                validate_processed(&output),
                Err(DiagnosticError::InvalidProcessedShape)
            );
        }
        for text in ["bad\u{1b}[31m", "bad\u{202e}", "bad\0"] {
            let mut output = processed();
            output.exception.message = text.into();
            assert_eq!(
                validate_processed(&output),
                Err(DiagnosticError::InvalidProcessedShape)
            );
        }
        let mut output = processed();
        output.frames[0].line = Some(0);
        assert_eq!(
            validate_processed(&output),
            Err(DiagnosticError::InvalidProcessedShape)
        );
        let mut output = processed();
        output.frames[0].line = None;
        assert_eq!(
            validate_processed(&output),
            Err(DiagnosticError::InvalidProcessedShape)
        );
        let mut output = processed();
        output.exception.stack_trace = Some("x".repeat(MAX_STACK_BYTES + 1));
        assert_eq!(
            validate_processed(&output),
            Err(DiagnosticError::FieldTooLarge)
        );
        let mut output = processed();
        output.frames = (0..65)
            .map(|_| ProcessedFrame {
                source: "src/a.rs".into(),
                function: None,
                line: None,
                column: None,
            })
            .collect();
        assert_eq!(
            validate_processed(&output),
            Err(DiagnosticError::TooManyFrames)
        );
        assert_eq!(validate_processed(&processed()), Ok(()));
    }

    struct SummaryHook {
        calls: core::sync::atomic::AtomicUsize,
        fail: bool,
    }
    impl crate::EventHook for SummaryHook {
        fn emit(&self, event: &Event<'_>) -> Result<(), crate::EmitError> {
            self.calls
                .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            event.validate().unwrap();
            assert!(event.fields.iter().any(|field| field.key == "fingerprint"
                && field.value == FieldValue::Identifier(Identifier([7; 16]))));
            for field in event.fields {
                assert!(matches!(
                    field.value,
                    FieldValue::Identifier(_)
                        | FieldValue::Count(_)
                        | FieldValue::Code("warning" | "explicit_report")
                ));
            }
            if self.fail {
                Err(crate::EmitError)
            } else {
                Ok(())
            }
        }
    }
    #[test]
    fn stores_only_processed_payload_and_emits_reference_only_summary() {
        let secrets = [
            "Bearer PRIVATE_TOKEN",
            "https://u:p@host/a?secret=PRIVATE_QUERY",
            "private@example.test",
            "+1-555-0101",
            "invite_PRIVATE_ID",
        ];
        let mut raw = input();
        raw.exception.message = secrets.join(" ");
        raw.exception.stack_trace = Some(secrets.join("\n"));
        let raw = RawDiagnosticReport::validate(raw, 100, 0).ok().unwrap();
        let sink = Sink::default();
        let hook = alloc::boxed::Box::leak(alloc::boxed::Box::new(SummaryHook {
            calls: core::sync::atomic::AtomicUsize::new(0),
            fail: false,
        }));
        let stored = submit(
            &raw,
            context(),
            &FixtureProcessor,
            &sink,
            &LogTrace::from_static(hook),
        )
        .unwrap();
        assert_eq!(stored.report_id, Identifier([3; 16]));
        assert_eq!(stored.summary_delivery, Ok(()));
        assert_eq!(sink.calls.get(), 1);
        assert!(sink.text.borrow().contains("src/service.rs:42:3"));
        for secret in secrets {
            assert!(!sink.text.borrow().contains(secret));
        }
        assert!(!format!("{stored:?}").contains("PRIVATE"));
    }
    #[test]
    fn failures_do_not_recurse_or_retry_storage() {
        struct Reject;
        impl DiagnosticProcessor for Reject {
            fn process(
                &self,
                _: &RawDiagnosticReport,
                _: &DiagnosticContext,
            ) -> Result<ProcessedDiagnostic, DiagnosticError> {
                Err(DiagnosticError::ProcessingRejected)
            }
        }
        let raw = RawDiagnosticReport::validate(input(), 100, 0).ok().unwrap();
        let sink = Sink::default();
        let hook = alloc::boxed::Box::leak(alloc::boxed::Box::new(SummaryHook {
            calls: core::sync::atomic::AtomicUsize::new(0),
            fail: true,
        }));
        let trace = LogTrace::from_static(hook);
        assert_eq!(
            submit(&raw, context(), &Reject, &sink, &trace),
            Err(DiagnosticError::ProcessingRejected)
        );
        assert_eq!(sink.calls.get(), 0);
        let bad_sink = Sink {
            fail: true,
            ..Sink::default()
        };
        assert_eq!(
            submit(&raw, context(), &FixtureProcessor, &bad_sink, &trace),
            Err(DiagnosticError::SinkFailed)
        );
        assert_eq!(bad_sink.calls.get(), 1);
        assert_eq!(hook.calls.load(core::sync::atomic::Ordering::Relaxed), 0);
        let stored = submit(&raw, context(), &FixtureProcessor, &sink, &trace).unwrap();
        assert_eq!(stored.summary_delivery, Err(DispatchError::HookFailed));
        assert_eq!(sink.calls.get(), 1);
        assert_eq!(hook.calls.load(core::sync::atomic::Ordering::Relaxed), 1);
    }
    #[test]
    fn invalid_processor_output_never_reaches_sink() {
        struct Invalid;
        impl DiagnosticProcessor for Invalid {
            fn process(
                &self,
                _: &RawDiagnosticReport,
                _: &DiagnosticContext,
            ) -> Result<ProcessedDiagnostic, DiagnosticError> {
                let mut value = processed();
                value.frames[0].source = "https://secret.test/a?token=PRIVATE".into();
                Ok(value)
            }
        }
        let raw = RawDiagnosticReport::validate(input(), 100, 0).ok().unwrap();
        let sink = Sink::default();
        assert_eq!(
            submit(&raw, context(), &Invalid, &sink, &LogTrace::noop()),
            Err(DiagnosticError::InvalidProcessedShape)
        );
        assert_eq!(sink.calls.get(), 0);
    }

    #[cfg(feature = "std")]
    #[test]
    fn stack_capture_is_explicit_and_rendering_is_utf8_bounded() {
        use core::fmt::Write;
        let mut raw = input();
        assert_eq!(
            raw.capture_rust_backtrace(BacktraceCapture::Disabled),
            StackCaptureOutcome {
                captured: false,
                truncated: false
            }
        );
        assert!(raw.exception.stack_trace.is_none());
        let mut output = BoundedStack {
            text: String::new(),
            truncated: false,
        };
        output.write_str(&"x".repeat(MAX_STACK_BYTES - 1)).unwrap();
        output.write_str("é").unwrap();
        assert_eq!(output.text.len(), MAX_STACK_BYTES - 1);
        assert!(output.truncated);
        let outcome = raw.capture_rust_backtrace(BacktraceCapture::Force);
        if outcome.captured {
            assert!(raw.exception.stack_trace.as_ref().unwrap().len() <= MAX_STACK_BYTES);
        }
    }
}
