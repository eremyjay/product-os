//! # Product OS Print Server
//!
//! IPP (Internet Printing Protocol) 1.1 server for Rust.
//!
//! The server handles print jobs and printer attributes and integrates with the
//! Product OS capabilities framework.
//!
//! ## Features
//!
//! - **IPP 1.1**: Print jobs and printer attributes
//! - **mDNS Discovery**: Automatic printer discovery on the local network
//! - **Async I/O**: Uses Tokio
//! - **Job Processing**: Implement the processor trait for custom print handling
//! - **Product OS Integration**: Uses the capabilities framework
//!
//! ## Quick Start
//!
//! ```rust,no_run
//! use product_os_print_server::{ProductOSIPPServer, ProductOSIPPProcessor};
//! use std::sync::Arc;
//! use async_trait::async_trait;
//! use product_os_utilities::ProductOSError;
//!
//! // Implement a custom print processor
//! struct MyProcessor;
//!
//! #[async_trait]
//! impl ProductOSIPPProcessor for MyProcessor {
//!     async fn process(&self, id: usize, data: Vec<u8>) -> Result<(), ProductOSError> {
//!         // Handle print job data
//!         println!("Processing job {} with {} bytes", id, data.len());
//!         Ok(())
//!     }
//!
//!     async fn cancel(&self, id: usize) -> Result<(), ProductOSError> {
//!         println!("Cancelling job {}", id);
//!         Ok(())
//!     }
//! }
//!
//! // Create and configure the print server
//! let processor = Arc::new(MyProcessor);
//! let server = ProductOSIPPServer::new(
//!     "My Printer".to_string(),
//!     "ipp://localhost:631/printers/my-printer".to_string(),
//!     631,
//!     false,
//!     processor
//! );
//! ```
//!
//! ## Architecture
//!
//! The print server is built around several key components:
//!
//! - **ProductOSIPPServer**: The main server struct that manages the printer and handles requests
//! - **ProductOSIPPProcessor**: A trait for implementing custom print job processing
//! - **Encoder/Decoder**: Handles IPP protocol encoding and decoding
//! - **Printer Management**: Manages printer state, attributes, and job queue
//!
//! ## IPP Operations Supported
//!
//! - Print-Job
//! - Validate-Job
//! - Get-Printer-Attributes
//! - Get-Jobs
//! - Cancel-Job
//! - Get-Job-Attributes
//!
//! ## Cargo Features
//!
//! | Feature | Default | Description |
//! |---------|---------|-------------|
//! | `std` | Yes | Standard library support (`serde/std`, `serde_json/std`) |
//! | `compression` | Yes | IPP data compression/decompression via `flate2` |
//! | `discovery` | Yes | Pure-Rust mDNS printer advertisement |
//! | `logging` | Yes | Structured logging via `tracing` |
//! | `minimal` | No | Minimal build with no optional dependencies |
//! | `serde-support` | No | **Deprecated** -- no-op |
//! | `job-naming` | No | **Deprecated** -- no-op |
//!
//! ## Security
//!
//! The server supports both IPP (insecure) and IPPS (secure over TLS) modes.
//! Set the `is_secure` parameter when creating the server to enable TLS.

use crate::constants::*;
use crate::encoder::{ProductOSIPPGroup, ProductOSIPPObject};
use crate::groups::IPPGroups;
use crate::printer::ProductOSIPPPrinter;
pub use crate::processor::ProductOSIPPProcessor;
use crate::status_codes::StatusCode;
use crate::util::IPPUtils;
use async_trait::async_trait;
#[cfg(feature = "discovery")]
use mdns_sd::{ServiceDaemon, ServiceInfo};
use parking_lot::Mutex;
use product_os_capabilities::{Feature, RegistryFeature, RegistryService, Service};
use product_os_log_trace::LogTrace;
use product_os_request::{Request, Response};
use product_os_router::shared::{Body, IntoResponse};
use product_os_utilities::ProductOSError;
use serde_json::Value;
#[cfg(feature = "compression")]
use std::io::Read;
use std::sync::Arc;

mod constants;
mod encoder;
pub mod events;
mod groups;
mod job;
mod logging;
mod printer;
mod printer_handler;
mod processor;
mod status_codes;
mod util;

