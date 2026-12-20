//! TCP listener helpers (`SO_REUSEPORT` / `SO_REUSEADDR`).

use std::net::{SocketAddr, TcpListener};

use crate::error::{Error, Result};
use product_os_log_trace::LogTrace;

/// Create a blocking `TcpListener` bound to `addr` with reuse options.
///
/// On Linux/macOS, `reuse_port` enables `SO_REUSEPORT` when true.
/// `SO_REUSEADDR` is always enabled. On Windows, reuse-port is best-effort.
pub fn create_reuseport_listener(
    addr: SocketAddr,
    backlog: i32,
    reuse_port: bool,
) -> Result<TcpListener> {
    create_reuseport_listener_with_log_trace(addr, backlog, reuse_port, &LogTrace::noop())
}

/// Create a listener while publishing best-effort socket-option warnings through `log_trace`.
pub fn create_reuseport_listener_with_log_trace(
    addr: SocketAddr,
    backlog: i32,
    reuse_port: bool,
    log_trace: &LogTrace,
) -> Result<TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};
    let failed = |stage| {
        move |error: std::io::Error| {
            crate::events::emit_worker_failed(
                log_trace,
                "listener",
                stage,
                crate::events::io_reason(&error),
            );
            Error::Listen(error)
        }
    };

    let domain = if addr.is_ipv4() {
        Domain::IPV4
    } else {
        Domain::IPV6
    };

    let socket =
        Socket::new(domain, Type::STREAM, Some(Protocol::TCP)).map_err(failed("socket_create"))?;
    socket
        .set_reuse_address(true)
        .map_err(failed("reuse_address"))?;

    if reuse_port {
        #[cfg(any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd"
        ))]
        {
            if let Err(err) = socket.set_reuse_port(true) {
                crate::events::emit_configuration_warning(
                    log_trace,
                    "listener",
                    "reuse_port",
                    crate::events::io_reason(&err),
                );
            }
        }
    }

    socket
        .set_nonblocking(false)
        .map_err(failed("blocking_configure"))?;
    socket.bind(&addr.into()).map_err(failed("socket_bind"))?;
    socket.listen(backlog).map_err(failed("socket_listen"))?;
    Ok(socket.into())
}

/// Same as [`create_reuseport_listener`] but sets the socket non-blocking (tokio-friendly).
pub fn create_reuseport_listener_nonblocking(
    addr: SocketAddr,
    backlog: i32,
    reuse_port: bool,
) -> Result<TcpListener> {
    create_reuseport_listener_nonblocking_with_log_trace(
        addr,
        backlog,
        reuse_port,
        &LogTrace::noop(),
    )
}

/// Create a nonblocking listener and route best-effort warnings to a consumer hook.
pub fn create_reuseport_listener_nonblocking_with_log_trace(
    addr: SocketAddr,
    backlog: i32,
    reuse_port: bool,
    log_trace: &LogTrace,
) -> Result<TcpListener> {
    let listener = create_reuseport_listener_with_log_trace(addr, backlog, reuse_port, log_trace)?;
    listener.set_nonblocking(true).map_err(|error| {
        crate::events::emit_worker_failed(
            log_trace,
            "listener",
            "nonblocking_configure",
            crate::events::io_reason(&error),
        );
        Error::Listen(error)
    })?;
    Ok(listener)
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    use std::sync::Mutex;
    struct Capture(Mutex<Vec<(String, String)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> std::result::Result<(), EmitError> {
            event.validate().unwrap();
            let field = |key| {
                event
                    .fields
                    .iter()
                    .find_map(|f| match f.value {
                        FieldValue::Code(v) if f.key == key => Some(v.to_owned()),
                        _ => None,
                    })
                    .unwrap()
            };
            self.0
                .lock()
                .unwrap()
                .push((field("stage"), field("reason")));
            Ok(())
        }
    }
    #[test]
    fn diagnostic_bind_collision_retains_cause_and_stage() {
        let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
        let capture = Box::leak(Box::new(Capture(Mutex::new(Vec::new()))));
        let trace = LogTrace::from_static(capture);
        let error = create_reuseport_listener_with_log_trace(
            occupied.local_addr().unwrap(),
            128,
            false,
            &trace,
        )
        .unwrap_err();
        assert!(matches!(error, Error::Listen(ref e) if e.kind() == std::io::ErrorKind::AddrInUse));
        assert_eq!(
            *capture.0.lock().unwrap(),
            vec![("socket_bind".into(), "address_in_use".into())]
        );
    }
}
