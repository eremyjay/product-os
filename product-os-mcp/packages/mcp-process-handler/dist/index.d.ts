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
export type ProcessToolFn = (args: Record<string, unknown>, ctx: ProcessHandlerContext | undefined) => ToolCallResult | Promise<ToolCallResult>;
export type ProcessToolRegistry = Record<string, ProcessToolFn>;
/** Build a text content block. */
export declare function text(value: string): TextContentBlock;
/** Successful tool result with a single text message. */
export declare function ok(message: string, structured?: unknown): ToolCallResult;
/** Failed tool result with a single text message. */
export declare function fail(message: string): ToolCallResult;
/** Write a tool result as one newline-delimited JSON line on stdout. */
export declare function respond(result: ToolCallResult): void;
/** Read the first line from stdin (until newline or EOF). */
export declare function readOneLine(): Promise<string>;
/** Parse and validate a process handler request line. */
export declare function parseRequest(line: string): ProcessHandlerRequest;
/** Dispatch one request against a tool registry. */
export declare function dispatchRequest(request: ProcessHandlerRequest, tools: ProcessToolRegistry): Promise<ToolCallResult>;
/**
 * Run the standard product-os-mcp process handler loop (one request line in, one result out).
 * Call this as the entry point of your handler script.
 */
export declare function runProcessHandler(tools: ProcessToolRegistry): Promise<void>;
//# sourceMappingURL=index.d.ts.map