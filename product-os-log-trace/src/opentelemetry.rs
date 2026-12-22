//! OpenTelemetry bridge for a host-installed `tracing` subscriber and
//! `tracing-opentelemetry` layer. This module never installs global providers.

use crate::spans::{SpanContext, SpanHandle, SpanHook, SpanId, SpanKind, SpanOutcome};
use crate::{EventField, FieldValue, Identifier};
use ::opentelemetry::{
    trace::{
        SpanContext as OtelContext, SpanId as OtelSpanId, Status, TraceContextExt, TraceFlags,
        TraceId, TraceState,
    },
    Context,
};
use ::tracing_opentelemetry::OpenTelemetrySpanExt;

/// Span backend using the host's `tracing` subscriber and OpenTelemetry layer.
#[derive(Clone, Copy, Debug, Default)]
pub struct TracingSpanHook;

/// Span exporter with a host-owned text masking policy.
#[cfg(feature = "masking")]
#[derive(Clone)]
pub struct MaskedTracingSpanHook(crate::masking::MaskingPolicy);

#[cfg(feature = "masking")]
impl MaskedTracingSpanHook {
    /// Create a span exporter using the supplied policy.
    pub fn new(masking: crate::masking::MaskingPolicy) -> Self {
        Self(masking)
    }
}

/// Start a span using the host-installed tracing/OpenTelemetry layer.
pub fn start_span(descriptor: &'static crate::spans::SpanDescriptor) -> crate::spans::Span {
    crate::spans::Span::start_with(&TracingSpanHook, descriptor, &[], None)
        .expect("an empty span schema accepts no attributes")
}

