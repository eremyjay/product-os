import { fail, ok, runProcessHandler } from "@product-os/mcp-process-handler";
void runProcessHandler({
    ts_greet: (args, ctx) => {
        const name = typeof args.name === "string" && args.name.trim() ? args.name : "world";
        const client = ctx?.clientName ? ` (via ${ctx.clientName})` : "";
        return ok(`Hello, ${name}, from TypeScript (built)${client}!`, {
            name,
            runtime: process.version,
            bundle: "tsc",
        });
    },
    ts_sum: (args) => {
        const values = Array.isArray(args.values) ? args.values : [];
        const numbers = values.filter((v) => typeof v === "number");
        if (numbers.length !== values.length) {
            return fail("ts_sum: every entry in `values` must be a number.");
        }
        const total = numbers.reduce((acc, n) => acc + n, 0);
        return ok(`sum = ${total}`, { total, count: numbers.length });
    },
});
