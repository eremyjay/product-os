use crate::constants::*;
use crate::status_codes::StatusCode;
use crate::util::IPPUtils;
use crate::ProductOSIPPServer;
use crate::{events, logging};
use parking_lot::Mutex;
use product_os_capabilities::Feature;
use product_os_routing::shared::{HeaderMap, MethodRouter, Request, Response};
use product_os_utilities::ProductOSError;
use std::sync::Arc;

#[allow(dead_code)]
#[allow(clippy::await_holding_lock)]
pub fn printer_handler(
    router: &mut product_os_routing::ProductOSRouter,
    printer: Arc<Mutex<dyn Feature>>,
) {
    let route_printer = printer.clone();
    router.set_fallback(
        MethodRouter::new().post(move |headers: HeaderMap, request: Request| {
            let printer = route_printer.clone();
            async move { printer_request_handler(printer, headers, request).await }
        }),
    );
}

pub fn printer_handler_concrete(
    router: &mut product_os_routing::ProductOSRouter,
    printer: Arc<Mutex<ProductOSIPPServer>>,
) {
    let route_printer = printer.clone();
    router.set_fallback(
        MethodRouter::new().post(move |headers: HeaderMap, request: Request| {
            let printer = route_printer.clone();
            async move { printer_request_handler_concrete(printer, headers, request).await }
        }),
    );
}

async fn printer_request_handler(
    _printer_server_arc: Arc<Mutex<dyn Feature>>,
    _headers: HeaderMap,
    _request: Request,
) -> Response {
    ProductOSIPPServer::send_error(
        ProductOSError::GenericError(String::from("IPP Server requires architectural refactoring to work with Feature trait - see printer_handler.rs")),
        StatusCode::ServerErrorInternalError,
        None
    )
}

async fn printer_request_handler_concrete(
    printer_server: Arc<Mutex<ProductOSIPPServer>>,
    headers: HeaderMap,
    request: Request,
) -> Response {
    let log_trace = printer_server.lock().log_trace.clone();
    logging::emit(&log_trace, &events::REQUEST_RECEIVED);
    let content_type = headers
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .map(|s| s.to_string());

    if let Some(ct) = content_type {
        if ct != "application/ipp" {
            logging::emit_rejection(&log_trace, "content_type");
            return ProductOSIPPServer::send_error(
                ProductOSError::GenericError(String::from("Invalid content type")),
                StatusCode::ClientErrorBadRequest,
                None,
            );
        }
    } else {
        logging::emit_rejection(&log_trace, "content_type");
        return ProductOSIPPServer::send_error(
            ProductOSError::GenericError(String::from("Content type missing")),
            StatusCode::ClientErrorBadRequest,
            None,
        );
    }

    let ipp_object =
        match ProductOSIPPServer::ipp_object_from_request_with_log_trace(request, &log_trace).await
        {
            Ok(obj) => obj,
            Err(e) => {
                return ProductOSIPPServer::send_error(e, StatusCode::ClientErrorBadRequest, None);
            }
        };

    if ipp_object.version_major != 1 {
        logging::emit_rejection(&log_trace, "protocol_version");
        return ProductOSIPPServer::send_error(
            ProductOSError::GenericError(String::from("IPP version not supported")),
            StatusCode::ServerErrorVersionNotSupported,
            Some(ipp_object.request_id),
        );
    }

    let request_id = ipp_object.request_id;
    if request_id == 0 {
        logging::emit_rejection(&log_trace, "request_id");
        return ProductOSIPPServer::send_error(
            ProductOSError::GenericError(String::from("Bad request ID 0")),
            StatusCode::ClientErrorBadRequest,
            Some(request_id),
        );
    }

    let operation_id = match u8::try_from(ipp_object.operation_id_or_status_code) {
        Ok(id) => id,
        Err(e) => {
            logging::emit_rejection(&log_trace, "operation_id");
            return ProductOSIPPServer::send_error(
                ProductOSError::GenericError(e.to_string()),
                StatusCode::ServerErrorInternalError,
                Some(request_id),
            );
        }
    };

    if let Err(e) = IPPUtils::validate_operation_attributes(&ipp_object) {
        logging::emit_rejection(&log_trace, "operation_attributes");
        return ProductOSIPPServer::send_error(
            e,
            StatusCode::ClientErrorBadRequest,
            Some(request_id),
        );
    }

    let (groups, status_code) = {
        #[allow(clippy::await_holding_lock)]
        if operation_id == PRINT_JOB {
            let printer_server_for_print =
                printer_server.try_lock_for(core::time::Duration::new(10, 0));
            let (mut printer, processor) = match printer_server_for_print {
                Some(ps) => {
                    let p = ps.printer.clone();
                    let proc = ps.processor.clone();
                    (p, proc)
                }
                None => {
                    logging::emit_lock_timeout(&log_trace, &events::REQUEST_FAILED, "printer_lock");
                    return ProductOSIPPServer::send_error(
                        ProductOSError::GenericError(String::from(
                            "Failed to acquire lock for print job",
                        )),
                        StatusCode::ServerErrorServiceUnavailable,
                        Some(request_id),
                    );
                }
            };

            printer.print_job(ipp_object, processor).await
        } else {
            let printer_server_locked =
                printer_server.try_lock_for(core::time::Duration::new(10, 0));
            match printer_server_locked {
                None => {
                    logging::emit_lock_timeout(&log_trace, &events::REQUEST_FAILED, "printer_lock");
                    return ProductOSIPPServer::send_error(
                        ProductOSError::GenericError(String::from(
                            "Failed to locate printer for use",
                        )),
                        StatusCode::ServerErrorServiceUnavailable,
                        None,
                    );
                }
                Some(mut printer_server) => {
                    let processor = printer_server.processor.clone();

                    match operation_id {
                        VALIDATE_JOB => printer_server.printer.validate_job(ipp_object, processor),
                        GET_PRINTER_ATTRIBUTES => printer_server
                            .printer
                            .get_printer_attributes(ipp_object, processor),
                        GET_JOBS => printer_server.printer.get_jobs(ipp_object, processor),
                        CANCEL_JOB => printer_server.printer.cancel_job(ipp_object, processor),
                        GET_JOB_ATTRIBUTES => printer_server
                            .printer
                            .get_job_attributes(ipp_object, processor),
                        _ => (
                            Err(ProductOSError::GenericError(String::from(
                                "Operation not supported",
                            ))),
                            StatusCode::ServerErrorOperationNotSupported,
                        ),
                    }
                }
            }
        }
    };

    match groups {
        Ok(groups) => ProductOSIPPServer::send_groups(groups, status_code, Some(request_id)),
        Err(e) => {
            if matches!(status_code, StatusCode::ServerErrorOperationNotSupported) {
                logging::emit_rejection(&log_trace, "unsupported_operation");
            } else if (0x0400..0x0500).contains(&(status_code as u16)) {
                logging::emit_error(
                    &log_trace,
                    &events::REQUEST_REJECTED,
                    &e,
                    "operation_dispatch",
                    None,
                    None,
                );
            } else {
                logging::emit_error(
                    &log_trace,
                    &events::REQUEST_FAILED,
                    &e,
                    "operation_dispatch",
                    None,
                    None,
                );
            }
            ProductOSIPPServer::send_error(e, status_code, Some(request_id))
        }
    }
}
