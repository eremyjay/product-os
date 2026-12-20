//! Explicit UDP proxy tunnels for QUIC. The virtual socket never sends packets
//! directly to the origin. Its bounded queues carry one datagram per entry.

use crate::protocol::{Protocol, ProxyEndpoint};
use crate::{Http3ProxyMode, ProductOSRequestError, ProxyError};
use bytes::{Buf, Bytes, BytesMut};
use quinn::{
    udp::{RecvMeta, Transmit},
    AsyncUdpSocket, UdpPoller,
};
use std::{
    boxed::Box,
    fmt, format,
    future::Future,
    io::{self, IoSliceMut},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    pin::Pin,
    string::{String, ToString},
    sync::{Arc, Mutex},
    task::{Context, Poll},
    vec,
    vec::Vec,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    sync::mpsc,
    task::JoinHandle,
};

type Result<T> = std::result::Result<T, ProductOSRequestError>;

struct TunnelSocket {
    outgoing: mpsc::Sender<Bytes>,
    incoming: Mutex<mpsc::Receiver<Bytes>>,
    peer: SocketAddr,
    task: JoinHandle<()>,
}

impl fmt::Debug for TunnelSocket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Http3ProxySocket")
    }
}

impl Drop for TunnelSocket {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type PermitFuture = Pin<
    Box<
        dyn Future<
                Output = std::result::Result<mpsc::OwnedPermit<Bytes>, mpsc::error::SendError<()>>,
            > + Send,
    >,
>;
struct Poller {
    sender: mpsc::Sender<Bytes>,
    pending: Mutex<Option<PermitFuture>>,
}
impl fmt::Debug for Poller {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Http3ProxyPoller")
    }
}
impl UdpPoller for Poller {
    fn poll_writable(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let pending = this.pending.get_mut().unwrap_or_else(|e| e.into_inner());
        let future = pending.get_or_insert_with(|| Box::pin(this.sender.clone().reserve_owned()));
        match future.as_mut().poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(result) => {
                *pending = None;
                Poll::Ready(result.map(|_| ()).map_err(|_| {
                    io::Error::new(io::ErrorKind::ConnectionAborted, "UDP tunnel closed")
                }))
            }
        }
    }
}
impl AsyncUdpSocket for TunnelSocket {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        Box::pin(Poller {
            sender: self.outgoing.clone(),
            pending: Mutex::new(None),
        })
    }
    fn try_send(&self, transmit: &Transmit<'_>) -> io::Result<()> {
        if transmit.destination != self.peer
            || transmit
                .segment_size
                .is_some_and(|n| n < transmit.contents.len())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid tunnel destination",
            ));
        }
        self.outgoing
            .try_send(Bytes::copy_from_slice(transmit.contents))
            .map_err(|e| match e {
                mpsc::error::TrySendError::Full(_) => io::Error::from(io::ErrorKind::WouldBlock),
                mpsc::error::TrySendError::Closed(_) => {
                    io::Error::new(io::ErrorKind::ConnectionAborted, "UDP tunnel closed")
                }
            })
    }
    fn poll_recv(
        &self,
        cx: &mut Context<'_>,
        bufs: &mut [IoSliceMut<'_>],
        meta: &mut [RecvMeta],
    ) -> Poll<io::Result<usize>> {
        if bufs.is_empty() || meta.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let mut receiver = self.incoming.lock().unwrap_or_else(|e| e.into_inner());
        match receiver.poll_recv(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(None) => Poll::Ready(Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "UDP tunnel closed",
            ))),
            Poll::Ready(Some(packet)) if packet.len() <= bufs[0].len() => {
                bufs[0][..packet.len()].copy_from_slice(&packet);
                meta[0] = RecvMeta {
                    addr: self.peer,
                    len: packet.len(),
                    stride: packet.len(),
                    ecn: None,
                    dst_ip: None,
                };
                Poll::Ready(Ok(1))
            }
            Poll::Ready(Some(_)) => Poll::Ready(Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "oversized UDP packet",
            ))),
        }
    }
    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 0))
    }
}

fn endpoint(
    task: JoinHandle<()>,
    outgoing: mpsc::Sender<Bytes>,
    incoming: mpsc::Receiver<Bytes>,
    port: u16,
) -> Result<(quinn::Endpoint, SocketAddr)> {
    // This address identifies the logical peer to Quinn. The socket routes every
    // packet through the configured tunnel and never uses it as a network target.
    let peer = SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port);
    let socket = Arc::new(TunnelSocket {
        outgoing,
        incoming: Mutex::new(incoming),
        peer,
        task,
    });
    let endpoint = quinn::Endpoint::new_with_abstract_socket(
        quinn::EndpointConfig::default(),
        None,
        socket,
        Arc::new(quinn::TokioRuntime),
    )
    .map_err(|_| ProductOSRequestError::Proxy(ProxyError::Negotiation))?;
    Ok((endpoint, peer))
}

