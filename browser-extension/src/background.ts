import {
  extractMagnetDisplayName,
  normalizeInfoHash,
  toMagnetUri,
} from "./utils/magnet";
import {
  classifyNetworkMedia,
  detectVideoPage,
  SITE_DISPLAY_NAMES,
  type MediaSiteId,
  type SniffedItem,
} from "./utils/media";
import {
  extractTelegramLinks,
  normalizeTelegramMessageUrl,
} from "./utils/telegram";

const NATIVE_HOST_ID = "cn.gamefab.turbolane";
const MAX_NET_MEDIA_PER_TAB = 36;

interface ExtensionPrefs {
  takeoverDownloads: boolean;
  smartMagnetDetect: boolean;
  mediaSniffing: boolean;
  minTakeoverSizeKb: number;
}

const DEFAULT_PREFS: ExtensionPrefs = {
  takeoverDownloads: true,
  smartMagnetDetect: true,
  mediaSniffing: true,
  minTakeoverSizeKb: 1024, // 1MB 以上常规文件默认接管；.torrent 无论大小均接管
};

/** 每个标签页 DOM 嗅探到的资源（磁力 / .torrent / 视频平台页 / DOM <video>） */
const tabDomSniffedMap = new Map<number, SniffedItem[]>();
/** 每个标签页 webRequest 捕获的网络音视频流（HLS/DASH/MP4/MP3/M4A 等） */
const tabNetMediaMap = new Map<number, Map<string, SniffedItem>>();
/** 记录每个标签页最近一次 URL，用于切页时清理旧网络流 */
const tabLastOriginPath = new Map<number, string>();

let cachedPrefs: ExtensionPrefs = { ...DEFAULT_PREFS };

async function getPrefs(): Promise<ExtensionPrefs> {
  const stored = await chrome.storage.local.get("turbolanePrefs");
  cachedPrefs = { ...DEFAULT_PREFS, ...(stored.turbolanePrefs || {}) };
  return cachedPrefs;
}

// 启动时预热配置缓存，供 webRequest 同步判断
getPrefs().catch(() => {});

function sendNative(message: Record<string, unknown>): Promise<any> {
  return new Promise((resolve, reject) => {
    chrome.runtime.sendNativeMessage(NATIVE_HOST_ID, message, (response) => {
      if (chrome.runtime.lastError) {
        reject(new Error(chrome.runtime.lastError.message));
        return;
      }
      resolve(response);
    });
  });
}

async function getCookieHeader(url: string): Promise<string> {
  try {
    const cookies = await chrome.cookies.getAll({ url });
    return cookies.map((c) => `${c.name}=${c.value}`).join("; ");
  } catch {
    return "";
  }
}

/** 导出 yt-dlp 兼容的 Netscape HTTP Cookie 文件文本（自动覆盖目标站点与主域登录态） */
async function getNetscapeCookies(targetUrl: string, referrerUrl?: string): Promise<string> {
  const seen = new Map<string, chrome.cookies.Cookie>();
  const urlsToQuery = new Set<string>([targetUrl]);
  if (referrerUrl && (referrerUrl.startsWith("http://") || referrerUrl.startsWith("https://"))) {
    urlsToQuery.add(referrerUrl);
  }

  // 针对常见跨子域登录态的平台补充根域查询
  const domainHints: string[] = [];
  for (const raw of urlsToQuery) {
    try {
      const host = new URL(raw).hostname.toLowerCase();
      if (host.includes("youtube.com") || host === "youtu.be") {
        domainHints.push("youtube.com");
      } else if (host.includes("bilibili.com") || host.includes("bilivideo.")) {
        domainHints.push("bilibili.com");
      } else if (host.includes("douyin.com") || host.includes("douyinvod.com")) {
        domainHints.push("douyin.com");
      } else if (host.includes("x.com") || host.includes("twitter.com")) {
        domainHints.push("x.com", "twitter.com");
      }
    } catch {
      // ignore invalid URL
    }
  }

  for (const u of urlsToQuery) {
    try {
      const list = await chrome.cookies.getAll({ url: u });
      for (const c of list) {
        seen.set(`${c.domain}|${c.path}|${c.name}`, c);
      }
    } catch {
      // ignore
    }
  }

  for (const domain of domainHints) {
    try {
      const list = await chrome.cookies.getAll({ domain });
      for (const c of list) {
        seen.set(`${c.domain}|${c.path}|${c.name}`, c);
      }
    } catch {
      // ignore
    }
  }

  if (seen.size === 0) return "";

  const lines: string[] = ["# Netscape HTTP Cookie File"];
  for (const c of seen.values()) {
    if (!c.name || c.name.includes("\n") || c.value.includes("\n")) continue;
    const includeSubdomains = c.domain.startsWith(".") ? "TRUE" : "FALSE";
    const secure = c.secure ? "TRUE" : "FALSE";
    const expires = c.expirationDate ? Math.floor(c.expirationDate) : 0;
    const path = c.path || "/";
    lines.push(
      `${c.domain}\t${includeSubdomains}\t${path}\t${secure}\t${expires}\t${c.name}\t${c.value}`
    );
  }
  return lines.length > 1 ? lines.join("\n") : "";
}

