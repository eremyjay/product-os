/**
 * Dev-mode process handler (Node >= 22.6 native TypeScript, or run after `npm run build`).
 *
 * Production deployments should use `ts-process-built/dist/handler.js` instead.
 */

import { fail, ok, runProcessHandler } from "@product-os/mcp-process-handler";

void runProcessHandler({
  ts_greet: (args, ctx) => {
    const name = typeof args.name === "string" && args.name.trim() ? args.name : "world";
    const client = ctx?.clientName ? ` (via ${ctx.clientName})` : "";
    return ok(`Hello, ${name}, from TypeScript${client}!`, {
      name,
      runtime: process.version,
    });
  },
  ts_sum: (args) => {
    const values = Array.isArray(args.values) ? args.values : [];
    const numbers = values.filter((v): v is number => typeof v === "number");
    if (numbers.length !== values.length) {
      return fail("ts_sum: every entry in `values` must be a number.");
    }
    const total = numbers.reduce((acc, n) => acc + n, 0);
    return ok(`sum = ${total}`, { total, count: numbers.length });
  },
});
