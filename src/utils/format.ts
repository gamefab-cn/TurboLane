export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "--";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }
  const decimals = idx >= 2 ? 1 : 0;
  return `${value.toFixed(decimals)} ${units[idx]}`;
}

export function formatSpeed(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return "--";
  const units = ["B/s", "KB/s", "MB/s", "GB/s"];
  let value = bps;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }
  const decimals = idx >= 2 ? 1 : 0;
  return `${value.toFixed(decimals)} ${units[idx]}`;
}

export function formatSpeedZero(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return "0.0 MB/s";
  return formatSpeed(bps);
}

export function formatEta(seconds: number | null, status: string): string {
  if (status === "completed") return "已完成";
  if (status === "metadata_fetching") return "正在连接...";
  if (status === "awaiting_file_selection") return "等待勾选";
  if (status === "paused") return "已暂停";
  if (status === "need_refresh") return "链接已过期";
  if (status === "error") return "下载出错";
  if (seconds === null || !Number.isFinite(seconds) || seconds < 0) {
    return "--";
  }
  const total = Math.floor(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) return `${h}时${String(m).padStart(2, "0")}分`;
  if (m > 0) return `${m}分${String(s).padStart(2, "0")}秒`;
  return `${s}秒`;
}

export function computePercent(downloaded: number, total: number, status: string): number {
  if (status === "completed") return 100;
  if (total <= 0) return 0;
  return Math.min(100, Math.max(0, Math.round((downloaded / total) * 100)));
}

export function formatDuration(seconds: number | null | undefined): string {
  if (!seconds || !Number.isFinite(seconds) || seconds <= 0) return "--";
  const total = Math.floor(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) {
    return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  }
  return `${m}:${String(s).padStart(2, "0")}`;
}

export function formatMediaSiteLabel(site: string | null | undefined): string {
  switch ((site || "").toLowerCase()) {
    case "youtube":
      return "YouTube";
    case "x":
      return "X";
    case "bilibili":
      return "B站";
    case "douyin":
      return "抖音";
    case "tiktok":
      return "TikTok";
    case "xiaohongshu":
      return "小红书";
    case "kuaishou":
      return "快手";
    case "vimeo":
      return "Vimeo";
    case "twitch":
      return "Twitch";
    case "hls":
      return "HLS";
    case "dash":
      return "DASH";
    default:
      return "音视频";
  }
}

export function formatMediaQualityLabel(
  format: string | null | undefined,
  audioOnly?: boolean
): string {
  const s = (format || "best").trim().toLowerCase();
  if (audioOnly || s === "audio" || s === "audio_m4a") return "音频 M4A";
  if (s === "audio_mp3") return "音频 MP3";
  if (s === "best" || s === "") return "最高画质";
  if (s === "2160" || s === "2160p" || s === "4k") return "4K";
  if (s === "1440" || s === "1440p" || s === "2k") return "2K";
  if (s === "1080" || s === "1080p") return "1080P";
  if (s === "720" || s === "720p") return "720P";
  if (s === "480" || s === "480p") return "480P";
  return s.length > 14 ? `${s.slice(0, 12)}..` : s;
}
