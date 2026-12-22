use crate::constants::*;
use crate::encoder::{ProductOSIPPAttribute, ProductOSIPPGroup, ProductOSIPPObject};
use crate::groups::IPPGroups;
use crate::job::Job;
use crate::processor::ProductOSIPPProcessor;
use crate::status_codes::StatusCode;
use crate::util::IPPUtils;
use crate::{events, logging};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use product_os_log_trace::LogTrace;
use product_os_request::Uri;
use product_os_utilities::ProductOSError;
use serde_json::Value;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
#[allow(dead_code)]
pub struct ProductOSIPPPrinter {
    name: String,
    lang: String,
    jobs: Vec<Arc<Mutex<Job>>>,
    uri: Uri,
    port: u16,
    state: u8,
    start: DateTime<Utc>,
    job_counter: usize,
    log_trace: LogTrace,
}

impl ProductOSIPPPrinter {
    pub fn new_with_log_trace(name: String, uri: String, port: u16, log_trace: LogTrace) -> Self {
        Self {
            name,
            lang: String::from("en-us"),
            jobs: vec![],
            uri: match Uri::from_str(uri.as_str()) {
                Ok(uri) => uri,
                Err(e) => panic!("{:?}", e),
            },
            port,
            state: PRINTER_STOPPED,
            start: Utc::now(),
            job_counter: 0,
            log_trace,
        }
    }

    pub fn start(&mut self) {
        self.state = PRINTER_IDLE;
        logging::emit(&self.log_trace, &events::PRINTER_STARTED);
    }

    #[allow(dead_code)]
    pub fn stop(&mut self) {
        self.state = PRINTER_STOPPED;
        logging::emit(&self.log_trace, &events::PRINTER_STOPPED);
    }

    #[allow(dead_code)]
    pub fn add_job(&mut self, job: Job) -> Arc<Mutex<Job>> {
        let mutex_job = Arc::new(Mutex::new(job));
        self.jobs.push(mutex_job.clone());
        mutex_job
    }

    pub fn get_job(&self, id: usize) -> Option<Arc<Mutex<Job>>> {
        for job_unlocked in &self.jobs {
            match job_unlocked.try_lock_for(Duration::from_secs(10)) {
                None => {}
                Some(job) => {
                    if job.get_id() == id {
                        return Some(job_unlocked.clone());
                    }
                }
            }
        }

        None
    }

    pub fn create_job_id(&mut self) -> usize {
        self.job_counter += 1;
        self.job_counter
    }

    #[allow(dead_code)]
    pub fn get_start_time(&self) -> DateTime<Utc> {
        self.start
    }

    #[allow(dead_code)]
    pub fn get_queue(&self) -> &Vec<Arc<Mutex<Job>>> {
        &self.jobs
    }

    #[allow(dead_code)]
    pub fn get_name(&self) -> &str {
        self.name.as_str()
    }

    #[allow(dead_code)]
    pub fn get_port(&self) -> u16 {
        self.port
    }

    #[allow(dead_code)]
    pub fn get_uri(&self) -> &Uri {
        &self.uri
    }

