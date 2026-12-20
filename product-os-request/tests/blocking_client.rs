#![cfg(feature = "blocking_client")]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

use product_os_request::blocking_client::Client;

fn serve_once(response: &'static [u8]) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        let mut byte = [0];
        while !request.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        stream.write_all(response).unwrap();
        String::from_utf8(request).unwrap()
    });
    (format!("http://{address}/"), server)
}

#[test]
fn blocking_response_streams_and_preserves_headers() {
    let (url, server) = serve_once(
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-Test: yes\r\nConnection: close\r\n\r\nhello",
    );
    let mut response = Client::new().get(url).bearer_auth("test").send().unwrap();
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(response.headers()["x-test"], "yes");
    let mut body = String::new();
    response.read_to_string(&mut body).unwrap();
    assert_eq!(body, "hello");
    assert!(server
        .join()
        .unwrap()
        .contains("authorization: Bearer test"));
}

#[tokio::test]
async fn blocking_client_can_be_called_inside_a_runtime() {
    let (url, server) =
        serve_once(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\n{\"x\":1}");
    let response = Client::new().get(url).send().unwrap();
    let value: serde_json::Value = response.json().unwrap();
    assert_eq!(value["x"], 1);
    server.join().unwrap();
}

#[test]
fn blocking_status_errors_are_preserved() {
    let (url, server) =
        serve_once(b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let error = Client::new()
        .get(url)
        .send()
        .unwrap()
        .error_for_status()
        .err()
        .unwrap();
    assert_eq!(error.status().unwrap().as_u16(), 503);
    server.join().unwrap();
}

#[test]
fn blocking_socks_proxy_uses_remote_dns_and_credentials() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut greeting = [0; 2];
        stream.read_exact(&mut greeting).unwrap();
        assert_eq!(greeting[0], 5);
        let mut methods = vec![0; greeting[1] as usize];
        stream.read_exact(&mut methods).unwrap();
        assert!(methods.contains(&2));
        stream.write_all(&[5, 2]).unwrap();
        let mut auth = [0; 2];
        stream.read_exact(&mut auth).unwrap();
        let mut user = vec![0; auth[1] as usize];
        stream.read_exact(&mut user).unwrap();
        let mut length = [0];
        stream.read_exact(&mut length).unwrap();
        let mut password = vec![0; length[0] as usize];
        stream.read_exact(&mut password).unwrap();
        assert_eq!(user, b"user");
        assert_eq!(password, b"pass");
        stream.write_all(&[1, 0]).unwrap();
        let mut connect = [0; 5];
        stream.read_exact(&mut connect).unwrap();
        assert_eq!(&connect[..4], &[5, 1, 0, 3]);
        let mut host = vec![0; connect[4] as usize];
        stream.read_exact(&mut host).unwrap();
        let mut port = [0; 2];
        stream.read_exact(&mut port).unwrap();
        assert_eq!(host, b"example.invalid");
        stream
            .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 80])
            .unwrap();
        let mut request = Vec::new();
        let mut byte = [0];
        while !request.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        assert!(!String::from_utf8(request)
            .unwrap()
            .contains("proxy-authorization"));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .unwrap();
    });
    let client = Client::builder()
        .proxy(
            product_os_request::Protocol::SOCKS5,
            format!("socks5h://user:pass@{address}"),
        )
        .build()
        .unwrap();
    assert_eq!(
        client
            .get("http://example.invalid/")
            .send()
            .unwrap()
            .text()
            .unwrap(),
        "ok"
    );
    server.join().unwrap();
}
