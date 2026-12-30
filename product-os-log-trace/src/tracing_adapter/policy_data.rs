//! Consumer-owned baseline event policies.
use super::*;

/// Baseline policy for best-effort model experiment metric writes.
/// Frequent submissions/acknowledgments are Debug; lost writes and errors remain visible.
pub fn product_os_models_default_policy(code: &str) -> Option<EventPolicy> {
    if code.starts_with("product_os.models.inference.") {
        let (level, message) = match code {
            "product_os.models.inference.request_returned" => {
                (EventLevel::Debug, "Provider response opened")
            }
            "product_os.models.inference.request_failed" => {
                (EventLevel::Warn, "Provider request failed")
            }
            "product_os.models.inference.request_interrupted" => {
                (EventLevel::Warn, "Provider request interrupted")
            }
            "product_os.models.inference.first_output" => {
                (EventLevel::Debug, "First model text observed")
            }
            "product_os.models.inference.usage_reported" => {
                (EventLevel::Debug, "Provider token usage observed")
            }
            _ => return None,
        };
        return Some(EventPolicy::new(
            level,
            message,
            &[
                "provider",
                "operation",
                "channel",
                "duration_ms",
                "prompt_tokens",
                "completion_tokens",
                "total_tokens",
                "status",
            ],
        ));
    }
    if code.starts_with("product_os.models.response.") {
        let (level, message) = match code {
            "product_os.models.response.progress" => {
                (EventLevel::Debug, "Model response progress observed")
            }
            "product_os.models.response.degraded" => {
                (EventLevel::Warn, "Model response issue observed")
            }
            "product_os.models.response.failed" => {
                (EventLevel::Error, "Model response processing failed")
            }
            "product_os.models.response.interrupted" => {
                (EventLevel::Info, "Model frame-read outcome unconfirmed")
            }
            _ => return None,
        };
        return Some(EventPolicy::new(
            level,
            message,
            &[
                "reason",
                "explanation",
                "stage",
                "data_frames",
                "body_bytes",
                "body_errors",
                "duration_ms",
                "status",
                "cause_reason",
            ],
        ));
    }
    let (level, message) = match code {
        "product_os.models.experiments.metric_persistence.failed" => {
            (EventLevel::Error, "Experiment metric store write failed")
        }
        "product_os.models.experiments.runtime.unavailable" => (
            EventLevel::Warn,
            "Experiment metric dropped without a runtime",
        ),
        "product_os.models.experiments.metric_persistence.submitted" => (
            EventLevel::Debug,
            "Experiment metric task submission returned",
        ),
        "product_os.models.experiments.metric_persistence.returned" => {
            (EventLevel::Debug, "Experiment metric store write returned")
        }
        "product_os.models.experiments.metric_persistence.interrupted" => (
            EventLevel::Warn,
            "Experiment metric write outcome unconfirmed",
        ),
        "product_os.models.experiments.epoch_metrics.requested" => {
            (EventLevel::Debug, "Epoch metric batch requested")
        }
        _ => return None,
    };
    Some(EventPolicy::new(
        level,
        message,
        &[
            "reason",
            "explanation",
            "stage",
            "metric_count",
            "step",
            "values_finite",
            "duration_ms",
            "cause_reason",
            "cause_explanation",
        ],
    ))
}

/// Baseline storage policies: frequent successes are Debug; failures retain primary and rollback causes.
pub fn product_os_store_default_policy(code: &str) -> Option<EventPolicy> {
    match code {
        "product_os.store.operation.completed" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Storage operation completed",
            &[
                "statement_count",
                "statements_completed",
                "rows_affected",
                "result_count",
                "backend",
                "operation",
                "outcome",
                "duration_ms",
                "reason",
                "explanation",
                "stage",
                "backend_scope",
                "backend_explanation",
            ],
        )),
        "product_os.store.operation.interrupted" => Some(EventPolicy::new(
            EventLevel::Info,
            "Storage operation outcome unconfirmed",
            &[
                "statement_count",
                "backend",
                "operation",
                "outcome",
                "duration_ms",
                "reason",
                "explanation",
                "stage",
            ],
        )),
        "product_os.store.operation.panicked" => Some(EventPolicy::new(
            EventLevel::Error,
            "Storage operation unwound",
            &[
                "statement_count",
                "backend",
                "operation",
                "outcome",
                "duration_ms",
                "reason",
                "explanation",
                "stage",
            ],
        )),
        "product_os.store.operation.failed" => Some(EventPolicy::new(
            EventLevel::Error,
            "Storage operation failed",
            &[
                "statement_count",
                "statements_completed",
                "rows_affected",
                "result_count",
                "backend",
                "operation",
                "outcome",
                "duration_ms",
                "error_kind",
                "code_location",
                "reason",
                "explanation",
                "stage",
                "cause_depth",
                "cause_truncated",
                "rollback_outcome",
                "rollback_reason",
                "rollback_explanation",
            ],
        )),
        "product_os.store.operation.rejected" => Some(EventPolicy::new(
            EventLevel::Warn,
            "Storage operation rejected",
            &[
                "statement_count",
                "statements_completed",
                "rows_affected",
                "result_count",
                "backend",
                "operation",
                "outcome",
                "duration_ms",
                "error_kind",
                "code_location",
                "reason",
                "explanation",
                "stage",
                "cause_depth",
                "cause_truncated",
                "rollback_outcome",
                "rollback_reason",
                "rollback_explanation",
            ],
        )),
        "product_os.store.operation.empty" => Some(EventPolicy::new(
            EventLevel::Debug,
            "Queue read returned no item",
            &[
                "statement_count",
                "statements_completed",
                "rows_affected",
                "result_count",
                "backend",
                "operation",
                "outcome",
                "duration_ms",
                "error_kind",
                "code_location",
                "reason",
                "explanation",
                "stage",
                "cause_depth",
                "cause_truncated",
                "rollback_outcome",
                "rollback_reason",
                "rollback_explanation",
            ],
        )),
        _ => None,
    }
}

