#![cfg(all(feature = "classical_tls", feature = "http_client"))]

use product_os_request::{http_client::HttpClient, Protocol, TlsProfile};
use rcgen::{date_time_ymd, CertificateParams, KeyPair, PKCS_ECDSA_P256_SHA256, PKCS_ML_DSA_65};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::JoinHandle,
};
use tokio_rustls::TlsAcceptor;

#[derive(Clone)]
struct Identity {
    cert: Vec<u8>,
    key: Vec<u8>,
}

fn identity(name: &str, ml_dsa: bool, expired: bool) -> Identity {
    let mut params = CertificateParams::new(vec![name.to_owned()]).unwrap();
    if expired {
        params.not_before = date_time_ymd(2000, 1, 1);
        params.not_after = date_time_ymd(2001, 1, 1);
    }
    let key = KeyPair::generate_for(if ml_dsa {
        &PKCS_ML_DSA_65
    } else {
        &PKCS_ECDSA_P256_SHA256
    })
    .unwrap();
    let cert = params.self_signed(&key).unwrap();
    Identity {
        cert: cert.der().to_vec(),
        key: key.serialize_der(),
    }
}

fn issued_identity(ml_dsa_ca: bool) -> (Identity, Identity) {
    let ca_key = KeyPair::generate_for(if ml_dsa_ca {
        &PKCS_ML_DSA_65
    } else {
        &PKCS_ECDSA_P256_SHA256
    })
    .unwrap();
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign];
    let ca = ca_params.self_signed(&ca_key).unwrap();
    let ca_key_der = ca_key.serialize_der();
    let issuer = rcgen::Issuer::new(ca_params, ca_key);
    let leaf_key = KeyPair::generate_for(&PKCS_ML_DSA_65).unwrap();
    let leaf = CertificateParams::new(vec!["localhost".into()])
        .unwrap()
        .signed_by(&leaf_key, &issuer)
        .unwrap();
    (
        Identity {
            cert: ca.der().to_vec(),
            key: ca_key_der,
        },
        Identity {
            cert: leaf.der().to_vec(),
            key: leaf_key.serialize_der(),
        },
    )
}

fn server_config(id: &Identity, profile: TlsProfile) -> rustls::ServerConfig {
    let provider = match profile {
        TlsProfile::Quantum => product_os_security::quantum_tls_provider(),
        TlsProfile::PublicCa => product_os_security::quantum_tls_public_ca_provider(),
        TlsProfile::Classical => product_os_security::classical_tls::classical_tls_provider(),
        #[cfg(feature = "mailbox_public_acme_tls")]
        TlsProfile::MailboxPublicAcme => {
            product_os_security::quantum_tls::mailbox_public_acme_tls_provider()
        }
    };
    rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![id.cert.clone().into()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(id.key.clone()).into(),
        )
        .unwrap()
}

async fn read_headers<S: AsyncRead + Unpin>(stream: &mut S) -> std::io::Result<Vec<u8>> {
    let mut headers = Vec::new();
    while !headers.ends_with(b"\r\n\r\n") && headers.len() < 16384 {
        headers.push(stream.read_u8().await?);
    }
    Ok(headers)
}

async fn serve_http<S: AsyncRead + AsyncWrite + Unpin>(mut stream: S) {
    while read_headers(&mut stream).await.is_ok() {
        if stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 10\r\n\r\ndata: ok\n\n").await.is_err() {
            break;
        }
    }
}

struct Server {
    address: SocketAddr,
    groups: mpsc::UnboundedReceiver<rustls::NamedGroup>,
    task: JoinHandle<()>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn start_server(id: &Identity, profile: TlsProfile, websocket: bool) -> Server {
    start_server_with_config(server_config(id, profile), websocket).await
}

async fn start_server_with_config(config: rustls::ServerConfig, websocket: bool) -> Server {
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (groups, received) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let acceptor = acceptor.clone();
            let groups = groups.clone();
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(socket).await {
                    if let Some(group) = stream.get_ref().1.negotiated_key_exchange_group() {
                        let _ = groups.send(group.name());
                    }
                    #[cfg(feature = "websocket")]
                    if websocket {
                        use futures_util::{SinkExt, StreamExt};
                        if let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await {
                            if let Some(Ok(message)) = ws.next().await {
                                let _ = ws.send(message).await;
                            }
                        }
                        return;
                    }
                    let _ = websocket;
                    serve_http(stream).await;
                }
            });
        }
    });
    Server {
        address,
        groups: received,
        task,
    }
}

