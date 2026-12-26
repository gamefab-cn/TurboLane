export type MediaSiteId =
  | "youtube"
  | "x"
  | "bilibili"
  | "douyin"
  | "tiktok"
  | "xiaohongshu"
  | "kuaishou"
  | "vimeo"
  | "twitch"
  | "weibo"
  | "acfun"
  | "soundcloud"
  | "hls"
  | "dash"
  | "generic";

export type MediaStreamType = "page" | "hls" | "dash" | "video" | "audio";

export interface SniffedItem {
  id: string;
  kind: "magnet" | "torrent" | "media" | "telegram";
  url: string;
  label: string;
  source: "link" | "plaintext" | "bare_hash" | "media_page" | "dom_media" | "network_media";
  mediaSite?: MediaSiteId;
  streamType?: MediaStreamType;
  mimeType?: string;
  sizeBytes?: number;
}

export const SITE_DISPLAY_NAMES: Record<MediaSiteId, string> = {
  youtube: "YouTube",
  x: "X",
  bilibili: "哔哩哔哩",
  douyin: "抖音",
  tiktok: "TikTok",
  xiaohongshu: "小红书",
  kuaishou: "快手",
  vimeo: "Vimeo",
  twitch: "Twitch",
  weibo: "微博",
  acfun: "AcFun",
  soundcloud: "SoundCloud",
  hls: "HLS",
  dash: "DASH",
  generic: "音视频",
};

/** 清理各平台页面标题中的冗余后缀 */
export function cleanPageTitle(rawTitle: string, site: MediaSiteId): string {
  let title = (rawTitle || "").trim();
  if (!title) return `${SITE_DISPLAY_NAMES[site]} 视频`;

  // 去掉未读数前缀如 "(3) "
  title = title.replace(/^\(\d+\)\s*/, "");

  switch (site) {
    case "youtube":
      title = title.replace(/\s*-\s*YouTube(\s+Music)?$/i, "");
      break;
    case "bilibili":
      title = title.replace(/_哔哩哔哩_bilibili$/i, "").replace(/\s*-\s*bilibili$/i, "");
      break;
    case "douyin":
      title = title.replace(/\s*-\s*抖音$/i, "");
      break;
    case "x":
      title = title.replace(/\s*\/\s*(X|Twitter)$/i, "");
      break;
    default:
      break;
  }

  return title.trim() || `${SITE_DISPLAY_NAMES[site]} 视频`;
}

