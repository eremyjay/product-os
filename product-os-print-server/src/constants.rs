// IPP Protocol Constants - Part of IPP 1.1 specification
// Some constants may be unused but are kept for API completeness
#![allow(dead_code)]

use product_os_request::StatusCode;

// Values
pub const FALSE: u8 = 0x00;
pub const TRUE: u8 = 0x01;

// Operation Ids
pub const PRINT_JOB: u8 = 0x02;
pub const PRINT_URI: u8 = 0x03;
pub const VALIDATE_JOB: u8 = 0x04;
pub const CREATE_JOB: u8 = 0x05;
pub const SEND_DOCUMENT: u8 = 0x06;
pub const SEND_URI: u8 = 0x07;
pub const CANCEL_JOB: u8 = 0x08;
pub const GET_JOB_ATTRIBUTES: u8 = 0x09;
pub const GET_JOBS: u8 = 0x0a;
pub const GET_PRINTER_ATTRIBUTES: u8 = 0x0b;
pub const HOLD_JOB: u8 = 0x0c;
pub const RELEASE_JOB: u8 = 0x0d;
pub const RESTART_JOB: u8 = 0x0e;
pub const PAUSE_PRINTER: u8 = 0x10;
pub const RESUME_PRINTER: u8 = 0x11;
pub const PURGE_JOBS: u8 = 0x12;

// Delimiter Tags
pub const OPERATION_ATTRIBUTES_TAG: u8 = 0x01;
pub const JOB_ATTRIBUTES_TAG: u8 = 0x02;
pub const END_OF_ATTRIBUTES_TAG: u8 = 0x03;
pub const PRINTER_ATTRIBUTES_TAG: u8 = 0x04;
pub const UNSUPPORTED_ATTRIBUTES_TAG: u8 = 0x05;

// Value Tags (out-of-band)
pub const UNSUPPORTED: u8 = 0x10;
pub const UNKNOWN: u8 = 0x12;
pub const NO_VALUE: u8 = 0x13;

// Value Tags (integer)
pub const INTEGER: u8 = 0x21;
pub const BOOLEAN: u8 = 0x22;
pub const ENUM: u8 = 0x23;

// Value Tags (octet-string)
pub const OCTET_STRING: u8 = 0x30; // with unspecified format
pub const DATE_TIME: u8 = 0x31;
pub const RESOLUTION: u8 = 0x32;
pub const RANGE_OF_INTEGER: u8 = 0x33;
pub const TEXT_WITH_LANG: u8 = 0x35;
pub const NAME_WITH_LANG: u8 = 0x36;

// Value Tags (character-string)
pub const TEXT_WITHOUT_LANG: u8 = 0x41;
pub const NAME_WITHOUT_LANG: u8 = 0x42;
pub const KEYWORD: u8 = 0x44;
pub const URI: u8 = 0x45;
pub const URI_SCHEME: u8 = 0x46;
pub const CHARSET: u8 = 0x47;
pub const NATURAL_LANG: u8 = 0x48;
pub const MIME_MEDIA_TYPE: u8 = 0x49;

// Successful Status Codes
pub const SUCCESSFUL_OK: u16 = 0x0000;
pub const SUCCESSFUL_OK_IGNORED_OR_SUBSTITUTED_ATTRIBUTES: u16 = 0x0001;
pub const SUCCESSFUL_OK_CONFLICTING_ATTRIBUTES: u16 = 0x0002;

// Client Error Status Codes
pub const CLIENT_ERROR_BAD_REQUEST: u16 = 0x0400;
pub const CLIENT_ERROR_FORBIDDEN: u16 = 0x0401;
pub const CLIENT_ERROR_NOT_AUTHENTICATED: u16 = 0x0402;
pub const CLIENT_ERROR_NOT_AUTHORIZED: u16 = 0x0403;
pub const CLIENT_ERROR_NOT_POSSIBLE: u16 = 0x0404;
pub const CLIENT_ERROR_TIMEOUT: u16 = 0x0405;
pub const CLIENT_ERROR_NOT_FOUND: u16 = 0x0406;
pub const CLIENT_ERROR_GONE: u16 = 0x0407;
pub const CLIENT_ERROR_REQUEST_ENTITY_TOO_LARGE: u16 = 0x0408;
pub const CLIENT_ERROR_REQUEST_VALUE_TOO_LONG: u16 = 0x0409;
pub const CLIENT_ERROR_DOCUMENT_FORMAT_NOT_SUPPORTED: u16 = 0x040a;
pub const CLIENT_ERROR_ATTRIBUTES_OR_VALUES_NOT_SUPPORTED: u16 = 0x040b;
pub const CLIENT_ERROR_URI_SCHEME_NOT_SUPPORTED: u16 = 0x040c;
pub const CLIENT_ERROR_CHARSET_NOT_SUPPORTED: u16 = 0x040d;
pub const CLIENT_ERROR_CONFLICTING_ATTRIBUTES: u16 = 0x040e;
pub const CLIENT_ERROR_COMPRESSION_NOT_SUPPORTED: u16 = 0x040f;
pub const CLIENT_ERROR_COMPRESSION_ERROR: u16 = 0x0410;
pub const CLIENT_ERROR_DOCUMENT_FORMAT_ERROR: u16 = 0x0411;
pub const CLIENT_ERROR_DOCUMENT_ACCESS_ERROR: u16 = 0x0412;

