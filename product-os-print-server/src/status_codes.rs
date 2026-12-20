// IPP Status Codes - Part of IPP 1.1 specification
// Some variants may be unused but are kept for API completeness
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
#[repr(u16)]
pub enum StatusCode {
    SuccessfulOk = 0x0000,

    // Successful Status Codes
    SuccessfulOkIgnoredOrSubstitutedAttributes = 0x0001,
    SuccessfulOkConflictingAttributes = 0x0002,

    // Client Error Status Codes
    ClientErrorBadRequest = 0x0400,
    ClientErrorForbidden = 0x0401,
    ClientErrorNotAuthenticated = 0x0402,
    ClientErrorNotAuthorized = 0x0403,
    ClientErrorNotPossible = 0x0404,
    ClientErrorTimeout = 0x0405,
    ClientErrorNotFound = 0x0406,
    ClientErrorGone = 0x0407,
    ClientErrorRequestEntityTooLarge = 0x0408,
    ClientErrorRequestValueTooLong = 0x0409,
    ClientErrorDocumentFormatNotSupported = 0x040a,
    ClientErrorAttributesOrValuesNotSupported = 0x040b,
    ClientErrorUriSchemeNotSupported = 0x040c,
    ClientErrorCharsetNotSupported = 0x040d,
    ClientErrorConflictingAttributes = 0x040e,
    ClientErrorCompressionNotSupported = 0x040f,
    ClientErrorCompressionError = 0x0410,
    ClientErrorDocumentFormatError = 0x0411,
    ClientErrorDocumentAccessError = 0x0412,

    // Server Error Status Codes
    ServerErrorInternalError = 0x0500,
    ServerErrorOperationNotSupported = 0x0501,
    ServerErrorServiceUnavailable = 0x0502,
    ServerErrorVersionNotSupported = 0x0503,
    ServerErrorDeviceError = 0x0504,
    ServerErrorTemporaryError = 0x0505,
    ServerErrorNotAcceptingJobs = 0x0506,
    ServerErrorBusy = 0x0507,
    ServerErrorJobCanceled = 0x0508,
    ServerErrorMultipleDocumentJobsNotSupported = 0x0509,
}

impl StatusCode {
    pub fn code_to_string<'a>(status: StatusCode) -> &'a str {
        let status_value = status as u16;

        let status_codes: [(u16, &str); 32] = [
            (0x0000, "successful-ok"),
            (0x0001, "successful-ok-ignored-or-substituted-attributes"),
            (0x0002, "successful-ok-conflicting-attributes"),
            // Client Error Status Codes
            (0x0400, "client-error-bad-request"),
            (0x0401, "client-error-forbidden"),
            (0x0402, "client-error-not-authenticated"),
            (0x0403, "client-error-not-authorized"),
            (0x0404, "client-error-not-possible"),
            (0x0405, "client-error-timeout"),
            (0x0406, "client-error-not-found"),
            (0x0407, "client-error-gone"),
            (0x0408, "client-error-request-entity-too-large"),
            (0x0409, "client-error-request-value-too-long"),
            (0x040a, "client-error-document-format-not-supported"),
            (0x040b, "client-error-attributes-or-values-not-supported"),
            (0x040c, "client-error-uri-scheme-not-supported"),
            (0x040d, "client-error-charset-not-supported"),
            (0x040e, "client-error-conflicting-attributes"),
            (0x040f, "client-error-compression-not-supported"),
            (0x0410, "client-error-compression-error"),
            (0x0411, "client-error-document-format-error"),
            (0x0412, "client-error-document-access-error"),
            // Server Error Status Codes
            (0x0500, "server-error-internal-error"),
            (0x0501, "server-error-operation-not-supported"),
            (0x0502, "server-error-service-unavailable"),
            (0x0503, "server-error-version-not-supported"),
            (0x0504, "server-error-device-error"),
            (0x0505, "server-error-temporary-error"),
            (0x0506, "server-error-not-accepting-jobs"),
            (0x0507, "server-error-busy"),
            (0x0508, "server-error-job-canceled"),
            (0x0509, "server-error-multiple-document-jobs-not-supported"),
        ];

        for (code, string) in status_codes {
            if code == status_value {
                return string;
            }
        }

        ""
    }
}

impl std::fmt::Display for StatusCode {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:?}", self)
        // or, alternatively:
        // fmt::Debug::fmt(self, f)
    }
}