fn client(profile: TlsProfile, roots: &[&Identity]) -> HttpClient {
    let mut builder = HttpClient::builder()
        .https_only(true)
        .tls_profile(profile)
        .custom_roots_only()
        .timeout(Duration::from_secs(5));
    for root in roots {
        builder = builder.add_root_certificate(root.cert.clone());
    }
    builder.build().unwrap()
}
fn url(server: &Server) -> String {
    format!("https://localhost:{}/", server.address.port())
}

#[tokio::test]
async fn profiles_negotiate_and_reject_incompatible_peers() {
    let classical = identity("localhost", false, false);
    let strict = identity("localhost", true, false);
    let mut classical_server = start_server(&classical, TlsProfile::Classical, false).await;
    let mut hybrid_server = start_server(&classical, TlsProfile::PublicCa, false).await;
    let mut strict_server = start_server(&strict, TlsProfile::Quantum, false).await;
    for (profile, server, root) in [
        (TlsProfile::Classical, &mut classical_server, &classical),
        (TlsProfile::PublicCa, &mut hybrid_server, &classical),
        (TlsProfile::Quantum, &mut strict_server, &strict),
    ] {
        let response = client(profile, &[root])
            .get(url(server))
            .send()
            .await
            .unwrap();
        let info = response.tls_info().expect("negotiated TLS metadata");
        assert_eq!(info.version, rustls::ProtocolVersion::TLSv1_3);
        let group = server.groups.recv().await.unwrap();
        assert_eq!(info.key_exchange_group, Some(group));
        match profile {
            TlsProfile::Classical => assert!(matches!(
                group,
                rustls::NamedGroup::X25519
                    | rustls::NamedGroup::secp256r1
                    | rustls::NamedGroup::secp384r1
            )),
            _ => assert_eq!(group, rustls::NamedGroup::X25519MLKEM768),
        }
        assert_eq!(response.text().await.unwrap(), "data: ok\n\n");
    }
    assert!(client(TlsProfile::PublicCa, &[&classical])
        .get(url(&classical_server))
        .send()
        .await
        .is_err());
    assert!(client(TlsProfile::Quantum, &[&classical])
        .get(url(&hybrid_server))
        .send()
        .await
        .is_err());
    assert!(client(TlsProfile::Quantum, &[&classical])
        .get(url(&classical_server))
        .send()
        .await
        .is_err());
}

#[tokio::test]
async fn every_profile_rejects_invalid_certificates() {
    for profile in [
        TlsProfile::Classical,
        TlsProfile::PublicCa,
        TlsProfile::Quantum,
    ] {
        let ml_dsa = matches!(profile, TlsProfile::Quantum);
        let valid = identity("localhost", ml_dsa, false);
        let other = identity("localhost", ml_dsa, false);
        let expired = identity("localhost", ml_dsa, true);
        let wrong_name = identity("other.example", ml_dsa, false);
        let valid_server = start_server(&valid, profile, false).await;
        let expired_server = start_server(&expired, profile, false).await;
        let wrong_server = start_server(&wrong_name, profile, false).await;
        assert!(
            client(profile, &[&other])
                .get(url(&valid_server))
                .send()
                .await
                .is_err(),
            "untrusted"
        );
        assert!(
            client(profile, &[&expired])
                .get(url(&expired_server))
                .send()
                .await
                .is_err(),
            "expired"
        );
        assert!(
            client(profile, &[&wrong_name])
                .get(url(&wrong_server))
                .send()
                .await
                .is_err(),
            "hostname"
        );
        assert!(
            client(profile, &[&valid])
                .get(url(&valid_server))
                .send()
                .await
                .is_ok(),
            "valid custom root"
        );
    }
}

