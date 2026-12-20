use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Current version of the browser model manifest schema.
pub const WEB_MANIFEST_SCHEMA_VERSION: u32 = 1;

/// An extensible identifier for a browser inference runtime.
///
/// Known identifiers are [`WEBLLM_RUNTIME`], [`TRANSFORMERS_JS_RUNTIME`], and
/// [`ONNX_RUNTIME_WEB_RUNTIME`]. Unknown identifiers are preserved for forward
/// compatibility and can be rejected by consumers that do not support them.
pub type WebRuntimeId = String;

/// WebLLM runtime identifier.
pub const WEBLLM_RUNTIME: &str = "webllm";
/// Hugging Face Transformers.js runtime identifier.
pub const TRANSFORMERS_JS_RUNTIME: &str = "transformers.js";
/// ONNX Runtime Web runtime identifier.
pub const ONNX_RUNTIME_WEB_RUNTIME: &str = "onnxruntime-web";

/// An extensible model task identifier.
pub type WebTaskId = String;

/// Logical model description plus one or more runtime-specific deployable variants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebModelManifest {
    /// Version of this serialized manifest schema.
    pub schema_version: u32,
    /// Stable identifier for the logical model (for example `example-task-suggester`).
    pub id: String,
    /// Human-readable model name.
    pub name: String,
    /// Primary task such as `text-generation`, `chat`, `embeddings`, or a custom value.
    pub task: WebTaskId,
    /// Model license identifier or license URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// Source repository or provenance URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Optional tokenizer, prompt template, or chat template metadata shared by variants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<WebTextMetadata>,
    /// Logical capabilities shared by the model, when known.
    #[serde(default)]
    pub capabilities: WebCapabilities,
    /// Runtime-specific artifact packages. Each entry is independently usable only by its
    /// declared runtime and format.
    pub variants: Vec<WebModelVariant>,
    /// Extension data owned by producers and consumers.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, serde_json::Value>,
}

/// Text processing metadata used by generation-capable models.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct WebTextMetadata {
    /// URL or path to tokenizer files when they are separate from the runtime package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokenizer: Option<WebAsset>,
    /// Optional prompt/chat template string or URL to a template asset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_template: Option<String>,
    /// Optional default system instruction. Consumers may override it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_system_prompt: Option<String>,
}

/// Supported model operation identifiers. Unknown values remain forward-compatible strings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WebCapabilities {
    /// Model can generate text from a prompt or conversation.
    pub text_generation: Option<bool>,
    /// Model can produce embedding vectors.
    pub embeddings: Option<bool>,
    /// Model supports token streaming through the selected runtime.
    pub streaming: Option<bool>,
    /// Model/runtime can constrain output to a structured format.
    pub structured_output: Option<bool>,
    /// Model/runtime supports tool or function calling.
    pub tool_calling: Option<bool>,
    /// Model/runtime can interrupt active generation.
    pub cancellation: Option<bool>,
    /// Additional task or runtime capabilities.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
}

/// Runtime-specific package and execution constraints for a logical model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebModelVariant {
    /// Stable identifier within the manifest.
    pub id: String,
    /// Runtime which can load this variant.
    pub runtime: WebRuntimeId,
    /// Runtime-specific artifact format, for example `mlc`, `transformers`, or `onnx`.
    pub format: String,
    /// Main model and support assets required by the runtime.
    pub assets: Vec<WebAsset>,
    /// Variant-specific capabilities, which take precedence over manifest capabilities.
    #[serde(default)]
    pub capabilities: WebCapabilities,
    /// Runtime package version constraint or tested version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_version: Option<String>,
    /// Device/backend requirements and tested environment notes.
    #[serde(default)]
    pub requirements: WebRequirements,
    /// Runtime-specific options, such as WebLLM `model_id` or ONNX input/output names.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, serde_json::Value>,
}

/// One file or directory entry referenced by a model variant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebAsset {
    /// URL or package-relative path. Secrets and expiring credentials must not be embedded.
    pub location: String,
    /// Asset role such as `weights`, `config`, `tokenizer`, `wasm`, or `external-data`.
    pub role: String,
    /// Expected byte length when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    /// Integrity checksum when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integrity: Option<WebIntegrity>,
    /// Optional MIME/content type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
}

/// Checksum for an asset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebIntegrity {
    /// Checksum algorithm, initially `sha256`.
    pub algorithm: String,
    /// Hex-encoded checksum digest.
    pub value: String,
}

/// Declared execution requirements for a browser model variant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WebRequirements {
    /// Whether WebGPU is required, optional, or known not to be required.
    pub webgpu: Option<bool>,
    /// Supported execution provider identifiers, for example `webgpu` and `wasm`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub execution_providers: Vec<String>,
    /// Estimated minimum device memory in bytes, when measured.
    pub minimum_memory_bytes: Option<u64>,
    /// Maximum context length supported by this specific package.
    pub context_length: Option<u32>,
    /// Minimum browser versions tested or required, keyed by browser name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub browser_versions: BTreeMap<String, String>,
    /// Optional notes about known device/backend constraints.
    pub notes: Option<String>,
}