// Server Error Status Codes
pub const SERVER_ERROR_INTERNAL_ERROR: u16 = 0x0500;
pub const SERVER_ERROR_OPERATION_NOT_SUPPORTED: u16 = 0x0501;
pub const SERVER_ERROR_SERVICE_UNAVAILABLE: u16 = 0x0502;
pub const SERVER_ERROR_VERSION_NOT_SUPPORTED: u16 = 0x0503;
pub const SERVER_ERROR_DEVICE_ERROR: u16 = 0x0504;
pub const SERVER_ERROR_TEMPORARY_ERROR: u16 = 0x0505;
pub const SERVER_ERROR_NOT_ACCEPTING_JOBS: u16 = 0x0506;
pub const SERVER_ERROR_BUSY: u16 = 0x0507;
pub const SERVER_ERROR_JOB_CANCELED: u16 = 0x0508;
pub const SERVER_ERROR_MULTIPLE_DOCUMENT_JOBS_NOT_SUPPORTED: u16 = 0x0509;

// Printer states
pub const PRINTER_IDLE: u8 = 3;
pub const PRINTER_PROCESSING: u8 = 4;
pub const PRINTER_STOPPED: u8 = 5;

// Job states
pub const JOB_PENDING: u8 = 3;
pub const JOB_PENDING_HELD: u8 = 4;
pub const JOB_PROCESSING: u8 = 5;
pub const JOB_PROCESSING_STOPPED: u8 = 6;
pub const JOB_CANCELED: u8 = 7;
pub const JOB_ABORTED: u8 = 8;
pub const JOB_COMPLETED: u8 = 9;

pub fn map_ipp_code_to_http_code(code: u16) -> StatusCode {
    match code {
        // Successful Status Codes
        SUCCESSFUL_OK
        | SUCCESSFUL_OK_IGNORED_OR_SUBSTITUTED_ATTRIBUTES
        | SUCCESSFUL_OK_CONFLICTING_ATTRIBUTES => StatusCode::OK,

        // Client Error Status Codes
        CLIENT_ERROR_BAD_REQUEST => StatusCode::BAD_REQUEST,
        CLIENT_ERROR_FORBIDDEN => StatusCode::FORBIDDEN,
        CLIENT_ERROR_NOT_AUTHENTICATED => StatusCode::FORBIDDEN,
        CLIENT_ERROR_NOT_AUTHORIZED => StatusCode::UNAUTHORIZED,
        CLIENT_ERROR_NOT_POSSIBLE => StatusCode::METHOD_NOT_ALLOWED,
        CLIENT_ERROR_TIMEOUT => StatusCode::REQUEST_TIMEOUT,
        CLIENT_ERROR_NOT_FOUND => StatusCode::NOT_FOUND,
        CLIENT_ERROR_GONE => StatusCode::GONE,
        CLIENT_ERROR_REQUEST_ENTITY_TOO_LARGE | CLIENT_ERROR_REQUEST_VALUE_TOO_LONG => {
            StatusCode::PAYLOAD_TOO_LARGE
        }
        CLIENT_ERROR_DOCUMENT_FORMAT_NOT_SUPPORTED
        | CLIENT_ERROR_ATTRIBUTES_OR_VALUES_NOT_SUPPORTED
        | CLIENT_ERROR_URI_SCHEME_NOT_SUPPORTED
        | CLIENT_ERROR_CHARSET_NOT_SUPPORTED
        | CLIENT_ERROR_COMPRESSION_NOT_SUPPORTED => StatusCode::UNSUPPORTED_MEDIA_TYPE,
        CLIENT_ERROR_CONFLICTING_ATTRIBUTES => StatusCode::CONFLICT,
        CLIENT_ERROR_COMPRESSION_ERROR
        | CLIENT_ERROR_DOCUMENT_FORMAT_ERROR
        | CLIENT_ERROR_DOCUMENT_ACCESS_ERROR => StatusCode::BAD_REQUEST,

        // Server Error Status Codes
        SERVER_ERROR_INTERNAL_ERROR => StatusCode::INTERNAL_SERVER_ERROR,
        SERVER_ERROR_OPERATION_NOT_SUPPORTED => StatusCode::METHOD_NOT_ALLOWED,
        SERVER_ERROR_SERVICE_UNAVAILABLE => StatusCode::SERVICE_UNAVAILABLE,
        SERVER_ERROR_VERSION_NOT_SUPPORTED => StatusCode::HTTP_VERSION_NOT_SUPPORTED,
        SERVER_ERROR_DEVICE_ERROR => StatusCode::INTERNAL_SERVER_ERROR,
        SERVER_ERROR_TEMPORARY_ERROR => StatusCode::INTERNAL_SERVER_ERROR,
        SERVER_ERROR_NOT_ACCEPTING_JOBS => StatusCode::GATEWAY_TIMEOUT,
        SERVER_ERROR_BUSY => StatusCode::GATEWAY_TIMEOUT,
        SERVER_ERROR_JOB_CANCELED => StatusCode::GONE,
        SERVER_ERROR_MULTIPLE_DOCUMENT_JOBS_NOT_SUPPORTED => StatusCode::NOT_ACCEPTABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