function arrayBufferToBase64(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  let binary = "";
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunkSize));
  }
  return btoa(binary);
}

/** 携带浏览器登录态拉取 .torrent 并以 Base64 经 Native Messaging 直传桌面端 */
async function pushTorrentViaBase64(
  url: string,
  filename?: string,
  referrer?: string
): Promise<any> {
  const res = await fetch(url, {
    credentials: "include",
    headers: referrer ? { Referer: referrer } : undefined,
  });
  if (!res.ok) {
    throw new Error(`抓取 .torrent 失败: HTTP ${res.status}`);
  }
  const buf = await res.arrayBuffer();
  const torrentBase64 = arrayBufferToBase64(buf);
  return sendNative({
    version: 1,
    type: "ADD_TASK",
    payload: {
      kind: "torrent_base64",
      url,
      filename: filename || guessFilename(url, "download.torrent"),
      headers: referrer ? { Referer: referrer } : {},
      torrentBase64,
    },
  });
}

async function pushHttpTask(
  url: string,
  filename?: string,
  referrer?: string
): Promise<any> {
  const cookie = await getCookieHeader(url);
  const headers: Record<string, string> = {
    "User-Agent": navigator.userAgent,
  };
  if (referrer) headers["Referer"] = referrer;
  if (cookie) headers["Cookie"] = cookie;

  return sendNative({
    version: 1,
    type: "ADD_TASK",
    payload: {
      kind: "http",
      url,
      filename: filename || guessFilename(url, "download.bin"),
      headers,
      torrentBase64: null,
    },
  });
}

async function pushMagnetTask(rawMagnetOrHash: string): Promise<any> {
  const norm = normalizeInfoHash(rawMagnetOrHash);
  if (!norm) {
    throw new Error("未识别到合法的磁力链接或 InfoHash");
  }
  const url = rawMagnetOrHash.trim().toLowerCase().startsWith("magnet:?")
    ? rawMagnetOrHash.trim()
    : toMagnetUri(norm);

  return sendNative({
    version: 1,
    type: "ADD_TASK",
    payload: {
      kind: "magnet",
      url,
      filename: extractMagnetDisplayName(url),
      headers: {},
      torrentBase64: null,
    },
  });
}

/** 推送在线音视频页面或 HLS/DASH 流至桌面端（yt-dlp 引擎），自动附带 Netscape Cookie 与 UA/Referer */
async function pushMediaTask(params: {
  url: string;
  filename?: string;
  referrer?: string;
  mediaSite?: MediaSiteId | string;
  formatSelector?: string;
  audioOnly?: boolean;
  selectFormat?: boolean;
}): Promise<any> {
  const cookiesTxt = await getNetscapeCookies(params.url, params.referrer);
  const headers: Record<string, string> = {
    "User-Agent": navigator.userAgent,
  };
  if (params.referrer) {
    headers["Referer"] = params.referrer;
  }

  return sendNative({
    version: 1,
    type: "ADD_TASK",
    payload: {
      kind: "media",
      url: params.url,
      filename: params.filename || undefined,
      headers,
      torrentBase64: null,
      mediaSite: params.mediaSite || undefined,
      formatSelector: params.formatSelector || undefined,
      audioOnly: Boolean(params.audioOnly),
      selectFormat: Boolean(params.selectFormat),
      cookiesTxt: cookiesTxt || undefined,
    },
  });
}

async function pushTelegramTask(rawUrl: string): Promise<any> {
  const canonical = normalizeTelegramMessageUrl(rawUrl) || rawUrl.trim();
  if (!canonical) {
    throw new Error("未识别到合法的 Telegram 消息链接");
  }
  return sendNative({
    version: 1,
    type: "ADD_TASK",
    payload: {
      kind: "telegram",
      url: canonical,
      filename: null,
      headers: {},
      torrentBase64: null,
    },
  });
}

function guessFilename(url: string, fallback: string): string {
  try {
    const u = new URL(url);
    const seg = u.pathname.split("/").filter(Boolean).pop();
    return seg ? decodeURIComponent(seg) : fallback;
  } catch {
    return fallback;
  }
}

