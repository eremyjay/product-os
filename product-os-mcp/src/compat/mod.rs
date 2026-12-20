//! Client compatibility profiles and response shaping.

use serde_json::Value;

use crate::config::ClientProfile;
use crate::extensions::CacheMetadata;
use crate::protocol::prompts::PromptsListResult;
use crate::protocol::resources::ResourcesListResult;
use crate::protocol::tools::{ToolCallResult, ToolsListResult};

/// Per-request capability filter derived from policy and client profile.
#[derive(Debug, Clone, Default)]
pub struct McpCapabilityFilter {
    disabled_tools: Vec<String>,
    profile: ClientProfile,
}

impl McpCapabilityFilter {
    /// Build from config defaults.
    pub fn from_config(profile: ClientProfile, disabled_tools: Vec<String>) -> Self {
        Self {
            disabled_tools,
            profile,
        }
    }

    /// Client profile in use.
    pub fn profile(&self) -> ClientProfile {
        self.profile
    }

    /// Tool names hidden from discovery.
    pub fn disabled_tools(&self) -> &[String] {
        &self.disabled_tools
    }
}

/// Response shaper enforcing client-specific serialization rules.
#[derive(Debug, Clone)]
pub struct McpResponseShaper {
    profile: ClientProfile,
}

impl McpResponseShaper {
    /// Cursor-safe defaults.
    pub fn cursor_safe() -> Self {
        Self {
            profile: ClientProfile::Cursor,
        }
    }

    /// Generic MCP client defaults.
    pub fn generic() -> Self {
        Self {
            profile: ClientProfile::Generic,
        }
    }

    /// Create for a specific profile.
    pub fn for_profile(profile: ClientProfile) -> Self {
        Self { profile }
    }

    /// Serialize tools/list — never emits `nextCursor: null`.
    pub fn tools_list(&self, result: ToolsListResult, cache: Option<&CacheMetadata>) -> Value {
        self.list_with_cache(result, cache)
    }

    /// Serialize resources/list.
    pub fn resources_list(
        &self,
        result: ResourcesListResult,
        cache: Option<&CacheMetadata>,
    ) -> Value {
        self.list_with_cache(result, cache)
    }

    /// Serialize prompts/list.
    pub fn prompts_list(&self, result: PromptsListResult, cache: Option<&CacheMetadata>) -> Value {
        self.list_with_cache(result, cache)
    }

    fn list_with_cache<T: serde::Serialize>(
        &self,
        result: T,
        cache: Option<&CacheMetadata>,
    ) -> Value {
        let mut value = serde_json::to_value(result).unwrap_or(Value::Null);
        if let (Some(cache), Some(obj)) = (cache, value.as_object_mut()) {
            obj.insert(
                "_meta".into(),
                serde_json::to_value(cache).unwrap_or(Value::Null),
            );
        }
        value
    }

    /// Shape a tool call result (structured content mirroring).
    pub fn tool_call(&self, result: ToolCallResult) -> Value {
        let builder = crate::response::McpResponseBuilder::new(self.profile);
        let shaped = builder.shape_tool_result(result);
        serde_json::to_value(shaped).unwrap_or_else(|_| Value::Null)
    }
}
