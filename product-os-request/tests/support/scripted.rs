//! Scripted loopback HTTP/1.1 and TLS fixture for behavioral tests.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpListener,
    task::{JoinHandle, JoinSet},
};

#[derive(Clone, Debug)]
pub struct RequestRecord {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RequestRecord {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Clone)]
pub struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    header_delay: Duration,
    chunks: Vec<(Duration, Vec<u8>)>,
    declared_length: Option<usize>,
    close_before_headers: bool,
}

impl Reply {
    pub fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            header_delay: Duration::ZERO,
            chunks: Vec::new(),
            declared_length: None,
            close_before_headers: false,
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn body(self, body: impl Into<Vec<u8>>) -> Self {
        self.chunk(Duration::ZERO, body)
    }

    /// Delay before writing this chunk.
    pub fn chunk(mut self, delay: Duration, body: impl Into<Vec<u8>>) -> Self {
        self.chunks.push((delay, body.into()));
        self
    }

    pub fn delay_headers(mut self, delay: Duration) -> Self {
        self.header_delay = delay;
        self
    }

    /// Override the wire length to simulate a prematurely closed response.
    pub fn declared_length(mut self, length: usize) -> Self {
        self.declared_length = Some(length);
        self
    }

    pub fn close_before_headers(mut self) -> Self {
        self.close_before_headers = true;
        self
    }
}

pub struct Fixture {
    base: String,
    certificate: Option<Vec<u8>>,
    requests: Arc<Mutex<Vec<RequestRecord>>>,
    task: JoinHandle<()>,
}

impl Fixture {
    pub async fn http(routes: &[(&str, Reply)]) -> Self {
        Self::start(routes, false).await
    }

    /// Generates a local certificate valid for localhost with the hybrid TLS provider.
    pub async fn tls(routes: &[(&str, Reply)]) -> Self {
        Self::start(routes, true).await
    }

    async fn start(routes: &[(&str, Reply)], tls: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (certificate, acceptor) = if tls {
            let certified = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
            let cert = certified.cert.der().clone();
            let config = rustls::ServerConfig::builder_with_provider(Arc::new(
                product_os_security::quantum_tls_public_ca_provider(),
            ))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(certified.signing_key.serialize_der())
                    .into(),
            )
            .unwrap();
            (
                Some(cert.as_ref().to_vec()),
                Some(tokio_rustls::TlsAcceptor::from(Arc::new(config))),
            )
        } else {
            (None, None)
        };
        let base = if tls {
            format!("https://localhost:{port}")
        } else {
            format!("http://127.0.0.1:{port}")
        };
        let routes: Arc<BTreeMap<String, Reply>> = Arc::new(
            routes
                .iter()
                .map(|(path, reply)| ((*path).to_owned(), reply.clone()))
                .collect(),
        );
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let Ok((socket, _)) = accepted else { break };
                        let routes = Arc::clone(&routes);
                        let recorded = Arc::clone(&recorded);
                        let acceptor = acceptor.clone();
                        connections.spawn(async move {
                            if let Some(acceptor) = acceptor {
                                if let Ok(stream) = acceptor.accept(socket).await {
                                    serve(stream, routes, recorded).await;
                                }
                            } else {
                                serve(socket, routes, recorded).await;
                            }
                        });
                    }
                    _ = connections.join_next(), if !connections.is_empty() => {}
                }
            }
        });
        Self {
            base,
            certificate,
            requests,
            task,
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    pub fn certificate(&self) -> Vec<u8> {
        self.certificate.clone().expect("TLS fixture")
    }

    pub fn requests(&self) -> Vec<RequestRecord> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // The accept task owns a JoinSet, which aborts outstanding connections on drop.
        self.task.abort();
    }
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    routes: Arc<BTreeMap<String, Reply>>,
    records: Arc<Mutex<Vec<RequestRecord>>>,
) {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    let read = tokio::time::timeout(Duration::from_secs(5), async {
        if stream.read_line(&mut line).await.ok()? == 0 || line.len() > 8192 {
            return None;
        }
        let mut parts = line.split_whitespace();
        let method = parts.next()?.to_owned();
        let target = parts.next()?.to_owned();
        let mut headers = Vec::new();
        let mut total = 0;
        loop {
            let mut line = String::new();
            if stream.read_line(&mut line).await.ok()? == 0 {
                return None;
            }
            total += line.len();
            if total > 65536 {
                return None;
            }
            if line == "\r\n" {
                break;
            }
            let (name, value) = line.split_once(':')?;
            headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
        }
        let length = headers
            .iter()
            .find(|(name, _)| name == "content-length")
            .map(|(_, value)| value.parse::<usize>())
            .transpose()
            .ok()?
            .unwrap_or(0);
        if length > 1024 * 1024 {
            return None;
        }
        let mut body = vec![0; length];
        if headers.iter().any(|(name, value)| {
            name == "transfer-encoding" && value.eq_ignore_ascii_case("chunked")
        }) {
            loop {
                let mut size = String::new();
                stream.read_line(&mut size).await.ok()?;
                let size = usize::from_str_radix(size.trim().split(';').next()?, 16).ok()?;
                if size == 0 {
                    let mut trailer = String::new();
                    stream.read_line(&mut trailer).await.ok()?;
                    break;
                }
                if size > 1024 * 1024 - body.len() {
                    return None;
                }
                let start = body.len();
                body.resize(start + size, 0);
                stream.read_exact(&mut body[start..]).await.ok()?;
                let mut crlf = [0; 2];
                stream.read_exact(&mut crlf).await.ok()?;
                if crlf != *b"\r\n" {
                    return None;
                }
            }
        } else {
            stream.read_exact(&mut body).await.ok()?;
        }
        Some(RequestRecord {
            method,
            target,
            headers,
            body,
        })
    })
    .await;
    let Ok(Some(request)) = read else { return };
    let path = request.target.split('?').next().unwrap_or("/");
    let reply = routes.get(path).cloned().unwrap_or_else(|| Reply::new(404));
    let head = request.method == "HEAD";
    records.lock().unwrap().push(request);
    if reply.close_before_headers {
        return;
    }
    tokio::time::sleep(reply.header_delay).await;
    let length = reply
        .declared_length
        .unwrap_or_else(|| reply.chunks.iter().map(|(_, bytes)| bytes.len()).sum());
    let mut headers = format!(
        "HTTP/1.1 {} Test\r\nContent-Length: {length}\r\nConnection: close\r\n",
        reply.status
    );
    for (name, value) in reply.headers {
        headers.push_str(&format!("{name}: {value}\r\n"));
    }
    headers.push_str("\r\n");
    if stream
        .get_mut()
        .write_all(headers.as_bytes())
        .await
        .is_err()
        || head
    {
        return;
    }
    for (delay, bytes) in reply.chunks {
        tokio::time::sleep(delay).await;
        if stream.get_mut().write_all(&bytes).await.is_err() {
            return;
        }
    }
    let _ = stream.get_mut().shutdown().await;
}
