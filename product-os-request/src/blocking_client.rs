//! Synchronous access to the managed HTTP transport.
//!
//! Requests run on a shared Tokio runtime. Calls block the calling thread, so
//! async applications should use their blocking executor for these operations.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};
use std::future::Future;
use std::io::{self, Read};
use std::sync::{mpsc, OnceLock};

use serde::{de::DeserializeOwned, Serialize};
use tokio::runtime::Runtime;

pub use crate::http_client::{header, HeaderMap, HeaderName, HeaderValue, Method, Url};
use crate::http_client::{
    HttpClient, HttpClientBuilder, HttpError, HttpRequestBuilder, HttpResponse,
};
use crate::StatusCode;

fn run<F, T>(future: F) -> Result<T, HttpError>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    static RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();
    let runtime = RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(|_| HttpError::InvalidRequest)?;
    let (sender, receiver) = mpsc::sync_channel(1);
    runtime.spawn(async move {
        let _ = sender.send(future.await);
    });
    receiver.recv().map_err(|_| HttpError::InvalidRequest)
}

/// A synchronous client using the same TLS and transport policies as `HttpClient`.
#[derive(Clone, Debug)]
pub struct Client(HttpClient);

impl Client {
    /// Construct a client with the managed defaults.
    pub fn new() -> Self {
        Self(HttpClient::new())
    }

    /// Configure a client.
    pub fn builder() -> ClientBuilder {
        ClientBuilder(HttpClient::builder())
    }

    /// Wrap a configured managed client.
    pub fn from_client(client: HttpClient) -> Self {
        Self(client)
    }

    /// Begin a request.
    pub fn request(&self, method: Method, url: impl AsRef<str>) -> RequestBuilder {
        RequestBuilder(self.0.request(method, url))
    }

    /// Begin a GET request.
    pub fn get(&self, url: impl AsRef<str>) -> RequestBuilder {
        RequestBuilder(self.0.get(url))
    }

    /// Begin a POST request.
    pub fn post(&self, url: impl AsRef<str>) -> RequestBuilder {
        RequestBuilder(self.0.post(url))
    }

    /// Begin a PUT request.
    pub fn put(&self, url: impl AsRef<str>) -> RequestBuilder {
        RequestBuilder(self.0.put(url))
    }

    /// Begin a DELETE request.
    pub fn delete(&self, url: impl AsRef<str>) -> RequestBuilder {
        RequestBuilder(self.0.delete(url))
    }
}

/// Configuration for a synchronous client.
pub struct ClientBuilder(HttpClientBuilder);

impl ClientBuilder {
    /// Opt in to UDP tunneling through the configured proxy.
    #[cfg(feature = "http3")]
    pub fn http3_proxy_mode(self, mode: crate::Http3ProxyMode) -> Self {
        Self(self.0.http3_proxy_mode(mode))
    }
    /// Select the same transport policy as the asynchronous client.
    #[cfg(feature = "http3")]
    pub fn transport_policy(self, policy: crate::HttpTransportPolicy) -> Self {
        Self(self.0.transport_policy(policy))
    }

    /// Configure a QUIC address for an HTTPS origin.
    #[cfg(feature = "http3")]
    pub fn http3_endpoint(self, origin: &str, address: std::net::SocketAddr) -> Self {
        Self(self.0.http3_endpoint(origin, address))
    }
    /// Select the Product OS TLS authentication policy.
    pub fn tls_profile(self, profile: crate::TlsProfile) -> Self {
        Self(self.0.tls_profile(profile))
    }

    /// Resolve system and environment proxy rules per destination.
    #[cfg(feature = "system_proxy")]
    pub fn system_proxy(self) -> Self {
        Self(self.0.system_proxy())
    }
    /// Limit idle connections retained per host.
    pub fn max_idle_per_host(self, limit: usize) -> Self {
        Self(self.0.max_idle_per_host(limit))
    }
    /// Require HTTPS.
    pub fn https_only(self, enabled: bool) -> Self {
        Self(self.0.https_only(enabled))
    }
    /// Set the total request deadline.
    pub fn timeout(self, timeout: std::time::Duration) -> Self {
        Self(self.0.timeout(timeout))
    }
    /// Set the connection deadline.
    pub fn connect_timeout(self, timeout: std::time::Duration) -> Self {
        Self(self.0.connect_timeout(timeout))
    }
    /// Set redirect handling.
    pub fn redirect(self, policy: crate::RedirectPolicy) -> Self {
        Self(self.0.redirect(policy))
    }
    /// Set an explicit proxy.
    pub fn proxy(self, protocol: crate::Protocol, address: String) -> Self {
        Self(self.0.proxy(protocol, address))
    }
    /// Add a DER-encoded trust anchor.
    pub fn add_root_certificate(self, certificate: Vec<u8>) -> Self {
        Self(self.0.add_root_certificate(certificate))
    }
    /// Set the user agent.
    pub fn user_agent(self, value: &str) -> Self {
        Self(self.0.user_agent(value))
    }
    /// Build the client.
    pub fn build(self) -> Result<Client, HttpError> {
        build(self.0)
    }
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

/// A request configured for synchronous execution.
pub struct RequestBuilder(HttpRequestBuilder);

impl RequestBuilder {
    /// Set a request deadline.
    pub fn timeout(self, timeout: std::time::Duration) -> Self {
        Self(self.0.timeout(timeout))
    }