    pub fn attributes(&self, filter: &[&str]) -> Vec<ProductOSIPPAttribute> {
        let now = Utc::now();

        let mut name_with_lang_map = serde_json::Map::new();
        name_with_lang_map.insert("lang".to_string(), Value::String(self.lang.clone()));
        name_with_lang_map.insert("value".to_string(), Value::String(self.name.clone()));

        let attributes = vec![
            ProductOSIPPAttribute {
                tag: URI,
                name: "printer-uri-supported".to_string(),
                value: vec![Value::String(self.uri.to_string())],
            },
            ProductOSIPPAttribute {
                tag: KEYWORD,
                name: "uri-security-supported".to_string(),
                value: vec![Value::String("none".to_string())],
            }, // none, ssl3, tls
            ProductOSIPPAttribute {
                tag: KEYWORD,
                name: "uri-authentication-supported".to_string(),
                value: vec![Value::String("none".to_string())],
            }, // none, requesting-user-name, basic, digest, certificate
            ProductOSIPPAttribute {
                tag: NAME_WITH_LANG,
                name: "printer-name".to_string(),
                value: vec![Value::Object(name_with_lang_map)],
            },
            ProductOSIPPAttribute {
                tag: ENUM,
                name: "printer-state".to_string(),
                value: vec![Value::Number(serde_json::Number::from(self.state))],
            },
            ProductOSIPPAttribute {
                tag: KEYWORD,
                name: "printer-state-reasons".to_string(),
                value: vec![Value::String("none".to_string())],
            },
            ProductOSIPPAttribute {
                tag: KEYWORD,
                name: "ipp-versions-supported".to_string(),
                value: vec![Value::String("1.1".to_string())],
            }, // 1.0, 1.1
            ProductOSIPPAttribute {
                tag: ENUM,
                name: "operations-supported".to_string(),
                value: vec![
                    Value::Number(serde_json::Number::from(PRINT_JOB)),
                    Value::Number(serde_json::Number::from(VALIDATE_JOB)),
                    Value::Number(serde_json::Number::from(GET_JOBS)),
                    Value::Number(serde_json::Number::from(GET_PRINTER_ATTRIBUTES)),
                    Value::Number(serde_json::Number::from(CANCEL_JOB)),
                    Value::Number(serde_json::Number::from(GET_JOB_ATTRIBUTES)),
                ],
            },
            ProductOSIPPAttribute {
                tag: CHARSET,
                name: "charset-configured".to_string(),
                value: vec![Value::String("utf-8".to_string())],
            },
            ProductOSIPPAttribute {
                tag: CHARSET,
                name: "charset-supported".to_string(),
                value: vec![Value::String("utf-8".to_string())],
            },
            ProductOSIPPAttribute {
                tag: NATURAL_LANG,
                name: "natural-language-configured".to_string(),
                value: vec![Value::String("en-us".to_string())],
            },
            ProductOSIPPAttribute {
                tag: NATURAL_LANG,
                name: "generated-natural-language-supported".to_string(),
                value: vec![Value::String("en-us".to_string())],
            },
            ProductOSIPPAttribute {
                tag: MIME_MEDIA_TYPE,
                name: "document-format-default".to_string(),
                value: vec![Value::String("application/postscript".to_string())],
            },
            ProductOSIPPAttribute {
                tag: MIME_MEDIA_TYPE,
                name: "document-format-supported".to_string(),
                value: vec![
                    Value::String("text/html".to_string()),
                    Value::String("text/plain".to_string()),
                    Value::String("application/vnd.hp-PCL".to_string()),
                    Value::String("application/octet-stream".to_string()),
                    Value::String("application/pdf".to_string()),
                    Value::String("application/postscript".to_string()),
                ],
            },
            ProductOSIPPAttribute {
                tag: BOOLEAN,
                name: "printer-is-accepting-jobs".to_string(),
                value: vec![Value::Bool(true)],
            },
            ProductOSIPPAttribute {
                tag: INTEGER,
                name: "queued-job-count".to_string(),
                value: vec![Value::Number(serde_json::Number::from(self.jobs.len()))],
            },
            ProductOSIPPAttribute {
                tag: KEYWORD,
                name: "pdl-override-supported".to_string(),
                value: vec![Value::String("not-attempted".to_string())],
            }, // attempted, not-attempted
            ProductOSIPPAttribute {
                tag: INTEGER,
                name: "printer-up-time".to_string(),
                value: vec![Value::Number(serde_json::Number::from(IPPUtils::time(
                    self.start, None,
                )))],
            },
            ProductOSIPPAttribute {
                tag: DATE_TIME,
                name: "printer-current-time".to_string(),
                value: vec![Value::Number(serde_json::Number::from(now.timestamp()))],
            },
            ProductOSIPPAttribute {
                tag: KEYWORD,
                name: "compression-supported".to_string(),
                value: vec![Value::String("none".to_string())],
            }, // none, deflate, gzip, compress
               // ProductOSIPPAttribute { tag: KEYWORD, name: "compression-supported".to_string(), value: vec![Value::String("deflate".to_string()), Value::String("gzip".to_string())], }  // none, deflate, gzip, compress
        ];

        IPPUtils::filter(filter, &attributes)
    }

