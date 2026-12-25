import { defineConfig } from "vite";

// 实际扩展多入口自包含打包由 build.mjs 驱动，确保 MV3 content.js / popup.js 为独立 IIFE
export default defineConfig({
  build: {
    outDir: "dist",
    emptyOutDir: true,
    sourcemap: false,
  },
});

