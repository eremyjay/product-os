#![cfg(all(feature = "blocking_client", feature = "system_proxy"))]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::time::Duration;

use product_os_request::blocking_client::Client;

#[test]
fn system_proxy_routes_child() {
    if std::env::var_os("PRODUCT_OS_PROXY_TEST_CHILD").is_some() {
        let client = Client::builder().system_proxy().build().unwrap();
        let response = client.get("http://example.invalid/path").send().unwrap();
        assert_eq!(response.status().as_u16(), 302);
        let direct = std::env::var("PRODUCT_OS_PROXY_TEST_DIRECT").unwrap();
        assert_eq!(client.get(direct).send().unwrap().text().unwrap(), "direct");
        return;
    }

    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let direct = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_address = proxy.local_addr().unwrap();
    let direct_address = direct.local_addr().unwrap();
    let serve = |listener: TcpListener, response: &'static [u8]| {
        std::thread::spawn(move || {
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
        })
    };
    let proxy_server = serve(proxy, b"HTTP/1.1 302 Found\r\nLocation: http://other.invalid/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let direct_server = serve(
        direct,
        b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\ndirect",
    );
    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .args(["--exact", "system_proxy_routes_child", "--nocapture"])
        .env("PRODUCT_OS_PROXY_TEST_CHILD", "1")
        .env(
            "PRODUCT_OS_PROXY_TEST_DIRECT",
            format!("http://{direct_address}/"),
        )
        .env("HTTP_PROXY", format!("http://user:pass@{proxy_address}"))
        .env("http_proxy", format!("http://user:pass@{proxy_address}"))
        .env("NO_PROXY", "127.0.0.1")
        .env("no_proxy", "127.0.0.1")
        .env_remove("REQUEST_METHOD");
    assert!(child.status().unwrap().success());
    let request = proxy_server.join().unwrap().to_ascii_lowercase();
    assert!(request.starts_with("get http://example.invalid/path "));
    assert!(request.contains("proxy-authorization: basic dxnlcjpwyxnz"));
    assert!(direct_server.join().unwrap().starts_with("GET / "));
}
