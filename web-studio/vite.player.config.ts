import { defineConfig } from "vite";

/**
 * Standalone `dist/hyperframes-player.js` with its wasm and worker as sibling assets.
 * Not `build.lib`: library mode inlines assets as base64.
 */
export default defineConfig({
  base: "./",
  publicDir: false,
  worker: { format: "es" },
  build: {
    outDir: "dist",
    // The studio build shares dist/.
    emptyOutDir: false,
    assetsInlineLimit: 0,
    modulePreload: false,
    rollupOptions: {
      input: "src/player/hyperframes-player.ts",
      preserveEntrySignatures: "strict",
      output: { format: "es", entryFileNames: "hyperframes-player.js" },
    },
  },
});