function isTorrentDownload(item: chrome.downloads.DownloadItem): boolean {
  const mime = (item.mime || "").toLowerCase();
  const fname = (item.filename || "").toLowerCase();
  const url = (item.finalUrl || item.url || "").toLowerCase();
  return (
    mime === "application/x-bittorrent" ||
    fname.endsWith(".torrent") ||
    url.split("?")[0].endsWith(".torrent")
  );
}

/** 汇总指定标签页的 DOM 嗅探 + 网络音视频流（按优先级排序去重） */
function getCombinedTabItems(tabId: number, fallbackTabUrl?: string, fallbackTitle?: string): SniffedItem[] {
  const result: SniffedItem[] = [];
  const seenIds = new Set<string>();

  const domItems = tabDomSniffedMap.get(tabId) || [];
  let hasMediaPage = false;

  for (const item of domItems) {
    if (!seenIds.has(item.id)) {
      seenIds.add(item.id);
      if (item.source === "media_page") hasMediaPage = true;
      result.push(item);
    }
  }

  // 如果 content script 尚未回报，仍基于标签页 URL 兜底识别 YouTube / X / Bilibili / 抖音
  if (!hasMediaPage && cachedPrefs.mediaSniffing && fallbackTabUrl) {
    const detected = detectVideoPage(fallbackTabUrl, fallbackTitle);
    if (detected) {
      const id = `page:${detected.canonicalUrl}`;
      if (!seenIds.has(id)) {
        seenIds.add(id);
        result.unshift({
          id,
          kind: "media",
          url: detected.canonicalUrl,
          label: detected.title,
          source: "media_page",
          mediaSite: detected.site,
          streamType: "page",
        });
      }
    }
  }

  // 追加 webRequest 嗅探到的网络音视频流
  if (cachedPrefs.mediaSniffing) {
    const netMap = tabNetMediaMap.get(tabId);
    if (netMap) {
      for (const item of netMap.values()) {
        if (!seenIds.has(item.id)) {
          seenIds.add(item.id);
          result.push(item);
        }
      }
    }
  }

  return result;
}

async function refreshTabBadge(tabId: number) {
  const items = getCombinedTabItems(tabId);
  const count = items.length;
  const hasMedia = items.some((i) => i.kind === "media");
  try {
    await chrome.action.setBadgeBackgroundColor({
      color: hasMedia ? "#10b981" : "#2563eb",
      tabId,
    });
    await chrome.action.setBadgeText({
      text: count > 0 ? String(count > 99 ? "99+" : count) : "",
      tabId,
    });
  } catch {
    // 标签页可能已关闭
  }
}

// 1. 注册右键菜单（常规链接 + 在线视频/音频 yt-dlp + 划词裸 Hash / Telegram 链接）
chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: "turbolane-download-media",
      title: "使用 TurboLane 解析/下载在线视频与音频 (yt-dlp)",
      contexts: ["page", "video", "audio", "link"],
    });
    chrome.contextMenus.create({
      id: "turbolane-download-link",
      title: "使用 TurboLane 高速下载此链接",
      contexts: ["link"],
    });
    chrome.contextMenus.create({
      id: "turbolane-selection-magnet",
      title: "用 TurboLane 解析磁力 / InfoHash / Telegram 链接并下载",
      contexts: ["selection"],
    });
  });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  try {
    if (info.menuItemId === "turbolane-download-media") {
      const targetUrl = info.srcUrl || info.linkUrl || info.pageUrl || tab?.url;
      if (!targetUrl) return;
      const detected = detectVideoPage(targetUrl, tab?.title);
      await pushMediaTask({
        url: detected?.canonicalUrl || targetUrl,
        filename: detected?.title || tab?.title,
        referrer: tab?.url,
        mediaSite: detected?.site,
        selectFormat: true,
      });
    } else if (info.menuItemId === "turbolane-download-link" && info.linkUrl) {
      const link = info.linkUrl;
      const detected = detectVideoPage(link);
      if (link.toLowerCase().startsWith("magnet:?")) {
        await pushMagnetTask(link);
      } else if (normalizeTelegramMessageUrl(link)) {
        await pushTelegramTask(link);
      } else if (link.toLowerCase().split("?")[0].endsWith(".torrent")) {
        await pushTorrentViaBase64(link, undefined, tab?.url);
      } else if (detected) {
        await pushMediaTask({
          url: detected.canonicalUrl,
          referrer: tab?.url,
          mediaSite: detected.site,
          selectFormat: true,
        });
      } else {
        await pushHttpTask(link, undefined, tab?.url);
      }
    } else if (
      info.menuItemId === "turbolane-selection-magnet" &&
      info.selectionText
    ) {
      const tgLinks = extractTelegramLinks(info.selectionText);
      if (tgLinks.length > 0) {
        await pushTelegramTask(tgLinks.join("\n"));
      } else {
        await pushMagnetTask(info.selectionText);
      }
    }
  } catch (err) {
    console.warn("[TurboLane] 右键菜单推送失败:", err);
  }
});

