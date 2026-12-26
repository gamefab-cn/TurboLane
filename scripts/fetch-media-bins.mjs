import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "..");
const binDir = path.join(repoRoot, "src-tauri", "resources", "bin");

function parseTargetArg() {
  const idx = process.argv.indexOf("--target");
  if (idx !== -1 && process.argv[idx + 1]) {
    return process.argv[idx + 1].trim();
  }
  const platform = process.platform;
  const arch = process.arch;
  if (platform === "win32") return "x86_64-pc-windows-msvc";
  if (platform === "darwin") {
    return arch === "arm64" ? "aarch64-apple-darwin" : "x86_64-apple-darwin";
  }
  return arch === "arm64" ? "aarch64-unknown-linux-gnu" : "x86_64-unknown-linux-gnu";
}

function cleanBinDir() {
  fs.mkdirSync(binDir, { recursive: true });
  for (const entry of fs.readdirSync(binDir)) {
    if (entry === ".gitkeep") continue;
    fs.rmSync(path.join(binDir, entry), { recursive: true, force: true });
  }
  const keepFile = path.join(binDir, ".gitkeep");
  if (!fs.existsSync(keepFile)) {
    fs.writeFileSync(
      keepFile,
      "# Bundled platform-specific yt-dlp and ffmpeg binaries are populated here during release builds.\n"
    );
  }
}

async function downloadFile(url, destPath, retries = 3) {
  let lastErr;
  for (let attempt = 1; attempt <= retries; attempt++) {
    try {
      console.log(`[TurboLane] Downloading (${attempt}/${retries}): ${url}`);
      const resp = await fetch(url, {
        redirect: "follow",
        headers: {
          "User-Agent": "TurboLane-Release-Builder/1.0",
        },
      });
      if (!resp.ok) {
        throw new Error(`HTTP ${resp.status} ${resp.statusText}`);
      }
      const buf = Buffer.from(await resp.arrayBuffer());
      if (buf.length < 1_000_000) {
        throw new Error(`Downloaded binary unexpectedly small (${buf.length} bytes)`);
      }
      fs.writeFileSync(destPath, buf);
      if (process.platform !== "win32") {
        fs.chmodSync(destPath, 0o755);
      }
      console.log(
        `[TurboLane] Saved ${path.basename(destPath)} (${(buf.length / (1024 * 1024)).toFixed(2)} MB)`
      );
      return;
    } catch (err) {
      lastErr = err;
      console.warn(`[TurboLane] Download attempt ${attempt} failed: ${err}`);
      if (attempt < retries) {
        await new Promise((r) => setTimeout(r, 2500 * attempt));
      }
    }
  }
  throw new Error(`Failed to download ${url}: ${lastErr}`);
}

function resolveAssetsForTarget(target) {
  if (target.includes("windows")) {
    return {
      ytdlpUrl: "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe",
      ytdlpName: "yt-dlp.exe",
      ffmpegUrl:
        "https://github.com/eugeneware/ffmpeg-static/releases/latest/download/ffmpeg-win32-x64",
      ffmpegName: "ffmpeg.exe",
    };
  }
  if (target.includes("apple-darwin")) {
    const isArm64 = target.startsWith("aarch64");
    return {
      // yt-dlp_macos is a universal2 binary supporting both Apple Silicon and Intel
      ytdlpUrl: "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_macos",
      ytdlpName: "yt-dlp",
      ffmpegUrl: `https://github.com/eugeneware/ffmpeg-static/releases/latest/download/${
        isArm64 ? "ffmpeg-darwin-arm64" : "ffmpeg-darwin-x64"
      }`,
      ffmpegName: "ffmpeg",
    };
  }
  const isArm64 = target.startsWith("aarch64");
  return {
    ytdlpUrl: `https://github.com/yt-dlp/yt-dlp/releases/latest/download/${
      isArm64 ? "yt-dlp_linux_aarch64" : "yt-dlp_linux"
    }`,
    ytdlpName: "yt-dlp",
    ffmpegUrl: `https://github.com/eugeneware/ffmpeg-static/releases/latest/download/${
      isArm64 ? "ffmpeg-linux-arm64" : "ffmpeg-linux-x64"
    }`,
    ffmpegName: "ffmpeg",
  };
}

async function fetchForTarget(target) {
  console.log(`[TurboLane] Preparing bundled yt-dlp + FFmpeg for target: ${target}`);
  cleanBinDir();

  const { ytdlpUrl, ytdlpName, ffmpegUrl, ffmpegName } = resolveAssetsForTarget(target);
  await downloadFile(ytdlpUrl, path.join(binDir, ytdlpName));
  await downloadFile(ffmpegUrl, path.join(binDir, ffmpegName));

  const finalFiles = fs
    .readdirSync(binDir)
    .filter((f) => f !== ".gitkeep")
    .map((f) => {
      const st = fs.statSync(path.join(binDir, f));
      return `${f} (${(st.size / (1024 * 1024)).toFixed(2)} MB)`;
    });
  console.log(`[TurboLane] Bundled media binaries ready: ${finalFiles.join(", ")}`);
}

const target = parseTargetArg();
fetchForTarget(target).catch((err) => {
  console.error("[TurboLane] Failed to fetch media binaries:", err);
  process.exit(1);
});
