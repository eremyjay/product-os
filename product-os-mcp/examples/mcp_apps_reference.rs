//! Standards-based MCP Apps server example.
//!
//! Build the view first with `npm --prefix examples/mcp-app install` and
//! `npm --prefix examples/mcp-app run build`, then start this example with
//! `cargo run --release --example mcp_apps_reference`.

use std::sync::Arc;

use async_trait::async_trait;
use product_os_mcp::{
    composition::{McpManifest, McpModule},
    protocol::{
        apps::{
            McpAppsCsp, McpAppsResource, McpAppsResourceUiMetadata, McpAppsToolUiMetadata,
            McpAppsToolVisibility,
        },
        tools::{ToolCallResult, ToolDefinition},
    },
    registry::{McpRegistry, McpRequestContext, RegisteredTool, ToolHandler},
    McpResponseBuilder, ProductOSMcpServer, Result,
};
use serde_json::{json, Map, Value};

const WEATHER_VIEW_URI: &str = "ui://product-os-mcp/weather/view";

struct WeatherModule {
    html: String,
}

#[async_trait]
impl McpModule for WeatherModule {
    fn manifest(&self) -> McpManifest {
        McpManifest {
            module_id: "weather-app-example".into(),
            version: "1.0.0".into(),
            dependencies: Vec::new(),
        }
    }

    async fn register(&self, registry: &mut McpRegistry) -> Result<()> {
        registry.register_mcp_app_resource(
            McpAppsResource::new(WEATHER_VIEW_URI, "Weather view", self.html.clone())
                .with_description("Interactive weather summary and refresh controls.")
                .with_ui_metadata(McpAppsResourceUiMetadata {
                    // No external origins or iframe permissions are needed by this bundled view.
                    csp: Some(McpAppsCsp::default()),
                    prefers_border: Some(true),
                    ..McpAppsResourceUiMetadata::default()
                }),
        )?;

        registry.register_tool_with_mcp_app_ui(
            RegisteredTool {
                definition: weather_tool_definition(
                    "get_weather",
                    "Get weather",
                    "Return a readable weather summary and structured data for the interactive view.",
                ),
                handler: Arc::new(WeatherTool),
            },
            McpAppsToolUiMetadata::new(WEATHER_VIEW_URI),
        )?;

        registry.register_tool_with_mcp_app_ui(
            RegisteredTool {
                definition: weather_tool_definition(
                    "refresh_weather",
                    "Refresh weather",
                    "Refresh the weather view for a city. This helper is available to the app view.",
                ),
                handler: Arc::new(WeatherTool),
            },
            McpAppsToolUiMetadata::new(WEATHER_VIEW_URI)
                .with_visibility(vec![McpAppsToolVisibility::App]),
        )
    }
}

fn weather_tool_definition(name: &str, title: &str, description: &str) -> ToolDefinition {
    ToolDefinition {
        name: name.into(),
        title: Some(title.into()),
        description: description.into(),
        input_schema: json!({
            "type": "object",
            "properties": { "city": { "type": "string", "description": "City to forecast" } },
            "required": ["city"],
            "additionalProperties": false
        }),
        output_schema: Some(json!({
            "type": "object",
            "properties": {
                "city": { "type": "string" },
                "conditions": { "type": "string" },
                "temperatureCelsius": { "type": "number" },
                "updatedAt": { "type": "string" }
            },
            "required": ["city", "conditions", "temperatureCelsius", "updatedAt"],
            "additionalProperties": false
        })),
        annotations: None,
        meta: None,
    }
}

struct WeatherTool;

#[async_trait]
impl ToolHandler for WeatherTool {
    async fn call(
        &self,
        args: Map<String, Value>,
        _ctx: &McpRequestContext,
    ) -> Result<ToolCallResult> {
        let city = args
            .get("city")
            .and_then(Value::as_str)
            .filter(|city| !city.trim().is_empty())
            .unwrap_or("Reykjavik");
        let weather = json!({
            "city": city,
            "conditions": "Clear skies",
            "temperatureCelsius": 8.0,
            "updatedAt": "2026-11-22T00:00:00Z"
        });

        // Keep plain-language content useful to hosts that do not render the view.
        let mut result =
            McpResponseBuilder::success_text(format!("Weather in {city}: clear skies, 8 °C."));
        result.structured_content = Some(weather);
        result.meta = Some(Map::from_iter([(
            "source".into(),
            json!("reference-example"),
        )]));
        Ok(result)
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let html_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/mcp-app/dist/mcp-app.html");
    let html = std::fs::read_to_string(&html_path).unwrap_or_else(|error| {
        panic!(
            "could not read {}: {error}; build the view with `npm --prefix examples/mcp-app install && npm --prefix examples/mcp-app run build`",
            html_path.display()
        )
    });

    let built = ProductOSMcpServer::builder("product-os-mcp-app-reference")
        .module(Arc::new(WeatherModule { html }))
        .build()
        .await?;
    ProductOSMcpServer::from_built(built).serve_stdio().await
}
