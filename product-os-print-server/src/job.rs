use crate::constants::*;
use crate::encoder::{ProductOSIPPAttribute, ProductOSIPPObject};
use crate::processor::ProductOSIPPProcessor;
use crate::util::IPPUtils;
use crate::{events, logging};
use chrono::{DateTime, Utc};
use product_os_log_trace::LogTrace;
use product_os_request::Uri;
use product_os_utilities::ProductOSError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    request_object: ProductOSIPPObject,
    id: usize,
    state: u8,
    printer_uri: String,
    printer_start: DateTime<Utc>,
    uri: String,
    name: String,
    username: Option<String>,
    created_at: DateTime<Utc>,
    modified_at: DateTime<Utc>,
    processing_at: Option<DateTime<Utc>>,
    completed_at: Option<DateTime<Utc>>,
}

impl Job {
    pub fn from_ipp_object(
        request_object: ProductOSIPPObject,
        job_id: usize,
        uri: Uri,
        printer_start_time: DateTime<Utc>,
    ) -> Result<Job, ProductOSError> {
        let now = Utc::now();

        let uri_string = uri.to_string();
        let uri = uri_string.strip_suffix('/').unwrap_or(&uri_string);

        let attributes =
            IPPUtils::get_attributes_for_group(&request_object, OPERATION_ATTRIBUTES_TAG)?;

        let job = Self {
            request_object,
            id: job_id,
            state: JOB_PENDING,
            printer_uri: uri.to_string(),
            printer_start: printer_start_time,
            uri: format!("{}/{}", uri, job_id),
            name: match IPPUtils::get_first_value_for_name(&attributes, "job-name") {
                Some(Value::String(s)) => s,
                Some(_) => {
                    return Err(ProductOSError::GenericError(String::from(
                        "Format problem for job name",
                    )))
                }
                None => format!("job-{}", chrono::Utc::now().timestamp_millis()),
            },
            username: match IPPUtils::get_first_value_for_name(&attributes, "requesting-user-name")
            {
                Some(Value::String(s)) => Some(s),
                Some(_) => {
                    return Err(ProductOSError::GenericError(String::from(
                        "Format problem for username",
                    )))
                }
                None => None,
            },
            created_at: now,
            modified_at: now,
            processing_at: None,
            completed_at: None,
        };

        Ok(job)
    }

    pub fn get_id(&self) -> usize {
        self.id
    }

    #[allow(dead_code)]
    pub fn get_request_id(&self) -> u32 {
        self.request_object.request_id
    }

    pub fn get_state(&self) -> u8 {
        self.state
    }

    pub fn get_username(&self) -> Option<String> {
        self.username.clone()
    }