/// The main IPP print server.
///
/// `ProductOSIPPServer` manages an IPP 1.1 compliant print server that can handle
/// print jobs, manage printer attributes, and advertise the printer via mDNS.
///
/// # Examples
///
/// ```rust,no_run
/// use product_os_print_server::{ProductOSIPPServer, ProductOSIPPProcessor};
/// use std::sync::Arc;
/// # use async_trait::async_trait;
/// # use product_os_utilities::ProductOSError;
/// # struct MyProcessor;
/// # #[async_trait]
/// # impl ProductOSIPPProcessor for MyProcessor {
/// #     async fn process(&self, _id: usize, _data: Vec<u8>) -> Result<(), ProductOSError> { Ok(()) }
/// #     async fn cancel(&self, _id: usize) -> Result<(), ProductOSError> { Ok(()) }
/// # }
///
/// let processor = Arc::new(MyProcessor);
/// let server = ProductOSIPPServer::new(
///     "Office Printer".to_string(),
///     "ipp://localhost:631/printers/office".to_string(),
///     631,
///     false, // not secure
///     processor
/// );
/// ```
///
/// # Thread Safety
///
/// `ProductOSIPPServer` implements `Send` and `Sync`, making it safe to share
/// across threads when wrapped in an `Arc<Mutex<_>>`.
pub struct ProductOSIPPServer {
    printer: ProductOSIPPPrinter,
    is_secure: bool,
    processor: Arc<dyn ProductOSIPPProcessor>,
    pub(crate) log_trace: LogTrace,
    #[cfg(feature = "discovery")]
    discovery: Mutex<Option<ServiceDaemon>>,
}

impl ProductOSIPPServer {
    /// Creates a new IPP print server.
    ///
    /// # Arguments
    ///
    /// * `name` - The human-readable name of the printer (e.g., "Office Printer")
    /// * `uri` - The IPP URI where the printer will be accessible (e.g., "ipp://localhost:631/printers/office")
    /// * `port` - The port number the server will listen on (typically 631 for IPP)
    /// * `is_secure` - Whether to use IPPS (IPP over TLS). If true, uses "ipps://" protocol
    /// * `processor` - An `Arc` to a processor implementing `ProductOSIPPProcessor` for handling print jobs
    ///
    /// # Returns
    ///
    /// A new `ProductOSIPPServer` instance ready to handle IPP requests.
    ///
    /// # Panics
    ///
    /// Panics if the `uri` parameter is empty or malformed.
    ///
    /// # Examples
    ///
    /// ```rust,no_run
    /// # use product_os_print_server::{ProductOSIPPServer, ProductOSIPPProcessor};
    /// # use std::sync::Arc;
    /// # use async_trait::async_trait;
    /// # use product_os_utilities::ProductOSError;
    /// # struct MyProcessor;
    /// # #[async_trait]
    /// # impl ProductOSIPPProcessor for MyProcessor {
    /// #     async fn process(&self, _id: usize, _data: Vec<u8>) -> Result<(), ProductOSError> { Ok(()) }
    /// #     async fn cancel(&self, _id: usize) -> Result<(), ProductOSError> { Ok(()) }
    /// # }
    /// let processor = Arc::new(MyProcessor);
    ///
    /// // Create an insecure IPP server
    /// let server = ProductOSIPPServer::new(
    ///     "My Printer".to_string(),
    ///     "ipp://192.168.1.100:631/printers/main".to_string(),
    ///     631,
    ///     false,
    ///     processor.clone()
    /// );
    ///
    /// // Create a secure IPPS server
    /// let secure_server = ProductOSIPPServer::new(
    ///     "Secure Printer".to_string(),
    ///     "ipps://192.168.1.100:631/printers/secure".to_string(),
    ///     631,
    ///     true,
    ///     processor
    /// );
    /// ```
    pub fn new(
        name: String,
        uri: String,
        port: u16,
        is_secure: bool,
        processor: Arc<dyn ProductOSIPPProcessor>,
    ) -> Self {
        Self::new_with_log_trace(name, uri, port, is_secure, processor, LogTrace::noop())
    }