    pub async fn print_job(
        &mut self,
        ipp_object: ProductOSIPPObject,
        processor: Arc<dyn ProductOSIPPProcessor>,
    ) -> (Result<Vec<ProductOSIPPGroup>, ProductOSError>, StatusCode) {
        match Job::from_ipp_object(
            ipp_object,
            self.create_job_id(),
            self.uri.clone(),
            self.start,
        ) {
            Ok(job) => {
                let job_id = job.get_id();
                let job_unlocked = self.add_job(job);
                let job_unlocked_thread = Arc::clone(&job_unlocked);

                // Acquire lock just to get attributes, then release immediately
                let attributes = {
                    match job_unlocked.try_lock_for(Duration::from_secs(10)) {
                        None => {
                            logging::emit_lock_timeout(
                                &self.log_trace,
                                &events::PRINT_JOB_FAILED,
                                "accepted_job_lock",
                            );
                            return (
                                Err(ProductOSError::GenericError(String::from(
                                    "Failed to get job",
                                ))),
                                StatusCode::ServerErrorInternalError,
                            );
                        }
                        Some(job) => {
                            job.attributes(&["job-uri", "job-id", "job-state", "job-state-reasons"])
                        }
                    }
                }; // Lock is dropped here

                let response = (
                    Ok(vec![ProductOSIPPGroup {
                        tag: JOB_ATTRIBUTES_TAG,
                        attributes,
                    }]),
                    StatusCode::SuccessfulOk,
                );

                logging::emit_job_detail(&self.log_trace, &events::PRINT_JOB_ACCEPTED, "job_queued",
                    "The validated job is queued for processing; processor completion has not occurred.", "job_queue", None, None, Some(job_id), None);

                // Start processing in a separate task (no await here in the main flow)
                // The spawned task can safely hold the job lock across await points
                // because it's running independently and doesn't block the response
                #[allow(clippy::await_holding_lock)] // Inside spawned task, doesn't block response
                let log_trace = self.log_trace.clone();
                tokio::spawn(async move {
                    match job_unlocked_thread.try_lock_for(Duration::from_secs(10)) {
                        None => logging::emit_lock_timeout(
                            &log_trace,
                            &events::PRINT_JOB_FAILED,
                            "worker_job_lock",
                        ),
                        Some(mut job) => {
                            job.process_with_log_trace(processor, &log_trace).await;
                        }
                    }
                });

                response
            }
            Err(e) => (Err(e), StatusCode::ClientErrorBadRequest),
        }
    }

    pub fn validate_job(
        &mut self,
        _: ProductOSIPPObject,
        _processor: Arc<dyn ProductOSIPPProcessor>,
    ) -> (Result<Vec<ProductOSIPPGroup>, ProductOSError>, StatusCode) {
        (Ok(vec![]), StatusCode::SuccessfulOk)
    }

