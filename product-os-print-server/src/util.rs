use crate::constants::{KEYWORD, OPERATION_ATTRIBUTES_TAG};
use crate::encoder::{ProductOSIPPAttribute, ProductOSIPPObject};
use chrono::{DateTime, Utc};
use product_os_request::Request;
use product_os_routing::shared::Body;
use product_os_utilities::ProductOSError;
use serde_json::Value;

pub const ATTR_GROUPS: [&str; 4] = [
    "all",
    "job-template",
    "job-description",
    "printer-description",
];

pub const ATTR_GROUP_PRINTER_DESC: [&str; 37] = [
    "printer-uri-supported",
    "uri-security-supported",
    "uri-authentication-supported",
    "printer-name",
    "printer-location",
    "printer-info",
    "printer-more-info",
    "printer-driver-installer",
    "printer-make-and-model",
    "printer-more-info-manufacturer",
    "printer-state",
    "printer-state-reasons",
    "printer-state-message",
    "ipp-versions-supported",
    "operations-supported",
    "multiple-document-jobs-supported",
    "charset-configured",
    "charset-supported",
    "natural-language-configured",
    "generated-natural-language-supported",
    "document-format-default",
    "document-format-supported",
    "printer-is-accepting-jobs",
    "queued-job-count",
    "printer-message-from-operator",
    "color-supported",
    "reference-uri-schemes-supported",
    "pdl-override-supported",
    "printer-up-time",
    "printer-current-time",
    "multiple-operation-time-out",
    "compression-supported",
    "job-k-octets-supported",
    "job-impressions-supported",
    "job-media-sheets-supported",
    "pages-per-minute",
    "pages-per-minute-color",
];

pub const ATTR_GROUP_JOB_TMPL: [&str; 13] = [
    "job-priority",
    "job-hold-until",
    "job-sheets",
    "multiple-document-handling",
    "copies",
    "finishings",
    "page-ranges",
    "sides",
    "number-up",
    "orientation-requested",
    "media",
    "printer-resolution",
    "print-quality",
];

pub const ATTR_GROUP_JOB_DESC: [&str; 30] = [
    "job-uri",
    "job-id",
    "job-printer-uri",
    "job-more-info",
    "job-name",
    "job-originating-user-name",
    "job-state",
    "job-state-reasons",
    "job-state-message",
    "job-detailed-status-messages",
    "job-document-access-errors",
    "number-of-documents",
    "output-device-assigned",
    "time-at-creation",
    "time-at-processing",
    "time-at-completed",
    "job-printer-up-time",
    "date-time-at-creation",
    "date-time-at-processing",
    "date-time-at-completed",
    "number-of-intervening-jobs",
    "job-message-from-operator",
    "job-k-octets",
    "job-impressions",
    "job-media-sheets",
    "job-k-octets-processed",
    "job-impressions-completed",
    "job-media-sheets-completed",
    "attributes-charset",
    "attributes-natural-language",
];

pub struct IPPUtils {}

impl IPPUtils {
    pub fn time(dt: DateTime<Utc>, start_time: Option<DateTime<Utc>>) -> i64 {
        let start_time = match start_time {
            None => Utc::now(),
            Some(s) => s,
        };
        start_time.signed_duration_since(dt).num_seconds()
    }

    #[allow(dead_code)]
    pub fn find_one_by_key(arr: &[ProductOSIPPAttribute], key: &str) -> Option<Vec<Value>> {
        for attribute in arr {
            if attribute.name == key {
                return Some(attribute.value.to_owned());
            }
        }

        None
    }

    pub fn get_first_value_for_name(
        attributes: &[ProductOSIPPAttribute],
        name: &str,
    ) -> Option<Value> {
        for attribute in attributes {
            if attribute.name == name {
                return attribute.value.first().cloned();
            }
        }
        None
    }

    pub async fn request_to_bytes(request: Request<Body>) -> Result<Vec<u8>, ProductOSError> {
        use http_body_util::BodyExt;

        // Security: Limit max request size to 100MB to prevent DoS attacks
        const MAX_REQUEST_SIZE: usize = 100 * 1024 * 1024;

        let (_parts, body) = request.into_parts();
        let collected = body
            .collect()
            .await
            .map_err(|e| ProductOSError::GenericError(e.to_string()))?;

        let bytes = collected.to_bytes();

        if bytes.len() > MAX_REQUEST_SIZE {
            return Err(ProductOSError::GenericError(format!(
                "Request size {} exceeds maximum allowed size of {} bytes",
                bytes.len(),
                MAX_REQUEST_SIZE
            )));
        }

        Ok(bytes.to_vec())
    }

