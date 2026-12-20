#![cfg(feature = "std_hyper")]

mod support;

use product_os_http::{Response, Version};
use product_os_http_body::BodyBytes;
use product_os_request::{
    Method, ProductOSClient, ProductOSRequestError, ProductOSRequester, ProductOSResponse,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
};

async fn serve(response: Vec<u8>) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/final", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(socket.read_u8().await.unwrap());
        }
        let _ = socket.write_all(&response).await;
    });
    (url, task)
}

fn wire(body: &[u8]) -> Vec<u8> {
    let mut response = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    response.extend_from_slice(body);
    response
}

async fn metadata<C: ProductOSClient<BodyBytes, BodyBytes>>(client: &C, streaming: bool) {
    let (destination, task) = serve(b"HTTP/1.0 418 Custom reason\r\nX-Multi: first\r\nX-Multi: second\r\nX-Opaque: \x80\xff\r\nContent-Length: 2\r\n\r\nok".to_vec()).await;
    let redirect = support::HttpFixture::new();
    redirect.respond("/start", 302, &[("Location", &destination)]);
    let request = client.new_request(Method::GET, &redirect.url("/start"));
    #[cfg(feature = "stream_hyper")]
    let response = if streaming {
        client.request_stream(request).await
    } else {
        client.request(request).await
    }
    .unwrap();
    #[cfg(not(feature = "stream_hyper"))]
    let response = {
        let _ = streaming;
        client.request(request).await.unwrap()
    };
    assert_eq!(response.response_url(), destination);
    assert_eq!(response.status_code(), 418);
    assert_eq!(response.try_version(), Some(Version::HTTP_10));
    let headers = response.try_headers().unwrap();
    assert_eq!(
        headers
            .get_all("x-multi")
            .iter()
            .map(|v| v.as_bytes())
            .collect::<Vec<_>>(),
        [b"first".as_slice(), b"second".as_slice()]
    );
    assert_eq!(headers["x-opaque"].as_bytes(), b"\x80\xff");
    assert_eq!(client.bytes(response).await.unwrap().as_ref(), b"ok");
    task.await.unwrap();
}

async fn bodies<C: ProductOSClient<BodyBytes, BodyBytes>>(client: &C, limited: &C) {
    let (url, task) = serve(wire(b"")).await;
    let response = client.request_simple(Method::GET, &url).await.unwrap();
    assert!(client.bytes(response).await.unwrap().is_empty());
    task.await.unwrap();

    let large = vec![b'x'; 2 * 1024 * 1024];
    let (url, task) = serve(wire(&large)).await;
    let response = client.request_simple(Method::GET, &url).await.unwrap();
    assert_eq!(client.bytes(response).await.unwrap().as_ref(), large);
    task.await.unwrap();

    for (size, succeeds) in [(64, true), (65, false)] {
        let (url, task) = serve(wire(&vec![b'x'; size])).await;
        let result = limited.request_simple(Method::GET, &url).await;
        if succeeds {
            assert_eq!(limited.bytes(result.unwrap()).await.unwrap().len(), size);
        } else {
            assert!(matches!(
                result,
                Err(ProductOSRequestError::ResponseTooLarge(64))
            ));
        }
        task.await.unwrap();
    }

    #[cfg(feature = "hyper_compression")]
    {
        use std::io::Write;
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gzip.write_all(&vec![b'x'; 4096]).unwrap();
        let compressed = gzip.finish().unwrap();
        assert!(compressed.len() < 64);
        let mut response = format!(
            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            compressed.len()
        ).into_bytes();
        response.extend_from_slice(&compressed);
        let (url, task) = serve(response).await;
        assert!(matches!(
            limited.request_simple(Method::GET, &url).await,
            Err(ProductOSRequestError::ResponseTooLarge(64))
        ));
        task.await.unwrap();
    }

    let (url, task) =
        serve(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort".to_vec())
            .await;
    assert!(matches!(
        client.request_simple(Method::GET, &url).await,
        Err(ProductOSRequestError::BodyRead(_))
    ));
    task.await.unwrap();

    #[cfg(feature = "stream_hyper")]
    {
        let (url, task) = serve(
            b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort".to_vec(),
        )
        .await;
        let response = client
            .request_stream(client.new_request(Method::GET, &url))
            .await
            .unwrap();
        assert!(matches!(
            client.bytes(response).await,
            Err(ProductOSRequestError::BodyRead(_))
        ));
        task.await.unwrap();

        let (url, task) = serve(wire(&large)).await;
        let response = limited
            .request_stream(limited.new_request(Method::GET, &url))
            .await
            .unwrap();
        assert_eq!(limited.bytes(response).await.unwrap().len(), large.len());
        task.await.unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/hold", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                head.push(socket.read_u8().await.unwrap());
            }
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\na")
                .await
                .unwrap();
            matches!(socket.read(&mut [0; 1]).await, Ok(0) | Err(_))
        });
        let mut response = client
            .request_stream(client.new_request(Method::GET, &url))
            .await
            .unwrap();
        assert_eq!(
            client
                .next_bytes(&mut response)
                .await
                .unwrap()
                .unwrap()
                .as_ref(),
            b"a"
        );
        drop(response);
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(2), server)
                .await
                .unwrap()
                .unwrap()
        );
    }
}

fn config(limit: Option<usize>) -> ProductOSRequester {
    let mut config = ProductOSRequester::new();
    config.force_secure(false);
    config.set_timeout(5000);
    config.set_max_buffered_response_bytes(limit);
    config
}

async fn exercise<C: ProductOSClient<BodyBytes, BodyBytes>>(client: &C, limited: &C) {
    metadata(client, false).await;
    #[cfg(feature = "stream_hyper")]
    metadata(client, true).await;
    bodies(client, limited).await;
}

#[cfg(feature = "std_hyper")]
#[tokio::test]
async fn hyper_response_fidelity() {
    let mut client = product_os_request::ProductOSHyperClient::new();
    let mut limited = client.clone();
    client.try_build(&config(None)).unwrap();
    limited.try_build(&config(Some(64))).unwrap();
    exercise(&client, &limited).await;
}

#[test]
fn response_extensions_are_borrowable_and_retained() {
    let mut response = Response::new(BodyBytes::empty());
    response.extensions_mut().insert(42_u64);
    let response = ProductOSResponse::from_response(response, "http://example.test/".into());
    assert_eq!(response.try_extensions().unwrap().get::<u64>(), Some(&42));
    let (parts, _) = response.try_parts().unwrap();
    assert_eq!(parts.extensions.get::<u64>(), Some(&42));
}
