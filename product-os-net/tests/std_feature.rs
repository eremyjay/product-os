//! Tests specifically for std feature functionality

#![cfg(feature = "std")]

use product_os_net::*;

#[test]
fn test_std_tcp_listener_bind() {
    // Test that we can actually bind - this proves we're using std::net
    match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => {
            let addr = listener.local_addr().unwrap();
            assert!(addr.port() > 0);
        }
        Err(_) => {
            // Binding might fail in some test environments, which is OK
            // The important part is that the type exists and has the right methods
        }
    }
}

#[test]
fn test_std_udp_socket_bind() {
    match UdpSocket::bind("127.0.0.1:0") {
        Ok(socket) => {
            let addr = socket.local_addr().unwrap();
            assert!(addr.port() > 0);
        }
        Err(_) => {
            // Binding might fail in some test environments
        }
    }
}

#[test]
fn test_to_socket_addrs_str() {
    // This trait is only available in std
    let addrs: Vec<SocketAddr> = "127.0.0.1:8080".to_socket_addrs().unwrap().collect();
    assert!(!addrs.is_empty());
    assert_eq!(addrs[0].port(), 8080);
}

#[test]
fn test_to_socket_addrs_tuple() {
    let addrs: Vec<SocketAddr> = ("127.0.0.1", 8080).to_socket_addrs().unwrap().collect();
    assert!(!addrs.is_empty());
    assert_eq!(addrs[0].port(), 8080);
}

#[test]
fn test_shutdown_enum() {
    // Ensure all Shutdown variants are accessible
    let _read = Shutdown::Read;
    let _write = Shutdown::Write;
    let _both = Shutdown::Both;
}

#[test]
fn test_tcp_stream_type_available() {
    // Ensure TcpStream type is available with proper methods
    // We won't actually connect, just verify the API exists
    let result = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], 1)),
        std::time::Duration::from_millis(1),
    );
    // Connection will likely fail, but the API should exist
    let _ = result;
}

#[test]
fn test_ipaddr_from_str() {
    use std::str::FromStr;

    let ip4 = IpAddr::from_str("192.168.1.1").unwrap();
    assert!(ip4.is_ipv4());

    let ip6 = IpAddr::from_str("::1").unwrap();
    assert!(ip6.is_ipv6());
}

#[test]
fn test_socketaddr_from_str() {
    use std::str::FromStr;

    let addr = SocketAddr::from_str("127.0.0.1:8080").unwrap();
    assert_eq!(addr.port(), 8080);
    assert!(addr.is_ipv4());
}

#[test]
fn test_error_handling() {
    use std::str::FromStr;

    // Test AddrParseError
    let result = IpAddr::from_str("not.an.ip.address");
    assert!(result.is_err());
}
