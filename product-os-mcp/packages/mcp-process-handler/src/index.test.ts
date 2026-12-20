import assert from "node:assert/strict";
import test from "node:test";

import {
  dispatchRequest,
  fail,
  ok,
  parseRequest,
  type ProcessToolRegistry,
} from "./index.js";

test("parseRequest rejects empty line", () => {
  assert.throws(() => parseRequest(""), /empty request/);
});

test("parseRequest accepts valid request", () => {
  const req = parseRequest(
    '{"tool":"demo_echo","arguments":{"q":"hi"},"context":{"protocolVersion":"2025-06-18"}}',
  );
  assert.equal(req.tool, "demo_echo");
  assert.equal(req.arguments?.q, "hi");
});

test("dispatchRequest routes to registered tool", async () => {
  const tools: ProcessToolRegistry = {
    demo_echo: (args) => ok(`echo: ${args.q}`),
  };
  const result = await dispatchRequest(
    { tool: "demo_echo", arguments: { q: "hello" } },
    tools,
  );
  assert.equal(result.isError, false);
  assert.equal(result.content[0]?.text, "echo: hello");
});

test("dispatchRequest returns fail for unknown tool", async () => {
  const result = await dispatchRequest({ tool: "missing" }, {});
  assert.equal(result.isError, true);
  assert.match(result.content[0]?.text ?? "", /unknown tool/);
});

test("ok and fail helpers shape ToolCallResult", () => {
  const success = ok("done", { n: 1 });
  assert.equal(success.isError, false);
  assert.deepStrictEqual(success.structuredContent, { n: 1 });

  const error = fail("nope");
  assert.equal(error.isError, true);
  assert.equal(error.content[0]?.text, "nope");
});
