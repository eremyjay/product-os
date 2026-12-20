//! Protocol extensions: completion, tasks, subscriptions, notifications.

mod runtime;

pub use runtime::{
    CacheMetadata, ExtensionRuntime, InputRequiredResult, QueuedNotification, ResourceSubscription,
    SubscriptionStore,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

/// completion/complete request params.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionRequest {
    /// Reference to the prompt or resource being completed.
    pub r#ref: CompletionRef,
    /// Argument the client is requesting completions for.
    pub argument: CompletionArgument,
    /// Previously supplied prompt arguments used to scope dependent suggestions.
    #[serde(default)]
    pub context: Option<CompletionContext>,
}

/// Previously resolved prompt arguments supplied by the MCP client.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionContext {
    /// Other arguments already supplied by the user.
    #[serde(default)]
    pub arguments: HashMap<String, String>,
}

/// Reference target for a completion request.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionRef {
    /// Reference type (e.g. `ref/prompt` or `ref/resource`).
    pub r#type: String,
    /// Prompt name, when referencing a prompt.
    #[serde(default)]
    pub name: Option<String>,
    /// Resource URI, when referencing a resource.
    #[serde(default)]
    pub uri: Option<String>,
}

/// Argument name/value pair being completed.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionArgument {
    /// Argument name.
    pub name: String,
    /// Partial value typed so far.
    pub value: String,
}

/// completion/complete result.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionResult {
    /// Completion candidates and metadata.
    pub completion: CompletionValues,
}

/// Completion candidate values with optional paging metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionValues {
    /// Candidate completion strings.
    pub values: Vec<String>,
    /// Total number of candidates available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    /// Whether more candidates exist beyond those returned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_more: Option<bool>,
}

/// Long-running task handle.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskHandle {
    /// Opaque task identifier.
    pub task_id: String,
    /// Current task status.
    pub status: TaskStatus,
    /// Progress fraction in `0.0..=1.0`, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<f64>,
    /// Final result payload, when completed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Error message, when failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Lifecycle status of a [`TaskHandle`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskStatus {
    /// Accepted but not yet started.
    Pending,
    /// Currently executing.
    Running,
    /// Finished successfully.
    Completed,
    /// Finished with an error.
    Failed,
    /// Cancelled before completion.
    Cancelled,
}

/// Resource subscription id.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionId {
    /// Opaque subscription identifier.
    pub subscription_id: String,
}

/// Registry-backed completion helper.
pub fn empty_completion(_req: &CompletionRequest) -> CompletionResult {
    CompletionResult {
        completion: CompletionValues {
            values: Vec::new(),
            total: Some(0),
            has_more: Some(false),
        },
    }
}
