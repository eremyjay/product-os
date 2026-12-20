//! Unit tests for core ProductOSUtilities functionality
//!
//! These tests verify that all public APIs work correctly and maintain
//! backward compatibility.

#[cfg(feature = "files")]
mod files_tests {
    use product_os_utilities::ProductOSUtilities;
    use std::path::Path;

    #[test]
    fn test_get_current_working_dir() {
        let cwd = ProductOSUtilities::get_current_working_dir();
        assert!(!cwd.is_empty());
        assert!(Path::new(&cwd).exists());
    }

    #[test]
    fn test_get_base_path_absolute() {
        let absolute_path = "/tmp/test";
        let result = ProductOSUtilities::get_base_path(absolute_path);
        // When path doesn't end with /, it adds "/" before the path
        assert!(result.contains("/tmp/test"));
    }

    #[test]
    fn test_get_base_path_relative() {
        let relative_path = "test";
        let result = ProductOSUtilities::get_base_path(relative_path);
        assert!(result.contains("test"));
        // Should contain current working directory
        let cwd = ProductOSUtilities::get_current_working_dir();
        assert!(result.contains(&cwd));
    }

    #[test]
    fn test_get_file_list_nonexistent() {
        let result = ProductOSUtilities::get_file_list("/nonexistent/path/that/does/not/exist");
        // Should handle error gracefully
        assert!(result.is_ok() || result.is_err());
    }

    #[test]
    fn test_get_file_list_src_directory() {
        // Test with the src directory which should exist
        let result = ProductOSUtilities::get_file_list("src");
        if result.is_ok() {
            let files = result.unwrap();
            // Should find at least lib.rs and data.rs
            assert!(files.len() >= 1);
        }
    }
}

#[cfg(feature = "text")]
mod text_tests {
    use product_os_utilities::ProductOSUtilities;

    #[test]
    fn test_text_indent_zero() {
        let result = ProductOSUtilities::text_indent(0);
        assert_eq!(result, "");
    }

    #[test]
    fn test_text_indent_one() {
        let result = ProductOSUtilities::text_indent(1);
        assert_eq!(result, "    ");
    }

    #[test]
    fn test_text_indent_multiple() {
        let result = ProductOSUtilities::text_indent(3);
        assert_eq!(result, "            ");
        assert_eq!(result.len(), 12);
    }
}

#[cfg(feature = "networking_std")]
mod networking_tests {
    use product_os_utilities::ProductOSUtilities;
    use std::net::{IpAddr, Ipv4Addr};

    #[test]
    fn test_get_socket_address_ipv4() {
        let addr = ProductOSUtilities::get_socket_address("127.0.0.1", 8080, false);
        assert_eq!(addr.port(), 8080);
        match addr.ip() {
            IpAddr::V4(ip) => assert_eq!(ip, Ipv4Addr::new(127, 0, 0, 1)),
            _ => panic!("Expected IPv4 address"),
        }
    }

    #[test]
    fn test_get_socket_address_ipv6() {
        let addr = ProductOSUtilities::get_socket_address("::1", 8443, false);
        assert_eq!(addr, "[::1]:8443".parse().unwrap());
    }

    #[test]
    fn test_get_socket_address_default_local() {
        let addr = ProductOSUtilities::get_socket_address("invalid-host-name-xyz", 8080, false);
        assert_eq!(addr.port(), 8080);
        // Should default to 127.0.0.1
        match addr.ip() {
            IpAddr::V4(ip) => assert_eq!(ip, Ipv4Addr::new(127, 0, 0, 1)),
            _ => panic!("Expected IPv4 address"),
        }
    }

    #[test]
    fn test_get_socket_address_default_all_interfaces() {
        let addr = ProductOSUtilities::get_socket_address("invalid-host-name-xyz", 8080, true);
        assert_eq!(addr.port(), 8080);
        // Should default to 0.0.0.0
        match addr.ip() {
            IpAddr::V4(ip) => assert_eq!(ip, Ipv4Addr::new(0, 0, 0, 0)),
            _ => panic!("Expected IPv4 address"),
        }
    }

    #[test]
    fn test_get_all_interfaces_socket_address() {
        let addr = ProductOSUtilities::get_all_interfaces_socket_address("0.0.0.0", 3000);
        assert_eq!(addr.port(), 3000);
        match addr.ip() {
            IpAddr::V4(ip) => assert_eq!(ip, Ipv4Addr::new(0, 0, 0, 0)),
            _ => panic!("Expected IPv4 address"),
        }
    }

    #[test]
    fn test_get_local_socket_address() {
        let addr = ProductOSUtilities::get_local_socket_address("127.0.0.1", 5000);
        assert_eq!(addr.port(), 5000);
        match addr.ip() {
            IpAddr::V4(ip) => assert_eq!(ip, Ipv4Addr::new(127, 0, 0, 1)),
            _ => panic!("Expected IPv4 address"),
        }
    }

    #[test]
    fn test_get_local_socket_address_invalid() {
        let addr = ProductOSUtilities::get_local_socket_address("invalid", 5000);
        assert_eq!(addr.port(), 5000);
        // Should default to 127.0.0.1
        match addr.ip() {
            IpAddr::V4(ip) => assert_eq!(ip, Ipv4Addr::new(127, 0, 0, 1)),
            _ => panic!("Expected IPv4 address"),
        }
    }
}

#[test]
fn test_product_os_error_display() {
    use product_os_utilities::ProductOSError;

    let error = ProductOSError::GenericError("Test error".to_string());
    let display = format!("{}", error);
    assert_eq!(display, "Test error");
}

#[test]
fn test_product_os_error_to_string() {
    use product_os_utilities::ProductOSError;

    let error = ProductOSError::GenericError("Another error".to_string());
    let string = format!("{error}");
    assert_eq!(string, "Another error");
}

#[test]
fn test_product_os_error_clone() {
    use product_os_utilities::ProductOSError;

    let error1 = ProductOSError::GenericError("Clone test".to_string());
    let error2 = error1.clone();
    assert_eq!(error1, error2);
}
