//! End-to-end HTTP/3 proof through the relay agent's authenticated SOCKS UDP ingress.
//!
//! This is ignored by default because it requires a running agent, Android relay, and
//! direct session. Run it with the environment described in the relay test plan.

use bytes::{Buf, Bytes};
use futures_util::future;
use h3::{client, server};
use quinn::{
    udp::{RecvMeta, Transmit},
    AsyncUdpSocket, Endpoint, EndpointConfig, Runtime, TokioRuntime, UdpPoller,
};
use rustls_pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use std::{
    fmt,
    io::{self, IoSliceMut},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    sync::oneshot,
};

const MARKER: &[u8] = b"product-os-relay-http3-over-direct-socks-udp";

#[derive(Debug)]
struct SocksUdpPoller(Arc<SocksUdpSocket>);

impl UdpPoller for SocksUdpPoller {
    fn poll_writable(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.0.socket.poll_send_ready(context)
    }
}

/// A Quinn UDP socket whose packets are encoded as SOCKS5 UDP datagrams.
///
/// The TCP control socket is intentionally retained for the lifetime of this
/// object: RFC 1928 ties the UDP association to that control connection.
struct SocksUdpSocket {
    socket: UdpSocket,
    relay: SocketAddr,
    local: SocketAddr,
    _control: TcpStream,
}

impl fmt::Debug for SocksUdpSocket {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SocksUdpSocket")
            .field("relay", &self.relay)
            .finish()
    }
}

impl SocksUdpSocket {
    async fn associate(
        proxy: SocketAddr,
        username: &str,
        password: &str,
        relay: SocketAddr,
    ) -> io::Result<Self> {
        let mut control = TcpStream::connect(proxy).await?;
        control.write_all(&[5, 1, 2]).await?;
        let mut method = [0; 2];
        control.read_exact(&mut method).await?;
        if method != [5, 2] {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "SOCKS proxy rejected username/password authentication",
            ));
        }
        if username.len() > 255 || password.len() > 255 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "SOCKS credential is too long",
            ));
        }
        let mut auth = vec![1, username.len() as u8];
        auth.extend_from_slice(username.as_bytes());
        auth.push(password.len() as u8);
        auth.extend_from_slice(password.as_bytes());
        control.write_all(&auth).await?;
        let mut auth_reply = [0; 2];
        control.read_exact(&mut auth_reply).await?;
        if auth_reply != [1, 0] {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "SOCKS credentials were rejected",
            ));
        }
        // UDP ASSOCIATE with an unspecified client address; the agent binds the
        // association to this TCP control connection and its first UDP packet.
        control.write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        let mut header = [0; 4];
        control.read_exact(&mut header).await?;
        if header[0] != 5 || header[1] != 0 {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                "SOCKS UDP association was rejected",
            ));
        }
        let address_bytes = match header[3] {
            1 => 4,
            4 => 16,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "SOCKS UDP association returned an unsupported address",
                ))
            }
        };
        let mut discard = vec![0; address_bytes + 2];
        control.read_exact(&mut discard).await?;
        let socket = UdpSocket::bind("0.0.0.0:0").await?;
        let local = socket.local_addr()?;
        Ok(Self {
            socket,
            relay,
            local,
            _control: control,
        })
    }
}

impl AsyncUdpSocket for SocksUdpSocket {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        Box::pin(SocksUdpPoller(self))
    }

    fn try_send(&self, transmit: &Transmit) -> io::Result<()> {
        let mut packet = Vec::with_capacity(transmit.contents.len() + 22);
        packet.extend_from_slice(&[0, 0, 0]);
        match transmit.destination.ip() {
            IpAddr::V4(address) => {
                packet.push(1);
                packet.extend_from_slice(&address.octets());
            }
            IpAddr::V6(address) => {
                packet.push(4);
                packet.extend_from_slice(&address.octets());
            }
        }
        packet.extend_from_slice(&transmit.destination.port().to_be_bytes());
        packet.extend_from_slice(transmit.contents);
        self.socket.try_send_to(&packet, self.relay).map(|_| ())
    }

    fn poll_recv(
        &self,
        context: &mut Context<'_>,
        buffers: &mut [IoSliceMut<'_>],
        meta: &mut [RecvMeta],
    ) -> Poll<io::Result<usize>> {
        if buffers.is_empty() || meta.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let buffer: &mut [u8] = &mut buffers[0];
        let mut read = tokio::io::ReadBuf::new(buffer);
        let source = match self.socket.poll_recv_from(context, &mut read) {
            Poll::Ready(Ok(source)) => source,
            Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
            Poll::Pending => return Poll::Pending,
        };
        let packet = read.filled_mut();
        let (origin, offset) = match parse_socks_udp(packet) {
            Ok(value) => value,
            Err(error) => return Poll::Ready(Err(error)),
        };
        let length = packet.len() - offset;
        packet.copy_within(offset.., 0);
        meta[0] = RecvMeta {
            addr: origin,
            len: length,
            stride: length,
            ecn: None,
            dst_ip: Some(source.ip()),
        };
        Poll::Ready(Ok(1))
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.local)
    }
}

