//! Direct and explicit proxy routes for the Hyper transport.

use crate::protocol::{Protocol, ProxyEndpoint};
use alloc::{boxed::Box, format, string::String, vec};
use hyper::rt::{Read, ReadBufCursor, Write};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder, MaybeHttpsStream};
use hyper_util::client::legacy::connect::{
    dns::Name,
    proxy::{SocksV5, Tunnel},
    Connected, Connection, HttpConnector,
};
use hyper_util::rt::TokioIo;
use product_os_http::Uri;
use std::{
    future::Future,
    io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    task::{Context, Poll},
};
use tokio::net::TcpStream;
use tower::{Service, ServiceExt};

type Plain = TokioIo<TcpStream>;
type ProxyTls = MaybeHttpsStream<Plain>;
type BoxError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug)]
struct ProxyRouteError(crate::ProxyError);

impl std::fmt::Display for ProxyRouteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("proxy route failed")
    }
}

impl std::error::Error for ProxyRouteError {}

fn proxy_failure(_: impl Sized) -> BoxError {
    Box::new(ProxyRouteError(crate::ProxyError::Negotiation))
}

fn proxy_connection_failure(_: impl Sized) -> BoxError {
    Box::new(ProxyRouteError(crate::ProxyError::Connection))
}

pub(crate) fn proxy_failure_kind(
    error: &(dyn std::error::Error + 'static),
) -> Option<crate::ProxyError> {
    let mut current = Some(error);
    for _ in 0..12 {
        let Some(error) = current else { break };
        if let Some(error) = error.downcast_ref::<ProxyRouteError>() {
            return Some(error.0);
        }
        current = error
            .downcast_ref::<io::Error>()
            .and_then(io::Error::get_ref)
            .map(|inner| inner as &(dyn std::error::Error + 'static))
            .or_else(|| error.source());
    }
    None
}

#[derive(Clone)]
pub(crate) enum RouteConnector {
    Direct(HttpConnector),
    Pinned {
        connector: HttpConnector<PinnedResolver>,
        hostname: String,
        destination: SocketAddr,
    },
    Http {
        tunnel: Tunnel<HttpConnector>,
        forward: HttpConnector,
        address: Uri,
    },
    Https {
        tunnel: Tunnel<HttpsConnector<HttpConnector>>,
        forward: HttpsConnector<HttpConnector>,
        address: Uri,
    },
    #[cfg(feature = "websocket")]
    HttpTunnel(Tunnel<HttpConnector>),
    #[cfg(feature = "websocket")]
    HttpsTunnel(Tunnel<HttpsConnector<HttpConnector>>),
    Socks(SocksV5<HttpConnector>),
}

#[derive(Clone)]
pub(crate) struct PinnedResolver {
    hostname: String,
    destination: SocketAddr,
}

impl Service<Name> for PinnedResolver {
    type Response = std::vec::IntoIter<SocketAddr>;
    type Error = io::Error;
    type Future = std::future::Ready<Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, name: Name) -> Self::Future {
        let result = if name.as_str().eq_ignore_ascii_case(&self.hostname) {
            Ok(vec![self.destination].into_iter())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "DNS pin mismatch",
            ))
        };
        std::future::ready(result)
    }
}

impl RouteConnector {
    // WebSocket upgrades need a byte tunnel even for a cleartext destination.
    #[cfg(feature = "websocket")]
    pub(crate) fn tunnel_all(self) -> Self {
        match self {
            Self::Http { tunnel, .. } => Self::HttpTunnel(tunnel),
            Self::Https { tunnel, .. } => Self::HttpsTunnel(tunnel),
            route => route,
        }
    }

    pub(crate) fn new(
        http: HttpConnector,
        tls: rustls::ClientConfig,
        proxy: Option<&ProxyEndpoint>,
        pin: Option<&(String, SocketAddr)>,
        connect_timeout: core::time::Duration,
    ) -> Result<Self, &'static str> {
        if let Some((hostname, destination)) = pin {
            if proxy.is_some() {
                return Err("DNS pinning cannot use a proxy");
            }
            let hostname = hostname.trim_matches(['[', ']']).to_ascii_lowercase();
            if hostname.is_empty() || destination.port() == 0 {
                return Err("invalid DNS pin");
            }
            if hostname
                .parse::<IpAddr>()
                .is_ok_and(|ip| ip != destination.ip())
            {
                return Err("IP literal does not match DNS pin");
            }
            let mut connector = HttpConnector::new_with_resolver(PinnedResolver {
                hostname: hostname.clone(),
                destination: *destination,
            });
            connector.enforce_http(false);
            connector.set_connect_timeout(Some(connect_timeout));
            return Ok(Self::Pinned {
                connector,
                hostname,
                destination: *destination,
            });
        }
        let Some(proxy) = proxy else {
            return Ok(Self::Direct(http));
        };
        let scheme = if proxy.protocol == Protocol::HTTPS {
            "https"
        } else {
            "http"
        };
        let address: Uri = format!("{scheme}://{}", proxy.authority)
            .parse()
            .map_err(|_| "invalid proxy address")?;
        if proxy.protocol == Protocol::SOCKS5 {
            let mut connector = SocksV5::new(address, http).local_dns(false);
            if let Some((user, password)) = &proxy.credentials {
                connector = connector.with_auth(user.clone(), password.clone());
            }
            return Ok(Self::Socks(connector));
        }
        let auth = proxy.http_authorization()?;
        if proxy.protocol == Protocol::HTTPS {
            // CONNECT is HTTP/1.1 even when the destination negotiates HTTP/2.
            let tls = HttpsConnectorBuilder::new()
                .with_tls_config(tls)
                .https_only()
                .enable_http1()
                .wrap_connector(http);
            let mut connector = Tunnel::new(address.clone(), tls.clone());
            if let Some(auth) = auth {
                connector = connector.with_auth(auth);
            }
            Ok(Self::Https {
                tunnel: connector,
                forward: tls,
                address,
            })
        } else {
            let mut connector = Tunnel::new(address.clone(), http.clone());
            if let Some(auth) = auth {
                connector = connector.with_auth(auth);
            }
            Ok(Self::Http {
                tunnel: connector,
                forward: http,
                address,
            })
        }
    }
}

