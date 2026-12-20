//! API compatibility tests for product-os-net
//!
//! These tests ensure that the public API remains stable and all expected
//! types and traits are accessible as documented.

#[cfg(feature = "std")]
mod std_tests {
    use product_os_net::*;

    #[test]
    fn test_socket_addr_accessible() {
        let addr = SocketAddr::from(([127, 0, 0, 1], 8080));
        assert_eq!(addr.port(), 8080);
    }

    #[test]
    fn test_socket_addr_v4_accessible() {
        let addr = SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 1), 8080);
        assert_eq!(addr.port(), 8080);
        assert_eq!(*addr.ip(), Ipv4Addr::new(127, 0, 0, 1));
    }

    #[test]
    fn test_socket_addr_v6_accessible() {
        let addr = SocketAddrV6::new(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1), 8080, 0, 0);
        assert_eq!(addr.port(), 8080);
    }

    #[test]
    fn test_ip_addr_accessible() {
        let ip4 = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1));
        let ip6 = IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1));

        assert!(ip4.is_ipv4());
        assert!(ip6.is_ipv6());
    }

    #[test]
    fn test_ipv4_addr_accessible() {
        let localhost = Ipv4Addr::new(127, 0, 0, 1);
        assert!(localhost.is_loopback());

        let unspecified = Ipv4Addr::new(0, 0, 0, 0);
        assert!(unspecified.is_unspecified());
    }

    #[test]
    fn test_ipv6_addr_accessible() {
        let localhost = Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1);
        assert!(localhost.is_loopback());

        let unspecified = Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0);
        assert!(unspecified.is_unspecified());
    }

    #[test]
    fn test_tcp_listener_accessible() {
        // Just ensure the type is accessible, don't actually bind
        let _ty: Option<TcpListener> = None;
    }

    #[test]
    fn test_tcp_stream_accessible() {
        let _ty: Option<TcpStream> = None;
    }

    #[test]
    fn test_udp_socket_accessible() {
        let _ty: Option<UdpSocket> = None;
    }

    #[test]
    fn test_addr_parse_error_accessible() {
        let _ty: Option<AddrParseError> = None;
    }

    #[test]
    fn test_shutdown_accessible() {
        use Shutdown::*;
        let _read = Read;
        let _write = Write;
        let _both = Both;
    }

    #[test]
    fn test_to_socket_addrs_trait_accessible() {
        // Ensure the trait is accessible
        fn _accepts_to_socket_addrs<T: ToSocketAddrs>(_: T) {}
    }
}

#[cfg(not(feature = "std"))]
mod no_std_tests {
    use product_os_net::*;

    #[test]
    fn test_socket_addr_accessible() {
        let addr = SocketAddr::from(([127, 0, 0, 1], 8080));
        assert_eq!(addr.port(), 8080);
    }

    #[test]
    fn test_socket_addr_v4_accessible() {
        let addr = SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 1), 8080);
        assert_eq!(addr.port(), 8080);
        assert_eq!(*addr.ip(), Ipv4Addr::new(127, 0, 0, 1));
    }

    #[test]
    fn test_socket_addr_v6_accessible() {
        let addr = SocketAddrV6::new(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1), 8080, 0, 0);
        assert_eq!(addr.port(), 8080);
    }

    #[test]
    fn test_ip_addr_accessible() {
        let ip4 = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1));
        let ip6 = IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1));

        assert!(ip4.is_ipv4());
        assert!(ip6.is_ipv6());
    }

    #[test]
    fn test_ipv4_addr_accessible() {
        let localhost = Ipv4Addr::new(127, 0, 0, 1);
        assert!(localhost.is_loopback());

        let unspecified = Ipv4Addr::new(0, 0, 0, 0);
        assert!(unspecified.is_unspecified());
    }

    #[test]
    fn test_ipv6_addr_accessible() {
        let localhost = Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1);
        assert!(localhost.is_loopback());

        let unspecified = Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0);
        assert!(unspecified.is_unspecified());
    }
}

// Tests that work in both std and no_std
mod common_tests {
    use product_os_net::*;

    #[test]
    fn test_ipv4_conversions() {
        let ip = Ipv4Addr::new(192, 168, 1, 1);
        let bytes: [u8; 4] = ip.octets();
        assert_eq!(bytes, [192, 168, 1, 1]);

        let from_bytes = Ipv4Addr::from(bytes);
        assert_eq!(ip, from_bytes);
    }

    #[test]
    fn test_ipv6_conversions() {
        let ip = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1);
        let segments = ip.segments();
        assert_eq!(segments, [0x2001, 0xdb8, 0, 0, 0, 0, 0, 1]);
    }

    #[test]
    fn test_socket_addr_is_ipv4() {
        let addr_v4 = SocketAddr::from(([127, 0, 0, 1], 8080));
        assert!(addr_v4.is_ipv4());
        assert!(!addr_v4.is_ipv6());
    }

    #[test]
    fn test_socket_addr_is_ipv6() {
        let addr_v6 = SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 8080));
        assert!(addr_v6.is_ipv6());
        assert!(!addr_v6.is_ipv4());
    }

    #[test]
    #[allow(clippy::clone_on_copy)]
    fn test_trait_implementations() {
        // Test Debug
        let ip = Ipv4Addr::new(127, 0, 0, 1);
        let debug_str = format!("{:?}", ip);
        assert!(!debug_str.is_empty());

        // Test Display
        let display_str = format!("{}", ip);
        assert_eq!(display_str, "127.0.0.1");

        // Test Clone
        let cloned = ip.clone();
        assert_eq!(ip, cloned);

        // Test Copy (implicitly via assignment)
        let copied = ip;
        assert_eq!(ip, copied);
    }

    #[test]
    fn test_ipv4_special_addresses() {
        assert!(Ipv4Addr::new(127, 0, 0, 1).is_loopback());
        assert!(Ipv4Addr::new(0, 0, 0, 0).is_unspecified());
        assert!(Ipv4Addr::new(224, 0, 0, 1).is_multicast());
        assert!(Ipv4Addr::new(255, 255, 255, 255).is_broadcast());
    }

    #[test]
    fn test_ipv6_special_addresses() {
        assert!(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1).is_loopback());
        assert!(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0).is_unspecified());
        assert!(Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 1).is_multicast());
    }
}
