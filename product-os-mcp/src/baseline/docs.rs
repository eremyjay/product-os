//! Registry-backed documentation resources and search.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::error::Result;
use crate::protocol::resources::{ResourceContents, ResourceDefinition};
use crate::protocol::tools::ToolCallResult;
use crate::registry::{
    McpRegistry, McpRequestContext, RegisteredResource, RegisteredTool, ResourceHandler,
    ToolHandler,
};
use crate::response::McpResponseBuilder;
use serde_json::Map;

pub(crate) const RES_DOCS: &str = "server://docs";
pub(crate) const RES_DOCS_TOOLS: &str = "server://docs/tools";
pub(crate) const RES_DOCS_RESOURCES: &str = "server://docs/resources";
pub(crate) const RES_DOCS_PROMPTS: &str = "server://docs/prompts";
pub(crate) const RES_SCHEMAS_TOOLS: &str = "server://schemas/tools";

/// Attach documentation resources that reflect the compiled registry.
pub fn attach_registry_docs(
    registry: &mut McpRegistry,
    instructions: Option<String>,
) -> Result<()> {
    let mut snapshot = RegistrySnapshot::from_registry(registry);
    snapshot.instructions = instructions;
    let snapshot = Arc::new(snapshot);

    for (uri, name, description, handler) in [
        (
            RES_DOCS,
            "Documentation index",
            Some("Top-level docs index.".into()),
            Arc::new(DocsIndexResource {
                snapshot: snapshot.clone(),
            }) as Arc<dyn ResourceHandler>,
        ),
        (
            RES_DOCS_TOOLS,
            "Tools documentation",
            None,
            Arc::new(DocsToolsResource {
                snapshot: snapshot.clone(),
            }),
        ),
        (
            RES_DOCS_RESOURCES,
            "Resources documentation",
            None,
            Arc::new(DocsResourcesResource {
                snapshot: snapshot.clone(),
            }),
        ),
        (
            RES_DOCS_PROMPTS,
            "Prompts documentation",
            None,
            Arc::new(DocsPromptsResource {
                snapshot: snapshot.clone(),
            }),
        ),
        (
            RES_SCHEMAS_TOOLS,
            "Tool schemas",
            None,
            Arc::new(SchemasToolsResource {
                snapshot: snapshot.clone(),
            }),
        ),
    ] {
        registry.register_or_replace_resource(RegisteredResource {
            definition: ResourceDefinition {
                uri: uri.into(),
                name: name.into(),
                description,
                mime_type: Some("application/json".into()),
                meta: None,
            },
            handler,
        })?;
    }

    registry.register_or_replace_tool(RegisteredTool {
        definition: crate::protocol::tools::ToolDefinition {
            name: "server.docs.search".into(),
            title: Some("Search docs".into()),
            description: "Search generated capability documentation.".into(),
            input_schema: json!({
                "type":"object",
                "properties":{"query":{"type":"string"}},
                "required":["query"]
            }),
            output_schema: None,
            annotations: None,
            meta: None,
        },
        handler: Arc::new(DocsSearchTool {
            snapshot: snapshot.clone(),
        }),
    })?;

    registry.register_or_replace_tool(RegisteredTool {
        definition: crate::protocol::tools::ToolDefinition {
            name: "server.explain".into(),
            title: Some("Explain capability".into()),
            description: "Explain the server, a tool, resource, or prompt by name.".into(),
            input_schema: json!({
                "type":"object",
                "properties":{
                    "target":{"type":"string","description":"Tool name, resource URI, prompt name, or 'server'."},
                    "kind":{"type":"string","enum":["server","tool","resource","prompt"]}
                },
                "required":["target"]
            }),
            output_schema: None,
            annotations: None,
            meta: None,
        },
        handler: Arc::new(ExplainTool { snapshot }),
    })?;

    Ok(())
}

struct RegistrySnapshot {
    tools: Vec<Value>,
    resources: Vec<Value>,
    prompts: Vec<Value>,
    schemas: Vec<Value>,
    instructions: Option<String>,
}