fn parse_socks_udp(packet: &[u8]) -> io::Result<(SocketAddr, usize)> {
    if packet.len() < 10 || packet[..3] != [0, 0, 0] {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid SOCKS UDP datagram",
        ));
    }
    let (ip, cursor) = match packet[3] {
        1 => (
            IpAddr::V4(Ipv4Addr::new(packet[4], packet[5], packet[6], packet[7])),
            8,
        ),
        4 => {
            if packet.len() < 22 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated SOCKS UDP IPv6 datagram",
                ));
            }
            let mut octets = [0; 16];
            octets.copy_from_slice(&packet[4..20]);
            (IpAddr::from(octets), 20)
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "SOCKS UDP response must use an IP address",
            ))
        }
    };
    if packet.len() < cursor + 2 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "truncated SOCKS UDP port",
        ));
    }
    Ok((
        SocketAddr::new(ip, u16::from_be_bytes([packet[cursor], packet[cursor + 1]])),
        cursor + 2,
    ))
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires the Android direct-relay E2E environment"]
async fn http3_response_traverses_android_relay_and_direct_agent_tunnel(
) -> Result<(), Box<dyn std::error::Error>> {
    tokio::time::timeout(Duration::from_secs(45), async {
        let proxy = std::env::var("RELAY_HTTP3_SOCKS_PROXY")
            .unwrap_or_else(|_| "127.0.0.1:11081".into())
            .parse()?;
        let relay = std::env::var("RELAY_HTTP3_SOCKS_UDP_RELAY")
            .unwrap_or_else(|_| "127.0.0.1:1081".into())
            .parse()?;
        let token = std::env::var("RELAY_AGENT_LOCAL_AUTH_TOKEN")?;
        let certificate_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ML_DSA_65)?;
        let certificate_params = rcgen::CertificateParams::new(vec!["relay-h3.test".into()])?;
        let certificate = certificate_params.self_signed(&certificate_key)?;
        let certificate_der = certificate.der().clone();
        // `with_single_cert` leaves ALPN empty. An HTTP/3 client correctly
        // rejects that endpoint before sending a request, which would make a
        // relay E2E test prove only QUIC reachability. Advertise H3 explicitly
        // so this fixture validates an actual HTTP/3 exchange.
        let mut server_tls = rustls::ServerConfig::builder_with_provider(Arc::new(
            product_os_security::quantum_tls_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate_der.clone()],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(certificate_key.serialize_der())),
        )?;
        server_tls.alpn_protocols = vec![b"h3".to_vec()];
        let server = quinn::ServerConfig::with_crypto(Arc::new(
            quinn::crypto::rustls::QuicServerConfig::try_from(server_tls)?,
        ));
        let server_endpoint = Endpoint::server(server, "0.0.0.0:0".parse()?)?;
        let (server_shutdown, server_wait) = oneshot::channel::<()>();
        // The Android emulator reaches the host's wildcard-bound test listener at
        // its stable host alias, rather than the non-routable 0.0.0.0 bind address.
        let target = SocketAddr::new(
            IpAddr::V4(Ipv4Addr::new(10, 0, 2, 2)),
            server_endpoint.local_addr()?.port(),
        );
        let server_task = tokio::spawn(async move {
            let incoming = server_endpoint
                .accept()
                .await
                .ok_or("H3 server endpoint closed")?;
            let connection = incoming.await?;
            let mut connection =
                server::Connection::new(h3_quinn::Connection::new(connection)).await?;
            let resolver = connection
                .accept()
                .await?
                .ok_or("H3 client closed before request")?;
            let (request, mut stream) = resolver.resolve_request().await?;
            if request.uri().path() != "/through-relay" {
                return Err("unexpected HTTP/3 request path".into());
            }
            stream
                .send_response(http::Response::builder().status(200).body(())?)
                .await?;
            stream.send_data(Bytes::from_static(MARKER)).await?;
            stream.finish().await?;
            // Keep the endpoint and QUIC connection alive until the client has
            // consumed the body. Dropping either immediately emits H3_NO_ERROR,
            // which races a valid response in an in-process fixture.
            let _ = server_wait.await;
            Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
        });
        let socket =
            Arc::new(SocksUdpSocket::associate(proxy, "com.google.Chrome", &token, relay).await?);
        let runtime: Arc<dyn Runtime> = Arc::new(TokioRuntime);
        let mut endpoint =
            Endpoint::new_with_abstract_socket(EndpointConfig::default(), None, socket, runtime)?;
        let mut roots = rustls::RootCertStore::empty();
        roots.add(certificate_der)?;
        let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            product_os_security::quantum_tls_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots)
        .with_no_client_auth();
        tls.alpn_protocols = vec![b"h3".to_vec()];
        endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(
            quinn::crypto::rustls::QuicClientConfig::try_from(tls)?,
        )));
        let connection = tokio::time::timeout(
            Duration::from_secs(30),
            endpoint.connect(target, "relay-h3.test")?,
        )
        .await??;
        let (mut driver, mut sender) = client::new(h3_quinn::Connection::new(connection)).await?;
        let driver_task =
            tokio::spawn(
                async move { future::poll_fn(|context| driver.poll_close(context)).await },
            );
        let mut stream = sender
            .send_request(http::Request::get("https://relay-h3.test/through-relay").body(())?)
            .await?;
        stream.finish().await?;
        let response = stream.recv_response().await?;
        assert_eq!(response.status(), 200);
        let body = stream
            .recv_data()
            .await?
            .ok_or("missing HTTP/3 response body")?;
        assert_eq!(body.chunk(), MARKER);
        let _ = server_shutdown.send(());
        drop(sender);
        endpoint.close(0u32.into(), b"test complete");
        let _ = driver_task.await;
        let server_result = server_task.await.map_err(io::Error::other)?;
        server_result.map_err(io::Error::other)?;
        Ok::<(), Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "local HTTP/3 relay test exceeded 45 seconds",
        )
    })?
}

