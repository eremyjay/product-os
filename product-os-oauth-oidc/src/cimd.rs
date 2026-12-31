Warning: truncated output (original token count: 20009)
Total output lines: 2123

//! OAuth Client ID Metadata Document (CIMD) resolution.
//!
//! The URL supplied as `client_id` is treated as an exact identifier. Metadata
//! is fetched only from HTTPS, redirects are rejected, and DNS is pinned to a
//! validated public address for the request to prevent rebinding between the
//! safety check and connection.

use async_trait::async_trait;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::net::lookup_host;
use url::Url;

const MAX_DOCUMENT_BYTES: usize = 5 * 1024;
const MAX_DNS_ANSWERS: usize = 16;
const MAX_CONCURRENT_FETCHES: usize = 16;
const FETCH_ADMISSION_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_FETCH_DURATION: Duration = Duration::from_secs(6);
const MAX_CACHE_ENTRIES: usize = 512;
const MAX_CACHE_AGE: Duration = Duration::from_secs(3600);
const DEFAULT_CACHE_AGE: Duration = Duration::from_secs(300);
const MAX_STALE_AGE: Duration = Duration::from_secs(900);

/// The supported, presentation-safe subset of a CIMD document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CimdClientMetadata {
    /// Exact HTTPS URL used as OAuth `client_id`.
    pub client_id: String,
    /// Display name shown on the authorization consent page.
    pub client_name: Option<String>,
    /// Exact redirect URI allowlist.
    pub redirect_uris: Vec<String>,
    /// Advertised grant types.
    #[serde(default = "default_grant_types")]
    pub grant_types: Vec<String>,
    /// Advertised response types.
    #[serde(default = "default_response_types")]
    pub response_types: Vec<String>,
    /// Client token endpoint authentication method.
    pub token_endpoint_auth_method: Option<String>,
    /// Client token endpoint authentication methods supported.
    pub token_endpoint_auth_methods_supported: Option<Vec<String>>,
    /// Optional publisher URL. Treat as untrusted presentation data.
    pub client_uri: Option<String>,
    /// Optional policy URL. Treat as untrusted presentation data.
    pub policy_uri: Option<String>,
    /// Optional terms URL. Treat as untrusted presentation data.
    pub tos_uri: Option<String>,
    /// Optional software identity.
    pub software_id: Option<String>,
    /// Optional software version.
    pub software_version: Option<String>,
    /// Public client metadata documents must not include shared secrets.
    #[serde(skip)]
    client_secret_present: bool,
}

fn default_grant_types() -> Vec<String> {
    vec!["authorization_code".to_string()]
}

fn default_response_types() -> Vec<String> {
    vec!["code".to_string()]
}

/// A validated client identifier and metadata pair.
#[derive(Debug, Clone)]
pub struct ResolvedCimdClient {
    /// Parsed and validated client metadata.
    pub metadata: CimdClientMetadata,
    /// Hostname from the exact client identifier URL.
    pub hostname: String,
    /// Suggested cache lifetime, already bounded by the resolver policy.
    pub max_age: Duration,
}

/// Fetch CIMD documents. Custom implementations must preserve the same SSRF,
/// redirect, timeout, and body-size protections as the default implementation.
#[async_trait]
pub trait CimdDocumentFetcher: Send + Sync {
    /// Fetch a document from a validated URL and return JSON plus cache age.
    async fn fetch(&self, url: &Url) -> Result<(Vec<u8>, Duration), CimdError>;

    /// Fetch with an optional, payload-free cause for resolver diagnostics.
    /// Existing fetchers can use the default implementation.
    async fn fetch_with_cause(&self, url: &Url) -> Result<(Vec<u8>, Duration), CimdFetchFailure> {
        self.fetch(url).await.map_err(CimdFetchFailure::from)
    }
}

/// Safe categories for metadata retrieval failures. No URL or error text is retained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CimdFetchCause {
    /// DNS lookup exceeded its deadline.
    DnsTimeout,
    /// DNS lookup failed.
    DnsFailed,
    /// DNS returned no addresses.
    NoAddresses,
    /// DNS returned more addresses than permitted.
    TooManyAddresses,
    /// A resolved address failed the public destination policy.
    PrivateAddress,
    /// The configured TLS provider was unavailable.
    TlsProviderUnavailable,
    /// The HTTP client could not be built.
    ClientBuildFailed,
    /// The HTTP request or response timed out.
    RequestTimeout,
    /// The client could not connect to the pinned destination.
    ConnectFailed,
    /// The HTTP request failed for another reason.
    RequestFailed,
    /// Reading the response body failed.
    BodyReadFailed,
    /// The document exceeded the size limit.
    DocumentTooLarge,
    /// The response status was not accepted.
    HttpStatus,
    /// The response media type was not accepted.
    ContentType,
}

impl CimdFetchCause {
    /// Stable category suitable for structured logs.
    pub fn code(self) -> &'static str {
        match self {
            Self::DnsTimeout => "dns_timeout",
            Self::DnsFailed => "dns_failed",
            Self::NoAddresses => "dns_no_addresses",
            Self::TooManyAddresses => "dns_too_many_addresses",
            Self::PrivateAddress => "destination_not_public",
            Self::TlsProviderUnavailable => "tls_provider_unavailable",
            Self::ClientBuildFailed => "client_build_failed",
            Self::RequestTimeout => "request_timeout",
            Self::ConnectFailed => "connect_failed",
            Self::RequestFailed => "request_failed",
            Self::BodyReadFailed => "body_read_failed",
            Self::DocumentTooLarge => "document_too_large",
            Self::HttpStatus => "http_status_rejected",
            Self::ContentType => "content_type_rejected",
        }
    }
}

/// Public resolver error plus an optional safe retrieval cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CimdFetchFailure {
    /// Error returned to the resolver caller.
    pub error: CimdError,
    /// Optional category that contains no remote data.
    pub cause: Option<CimdFetchCause>,
}

impl From<CimdError> for CimdFetchFailure {
    fn from(error: CimdError) -> Self {
        Self { error, cause: None }
    }
}

impl CimdFetchFailure {
    fn at(error: CimdError, cause: CimdFetchCause) -> Self {
        Self {
            error,
            cause: Some(cause),
        }
    }
}

/// CIMD resolver errors. Error messages intentionally avoid echoing document
/// bodies, credentials, or arbitrary remote response content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CimdError {
    /// The client identifier is not an acceptable CIMD URL.
    InvalidClientId,
    /// Name resolution or address safety validation failed.
    UnsafeDestination,
    /// Metadata could not be retrieved under the resolver policy.
    FetchFailed,
    /// A temporary network failure prevented fetching the metadata document.
    TemporarilyUnavailable,
    /// The metadata document is invalid or incompatible with policy.
    InvalidMetadata,
    /// The document's client_id did not exactly match the requested identifier.
    ClientIdMismatch,
}

impl CimdError {
    /// Stable, data-free rejection or failure category for consumer event policies.
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidClientId => "invalid_client_id",
            Self::UnsafeDestination => "unsafe_destination",
            Self::FetchFailed => "fetch_failed",
            Self::TemporarilyUnavailable => "temporarily_unavailable",
            Self::InvalidMetadata => "invalid_metadata",
            Self::ClientIdMismatch => "client_id_mismatch",
        }
    }
}

impl std::fmt::Display for CimdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            match self {
                Self::InvalidClientId => "invalid CIMD client identifier",
                Self::UnsafeDestination => "CIMD destination is not permitted",
                Self::FetchFailed => "CIMD metadata could not be retrieved",
                Self::TemporarilyUnavailable => "CIMD metadata is temporarily unavailable",
                Self::InvalidMetadata => "CIMD metadata is invalid or unsupported",
                Self::ClientIdMismatch => "CIMD client identifier does not match the document",
            }
        )
    }
}

impl std::error::Error for CimdError {}

#[derive(Clone)]
struct CachedMetadata {
    value: ResolvedCimdClient,
    expires_at: Instant,
}

/// CIMD resolver with bounded in-memory caching and a safe HTTP fetcher.
#[derive(Clone)]
pub struct CimdResolver {
    fetcher: Arc<dyn CimdDocumentFetcher>,
    cache: Arc<Mutex<HashMap<String, CachedMetadata>>>,
    fetch_slots: Arc<tokio::sync::Semaphore>,
    fetch_timeout: Duration,
    log_trace: product_os_log_trace::LogTrace,
}

impl Default for CimdResolver {
    fn default() -> Self {
        Self::new(Arc::new(SafeHttpCimdFetcher::default()))
    }
}

