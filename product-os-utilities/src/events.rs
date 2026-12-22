//! Bounded operational events emitted by Product OS Utilities.

use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};

const SOCKET_OPERATIONS: &[&str] = &["configured_host", "all_interfaces", "local_host"];
const SOCKET_FALLBACK_REASONS: &[&str] = &[
    "no_resolved_address",
    "invalid_address",
    "resolver_timed_out",
    "resolver_permission_denied",
    "resolver_unavailable",
    "resolver_failed",
];
const SOCKET_ADDRESS_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "operation",
        SOCKET_OPERATIONS,
        "Socket address helper category.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "reason",
        SOCKET_FALLBACK_REASONS,
        "Allowlisted reason a configured host used its fallback.",
    )
    .required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed fallback cause and investigation guidance.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "fallback_scope",
        &["all_interfaces", "loopback", "unspecified"],
        "Selected fallback bind scope; this does not assert listener readiness.",
    )
    .required(),
];

/// A socket address helper used its configured fallback address.
pub const SOCKET_ADDRESS_FALLBACK: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.utilities.socket_address.fallback"),
    "Socket address configuration used a fallback",
    "Emitted when host resolution or address parsing cannot produce a configured bind address.",
    SOCKET_ADDRESS_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// Every operational event descriptor published by this crate.
pub const ALL: &[&EventDescriptor] = &[
    &SOCKET_ADDRESS_FALLBACK,
    &INTERFACES_ENUMERATED,
    &INTERFACES_EMPTY,
    &MAPPING_VALUE_SKIPPED,
    &MAPPING_REMAP_DEGRADED,
    &MAPPING_REMAP_FAILED,
];

const REMAP_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "reason",
        &[
            "mapping_invalid",
            "invalid_directive",
            "value_map_missing",
            "value_missing",
            "source_missing",
            "conversion_failed",
            "input_conversion_failed",
            "augmentation_failed",
            "source_not_object",
        ],
        "Why remapping skipped values or returned its input.",
    )
    .required(),
    FieldDescriptor::explanation("explanation", "Reviewed guidance without mapping contents.")
        .required(),
    FieldDescriptor::code_with_values(
        "format",
        &["json", "yaml", "other"],
        "Input representation.",
    )
    .required(),
    FieldDescriptor::count(
        "affected_count",
        "Number of affected directives, or one for a whole-input fallback.",
    )
    .required(),
];

/// Remapping skipped values or returned its original input.
pub const MAPPING_REMAP_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.utilities.mapping.remap_degraded"),
    "Mapping remap used a fallback",
    "Reports bounded counts and reasons without exposing source keys, values or directives.",
    REMAP_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// A mapping operation returned an error before producing a result.
pub const MAPPING_REMAP_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.utilities.mapping.remap_failed"),
    "Mapping operation failed",
    "Reports input conversion, augmentation or missing input without exposing mapping contents.",
    REMAP_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

#[cfg(feature = "data")]
pub(crate) fn emit_remap_degraded(
    trace: &LogTrace,
    format: &'static str,
    reason: &'static str,
    count: u64,
) {
    emit_remap(trace, &MAPPING_REMAP_DEGRADED, format, reason, count);
}

#[cfg(feature = "data")]
pub(crate) fn emit_remap_failed(trace: &LogTrace, reason: &'static str) {
    emit_remap(trace, &MAPPING_REMAP_FAILED, "other", reason, 1);
}

#[cfg(feature = "data")]
fn emit_remap(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    format: &'static str,
    reason: &'static str,
    count: u64,
) {
    let explanation = match reason {
        "mapping_invalid" => "The mapping could not be converted to directive pairs. The original input was returned.",
        "invalid_directive" => "An empty or unsupported directive was skipped. Check the mapping definition.",
        "value_map_missing" => "A directive required a value map that was not provided. Check the caller's mapping configuration.",
        "value_missing" => "A directive had no matching entry in the supplied value map. Check the mapping configuration.",
        "source_missing" => "A referenced source property was unavailable. Check the input shape and mapping definition.",
        "conversion_failed" => "A referenced source value could not be converted to the requested representation.",
        "input_conversion_failed" => "The input could not be transformed before remapping. Check the requested representation and input format.",
        "augmentation_failed" => "The remapped value could not be combined with the transformed input. Check that their representations are compatible.",
        _ => "The input was not an object or mapping in the selected representation. The original input was returned.",
    };
    let _ = trace.emit(&Event::new(
        descriptor,
        &[
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed remap explanation"),
                ),
            ),
            EventField::new("format", FieldValue::Code(format)),
            EventField::new("affected_count", FieldValue::Count(count)),
        ],
    ));
}

const MAPPING_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "reason",
        &[
            "reserved_key",
            "invalid_options",
            "unknown_key",
            "invalid_default",
            "invalid_sample",
        ],
        "Reason the mapping metadata was ignored.",
    )
    .required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed mapping guidance without input values.",
    )
    .required(),
];

/// Mapping metadata was ignored while constructing a mapping.
pub const MAPPING_VALUE_SKIPPED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.utilities.mapping.value_skipped"),
    "Mapping metadata was ignored",
    "Invalid or reserved mapping metadata is skipped without logging keys or values.",
    MAPPING_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);

#[cfg(feature = "data")]
pub(crate) fn emit_mapping_value_skipped(log_trace: &LogTrace, reason: &'static str) {
    let explanation = match reason {
        "reserved_key" => "An internal mapping field was supplied. Remove the reserved field from the mapping definition.",
        "invalid_options" => "Mapping options must be an object. Check the options value in the mapping definition.",
        "unknown_key" => "An unrecognized mapping directive was ignored. Check the supported mapping directives.",
        "invalid_default" => "The default could not be converted to the declared mapping type. Check the default and type.",
        _ => "The sample could not be converted to the declared mapping type. Check the sample and type.",
    };
    let _ = log_trace.emit(&Event::new(
        &MAPPING_VALUE_SKIPPED,
        &[
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed mapping explanation"),
                ),
            ),
        ],
    ));
}