struct AbortTask(JoinHandle<()>);
impl Drop for AbortTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn negotiation() -> ProductOSRequestError {
    ProductOSRequestError::Proxy(ProxyError::Negotiation)
}

pub(crate) async fn tunnel(
    proxy: &ProxyEndpoint,
    mode: &Http3ProxyMode,
    tls: rustls::ClientConfig,
    host: &str,
    port: u16,
) -> Result<(quinn::Endpoint, SocketAddr)> {
    match (mode, &proxy.protocol) {
        (Http3ProxyMode::Socks5Udp, Protocol::SOCKS5) => socks(proxy, host, port).await,
        (Http3ProxyMode::ConnectUdp { uri_template }, Protocol::HTTPS) => {
            connect_udp(proxy, tls, uri_template, host, port).await
        }
        _ => Err(ProductOSRequestError::Http3(
            crate::Http3Error::UnsupportedRoute,
        )),
    }
}

async fn socks(
    proxy: &ProxyEndpoint,
    host: &str,
    port: u16,
) -> Result<(quinn::Endpoint, SocketAddr)> {
    let mut control = TcpStream::connect(&proxy.authority)
        .await
        .map_err(|_| ProductOSRequestError::Proxy(ProxyError::Connection))?;
    let method = if proxy.credentials.is_some() { 2 } else { 0 };
    control
        .write_all(&[5, 1, method])
        .await
        .map_err(|_| negotiation())?;
    let mut reply = [0; 2];
    control
        .read_exact(&mut reply)
        .await
        .map_err(|_| negotiation())?;
    if reply != [5, method] {
        return Err(ProductOSRequestError::Proxy(ProxyError::Authentication));
    }
    if let Some((user, password)) = &proxy.credentials {
        if user.len() > 255 || password.len() > 255 {
            return Err(negotiation());
        }
        let mut auth = vec![1, user.len() as u8];
        auth.extend_from_slice(user.as_bytes());
        auth.push(password.len() as u8);
        auth.extend_from_slice(password.as_bytes());
        control.write_all(&auth).await.map_err(|_| negotiation())?;
        control
            .read_exact(&mut reply)
            .await
            .map_err(|_| negotiation())?;
        if reply != [1, 0] {
            return Err(ProductOSRequestError::Proxy(ProxyError::Authentication));
        }
    }
    control
        .write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .map_err(|_| negotiation())?;
    let mut head = [0; 4];
    control
        .read_exact(&mut head)
        .await
        .map_err(|_| negotiation())?;
    if head[..3] != [5, 0, 0] {
        return Err(negotiation());
    }
    let relay = read_socks_address(&mut control, head[3]).await?;
    let relay = if relay.ip().is_unspecified() {
        SocketAddr::new(
            control.peer_addr().map_err(|_| negotiation())?.ip(),
            relay.port(),
        )
    } else {
        relay
    };
    if relay.port() == 0 {
        return Err(negotiation());
    }
    let bind = if relay.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let udp = UdpSocket::bind(bind).await.map_err(|_| negotiation())?;
    udp.connect(relay).await.map_err(|_| negotiation())?;
    let prefix = socks_prefix(host, port)?;
    let target_host = host.to_string();
    let (out_tx, mut out_rx) = mpsc::channel::<Bytes>(64);
    let (in_tx, in_rx) = mpsc::channel::<Bytes>(64);
    let task = tokio::spawn(async move {
        let mut buf = vec![0; 65536];
        let mut control_byte = [0; 1];
        loop {
            tokio::select! {
                _ = control.read(&mut control_byte) => break,
                packet = out_rx.recv() => {
                    let Some(packet) = packet else { break };
                    let mut wire = Vec::with_capacity(prefix.len() + packet.len());
                    wire.extend_from_slice(&prefix);
                    wire.extend_from_slice(&packet);
                    if udp.send(&wire).await.is_err() { break; }
                }
                result = udp.recv(&mut buf) => {
                    let Ok(n) = result else { break };
                    if let Some(payload) = socks_payload(&buf[..n], &target_host, port) {
                        if in_tx.try_send(Bytes::copy_from_slice(payload)).is_err() && in_tx.is_closed() { break; }
                    }
                }
            }
        }
    });
    endpoint(task, out_tx, in_rx, port)
}

