import { defineConfig } from "vite";
import { viteSingleFile } from "vite-plugin-singlefile";

export default defineConfig({
  plugins: [
    {
      name: "normalize-zod-comment-annotations",
      enforce: "pre",
      transform(source, id) {
        if (!/\/node_modules\/zod\/v4\/core\/(regexes|util)\.js$/.test(id)) {
          return null;
        }
        // Zod mentions the annotation in prose comments. Rollup reads those
        // mentions as annotations and warns about their placement.
        const code = source.replaceAll('`@__PURE__`', '`pure`');
        return code === source ? null : { code, map: null };
      },
    },
    viteSingleFile(),
  ],
  build: {
    rollupOptions: { input: "mcp-app.html" },
    outDir: "dist",
    emptyOutDir: true,
  },
});