/// Emits a fallback event without exposing the configured host or resolver error.
pub fn emit_socket_address_fallback(
    log_trace: &LogTrace,
    operation: &'static str,
    reason: &'static str,
) {
    let scope = match operation {
        "all_interfaces" => "all_interfaces",
        "local_host" => "loopback",
        _ => "unspecified",
    };
    emit_socket_address_fallback_with_scope(log_trace, operation, reason, scope);
}

/// Emits the selected bind scope alongside the reviewed fallback cause.
/// This reports address selection, not successful listener binding.
pub fn emit_socket_address_fallback_with_scope(
    log_trace: &LogTrace,
    operation: &'static str,
    reason: &'static str,
    fallback_scope: &'static str,
) {
    let detail = match reason {
        "no_resolved_address" => "Host resolution returned no addresses. Check DNS records and resolver configuration; a fallback bind address was selected.",
        "invalid_address" => "The configured address is invalid for this helper. Check its expected IP-literal or hostname format; a fallback bind address was selected.",
        "resolver_timed_out" => "Host resolution timed out. Check resolver availability and network reachability; a fallback bind address was selected.",
        "resolver_permission_denied" => "Host resolution was denied. Check sandbox and network permissions; a fallback bind address was selected.",
        "resolver_unavailable" => "Host resolution could not find an address or reach its dependency. Check DNS records and resolver availability; a fallback bind address was selected.",
        _ => "Host resolution failed. Check DNS configuration and resolver health; a fallback bind address was selected.",
    };
    let _ = log_trace.emit(&Event::new(
        &SOCKET_ADDRESS_FALLBACK,
        &[
            EventField::new("operation", FieldValue::Code(operation)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(detail).expect("reviewed resolver explanation"),
                ),
            ),
            EventField::new("fallback_scope", FieldValue::Code(fallback_scope)),
        ],
    ));
}

/// Preserves useful resolver I/O categories without copying hostnames or OS text.
#[cfg(feature = "networking_std")]
pub(crate) fn resolver_reason(error: &std::io::Error) -> &'static str {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::InvalidInput => "invalid_address",
        ErrorKind::TimedOut => "resolver_timed_out",
        ErrorKind::PermissionDenied => "resolver_permission_denied",
        ErrorKind::NotFound | ErrorKind::ConnectionRefused | ErrorKind::NotConnected => {
            "resolver_unavailable"
        }
        _ => "resolver_failed",
    }
}

const INTERFACE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::count(
        "interface_count",
        "Number of interfaces returned by the platform.",
    )
    .required(),
    FieldDescriptor::count(
        "address_count",
        "Number of interface addresses returned; no addresses or interface names are exported.",
    )
    .required(),
];
const INTERFACE_EMPTY_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::count(
        "interface_count",
        "Number of interfaces returned by the platform.",
    )
    .required(),
    FieldDescriptor::count("address_count", "Number of interface addresses returned.").required(),
    FieldDescriptor::code("reason", "Reviewed enumeration outcome.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed guidance; does not claim a platform error the provider did not expose.",
    )
    .required(),
];
/// Interface enumeration returned addresses. Consumers should use Debug.
pub const INTERFACES_ENUMERATED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.utilities.interfaces.enumerated"),
    "Network interfaces enumerated",
    "After explicit hook-aware interface enumeration, without interface names or addresses.",
    INTERFACE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);
/// The platform enumeration returned no addresses; its API does not expose the underlying cause.
pub const INTERFACES_EMPTY: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.utilities.interfaces.empty"), "Network interface enumeration returned no addresses",
    "When interface enumeration returns no addresses; this can represent unavailable interfaces or provider failure.", INTERFACE_EMPTY_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);

#[cfg(feature = "networking_advanced")]
pub(crate) fn emit_interface_enumeration(
    log_trace: &LogTrace,
    interface_count: usize,
    address_count: usize,
) {
    let mut fields = [
        EventField::new("interface_count", FieldValue::Count(interface_count as u64)),
        EventField::new("address_count", FieldValue::Count(address_count as u64)),
        EventField::new("reason", FieldValue::Code("no_interface_addresses")),
        EventField::new("explanation", FieldValue::Explanation(Explanation::from_reviewed(
            "The platform enumerator returned no interface addresses and does not expose a failure cause. Check active interfaces, platform support, and interface-discovery permissions."
        ).expect("reviewed interface explanation"))),
    ];
    if interface_count == 0 {
        fields[2] = EventField::new("reason", FieldValue::Code("no_interfaces"));
    }
    let (descriptor, fields) = if address_count == 0 {
        (&INTERFACES_EMPTY, &fields[..])
    } else {
        (&INTERFACES_ENUMERATED, &fields[..2])
    };
    let _ = log_trace.emit(&Event::new(descriptor, fields));
}


#[cfg(test)]
mod observability_policy_contract {
    use super::*;
    use product_os_log_trace::tracing::{product_os_server_default_policy, validate_policy_coverage};

    #[test]
    fn shared_policy_covers_compiled_descriptors() {
        for manifest in [ALL] {
            for descriptor in manifest {
                let suppressions = &[];
                let policy = product_os_server_default_policy(descriptor.code.as_str());
                let result = validate_policy_coverage(descriptor, policy, suppressions);
                assert!(result.is_ok(), "{}: {result:?}", descriptor.code.as_str());
            }
        }
    }
}
