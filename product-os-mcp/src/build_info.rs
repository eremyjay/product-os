//! Build metadata exposed by version/build endpoints.

use serde::{Deserialize, Serialize};

/// Stable build/version response for MCP and HTTP endpoints.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildInfo {
    /// Crate/package version (`CARGO_PKG_VERSION`).
    pub version: String,
    /// CI/build number when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_number: Option<String>,
    /// ISO-8601 build datetime when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_datetime: Option<String>,
    /// Git commit sha when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_sha: Option<String>,
    /// Git branch when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_branch: Option<String>,
}

impl BuildInfo {
    /// Load from environment with sensible defaults.
    pub fn from_env() -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").to_string(),
            build_number: std::env::var("PRODUCT_OS_BUILD_NUMBER")
                .ok()
                .or_else(|| std::env::var("CI_PIPELINE_IID").ok()),
            build_datetime: std::env::var("PRODUCT_OS_BUILD_DATETIME").ok().or_else(|| {
                std::env::var("SOURCE_DATE_EPOCH")
                    .ok()
                    .and_then(|s| s.parse::<i64>().ok())
                    .map(|epoch| {
                        // Simple RFC3339-ish fallback without chrono dependency.
                        format!("{epoch}")
                    })
            }),
            git_sha: std::env::var("GIT_SHA")
                .ok()
                .or_else(|| std::env::var("CI_COMMIT_SHA").ok()),
            git_branch: std::env::var("GIT_BRANCH")
                .ok()
                .or_else(|| std::env::var("CI_COMMIT_REF_NAME").ok()),
        }
    }
}