impl RegistrySnapshot {
    fn from_registry(registry: &McpRegistry) -> Self {
        let tools: Vec<Value> = registry
            .list_tools(&[])
            .into_iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "title": t.title,
                })
            })
            .collect();
        let resources: Vec<Value> = registry
            .list_resources()
            .into_iter()
            .map(|r| {
                json!({
                    "uri": r.uri,
                    "name": r.name,
                    "description": r.description,
                })
            })
            .collect();
        let prompts: Vec<Value> = registry
            .list_prompts()
            .into_iter()
            .map(|p| {
                json!({
                    "name": p.name,
                    "description": p.description,
                    "title": p.title,
                })
            })
            .collect();
        let schemas: Vec<Value> = registry
            .list_tools(&[])
            .into_iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "inputSchema": t.input_schema,
                    "outputSchema": t.output_schema,
                })
            })
            .collect();
        Self {
            tools,
            resources,
            prompts,
            schemas,
            instructions: None,
        }
    }

    fn search(&self, query: &str) -> Vec<Value> {
        let q = query.to_ascii_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut hits = Vec::new();
        for tool in &self.tools {
            if doc_matches(tool, &q) {
                hits.push(json!({"kind":"tool", "match": tool}));
            }
        }
        for resource in &self.resources {
            if doc_matches(resource, &q) {
                hits.push(json!({"kind":"resource", "match": resource}));
            }
        }
        for prompt in &self.prompts {
            if doc_matches(prompt, &q) {
                hits.push(json!({"kind":"prompt", "match": prompt}));
            }
        }
        hits
    }

    fn explain(&self, target: &str) -> String {
        if target == "server" {
            return self
                .instructions
                .clone()
                .unwrap_or_else(|| "Product OS MCP server.".into());
        }
        if let Some(tool) = self
            .tools
            .iter()
            .find(|t| t["name"].as_str() == Some(target))
        {
            return format!(
                "Tool {}: {}",
                target,
                tool["description"].as_str().unwrap_or_default()
            );
        }
        if let Some(resource) = self
            .resources
            .iter()
            .find(|r| r["uri"].as_str() == Some(target))
        {
            return format!(
                "Resource {}: {}",
                target,
                resource["description"].as_str().unwrap_or_default()
            );
        }
        if let Some(prompt) = self
            .prompts
            .iter()
            .find(|p| p["name"].as_str() == Some(target))
        {
            return format!(
                "Prompt {}: {}",
                target,
                prompt["description"].as_str().unwrap_or_default()
            );
        }
        format!("No documentation found for '{target}'.")
    }
}

fn doc_matches(doc: &Value, query: &str) -> bool {
    doc.as_object().is_some_and(|obj| {
        obj.values()
            .filter_map(|v| v.as_str())
            .any(|s| s.to_ascii_lowercase().contains(query))
    })
}

struct DocsIndexResource {
    snapshot: Arc<RegistrySnapshot>,
}

#[async_trait]
impl ResourceHandler for DocsIndexResource {
    async fn read(&self, _uri: &str, _ctx: &McpRequestContext) -> Result<Vec<ResourceContents>> {
        let body = json!({
            "sections": ["tools", "resources", "prompts", "schemas"],
            "counts": {
                "tools": self.snapshot.tools.len(),
                "resources": self.snapshot.resources.len(),
                "prompts": self.snapshot.prompts.len(),
            }
        });
        Ok(vec![json_resource(RES_DOCS, body)])
    }
}

struct DocsToolsResource {
    snapshot: Arc<RegistrySnapshot>,
}

#[async_trait]
impl ResourceHandler for DocsToolsResource {
    async fn read(&self, _uri: &str, _ctx: &McpRequestContext) -> Result<Vec<ResourceContents>> {
        Ok(vec![json_resource(
            RES_DOCS_TOOLS,
            json!({"tools": self.snapshot.tools}),
        )])
    }
}

struct DocsResourcesResource {
    snapshot: Arc<RegistrySnapshot>,
}

#[async_trait]
impl ResourceHandler for DocsResourcesResource {
    async fn read(&self, _uri: &str, _ctx: &McpRequestContext) -> Result<Vec<ResourceContents>> {
        Ok(vec![json_resource(
            RES_DOCS_RESOURCES,
            json!({"resources": self.snapshot.resources}),
        )])
    }
}

struct DocsPromptsResource {
    snapshot: Arc<RegistrySnapshot>,
}

#[async_trait]
impl ResourceHandler for DocsPromptsResource {
    async fn read(&self, _uri: &str, _ctx: &McpRequestContext) -> Result<Vec<ResourceContents>> {
        Ok(vec![json_resource(
            RES_DOCS_PROMPTS,
            json!({"prompts": self.snapshot.prompts}),
        )])
    }
}

struct SchemasToolsResource {
    snapshot: Arc<RegistrySnapshot>,
}

#[async_trait]
impl ResourceHandler for SchemasToolsResource {
    async fn read(&self, _uri: &str, _ctx: &McpRequestContext) -> Result<Vec<ResourceContents>> {
        Ok(vec![json_resource(
            RES_SCHEMAS_TOOLS,
            json!({"schemas": self.snapshot.schemas}),
        )])
    }
}

struct DocsSearchTool {
    snapshot: Arc<RegistrySnapshot>,
}

#[async_trait]
impl ToolHandler for DocsSearchTool {
    async fn call(
        &self,
        args: Map<String, Value>,
        _ctx: &McpRequestContext,
    ) -> Result<ToolCallResult> {
        let query = crate::args::arg_str(&args, &["query"]).unwrap_or_default();
        Ok(McpResponseBuilder::success_json(&json!({
            "query": query,
            "results": self.snapshot.search(&query),
        })))
    }
}

struct ExplainTool {
    snapshot: Arc<RegistrySnapshot>,
}

#[async_trait]
impl ToolHandler for ExplainTool {
    async fn call(
        &self,
        args: Map<String, Value>,
        _ctx: &McpRequestContext,
    ) -> Result<ToolCallResult> {
        let target = crate::args::arg_str(&args, &["target"]).unwrap_or_else(|| "server".into());
        Ok(McpResponseBuilder::success_text(
            self.snapshot.explain(&target),
        ))
    }
}

fn json_resource(uri: &str, body: Value) -> ResourceContents {
    ResourceContents {
        uri: uri.into(),
        mime_type: Some("application/json".into()),
        text: Some(body.to_string()),
        blob: None,
        meta: None,
    }
}