impl CimdResolver {
    /// Create a resolver with an injectable fetcher.
    pub fn new(fetcher: Arc<dyn CimdDocumentFetcher>) -> Self {
        Self {
            fetcher,
            cache: Arc::new(Mutex::new(HashMap::new())),
            fetch_slots: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_FETCHES)),
            fetch_timeout: MAX_FETCH_DURATION,
            log_trace: product_os_log_trace::LogTrace::noop(),
        }
    }

    /// Use public CA certificates for the specified exact CIMD client IDs.
    ///
    /// All other IDs retain the default quantum-only TLS policy. IDs must come from
    /// trusted application configuration. DNS validation, address pinning,
    /// certificate verification, and redirect restrictions still apply.
    #[cfg(feature = "cimd_public_ca")]
    pub fn with_public_ca_client_ids(
        client_ids: impl IntoIterator<Item = String>,
    ) -> Result<Self, CimdError> {
        let mut public_ca_ids = std::collections::HashSet::new();
        for id in client_ids {
            let url = validate_client_id(&id)?;
            if url.as_str() != id {
                return Err(CimdError::InvalidClientId);
            }
            public_ca_ids.insert(id);
        }
        Ok(Self::new(Arc::new(SafeHttpCimdFetcher {
            transport: Arc::new(ManagedCimdHttpTransport {
                public_ca_ids,
                ..Default::default()
            }),
        })))
    }

    /// Injects the consuming application's structured event hook.
    pub fn with_log_trace(mut self, log_trace: product_os_log_trace::LogTrace) -> Self {
        self.log_trace = log_trace;
        self
    }

    /// Resolve metadata, returning only validated documents.
    pub async fn resolve(&self, client_id: &str) -> Result<ResolvedCimdClient, CimdError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.oauth_oidc.resolve",
                    product_os_log_trace::spans::SpanKind::Client,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation = diagnostics::Resolution::new(&self.log_trace);
            let result = self.resolve_inner(client_id, &mut observation).await;
            observation.finish(&result);
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    async fn resolve_inner(
        &self,
        client_id: &str,
        observation: &mut diagnostics::Resolution<'_>,
    ) -> Result<ResolvedCimdClient, CimdError> {
        let url = validate_client_id(client_id)?;
        observation.stage = "cache_lookup";
        observation.cache_state = "miss";
        if let Ok(cache) = self.cache.lock() {
            if let Some(entry) = cache
                .get(client_id)
                .filter(|entry| entry.expires_at > Instant::now())
            {
                observation.cache_state = "fresh";
                observation.reason = Some("cache_hit");
                return Ok(entry.value.clone());
            }
        } else {
            observation.cache_state = "unavailable";
        }

        let cached = self
            .cache
            .lock()
            .ok()
            .and_then(|cache| cache.get(client_id).cloned());
        if let Some(entry) = &cached {
            observation.cache_state = if entry.expires_at > Instant::now() {
                "fresh"
            } else {
                "stale"
            };
        }
        observation.stage = "fetch_admission";
        let _fetch_slot = tokio::time::timeout(FETCH_ADMISSION_TIMEOUT, self.fetch_slots.acquire())
            .await
            .map_err(|_| {
                observation.reason = Some("fetch_slot_timeout");
                CimdError::TemporarilyUnavailable
            })?
            .map_err(|_| {
                observation.reason = Some("fetch_slots_closed");
                CimdError::TemporarilyUnavailable
            })?;
        observation.stage = "metadata_fetch";
        observation.timeout_ms = self.fetch_timeout.as_millis().min(u64::MAX as u128) as u64;
        let fetched =
            match tokio::time::timeout(self.fetch_timeout, self.fetcher.fetch_with_cause(&url))
                .await
            {
                Ok(result) => result,
                Err(_) => {
                    observation.reason = Some("fetch_timeout");
                    Err(CimdError::TemporarilyUnavailable.into())
                }
            };
        if let Err(failure) = &fetched {
            observation.cause_reason = failure.cause.map(CimdFetchCause::code);
        }
        let (bytes, server_age) = match fetched {
            Err(failure) if failure.error == CimdError::TemporarilyUnavailable => {
                if let Some(entry) =
                    cached.filter(|entry| entry.expires_at + MAX_STALE_AGE > Instant::now())
                {
                    observation.cause_reason = observation.cause_reason.or(Some(
                        observation.reason.unwrap_or("temporarily_unavailable"),
                    ));
                    observation.reason = Some(if entry.expires_at > Instant::now() {
                        "cache_fallback_used"
                    } else {
                        "stale_cache_used"
                    });
                    return Ok(entry.value);
                }
                return Err(CimdError::TemporarilyUnavailable);
            }
            Err(failure) => return Err(failure.error),
            Ok(result) => result,
        };
        observation.document_bytes = Some(bytes.len() as u64);
        observation.stage = "document_size";
        if bytes.len() > MAX_DOCUMENT_BYTES {
            return Err(CimdError::InvalidMetadata);
        }
        observation.stage = "json_decode";
        let mut document: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| CimdError::InvalidMetadata)?;
        observation.stage = "document_shape";
        let object = document.as_object_mut().ok_or(CimdError::InvalidMetadata)?;
        let client_secret_present =
            object.contains_key("client_secret") || object.contains_key("client_secret_expires_at");
        object.remove("client_secret");
        object.remove("client_secret_expires_at");
        observation.stage = "metadata_decode";
        let mut metadata: CimdClientMetadata =
            serde_json::from_value(document).map_err(|_| CimdError::InvalidMetadata)?;
        metadata.client_secret_present = client_secret_present;
        observation.stage = "client_id_match";
        if metadata.client_id != client_id {
            return Err(CimdError::ClientIdMismatch);
        }
        observation.stage = "metadata_validate";
        validate_metadata(client_id, &metadata).map_err(|cause| {
            observation.cause_reason = Some(cause);
            CimdError::InvalidMetadata
        })?;
        let max_age = server_age.min(MAX_CACHE_AGE);
        let resolved = ResolvedCimdClient {
            metadata,
            hostname: url.host_str().ok_or(CimdError::InvalidClientId)?.to_owned(),
            max_age,
        };
        observation.max_age_ms = Some(max_age.as_millis().min(u64::MAX as u128) as u64);
        observation.stage = "cache_write";
        observation.cache_write = "disabled";
        if !max_age.is_zero() {
            observation.cache_write = "unavailable";
            if let Ok(mut cache) = self.cache.lock() {
                cache.retain(|_, entry| entry.expires_at > Instant::now());
                if cache.len() >= MAX_CACHE_ENTRIES {
                    if let Some(oldest_key) = cache
                        .iter()
                        .min_by_key(|(_, entry)| entry.expires_at)
                        .map(|(key, _)| key.clone())
                    {
                        cache.remove(&oldest_key);
                    }
                }
                observation.cache_write = "stored";
                cache.insert(
                    client_id.to_owned(),
                    CachedMetadata {
                        value: resolved.clone(),
                        expires_at: Instant::now() + max_age,
                    },
                );
            }
        }
        Ok(resolved)
    }
}

/// Validate CIMD URL syntax without canonicalizing the client's identifier.
pub fn validate_client_id(client_id: &str) -> Result<Url, CimdError> {
    if client_id.len() > 2048 || !client_id.starts_with("https://") {
        return Err(CimdError::InvalidClientId);
    }
    let url = Url::parse(client_id).map_err(|_| CimdError::InvalidClientId)?;
    if url.as_str() != client_id
        || url.scheme() != "https"
        || url.username() != ""
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() == "/"
        || url.path_segments().is_none()
    {
        return Err(CimdError::InvalidClientId);
    }
    let authority_and_path = client_id
        .strip_prefix("https://")
        .ok_or(CimdError::InvalidClientId)?;
    let raw_path = authority_and_path
        .find('/')
        .map(|path_start| &authority_and_path[path_start..])
        .unwrap_or("/");
    for segment in raw_path.split('/') {
        let decoded_dot = segment.replace("%2e", ".").replace("%2E", ".");
        if decoded_dot == "." || decoded_dot == ".." {
            return Err(CimdError::InvalidClientId);
        }
    }
    if let Some(host) = url.host_str() {
        if let Ok(ip) = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
        {
            if !is_public_ip(ip) {
                return Err(CimdError::InvalidClientId);
            }
        }
    }
    Ok(url)
}