pub(crate) enum RouteStream {
    Plain(Plain, bool),
    Tls(ProxyTls, bool),
}

impl Connection for RouteStream {
    fn connected(&self) -> Connected {
        match self {
            Self::Plain(stream, forward) => stream.connected().proxy(*forward),
            Self::Tls(stream, forward) => stream.connected().proxy(*forward),
        }
    }
}

impl Read for RouteStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream, _) => Pin::new(stream).poll_read(cx, buf),
            Self::Tls(stream, _) => Pin::new(stream).poll_read(cx, buf),
        }
    }
}

impl Write for RouteStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(stream, _) => Pin::new(stream).poll_write(cx, buf),
            Self::Tls(stream, _) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream, _) => Pin::new(stream).poll_flush(cx),
            Self::Tls(stream, _) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream, _) => Pin::new(stream).poll_shutdown(cx),
            Self::Tls(stream, _) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

// The proxy helpers default missing ports to 443. Supply the destination's actual port.
fn tunnel_destination(uri: Uri) -> Result<Uri, BoxError> {
    let host = uri
        .host()
        .ok_or_else(|| io::Error::other("missing destination host"))?;
    let port = uri
        .port_u16()
        .unwrap_or(if uri.scheme_str() == Some("https") {
            443
        } else {
            80
        });
    format!("{}://{host}:{port}/", uri.scheme_str().unwrap_or("http"))
        .parse()
        .map_err(Into::into)
}

impl Service<Uri> for RouteConnector {
    type Response = RouteStream;
    type Error = BoxError;
    type Future = Pin<Box<dyn Future<Output = Result<RouteStream, BoxError>> + Send>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), BoxError>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, destination: Uri) -> Self::Future {
        let route = self.clone();
        Box::pin(async move {
            let forward_http = destination.scheme_str() == Some("http");
            match route {
                Self::Pinned {
                    connector,
                    hostname,
                    destination: pinned,
                } => {
                    let host = destination.host().unwrap_or("").trim_matches(['[', ']']);
                    let port = destination.port_u16().unwrap_or(
                        if destination.scheme_str() == Some("https") {
                            443
                        } else {
                            80
                        },
                    );
                    if !host.eq_ignore_ascii_case(&hostname) || port != pinned.port() {
                        return Err(Box::new(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "destination does not match DNS pin",
                        )) as BoxError);
                    }
                    connector
                        .oneshot(destination)
                        .await
                        .map(|stream| RouteStream::Plain(stream, false))
                        .map_err(Into::into)
                }
                Self::Direct(connector) => connector
                    .oneshot(destination)
                    .await
                    .map(|stream| RouteStream::Plain(stream, false))
                    .map_err(Into::into),
                Self::Http {
                    forward, address, ..
                } if forward_http => forward
                    .oneshot(address)
                    .await
                    .map(|stream| RouteStream::Plain(stream, true))
                    .map_err(proxy_connection_failure),
                Self::Https {
                    forward, address, ..
                } if forward_http => forward
                    .oneshot(address)
                    .await
                    .map(|stream| RouteStream::Tls(stream, true))
                    .map_err(proxy_connection_failure),
                Self::Http {
                    tunnel: connector, ..
                } => connector
                    .oneshot(tunnel_destination(destination)?)
                    .await
                    .map(|stream| RouteStream::Plain(stream, false))
                    .map_err(proxy_failure),
                Self::Https {
                    tunnel: connector, ..
                } => connector
                    .oneshot(tunnel_destination(destination)?)
                    .await
                    .map(|stream| RouteStream::Tls(stream, false))
                    .map_err(proxy_failure),
                #[cfg(feature = "websocket")]
                Self::HttpTunnel(connector) => connector
                    .oneshot(tunnel_destination(destination)?)
                    .await
                    .map(|stream| RouteStream::Plain(stream, false))
                    .map_err(proxy_failure),
                #[cfg(feature = "websocket")]
                Self::HttpsTunnel(connector) => connector
                    .oneshot(tunnel_destination(destination)?)
                    .await
                    .map(|stream| RouteStream::Tls(stream, false))
                    .map_err(proxy_failure),
                Self::Socks(connector) => connector
                    .oneshot(tunnel_destination(destination)?)
                    .await
                    .map(|stream| RouteStream::Plain(stream, false))
                    .map_err(proxy_failure),
            }
        })
    }
}
