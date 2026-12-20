import {
  McpUiHostContextChangedNotificationSchema,
  McpUiResourceMetaSchema,
  McpUiToolInputNotificationSchema,
  McpUiToolMetaSchema,
  McpUiToolResultNotificationSchema,
  McpUiUpdateModelContextRequestSchema,
} from "@modelcontextprotocol/ext-apps";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const fixturePath = (name) =>
  fileURLToPath(new URL(`../../../tests/fixtures/mcp-app-contract/${name}`, import.meta.url));
const fixture = (name) => JSON.parse(readFileSync(fixturePath(name), "utf8"));

function validate(schema, value, label) {
  const result = schema.safeParse(value);
  if (!result.success) {
    const errors = result.error.issues.map((issue) => `${issue.path.join(".") || "/"} ${issue.message}`).join("; ");
    throw new Error(`${label} does not match the published MCP Apps schema: ${errors}`);
  }
}

const modelTool = fixture("tool.json");
validate(McpUiToolMetaSchema, modelTool._meta.ui, "tool.json _meta.ui");

const appOnlyTool = fixture("app-only-tool.json");
validate(McpUiToolMetaSchema, appOnlyTool._meta.ui, "app-only-tool.json _meta.ui");

const resource = fixture("resource-content.json");
validate(McpUiResourceMetaSchema, resource._meta.ui, "resource-content.json _meta.ui");

for (const [file, schema] of [
  ["view-to-host-update-model-context.json", McpUiUpdateModelContextRequestSchema],
  ["host-to-view-tool-input.json", McpUiToolInputNotificationSchema],
  ["host-to-view-tool-result.json", McpUiToolResultNotificationSchema],
  ["host-to-view-context-changed.json", McpUiHostContextChangedNotificationSchema],
]) {
  const message = fixture(file);
  // The extension schema describes the MCP method object; JSON-RPC envelope fields
  // are covered separately by the core protocol fixture tests.
  validate(schema, { method: message.method, params: message.params }, file);
}

console.log("Validated 7 MCP Apps fixtures against the official ext-apps SDK schemas.");