    /// Creates an IPP server with an explicitly supplied consumer event hook.
    pub fn new_with_log_trace(
        name: String,
        uri: String,
        port: u16,
        is_secure: bool,
        processor: Arc<dyn ProductOSIPPProcessor>,
        log_trace: LogTrace,
    ) -> Self {
        Self {
            printer: ProductOSIPPPrinter::new_with_log_trace(name, uri, port, log_trace.clone()),
            is_secure,
            processor,
            log_trace,
            #[cfg(feature = "discovery")]
            discovery: Mutex::new(None),
        }
    }

    /// Advertises the printer on the local network using mDNS.
    ///
    /// With the `discovery` feature disabled this is a no-op.
    #[cfg(feature = "discovery")]
    pub async fn enable_discovery(&self) {
        if self.register_discovery().is_err() {
            logging::emit_detail(&self.log_trace, &events::DISCOVERY_FAILED, "registration_failed",
                "The printer could not be advertised through local discovery. Check the discovery daemon and printer configuration.",
                "discovery_register", None, None);
        }
    }

    #[cfg(feature = "discovery")]
    fn register_discovery(&self) -> Result<(), String> {
        let mut discovery = self.discovery.lock();
        if discovery.is_some() {
            return Ok(());
        }
        let host = hostname::get()
            .ok()
            .and_then(|name| name.into_string().ok())
            .unwrap_or_else(|| "product-os-printer".into());
        let label: String = host
            .split('.')
            .next()
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(63)
            .collect();
        let host = format!(
            "{}.local.",
            if label.is_empty() {
                "product-os-printer"
            } else {
                &label
            }
        );
        let resource = self.printer.get_uri().path().trim_start_matches('/');
        let info = printer_service_info(
            self.is_secure,
            self.printer.get_name(),
            &host,
            self.printer.get_port(),
            resource,
        )
        .map_err(|error| error.to_string())?;
        let daemon = ServiceDaemon::new().map_err(|error| error.to_string())?;
        if let Err(error) = daemon.register(info) {
            let _ = daemon.shutdown();
            return Err(error.to_string());
        }
        *discovery = Some(daemon);
        Ok(())
    }

    #[cfg(not(feature = "discovery"))]
    pub async fn enable_discovery(&self) {
        // Discovery disabled at compile time
    }

    pub async fn ipp_object_from_request(
        request: Request<Body>,
    ) -> Result<ProductOSIPPObject, ProductOSError> {
        Self::ipp_object_from_request_with_log_trace(request, &LogTrace::noop()).await
    }

    /// Decode an IPP body with stage-specific diagnostics and no document content export.
    pub async fn ipp_object_from_request_with_log_trace(
        request: Request<Body>,
        log_trace: &LogTrace,
    ) -> Result<ProductOSIPPObject, ProductOSError> {
        let request_bytes = match IPPUtils::request_to_bytes(request).await {
            Ok(bytes) => bytes,
            Err(e) => {
                logging::emit_error(
                    log_trace,
                    &events::REQUEST_FAILED,
                    &e,
                    "body_read",
                    None,
                    None,
                );
                return Err(e);
            }
        };

        let mut ipp_object = match IPPUtils::bytes_to_ipp_object(request_bytes.as_slice()) {
            Ok(object) => object,
            Err(e) => {
                logging::emit_rejection(log_trace, "decode");
                return Err(e);
            }
        };

        match ipp_object.groups.first() {
            None => Ok(ipp_object),
            Some(group) => {
                let compression_value =
                    IPPUtils::get_first_value_for_name(&group.attributes, "compression");
                let compression = match &compression_value {
                    None => "none",
                    Some(Value::String(s)) => s.as_str(),
                    Some(_) => {
                        logging::emit_rejection(log_trace, "compression_attribute");
                        return Err(ProductOSError::GenericError(String::from(
                            "Format problem for compression",
                        )));
                    }
                };

                let data_bytes_decompressed = match compression {
                    "none" => ipp_object.data,
                    #[cfg(feature = "compression")]
                    "deflate" => {
                        let mut decoder =
                            flate2::read::DeflateDecoder::new(ipp_object.data.as_slice());
                        let mut contents = Vec::new();
                        match decoder.read_to_end(&mut contents) {
                            Ok(_content_length) => contents,
                            Err(error) => {
                                logging::emit_rejection(log_trace, "decompression_failed");
                                return Err(ProductOSError::GenericError(format!(
                                    "Failed to decompress using Deflate - error: {:?}",
                                    error
                                )));
                            }
                        }
                    }
                    #[cfg(feature = "compression")]
                    "gzip" => {
                        let mut decoder = flate2::read::GzDecoder::new(ipp_object.data.as_slice());
                        let mut contents = Vec::new();
                        match decoder.read_to_end(&mut contents) {
                            Ok(_content_length) => contents,
                            Err(error) => {
                                logging::emit_rejection(log_trace, "decompression_failed");
                                return Err(ProductOSError::GenericError(format!(
                                    "Failed to decompress using Gzip - error: {:?}",
                                    error
                                )));
                            }
                        }
                    }
                    _ => {
                        logging::emit_rejection(log_trace, "unsupported_compression");
                        return Err(ProductOSError::GenericError(String::from(
                            "Compression not supported",
                        )));
                    }
                };

                ipp_object.data = data_bytes_decompressed;

                Ok(ipp_object)
            }
        }
    }

