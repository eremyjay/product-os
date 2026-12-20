//! Tests specifically for no_std feature functionality

#![cfg(not(feature = "std"))]
#![no_std]

extern crate alloc;
use alloc::format;

use product_os_net::*;

#[test]
fn test_no_std_ip_addresses_work() {
    let ip4 = Ipv4Addr::new(192, 168, 1, 1);
    let ip6 = Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1);

    assert_eq!(ip4.octets(), [192, 168, 1, 1]);
    assert_eq!(ip6.segments()[7], 1);
}

#[test]
fn test_no_std_socket_addresses_work() {
    let addr_v4 = SocketAddr::from(([127, 0, 0, 1], 8080));
    let addr_v6 = SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 9000));

    assert_eq!(addr_v4.port(), 8080);
    assert_eq!(addr_v6.port(), 9000);
    assert!(addr_v4.is_ipv4());
    assert!(addr_v6.is_ipv6());
}

#[test]
fn test_no_std_display_formatting() {
    let ip = Ipv4Addr::new(10, 0, 0, 1);
    let formatted = format!("{}", ip);
    assert_eq!(formatted, "10.0.0.1");
}

#[test]
fn test_no_std_debug_formatting() {
    let ip = Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1);
    let formatted = format!("{:?}", ip);
    assert!(!formatted.is_empty());
}

#[test]
fn test_no_std_conversions() {
    // Test various conversions work in no_std
    let ip4_from_array = Ipv4Addr::from([192, 168, 1, 1]);
    let ip4_from_u32 = Ipv4Addr::from(0xc0a80101u32);
    assert_eq!(ip4_from_array, ip4_from_u32);

    let ip6_from_array = Ipv6Addr::from([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    assert!(ip6_from_array.is_loopback());
}

#[test]
fn test_no_std_special_address_checks() {
    // Ensure address classification methods work in no_std
    assert!(Ipv4Addr::new(127, 0, 0, 1).is_loopback());
    assert!(Ipv4Addr::new(0, 0, 0, 0).is_unspecified());
    assert!(Ipv4Addr::new(10, 0, 0, 1).is_private());
    assert!(Ipv4Addr::new(224, 0, 0, 1).is_multicast());

    assert!(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1).is_loopback());
    assert!(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0).is_unspecified());
}

#[test]
#[allow(clippy::clone_on_copy)]
fn test_no_std_clone_and_copy() {
    let ip = Ipv4Addr::new(172, 16, 0, 1);
    let cloned = ip.clone();
    let copied = ip;

    assert_eq!(ip, cloned);
    assert_eq!(ip, copied);
}

#[test]
fn test_no_std_socket_addr_v4_methods() {
    let addr = SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 1), 8080);

    assert_eq!(*addr.ip(), Ipv4Addr::new(192, 168, 1, 1));
    assert_eq!(addr.port(), 8080);
}

#[test]
fn test_no_std_socket_addr_v6_methods() {
    let addr = SocketAddrV6::new(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1), 8080, 0, 0);

    assert_eq!(*addr.ip(), Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1));
    assert_eq!(addr.port(), 8080);
    assert_eq!(addr.flowinfo(), 0);
    assert_eq!(addr.scope_id(), 0);
}