    pub fn attributes(&self, filter: &[&str]) -> Vec<ProductOSIPPAttribute> {
        let _now = Utc::now();

        let username = self.username.as_deref().unwrap_or("");

        let mut attributes = vec![
            ProductOSIPPAttribute {
                tag: INTEGER,
                name: "job-id".to_string(),
                value: vec![Value::Number(serde_json::Number::from(self.id))],
            },
            ProductOSIPPAttribute {
                tag: URI,
                name: "job-uri".to_string(),
                value: vec![Value::String(self.uri.clone())],
            },
            ProductOSIPPAttribute {
                tag: ENUM,
                name: "job-state".to_string(),
                value: vec![Value::Number(serde_json::Number::from(self.state))],
            },
            ProductOSIPPAttribute {
                tag: URI,
                name: "job-printer-uri".to_string(),
                value: vec![Value::String(self.printer_uri.clone())],
            },
            ProductOSIPPAttribute {
                tag: INTEGER,
                name: "job-printer-up-time".to_string(),
                value: vec![Value::Number(serde_json::Number::from(IPPUtils::time(
                    self.printer_start,
                    None,
                )))],
            },
            ProductOSIPPAttribute {
                tag: NAME_WITHOUT_LANG,
                name: "job-name".to_string(),
                value: vec![Value::String(self.name.clone())],
            },
            ProductOSIPPAttribute {
                tag: NAME_WITHOUT_LANG,
                name: "job-originating-user-name".to_string(),
                value: vec![Value::String(username.to_string())],
            },
            ProductOSIPPAttribute {
                tag: KEYWORD,
                name: "job-state-reasons".to_string(),
                value: vec![Value::String("none".to_string())],
            },
            ProductOSIPPAttribute {
                tag: INTEGER,
                name: "time-at-creation".to_string(),
                value: vec![Value::Number(serde_json::Number::from(IPPUtils::time(
                    self.printer_start,
                    Some(self.created_at),
                )))],
            },
            ProductOSIPPAttribute {
                tag: DATE_TIME,
                name: "date-time-at-creation".to_string(),
                value: vec![Value::Number(serde_json::Number::from(
                    self.created_at.timestamp(),
                ))],
            },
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
        ];

        if filter.contains(&"all") || filter.is_empty() {
            match self.processing_at {
                None => {
                    attributes.push(ProductOSIPPAttribute {
                        tag: NO_VALUE,
                        name: "time-at-processing".to_string(),
                        value: vec![Value::String("no-value".to_string())],
                    });
                    attributes.push(ProductOSIPPAttribute {
                        tag: NO_VALUE,
                        name: "date-time-at-processing".to_string(),
                        value: vec![Value::String("no-value".to_string())],
                    });
                }
                Some(processing_at) => {
                    attributes.push(ProductOSIPPAttribute {
                        tag: INTEGER,
                        name: "time-at-processing".to_string(),
                        value: vec![Value::Number(serde_json::Number::from(IPPUtils::time(
                            self.printer_start,
                            Some(processing_at),
                        )))],
                    });
                    attributes.push(ProductOSIPPAttribute {
                        tag: DATE_TIME,
                        name: "date-time-at-processing".to_string(),
                        value: vec![Value::Number(serde_json::Number::from(
                            processing_at.timestamp(),
                        ))],
                    });
                }
            };

            match self.completed_at {
                None => {
                    attributes.push(ProductOSIPPAttribute {
                        tag: NO_VALUE,
                        name: "time-at-completed".to_string(),
                        value: vec![Value::String("no-value".to_string())],
                    });
                    attributes.push(ProductOSIPPAttribute {
                        tag: NO_VALUE,
                        name: "date-time-at-completed".to_string(),
                        value: vec![Value::String("no-value".to_string())],
                    });
                }
                Some(completed_at) => {
                    attributes.push(ProductOSIPPAttribute {
                        tag: INTEGER,
                        name: "time-at-completed".to_string(),
                        value: vec![Value::Number(serde_json::Number::from(IPPUtils::time(
                            self.printer_start,
                            Some(completed_at),
                        )))],
                    });
                    attributes.push(ProductOSIPPAttribute {
                        tag: DATE_TIME,
                        name: "date-time-at-completed".to_string(),
                        value: vec![Value::Number(serde_json::Number::from(
                            completed_at.timestamp(),
                        ))],
                    });
                }
            };

            attributes
        } else if filter.contains(&"time-at-processing") {
            match self.processing_at {
                None => {
                    attributes.push(ProductOSIPPAttribute {
                        tag: NO_VALUE,
                        name: "time-at-processing".to_string(),
                        value: vec![Value::String("no-value".to_string())],
                    });
                    attributes.push(ProductOSIPPAttribute {
                        tag: NO_VALUE,
                        name: "date-time-at-processing".to_string(),
                        value: vec![Value::String("no-value".to_string())],
                    });
                }
                Some(processing_at) => {
                    attributes.push(ProductOSIPPAttribute {
                        tag: INTEGER,
                        name: "time-at-processing".to_string(),
                        value: vec![Value::Number(serde_json::Number::from(IPPUtils::time(
                            self.printer_start,
                            Some(processing_at),
                        )))],
                    });
                    attributes.push(ProductOSIPPAttribute {
                        tag: DATE_TIME,
                        name: "date-time-at-processing".to_string(),
                        value: vec![Value::Number(serde_json::Number::from(
                            processing_at.timestamp(),
                        ))],
                    });
                }
            };

            attributes
        } else if filter.contains(&"time-at-completed") {
            match self.completed_at {
                None => {
                    attributes.push(ProductOSIPPAttribute {
                        tag: NO_VALUE,
                        name: "time-at-completed".to_string(),
                        value: vec![Value::String("no-value".to_string())],
                    });
                    attributes.push(ProductOSIPPAttribute {
                        tag: NO_VALUE,
                        name: "date-time-at-completed".to_string(),
                        value: vec![Value::String("no-value".to_string())],
                    });
                }
                Some(completed_at) => {
                    attributes.push(ProductOSIPPAttribute {
                        tag: INTEGER,
                        name: "time-at-completed".to_string(),
                        value: vec![Value::Number(serde_json::Number::from(IPPUtils::time(
                            self.printer_start,
                            Some(completed_at),
                        )))],
                    });
                    attributes.push(ProductOSIPPAttribute {
                        tag: DATE_TIME,
                        name: "date-time-at-completed".to_string(),
                        value: vec![Value::Number(serde_json::Number::from(
                            completed_at.timestamp(),
                        ))],
                    });
                }
            };

            attributes
        } else {
            attributes
                .into_iter()
                .filter(|attribute| filter.contains(&attribute.name.as_str()))
                .collect()
        }
    }