async fn read_socks_address(stream: &mut TcpStream, kind: u8) -> Result<SocketAddr> {
    let host = match kind {
        1 => {
            let mut bytes = [0; 4];
            stream
                .read_exact(&mut bytes)
                .await
                .map_err(|_| negotiation())?;
            IpAddr::from(bytes).to_string()
        }
        4 => {
            let mut bytes = [0; 16];
            stream
                .read_exact(&mut bytes)
                .await
                .map_err(|_| negotiation())?;
            IpAddr::from(bytes).to_string()
        }
        3 => {
            let n = stream.read_u8().await.map_err(|_| negotiation())? as usize;
            let mut bytes = vec![0; n];
            stream
                .read_exact(&mut bytes)
                .await
                .map_err(|_| negotiation())?;
            String::from_utf8(bytes).map_err(|_| negotiation())?
        }
        _ => return Err(negotiation()),
    };
    let port = stream.read_u16().await.map_err(|_| negotiation())?;
    let address = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|_| negotiation())?
        .next()
        .ok_or_else(negotiation);
    address
}

fn socks_prefix(host: &str, port: u16) -> Result<Vec<u8>> {
    let mut prefix = vec![0, 0, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            prefix.push(1);
            prefix.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            prefix.push(4);
            prefix.extend_from_slice(&ip.octets());
        }
        Err(_) if !host.is_empty() && host.len() <= 255 => {
            prefix.extend_from_slice(&[3, host.len() as u8]);
            prefix.extend_from_slice(host.as_bytes());
        }
        _ => return Err(negotiation()),
    }
    prefix.extend_from_slice(&port.to_be_bytes());
    Ok(prefix)
}

fn socks_payload<'a>(packet: &'a [u8], host: &str, port: u16) -> Option<&'a [u8]> {
    if packet.get(..3)? != [0, 0, 0] {
        return None;
    } // No fragmentation.
    let offset = match *packet.get(3)? {
        1 => 8,
        4 => 20,
        3 => 5 + usize::from(*packet.get(4)?),
        _ => return None,
    };
    if let Ok(expected) = host.parse::<IpAddr>() {
        let source = match packet[3] {
            1 => IpAddr::from(<[u8; 4]>::try_from(packet.get(4..8)?).ok()?),
            4 => IpAddr::from(<[u8; 16]>::try_from(packet.get(4..20)?).ok()?),
            _ => return None,
        };
        if source != expected {
            return None;
        }
    } else if packet[3] == 3 {
        let name = packet.get(5..offset)?;
        if !name.eq_ignore_ascii_case(host.as_bytes()) {
            return None;
        }
    }
    let source_port = u16::from_be_bytes(packet.get(offset..offset + 2)?.try_into().ok()?);
    if source_port != port {
        return None;
    }
    packet.get(offset + 2..)
}