    /// Add a header.
    pub fn header(self, name: impl AsRef<str>, value: impl AsRef<[u8]>) -> Self {
        Self(self.0.header(name, value))
    }

    /// Add headers.
    pub fn headers(self, headers: HeaderMap) -> Self {
        Self(self.0.headers(headers))
    }

    /// Set bearer authentication.
    pub fn bearer_auth(self, token: impl std::fmt::Display) -> Self {
        Self(self.0.bearer_auth(token))
    }

    /// Set URL-encoded query parameters.
    pub fn query<T: Serialize + ?Sized>(self, query: &T) -> Self {
        Self(self.0.query(query))
    }

    /// Set a JSON body.
    pub fn json<T: Serialize + ?Sized>(self, value: &T) -> Self {
        Self(self.0.json(value))
    }

    /// Set a request body.
    pub fn body(self, body: impl AsRef<[u8]>) -> Self {
        Self(self.0.body(body))
    }

    /// Send the request and wait for response headers.
    pub fn send(self) -> Result<Response, HttpError> {
        run(self.0.send())?.map(|response| Response {
            response: Some(response),
            pending: std::io::Cursor::new(Vec::new()),
        })
    }
}

/// A response whose body is read on demand.
pub struct Response {
    response: Option<HttpResponse>,
    pending: std::io::Cursor<Vec<u8>>,
}

impl Response {
    /// Return the response status.
    pub fn status(&self) -> StatusCode {
        self.response.as_ref().expect("response available").status()
    }

    /// Return the response headers.
    pub fn headers(&self) -> &HeaderMap {
        self.response
            .as_ref()
            .expect("response available")
            .headers()
    }

    /// Return the negotiated HTTP version.
    pub fn version(&self) -> Option<crate::Version> {
        self.response.as_ref().and_then(HttpResponse::version)
    }

    /// Return the declared response length when known.
    pub fn content_length(&self) -> Option<u64> {
        self.response
            .as_ref()
            .and_then(HttpResponse::content_length)
    }

    /// Reject 4xx and 5xx responses.
    pub fn error_for_status(self) -> Result<Self, HttpError> {
        let status = self.status();
        if status.is_client_error() || status.is_server_error() {
            Err(HttpError::Status(status))
        } else {
            Ok(self)
        }
    }

    /// Read the response as text.
    pub fn text(mut self) -> Result<String, HttpError> {
        let response = self.response.take().ok_or(HttpError::InvalidRequest)?;
        run(response.text())?
    }

    /// Read the response body as bytes.
    pub fn bytes(mut self) -> Result<Vec<u8>, HttpError> {
        let response = self.response.take().ok_or(HttpError::InvalidRequest)?;
        Ok(run(response.bytes())??.to_vec())
    }

    /// Decode the response as JSON.
    pub fn json<T: DeserializeOwned>(mut self) -> Result<T, HttpError> {
        let response = self.response.take().ok_or(HttpError::InvalidRequest)?;
        let bytes = run(response.bytes())??;
        serde_json::from_slice(&bytes).map_err(|_| HttpError::Data)
    }
}

impl Read for Response {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        loop {
            let count = self.pending.read(buffer)?;
            if count != 0 {
                return Ok(count);
            }
            let Some(mut response) = self.response.take() else {
                return Ok(0);
            };
            let (response, chunk) = run(async move {
                let chunk = response.chunk().await;
                (response, chunk)
            })
            .map_err(io::Error::other)?;
            match chunk.map_err(io::Error::other)? {
                Some(chunk) => {
                    self.response = Some(response);
                    self.pending = io::Cursor::new(chunk.to_vec());
                }
                None => return Ok(0),
            }
        }
    }
}

/// Configure the managed client before wrapping it.
pub fn build(builder: HttpClientBuilder) -> Result<Client, HttpError> {
    builder.build().map(Client)
}