fn validate_metadata(client_id: &str, metadata: &CimdClientMetadata) -> Result<(), &'static str> {
    let compatible_auth_method = match &metadata.token_endpoint_auth_methods_supported {
        Some(methods) => !methods.is_empty() && methods.iter().all(|method| method == "none"),
        None => metadata
            .token_endpoint_auth_method
            .as_deref()
            .map_or(true, |method| method == "none"),
    };
    if metadata.client_id != client_id {
        return Err("client_id_mismatch");
    }
    if metadata.client_secret_present {
        return Err("client_secret_forbidden");
    }
    if metadata
        .client_name
        .as_ref()
        .is_some_and(|name| name.trim().is_empty() || name.chars().count() > 128)
    {
        return Err("client_name_invalid");
    }
    if metadata.redirect_uris.is_empty() || metadata.redirect_uris.len() > 32 {
        return Err("redirect_count_invalid");
    }
    if !metadata
        .grant_types
        .iter()
        .any(|grant| grant == "authorization_code")
        || metadata
            .grant_types
            .iter()
            .any(|grant| !["authorization_code", "refresh_token"].contains(&grant.as_str()))
    {
        return Err("grant_type_unsupported");
    }
    if !metadata
        .response_types
        .iter()
        .any(|response| response == "code")
    {
        return Err("response_type_missing");
    }
    if !compatible_auth_method {
        return Err("client_auth_unsupported");
    }
    for raw in &metadata.redirect_uris {
        let redirect = Url::parse(raw).map_err(|_| "redirect_uri_invalid")?;
        if redirect.as_str() != raw
            || redirect.username() != ""
            || redirect.password().is_some()
            || redirect.fragment().is_some()
        {
            return Err("redirect_uri_invalid");
        }
        let safe = redirect.scheme() == "https"
            || (redirect.scheme() == "http" && redirect.host_str().is_some_and(is_loopback_host));
        if !safe {
            return Err("redirect_scheme_denied");
        }
    }
    Ok(())
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let octets = ip.octets();
            let a = octets[0];
            let b = octets[1];
            let c = octets[2];
            !(a == 0
                || a == 10
                || a == 127
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && (b == 0 || b == 168 || (b == 88 && c == 99) || (b == 0 && c == 2)))
                || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
                || (a == 203 && b == 0 && c == 113)
                || (a == 255 && b == 255 && c == 255))
        }
        IpAddr::V6(ip) => {
            let segments = ip.segments();
            let in_global_unicast_range = (segments[0] & 0xe000) == 0x2000;
            !(!in_global_unicast_range
                || ip.is_unspecified()
                || ip.is_loopback()
                || (segments[0] & 0xfe00) == 0xfc00
                || (segments[0] & 0xffc0) == 0xfe80
                || (segments[0] & 0xff00) == 0xff00
                || (segments[0] == 0x2001 && segments[1] <= 0x01ff)
                || (segments[0] == 0x2001 && segments[1] == 0x0db8)
                || segments[0] == 0x2002
                || (segments[0] == 0x3fff && (segments[1] & 0xf000) == 0)
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|mapped| !is_public_ip(IpAddr::V4(mapped))))
        }
    }
}

fn validate_response(
    status: product_os_request::http_client::StatusCode,
    content_type: Option<&str>,
    content_length: Option<u64>,
) -> Result<(), CimdError> {
    if status.is_server_error()
        || status == product_os_request::http_client::StatusCode::TOO_MANY_REQUESTS
    {
        return Err(CimdError::TemporarilyUnavailable);
    }
    let valid_json_type = content_type.is_some_and(|value| {
        let media_type = value
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        media_type == "application/json"
            || media_type
                .strip_prefix("application/")
                .and_then(|subtype| subtype.strip_suffix("+json"))
                .is_some_and(|subtype| !subtype.is_empty())
    });
    if status != product_os_request::http_client::StatusCode::OK
        || !valid_json_type
        || content_length.is_some_and(|length| length > MAX_DOCUMENT_BYTES as u64)
    {
        return Err(CimdError::InvalidMetadata);
    }
    Ok(())
}

#[derive(Clone)]
struct SafeHttpCimdFetcher {
    transport: Arc<dyn PinnedCimdHttpTransport>,
}

impl Default for SafeHttpCimdFetcher {
    fn default() -> Self {
        Self {
            transport: Arc::new(ManagedCimdHttpTransport::default()),
        }
    }
}

#[derive(Debug, Clone)]
struct CimdHttpResponse {
    status: product_os_request::http_client::StatusCode,
    content_type: Option<String>,
    content_length: Option<u64>,
    cache_control: Option<String>,
    expires: Option<String>,
    date: Option<String>,
    age: Option<String>,
    body: Vec<u8>,
}

#[async_trait]
trait PinnedCimdHttpTransport: Send + Sync {
    async fn get(
        &self,
        url: &Url,
        hostname: &str,
        destination: SocketAddr,
    ) -> Result<CimdHttpResponse, CimdFetchFailure>;
}

struct ManagedCimdHttpTransport {
    #[cfg(feature = "cimd_public_ca")]
    public_ca_ids: std::collections::HashSet<String>,
    #[cfg(test)]
    test_root_certificates: Vec<Vec<u8>>,
}

impl Default for ManagedCimdHttpTransport {
    fn default() -> Self {
        Self {
            #[cfg(feature = "cimd_public_ca")]
            public_ca_ids: Default::default(),
            #[cfg(test)]
            test_root_certificates: Vec::new(),
        }
    }
}

#[async_trait]
impl PinnedCimdHttpTransport for ManagedCimdHttpTransport {
    async fn get(
        &self,
        url: &Url,
        hostname: &str,
        destination: SocketAddr,
    ) -> Result<CimdHttpResponse, CimdFetchFailure> {
        #[cfg(feature = "cimd_public_ca")]
        let public_ca = self.public_ca_ids.contains(url.as_str());
        #[cfg(not(feature = "cimd_public_ca"))]
        let public_ca = false;
        let profile = if public_ca {
            product_os_request::TlsProfile::PublicCa
        } else {
            product_os_request::TlsProfile::Quantum
        };
        // The pinned connector rejects any other host or port and cannot use a proxy.
        // Keep the original URL for hostname verification and the Host header.
        let mut client_builder = product_os_request::http_client::HttpClient::builder()
            .https_only(true)
            .tls_profile(profile)
            .redirect(product_os_request::RedirectPolicy::None)
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5))
            .pin_dns(hostname.to_owned(), destination);
        #[cfg(test)]
        for certificate in &self.test_root_certificates {
            client_builder = client_builder.add_root_certificate(certificate.clone());
        }
        let client = client_builder.build().map_err(|_| {
            CimdFetchFailure::at(CimdError::FetchFailed, CimdFetchCause::ClientBuildFailed)
        })?;
        let response = client
            .get(url.clone())
            .header(
                product_os_request::http_client::header::ACCEPT,
                "application/json",
            )
            .send()
            .await
            .map_err(|error| {
                let cause = if error.is_timeout() {
                    CimdFetchCause::RequestTimeout
                } else if error.is_connect() {
                    CimdFetchCause::ConnectFailed
                } else {
                    CimdFetchCause::RequestFailed
                };
                CimdFetchFailure::at(CimdError::TemporarilyUnavailable, cause)
            })?;
        let status = response.status();
        let content_length = response.content_length();
        let (content_type, cache_control, expires, date, age) = {
            let headers = response.headers();
            (
                header_value(
                    headers,
                    product_os_request::http_client::header::CONTENT_TYPE,
                ),
                header_value(
                    headers,
                    product_os_request::http_client::header::CACHE_CONTROL,
                ),
                header_value(headers, product_os_request::http_client::header::EXPIRES),
                header_value(headers, product_os_request::http_client::header::DATE),
                header_value(headers, product_os_request::http_client::header::AGE),
            )
        };
        let mut stream = response.bytes_stream();
        let mut body = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|error| {
                CimdFetchFailure::at(
                    CimdError::TemporarilyUnavailable,
                    if error.is_timeout() {
                        CimdFetchCause::RequestTimeout
                    } else {
                        CimdFetchCause::BodyReadFailed
                    },
                )
            })?;
            if body.len().saturating_add(chunk.len()) > MAX_DOCUMENT_BYTES {
                return Err(CimdFetchFailure::at(
                    CimdError::InvalidMetadata,
                    CimdFetchCause::DocumentTooLarge,
                ));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(CimdHttpResponse {
            status,
            content_type,
            content_length,
            cache_control,
            expires,
            date,
            age,
            body,
        })
    }
}

fn header_value(
    headers: &product_os_request::http_client::header::HeaderMap,
    name: product_os_request::http_client::header::HeaderName,
) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