    pub async fn process_with_log_trace(
        &mut self,
        processor: Arc<dyn ProductOSIPPProcessor>,
        log_trace: &LogTrace,
    ) {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.print_server.process_with_log_trace",
                    product_os_log_trace::spans::SpanKind::Internal,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            self.processing_at = Some(Utc::now());
            self.state = JOB_PROCESSING;
            let queue_ms = self.processing_at.and_then(|at| {
                u64::try_from(at.signed_duration_since(self.created_at).num_milliseconds()).ok()
            });

            let data = std::mem::take(&mut self.request_object.data);
            let bytes = data.len() as u64;
            let started = std::time::Instant::now();
            let result = processor.process(self.id, data).await;
            let duration = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
            match &result {
                Ok(()) => logging::emit_job_detail(log_trace, &events::PRINT_JOB_COMPLETED, "processor_completed",
                    "The configured processor returned success; physical output completion depends on the processor's contract.", "processor", Some(bytes), Some(duration), Some(self.id), queue_ms),
                Err(error) => {
                    let (reason, explanation) = logging::error_detail(error);
                    logging::emit_job_detail(log_trace, &events::PRINT_JOB_FAILED, reason, explanation,
                        "processor", Some(bytes), Some(duration), Some(self.id), queue_ms);
                }
            }
            let succeeded = result.is_ok();
            self.done(result);
            succeeded
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_with(operation, |succeeded| {
            if *succeeded {
                product_os_log_trace::spans::SpanOutcome::Completed
            } else {
                product_os_log_trace::spans::SpanOutcome::Failed
            }
        });
        let _ = operation.await;
    }

    pub fn done(&mut self, error: Result<(), ProductOSError>) {
        match error {
            Ok(_) => {
                self.completed_at = Some(Utc::now());
                self.state = JOB_COMPLETED;
            }
            Err(e) => {
                let _ = &e;
                self.state = JOB_ABORTED;
            }
        }
    }

    pub fn set_canceled(&mut self) {
        self.state = JOB_CANCELED;
    }

    #[allow(dead_code)]
    pub async fn cancel(
        &mut self,
        processor: Arc<dyn ProductOSIPPProcessor>,
    ) -> Result<(), ProductOSError> {
        self.cancel_with_log_trace(processor, &LogTrace::noop())
            .await
    }

