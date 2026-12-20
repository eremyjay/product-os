#![cfg(feature = "std_hyper")]

#[cfg(feature = "hyper_compression")]
use product_os_request::ProductOSRequestError;
use product_os_request::{Method, ProductOSClient, ProductOSHyperClient, ProductOSRequester};
use std::io::Write;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

const PAYLOAD: &[u8] =
    b"Compression is decoded incrementally. Compression is decoded incrementally.";

fn encoded(encoding: &str) -> Vec<u8> {
    encode_payload(encoding, PAYLOAD)
}

fn encode_payload(encoding: &str, payload: &[u8]) -> Vec<u8> {
    match encoding {
        "gzip" => {
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(payload).unwrap();
            encoder.finish().unwrap()
        }
        "br" => {
            let mut result = Vec::new();
            {
                let mut encoder = brotli::CompressorWriter::new(&mut result, 4096, 5, 22);
                encoder.write_all(payload).unwrap();
            }
            result
        }
        _ => payload.to_vec(),
    }
}

async fn server(
    encoding: Option<&str>,
    body: Vec<u8>,
    delay: Duration,
) -> (String, oneshot::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let encoding = encoding.map(str::to_owned);
    let (sent, received) = oneshot::channel();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 {
            let mut byte = [0];
            if socket.read_exact(&mut byte).await.is_err() {
                return;
            }
            request.push(byte[0]);
        }
        let request = String::from_utf8_lossy(&request).into_owned();
        let is_head = request.starts_with("HEAD ");
        let _ = sent.send(request);
        let encoding = encoding
            .map(|value| format!("Content-Encoding: {value}\r\n"))
            .unwrap_or_default();
        let headers = format!("HTTP/1.1 200 OK\r\n{encoding}Content-Length: {}\r\nX-Test: retained\r\nConnection: close\r\n\r\n", body.len());
        if socket.write_all(headers.as_bytes()).await.is_err() {
            return;
        }
        if is_head {
            return;
        }
        if delay.is_zero() {
            let _ = socket.write_all(&body).await;
        } else {
            let middle = body.len() / 2;
            if socket.write_all(&body[..middle]).await.is_err() {
                return;
            }
            tokio::time::sleep(delay).await;
            let _ = socket.write_all(&body[middle..]).await;
        }
    });
    (format!("http://{address}/"), received)
}

fn client(timeout: u64, accept: Option<&str>) -> ProductOSHyperClient {
    let mut config = ProductOSRequester::new();
    config.force_secure(false);
    config.set_timeout(timeout);
    if let Some(value) = accept {
        config.add_header("Accept-Encoding", value, false);
    }
    let mut client = ProductOSHyperClient::new();
    client.try_build(&config).unwrap();
    client
}

fn request_header<'a>(request: &'a str, name: &str) -> Option<&'a str> {
    request
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

#[cfg(feature = "hyper_compression")]
#[tokio::test]
async fn buffered_decoding_and_metadata() {
    let client = client(5000, None);
    for encoding in ["gzip", "br"] {
        let (url, request) = server(Some(encoding), encoded(encoding), Duration::ZERO).await;
        let response = client.request_simple(Method::GET, &url).await.unwrap();
        let headers = response.try_get_headers().unwrap();
        assert!(!headers.contains_key("content-encoding"));
        assert!(!headers.contains_key("content-length"));
        assert_eq!(headers.get("x-test").map(String::as_str), Some("retained"));
        assert_eq!(client.bytes(response).await.unwrap().as_ref(), PAYLOAD);
        assert_eq!(
            request_header(&request.await.unwrap(), "accept-encoding"),
            Some("gzip, br")
        );
    }
}

#[cfg(feature = "hyper_compression")]
#[tokio::test]
async fn concatenated_gzip_members_are_decoded() {
    let client = client(5000, None);
    let mut members = encoded("gzip");
    members.extend_from_slice(&encoded("gzip"));
    let (url, _) = server(Some("gzip"), members, Duration::ZERO).await;
    let response = client.request_simple(Method::GET, &url).await.unwrap();
    assert_eq!(
        client.bytes(response).await.unwrap().as_ref(),
        [PAYLOAD, PAYLOAD].concat()
    );
}

#[cfg(feature = "hyper_compression")]
#[tokio::test]
async fn head_preserves_representation_metadata() {
    let client = client(5000, None);
    let (url, _) = server(Some("gzip"), encoded("gzip"), Duration::ZERO).await;
    let response = client.request_simple(Method::HEAD, &url).await.unwrap();
    let headers = response.try_get_headers().unwrap();
    assert_eq!(
        headers.get("content-encoding").map(String::as_str),
        Some("gzip")
    );
    assert!(headers.contains_key("content-length"));
    assert!(client.bytes(response).await.unwrap().is_empty());
}

