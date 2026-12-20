use crate::constants::*;
use crate::encoder::{ProductOSIPPAttribute, ProductOSIPPGroup};
use crate::status_codes::StatusCode;
use crate::util::IPPUtils;
use product_os_utilities::ProductOSError;
use serde_json::Value;

pub struct IPPGroups {}

impl IPPGroups {
    pub fn operation_attributes_tag(
        status: StatusCode,
        error: Option<ProductOSError>,
    ) -> ProductOSIPPGroup {
        let status_string = match error {
            None => StatusCode::code_to_string(status).to_string(),
            Some(e) => format!("{}", e),
        };

        ProductOSIPPGroup {
            tag: OPERATION_ATTRIBUTES_TAG,
            attributes: vec![
                ProductOSIPPAttribute {
                    tag: CHARSET,
                    name: "attributes-charset".to_string(),
                    value: vec![Value::String("utf-8".to_string())],
                },
                ProductOSIPPAttribute {
                    tag: NATURAL_LANG,
                    name: "attributes-natural-language".to_string(),
                    value: vec![Value::String("en-us".to_string())],
                },
                ProductOSIPPAttribute {
                    tag: TEXT_WITHOUT_LANG,
                    name: "status-message".to_string(),
                    value: vec![Value::String(status_string)],
                },
            ],
        }
    }

    pub fn unsupported_attributes_tag(
        attributes: &[ProductOSIPPAttribute],
        requested: &[ProductOSIPPAttribute],
    ) -> ProductOSIPPGroup {
        ProductOSIPPGroup {
            tag: OPERATION_ATTRIBUTES_TAG,
            attributes: IPPGroups::unsupported_attributes(attributes, requested),
        }
    }

    fn unsupported_attributes(
        supported: &[ProductOSIPPAttribute],
        requested: &[ProductOSIPPAttribute],
    ) -> Vec<ProductOSIPPAttribute> {
        let mut unsupported = IPPUtils::remove_standard_attributes(requested);

        for a_support in supported {
            for i in 0..unsupported.len() {
                let mut contained = false;
                match unsupported.get(i) {
                    None => {}
                    Some(attr) => {
                        if a_support.name == attr.name {
                            contained = true;
                        }
                    }
                }
                if contained {
                    unsupported.remove(i);
                }
            }
        }

        let mut unsupported_list = vec![];

        for a_unsupport in unsupported {
            unsupported_list.push(ProductOSIPPAttribute {
                tag: UNSUPPORTED,
                name: a_unsupport.name.to_owned(),
                value: vec![Value::String(String::from("unsupported"))],
            })
        }

        unsupported_list
    }

    pub fn printer_attributes_tag(attributes: &[ProductOSIPPAttribute]) -> ProductOSIPPGroup {
        ProductOSIPPGroup {
            tag: PRINTER_ATTRIBUTES_TAG,
            attributes: attributes.to_vec(),
        }
    }

    pub fn job_attributes_tag(attributes: &[ProductOSIPPAttribute]) -> ProductOSIPPGroup {
        ProductOSIPPGroup {
            tag: JOB_ATTRIBUTES_TAG,
            attributes: attributes.to_vec(),
        }
    }
}
