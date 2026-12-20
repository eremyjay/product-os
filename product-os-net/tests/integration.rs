//! Integration tests for product-os-net
//!
//! These tests verify that the crate works correctly in real-world scenarios
//! and that all public APIs are accessible and functional.

use product_os_net::*;

#[test]
fn test_ipv4_lifecycle() {
    // Create from components
    let ip = Ipv4Addr::new(192, 168, 1, 1);

    // Verify octets
    assert_eq!(ip.octets(), [192, 168, 1, 1]);

    // Test conversions
    let from_array = Ipv4Addr::from([192, 168, 1, 1]);
    assert_eq!(ip, from_array);

    let from_u32: Ipv4Addr = 0xc0a80101u32.into();
    assert_eq!(ip, from_u32);

    // Test properties
    assert!(ip.is_private());
    assert!(!ip.is_loopback());
    assert!(!ip.is_multicast());

    // Test display
    let display_str = format!("{}", ip);
    assert_eq!(display_str, "192.168.1.1");
}

#[test]
fn test_ipv6_lifecycle() {
    // Create from components
    let ip = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1);

    // Verify segments
    assert_eq!(ip.segments(), [0x2001, 0xdb8, 0, 0, 0, 0, 0, 1]);

    // Test conversions
    let octets = ip.octets();
    let from_octets = Ipv6Addr::from(octets);
    assert_eq!(ip, from_octets);

    // Test properties
    assert!(!ip.is_loopback());
    assert!(!ip.is_unspecified());

    // Loopback test
    let loopback = Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1);
    assert!(loopback.is_loopback());
}

#[test]
fn test_ip_addr_enum() {
    let ipv4 = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1));
    let ipv6 = IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1));

    assert!(ipv4.is_ipv4());
    assert!(!ipv4.is_ipv6());
    assert!(ipv6.is_ipv6());
    assert!(!ipv6.is_ipv4());

    assert!(ipv4.is_loopback());
    assert!(ipv6.is_loopback());
}

#[test]
fn test_socket_addr_v4_lifecycle() {
    let ip = Ipv4Addr::new(127, 0, 0, 1);
    let addr = SocketAddrV4::new(ip, 8080);

    assert_eq!(*addr.ip(), ip);
    assert_eq!(addr.port(), 8080);

    // Test set_port
    let mut addr_mut = addr;
    addr_mut.set_port(9000);
    assert_eq!(addr_mut.port(), 9000);

    // Test set_ip
    let new_ip = Ipv4Addr::new(192, 168, 1, 1);
    addr_mut.set_ip(new_ip);
    assert_eq!(*addr_mut.ip(), new_ip);
}

#[test]
fn test_socket_addr_v6_lifecycle() {
    let ip = Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1);
    let addr = SocketAddrV6::new(ip, 8080, 0, 0);

    assert_eq!(*addr.ip(), ip);
    assert_eq!(addr.port(), 8080);
    assert_eq!(addr.flowinfo(), 0);
    assert_eq!(addr.scope_id(), 0);

    // Test setters
    let mut addr_mut = addr;
    addr_mut.set_port(9000);
    assert_eq!(addr_mut.port(), 9000);

    addr_mut.set_flowinfo(42);
    assert_eq!(addr_mut.flowinfo(), 42);

    addr_mut.set_scope_id(1);
    assert_eq!(addr_mut.scope_id(), 1);
}

#[test]
fn test_socket_addr_enum() {
    let addr_v4 = SocketAddr::from(([127, 0, 0, 1], 8080));
    let addr_v6 = SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 9000));

    assert!(addr_v4.is_ipv4());
    assert!(!addr_v4.is_ipv6());
    assert!(addr_v6.is_ipv6());
    assert!(!addr_v6.is_ipv4());

    assert_eq!(addr_v4.port(), 8080);
    assert_eq!(addr_v6.port(), 9000);

    // Test set_port
    let mut addr_v4_mut = addr_v4;
    addr_v4_mut.set_port(7070);
    assert_eq!(addr_v4_mut.port(), 7070);
}