#[cfg(feature = "hyper_compression")]
#[tokio::test]
async fn explicit_accept_encoding_and_unknown_encodings() {
    let client = client(5000, Some("identity"));
    let (url, request) = server(Some("GZip"), encoded("gzip"), Duration::ZERO).await;
    let response = client.request_simple(Method::GET, &url).await.unwrap();
    assert_eq!(client.bytes(response).await.unwrap().as_ref(), PAYLOAD);
    assert_eq!(
        request_header(&request.await.unwrap(), "accept-encoding"),
        Some("identity")
    );

    let (url, received) = server(Some("gzip"), encoded("gzip"), Duration::ZERO).await;
    let mut request = client.new_request(Method::GET, &url);
    request.add_header("aCcEpT-EnCoDiNg", "br", false);
    let response = client.request(request).await.unwrap();
    assert_eq!(client.bytes(response).await.unwrap().as_ref(), PAYLOAD);
    let sent = received.await.unwrap();
    assert_eq!(request_header(&sent, "accept-encoding"), Some("br"));
    assert_eq!(
        sent.lines()
            .filter(|line| line.to_ascii_lowercase().starts_with("accept-encoding:"))
            .count(),
        1
    );

    let (url, _) = server(Some("deflate"), PAYLOAD.to_vec(), Duration::ZERO).await;
    let response = client.request_simple(Method::GET, &url).await.unwrap();
    let headers = response.try_get_headers().unwrap();
    assert_eq!(
        headers.get("content-encoding").map(String::as_str),
        Some("deflate")
    );
    assert!(headers.contains_key("content-length"));
    assert_eq!(client.bytes(response).await.unwrap().as_ref(), PAYLOAD);

    let (url, _) = server(None, PAYLOAD.to_vec(), Duration::ZERO).await;
    let response = client.request_simple(Method::GET, &url).await.unwrap();
    assert!(response
        .try_get_headers()
        .unwrap()
        .contains_key("content-length"));
    assert_eq!(client.bytes(response).await.unwrap().as_ref(), PAYLOAD);
}

#[cfg(feature = "hyper_compression")]
#[tokio::test]
async fn corrupt_and_truncated_encodings_are_body_errors() {
    let client = client(5000, None);
    for encoding in ["gzip", "br"] {
        let mut truncated = encoded(encoding);
        truncated.truncate(truncated.len() / 2);
        for data in [truncated, vec![0xff; 12], Vec::new()] {
            let (url, _) = server(Some(encoding), data, Duration::ZERO).await;
            assert!(
                matches!(
                    client.request_simple(Method::GET, &url).await,
                    Err(ProductOSRequestError::BodyRead(_))
                ),
                "{encoding}"
            );
        }
    }
}

#[cfg(all(feature = "hyper_compression", feature = "stream_hyper"))]
#[tokio::test]
async fn streaming_decodes_and_keeps_deadline() {
    let client = client(5000, None);
    for encoding in ["gzip", "br"] {
        let (url, _) = server(Some(encoding), encoded(encoding), Duration::ZERO).await;
        let request = client.new_request(Method::GET, &url);
        let response = client.request_stream(request).await.unwrap();
        assert!(!response
            .try_get_headers()
            .unwrap()
            .contains_key("content-encoding"));
        assert_eq!(client.bytes(response).await.unwrap().as_ref(), PAYLOAD);
    }
    let client = self::client(100, None);
    let (url, _) = server(Some("gzip"), encoded("gzip"), Duration::from_millis(600)).await;
    let request = client.new_request(Method::GET, &url);
    let mut response = client.request_stream(request).await.unwrap();
    loop {
        match client.next_bytes(&mut response).await {
            Ok(Some(_)) => {}
            Err(ProductOSRequestError::Timeout(_)) => break,
            other => panic!("expected timeout, got {other:?}"),
        }
    }
}

#[cfg(all(feature = "hyper_compression", feature = "stream_hyper"))]
#[tokio::test]
async fn decoding_yields_before_the_entire_response_arrives() {
    let client = client(5000, None);
    let mut state = 0x1234_5678_u32;
    let payload: Vec<u8> = (0..128 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    for encoding in ["gzip", "br"] {
        let (url, _) = server(
            Some(encoding),
            encode_payload(encoding, &payload),
            Duration::from_millis(800),
        )
        .await;
        let request = client.new_request(Method::GET, &url);
        let mut response = client.request_stream(request).await.unwrap();
        let first =
            tokio::time::timeout(Duration::from_millis(500), client.next_bytes(&mut response))
                .await
                .expect("decoder waited for the entire response")
                .unwrap()
                .unwrap();
        assert!(!first.is_empty());
        let mut decoded = first.to_vec();
        while let Some(chunk) = client.next_bytes(&mut response).await.unwrap() {
            decoded.extend_from_slice(&chunk);
        }
        assert_eq!(decoded, payload);
    }
}

#[cfg(all(feature = "hyper_compression", feature = "stream_hyper"))]
#[tokio::test]
async fn streaming_reports_corrupt_data() {
    let client = client(5000, None);
    for encoding in ["gzip", "br"] {
        let (url, _) = server(Some(encoding), vec![0xff; 12], Duration::ZERO).await;
        let request = client.new_request(Method::GET, &url);
        let mut response = client.request_stream(request).await.unwrap();
        loop {
            match client.next_bytes(&mut response).await {
                Ok(Some(_)) => {}
                Err(ProductOSRequestError::BodyRead(_)) => break,
                other => panic!("expected a body error for {encoding}, got {other:?}"),
            }
        }
    }
}

#[cfg(not(feature = "hyper_compression"))]
#[tokio::test]
async fn disabled_feature_passes_encoded_bytes_through() {
    let client = client(5000, None);
    let data = encoded("gzip");
    let (url, request) = server(Some("gzip"), data.clone(), Duration::ZERO).await;
    let response = client.request_simple(Method::GET, &url).await.unwrap();
    assert_eq!(
        response
            .try_get_headers()
            .unwrap()
            .get("content-encoding")
            .map(String::as_str),
        Some("gzip")
    );
    assert_eq!(client.bytes(response).await.unwrap().as_ref(), data);
    assert_eq!(
        request_header(&request.await.unwrap(), "accept-encoding"),
        None
    );
}
