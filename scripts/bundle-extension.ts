import { execSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, rmSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, "..");
const extDir = path.join(rootDir, "browser-extension");
const extDistDir = path.join(extDir, "dist");
const targetDir = path.join(rootDir, "src-tauri", "resources", "extension");

function main() {
  console.log("[TurboLane] Building Manifest V3 browser extension...");

  if (!existsSync(path.join(extDir, "node_modules"))) {
    console.log("[TurboLane] Installing browser-extension dependencies...");
    execSync("npm install", { cwd: extDir, stdio: "inherit" });
  }

  execSync("npm run build", { cwd: extDir, stdio: "inherit" });

  if (!existsSync(extDistDir)) {
    throw new Error(`Extension dist directory not found: ${extDistDir}`);
  }

  rmSync(targetDir, { recursive: true, force: true });
  mkdirSync(targetDir, { recursive: true });
  cpSync(extDistDir, targetDir, { recursive: true });

  console.log(`[TurboLane] Extension bundled into ${targetDir}`);
}

main();