    /// Invoke processor cancellation with reviewed outcome diagnostics.
    pub async fn cancel_with_log_trace(
        &mut self,
        processor: Arc<dyn ProductOSIPPProcessor>,
        log_trace: &LogTrace,
    ) -> Result<(), ProductOSError> {
        self.state = JOB_CANCELED;
        let started = std::time::Instant::now();
        let result = processor.cancel(self.id).await;
        let duration = Some(started.elapsed().as_millis().min(u64::MAX as u128) as u64);
        match &result {
            Ok(()) => logging::emit_job_detail(log_trace, &events::JOB_CANCELLED, "processor_cancelled", "The processor cancellation callback succeeded; any physical output already produced cannot be inferred from this result.", "processor_cancel", None, duration, Some(self.id), None),
            Err(error) => {
                let (reason, explanation) = logging::error_detail(error);
                logging::emit_job_detail(log_trace, &events::JOB_CANCELLATION_FAILED, reason, explanation,
                    "processor_cancel", None, duration, Some(self.id), None);
            }
        }
        result
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    use std::sync::Mutex;
    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    (
                        field.key.into(),
                        match field.value {
                            FieldValue::Code(value) => value.into(),
                            FieldValue::Explanation(value) => value.as_str().into(),
                            FieldValue::Count(value) | FieldValue::DurationMs(value) => {
                                value.to_string()
                            }
                            _ => panic!("unexpected field"),
                        },
                    )
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), fields));
            Ok(())
        }
    }
    struct Processor(bool);
    #[async_trait::async_trait]
    impl ProductOSIPPProcessor for Processor {
        async fn process(&self, _: usize, data: Vec<u8>) -> Result<(), ProductOSError> {
            assert_eq!(data, b"PRIVATE_DOCUMENT");
            if self.0 {
                Err(ProductOSError::Timeout("PRIVATE_DEVICE".into()))
            } else {
                Ok(())
            }
        }
        async fn cancel(&self, _: usize) -> Result<(), ProductOSError> {
            if self.0 {
                Err(ProductOSError::Io("PRIVATE_CANCEL_ERROR".into()))
            } else {
                Ok(())
            }
        }
    }
    #[tokio::test]
    async fn diagnostic_processor_outcomes_include_counts_and_safe_causes() {
        for failed in [false, true] {
            let capture = Box::leak(Box::new(Capture::default()));
            let trace = LogTrace::from_static(capture);
            let object = ProductOSIPPObject {
                version_major: 1,
                version_minor: 1,
                operation_id_or_status_code: 2,
                request_id: 1,
                groups: vec![crate::encoder::ProductOSIPPGroup {
                    tag: OPERATION_ATTRIBUTES_TAG,
                    attributes: vec![],
                }],
                data: b"PRIVATE_DOCUMENT".to_vec(),
            };
            let mut job = Job::from_ipp_object(
                object,
                1,
                "http://private-printer.test/".parse().unwrap(),
                Utc::now(),
            )
            .unwrap();
            job.process_with_log_trace(Arc::new(Processor(failed)), &trace)
                .await;
            assert_eq!(
                job.get_state(),
                if failed { JOB_ABORTED } else { JOB_COMPLETED }
            );
            let rows = capture.0.lock().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(
                rows[0].0,
                if failed {
                    events::PRINT_JOB_FAILED.code.as_str()
                } else {
                    events::PRINT_JOB_COMPLETED.code.as_str()
                }
            );
            assert!(rows[0].1.contains(&("byte_count".into(), "16".into())));
            assert!(rows[0].1.iter().any(|(key, _)| key == "duration_ms"));
            assert!(rows[0].1.contains(&(
                "reason".into(),
                if failed {
                    "operation_timeout"
                } else {
                    "processor_completed"
                }
                .into()
            )));
            assert!(!format!("{rows:?}").contains("PRIVATE_"));
            assert!(!format!("{rows:?}").contains("private-printer"));
            drop(rows);
            assert_eq!(
                job.cancel_with_log_trace(Arc::new(Processor(failed)), &trace)
                    .await
                    .is_err(),
                failed
            );
            let rows = capture.0.lock().unwrap();
            assert_eq!(rows.len(), 2);
            assert_eq!(
                rows[1].0,
                if failed {
                    events::JOB_CANCELLATION_FAILED.code.as_str()
                } else {
                    events::JOB_CANCELLED.code.as_str()
                }
            );
            assert!(!format!("{rows:?}").contains("PRIVATE_"));
        }
    }
    #[test]
    fn diagnostic_manifest_policy_covers_rejections_lifecycle_and_failures() {
        for descriptor in events::ALL {
            assert_eq!(
                product_os_log_trace::tracing::validate_policy_coverage(
                    descriptor,
                    product_os_log_trace::tracing::product_os_print_server_default_policy(
                        descriptor.code.as_str()
                    ),
                    &[]
                ),
                Ok(())
            );
        }
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        logging::emit_rejection(&trace, "operation_attributes");
        logging::emit_lock_timeout(&trace, &events::PRINT_JOB_FAILED, "worker_job_lock");
        let rows = capture.0.lock().unwrap();
        assert!(rows[0]
            .1
            .contains(&("stage".into(), "attributes_validate".into())));
        assert!(rows[1]
            .1
            .contains(&("reason".into(), "lock_timeout".into())));
    }
    #[tokio::test]
    async fn diagnostic_decode_reports_compression_and_framing_failures() {
        for (compression, reason) in [
            ("PRIVATE_UNSUPPORTED", "unsupported_compression"),
            (
                "gzip",
                if cfg!(feature = "compression") {
                    "decompression_failed"
                } else {
                    "unsupported_compression"
                },
            ),
        ] {
            let object = ProductOSIPPObject {
                version_major: 1,
                version_minor: 1,
                operation_id_or_status_code: 2,
                request_id: 1,
                groups: vec![crate::encoder::ProductOSIPPGroup {
                    tag: OPERATION_ATTRIBUTES_TAG,
                    attributes: vec![crate::encoder::ProductOSIPPAttribute {
                        tag: KEYWORD,
                        name: "compression".into(),
                        value: vec![Value::String(compression.into())],
                    }],
                }],
                data: b"PRIVATE_BAD_COMPRESSED_DOCUMENT".to_vec(),
            };
            let mut bytes = Vec::new();
            ProductOSIPPObject::encode(object, &mut bytes, None).unwrap();
            let request = product_os_router::shared::RequestBuilder::default()
                .body(product_os_router::shared::Body::from(bytes))
                .unwrap();
            let capture = Box::leak(Box::new(Capture::default()));
            let trace = LogTrace::from_static(capture);
            assert!(
                crate::ProductOSIPPServer::ipp_object_from_request_with_log_trace(request, &trace)
                    .await
                    .is_err()
            );
            let rows = capture.0.lock().unwrap();
            assert_eq!(rows.len(), 1);
            assert!(rows[0].1.contains(&("reason".into(), reason.into())));
            assert!(!format!("{rows:?}").contains("PRIVATE_"));
        }
    }
}