// 2. 拦截浏览器常规大文件与 .torrent 下载
chrome.downloads.onDeterminingFilename.addListener((item, suggest) => {
  const url = item.finalUrl || item.url;
  if (!url || (!url.startsWith("http://") && !url.startsWith("https://"))) {
    suggest();
    return;
  }

  getPrefs()
    .then(async (prefs) => {
      if (!prefs.takeoverDownloads) {
        suggest();
        return;
      }

      const isTorrent = isTorrentDownload(item);
      const minBytes = prefs.minTakeoverSizeKb * 1024;
      const shouldTakeover =
        isTorrent || item.fileSize < 0 || item.fileSize >= minBytes;

      if (!shouldTakeover) {
        suggest();
        return;
      }

      try {
        if (isTorrent) {
          await pushTorrentViaBase64(url, item.filename, item.referrer);
        } else {
          await pushHttpTask(url, item.filename, item.referrer);
        }
        // 成功交接给 TurboLane 后取消浏览器默认下载
        chrome.downloads.cancel(item.id, () => {
          chrome.downloads.erase({ id: item.id });
        });
      } catch (err) {
        console.warn("[TurboLane] 接管失败，回退浏览器默认下载:", err);
        suggest();
      }
    })
    .catch(() => suggest());

  return true;
});

// 3. 被动监听网络响应头，实时嗅探 HLS (.m3u8)、DASH (.mpd)、MP4/WebM/M4A/MP3 音视频流
if (chrome.webRequest?.onHeadersReceived) {
  chrome.webRequest.onHeadersReceived.addListener(
    (details) => {
      if (!cachedPrefs.mediaSniffing) return;
      if (details.tabId < 0) return;
      if (details.statusCode < 200 || details.statusCode >= 300) return;

      let contentType = "";
      let contentLength = 0;
      if (details.responseHeaders) {
        for (const h of details.responseHeaders) {
          const name = h.name.toLowerCase();
          if (name === "content-type" && h.value) {
            contentType = h.value;
          } else if (name === "content-length" && h.value) {
            contentLength = parseInt(h.value, 10) || 0;
          }
        }
      }

      const classified = classifyNetworkMedia(details.url, contentType, contentLength);
      if (!classified) return;

      let map = tabNetMediaMap.get(details.tabId);
      if (!map) {
        map = new Map<string, SniffedItem>();
        tabNetMediaMap.set(details.tabId, map);
      }

      const itemId = `net:${classified.normalizedKey}`;
      const existing = map.get(itemId);
      // 保留体积更大或最新的直链 URL
      if (!existing || (contentLength > (existing.sizeBytes || 0))) {
        map.set(itemId, {
          id: itemId,
          kind: "media",
          url: details.url,
          label: classified.label,
          source: "network_media",
          mediaSite: classified.site,
          streamType: classified.streamType,
          mimeType: contentType.split(";")[0].trim() || undefined,
          sizeBytes: contentLength > 0 ? contentLength : undefined,
        });
      }

      if (map.size > MAX_NET_MEDIA_PER_TAB) {
        const firstKey = map.keys().next().value;
        if (firstKey) map.delete(firstKey);
      }

      refreshTabBadge(details.tabId);
    },
    { urls: ["<all_urls>"] },
    ["responseHeaders"]
  );
}

