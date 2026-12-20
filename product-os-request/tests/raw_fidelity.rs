#![cfg(feature = "std_hyper")]

mod support;

use bytes::Bytes;
use product_os_http::{HeaderValue, Method as HttpMethod, Request, Version};
use product_os_http_body::BodyBytes;
use product_os_request::{Method, ProductOSClient, ProductOSRequester};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    task::JoinHandle,
};

struct Capture {
    head: Vec<u8>,
    body: Vec<u8>,
}

async fn capture_server() -> (String, JoinHandle<Capture>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let (read, mut write) = socket.into_split();
        let mut read = BufReader::new(read);
        let mut head = Vec::new();
        loop {
            let mut line = Vec::new();
            read.read_until(b'\n', &mut line).await.unwrap();
            let done = line == b"\r\n";
            head.extend_from_slice(&line);
            if done {
                break;
            }
        }
        let text = String::from_utf8_lossy(&head).to_ascii_lowercase();
        let length = text
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|v| v.trim().parse::<usize>().ok());
        let mut body = Vec::new();
        if let Some(length) = length {
            body.resize(length, 0);
            read.read_exact(&mut body).await.unwrap();
        } else if text.contains("transfer-encoding: chunked") {
            loop {
                let mut size = String::new();
                read.read_line(&mut size).await.unwrap();
                let size =
                    usize::from_str_radix(size.trim().split(';').next().unwrap(), 16).unwrap();
                if size == 0 {
                    let mut end = String::new();
                    read.read_line(&mut end).await.unwrap();
                    break;
                }
                let start = body.len();
                body.resize(start + size, 0);
                read.read_exact(&mut body[start..]).await.unwrap();
                let mut crlf = [0; 2];
                read.read_exact(&mut crlf).await.unwrap();
            }
        }
        write
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await
            .unwrap();
        Capture { head, body }
    });
    (format!("http://{address}"), task)
}

fn config() -> ProductOSRequester {
    let mut config = ProductOSRequester::new();
    config.force_secure(false);
    config.set_timeout(5000);
    config.add_header("X-Default", "default", false);
    config
}

async fn exercise<C: ProductOSClient<BodyBytes, BodyBytes>>(client: &C) {
    let (base, task) = capture_server().await;
    let mut request = Request::builder()
        .method(HttpMethod::from_bytes(b"PROPFIND").unwrap())
        .uri(format!("{base}/path?k=%2f&k=two+words&flag"))
        .version(Version::HTTP_11)
        .header("X-Multi", "first")
        .header("X-Multi", "second")
        .header("Authorization", "Bearer secret")
        .body(BodyBytes::new(Bytes::from_static(b"payload")))
        .unwrap();
    request
        .headers_mut()
        .insert("x-opaque", HeaderValue::from_bytes(b"\x80\xff").unwrap());
    client.request_raw(request).await.unwrap();
    let capture = task.await.unwrap();
    assert!(capture
        .head
        .starts_with(b"PROPFIND /path?k=%2f&k=two+words&flag HTTP/1.1\r\n"));
    let head = String::from_utf8_lossy(&capture.head).to_ascii_lowercase();
    assert!(head.contains("x-multi: first") && head.contains("x-multi: second"));
    assert!(head.contains("authorization: bearer secret"));
    assert!(head.contains("x-default: default"));
    assert!(capture.head.windows(2).any(|w| w == b"\x80\xff"));
    assert_eq!(capture.body, b"payload");

    let (base, task) = capture_server().await;
    let request = Request::builder()
        .uri(format!("{base}/version"))
        .version(Version::HTTP_10)
        .body(BodyBytes::empty())
        .unwrap();
    client.request_raw(request).await.unwrap();
    let capture = task.await.unwrap();
    assert!(
        capture.head.starts_with(b"GET /version HTTP/1.0\r\n"),
        "{}",
        String::from_utf8_lossy(&capture.head)
    );

    let (base, task) = capture_server().await;
    let mut request = client.new_request(Method::GET, &format!("{base}/?k=%2f&k=two+words&flag"));
    request.add_param("a".into(), "hello world".into());
    request.append_param("k".into(), "one&two".into());
    request.append_param("k".into(), "café".into());
    client.request(request).await.unwrap();
    let capture = task.await.unwrap();
    assert!(capture.head.starts_with(
        b"GET /?k=%2f&k=two+words&flag&a=hello%20world&k=one%26two&k=caf%C3%A9 HTTP/1.1\r\n"
    ));

    let server = support::HttpFixture::new();
    server.respond("/start", 307, &[("Location", "/end?k=1&k=2")]);
    let request = Request::builder()
        .method("PROPFIND")
        .uri(server.url("/start"))
        .header("X-Multi", "first")
        .header("X-Multi", "second")
        .header("Authorization", "Bearer secret")
        .body(BodyBytes::new(Bytes::from_static(b"replay")))
        .unwrap();
    client.request_raw(request).await.unwrap();
    let records = server.requests();
    assert_eq!(records.len(), 2);
    assert!(records[1].line.starts_with("PROPFIND /end?k=1&k=2 "));
    assert_eq!(records[1].body, b"replay");
    assert_eq!(
        records[1]
            .headers
            .iter()
            .filter(|(name, _)| name == "x-multi")
            .count(),
        2
    );
}

#[cfg(feature = "stream_hyper")]
async fn stream<C: ProductOSClient<BodyBytes, BodyBytes>>(client: &C) {
    for streaming_response in [false, true] {
        let (base, task) = capture_server().await;
        let body = BodyBytes::new_stream(futures_util::stream::iter([
            Ok::<_, std::io::Error>(Bytes::from_static(b"part1")),
            Ok(Bytes::from_static(b"part2")),
        ]));
        let request = Request::builder()
            .method("PATCH")
            .uri(format!("{base}/stream"))
            .body(body)
            .unwrap();
        if streaming_response {
            client.request_stream_raw(request).await.unwrap();
        } else {
            client.request_raw(request).await.unwrap();
        }
        let capture = task.await.unwrap();
        assert!(capture.head.starts_with(b"PATCH /stream HTTP/1.1\r\n"));
        assert_eq!(capture.body, b"part1part2");
    }
}

#[cfg(feature = "std_hyper")]
#[tokio::test]
async fn hyper_raw_and_query() {
    let mut client = product_os_request::ProductOSHyperClient::new();
    client.try_build(&config()).unwrap();
    exercise(&client).await;
    #[cfg(feature = "stream_hyper")]
    stream(&client).await;
}

#[cfg(feature = "std_hyper")]
#[tokio::test]
async fn raw_proxy_forwarding_preserves_request() {
    let (proxy, task) = capture_server().await;
    let mut config = config();
    config.set_proxy(Some((
        product_os_request::Protocol::HTTP,
        proxy.strip_prefix("http://").unwrap().into(),
    )));
    let mut client = product_os_request::ProductOSHyperClient::new();
    client.try_build(&config).unwrap();
    let request = Request::builder()
        .method("CUSTOM")
        .uri("http://example.invalid/a?k=%2F&k=b")
        .header("X-Multi", "one")
        .header("X-Multi", "two")
        .body(BodyBytes::new(Bytes::from_static(b"body")))
        .unwrap();
    client.request_raw(request).await.unwrap();
    let capture = task.await.unwrap();
    assert!(capture
        .head
        .starts_with(b"CUSTOM http://example.invalid/a?k=%2F&k=b HTTP/1.1\r\n"));
    let head = String::from_utf8_lossy(&capture.head).to_ascii_lowercase();
    assert!(head.contains("x-multi: one") && head.contains("x-multi: two"));
    assert_eq!(capture.body, b"body");
}
