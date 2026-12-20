use super::*;
use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
use std::sync::Mutex;

#[derive(Default)]
struct Capture(Mutex<Vec<Vec<(&'static str, String)>>>);
impl EventHook for Capture {
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        event.validate().unwrap();
        assert!(events::ALL
            .iter()
            .any(|descriptor| descriptor.code == event.descriptor.code));
        let fields = event
            .fields
            .iter()
            .map(|field| {
                let value = match field.value {
                    FieldValue::Code(value) => value.to_string(),
                    FieldValue::Explanation(value) => value.as_str().to_string(),
                    FieldValue::Count(value) => value.to_string(),
                    _ => core::panic!("unexpected socket field"),
                };
                (field.key, value)
            })
            .collect();
        self.0.lock().unwrap().push(fields);
        Ok(())
    }
}

#[test]
fn resolver_failures_preserve_reason_and_selected_scope() {
    use std::io::{Error, ErrorKind};
    let capture = Box::leak(Box::new(Capture::default()));
    let trace = LogTrace::from_static(capture);
    for (kind, reason) in [
        (ErrorKind::TimedOut, "resolver_timed_out"),
        (ErrorKind::PermissionDenied, "resolver_permission_denied"),
        (ErrorKind::NotFound, "resolver_unavailable"),
        (ErrorKind::ConnectionRefused, "resolver_unavailable"),
        (ErrorKind::InvalidInput, "invalid_address"),
        (ErrorKind::Other, "resolver_failed"),
    ] {
        capture.0.lock().unwrap().clear();
        let address =
            ProductOSUtilities::resolve_socket_address("PRIVATE_HOST", 8043, false, &trace, |_| {
                Err(Error::new(kind, "PRIVATE_OS_ERROR"))
            });
        assert_eq!(address, SocketAddr::from((Ipv4Addr::LOCALHOST, 8043)));
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(records[0].contains(&("reason", reason.into())));
        assert!(records[0].contains(&("fallback_scope", "loopback".into())));
        assert!(records[0]
            .iter()
            .any(|(key, value)| *key == "explanation" && !value.is_empty()));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    capture.0.lock().unwrap().clear();
    let address =
        ProductOSUtilities::resolve_socket_address("PRIVATE_HOST", 8043, true, &trace, |_| {
            Ok(Vec::new())
        });
    assert_eq!(address, SocketAddr::from((Ipv4Addr::UNSPECIFIED, 8043)));
    let records = capture.0.lock().unwrap();
    assert!(records[0].contains(&("reason", "no_resolved_address".into())));
    assert!(records[0].contains(&("fallback_scope", "all_interfaces".into())));
}

#[test]
fn successful_literals_and_resolution_do_not_report_fallback() {
    let capture = Box::leak(Box::new(Capture::default()));
    let trace = LogTrace::from_static(capture);
    for host in ["127.0.0.1", "::1"] {
        let address = ProductOSUtilities::resolve_socket_address(host, 8043, true, &trace, |_| {
            core::panic!("literal must bypass DNS")
        });
        assert_eq!(
            address,
            SocketAddr::from((IpAddr::from_str(host).unwrap(), 8043))
        );
    }
    let address =
        ProductOSUtilities::resolve_socket_address("PRIVATE_HOST", 8043, true, &trace, |_| {
            Ok(vec![IpAddr::V6(Ipv6Addr::LOCALHOST)])
        });
    assert_eq!(address, SocketAddr::from((Ipv6Addr::LOCALHOST, 8043)));
    assert!(capture.0.lock().unwrap().is_empty());
}

#[test]
fn literal_only_helpers_and_legacy_emitter_report_honest_scope() {
    let capture = Box::leak(Box::new(Capture::default()));
    let trace = LogTrace::from_static(capture);
    ProductOSUtilities::get_all_interfaces_socket_address_with_log_trace(
        "PRIVATE_HOST",
        80,
        &trace,
    );
    ProductOSUtilities::get_local_socket_address_with_log_trace("PRIVATE_HOST", 80, &trace);
    events::emit_socket_address_fallback(&trace, "configured_host", "invalid_address");
    let records = capture.0.lock().unwrap();
    assert_eq!(records.len(), 3);
    for (index, scope) in ["all_interfaces", "loopback", "unspecified"]
        .iter()
        .enumerate()
    {
        assert!(records[index].contains(&("fallback_scope", (*scope).into())));
    }
    assert!(!format!("{records:?}").contains("PRIVATE_HOST"));
}

#[test]
fn default_consumer_policy_retains_all_fallback_details() {
    use product_os_log_trace::tracing::{
        product_os_server_default_policy, product_os_utilities_default_policy,
        validate_policy_coverage, EventLevel,
    };
    for descriptor in events::ALL {
        let policy = product_os_utilities_default_policy(descriptor.code.as_str()).unwrap();
        assert_eq!(
            policy.level,
            if descriptor.code == events::MAPPING_REMAP_FAILED.code {
                EventLevel::Error
            } else if descriptor.code == events::INTERFACES_ENUMERATED.code {
                EventLevel::Debug
            } else {
                EventLevel::Warn
            }
        );
        assert_eq!(
            validate_policy_coverage(descriptor, Some(policy), &[]),
            Ok(())
        );
        assert_eq!(
            validate_policy_coverage(
                descriptor,
                product_os_server_default_policy(descriptor.code.as_str()),
                &[]
            ),
            Ok(())
        );
    }
}

#[cfg(feature = "networking_advanced")]
#[test]
fn interface_enumeration_reports_counts_and_ambiguous_empty_outcomes() {
    let capture = Box::leak(Box::new(Capture::default()));
    let trace = LogTrace::from_static(capture);
    let addresses = ProductOSUtilities::get_all_current_host_ip_addresses_with_log_trace(&trace);
    {
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].contains(&("address_count", addresses.len().to_string())));
        assert!(!rows[0]
            .iter()
            .any(|(key, _)| *key == "address" || *key == "interface_name"));
    }
    capture.0.lock().unwrap().clear();
    events::emit_interface_enumeration(&trace, 0, 0);
    events::emit_interface_enumeration(&trace, 2, 0);
    let rows = capture.0.lock().unwrap();
    assert!(rows[0].contains(&("reason", "no_interfaces".into())));
    assert!(rows[1].contains(&("reason", "no_interface_addresses".into())));
    assert!(rows.iter().all(|fields| fields
        .iter()
        .any(|(key, value)| *key == "explanation" && value.contains("does not expose"))));
}