    pub fn send_groups(
        mut groups: Vec<ProductOSIPPGroup>,
        status: StatusCode,
        request_id: Option<u32>,
    ) -> Response<Body> {
        let request_id = request_id.unwrap_or(1);

        let mut response_groups = Vec::with_capacity(groups.len() + 1);
        response_groups.push(IPPGroups::operation_attributes_tag(status, None));

        for group in &mut groups {
            if group.tag == OPERATION_ATTRIBUTES_TAG {
                response_groups[0].attributes.append(&mut group.attributes);
            } else {
                response_groups.push(group.clone());
            }
        }

        let status_u16 = status as u16;

        let mut response = Vec::new();
        let response_object = ProductOSIPPObject {
            version_major: 1,
            version_minor: 1,
            operation_id_or_status_code: status_u16,
            request_id,
            groups: response_groups,
            data: Vec::new(),
        };

        match ProductOSIPPObject::encode(response_object, &mut response, None) {
            Ok(_) => Response::builder()
                .status(product_os_request::StatusCode::OK)
                .header("content-type", "application/ipp")
                .header("content-length", response.len())
                .body(Body::from(response))
                .unwrap(),
            Err(e) => ProductOSIPPServer::send_error(
                e,
                StatusCode::ServerErrorInternalError,
                Some(request_id),
            ),
        }
    }

    pub fn send_error(
        error: ProductOSError,
        status: StatusCode,
        request_id: Option<u32>,
    ) -> Response<Body> {
        let request_id = request_id.unwrap_or(1);

        let response_groups = vec![IPPGroups::operation_attributes_tag(status, Some(error))];

        let status_u16 = status as u16;

        let mut error_response = Vec::new();
        let response_object = ProductOSIPPObject {
            version_major: 1,
            version_minor: 1,
            operation_id_or_status_code: status_u16,
            request_id,
            groups: response_groups,
            data: Vec::new(),
        };

        ProductOSIPPObject::encode(response_object, &mut error_response, None).unwrap();
        Response::builder()
            .status(product_os_request::StatusCode::OK)
            .header("content-type", "application/ipp")
            .header("content-length", error_response.len())
            .body(Body::from(error_response))
            .unwrap()
    }
}

#[cfg(feature = "discovery")]
fn printer_service_info(
    secure: bool,
    name: &str,
    host: &str,
    port: u16,
    resource: &str,
) -> Result<ServiceInfo, mdns_sd::Error> {
    let protocol = if secure {
        "_ipps._tcp.local."
    } else {
        "_ipp._tcp.local."
    };
    let properties = [("txtvers", "1"), ("rp", resource), ("ty", name)];
    ServiceInfo::new(protocol, name, host, "", port, &properties[..])
        .map(ServiceInfo::enable_addr_auto)
}

#[cfg(all(test, feature = "discovery"))]
mod discovery_tests {
    use super::printer_service_info;

    #[test]
    fn advertises_ipp_and_ipps_resources() {
        for (secure, protocol) in [(false, "_ipp._tcp.local."), (true, "_ipps._tcp.local.")] {
            let info =
                printer_service_info(secure, "Office", "printer.local.", 631, "printers/office")
                    .expect("valid printer advertisement");
            assert_eq!(info.get_type(), protocol);
            assert_eq!(info.get_port(), 631);
            assert_eq!(info.get_property_val_str("rp"), Some("printers/office"));
            assert_eq!(info.get_property_val_str("ty"), Some("Office"));
        }
    }
}