#[tokio::test]
async fn strict_profile_checks_issuer_signature_algorithms() {
    let (quantum_ca, quantum_leaf) = issued_identity(true);
    let (classical_ca, classical_leaf) = issued_identity(false);
    let quantum_server = start_server(&quantum_leaf, TlsProfile::Quantum, false).await;
    let classical_issuer_server =
        start_server(&classical_leaf, TlsProfile::Quantum, false).await;
    assert!(client(TlsProfile::Quantum, &[&quantum_ca])
        .get(url(&quantum_server))
        .send()
        .await
        .is_ok());
    assert!(client(TlsProfile::Quantum, &[&classical_ca])
        .get(url(&classical_issuer_server))
        .send()
        .await
        .is_err());
    assert!(client(TlsProfile::PublicCa, &[&classical_ca])
        .get(url(&classical_issuer_server))
        .send()
        .await
        .is_ok());
}

async fn tunnel(mut incoming: tokio_rustls::server::TlsStream<TcpStream>) {
    let Ok(headers) = read_headers(&mut incoming).await else {
        return;
    };
    let text = String::from_utf8_lossy(&headers);
    let Some(authority) = text.split_whitespace().nth(1) else {
        return;
    };
    assert!(text.starts_with("CONNECT "));
    let Ok(mut upstream) = TcpStream::connect(authority).await else {
        return;
    };
    if incoming
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await
        .is_ok()
    {
        let _ = tokio::io::copy_bidirectional(&mut incoming, &mut upstream).await;
    }
}

#[tokio::test]
async fn https_proxy_and_destination_use_independent_profiles() {
    let proxy_id = identity("localhost", false, false);
    let destination_id = identity("localhost", true, false);
    let destination = start_server(&destination_id, TlsProfile::Quantum, false).await;
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = proxy.local_addr().unwrap().port();
    let acceptor = TlsAcceptor::from(Arc::new(server_config(&proxy_id, TlsProfile::Classical)));
    let task = tokio::spawn(async move {
        loop {
            let (socket, _) = proxy.accept().await.unwrap();
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(socket).await {
                    let group = stream
                        .get_ref()
                        .1
                        .negotiated_key_exchange_group()
                        .unwrap()
                        .name();
                    assert_ne!(group, rustls::NamedGroup::X25519MLKEM768);
                    tunnel(stream).await;
                }
            });
        }
    });
    let proxy_url = format!("https://localhost:{port}");
    let make_client = |separate| {
        let builder = HttpClient::builder()
            .https_only(true)
            .tls_profile(TlsProfile::Quantum)
            .custom_roots_only()
            .add_root_certificate(proxy_id.cert.clone())
            .add_root_certificate(destination_id.cert.clone())
            .timeout(Duration::from_secs(5))
            .proxy(Protocol::HTTPS, proxy_url.clone());
        let builder = if separate {
            builder.proxy_tls_profile(TlsProfile::Classical)
        } else {
            builder
        };
        builder.build().unwrap()
    };
    assert!(make_client(false)
        .get(url(&destination))
        .send()
        .await
        .is_err());
    let response = make_client(true)
        .get(url(&destination))
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.tls_info().unwrap().key_exchange_group,
        Some(rustls::NamedGroup::X25519MLKEM768)
    );
    assert_eq!(response.text().await.unwrap(), "data: ok\n\n");
    #[cfg(feature = "sse")]
    {
        use futures_util::StreamExt;
        let mut events = make_client(true)
            .subscribe_sse(&url(&destination), Default::default())
            .unwrap();
        assert_eq!(events.next().await.unwrap().unwrap().data, "ok");
        assert!(events.next().await.is_none());
    }
    #[cfg(feature = "websocket")]
    {
        use product_os_request::{
            websocket::{connect_websocket, Message, WebSocketOptions},
            ProductOSRequester,
        };
        let socket_server = start_server(&destination_id, TlsProfile::Quantum, true).await;
        let mut requester = ProductOSRequester::new();
        requester.add_trusted_certificate_der(proxy_id.cert.clone());
        requester.add_trusted_certificate_der(destination_id.cert.clone());
        requester.set_proxy(Some((Protocol::HTTPS, proxy_url.clone())));
        requester.set_proxy_tls_profile(Some(TlsProfile::Classical));
        let (mut socket, metadata) = connect_websocket(
            &format!("wss://localhost:{}/", socket_server.address.port()),
            &requester,
            WebSocketOptions::default(),
        )
        .await
        .unwrap();
        assert_eq!(
            metadata.tls_info.unwrap().key_exchange_group,
            Some(rustls::NamedGroup::X25519MLKEM768)
        );
        socket.send(Message::text("proxy")).await.unwrap();
        assert_eq!(socket.recv().await.unwrap(), Some(Message::text("proxy")));
    }
    task.abort();
}