    pub fn bytes_to_ipp_object(bytes: &[u8]) -> Result<ProductOSIPPObject, ProductOSError> {
        match ProductOSIPPObject::decode(bytes, None, None) {
            Ok((ipp_object, _)) => Ok(ipp_object),
            Err(e) => Err(e),
        }
    }

    pub fn get_attributes_for_group(
        ipp_object: &ProductOSIPPObject,
        tag: u8,
    ) -> Result<Vec<ProductOSIPPAttribute>, ProductOSError> {
        ipp_object
            .groups
            .iter()
            .find(|group| group.tag == tag)
            .map(|group| group.attributes.clone())
            .ok_or_else(|| ProductOSError::GenericError(String::from("Could not find tag")))
    }

    pub fn get_operation_attributes(
        ipp_object: &ProductOSIPPObject,
    ) -> Result<Vec<ProductOSIPPAttribute>, ProductOSError> {
        Self::get_attributes_for_group(ipp_object, OPERATION_ATTRIBUTES_TAG)
    }

    pub fn validate_operation_attributes(
        ipp_object: &ProductOSIPPObject,
    ) -> Result<(), ProductOSError> {
        match IPPUtils::get_operation_attributes(ipp_object) {
            Ok(operation_attributes) => {
                match operation_attributes.first() {
                    None => {
                        return Err(ProductOSError::GenericError(String::from(
                            "Insufficient operation attributes - 0",
                        )))
                    }
                    Some(attribute) => {
                        if attribute.name.as_str() != "attributes-charset" {
                            return Err(ProductOSError::GenericError(String::from(
                                "First attribute not attributes-charset",
                            )));
                        }
                    }
                }

                match operation_attributes.get(1) {
                    None => {
                        return Err(ProductOSError::GenericError(String::from(
                            "Insufficient operation attributes - 1",
                        )))
                    }
                    Some(attribute) => {
                        if attribute.name.as_str() != "attributes-natural-language" {
                            return Err(ProductOSError::GenericError(String::from(
                                "Second attribute not attributes-natural-language",
                            )));
                        }
                    }
                }

                match operation_attributes.get(2) {
                    None => {
                        return Err(ProductOSError::GenericError(String::from(
                            "Insufficient operation attributes - 2",
                        )))
                    }
                    Some(attribute) => {
                        if attribute.name.as_str() != "printer-uri" {
                            return Err(ProductOSError::GenericError(String::from(
                                "Third attribute not printer-uri",
                            )));
                        }
                    }
                }

                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    pub fn get_requested_attributes(
        ipp_object: &ProductOSIPPObject,
    ) -> Result<Vec<ProductOSIPPAttribute>, ProductOSError> {
        for group in &ipp_object.groups {
            if group.tag == OPERATION_ATTRIBUTES_TAG {
                for attribute in &group.attributes {
                    if attribute.name == "requested-attributes" {
                        let mut attributes = vec![];

                        for value in &attribute.value {
                            if let Value::String(s) = value {
                                attributes.push(ProductOSIPPAttribute {
                                    tag: KEYWORD,
                                    name: s.to_owned(),
                                    value: vec![Value::String(s.to_owned())],
                                });
                            }
                        }

                        return Ok(attributes);
                    }
                }

                return Ok(vec![]);
            }
        }

        Err(ProductOSError::GenericError(String::from(
            "Could not find tag",
        )))
    }

    pub fn filter(
        filter: &[&str],
        attributes: &[ProductOSIPPAttribute],
    ) -> Vec<ProductOSIPPAttribute> {
        if filter.contains(&"all") {
            attributes.to_vec()
        } else {
            let mut filtered_attributes = Vec::with_capacity(filter.len());

            for item in filter {
                if let Some(attribute) = attributes.iter().find(|attr| item == &attr.name.as_str())
                {
                    filtered_attributes.push(attribute.clone());
                }
            }

            filtered_attributes
        }
    }

    pub fn filter_exclude(
        filter: &[&str],
        attributes: &[ProductOSIPPAttribute],
    ) -> Vec<ProductOSIPPAttribute> {
        if filter.is_empty() {
            attributes.to_vec()
        } else {
            attributes
                .iter()
                .filter(|attribute| !filter.contains(&attribute.name.as_str()))
                .cloned()
                .collect()
        }
    }

    pub fn remove_standard_attributes(
        attributes: &[ProductOSIPPAttribute],
    ) -> Vec<ProductOSIPPAttribute> {
        let standard_attrs: Vec<&str> = [
            ATTR_GROUPS.as_slice(),
            ATTR_GROUP_JOB_TMPL.as_slice(),
            ATTR_GROUP_JOB_DESC.as_slice(),
            ATTR_GROUP_PRINTER_DESC.as_slice(),
        ]
        .concat();
        IPPUtils::filter_exclude(&standard_attrs, attributes)
    }
}