#[cfg(feature = "discovery")]
impl Drop for ProductOSIPPServer {
    fn drop(&mut self) {
        if let Some(daemon) = self.discovery.get_mut().take() {
            let _ = daemon.shutdown();
        }
    }
}

#[async_trait]
impl Feature for ProductOSIPPServer {
    async fn register(
        &self,
        _feature: Arc<dyn Feature>,
        _base_path: String,
        _router: &mut product_os_router::ProductOSRouter,
    ) -> RegistryFeature {
        panic!("Immutable IPP Print Server not allowed to be registered")
    }

    async fn register_mut(
        &self,
        _feature: Arc<Mutex<dyn Feature>>,
        base_path: String,
        router: &mut product_os_router::ProductOSRouter,
    ) -> RegistryFeature {
        // Clone self into a new Arc<Mutex<ProductOSIPPServer>> to pass to the handler
        // This way we have the concrete type, not dyn Feature
        let server_clone = Arc::new(Mutex::new(ProductOSIPPServer {
            printer: self.printer.clone(),
            is_secure: self.is_secure,
            processor: self.processor.clone(),
            log_trace: self.log_trace.clone(),
            #[cfg(feature = "discovery")]
            discovery: Mutex::new(None),
        }));

        printer_handler::printer_handler_concrete(router, server_clone);

        let path_string = match base_path.as_str() {
            "" => "/*fallback_path".to_string(),
            _ => base_path.clone(),
        };

        RegistryFeature {
            identifier: "IPPServer".to_string(),
            paths: vec![path_string],
            feature: None,
            feature_mut: Some(_feature),
        }
    }

    fn identifier(&self) -> String {
        "IPPServer".to_string()
    }

    async fn request(
        &self,
        _action: &product_os_capabilities::What,
        _input: &Option<serde_json::Value>,
        _semver: &str,
    ) -> product_os_router::shared::Response {
        // browser_handler::browser_request_process(request, Value::Object(serde_json::Map::new()), &mut self).await.into_response()
        Response::builder()
            .status(product_os_request::StatusCode::SERVICE_UNAVAILABLE)
            .body(Body::from("{}"))
            .unwrap()
            .into_response()
    }

    async fn request_mut(
        &mut self,
        _action: &product_os_capabilities::What,
        _input: &Option<serde_json::Value>,
        _semver: &str,
    ) -> product_os_router::shared::Response {
        self.request(_action, _input, _semver).await
    }

    async fn init_feature(&self) -> Result<(), ()> {
        panic!("Immutable IPP Print Server not allowed to be init")
    }

    async fn init_feature_mut(&mut self) -> Result<(), ()> {
        Ok(())
    }
}

#[async_trait]
impl Service for ProductOSIPPServer {
    async fn register(&self, _service: Arc<dyn Service>) -> RegistryService {
        panic!("Not allowed to register immutable printer service")
    }

    async fn register_mut(&self, service: Arc<Mutex<dyn Service>>) -> RegistryService {
        RegistryService {
            identifier: "IPPServer".to_string(),
            key: String::new(),
            kind: "IPPServer".to_string(),
            active: false,
            enabled: false,
            created_at: Default::default(),
            updated_at: Default::default(),
            service: None,
            service_mut: Some(service),
        }
    }

    fn identifier(&self) -> String {
        "IPPServer".to_string()
    }

    fn key(&self) -> String {
        String::new()
    }

    fn is_enabled(&self) -> bool {
        true
    }

    fn is_active(&self) -> bool {
        true
    }

    async fn status(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn start(&self) -> Result<(), ()> {
        todo!()
    }

    async fn stop(&self) -> Result<(), ()> {
        todo!()
    }

    async fn restart(&self) -> Result<(), ()> {
        todo!()
    }

    async fn start_mut(&mut self) -> Result<(), ()> {
        self.printer.start();
        self.enable_discovery().await;
        Ok(())
    }

    async fn stop_mut(&mut self) -> Result<(), ()> {
        #[cfg(feature = "discovery")]
        if let Some(daemon) = self.discovery.get_mut().take() {
            let _ = daemon.shutdown();
        }
        self.printer.stop();
        Ok(())
    }

    async fn restart_mut(&mut self) -> Result<(), ()> {
        todo!()
    }
}