#[tokio::test]
async fn concurrent_profiles_keep_independent_pools() {
    let id = identity("localhost", false, false);
    // This test server accepts both groups at the same origin.
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![id.cert.clone().into()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(id.key.clone()).into(),
    )
    .unwrap();
    let mut server = start_server_with_config(config, false).await;
    let classical = client(TlsProfile::Classical, &[&id]);
    let hybrid = client(TlsProfile::PublicCa, &[&id]);
    let (a, b) = tokio::join!(
        classical.get(url(&server)).send(),
        hybrid.get(url(&server)).send()
    );
    let a = a.unwrap();
    let b = b.unwrap();
    let a_info = a.tls_info().unwrap();
    let b_info = b.tls_info().unwrap();
    assert_ne!(
        a_info.key_exchange_group,
        Some(rustls::NamedGroup::X25519MLKEM768)
    );
    assert_eq!(
        b_info.key_exchange_group,
        Some(rustls::NamedGroup::X25519MLKEM768)
    );
    a.text().await.unwrap();
    b.text().await.unwrap();
    let (a, b) = tokio::join!(
        classical.get(url(&server)).send(),
        hybrid.get(url(&server)).send()
    );
    assert_eq!(a.unwrap().tls_info(), Some(a_info));
    assert_eq!(b.unwrap().tls_info(), Some(b_info));
    server.groups.recv().await.unwrap();
    server.groups.recv().await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), server.groups.recv())
            .await
            .is_err(),
        "pools should reuse their own connections"
    );
}

#[cfg(feature = "sse")]
#[tokio::test]
async fn sse_uses_each_selected_profile() {
    use futures_util::StreamExt;
    for profile in [
        TlsProfile::Classical,
        TlsProfile::PublicCa,
        TlsProfile::Quantum,
    ] {
        let id = identity(
            "localhost",
            matches!(profile, TlsProfile::Quantum),
            false,
        );
        let server = start_server(&id, profile, false).await;
        let mut events = client(profile, &[&id])
            .subscribe_sse(&url(&server), Default::default())
            .unwrap();
        assert_eq!(events.next().await.unwrap().unwrap().data, "ok");
        assert!(events.next().await.is_none());
    }
}

#[cfg(feature = "websocket")]
#[tokio::test]
async fn wss_exposes_negotiated_tls_for_each_profile() {
    use product_os_request::{
        websocket::{connect_websocket, Message, WebSocketOptions},
        ProductOSRequester,
    };
    for profile in [
        TlsProfile::Classical,
        TlsProfile::PublicCa,
        TlsProfile::Quantum,
    ] {
        let id = identity(
            "localhost",
            matches!(profile, TlsProfile::Quantum),
            false,
        );
        let server = start_server(&id, profile, true).await;
        let mut requester = ProductOSRequester::new();
        requester.set_tls_profile(profile);
        requester.add_trusted_certificate_der(id.cert);
        let (mut socket, metadata) = connect_websocket(
            &format!("wss://localhost:{}/", server.address.port()),
            &requester,
            WebSocketOptions::default(),
        )
        .await
        .unwrap();
        let info = metadata.tls_info.unwrap();
        assert_eq!(info.version, rustls::ProtocolVersion::TLSv1_3);
        if !matches!(profile, TlsProfile::Classical) {
            assert_eq!(
                info.key_exchange_group,
                Some(rustls::NamedGroup::X25519MLKEM768)
            );
        }
        socket.send(Message::text("hello")).await.unwrap();
        assert_eq!(socket.recv().await.unwrap(), Some(Message::text("hello")));
    }
}