/// Proves real Internet HTTP/3 egress using Cloudflare's public QUIC test origin.
///
/// `cloudflare-quic.com` is maintained by Cloudflare specifically for QUIC and
/// HTTP/3 experimentation. It is intentionally separate from the local test:
/// a public endpoint validates DNS, cellular/Wi-Fi egress, and public TLS; the
/// local endpoint remains a stable regression fixture with a known response.
#[tokio::test(flavor = "current_thread")]
#[ignore = "requires the Android direct-relay E2E environment and Internet access"]
async fn cloudflare_http3_traverses_android_relay_and_direct_agent_tunnel(
) -> Result<(), Box<dyn std::error::Error>> {
    tokio::time::timeout(Duration::from_secs(45), async {
        let proxy = std::env::var("RELAY_HTTP3_SOCKS_PROXY")
            .unwrap_or_else(|_| "127.0.0.1:11081".into())
            .parse()?;
        let relay = std::env::var("RELAY_HTTP3_SOCKS_UDP_RELAY")
            .unwrap_or_else(|_| "127.0.0.1:1081".into())
            .parse()?;
        let token = std::env::var("RELAY_AGENT_LOCAL_AUTH_TOKEN")?;
        let hostname = std::env::var("RELAY_HTTP3_PUBLIC_HOST")
            .unwrap_or_else(|_| "cloudflare-quic.com".into());
        let target = tokio::net::lookup_host((hostname.as_str(), 443))
            .await?
            .find(SocketAddr::is_ipv4)
            .ok_or("public H3 hostname has no IPv4 address")?;
        let socket =
            Arc::new(SocksUdpSocket::associate(proxy, "com.google.Chrome", &token, relay).await?);
        let runtime: Arc<dyn Runtime> = Arc::new(TokioRuntime);
        let mut endpoint =
            Endpoint::new_with_abstract_socket(EndpointConfig::default(), None, socket, runtime)?;
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            product_os_security::quantum_tls_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots)
        .with_no_client_auth();
        tls.alpn_protocols = vec![b"h3".to_vec()];
        endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(
            quinn::crypto::rustls::QuicClientConfig::try_from(tls)?,
        )));
        let connection = tokio::time::timeout(
            Duration::from_secs(30),
            endpoint.connect(target, &hostname)?,
        )
        .await??;
        let (mut driver, mut sender) = client::new(h3_quinn::Connection::new(connection)).await?;
        let driver_task =
            tokio::spawn(
                async move { future::poll_fn(|context| driver.poll_close(context)).await },
            );
        let uri = format!("https://{hostname}/");
        let mut stream = tokio::time::timeout(
            Duration::from_secs(30),
            sender.send_request(http::Request::get(uri).body(())?),
        )
        .await??;
        stream.finish().await?;
        let response =
            tokio::time::timeout(Duration::from_secs(30), stream.recv_response()).await??;
        assert!(
            response.status().is_success(),
            "Cloudflare returned {}",
            response.status()
        );
        let first_chunk = tokio::time::timeout(Duration::from_secs(30), stream.recv_data())
            .await??
            .ok_or("Cloudflare H3 response did not include a body")?;
        assert!(
            !first_chunk.chunk().is_empty(),
            "Cloudflare H3 response body was empty"
        );
        drop(sender);
        endpoint.close(0u32.into(), b"test complete");
        let _ = driver_task.await;
        Ok::<(), Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "public HTTP/3 relay test exceeded 45 seconds",
        )
    })?
}
