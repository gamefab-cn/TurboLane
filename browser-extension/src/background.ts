import {
  extractMagnetDisplayName,
  normalizeInfoHash,
  toMagnetUri,
} from "./utils/magnet";

const NATIVE_HOST_ID = "cn.gamefab.turbolane";

export interface SniffedItem {
  id: string;
  kind: "magnet" | "torrent";
  url: string;
  label: string;
  source: "link" | "plaintext" | "bare_hash";
}

interface ExtensionPrefs {
  takeoverDownloads: boolean;
  smartMagnetDetect: boolean;
  minTakeoverSizeKb: number;
}

const DEFAULT_PREFS: ExtensionPrefs = {
  takeoverDownloads: true,
  smartMagnetDetect: true,
  minTakeoverSizeKb: 1024, // 1MB 以上常规文件默认接管；.torrent 无论大小均接管
};

/** 每个标签页嗅探到的去重资源列表 */
const tabSniffedMap = new Map<number, SniffedItem[]>();

async function getPrefs(): Promise<ExtensionPrefs> {
  const stored = await chrome.storage.local.get("turbolanePrefs");
  return { ...DEFAULT_PREFS, ...(stored.turbolanePrefs || {}) };
}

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

// 1. 注册右键菜单（链接高速下载 + 划词裸 Hash 补全磁力下载）
chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: "turbolane-download-link",
      title: "使用 TurboLane 高速下载此链接",
      contexts: ["link"],
    });
    chrome.contextMenus.create({
      id: "turbolane-selection-magnet",
      title: "用 TurboLane 补全磁力 / InfoHash 并下载",
      contexts: ["selection"],
    });
  });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  try {
    if (info.menuItemId === "turbolane-download-link" && info.linkUrl) {
      const link = info.linkUrl;
      if (link.toLowerCase().startsWith("magnet:?")) {
        await pushMagnetTask(link);
      } else if (link.toLowerCase().split("?")[0].endsWith(".torrent")) {
        await pushTorrentViaBase64(link, undefined, tab?.url);
      } else {
        await pushHttpTask(link, undefined, tab?.url);
      }
    } else if (
      info.menuItemId === "turbolane-selection-magnet" &&
      info.selectionText
    ) {
      await pushMagnetTask(info.selectionText);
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

// 3. 接收来自 content.ts 与 popup.ts 的消息
chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  (async () => {
    switch (message?.type) {
      case "REPORT_SNIFFED": {
        const tabId = sender.tab?.id;
        if (typeof tabId === "number") {
          const items: SniffedItem[] = Array.isArray(message.items)
            ? message.items
            : [];
          tabSniffedMap.set(tabId, items);
          const count = items.length;
          await chrome.action.setBadgeBackgroundColor({
            color: "#2563eb",
            tabId,
          });
          await chrome.action.setBadgeText({
            text: count > 0 ? String(count > 99 ? "99+" : count) : "",
            tabId,
          });
        }
        sendResponse({ ok: true });
        break;
      }

      case "GET_TAB_SNIFFED": {
        const tabId = message.tabId as number;
        sendResponse({
          ok: true,
          items: tabSniffedMap.get(tabId) || [],
        });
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
            } else {
              await pushTorrentViaBase64(item.url, item.label, referrer);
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

chrome.tabs.onRemoved.addListener((tabId) => {
  tabSniffedMap.delete(tabId);
});