#[async_trait]
impl CimdDocumentFetcher for SafeHttpCimdFetcher {
    async fn fetch(&self, url: &Url) -> Result<(Vec<u8>, Duration), CimdError> {
        self.fetch_with_cause(url)
            .await
            .map_err(|failure| failure.error)
    }

    async fn fetch_with_cause(&self, url: &Url) -> Result<(Vec<u8>, Duration), CimdFetchFailure> {
        let host = url.host_str().ok_or(CimdError::InvalidClientId)?;
        let port = url
            .port_or_known_default()
            .ok_or(CimdError::InvalidClientId)?;
        let literal_ip = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .ok();
        let resolved = if let Some(ip) = literal_ip {
            vec![SocketAddr::new(ip, port)]
        } else {
            tokio::time::timeout(Duration::from_secs(3), lookup_host((host, port)))
                .await
                .map_err(|_| {
                    CimdFetchFailure::at(
                        CimdError::TemporarilyUnavailable,
                        CimdFetchCause::DnsTimeout,
                    )
                })?
                .map_err(|_| {
                    CimdFetchFailure::at(CimdError::UnsafeDestination, CimdFetchCause::DnsFailed)
                })?
                .take(MAX_DNS_ANSWERS + 1)
                .collect::<Vec<SocketAddr>>()
        };
        self.fetch_resolved_with_cause(url, resolved).await
    }
}

impl SafeHttpCimdFetcher {
    #[cfg(test)]
    async fn fetch_with_resolved(
        &self,
        url: &Url,
        resolved: Vec<SocketAddr>,
    ) -> Result<(Vec<u8>, Duration), CimdError> {
        self.fetch_resolved_with_cause(url, resolved)
            .await
            .map_err(|failure| failure.error)
    }

    async fn fetch_resolved_with_cause(
        &self,
        url: &Url,
        resolved: Vec<SocketAddr>,
    ) -> Result<(Vec<u8>, Duration), CimdFetchFailure> {
        let host = url.host_str().ok_or(CimdError::InvalidClientId)?;
        let unsafe_cause = if resolved.is_empty() {
            Some(CimdFetchCause::NoAddresses)
        } else if resolved.len() > MAX_DNS_ANSWERS {
            Some(CimdFetchCause::TooManyAddresses)
        } else if resolved.iter().any(|address| !is_public_ip(address.ip())) {
            Some(CimdFetchCause::PrivateAddress)
        } else {
            None
        };
        if let Some(cause) = unsafe_cause {
            return Err(CimdFetchFailure::at(CimdError::UnsafeDestination, cause));
        }
        let response = self.transport.get(url, host, resolved[0]).await?;
        validate_response(
            response.status,
            response.content_type.as_deref(),
            response.content_length,
        )
        .map_err(|error| {
            let cause = if response.status != product_os_request::http_client::StatusCode::OK {
                CimdFetchCause::HttpStatus
            } else if response
                .content_length
                .is_some_and(|length| length > MAX_DOCUMENT_BYTES as u64)
            {
                CimdFetchCause::DocumentTooLarge
            } else {
                CimdFetchCause::ContentType
            };
            CimdFetchFailure::at(error, cause)
        })?;
        if response.body.len() > MAX_DOCUMENT_BYTES {
            return Err(CimdFetchFailure::at(
                CimdError::InvalidMetadata,
                CimdFetchCause::DocumentTooLarge,
            ));
        }
        let cache_control = response
            .cache_control
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut max_age = DEFAULT_CACHE_AGE;
        if cache_control.contains("no-store") || cache_control.contains("no-cache") {
            max_age = Duration::ZERO;
        } else if let Some(value) = cache_control
            .split(',')
            .map(str::trim)
            .find_map(|part| part.strip_prefix("max-age="))
        {
            max_age = value
                .trim_matches('"')
                .parse::<u64>()
                .map(Duration::from_secs)
                .unwrap_or(Duration::ZERO);
        } else if let Some(expires) = response
            .expires
            .as_deref()
            .and_then(|value| chrono::DateTime::parse_from_rfc2822(value).ok())
        {
            let date = response
                .date
                .as_deref()
                .and_then(|value| chrono::DateTime::parse_from_rfc2822(value).ok())
                .unwrap_or_else(|| chrono::Utc::now().fixed_offset());
            max_age = expires
                .signed_duration_since(date)
                .to_std()
                .unwrap_or(Duration::ZERO);
        }
        let age = response
            .age
            .as_deref()
            .and_then(|value| value.parse::<u64>().ok())
            .map(Duration::from_secs)
            .unwrap_or(Duration::ZERO);
        max_age = max_age.saturating_sub(age).min(MAX_CACHE_AGE);
        Ok((response.body, max_age))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{setup_oidc_store, CimdPolicy, ProductOSOIDC2Application, ProductOSOIDCServer};
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    use product_os_router::shared::IntoResponse;
    use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore};
    use sha2::{Digest, Sha256};
    use std::{
        collections::VecDeque,
        sync::atomic::{AtomicUsize, Ordering},
    };
    use uuid::Uuid;

    #[cfg(feature = "cimd_public_ca")]
    #[test]
    fn public_ca_requires_exact_configured_client_ids() {
        let id = "https://client.example/metadata.json";
        assert!(CimdResolver::with_public_ca_client_ids([id.to_owned()]).is_ok());
        for invalid in [
            "http://client.example/metadata.json",
            "https://client.example/a/../metadata.json",
            "https://client.example/metadata.json?mode=public",
        ] {
            assert!(CimdResolver::with_public_ca_client_ids([invalid.to_owned()]).is_err());
        }
        let transport = ManagedCimdHttpTransport {
            public_ca_ids: [id.to_owned()].into_iter().collect(),
            ..Default::default()
        };
        assert!(transport.public_ca_ids.contains(id));
        assert!(!transport
            .public_ca_ids
            .contains("https://client.example/other.json"));
        assert!(!transport
            .public_ca_ids
            .contains("https://other.example/metadata.json"));
    }

    #[derive(Clone)]
    struct TestFetcher {
        responses: Arc<Mutex<VecDeque<Result<(Vec<u8>, Duration), CimdError>>>>,
        calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl CimdDocumentFetcher for TestFetcher {
        async fn fetch(&self, _url: &Url) -> Result<(Vec<u8>, Duration), CimdError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.responses
                .lock()
                .map_err(|_| CimdError::FetchFailed)?
                .pop_front()
                .unwrap_or(Err(CimdError::FetchFailed))
        }
    }

    struct DelayedFetcher {
        delay: Duration,
        body: Vec<u8>,
    }

    #[async_trait]
    impl CimdDocumentFetcher for DelayedFetcher {
        async fn fetch(&self, _url: &Url) -> Result<(Vec<u8>, Duration), CimdError> {
            tokio::time::sleep(self.delay).await;
            Ok((self.body.clone(), Duration::from_secs(30)))
        }
    }