// 4. 接收来自 content.ts 与 popup.ts 的消息
chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  (async () => {
    switch (message?.type) {
      case "REPORT_SNIFFED": {
        const tabId = sender.tab?.id;
        if (typeof tabId === "number") {
          const items: SniffedItem[] = Array.isArray(message.items)
            ? message.items
            : [];
          tabDomSniffedMap.set(tabId, items);
          await refreshTabBadge(tabId);
        }
        sendResponse({ ok: true });
        break;
      }

      case "GET_TAB_SNIFFED": {
        const tabId = message.tabId as number;
        const tabUrl = message.tabUrl as string | undefined;
        const tabTitle = message.tabTitle as string | undefined;
        await getPrefs();
        sendResponse({
          ok: true,
          items: getCombinedTabItems(tabId, tabUrl, tabTitle),
        });
        break;
      }

      case "PUSH_MEDIA": {
        const url = String(message.url || "");
        const streamType = message.streamType as string | undefined;
        // 若是直链单文件 MP4/M4A/MP3 且未请求选画质/转码，优先走 TurboLane 多线程 HTTP 极速引擎；
        // 若是视频平台页（YouTube/X/Bilibili/抖音）或 HLS/DASH 或请求选画质/提取音频，则走 yt-dlp 引擎
        const useDirectHttp =
          (streamType === "video" || streamType === "audio") &&
          !message.selectFormat &&
          !message.audioOnly &&
          !message.forceYtdlp;

        const resp = useDirectHttp
          ? await pushHttpTask(url, message.filename, message.referrer)
          : await pushMediaTask({
              url,
              filename: message.filename,
              referrer: message.referrer,
              mediaSite: message.mediaSite,
              formatSelector: message.formatSelector,
              audioOnly: message.audioOnly,
              selectFormat: message.selectFormat,
            });
        sendResponse({ ok: true, response: resp });
        break;
      }

      case "PUSH_MAGNET": {
        const resp = await pushMagnetTask(String(message.url || ""));
        sendResponse({ ok: true, response: resp });
        break;
      }

      case "PUSH_TORRENT": {
        const resp = await pushTorrentViaBase64(
          String(message.url || ""),
          message.filename,
          message.referrer
        );
        sendResponse({ ok: true, response: resp });
        break;
      }

      case "PUSH_TELEGRAM": {
        const resp = await pushTelegramTask(String(message.url || ""));
        sendResponse({ ok: true, response: resp });
        break;
      }

      case "PUSH_BATCH": {
        const items: SniffedItem[] = Array.isArray(message.items)
          ? message.items
          : [];
        const referrer = message.referrer as string | undefined;
        let successCount = 0;

        for (const item of items) {
          try {
            if (item.kind === "magnet") {
              await pushMagnetTask(item.url);
              successCount++;
            } else if (item.kind === "telegram") {
              await pushTelegramTask(item.url);
              successCount++;
            } else if (item.kind === "torrent") {
              await pushTorrentViaBase64(item.url, item.label, referrer);
              successCount++;
            } else if (item.kind === "media") {
              if (item.streamType === "video" || item.streamType === "audio") {
                await pushHttpTask(item.url, item.label, referrer);
              } else {
                await pushMediaTask({
                  url: item.url,
                  filename: item.label,
                  referrer,
                  mediaSite: item.mediaSite,
                  selectFormat: false,
                });
              }
              successCount++;
            }
          } catch {
            // 继续处理其余条目
          }
        }
        sendResponse({ ok: true, count: successCount });
        break;
      }

      case "PING_NATIVE": {
        const resp = await sendNative({ version: 1, type: "PING", payload: {} });
        sendResponse({ ok: true, response: resp });
        break;
      }

      case "GET_PREFS": {
        const prefs = await getPrefs();
        sendResponse({ ok: true, prefs });
        break;
      }

      case "SET_PREFS": {
        const current = await getPrefs();
        const next = { ...current, ...(message.prefs || {}) };
        cachedPrefs = next;
        await chrome.storage.local.set({ turbolanePrefs: next });
        sendResponse({ ok: true, prefs: next });
        break;
      }

      default:
        sendResponse({ ok: false, error: "unknown message type" });
    }
  })().catch((err) => {
    sendResponse({ ok: false, error: String(err) });
  });

  return true;
});

// 标签页切换主文档 URL 时清空旧的网络流嗅探缓存（避免 SPA/跳转后残留上一个视频流）
chrome.tabs.onUpdated.addListener((tabId, changeInfo, tab) => {
  if (changeInfo.url) {
    try {
      const u = new URL(changeInfo.url);
      const key = `${u.origin}${u.pathname}${u.searchParams.get("v") || u.searchParams.get("modal_id") || ""}`;
      if (tabLastOriginPath.get(tabId) !== key) {
        tabLastOriginPath.set(tabId, key);
        tabNetMediaMap.delete(tabId);
        // 同步检查新 URL 是否为视频平台页
        const detected = detectVideoPage(changeInfo.url, tab.title);
        if (detected && cachedPrefs.mediaSniffing) {
          const siteLabel = SITE_DISPLAY_NAMES[detected.site];
          console.debug(`[TurboLane] 检测到 ${siteLabel} 视频页:`, detected.canonicalUrl);
        }
        refreshTabBadge(tabId);
      }
    } catch {
      // ignore
    }
  }
});

chrome.tabs.onRemoved.addListener((tabId) => {
  tabDomSniffedMap.delete(tabId);
  tabNetMediaMap.delete(tabId);
  tabLastOriginPath.delete(tabId);
});
