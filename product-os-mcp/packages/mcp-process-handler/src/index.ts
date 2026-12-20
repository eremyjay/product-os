/**
 * Context passed by product-os-mcp-base when invoking a process handler.
 */
export interface ProcessHandlerContext {
  protocolVersion?: string;
  clientName?: string;
  scopes?: string[];
}

/**
 * One JSON request line written to a process handler's stdin.
 */
export interface ProcessHandlerRequest {
  tool: string;
  arguments?: Record<string, unknown>;
  context?: ProcessHandlerContext;
}

export interface TextContentBlock {
  type: "text";
  text: string;
}

/**
 * One JSON response line read from a process handler's stdout.
 */
export interface ToolCallResult {
  content: TextContentBlock[];
  isError: boolean;
  structuredContent?: unknown;
}

export type ProcessToolFn = (
  args: Record<string, unknown>,
  ctx: ProcessHandlerContext | undefined,
) => ToolCallResult | Promise<ToolCallResult>;

export type ProcessToolRegistry = Record<string, ProcessToolFn>;

/** Build a text content block. */
export function text(value: string): TextContentBlock {
  return { type: "text", text: value };
}

/** Successful tool result with a single text message. */
export function ok(message: string, structured?: unknown): ToolCallResult {
  return { content: [text(message)], isError: false, structuredContent: structured };
}

/** Failed tool result with a single text message. */
export function fail(message: string): ToolCallResult {
  return { content: [text(message)], isError: true };
}

/** Write a tool result as one newline-delimited JSON line on stdout. */
export function respond(result: ToolCallResult): void {
  process.stdout.write(`${JSON.stringify(result)}\n`);
}

/** Read the first line from stdin (until newline or EOF). */
export async function readOneLine(): Promise<string> {
  const chunks: Buffer[] = [];
  for await (const chunk of process.stdin) {
    chunks.push(chunk as Buffer);
    const buffer = Buffer.concat(chunks);
    const newline = buffer.indexOf(0x0a);
    if (newline !== -1) {
      return buffer.subarray(0, newline).toString("utf8");
    }
  }
  return Buffer.concat(chunks).toString("utf8");
}

/** Parse and validate a process handler request line. */
export function parseRequest(line: string): ProcessHandlerRequest {
  const trimmed = line.trim();
  if (!trimmed) {
    throw new Error("empty request");
  }
  const request = JSON.parse(trimmed) as ProcessHandlerRequest;
  if (!request.tool || typeof request.tool !== "string") {
    throw new Error("request missing tool name");
  }
  return request;
}

/** Dispatch one request against a tool registry. */
export async function dispatchRequest(
  request: ProcessHandlerRequest,
  tools: ProcessToolRegistry,
): Promise<ToolCallResult> {
  const handler = tools[request.tool];
  if (!handler) {
    return fail(`unknown tool '${request.tool}'`);
  }
  try {
    return await handler(request.arguments ?? {}, request.context);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return fail(`handler error: ${message}`);
  }
}

/**
 * Run the standard product-os-mcp process handler loop (one request line in, one result out).
 * Call this as the entry point of your handler script.
 */
export async function runProcessHandler(tools: ProcessToolRegistry): Promise<void> {
  try {
    const line = await readOneLine();
    const request = parseRequest(line);
    respond(await dispatchRequest(request, tools));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    respond(fail(message.startsWith("empty request") ? message : `invalid request: ${message}`));
  }
}