/// OAuth HTTP response construction and audit failures retain reviewed reasons.
pub fn product_os_oauth_endpoint_default_policy(code: &str) -> Option<EventPolicy> {
    let audit = match code {
        "product_os.oauth.audit.acknowledged" => {
            Some((EventLevel::Debug, "OAuth audit acknowledged"))
        }
        "product_os.oauth.audit.failed" => {
            Some((EventLevel::Error, "OAuth audit was not acknowledged"))
        }
        "product_os.oauth.audit.interrupted" => {
            Some((EventLevel::Warn, "OAuth audit observation interrupted"))
        }
        "product_os.oauth.audit.panicked" => {
            Some((EventLevel::Error, "OAuth audit observation unwound"))
        }
        "product_os.oauth.audit.unconfigured" => {
            Some((EventLevel::Debug, "OAuth audit writer unconfigured"))
        }
        _ => None,
    };
    if let Some((level, message)) = audit {
        return Some(EventPolicy::new(
            level,
            message,
            &[
                "operation",
                "decision_outcome",
                "reason",
                "explanation",
                "duration_ms",
            ],
        ));
    }
    let (level, message) = match code {
        "product_os.oauth.endpoint.completed" => {
            (EventLevel::Debug, "OAuth endpoint response prepared")
        }
        "product_os.oauth.endpoint.rejected" => {
            (EventLevel::Warn, "OAuth endpoint rejected a request")
        }
        "product_os.oauth.endpoint.failed" => (EventLevel::Error, "OAuth endpoint failed"),
        _ => return None,
    };
    Some(EventPolicy::new(
        level,
        message,
        &[
            "operation",
            "status",
            "reason",
            "explanation",
            "stage",
            "outcome",
            "original_status",
            "original_reason",
        ],
    ))
}

/// Authority-side access-token outcomes preserve validation stage and storage cause.
pub fn product_os_oauth_token_default_policy(code: &str) -> Option<EventPolicy> {
    let lifecycle = match code {
        "product_os.oauth.token_lifecycle.completed" => {
            Some((EventLevel::Debug, "OAuth token lifecycle completed"))
        }
        "product_os.oauth.token_lifecycle.rejected" => {
            Some((EventLevel::Warn, "OAuth token lifecycle rejected"))
        }
        "product_os.oauth.token_lifecycle.failed" => {
            Some((EventLevel::Error, "OAuth token lifecycle failed"))
        }
        "product_os.oauth.token_lifecycle.interrupted" => Some((
            EventLevel::Warn,
            "OAuth token lifecycle outcome unconfirmed",
        )),
        "product_os.oauth.token_lifecycle.panicked" => {
            Some((EventLevel::Error, "OAuth token lifecycle unwound"))
        }
        _ => None,
    };
    if let Some((level, message)) = lifecycle {
        return Some(EventPolicy::new(
            level,
            message,
            &[
                "operation",
                "stage",
                "reason",
                "explanation",
                "outcome",
                "duration_ms",
                "rows_affected",
                "cause_reason",
                "cause_explanation",
            ],
        ));
    }
    let (level, message) = match code {
        "product_os.oauth.access_token.authenticated" => {
            (EventLevel::Debug, "OAuth access token authenticated")
        }
        "product_os.oauth.access_token.rejected" => {
            (EventLevel::Warn, "OAuth access token rejected")
        }
        "product_os.oauth.access_token.failed" => {
            (EventLevel::Error, "OAuth access token validation failed")
        }
        "product_os.oauth.access_token.interrupted" => (
            EventLevel::Info,
            "OAuth token validation outcome unconfirmed",
        ),
        "product_os.oauth.access_token.panicked" => {
            (EventLevel::Error, "OAuth token validation unwound")
        }
        _ => return None,
    };
    Some(EventPolicy::new(
        level,
        message,
        &[
            "reason",
            "explanation",
            "stage",
            "outcome",
            "duration_ms",
            "cause_reason",
            "cause_explanation",
        ],
    ))
}

/// OAuth client metadata resolution distinguishes cached fallback and availability.
pub fn product_os_oauth_cimd_default_policy(code: &str) -> Option<EventPolicy> {
    let (level, message) = match code {
        "product_os.oauth.cimd.resolved" => (EventLevel::Debug, "OAuth client metadata resolved"),
        "product_os.oauth.cimd.failed" => (EventLevel::Warn, "OAuth client metadata rejected"),
        "product_os.oauth.cimd.degraded" => (
            EventLevel::Warn,
            "OAuth metadata resolution used degraded caching",
        ),
        "product_os.oauth.cimd.unavailable" => {
            (EventLevel::Error, "OAuth metadata resolution unavailable")
        }
        "product_os.oauth.cimd.interrupted" => (
            EventLevel::Info,
            "OAuth metadata resolution outcome unconfirmed",
        ),
        "product_os.oauth.cimd.panicked" => {
            (EventLevel::Error, "OAuth metadata resolution unwound")
        }
        _ => return None,
    };
    Some(EventPolicy::new(
        level,
        message,
        &[
            "duration_ms",
            "reason",
            "explanation",
            "stage",
            "outcome",
            "cache_state",
            "cache_write",
            "cause_reason",
            "document_bytes",
            "max_age_ms",
            "timeout_ms",
        ],
    ))
}