async fn connect_udp(
    proxy: &ProxyEndpoint,
    mut tls: rustls::ClientConfig,
    template: &str,
    host: &str,
    port: u16,
) -> Result<(quinn::Endpoint, SocketAddr)> {
    if !template.contains("{target_host}") || !template.contains("{target_port}") {
        return Err(negotiation());
    }
    let proxy_url =
        url::Url::parse(&format!("https://{}/", proxy.authority)).map_err(|_| negotiation())?;
    let target =
        percent_encoding::utf8_percent_encode(host, percent_encoding::NON_ALPHANUMERIC).to_string();
    let uri = template
        .replace("{target_host}", &target)
        .replace("{target_port}", &port.to_string());
    let url = url::Url::parse(&uri).map_err(|_| negotiation())?;
    if url.origin() != proxy_url.origin()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(negotiation());
    }
    let name = match proxy_url.host().ok_or_else(negotiation)? {
        url::Host::Domain(h) => h.to_string(),
        url::Host::Ipv4(h) => h.to_string(),
        url::Host::Ipv6(h) => h.to_string(),
    };
    let tcp = TcpStream::connect(&proxy.authority)
        .await
        .map_err(|_| ProductOSRequestError::Proxy(ProxyError::Connection))?;
    tls.alpn_protocols = vec![b"h2".to_vec()];
    tls.enable_early_data = false;
    let server_name = rustls::pki_types::ServerName::try_from(name).map_err(|_| negotiation())?;
    let tls = tokio_rustls::TlsConnector::from(Arc::new(tls))
        .connect(server_name, tcp)
        .await
        .map_err(|_| ProductOSRequestError::Tls("proxy TLS handshake failed".into()))?;
    if tls.get_ref().1.alpn_protocol() != Some(b"h2") {
        return Err(negotiation());
    }
    let (mut sender, driver) = h2::client::handshake(tls)
        .await
        .map_err(|_| negotiation())?;
    let driver = AbortTask(tokio::spawn(async move {
        let _ = driver.await;
    }));
    // The enclosing connection deadline bounds waiting for peer SETTINGS.
    while !sender.is_extended_connect_protocol_enabled() {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let mut request = http_request(&uri)?;
    request
        .extensions_mut()
        .insert(h2::ext::Protocol::from_static("connect-udp"));
    if let Some(auth) = proxy.http_authorization().map_err(|_| negotiation())? {
        request.headers_mut().insert("proxy-authorization", auth);
    }
    let (response, send) = sender
        .send_request(request, false)
        .map_err(|_| negotiation())?;
    let response = response.await.map_err(|_| negotiation())?;
    if response.status() == 407 {
        return Err(ProductOSRequestError::Proxy(ProxyError::Authentication));
    }
    if !response.status().is_success()
        || response
            .headers()
            .get("capsule-protocol")
            .and_then(|v| v.to_str().ok())
            != Some("?1")
    {
        return Err(negotiation());
    }
    let mut recv = response.into_body();
    let (out_tx, mut out_rx) = mpsc::channel::<Bytes>(64);
    let (in_tx, in_rx) = mpsc::channel::<Bytes>(64);
    let task = tokio::spawn(async move {
        let _driver = driver;
        let mut send = send;
        let upload = async {
            while let Some(packet) = out_rx.recv().await {
                let capsule = encode_capsule(&packet);
                send.reserve_capacity(capsule.len());
                let mut capsule = capsule;
                while capsule.has_remaining() {
                    let capacity = futures_util::future::poll_fn(|cx| send.poll_capacity(cx))
                        .await
                        .ok_or(())?
                        .map_err(|_| ())?;
                    let chunk = capsule.split_to(capacity.min(capsule.len()));
                    send.send_data(chunk, false).map_err(|_| ())?;
                }
            }
            Ok::<_, ()>(())
        };
        let download = async {
            let mut buffer = BytesMut::new();
            while let Some(data) = recv.data().await {
                let data = data.map_err(|_| ())?;
                let len = data.len();
                if buffer.len().saturating_add(len) > 131_072 {
                    return Err(());
                }
                buffer.extend_from_slice(&data);
                recv.flow_control().release_capacity(len).map_err(|_| ())?;
                while let Some(packet) = take_capsule(&mut buffer)? {
                    if let Some(packet) = packet {
                        let _ = in_tx.try_send(packet);
                    }
                }
            }
            Ok::<_, ()>(())
        };
        tokio::pin!(upload, download);
        tokio::select! { _ = &mut upload => {}, _ = &mut download => {} }
    });
    endpoint(task, out_tx, in_rx, port)
}

fn http_request(uri: &str) -> Result<product_os_http::Request<()>> {
    product_os_http::Request::builder()
        .method("CONNECT")
        .uri(uri)
        .header("capsule-protocol", "?1")
        .body(())
        .map_err(|_| negotiation())
}

fn put_varint(value: usize, out: &mut Vec<u8>) {
    if value < 64 {
        out.push(value as u8);
    } else if value < 16384 {
        out.extend_from_slice(&((value as u16) | 0x4000).to_be_bytes());
    } else {
        out.extend_from_slice(&((value as u32) | 0x8000_0000).to_be_bytes());
    }
}
fn encode_capsule(packet: &[u8]) -> Bytes {
    let mut out = Vec::with_capacity(packet.len() + 8);
    put_varint(0, &mut out); // DATAGRAM capsule
    put_varint(packet.len() + 1, &mut out);
    put_varint(0, &mut out); // CONNECT-UDP context ID
    out.extend_from_slice(packet);
    Bytes::from(out)
}
fn read_varint(buf: &[u8]) -> Option<(u64, usize)> {
    let first = *buf.first()?;
    let size = 1usize << (first >> 6);
    let mut value = u64::from(first & 0x3f);
    for byte in buf.get(1..size)? {
        value = (value << 8) | u64::from(*byte);
    }
    Some((value, size))
}
// Outer None means incomplete. Inner None means an unknown capsule or context.
fn take_capsule(buf: &mut BytesMut) -> std::result::Result<Option<Option<Bytes>>, ()> {
    let Some((kind, a)) = read_varint(buf) else {
        return Ok(None);
    };
    let Some((len, b)) = read_varint(&buf[a..]) else {
        return Ok(None);
    };
    if len > 65536 {
        return Err(());
    }
    let total = a + b + len as usize;
    if buf.len() < total {
        return Ok(None);
    }
    let frame = buf.split_to(total).freeze();
    if kind != 0 {
        return Ok(Some(None));
    }
    let payload = &frame[a + b..];
    let Some((context, n)) = read_varint(payload) else {
        return Err(());
    };
    if context != 0 {
        return Ok(Some(None));
    }
    Ok(Some(Some(frame.slice(a + b + n..))))
}