    fn fetcher(responses: Vec<Result<(Vec<u8>, Duration), CimdError>>) -> TestFetcher {
        TestFetcher {
            responses: Arc::new(Mutex::new(responses.into())),
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn document(client_id: &str) -> Vec<u8> {
        document_with_grants(client_id, &["authorization_code"])
    }

    fn document_with_grants(client_id: &str, grant_types: &[&str]) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "client_id": client_id,
            "client_name": "Planning Assistant",
            "redirect_uris": ["https://assistant.example/oauth/callback?host=fixed"],
            "grant_types": grant_types,
            "response_types": ["code"],
            "token_endpoint_auth_methods_supported": ["none"]
        }))
        .unwrap()
    }

    #[derive(Default)]
    struct DiagnosticCapture(Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl product_os_log_trace::EventHook for DiagnosticCapture {
        fn emit(
            &self,
            event: &product_os_log_trace::Event<'_>,
        ) -> Result<(), product_os_log_trace::EmitError> {
            use product_os_log_trace::FieldValue;
            event.validate().unwrap();
            use product_os_log_trace::tracing::EventLevel;
            let expected = match event.descriptor.code.as_str() {
                "product_os.oauth.cimd.resolved" => EventLevel::Debug,
                "product_os.oauth.cimd.failed" | "product_os.oauth.cimd.degraded" => {
                    EventLevel::Warn
                }
                "product_os.oauth.cimd.interrupted" => EventLevel::Info,
                _ => EventLevel::Error,
            };
            assert_eq!(
                product_os_log_trace::tracing::product_os_server_default_policy(
                    event.descriptor.code.as_str()
                )
                .unwrap()
                .level,
                expected
            );
            product_os_log_trace::tracing::validate_policy_coverage(
                event.descriptor,
                product_os_log_trace::tracing::product_os_server_default_policy(
                    event.descriptor.code.as_str(),
                ),
                &[],
            )
            .unwrap();
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                event
                    .fields
                    .iter()
                    .map(|field| {
                        (
                            field.key.into(),
                            match field.value {
                                FieldValue::Code(value) => value.into(),
                                FieldValue::Explanation(value) => value.as_str().into(),
                                FieldValue::Count(value) | FieldValue::DurationMs(value) => {
                                   …9 tokens truncated…               }
                                _ => panic!("unexpected CIMD field"),
                            },
                        )
                    })
                    .collect(),
            ));
            Ok(())
        }
    }
    fn diagnostic_capture() -> (&'static DiagnosticCapture, product_os_log_trace::LogTrace) {
        let capture = Box::leak(Box::new(DiagnosticCapture::default()));
        (
            capture,
            product_os_log_trace::LogTrace::from_static(capture),
        )
    }
    fn assert_diagnostic_row(capture: &DiagnosticCapture, suffix: &str, reason: &str, stage: &str) {
        let rows = capture.0.lock().unwrap();
        let (code, fields) = rows.last().unwrap();
        assert_eq!(code, &format!("product_os.oauth.cimd.{suffix}"));
        assert!(
            fields.contains(&("reason".into(), reason.into())),
            "{rows:?}"
        );
        assert!(fields.contains(&("stage".into(), stage.into())), "{rows:?}");
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
        assert!(!format!("{rows:?}").contains("assistant.example"));
    }

    #[tokio::test]
    async fn diagnostic_cimd_fresh_cached_stale_and_poisoned_cache_are_distinct() {
        let id = "https://assistant.example/.well-known/oauth-client";
        let test_fetcher = fetcher(vec![
            Ok((document(id), Duration::from_secs(60))),
            Err(CimdError::TemporarilyUnavailable),
        ]);
        let calls = test_fetcher.calls.clone();
        let (capture, trace) = diagnostic_capture();
        let resolver = CimdResolver::new(Arc::new(test_fetcher)).with_log_trace(trace);
        resolver.resolve(id).await.unwrap();
        assert_diagnostic_row(capture, "resolved", "metadata_validated", "cache_write");
        resolver.resolve(id).await.unwrap();
        assert_diagnostic_row(capture, "resolved", "cache_hit", "cache_lookup");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        resolver
            .cache
            .lock()
            .unwrap()
            .get_mut(id)
            .unwrap()
            .expires_at = Instant::now() - Duration::from_secs(1);
        resolver.resolve(id).await.unwrap();
        assert_diagnostic_row(capture, "degraded", "stale_cache_used", "metadata_fetch");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows[0].1.contains(&("cache_write".into(), "stored".into())));
        assert!(rows[2]
            .1
            .contains(&("cause_reason".into(), "temporarily_unavailable".into())));
        assert!(rows[2].1.contains(&("cache_state".into(), "stale".into())));
        drop(rows);
        let (capture, trace) = diagnostic_capture();
        let resolver = CimdResolver::new(Arc::new(fetcher(vec![Ok((
            document(id),
            Duration::from_secs(60),
        ))])))
        .with_log_trace(trace);
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = resolver.cache.lock().unwrap();
            panic!("PRIVATE_CACHE_PANIC");
        }))
        .is_err());
        resolver.resolve(id).await.unwrap();
        assert_diagnostic_row(capture, "degraded", "cache_unavailable", "cache_write");
        let rows = capture.0.lock().unwrap();
        assert!(rows[0]
            .1
            .contains(&("cache_write".into(), "unavailable".into())));
    }

    #[tokio::test]
    async fn diagnostic_cimd_validation_reports_actual_boundary_without_document_data() {
        let id = "https://assistant.example/.well-known/oauth-client";
        let mut invalid_policy: serde_json::Value = serde_json::from_slice(&document(id)).unwrap();
        invalid_policy["client_secret"] = "PRIVATE_SECRET".into();
        for (bytes, reason, stage) in [
            (
                vec![b'x'; MAX_DOCUMENT_BYTES + 1],
                "invalid_metadata",
                "document_size",
            ),
            (
                b"PRIVATE_INVALID_JSON".to_vec(),
                "invalid_metadata",
                "json_decode",
            ),
            (b"[]".to_vec(), "invalid_metadata", "document_shape"),
            (b"{}".to_vec(), "invalid_metadata", "metadata_decode"),
            (
                document("https://other.example/PRIVATE_CLIENT"),
                "client_id_mismatch",
                "client_id_match",
            ),
            (
                serde_json::to_vec(&invalid_policy).unwrap(),
                "invalid_metadata",
                "metadata_validate",
            ),
        ] {
            let (capture, trace) = diagnostic_capture();
            let length = bytes.len();
            let resolver = CimdResolver::new(Arc::new(fetcher(vec![Ok((
                bytes,
                Duration::from_secs(60),
            ))])))
            .with_log_trace(trace);
            assert!(resolver.resolve(id).await.is_err());
            assert_diagnostic_row(capture, "failed", reason, stage);
            assert!(capture.0.lock().unwrap()[0]
                .1
                .contains(&("document_bytes".into(), length.to_string())));
        }
        let (capture, trace) = diagnostic_capture();
        let resolver = CimdResolver::new(Arc::new(fetcher(vec![]))).with_log_trace(trace);
        assert!(resolver
            .resolve("PRIVATE_INVALID_IDENTIFIER")
            .await
            .is_err());
        assert_diagnostic_row(capture, "failed", "invalid_client_id", "client_id_validate");
        for error in [
            CimdError::UnsafeDestination,
            CimdError::FetchFailed,
            CimdError::TemporarilyUnavailable,
        ] {
            let (capture, trace) = diagnostic_capture();
            let resolver =
                CimdResolver::new(Arc::new(fetcher(vec![Err(error)]))).with_log_trace(trace);
            assert_eq!(resolver.resolve(id).await.unwrap_err(), error);
            assert_diagnostic_row(
                capture,
                if error == CimdError::UnsafeDestination {
                    "failed"
                } else {
                    "unavailable"
                },
                error.code(),
                "metadata_fetch",
            );
        }
        for descriptor in crate::events::ALL
            .iter()
            .filter(|d| d.code.as_str().contains(".cimd."))
        {
            product_os_log_trace::tracing::validate_policy_coverage(
                descriptor,
                product_os_log_trace::tracing::product_os_oauth_cimd_default_policy(
                    descriptor.code.as_str(),
                ),
                &[],
            )
            .unwrap();
        }
    }

    #[tokio::test(start_paused = true)]
    async fn diagnostic_cimd_admission_and_fetch_timeouts_are_separate() {
        let id = "https://assistant.example/.well-known/oauth-client";
        let (capture, trace) = diagnostic_capture();
        let resolver = CimdResolver::new(Arc::new(fetcher(vec![]))).with_log_trace(trace);
        let held = resolver
            .fetch_slots
            .acquire_many(MAX_CONCURRENT_FETCHES as u32)
            .await
            .unwrap();
        assert_eq!(
            resolver.resolve(id).await.unwrap_err(),
            CimdError::TemporarilyUnavailable
        );
        assert_diagnostic_row(
            capture,
            "unavailable",
            "fetch_slot_timeout",
            "fetch_admission",
        );
        drop(held);
        resolver.fetch_slots.close();
        assert!(resolver.resolve(id).await.is_err());
        assert_diagnostic_row(
            capture,
            "unavailable",
            "fetch_slots_closed",
            "fetch_admission",
        );
        let (capture, trace) = diagnostic_capture();
        let mut resolver = CimdResolver::new(Arc::new(DelayedFetcher {
            delay: Duration::from_secs(10),
            body: document(id),
        }))
        .with_log_trace(trace);
        resolver.fetch_timeout = Duration::from_millis(5);
        assert!(resolver.resolve(id).await.is_err());
        assert_diagnostic_row(capture, "unavailable", "fetch_timeout", "metadata_fetch");
    }

    #[tokio::test]
    async fn diagnostic_cimd_drop_and_fetcher_panic_preserve_stage() {
        use futures_util::FutureExt;
        use std::{
            future::Future,
            task::{Context, Waker},
        };
        let id = "https://assistant.example/.well-known/oauth-client";
        let (capture, trace) = diagnostic_capture();
        let resolver = CimdResolver::new(Arc::new(DelayedFetcher {
            delay: Duration::from_secs(10),
            body: document(id),
        }))
        .with_log_trace(trace);
        drop(resolver.resolve(id));
        assert!(capture.0.lock().unwrap().is_empty());
        let mut pending = Box::pin(resolver.resolve(id));
        assert!(pending
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending());
        drop(pending);
        assert_diagnostic_row(capture, "interrupted", "future_dropped", "metadata_fetch");
        let held = resolver
            .fetch_slots
            .acquire_many(MAX_CONCURRENT_FETCHES as u32)
            .await
            .unwrap();
        let mut pending = Box::pin(resolver.resolve(id));
        assert!(pending
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending());
        drop(pending);
        assert_diagnostic_row(capture, "interrupted", "future_dropped", "fetch_admission");
        drop(held);
        struct PanicFetcher;
        #[async_trait]
        impl CimdDocumentFetcher for PanicFetcher {
            async fn fetch(&self, _: &Url) -> Result<(Vec<u8>, Duration), CimdError> {
                panic!("PRIVATE_FETCHER_PANIC")
            }
        }
        let (capture, trace) = diagnostic_capture();
        let resolver = CimdResolver::new(Arc::new(PanicFetcher)).with_log_trace(trace);
        assert!(std::panic::AssertUnwindSafe(resolver.resolve(id))
            .catch_unwind()
            .await
            .is_err());
        assert_diagnostic_row(capture, "panicked", "panic_unwind", "metadata_fetch");
    }

    #[derive(Clone)]
    struct TestHttpTransport {
        response: CimdHttpResponse,
        requested: Arc<Mutex<Option<(String, String, SocketAddr)>>>,
    }

    #[async_trait]
    impl PinnedCimdHttpTransport for TestHttpTransport {
        async fn get(
            &self,
            url: &Url,
            hostname: &str,
            destination: SocketAddr,
        ) -> Result<CimdHttpResponse, CimdFetchFailure> {
            *self.requested.lock().unwrap() =
                Some((url.to_string(), hostname.to_owned(), destination));
            Ok(self.response.clone())
        }
    }

    fn http_response(
        status: product_os_request::http_client::StatusCode,
        content_type: Option<&str>,
        body: Vec<u8>,
    ) -> CimdHttpResponse {
        CimdHttpResponse {
            status,
            content_type: content_type.map(str::to_owned),
            content_length: Some(body.len() as u64),
            cache_control: Some("max-age=60".to_owned()),
            expires: None,
            date: None,
            age: None,
            body,
        }
    }

    fn safe_fetcher(
        response: CimdHttpResponse,
    ) -> (
        SafeHttpCimdFetcher,
        Arc<Mutex<Option<(String, String, SocketAddr)>>>,
    ) {
        let requested = Arc::new(Mutex::new(None));
        (
            SafeHttpCimdFetcher {
                transport: Arc::new(TestHttpTransport {
                    response,
                    requested: requested.clone(),
                }),
            },
            requested,
        )
    }

    #[test]
    fn client_id_validation_rejects_unsafe_or_unstable_urls() {
        for client_id in [
            "http://client.example/metadata.json",
            "https://client.example/",
            "https://user@client.example/metadata.json",
            "https://client.example/metadata.json?rev=1",
            "https://client.example/metadata.json#fragment",
            "https://client.example/a/../metadata.json",
            "https://127.0.0.1/metadata.json",
            "https://[::1]/metadata.json",
        ] {
            assert_eq!(
                validate_client_id(client_id),
                Err(CimdError::InvalidClientId)
            );
        }
        assert!(validate_client_id("https://client.example/.well-known/oauth-client").is_ok());
    }

    #[test]
    fn public_ip_filter_blocks_private_and_reserved_destinations() {
        for address in [
            "0.0.0.0",
            "10.1.2.3",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.1.1",
            "172.16.0.1",
            "192.168.1.1",
            "198.51.100.5",
            "203.0.113.10",
            "224.0.0.1",
            "::",
            "::1",
            "fc00::1",
            "fe80::1",
            "ff02::1",
            "2001:db8::1",
        ] {
            assert!(!is_public_ip(address.parse().unwrap()), "{address}");
        }
        assert!(is_public_ip("8.8.8.8".parse().unwrap()));
        assert!(is_public_ip("2606:4700:4700::1111".parse().unwrap()));
    }

    #[test]
    fn metadata_response_rejects_redirects_wrong_media_types_and_oversized_bodies() {
        assert_eq!(
            validate_response(
                product_os_request::http_client::StatusCode::FOUND,
                Some("application/json"),
                Some(10)
            ),
            Err(CimdError::InvalidMetadata)
        );
        assert_eq!(
            validate_response(
                product_os_request::http_client::StatusCode::OK,
                Some("text/html"),
                Some(10)
            ),
            Err(CimdError::InvalidMetadata)
        );
        assert_eq!(
            validate_response(
                product_os_request::http_client::StatusCode::OK,
                Some("application/json"),
                Some((MAX_DOCUMENT_BYTES + 1) as u64)
            ),
            Err(CimdError::InvalidMetadata)
        );
        assert_eq!(
            validate_response(
                product_os_request::http_client::StatusCode::SERVICE_UNAVAILABLE,
                Some("application/json"),
                Some(10)
            ),
            Err(CimdError::TemporarilyUnavailable)
        );
    }

    #[tokio::test]
    async fn safe_http_fetcher_pins_the_validated_public_address_and_exact_url() {
        let client_id = "https://assistant.example/.well-known/oauth-client";
        let (fetcher, requested) = safe_fetcher(http_response(
            product_os_request::http_client::StatusCode::OK,
            Some("application/json; charset=utf-8"),
            document(client_id),
        ));
        let url = validate_client_id(client_id).unwrap();
        let private_destination: SocketAddr = "127.0.0.1:443".parse().unwrap();
        assert_eq!(
            fetcher
                .fetch_with_resolved(&url, vec![private_destination])
                .await
                .unwrap_err(),
            CimdError::UnsafeDestination
        );
        assert!(requested.lock().unwrap().is_none());

        let public_destination: SocketAddr = "8.8.8.8:443".parse().unwrap();
        let (body, max_age) = fetcher
            .fetch_with_resolved(&url, vec![public_destination])
            .await
            .unwrap();
        assert_eq!(body, document(client_id));
        assert_eq!(max_age, Duration::from_secs(60));
        assert_eq!(
            requested.lock().unwrap().as_ref(),
            Some(&(
                client_id.to_owned(),
                "assistant.example".to_owned(),
                public_destination
            ))
        );
    }

    #[tokio::test]
    async fn safe_http_fetcher_rejects_redirects_wrong_media_and_oversized_payloads() {
        let client_id = "https://assistant.example/.well-known/oauth-client";
        let url = validate_client_id(client_id).unwrap();
        let public_destination: SocketAddr = "8.8.8.8:443".parse().unwrap();
        for response in [
            http_response(
                product_os_request::http_client::StatusCode::FOUND,
                Some("application/json"),
                document(client_id),
            ),
            http_response(
                product_os_request::http_client::StatusCode::OK,
                Some("text/html"),
                document(client_id),
            ),
            http_response(
                product_os_request::http_client::StatusCode::OK,
                Some("application/json"),
                vec![b' '; MAX_DOCUMENT_BYTES + 1],
            ),
        ] {
            let (fetcher, _) = safe_fetcher(response);
            assert_eq!(
                fetcher
                    .fetch_with_resolved(&url, vec![public_destination])
                    .await
                    .unwrap_err(),
                CimdError::InvalidMetadata
            );
        }
    }

    #[tokio::test]
    async fn managed_transport_fetches_real_https_with_a_pinned_hostname() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let key_pair = rcgen::KeyPair::generate_for(&rcgen::PKCS_ML_DSA_65).unwrap();
        let certificate = rcgen::CertificateParams::new(vec!["assistant.example".to_owned()])
            .unwrap()
            .self_signed(&key_pair)
            .unwrap();

        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let client_id = format!(
            "https://assistant.example:{}/.well-known/oauth-client",
            address.port()
        );
        let url = validate_client_id(&client_id).unwrap();
        let body = document(&client_id);
        let certificate_der =
            tokio_rustls::rustls::pki_types::CertificateDer::from(certificate.der().to_vec());
        let private_key =
            tokio_rustls::rustls::pki_types::PrivateKeyDer::try_from(key_pair.serialize_der())
                .unwrap();
        let provider = Arc::new(product_os_security::quantum_tls_provider());
        let server_config = tokio_rustls::rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&tokio_rustls::rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate_der], private_key)
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_config));
        let expected_body = body.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = acceptor.accept(stream).await.unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 1024];
            loop {
                let read = stream.read(&mut chunk).await.unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nCache-Control: max-age=60\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                expected_body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            stream.write_all(&expected_body).await.unwrap();
            String::from_utf8(request).unwrap()
        });

        let root_certificate = certificate.der().to_vec();
        let transport = ManagedCimdHttpTransport {
            test_root_certificates: vec![root_certificate],
            ..Default::default()
        };
        let response = transport
            .get(
                &url,
                "assistant.example",
                SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), address.port()),
            )
            .await
            .unwrap();
        assert_eq!(response.body, body);
        validate_response(
            response.status,
            response.content_type.as_deref(),
            response.content_length,
        )
        .unwrap();
        let request = server.await.unwrap().to_ascii_lowercase();
        assert!(request.starts_with("get /.well-known/oauth-client http/1.1"));
        assert!(request.contains("host: assistant.example:"));
        assert!(request.contains("accept: application/json"));
        assert!(!request.contains("authorization:"));
        assert!(!request.contains("cookie:"));
    }

    #[cfg(feature = "cimd_public_ca")]
    #[tokio::test]
    async fn public_ca_transport_verifies_a_pinned_conventional_certificate() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let certified =
            rcgen::generate_simple_self_signed(vec!["assistant.example".into()]).unwrap();
        let certificate = certified.cert.der().clone();
        let key = tokio_rustls::rustls::pki_types::PrivatePkcs8KeyDer::from(
            certified.signing_key.serialize_der(),
        );
        let config = tokio_rustls::rustls::ServerConfig::builder_with_provider(Arc::new(
            product_os_security::quantum_tls_public_ca_provider(),
        ))
        .with_protocol_versions(&[&tokio_rustls::rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate.clone()], key.into())
        .unwrap();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let url = Url::parse(&format!(
            "https://assistant.example:{}/metadata",
            address.port()
        ))
        .unwrap();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut stream = tokio_rustls::TlsAcceptor::from(Arc::new(config))
                .accept(socket)
                .await
                .unwrap();
            let group = stream
                .get_ref()
                .1
                .negotiated_key_exchange_group()
                .unwrap()
                .name();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).await.unwrap() > 0);
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").await.unwrap();
            group
        });
        let transport = ManagedCimdHttpTransport {
            public_ca_ids: [url.as_str().to_owned()].into_iter().collect(),
            test_root_certificates: vec![certificate.as_ref().to_vec()],
        };
        let response = transport
            .get(&url, "assistant.example", address)
            .await
            .unwrap();
        assert_eq!(response.body, b"{}");
        assert_eq!(
            server.await.unwrap(),
            tokio_rustls::rustls::NamedGroup::X25519MLKEM768
        );
    }

    #[tokio::test]
    async fn resolver_matches_exact_client_id_and_caches_valid_metadata() {
        let client_id = "https://assistant.example/.well-known/oauth-client";
        let test_fetcher = fetcher(vec![Ok((document(client_id), Duration::from_secs(60)))]);
        let calls = test_fetcher.calls.clone();
        let resolver = CimdResolver::new(Arc::new(test_fetcher));

        let first = resolver.resolve(client_id).await.unwrap();
        let second = resolver.resolve(client_id).await.unwrap();
        assert_eq!(first.metadata.client_id, client_id);
        assert_eq!(first.hostname, "assistant.example");
        assert_eq!(
            second.metadata.client_name.as_deref(),
            Some("Planning Assistant")
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn resolver_rejects_client_id_mismatch_and_public_client_secrets() {
        let client_id = "https://assistant.example/.well-known/oauth-client";
        let mismatch = fetcher(vec![Ok((
            document("https://assistant.example/other.json"),
            Duration::from_secs(10),
        ))]);
        let resolver = CimdResolver::new(Arc::new(mismatch));
        assert_eq!(
            resolver.resolve(client_id).await.unwrap_err(),
            CimdError::ClientIdMismatch
        );

        let mut secret_document: serde_json::Value =
            serde_json::from_slice(&document(client_id)).unwrap();
        secret_document["client_secret"] = serde_json::Value::String("must-not-be-accepted".into());
        let response = serde_json::to_vec(&secret_document).unwrap();
        let resolver = CimdResolver::new(Arc::new(fetcher(vec![Ok((
            response,
            Duration::from_secs(10),
        ))])));
        assert_eq!(
            resolver.resolve(client_id).await.unwrap_err(),
            CimdError::InvalidMetadata
        );
    }

    #[tokio::test]
    async fn resolver_rejects_invalid_json_unsupported_flows_and_insecure_redirects() {
        let client_id = "https://assistant.example/.well-known/oauth-client";
        let invalid_documents = [
            b"not-json".to_vec(),
            serde_json::to_vec(&serde_json::json!({
                "client_id": client_id,
                "redirect_uris": ["https://assistant.example/callback"],
                "grant_types": ["implicit"],
                "response_types": ["token"],
                "token_endpoint_auth_methods_supported": ["none"]
            }))
            .unwrap(),
            serde_json::to_vec(&serde_json::json!({
                "client_id": client_id,
                "redirect_uris": ["http://assistant.example/callback"],
                "token_endpoint_auth_methods_supported": ["none"]
            }))
            .unwrap(),
        ];
        for body in invalid_documents {
            let resolver =
                CimdResolver::new(Arc::new(fetcher(vec![Ok((body, Duration::from_secs(30)))])));
            assert_eq!(
                resolver.resolve(client_id).await.unwrap_err(),
                CimdError::InvalidMetadata
            );
        }
    }

    #[tokio::test]
    async fn resolver_accepts_refresh_only_when_authorization_code_is_also_advertised() {
        let client_id = "https://assistant.example/.well-known/oauth-client";
        let resolver = CimdResolver::new(Arc::new(fetcher(vec![Ok((
            document_with_grants(client_id, &["authorization_code", "refresh_token"]),
            Duration::from_secs(30),
        ))])));
        let resolved = resolver.resolve(client_id).await.unwrap();
        assert_eq!(
            resolved.metadata.grant_types,
            ["authorization_code", "refresh_token"]
        );

        let resolver = CimdResolver::new(Arc::new(fetcher(vec![Ok((
            document_with_grants(client_id, &["refresh_token"]),
            Duration::from_secs(30),
        ))])));
        assert_eq!(
            resolver.resolve(client_id).await.unwrap_err(),
            CimdError::InvalidMetadata
        );
    }

    #[tokio::test]
    async fn resolver_rejects_oversized_documents_before_json_parsing() {
        let client_id = "https://assistant.example/.well-known/oauth-client";
        let oversized = vec![b' '; MAX_DOCUMENT_BYTES + 1];
        let resolver = CimdResolver::new(Arc::new(fetcher(vec![Ok((
            oversized,
            Duration::from_secs(30),
        ))])));
        assert_eq!(
            resolver.resolve(client_id).await.unwrap_err(),
            CimdError::InvalidMetadata
        );
    }

    #[tokio::test]
    async fn resolver_times_out_a_stalled_metadata_fetch() {
        let client_id = "https://assistant.example/.well-known/oauth-client";
        let mut resolver = CimdResolver::new(Arc::new(DelayedFetcher {
            delay: Duration::from_millis(50),
            body: document(client_id),
        }));
        resolver.fetch_timeout = Duration::from_millis(5);
        assert_eq!(
            resolver.resolve(client_id).await.unwrap_err(),
            CimdError::TemporarilyUnavailable
        );
    }

    #[tokio::test]
    async fn resolver_serves_recent_valid_cache_when_refresh_temporarily_fails() {
        let client_id = "https://assistant.example/.well-known/oauth-client";
        let test_fetcher = fetcher(vec![
            Ok((document(client_id), Duration::from_millis(1))),
            Err(CimdError::TemporarilyUnavailable),
        ]);
        let resolver = CimdResolver::new(Arc::new(test_fetcher));
        let first = resolver.resolve(client_id).await.unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
        let stale = resolver.resolve(client_id).await.unwrap();
        assert_eq!(first.metadata.client_id, stale.metadata.client_id);
    }

    #[tokio::test]
    async fn cimd_authorization_pkce_resource_and_revocation_work_end_to_end() {
        let config = RelationalStore {
            enabled: true,
            kind: RelationalKind::Sqlite,
            db_name: ":memory:".to_string(),
            ..Default::default()
        };
        let mut relational = ProductOSRelationalStore::try_new(&config).unwrap();
        relational.connect().await.unwrap();
        let store = Arc::new(relational);
        setup_oidc_store(store.clone()).await.unwrap();

        let issuer = "https://events.example.test";
        let resource = "https://events.example.test/mcp";
        let client_id = "https://assistant.example/.well-known/oauth-client";
        let redirect_uri = "https://assistant.example/oauth/callback?host=fixed";
        let resolver = CimdResolver::new(Arc::new(fetcher(vec![Ok((
            document_with_grants(client_id, &["authorization_code", "refresh_token"]),
            Duration::from_secs(60),
        ))])));
        let application = ProductOSOIDC2Application {
            app_id: "event-platform".to_owned(),
            consent_url: Url::parse("https://events.example.test/oauth/consent").unwrap(),
            default_scope: "events:read".to_owned(),
            transaction_lifetime_minutes: 10,
            grant_lifetime_minutes: 15,
            refresh_lifetime_minutes: 60 * 24,
        };
        let mut server = ProductOSOIDCServer::new(
            "event-platform-cimd-test".to_owned(),
            serde_json::json!({
                "issuer": issuer,
                "authorization_endpoint": format!("{issuer}/oauth/authorize"),
                "token_endpoint": format!("{issuer}/oauth/token"),
                "revocation_endpoint": format!("{issuer}/oauth/revoke"),
                "response_types_supported": ["code"],
                "grant_types_supported": ["authorization_code", "refresh_token"],
                "token_endpoint_auth_methods_supported": ["none"],
                "code_challenge_methods_supported": ["S256"]
            }),
            store,
        )
        .with_token_signing_key(
            "event-platform-test-v1".into(),
            product_os_security::keys::generate_public_private_keys().unwrap(),
        )
        .unwrap()
        .with_cimd_resolver(
            resolver,
            CimdPolicy {
                application,
                allowed_scopes: "events:read offline_access".to_owned(),
                conflicting_identifiers: vec![resource.to_owned()],
                allowed_resources: vec![resource.to_owned()],
                transaction_lifetime_minutes: 10,
                grant_lifetime_minutes: 15,
                refresh_lifetime_minutes: 60 * 24,
            },
        );

        let discovery = server
            .configuration(HashMap::new())
            .await
            .unwrap()
            .body_str()
            .unwrap()
            .parse::<serde_json::Value>()
            .unwrap();
        assert_eq!(discovery["client_id_metadata_document_supported"], true);
        assert_eq!(discovery["code_challenge_methods_supported"][0], "S256");
        assert_eq!(
            discovery["grant_types_supported"],
            serde_json::json!(["authorization_code", "refresh_token"])
        );

        let verifier = "event-platform-pkce-verifier-with-enough-entropy-2026";
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let state = "event-platform-state";
        let mut authorization = HashMap::from([
            ("response_type".to_owned(), "code".to_owned()),
            ("client_id".to_owned(), client_id.to_owned()),
            ("redirect_uri".to_owned(), redirect_uri.to_owned()),
            ("resource".to_owned(), resource.to_owned()),
            ("state".to_owned(), state.to_owned()),
            ("code_challenge".to_owned(), challenge),
            ("code_challenge_method".to_owned(), "S256".to_owned()),
        ]);
        let default_pending = server
            .authorize(authorization.clone())
            .await
            .unwrap()
            .into_response();
        let default_consent_url = Url::parse(
            default_pending
                .headers()
                .get("location")
                .unwrap()
                .to_str()
                .unwrap(),
        )
        .unwrap();
        let default_transaction_id = default_consent_url
            .query_pairs()
            .find(|(key, _)| key == "transaction_id")
            .unwrap()
            .1
            .into_owned();
        let default_consent = server
            .consent_request(&default_transaction_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(default_consent.scope, "events:read");

        authorization.insert("scope".to_owned(), "events:read offline_access".to_owned());
        let pending = server
            .authorize(authorization.clone())
            .await
            .unwrap()
            .into_response();
        assert_eq!(
            pending.status(),
            product_os_router::shared::StatusCode::FOUND
        );
        let consent_url =
            Url::parse(pending.headers().get("location").unwrap().to_str().unwrap()).unwrap();
        assert_eq!(consent_url.path(), "/oauth/consent");
        let transaction_id = consent_url
            .query_pairs()
            .find(|(key, _)| key == "transaction_id")
            .unwrap()
            .1
            .into_owned();
        let consent = server
            .consent_request(&transaction_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(consent.client_id, client_id);
        assert_eq!(consent.redirect_uri, redirect_uri);
        assert_eq!(consent.audience, resource);
        let mut consent_scopes = consent.scope.split_ascii_whitespace().collect::<Vec<_>>();
        consent_scopes.sort_unstable();
        assert_eq!(consent_scopes, ["events:read", "offline_access"]);
        assert_eq!(consent.state.as_deref(), Some(state));

        let subject = Uuid::new_v4();
        let decision = server
            .decision_for_authenticated_user(
                HashMap::new(),
                serde_json::json!({
                    "transaction_id": transaction_id,
                    "state": state,
                    "decision": "approve"
                }),
                subject,
            )
            .await
            .unwrap()
            .into_response();
        assert_eq!(
            decision.status(),
            product_os_router::shared::StatusCode::FOUND
        );
        let callback = Url::parse(
            decision
                .headers()
                .get("location")
                .unwrap()
                .to_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(callback.scheme(), "https");
        assert_eq!(
            callback
                .query_pairs()
                .find(|(key, _)| key == "host")
                .map(|(_, value)| value.into_owned())
                .as_deref(),
            Some("fixed")
        );
        assert_eq!(
            callback
                .query_pairs()
                .find(|(key, _)| key == "state")
                .map(|(_, value)| value.into_owned())
                .as_deref(),
            Some(state)
        );
        assert_eq!(
            callback
                .query_pairs()
                .find(|(key, _)| key == "iss")
                .map(|(_, value)| value.into_owned())
                .as_deref(),
            Some(issuer)
        );
        let code = callback
            .query_pairs()
            .find(|(key, _)| key == "code")
            .unwrap()
            .1
            .into_owned();

        let issued = server
            .token(
                HashMap::new(),
                serde_json::json!({
                    "grant_type": "authorization_code",
                    "client_id": client_id,
                    "redirect_uri": redirect_uri,
                    "code": code,
                    "code_verifier": verifier,
                    "resource": resource
                }),
            )
            .await
            .unwrap();
        let issued: serde_json::Value = serde_json::from_str(issued.body_str().unwrap()).unwrap();
        let access_token = issued["access_token"].as_str().unwrap().to_owned();
        let access = server
            .authenticate_access_token(&access_token)
            .await
            .unwrap();
        assert_eq!(access.subject, Some(subject));
        assert_eq!(access.audience, resource);
        assert_eq!(access.client_id, client_id);
        let mut access_scopes = access.scope.split_ascii_whitespace().collect::<Vec<_>>();
        access_scopes.sort_unstable();
        assert_eq!(access_scopes, ["events:read", "offline_access"]);
        let original_refresh = issued["refresh_token"].as_str().unwrap().to_owned();
        let refreshed = server
            .token(
                HashMap::new(),
                serde_json::json!({
                    "grant_type": "refresh_token",
                    "client_id": client_id,
                    "refresh_token": original_refresh,
                    "resource": resource,
                    "scope": "events:read offline_access"
                }),
            )
            .await
            .unwrap();
        let refreshed: serde_json::Value =
            serde_json::from_str(refreshed.body_str().unwrap()).unwrap();
        let rotated_refresh = refreshed["refresh_token"].as_str().unwrap();
        assert_ne!(rotated_refresh, original_refresh);
        assert!(server
            .token(
                HashMap::new(),
                serde_json::json!({
                    "grant_type": "refresh_token",
                    "client_id": client_id,
                    "refresh_token": original_refresh,
                    "resource": resource,
                    "scope": "events:read offline_access"
                }),
            )
            .await
            .is_err());
        assert!(server
            .issuer
            .recover_refresh(rotated_refresh)
            .await
            .is_err());

        server
            .revoke_subject_client(subject, client_id)
            .await
            .unwrap();
        assert!(server
            .authenticate_access_token(&access_token)
            .await
            .is_err());
        server.cimd.as_mut().unwrap().1.refresh_lifetime_minutes = 0;
        authorization.insert("resource".to_owned(), resource.to_owned());
        assert!(server.authorize(authorization.clone()).await.is_err());
        authorization.insert(
            "resource".to_owned(),
            "https://other.example/mcp".to_owned(),
        );
        assert!(server.authorize(authorization).await.is_err());
    }
}

#[path = "cimd_diagnostics.rs"]
mod diagnostics;