#[test]
fn test_ipv4_special_addresses() {
    // Loopback
    assert!(Ipv4Addr::new(127, 0, 0, 1).is_loopback());
    assert!(Ipv4Addr::new(127, 255, 255, 255).is_loopback());

    // Unspecified
    assert!(Ipv4Addr::new(0, 0, 0, 0).is_unspecified());

    // Private
    assert!(Ipv4Addr::new(10, 0, 0, 1).is_private());
    assert!(Ipv4Addr::new(172, 16, 0, 1).is_private());
    assert!(Ipv4Addr::new(192, 168, 0, 1).is_private());

    // Multicast
    assert!(Ipv4Addr::new(224, 0, 0, 1).is_multicast());
    assert!(Ipv4Addr::new(239, 255, 255, 255).is_multicast());

    // Broadcast
    assert!(Ipv4Addr::new(255, 255, 255, 255).is_broadcast());

    // Documentation
    assert!(Ipv4Addr::new(192, 0, 2, 1).is_documentation());
    assert!(Ipv4Addr::new(198, 51, 100, 1).is_documentation());
    assert!(Ipv4Addr::new(203, 0, 113, 1).is_documentation());
}

#[test]
fn test_ipv6_special_addresses() {
    // Loopback
    assert!(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1).is_loopback());

    // Unspecified
    assert!(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0).is_unspecified());

    // Multicast
    assert!(Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 1).is_multicast());
    assert!(Ipv6Addr::new(0xffff, 0, 0, 0, 0, 0, 0, 1).is_multicast());
}

#[test]
fn test_conversions_between_types() {
    // IPv4 to SocketAddr
    let ip4 = Ipv4Addr::new(192, 168, 1, 1);
    let sock4 = SocketAddrV4::new(ip4, 8080);
    let addr: SocketAddr = sock4.into();
    assert!(addr.is_ipv4());
    assert_eq!(addr.port(), 8080);

    // IPv6 to SocketAddr
    let ip6 = Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1);
    let sock6 = SocketAddrV6::new(ip6, 9000, 0, 0);
    let addr: SocketAddr = sock6.into();
    assert!(addr.is_ipv6());
    assert_eq!(addr.port(), 9000);
}

#[test]
#[allow(clippy::clone_on_copy)]
fn test_clone_and_copy() {
    let ip = Ipv4Addr::new(10, 0, 0, 1);
    let cloned = ip.clone();
    let copied = ip;

    assert_eq!(ip, cloned);
    assert_eq!(ip, copied);

    let addr = SocketAddr::from(([127, 0, 0, 1], 8080));
    let addr_cloned = addr.clone();
    let addr_copied = addr;

    assert_eq!(addr, addr_cloned);
    assert_eq!(addr, addr_copied);
}

#[test]
fn test_debug_and_display() {
    let ip = Ipv4Addr::new(192, 168, 1, 1);
    let debug_str = format!("{:?}", ip);
    let display_str = format!("{}", ip);

    assert!(!debug_str.is_empty());
    assert_eq!(display_str, "192.168.1.1");

    let addr = SocketAddr::from(([127, 0, 0, 1], 8080));
    let addr_display = format!("{}", addr);
    assert!(addr_display.contains("127.0.0.1"));
    assert!(addr_display.contains("8080"));
}

#[cfg(feature = "std")]
mod std_integration {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn test_parsing_ipv4() {
        let ip = IpAddr::from_str("192.168.1.1").unwrap();
        assert!(ip.is_ipv4());

        let ip4 = Ipv4Addr::from_str("10.0.0.1").unwrap();
        assert_eq!(ip4, Ipv4Addr::new(10, 0, 0, 1));
    }

    #[test]
    fn test_parsing_ipv6() {
        let ip = IpAddr::from_str("::1").unwrap();
        assert!(ip.is_ipv6());
        assert!(ip.is_loopback());

        let ip6 = Ipv6Addr::from_str("2001:db8::1").unwrap();
        assert_eq!(ip6, Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1));
    }

    #[test]
    fn test_parsing_socket_addr() {
        let addr = SocketAddr::from_str("127.0.0.1:8080").unwrap();
        assert!(addr.is_ipv4());
        assert_eq!(addr.port(), 8080);

        let addr6 = SocketAddr::from_str("[::1]:9000").unwrap();
        assert!(addr6.is_ipv6());
        assert_eq!(addr6.port(), 9000);
    }

    #[test]
    fn test_parsing_errors() {
        assert!(IpAddr::from_str("not.an.ip").is_err());
        assert!(SocketAddr::from_str("invalid").is_err());
        assert!(Ipv4Addr::from_str("256.0.0.1").is_err());
    }

    #[test]
    fn test_to_socket_addrs_trait() {
        // Test with string
        let addrs: Vec<SocketAddr> = "127.0.0.1:8080".to_socket_addrs().unwrap().collect();
        assert!(!addrs.is_empty());
        assert_eq!(addrs[0].port(), 8080);

        // Test with tuple
        let addrs: Vec<SocketAddr> = ("localhost", 9000).to_socket_addrs().unwrap().collect();
        assert!(!addrs.is_empty());
        assert_eq!(addrs[0].port(), 9000);
    }
}