    pub fn get_printer_attributes(
        &mut self,
        ipp_object: ProductOSIPPObject,
        _processor: Arc<dyn ProductOSIPPProcessor>,
    ) -> (Result<Vec<ProductOSIPPGroup>, ProductOSError>, StatusCode) {
        match IPPUtils::get_requested_attributes(&ipp_object) {
            Ok(requested_attributes_values) => {
                let mut requested_attributes =
                    Vec::with_capacity(requested_attributes_values.len());

                for req_attr in &requested_attributes_values {
                    if let Some(Value::String(s)) = req_attr.value.first() {
                        requested_attributes.push(s.as_str());
                    }
                }

                if requested_attributes.is_empty() {
                    match IPPUtils::get_operation_attributes(&ipp_object) {
                        Ok(operation_attributes) => {
                            if operation_attributes.len() == 5 {
                                match operation_attributes.get(3) {
                                    None => {
                                        requested_attributes.push("printer-uri-supported");
                                    }
                                    Some(attribute) => {
                                        if attribute.name.as_str() == "requesting-user-name" {
                                            match operation_attributes.get(4) {
                                                None => {
                                                    requested_attributes
                                                        .push("printer-uri-supported");
                                                }
                                                Some(attribute) => {
                                                    if attribute.name.as_str() == "document-format"
                                                    {
                                                        requested_attributes.push("all");
                                                    } else {
                                                        requested_attributes
                                                            .push("printer-uri-supported");
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            } else {
                                requested_attributes.push("printer-uri-supported");
                            }
                        }
                        Err(e) => return (Err(e), StatusCode::ClientErrorBadRequest),
                    }
                }

                let attributes = self.attributes(&requested_attributes);
                let group1 = IPPGroups::unsupported_attributes_tag(
                    &attributes,
                    &requested_attributes_values,
                );
                let group2 = IPPGroups::printer_attributes_tag(&attributes);

                if !group1.attributes.is_empty() {
                    (Ok(vec![group1, group2]), StatusCode::SuccessfulOk)
                } else {
                    (Ok(vec![group2]), StatusCode::SuccessfulOk)
                }
            }
            Err(e) => (Err(e), StatusCode::ClientErrorBadRequest),
        }
    }

    pub fn get_jobs(
        &mut self,
        ipp_object: ProductOSIPPObject,
        _processor: Arc<dyn ProductOSIPPProcessor>,
    ) -> (Result<Vec<ProductOSIPPGroup>, ProductOSError>, StatusCode) {
        match IPPUtils::get_attributes_for_group(&ipp_object, OPERATION_ATTRIBUTES_TAG) {
            Ok(attributes) => {
                let limit = match IPPUtils::get_first_value_for_name(&attributes, "limit") {
                    Some(Value::Number(n)) => n
                        .as_u64()
                        .and_then(|u| usize::try_from(u).ok())
                        .unwrap_or(usize::MAX),
                    _ => usize::MAX,
                };

                let states = match IPPUtils::get_first_value_for_name(&attributes, "which-jobs") {
                    Some(Value::String(which)) => match which.as_str() {
                        "completed" => vec![JOB_COMPLETED, JOB_CANCELED, JOB_ABORTED],
                        "not-completed" => vec![
                            JOB_PENDING,
                            JOB_PROCESSING,
                            JOB_PROCESSING_STOPPED,
                            JOB_PENDING_HELD,
                        ],
                        _ => {
                            return (
                                Ok(vec![ProductOSIPPGroup {
                                    tag: UNSUPPORTED_ATTRIBUTES_TAG,
                                    attributes: vec![ProductOSIPPAttribute {
                                        tag: UNSUPPORTED,
                                        name: "which-jobs".to_string(),
                                        value: vec![Value::String(which.to_string())],
                                    }],
                                }]),
                                StatusCode::ClientErrorAttributesOrValuesNotSupported,
                            )
                        }
                    },
                    _ => vec![],
                };

                let mut jobs_matching_state = Vec::new();

                if states.is_empty() {
                    jobs_matching_state.clone_from(&self.jobs);
                } else {
                    for job_unlocked in &self.jobs {
                        match job_unlocked.try_lock_for(Duration::from_secs(10)) {
                            None => {
                                return (
                                    Err(ProductOSError::GenericError(String::from(
                                        "Failed to get job",
                                    ))),
                                    StatusCode::ServerErrorInternalError,
                                )
                            }
                            Some(job) => {
                                if states.contains(&job.get_state()) {
                                    jobs_matching_state.push(job_unlocked.clone())
                                }
                            }
                        }
                    }
                }

                match IPPUtils::get_requested_attributes(&ipp_object) {
                    Ok(requested_attributes_values) => {
                        let mut job_groups = vec![];

                        let mut requested_attributes = vec![];

                        for req_attr in &requested_attributes_values {
                            if let Some(Value::String(s)) = req_attr.value.first() {
                                requested_attributes.push(s.as_str());
                            }
                        }

                        let mut requested_user_name = None;
                        let mut my_jobs = false;

                        match IPPUtils::get_operation_attributes(&ipp_object) {
                            Ok(operation_attributes) => {
                                if operation_attributes.len() >= 4 {
                                    match operation_attributes.get(3) {
                                        None => {
                                            requested_attributes.push("printer-uri-supported");
                                        }
                                        Some(attribute) => {
                                            if attribute.name.as_str() == "requesting-user-name" {
                                                if let Some(Value::String(s)) =
                                                    IPPUtils::get_first_value_for_name(
                                                        &operation_attributes,
                                                        "requesting-user-name",
                                                    )
                                                {
                                                    requested_user_name = Some(s.to_owned());
                                                } else {
                                                    requested_attributes
                                                        .push("printer-uri-supported");
                                                }

                                                match operation_attributes.get(4) {
                                                    None => {}
                                                    Some(attribute) => {
                                                        if attribute.name.as_str() == "my-jobs" {
                                                            if let Some(Value::Bool(b)) =
                                                                IPPUtils::get_first_value_for_name(
                                                                    &operation_attributes,
                                                                    "my-jobs",
                                                                )
                                                            {
                                                                my_jobs = b;
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                } else {
                                    requested_attributes.push("printer-uri-supported");
                                }
                            }
                            Err(e) => return (Err(e), StatusCode::ClientErrorBadRequest),
                        }

                        if requested_attributes.is_empty() {
                            requested_attributes.push("job-id");
                            requested_attributes.push("job-uri");
                        }

                        // TODO: Sort jobs
                        jobs_matching_state.truncate(limit);

                        for job_unlocked in jobs_matching_state.as_slice() {
                            match job_unlocked.try_lock_for(Duration::from_secs(10)) {
                                None => {
                                    return (
                                        Err(ProductOSError::GenericError(String::from(
                                            "Failed to get job",
                                        ))),
                                        StatusCode::ServerErrorInternalError,
                                    )
                                }
                                Some(job) => {
                                    if !my_jobs || job.get_username() == requested_user_name {
                                        let attributes =
                                            job.attributes(requested_attributes.as_slice());
                                        let group =
                                            IPPGroups::job_attributes_tag(attributes.as_slice());
                                        job_groups.push(group);
                                    }
                                }
                            }
                        }

                        if !job_groups.is_empty() {
                            let first_group = job_groups.first().unwrap();
                            let group = IPPGroups::unsupported_attributes_tag(
                                &first_group.attributes,
                                &requested_attributes_values,
                            );
                            if !group.attributes.is_empty() {
                                job_groups.insert(0, group);
                            }
                        }

                        (Ok(job_groups), StatusCode::SuccessfulOk)
                    }
                    Err(e) => (Err(e), StatusCode::ServerErrorInternalError),
                }
            }
            Err(e) => (Err(e), StatusCode::ClientErrorBadRequest),
        }
    }

    pub fn get_job_from_request(
        &mut self,
        ipp_object: &ProductOSIPPObject,
        _processor: Arc<dyn ProductOSIPPProcessor>,
    ) -> Result<Arc<Mutex<Job>>, ProductOSError> {
        match IPPUtils::get_attributes_for_group(ipp_object, OPERATION_ATTRIBUTES_TAG) {
            Ok(attributes) => {
                match IPPUtils::get_first_value_for_name(attributes.as_slice(), "job-id") {
                    None => Err(ProductOSError::GenericError(String::from(
                        "Job ID not specified in request",
                    ))),
                    Some(v) => match v {
                        Value::Number(id) => match id.as_u64() {
                            Some(u) => match usize::try_from(u) {
                                Ok(id) => match self.get_job(id) {
                                    None => Err(ProductOSError::GenericError(String::from(
                                        "Job ID does not exist",
                                    ))),
                                    Some(job) => Ok(job.clone()),
                                },
                                Err(e) => Err(ProductOSError::GenericError(e.to_string())),
                            },
                            None => Err(ProductOSError::GenericError(String::from(
                                "Job Id number format is invalid",
                            ))),
                        },
                        _ => Err(ProductOSError::GenericError(String::from(
                            "Job Id format is invalid",
                        ))),
                    },
                }
            }
            Err(e) => Err(e),
        }
    }

    pub fn cancel_job(
        &mut self,
        ipp_object: ProductOSIPPObject,
        processor: Arc<dyn ProductOSIPPProcessor>,
    ) -> (Result<Vec<ProductOSIPPGroup>, ProductOSError>, StatusCode) {
        let job_id = match self.get_job_from_request(&ipp_object, processor.clone()) {
            Ok(job_unlocked) => match job_unlocked.try_lock_for(Duration::from_secs(10)) {
                None => {
                    return (
                        Err(ProductOSError::GenericError(String::from(
                            "Failed to get job",
                        ))),
                        StatusCode::ServerErrorInternalError,
                    )
                }
                Some(job) => match job.get_state() {
                    JOB_PENDING | JOB_PENDING_HELD | JOB_PROCESSING | JOB_PROCESSING_STOPPED => {
                        job.get_id()
                    }
                    _ => {
                        return (
                            Err(ProductOSError::GenericError(String::from(
                                "Not valid state",
                            ))),
                            StatusCode::ClientErrorNotPossible,
                        )
                    }
                },
            },
            Err(e) => return (Err(e), StatusCode::ClientErrorNotFound),
        };

        for job_unlocked in &mut self.jobs {
            match job_unlocked.try_lock_for(Duration::from_secs(10)) {
                None => {
                    return (
                        Err(ProductOSError::GenericError(String::from(
                            "Failed to get job",
                        ))),
                        StatusCode::ServerErrorInternalError,
                    )
                }
                Some(mut job) => {
                    if job.get_id() == job_id {
                        job.set_canceled();
                        logging::emit_job_detail(&self.log_trace, &events::JOB_CANCELLATION_REQUESTED, "cancellation_requested",
                            "Cancellation was marked locally; the processor has not yet confirmed cancellation.", "cancel_request", None, None, Some(job_id), None);
                        let log_trace = self.log_trace.clone();
                        let job_arc = job_unlocked.clone();
                        let proc = processor.clone();
                        #[allow(clippy::await_holding_lock)]
                        tokio::spawn(async move {
                            if let Some(mut j) = job_arc.try_lock_for(Duration::from_secs(10)) {
                                let _ = j.cancel_with_log_trace(proc, &log_trace).await;
                            } else {
                                logging::emit_lock_timeout(
                                    &log_trace,
                                    &events::JOB_CANCELLATION_FAILED,
                                    "cancel_job_lock",
                                );
                            }
                        });
                        return (Ok(vec![]), StatusCode::SuccessfulOk);
                    }
                }
            }
        }

        (Ok(vec![]), StatusCode::SuccessfulOk)
    }

    pub fn get_job_attributes(
        &mut self,
        ipp_object: ProductOSIPPObject,
        processor: Arc<dyn ProductOSIPPProcessor>,
    ) -> (Result<Vec<ProductOSIPPGroup>, ProductOSError>, StatusCode) {
        match self.get_job_from_request(&ipp_object, processor) {
            Ok(job_unlocked) => match job_unlocked.try_lock_for(Duration::from_secs(10)) {
                None => (
                    Err(ProductOSError::GenericError(String::from(
                        "Failed to get job",
                    ))),
                    StatusCode::ServerErrorInternalError,
                ),
                Some(job) => match IPPUtils::get_requested_attributes(&ipp_object) {
                    Ok(requested_attributes_values) => {
                        let mut requested_attributes = vec![];

                        for req_attr in &requested_attributes_values {
                            if let Some(Value::String(s)) = req_attr.value.first() {
                                requested_attributes.push(s.as_str());
                            }
                        }

                        if requested_attributes.is_empty() {
                            requested_attributes.push("all")
                        }

                        let attributes = job.attributes(requested_attributes.as_slice());
                        let group1 = IPPGroups::unsupported_attributes_tag(
                            attributes.as_slice(),
                            requested_attributes_values.as_slice(),
                        );
                        let group2 = IPPGroups::job_attributes_tag(attributes.as_slice());

                        if !group1.attributes.is_empty() {
                            (Ok(vec![group1, group2]), StatusCode::SuccessfulOk)
                        } else {
                            (Ok(vec![group2]), StatusCode::SuccessfulOk)
                        }
                    }
                    Err(e) => (Err(e), StatusCode::ClientErrorBadRequest),
                },
            },
            Err(e) => (Err(e), StatusCode::ClientErrorNotFound),
        }
    }
}
