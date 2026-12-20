/**
 * TypeScript MCP server federated by product-os-mcp-base via an `mcpChild` handler.
 *
 * Transport: newline-delimited JSON-RPC 2.0 over stdio (one JSON object per line).
 * The base completes the MCP handshake (initialize -> notifications/initialized),
 * calls tools/list at startup, and re-exposes each tool as `mcp__<serverId>__<tool>`.
 *
 * Run directly with Node >= 22.6 (native TypeScript type stripping); no build step required.
 */

import { createInterface } from "node:readline";

interface JsonRpcRequest {
  jsonrpc: "2.0";
  id?: number | string | null;
  method: string;
  params?: Record<string, unknown>;
}

interface ToolDefinition {
  name: string;
  description: string;
  inputSchema: Record<string, unknown>;
}

interface ToolResult {
  content: Array<{ type: "text"; text: string }>;
  isError: boolean;
  structuredContent?: unknown;
}

const SERVER_INFO = { name: "ts-mcp-child", version: "0.1.0" };
const PROTOCOL_VERSION = "2024-11-05";

const TOOLS: ToolDefinition[] = [
  {
    name: "reverse",
    description: "Reverse the characters of a string.",
    inputSchema: {
      type: "object",
      properties: { text: { type: "string" } },
      required: ["text"],
    },
  },
  {
    name: "now",
    description: "Return the current ISO-8601 timestamp.",
    inputSchema: { type: "object", properties: {} },
  },
];

function textResult(value: string, structured?: unknown): ToolResult {
  return { content: [{ type: "text", text: value }], isError: false, structuredContent: structured };
}

function errorResult(message: string): ToolResult {
  return { content: [{ type: "text", text: message }], isError: true };
}

function callTool(name: string, args: Record<string, unknown>): ToolResult {
  switch (name) {
    case "reverse": {
      const value = typeof args.text === "string" ? args.text : "";
      return textResult([...value].reverse().join(""));
    }
    case "now":
      return textResult(new Date().toISOString());
    default:
      return errorResult(`unknown tool '${name}'`);
  }
}

function reply(id: JsonRpcRequest["id"], result: unknown): void {
  process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id, result })}\n`);
}

function replyError(id: JsonRpcRequest["id"], code: number, message: string): void {
  process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id, error: { code, message } })}\n`);
}

function handle(request: JsonRpcRequest): void {
  const { id, method, params } = request;

  switch (method) {
    case "initialize":
      reply(id, {
        protocolVersion: PROTOCOL_VERSION,
        capabilities: { tools: {} },
        serverInfo: SERVER_INFO,
      });
      return;
    case "notifications/initialized":
      return;
    case "tools/list":
      reply(id, { tools: TOOLS });
      return;
    case "tools/call": {
      const name = typeof params?.name === "string" ? params.name : "";
      const args = (params?.arguments as Record<string, unknown>) ?? {};
      reply(id, callTool(name, args));
      return;
    }
    case "ping":
      reply(id, {});
      return;
    default:
      if (id !== undefined && id !== null) {
        replyError(id, -32601, `method not found: ${method}`);
      }
  }
}

const rl = createInterface({ input: process.stdin });
rl.on("line", (line) => {
  const trimmed = line.trim();
  if (!trimmed) {
    return;
  }
  try {
    handle(JSON.parse(trimmed) as JsonRpcRequest);
  } catch {
    // Ignore unparsable lines; the base client only waits on matching response ids.
  }
});