/// Start a span with validated initial attributes and an optional parent.
pub fn start_span_with(
    descriptor: &'static crate::spans::SpanDescriptor,
    fields: &[EventField<'_>],
    parent: Option<&SpanContext>,
) -> Result<crate::spans::Span, crate::spans::SpanStartError> {
    crate::spans::SpanTrace::new(TracingSpanHook).start_active(descriptor, fields, parent)
}

/// Instrument a fallible asynchronous operation with a static descriptor.
#[macro_export]
macro_rules! trace_async_result {
    ($name:literal, $kind:ident, $body:expr) => {{
        static DESCRIPTOR: $crate::spans::SpanDescriptor =
            $crate::spans::SpanDescriptor::new($name, $crate::spans::SpanKind::$kind, &[]);
        $crate::opentelemetry::start_span(&DESCRIPTOR)
            .instrument_result(async { $body })
            .await
    }};
}

/// Instrument an asynchronous operation whose result is not a Result.
#[macro_export]
macro_rules! trace_async {
    ($name:literal, $kind:ident, $body:expr) => {{
        static DESCRIPTOR: $crate::spans::SpanDescriptor =
            $crate::spans::SpanDescriptor::new($name, $crate::spans::SpanKind::$kind, &[]);
        $crate::opentelemetry::start_span(&DESCRIPTOR)
            .instrument(async { $body })
            .await
    }};
}

/// Instrument a synchronous operation.
#[macro_export]
macro_rules! trace_sync {
    ($name:literal, $kind:ident, $body:expr) => {{
        static DESCRIPTOR: $crate::spans::SpanDescriptor =
            $crate::spans::SpanDescriptor::new($name, $crate::spans::SpanKind::$kind, &[]);
        let span = $crate::opentelemetry::start_span(&DESCRIPTOR);
        let result = span.in_scope(|| $body);
        span.end($crate::spans::SpanOutcome::Completed);
        result
    }};
}

/// Instrument a synchronous operation returning a Result.
#[macro_export]
macro_rules! trace_sync_result {
    ($name:literal, $kind:ident, $body:expr) => {{
        static DESCRIPTOR: $crate::spans::SpanDescriptor =
            $crate::spans::SpanDescriptor::new($name, $crate::spans::SpanKind::$kind, &[]);
        let span = $crate::opentelemetry::start_span(&DESCRIPTOR);
        let result = span.in_scope(|| $body);
        span.end(if result.is_ok() {
            $crate::spans::SpanOutcome::Completed
        } else {
            $crate::spans::SpanOutcome::Failed
        });
        result
    }};
}

fn otel_context(parent: &SpanContext) -> Option<OtelContext> {
    let state: TraceState = parent.trace_state().parse().ok()?;
    Some(OtelContext::new(
        TraceId::from_bytes(parent.trace_id().0),
        OtelSpanId::from_bytes(parent.span_id().bytes()),
        TraceFlags::new(parent.flags()),
        parent.is_remote(),
        state,
    ))
}

impl TracingSpanHook {
    fn create(
        &self,
        descriptor: &'static crate::spans::SpanDescriptor,
        fields: &[EventField<'_>],
        parent: Option<&SpanContext>,
        links: Option<&[SpanContext]>,
        #[cfg(feature = "masking")] masking: Option<&crate::masking::MaskingPolicy>,
    ) -> Option<Box<dyn SpanHandle>> {
        let kind = match descriptor.kind {
            SpanKind::Internal => "internal",
            SpanKind::Server => "server",
            SpanKind::Client => "client",
            SpanKind::Producer => "producer",
            SpanKind::Consumer => "consumer",
        };
        let span = if links.is_some() {
            ::tracing::span!(target: "product_os::spans", parent: None,
                ::tracing::Level::INFO, "product_os.operation", otel.name = descriptor.name, otel.kind = kind)
        } else {
            ::tracing::span!(target: "product_os::spans",
                ::tracing::Level::INFO, "product_os.operation", otel.name = descriptor.name, otel.kind = kind)
        };
        if span.is_disabled() {
            return None;
        }
        if let Some(parent) = parent {
            if span
                .set_parent(Context::new().with_remote_span_context(otel_context(parent)?))
                .is_err()
            {
                return None;
            }
        }
        if let Some(links) = links {
            for link in links.iter().take(8).filter_map(otel_context) {
                span.add_link(link);
            }
        }
        for field in fields {
            record_field(
                &span,
                field,
                #[cfg(feature = "masking")]
                masking,
            );
        }
        // A subscriber without an OpenTelemetry layer cannot export distributed context.
        if !span.context().span().span_context().is_valid() {
            return None;
        }
        Some(Box::new(TracingSpanHandle(
            span,
            #[cfg(feature = "masking")]
            masking.cloned(),
        )))
    }
}

impl SpanHook for TracingSpanHook {
    fn start(
        &self,
        descriptor: &'static crate::spans::SpanDescriptor,
        fields: &[EventField<'_>],
        parent: Option<&SpanContext>,
    ) -> Option<Box<dyn SpanHandle>> {
        self.create(
            descriptor,
            fields,
            parent,
            None,
            #[cfg(feature = "masking")]
            None,
        )
    }
    fn start_linked(
        &self,
        descriptor: &'static crate::spans::SpanDescriptor,
        fields: &[EventField<'_>],
        links: &[SpanContext],
    ) -> Option<Box<dyn SpanHandle>> {
        self.create(
            descriptor,
            fields,
            None,
            Some(links),
            #[cfg(feature = "masking")]
            None,
        )
    }
}

#[cfg(feature = "masking")]
impl SpanHook for MaskedTracingSpanHook {
    fn start(
        &self,
        descriptor: &'static crate::spans::SpanDescriptor,
        fields: &[EventField<'_>],
        parent: Option<&SpanContext>,
    ) -> Option<Box<dyn SpanHandle>> {
        TracingSpanHook.create(descriptor, fields, parent, None, Some(&self.0))
    }
    fn start_linked(
        &self,
        descriptor: &'static crate::spans::SpanDescriptor,
        fields: &[EventField<'_>],
        links: &[SpanContext],
    ) -> Option<Box<dyn SpanHandle>> {
        TracingSpanHook.create(descriptor, fields, None, Some(links), Some(&self.0))
    }
}

struct TracingSpanHandle(
    ::tracing::Span,
    #[cfg(feature = "masking")] Option<crate::masking::MaskingPolicy>,
);

impl SpanHandle for TracingSpanHandle {
    fn context(&self) -> Option<SpanContext> {
        context_from_otel(&self.0.context())
    }
    fn in_scope(&self, callback: &mut dyn FnMut()) {
        self.0.in_scope(callback);
    }
    fn record(&self, field: &EventField<'_>) {
        record_field(
            &self.0,
            field,
            #[cfg(feature = "masking")]
            self.1.as_ref(),
        );
    }
    fn end(self: Box<Self>, outcome: SpanOutcome) {
        let outcome_name = match outcome {
            SpanOutcome::Completed => "completed",
            SpanOutcome::Failed => "failed",
            SpanOutcome::Interrupted => "interrupted",
        };
        self.0.set_attribute("product_os.outcome", outcome_name);
        match outcome {
            SpanOutcome::Completed => {}
            SpanOutcome::Failed => self.0.set_status(Status::error("operation failed")),
            SpanOutcome::Interrupted => {}
        }
        // Dropping the last tracing span handle closes the span.
    }
}

fn record_field(
    span: &::tracing::Span,
    field: &EventField<'_>,
    #[cfg(feature = "masking")] masking: Option<&crate::masking::MaskingPolicy>,
) {
    match field.value {
        FieldValue::Code(value) => {
            #[cfg(feature = "masking")]
            let value = mask_span_text(span, field.key, value, masking);
            span.set_attribute(field.key, value);
        }
        FieldValue::DiagnosticText(value) => {
            #[cfg(feature = "masking")]
            let text = mask_span_text(span, field.key, value.as_str(), masking);
            #[cfg(not(feature = "masking"))]
            let text = value.as_str().to_owned();
            span.set_attribute(field.key, text);
        }
        FieldValue::Signed(value) => span.set_attribute(field.key, value),
        FieldValue::Measurement(value) => span.set_attribute(field.key, value.value()),
        FieldValue::Count(value) | FieldValue::DurationMs(value) => {
            if let Ok(value) = i64::try_from(value) {
                span.set_attribute(field.key, value);
            }
        }
        FieldValue::StatusCode(value) => span.set_attribute(field.key, i64::from(value)),
        FieldValue::Bool(value) => span.set_attribute(field.key, value),
        // Free-form diagnostics and identifiers are not exported as span attributes.
        _ => {}
    }
}

#[cfg(feature = "masking")]
fn mask_span_text(
    span: &::tracing::Span,
    field: &str,
    text: &str,
    policy: Option<&crate::masking::MaskingPolicy>,
) -> String {
    let Some(policy) = policy else {
        return text.to_owned();
    };
    let result = policy.apply(field, text);
    if result.masked {
        span.set_attribute("product_os.text_masked", true);
    }
    if result.redacted {
        span.set_attribute("product_os.text_redacted", true);
    }
    result.text.into_owned()
}

/// Return the active tracing span's OpenTelemetry context, if valid.
pub fn current_context() -> Option<SpanContext> {
    context_from_otel(&::tracing::Span::current().context())
}

fn context_from_otel(context: &Context) -> Option<SpanContext> {
    let span = context.span();
    let context = span.span_context();
    if !context.is_valid() {
        return None;
    }
    SpanContext::new(
        Identifier(context.trace_id().to_bytes()),
        SpanId::new(context.span_id().to_bytes())?,
        context.trace_flags().to_u8(),
        &context.trace_state().header(),
        context.is_remote(),
    )
}

/// Parse version-zero W3C headers as untrusted remote correlation context.
/// Invalid headers are ignored. Hosts decide which peers may supply context.
pub fn extract(traceparent: &str, tracestate: Option<&str>) -> Option<SpanContext> {
    if traceparent.len() != 55 {
        return None;
    }
    let trace_id = Identifier::from_traceparent(traceparent)?;
    let mut parts = traceparent.split('-');
    parts.next()?;
    parts.next()?;
    let span_id = SpanId::new(u64::from_str_radix(parts.next()?, 16).ok()?.to_be_bytes())?;
    let flags = u8::from_str_radix(parts.next()?, 16).ok()?;
    let state = match tracestate {
        Some(state) if !state.is_empty() && state.len() <= 512 => {
            state.parse::<TraceState>().unwrap_or_default().header()
        }
        _ => String::new(),
    };
    SpanContext::new(trace_id, span_id, flags, &state, true)
}

/// Format a context for outbound W3C headers. The caller must enforce the
/// destination trust policy before sending these values.
pub fn inject(context: &SpanContext) -> (String, Option<String>) {
    let trace = context
        .trace_id()
        .0
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let span = context
        .span_id()
        .bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let parent = format!("00-{trace}-{span}-{:02x}", context.flags());
    let state = if context.trace_state().is_empty() {
        None
    } else {
        Some(context.trace_state().to_owned())
    };
    (parent, state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w3c_context_round_trips_and_rejects_invalid_headers() {
        let parent = "00-11111111111111111111111111111111-2222222222222222-01";
        let context = extract(parent, Some("vendor=value")).unwrap();
        assert!(context.is_remote());
        assert_eq!(
            inject(&context),
            (parent.to_owned(), Some("vendor=value".to_owned()))
        );
        assert!(extract(
            "00-00000000000000000000000000000000-2222222222222222-01",
            None
        )
        .is_none());
        assert_eq!(extract(parent, Some("invalid")).unwrap().trace_state(), "");
    }
}
