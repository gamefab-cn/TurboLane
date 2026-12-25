import { build } from "vite";
import { cpSync, existsSync, mkdirSync, rmSync } from "node:fs";
import { resolve, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const distDir = resolve(__dirname, "dist");

async function main() {
  rmSync(distDir, { recursive: true, force: true });
  mkdirSync(distDir, { recursive: true });

  const entries = [
    {
      name: "TurboLaneBg",
      entry: resolve(__dirname, "src/background.ts"),
      format: "es",
      fileName: "background.js",
    },
    {
      name: "TurboLaneContent",
      entry: resolve(__dirname, "src/content.ts"),
      format: "iife",
      fileName: "content.js",
    },
    {
      name: "TurboLanePopup",
      entry: resolve(__dirname, "src/popup/popup.ts"),
      format: "iife",
      fileName: "popup.js",
    },
  ];

  for (const item of entries) {
    await build({
      configFile: false,
      build: {
        outDir: distDir,
        emptyOutDir: false,
        sourcemap: false,
        minify: true,
        lib: {
          entry: item.entry,
          name: item.name,
          formats: [item.format],
          fileName: () => item.fileName,
        },
      },
    });
  }

  cpSync(resolve(__dirname, "manifest.json"), resolve(distDir, "manifest.json"));
  cpSync(
    resolve(__dirname, "src/popup/popup.html"),
    resolve(distDir, "popup.html")
  );
  const iconsSrc = resolve(__dirname, "icons");
  if (existsSync(iconsSrc)) {
    cpSync(iconsSrc, resolve(distDir, "icons"), { recursive: true });
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