/** 识别主流视频平台的详情页并返回规范化后的下载页面 URL（参考 yt-dlp 支持站点） */
export function detectVideoPage(
  rawUrl: string,
  pageTitle?: string
): { site: MediaSiteId; canonicalUrl: string; title: string } | null {
  let u: URL;
  try {
    u = new URL(rawUrl);
  } catch {
    return null;
  }
  if (u.protocol !== "http:" && u.protocol !== "https:") return null;

  const host = u.hostname.toLowerCase();
  const path = u.pathname;

  // 1. YouTube / YouTube Music / Shorts / Live
  if (
    host === "youtu.be" ||
    host === "youtube.com" ||
    host.endsWith(".youtube.com")
  ) {
    if (host === "youtu.be" && path.length > 1) {
      return {
        site: "youtube",
        canonicalUrl: rawUrl,
        title: cleanPageTitle(pageTitle || "", "youtube"),
      };
    }
    const isWatch = path === "/watch" && u.searchParams.has("v");
    const isShorts = /^\/shorts\/[A-Za-z0-9_-]{6,}/.test(path);
    const isLive = /^\/live\/[A-Za-z0-9_-]{6,}/.test(path);
    const isEmbed = /^\/embed\/[A-Za-z0-9_-]{6,}/.test(path);
    if (isWatch || isShorts || isLive || isEmbed) {
      return {
        site: "youtube",
        canonicalUrl: rawUrl,
        title: cleanPageTitle(pageTitle || "", "youtube"),
      };
    }
    return null;
  }

  // 2. X / Twitter（推文视频、Broadcast、Spaces）
  if (
    host === "x.com" ||
    host.endsWith(".x.com") ||
    host === "twitter.com" ||
    host.endsWith(".twitter.com")
  ) {
    if (
      /^\/[^/]+\/status\/\d+/.test(path) ||
      /^\/i\/status\/\d+/.test(path) ||
      /^\/i\/broadcasts\/[A-Za-z0-9_-]+/.test(path) ||
      /^\/i\/spaces\/[A-Za-z0-9_-]+/.test(path)
    ) {
      return {
        site: "x",
        canonicalUrl: rawUrl,
        title: cleanPageTitle(pageTitle || "", "x"),
      };
    }
    return null;
  }

  // 3. 哔哩哔哩 Bilibili（BV/av/番剧/直播/短链）
  if (
    host === "bilibili.com" ||
    host.endsWith(".bilibili.com") ||
    host === "b23.tv" ||
    host.endsWith(".b23.tv")
  ) {
    if (
      host.includes("b23.tv") ||
      /^\/video\/(BV[A-Za-z0-9]+|av\d+)/i.test(path) ||
      /^\/bangumi\/play\/(ep\d+|ss\d+)/i.test(path) ||
      /^\/festival\//.test(path) ||
      (host === "live.bilibili.com" && /^\/\d+/.test(path))
    ) {
      return {
        site: "bilibili",
        canonicalUrl: rawUrl,
        title: cleanPageTitle(pageTitle || "", "bilibili"),
      };
    }
    return null;
  }

  // 4. 抖音 Douyin（详情页、笔记页以及推荐流/用户页 SPA 的 modal_id 参数）
  if (
    host === "douyin.com" ||
    host.endsWith(".douyin.com") ||
    host === "iesdouyin.com" ||
    host.endsWith(".iesdouyin.com")
  ) {
    const modalId = u.searchParams.get("modal_id");
    if (modalId && /^\d{10,}$/.test(modalId)) {
      return {
        site: "douyin",
        canonicalUrl: `https://www.douyin.com/video/${modalId}`,
        title: cleanPageTitle(pageTitle || "", "douyin"),
      };
    }
    if (
      host === "v.douyin.com" ||
      /^\/video\/\d+/.test(path) ||
      /^\/note\/\d+/.test(path) ||
      /^\/share\/video\/\d+/.test(path)
    ) {
      return {
        site: "douyin",
        canonicalUrl: rawUrl,
        title: cleanPageTitle(pageTitle || "", "douyin"),
      };
    }
    return null;
  }

  // 5. 其他主流 yt-dlp 支持视频站点
  if (
    (host === "tiktok.com" || host.endsWith(".tiktok.com")) &&
    /\/video\/\d+/.test(path)
  ) {
    return {
      site: "tiktok",
      canonicalUrl: rawUrl,
      title: cleanPageTitle(pageTitle || "", "tiktok"),
    };
  }
  if (
    (host === "xiaohongshu.com" || host.endsWith(".xiaohongshu.com")) &&
    (/^\/explore\/[a-f0-9]+/i.test(path) || /^\/discovery\/item\/[a-f0-9]+/i.test(path))
  ) {
    return {
      site: "xiaohongshu",
      canonicalUrl: rawUrl,
      title: cleanPageTitle(pageTitle || "", "xiaohongshu"),
    };
  }
  if (
    (host === "kuaishou.com" || host.endsWith(".kuaishou.com")) &&
    /^\/short-video\/[A-Za-z0-9_-]+/.test(path)
  ) {
    return {
      site: "kuaishou",
      canonicalUrl: rawUrl,
      title: cleanPageTitle(pageTitle || "", "kuaishou"),
    };
  }
  if ((host === "vimeo.com" || host.endsWith(".vimeo.com")) && /^\/\d+/.test(path)) {
    return {
      site: "vimeo",
      canonicalUrl: rawUrl,
      title: cleanPageTitle(pageTitle || "", "vimeo"),
    };
  }
  if (
    (host === "twitch.tv" || host.endsWith(".twitch.tv")) &&
    (/^\/videos\/\d+/.test(path) || host === "clips.twitch.tv" || /\/clip\//.test(path))
  ) {
    return {
      site: "twitch",
      canonicalUrl: rawUrl,
      title: cleanPageTitle(pageTitle || "", "twitch"),
    };
  }
  if (
    (host === "weibo.com" || host.endsWith(".weibo.com")) &&
    /^\/tv\/show\//.test(path)
  ) {
    return {
      site: "weibo",
      canonicalUrl: rawUrl,
      title: cleanPageTitle(pageTitle || "", "weibo"),
    };
  }
  if (
    (host === "acfun.cn" || host.endsWith(".acfun.cn")) &&
    /^\/v\/ac\d+/i.test(path)
  ) {
    return {
      site: "acfun",
      canonicalUrl: rawUrl,
      title: cleanPageTitle(pageTitle || "", "acfun"),
    };
  }
  if (
    (host === "soundcloud.com" || host.endsWith(".soundcloud.com")) &&
    path.split("/").filter(Boolean).length >= 2
  ) {
    return {
      site: "soundcloud",
      canonicalUrl: rawUrl,
      title: cleanPageTitle(pageTitle || "", "soundcloud"),
    };
  }

  return null;
}

/** 识别通过 webRequest 捕获的网络音视频流（HLS/DASH/MP4/WebM/M4A/MP3 等），并过滤碎片段 */
export function classifyNetworkMedia(
  rawUrl: string,
  contentType?: string,
  contentLength?: number
): {
  streamType: MediaStreamType;
  site: MediaSiteId;
  label: string;
  normalizedKey: string;
} | null {
  let u: URL;
  try {
    u = new URL(rawUrl);
  } catch {
    return null;
  }
  if (u.protocol !== "http:" && u.protocol !== "https:") return null;

  const host = u.hostname.toLowerCase();
  const pathLower = u.pathname.toLowerCase();
  const ct = (contentType || "").toLowerCase().split(";")[0].trim();

  // 忽略 YouTube/Bilibili 底层高频分段 range 流（这些站点由页面级 yt-dlp 统一拉取合并音视频，体验更好）
  if (host.endsWith(".googlevideo.com") || host === "googlevideo.com") {
    return null;
  }
  if (pathLower.endsWith(".m4s") || pathLower.endsWith(".ts")) {
    return null;
  }

  // 1. HLS (.m3u8)
  if (
    pathLower.endsWith(".m3u8") ||
    ct === "application/vnd.apple.mpegurl" ||
    ct === "application/x-mpegurl" ||
    ct === "audio/mpegurl"
  ) {
    return {
      streamType: "hls",
      site: inferCdnSite(host, "hls"),
      label: guessStreamLabel(u, "HLS 流媒体.m3u8"),
      normalizedKey: normalizeMediaKey(u),
    };
  }

  // 2. DASH (.mpd)
  if (pathLower.endsWith(".mpd") || ct === "application/dash+xml") {
    return {
      streamType: "dash",
      site: inferCdnSite(host, "dash"),
      label: guessStreamLabel(u, "DASH 清单.mpd"),
      normalizedKey: normalizeMediaKey(u),
    };
  }

  // 过滤过小的探测包或音效图标（< 128KB）
  if (typeof contentLength === "number" && contentLength > 0 && contentLength < 128 * 1024) {
    return null;
  }

  // 3. 直链视频
  const isVideoExt = /\.(mp4|webm|mkv|mov|flv|m4v)$/.test(pathLower);
  const isVideoMime =
    ct.startsWith("video/") && ct !== "video/mp2t" && ct !== "video/iso.segment";
  if (isVideoExt || isVideoMime) {
    return {
      streamType: "video",
      site: inferCdnSite(host, "generic"),
      label: guessStreamLabel(u, "在线视频.mp4"),
      normalizedKey: normalizeMediaKey(u),
    };
  }

  // 4. 直链音频
  const isAudioExt = /\.(m4a|mp3|aac|ogg|opus|flac|wav)$/.test(pathLower);
  const isAudioMime = ct.startsWith("audio/");
  if (isAudioExt || isAudioMime) {
    return {
      streamType: "audio",
      site: inferCdnSite(host, "generic"),
      label: guessStreamLabel(u, "在线音频.m4a"),
      normalizedKey: normalizeMediaKey(u),
    };
  }

  return null;
}

function inferCdnSite(host: string, fallback: MediaSiteId): MediaSiteId {
  if (host.includes("twimg.com") || host.includes("twitter.com") || host.includes("x.com")) {
    return "x";
  }
  if (host.includes("bilivideo.") || host.includes("hdslb.com") || host.includes("bilibili.com")) {
    return "bilibili";
  }
  if (
    host.includes("douyinvod.com") ||
    host.includes("douyinpic.com") ||
    host.includes("bytedance") ||
    host.includes("zjcdn.com") ||
    host.includes("douyin.com")
  ) {
    return "douyin";
  }
  if (host.includes("tiktokcdn")) {
    return "tiktok";
  }
  return fallback;
}

function guessStreamLabel(u: URL, fallback: string): string {
  const seg = u.pathname.split("/").filter(Boolean).pop();
  if (!seg) return fallback;
  try {
    const decoded = decodeURIComponent(seg);
    return decoded.length > 64 ? `${decoded.slice(0, 56)}...` : decoded;
  } catch {
    return seg.length > 64 ? `${seg.slice(0, 56)}...` : seg;
  }
}

function normalizeMediaKey(u: URL): string {
  // 按 origin + pathname 去重，忽略临时签名/range 抖动参数
  return `${u.origin}${u.pathname}`;
}

export function formatShortBytes(bytes?: number): string {
  if (!bytes || bytes <= 0) return "";
  const units = ["B", "KB", "MB", "GB"];
  let val = bytes;
  let idx = 0;
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024;
    idx++;
  }
  return `${val >= 10 ? val.toFixed(0) : val.toFixed(1)} ${units[idx]}`;
}
