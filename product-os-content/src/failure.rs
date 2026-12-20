//! Bounded content failure categories; no content, credentials, or request values.
/// Known failure boundary retained before returning to the content HTTP handler.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContentFailureKind {
    /// The content requires template rendering but has no template reference.
    TemplateMissing,
    /// The request has no host for content routing; check the URI and Host header.
    HostMissing,
    /// The Host header is not valid text; content routing could not be established.
    HostEncoding,
    /// The Host header contains no usable host; content routing could not be established.
    HostEmpty,
    /// Protected content requires an authorization header; none was supplied.
    TokenMissing,
    /// The authorization header could not be decoded as text; authentication was not attempted.
    TokenEncoding,
    /// Protected content requires an authentication controller, but none is configured; check platform setup.
    ControllerMissing,
    /// The authentication controller lock was not acquired within ten seconds; inspect contention and controller health.
    ControllerBusy,
    /// The authentication feature could not prepare the verification request; check feature registration and routing. Credential rejection has not been established.
    AuthenticationDispatch,
    /// The authentication request failed; the caller does not retain a typed denial or transport cause. Inspect correlated controller diagnostics before concluding that credentials were rejected.
    AuthenticationResponse,
    /// The content response could not be constructed; check stored content-type and response-header compatibility without logging their values.
    ResponseBuild,
    /// Binary content cannot be used as a text template; select a supported template format.
    TemplateBinary,
    /// The template layout is not a supported text value; check stored template format and layout shape.
    TemplateLayout,
    /// Binary content is not supported for a template element; check element format.
    ElementBinary,
    /// A template element is not a supported text value; check its stored shape and format.
    ElementShape,
    /// A template element placeholder could not be compiled; inspect element naming without logging content.
    ElementPattern,
    /// A content transformation encountered an incompatible value; check replacement and variable types.
    TransformValue,
    /// Content transformation rejected the configured format; check format and input shape.
    TransformFormat,
    /// Content expression evaluation failed; check expression syntax and available variables without logging the expression.
    TransformExpression,
}
impl ContentFailureKind {
    /// Reviewed stage, reason, explanation, and expected-input rejection classification.
    pub fn diagnostic_detail(self) -> (&'static str, &'static str, &'static str, bool) {
        match self {
            Self::TemplateMissing => ("template_lookup", "template_missing", "The content requires template rendering but no template reference is configured; set a valid template reference.", false),
            Self::HostMissing => ("request_host", "host_missing", "The request has no host for content routing; check the URI and Host header.", true),
            Self::HostEncoding => ("request_host", "host_invalid_encoding", "The Host header is not valid text; content routing could not be established.", true),
            Self::HostEmpty => ("request_host", "host_empty", "The Host header contains no usable host; content routing could not be established.", true),
            Self::TokenMissing => ("authorization", "token_missing", "Protected content requires an authorization header; none was supplied.", true),
            Self::TokenEncoding => ("authorization", "token_invalid_encoding", "The authorization header could not be decoded as text; authentication was not attempted.", true),
            Self::ControllerMissing => ("authorization_setup", "controller_missing", "Protected content requires an authentication controller, but none is configured; check platform setup.", false),
            Self::ControllerBusy => ("authorization_setup", "controller_lock_timeout", "The authentication controller lock was not acquired within ten seconds; inspect contention and controller health.", false),
            Self::AuthenticationDispatch => ("authorization_dispatch", "authentication_dispatch_failed", "The authentication feature could not prepare the verification request; check feature registration and routing. Credential rejection has not been established.", false),
            Self::AuthenticationResponse => ("authorization_response", "authentication_request_failed", "The authentication request failed; the caller does not retain a typed denial or transport cause. Inspect correlated controller diagnostics before concluding that credentials were rejected.", false),
            Self::ResponseBuild => ("response_build", "response_build_failed", "The content response could not be constructed; check stored content-type and response-header compatibility without logging their values.", false),
            Self::TemplateBinary => ("template_layout", "template_binary_unsupported", "Binary content cannot be used as a text template; select a supported template format.", false),
            Self::TemplateLayout => ("template_layout", "template_layout_invalid", "The template layout is not a supported text value; check stored template format and layout shape.", false),
            Self::ElementBinary => ("template_element", "element_binary_unsupported", "Binary content is not supported for a template element; check element format.", false),
            Self::ElementShape => ("template_element", "element_shape_invalid", "A template element is not a supported text value; check its stored shape and format.", false),
            Self::ElementPattern => ("template_element", "element_pattern_invalid", "A template element placeholder could not be compiled; inspect element naming without logging content.", false),
            Self::TransformValue => ("transform", "transform_value_invalid", "A content transformation encountered an incompatible value; check replacement and variable types.", false),
            Self::TransformFormat => ("transform", "transform_format_invalid", "Content transformation rejected the configured format; check format and input shape.", false),
            Self::TransformExpression => ("transform", "transform_expression_failed", "Content expression evaluation failed; check expression syntax and available variables without logging the expression.", false),
        }
    }
    /// Preserve the legacy unauthorized response mapping separately from log severity.
    #[cfg(feature = "platform")]
    pub(crate) fn legacy_unauthorized(self) -> bool {
        matches!(
            self,
            Self::TokenMissing
                | Self::TokenEncoding
                | Self::ControllerMissing
                | Self::AuthenticationDispatch
                | Self::AuthenticationResponse
        )
    }
}
