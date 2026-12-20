#![cfg(feature = "std_hyper")]

use product_os_request::{
    Method, ProductOSClient, ProductOSHyperClient, ProductOSRequestError, ProductOSRequester,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

struct Server {
    address: std::net::SocketAddr,
    task: JoinHandle<()>,
}

impl Server {
    async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let (socket, _) = accepted.unwrap();
                        connections.spawn(serve(socket));
                    }
                    _ = connections.join_next(), if !connections.is_empty() => {}
                }
            }
        });
        Self { address, task }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(mut socket: TcpStream) {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 {
        let mut byte = [0];
        if socket.read_exact(&mut byte).await.is_err() {
            return;
        }
        request.push(byte[0]);
    }
    let request = String::from_utf8_lossy(&request);
    let path = request.split_whitespace().nth(1).unwrap_or("");
    match path {
        "/headers" | "/hold" => {
            if path == "/hold" {
                let _ = socket.read(&mut [0; 1]).await;
                return;
            }
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
        "/body" | "/stream" => {
            if socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\na")
                .await
                .is_err()
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(600)).await;
            let _ = socket.write_all(b"b").await;
            return;
        }
        "/redirect/0" | "/redirect/1" => {
            let next = if path.ends_with('0') {
                "/redirect/1"
            } else {
                "/end"
            };
            tokio::time::sleep(Duration::from_millis(140)).await;
            let _ = socket.write_all(format!("HTTP/1.1 302 Found\r\nLocation: {next}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await;
            return;
        }
        _ => {}
    }
    let _ = socket
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
        .await;
}

fn client(total_ms: u64, connect_ms: u64, secure: bool) -> ProductOSHyperClient {
    let mut config = ProductOSRequester::new();
    config.force_secure(secure);
    config.set_timeout(total_ms);
    config.set_connect_timeout(connect_ms);
    let mut client = ProductOSHyperClient::new();
    client.try_build(&config).unwrap();
    client
}

#[tokio::test]
async fn headers_body_and_redirects_share_total_deadline() {
    let server = Server::new().await;
    let client = client(220, 2000, false);
    for path in ["/headers", "/body", "/redirect/0"] {
        let result = client.request_simple(Method::GET, &server.url(path)).await;
        assert!(
            matches!(result, Err(ProductOSRequestError::Timeout(_))),
            "unexpected result for {path}"
        );
    }
    assert_eq!(
        client
            .request_simple(Method::GET, &server.url("/end"))
            .await
            .unwrap()
            .status_code(),
        200
    );
}

#[tokio::test]
async fn connection_deadline_covers_tls_handshake() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
        drop(socket);
    });
    let client = client(4000, 100, true);
    let url = format!("https://{address}/");
    let result = tokio::time::timeout(
        Duration::from_millis(1500),
        client.request_simple(Method::GET, &url),
    )
    .await
    .expect("connection deadline should expire before the total deadline");
    server.abort();
    assert!(
        matches!(result, Err(ProductOSRequestError::Timeout(_))),
        "unexpected result"
    );
}

#[cfg(feature = "stream_hyper")]
#[tokio::test]
async fn stream_deadline_survives_return_and_does_not_reset() {
    let server = Server::new().await;
    let client = client(220, 2000, false);
    let request = client.new_request(Method::GET, &server.url("/stream"));
    let mut response = client.request_stream(request).await.unwrap();
    assert_eq!(
        client
            .next_bytes(&mut response)
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        b"a"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(matches!(
        client.next_bytes(&mut response).await,
        Err(ProductOSRequestError::Timeout(_))
    ));
    assert!(client.next_bytes(&mut response).await.unwrap().is_none());
}

#[tokio::test]
async fn cancelling_request_drops_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (ready, received) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).await.unwrap();
            request.push(byte[0]);
        }
        // Signal that the request reached the server before cancelling it.
        let _ = ready.send(());
        let mut byte = [0];
        matches!(socket.read(&mut byte).await, Ok(0) | Err(_))
    });
    let client = client(3000, 2000, false);
    let task = tokio::spawn(async move {
        client
            .request_simple(Method::GET, &format!("http://{address}/hold"))
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), received)
        .await
        .unwrap()
        .unwrap();
    task.abort();
    let closed = tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
    assert!(closed);
}

#[cfg(feature = "stream_hyper")]
#[tokio::test]
async fn dropping_stream_releases_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).await.unwrap();
            request.push(byte[0]);
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\na")
            .await
            .unwrap();
        matches!(socket.read(&mut [0; 1]).await, Ok(0) | Err(_))
    });
    let client = client(3000, 2000, false);
    let request = client.new_request(Method::GET, &format!("http://{address}/"));
    let mut response = client.request_stream(request).await.unwrap();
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
    assert!(tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap());
}
