import {
  extractContextualBareHashes,
  extractFullMagnets,
  extractMagnetDisplayName,
  normalizeInfoHash,
  toMagnetUri,
} from "./utils/magnet";
import {
  cleanPageTitle,
  detectVideoPage,
  SITE_DISPLAY_NAMES,
  type MediaSiteId,
  type SniffedItem,
} from "./utils/media";
import {
  extractTelegramLinks,
  formatTelegramLinkLabel,
  normalizeTelegramMessageUrl,
} from "./utils/telegram";

const SKIP_TAGS = new Set([
  "SCRIPT",
  "STYLE",
  "NOSCRIPT",
  "INPUT",
  "TEXTAREA",
  "SELECT",
  "OPTION",
  "BUTTON",
  "CODE",
  "PRE",
]);

const BADGE_ATTR = "data-turbolane-injected";
const FLOATING_PILL_ID = "turbolane-media-float-pill";

let mediaSniffingEnabled = true;
let smartMagnetEnabled = true;
let dismissedForUrl: string | null = null;
let lastKnownHref = window.location.href;

// 读取用户偏好开关
chrome.runtime.sendMessage({ type: "GET_PREFS" }, (resp) => {
  if (resp?.ok && resp.prefs) {
    mediaSniffingEnabled = resp.prefs.mediaSniffing !== false;
    smartMagnetEnabled = resp.prefs.smartMagnetDetect !== false;
    scheduleScan();
  }
});

chrome.storage?.onChanged?.addListener((changes) => {
  if (changes.turbolanePrefs?.newValue) {
    const next = changes.turbolanePrefs.newValue;
    mediaSniffingEnabled = next.mediaSniffing !== false;
    smartMagnetEnabled = next.smartMagnetDetect !== false;
    if (!mediaSniffingEnabled) {
      removeFloatingPill();
    }
    scheduleScan();
  }
});

/** 1. 标准磁力链接点击事件委托：阻止系统双弹窗（按住 Alt 键临时放行） */
document.addEventListener(
  "click",
  (event) => {
    if (event.altKey || event.button !== 0) return;
    const target = event.target as HTMLElement | null;
    const anchor = target?.closest?.('a[href^="magnet:"], a[href^="MAGNET:"]') as
      | HTMLAnchorElement
      | null;
    if (!anchor) return;

    event.preventDefault();
    event.stopPropagation();

    chrome.runtime.sendMessage(
      { type: "PUSH_MAGNET", url: anchor.href },
      (resp) => {
        showMiniToast(
          resp?.ok
            ? "已推送磁力链接至 TurboLane"
            : `推送失败: ${resp?.error || "请先启动 TurboLane"}`
        );
      }
    );
  },
  true
);

/** 注入轻量级行内下载按钮（不修改原始正文文本节点内容，避免破坏页面布局） */
function injectInlineMagnetButton(anchorNode: Node, magnetUrl: string) {
  const parent = anchorNode.parentElement;
  if (!parent || parent.hasAttribute(BADGE_ATTR)) return;
  if (parent.closest(`[${BADGE_ATTR}]`)) return;

  parent.setAttribute(BADGE_ATTR, "1");
  const btn = document.createElement("button");
  btn.type = "button";
  btn.textContent = "⚡ TurboLane";
  btn.title = "点击使用 TurboLane 极道下载此磁力链接";
  btn.style.cssText =
    "margin-left:6px;padding:1px 7px;border-radius:4px;border:1px solid #2563eb;background:#1d4ed8;color:#fff;font-size:11px;line-height:1.5;cursor:pointer;vertical-align:middle;font-family:system-ui,sans-serif;";
  btn.addEventListener("click", (e) => {
    e.preventDefault();
    e.stopPropagation();
    chrome.runtime.sendMessage(
      { type: "PUSH_MAGNET", url: magnetUrl },
      (resp) => {
        showMiniToast(
          resp?.ok
            ? "已推送纯文本磁力至 TurboLane"
            : `推送失败: ${resp?.error || "未连接桌面端"}`
        );
      }
    );
  });

  parent.appendChild(btn);
}

/** 提取页面更干净的视频标题（兼容 YouTube / Bilibili / 抖音 / X 等 SPA 页面） */
function extractBestPageTitle(site: MediaSiteId): string {
  if (site === "youtube") {
    const h1 = document.querySelector<HTMLElement>(
      "h1.ytd-watch-metadata yt-formatted-string, ytd-watch-metadata h1, #title h1"
    );
    if (h1?.textContent?.trim()) return h1.textContent.trim();
  } else if (site === "bilibili") {
    const h1 = document.querySelector<HTMLElement>("h1.video-title, .video-title");
    if (h1?.textContent?.trim()) return h1.textContent.trim();
  } else if (site === "douyin") {
    const desc = document.querySelector<HTMLElement>(
      '[data-e2e="video-desc"], .video-info-detail h1'
    );
    if (desc?.textContent?.trim()) return desc.textContent.trim().slice(0, 80);
  } else if (site === "x") {
    const tweet = document.querySelector<HTMLElement>(
      'article [data-testid="tweetText"]'
    );
    if (tweet?.textContent?.trim()) return tweet.textContent.trim().slice(0, 80);
  }

  const ogTitle = document
    .querySelector<HTMLMetaElement>('meta[property="og:title"]')
    ?.content?.trim();
  return cleanPageTitle(ogTitle || document.title, site);
}

/** 扫描当前页面中的 DOM <video>/<audio> 直链与平台视频页 */
function collectMediaItems(dedup: Map<string, SniffedItem>): {
  primaryTarget: {
    url: string;
    title: string;
    site: MediaSiteId;
    streamType: "page" | "video" | "audio";
  } | null;
} {
  if (!mediaSniffingEnabled) return { primaryTarget: null };

  let primaryTarget: {
    url: string;
    title: string;
    site: MediaSiteId;
    streamType: "page" | "video" | "audio";
  } | null = null;

  // 1. 平台级视频页识别（YouTube / X / 哔哩哔哩 / 抖音 / TikTok 等）
  const detected = detectVideoPage(window.location.href, document.title);
  if (detected) {
    const title = extractBestPageTitle(detected.site);
    const id = `page:${detected.canonicalUrl}`;
    dedup.set(id, {
      id,
      kind: "media",
      url: detected.canonicalUrl,
      label: title,
      source: "media_page",
      mediaSite: detected.site,
      streamType: "page",
    });
    primaryTarget = {
      url: detected.canonicalUrl,
      title,
      site: detected.site,
      streamType: "page",
    };
  }

  // 2. DOM <video> / <audio> 直链元素扫描（跳过 blob: 与空链接）
  const mediaEls = document.querySelectorAll<HTMLMediaElement>("video, audio");
  let firstDirectMedia: {
    url: string;
    title: string;
    streamType: "video" | "audio";
  } | null = null;

  for (const el of mediaEls) {
    const isVideo = el.tagName === "VIDEO";
    const candidates: string[] = [];
    if (el.currentSrc) candidates.push(el.currentSrc);
    if (el.src) candidates.push(el.src);
    el.querySelectorAll<HTMLSourceElement>("source[src]").forEach((s) => {
      if (s.src) candidates.push(s.src);
    });

    for (const raw of candidates) {
      if (!raw || raw.startsWith("blob:") || raw.startsWith("data:")) continue;
      if (!raw.startsWith("http://") && !raw.startsWith("https://")) continue;

      const id = `dom:${raw.split("?")[0]}`;
      if (!dedup.has(id)) {
        const seg = raw.split("?")[0].split("/").pop() || (isVideo ? "video.mp4" : "audio.m4a");
        const label = decodeURIComponent(seg).slice(0, 64);
        dedup.set(id, {
          id,
          kind: "media",
          url: raw,
          label: label || (isVideo ? "网页视频" : "网页音频"),
          source: "dom_media",
          mediaSite: detected?.site || "generic",
          streamType: isVideo ? "video" : "audio",
        });
      }

      if (!firstDirectMedia && isVideo) {
        const rect = el.getBoundingClientRect();
        if (rect.width >= 240 && rect.height >= 140) {
          firstDirectMedia = {
            url: raw,
            title: cleanPageTitle(document.title, "generic"),
            streamType: "video",
          };
        }
      }
    }
  }

  if (!primaryTarget && firstDirectMedia) {
    primaryTarget = {
      url: firstDirectMedia.url,
      title: firstDirectMedia.title,
      site: "generic",
      streamType: firstDirectMedia.streamType,
    };
  }

  return { primaryTarget };
}

function removeFloatingPill() {
  const existing = document.getElementById(FLOATING_PILL_ID);
  if (existing) existing.remove();
}

/** 在识别到视频页或大尺寸 HTML5 播放器时，于页面右下角渲染不遮挡正文的悬浮下载条 */
function updateFloatingMediaPill(
  target: {
    url: string;
    title: string;
    site: MediaSiteId;
    streamType: "page" | "video" | "audio";
  } | null
) {
  if (!mediaSniffingEnabled || !target || dismissedForUrl === target.url) {
    removeFloatingPill();
    return;
  }

  // 避免在 iframe 内重复挂载
  if (window.top !== window.self) return;

  const existing = document.getElementById(FLOATING_PILL_ID) as HTMLDivElement | null;
  if (existing && existing.dataset.targetUrl === target.url) {
    return;
  }
  if (existing) existing.remove();

  const siteName = SITE_DISPLAY_NAMES[target.site] || "音视频";
  const pill = document.createElement("div");
  pill.id = FLOATING_PILL_ID;
  pill.dataset.targetUrl = target.url;
  pill.setAttribute(BADGE_ATTR, "1");
  pill.style.cssText = [
    "position:fixed",
    "right:18px",
    "bottom:22px",
    "z-index:2147483646",
    "display:flex",
    "align-items:center",
    "gap:6px",
    "padding:6px 8px 6px 11px",
    "border-radius:999px",
    "background:rgba(15,20,30,0.92)",
    "backdrop-filter:blur(10px)",
    "border:1px solid rgba(59,130,246,0.5)",
    "box-shadow:0 10px 28px rgba(0,0,0,0.45)",
    "color:#e6edf3",
    "font-family:-apple-system,BlinkMacSystemFont,'PingFang SC','Microsoft YaHei',sans-serif",
    "font-size:12px",
    "line-height:1",
    "user-select:none",
  ].join(";");

  const badge = document.createElement("span");
  badge.textContent = `⚡ ${siteName}`;
  badge.style.cssText =
    "font-weight:700;color:#60a5fa;padding-right:2px;white-space:nowrap;";

  const makeBtn = (text: string, bg: string, title: string, onClick: () => void) => {
    const b = document.createElement("button");
    b.type = "button";
    b.textContent = text;
    b.title = title;
    b.style.cssText = `padding:5px 9px;border-radius:999px;border:none;background:${bg};color:#fff;font-size:11.5px;font-weight:600;cursor:pointer;white-space:nowrap;`;
    b.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      onClick();
    });
    return b;
  };

  const pushAction = (opts: { selectFormat?: boolean; audioOnly?: boolean; label: string }) => {
    chrome.runtime.sendMessage(
      {
        type: "PUSH_MEDIA",
        url: target.url,
        filename: target.title,
        referrer: window.location.href,
        mediaSite: target.site,
        streamType: target.streamType,
        selectFormat: Boolean(opts.selectFormat),
        audioOnly: Boolean(opts.audioOnly),
      },
      (resp) => {
        showMiniToast(
          resp?.ok
            ? `已发送至 TurboLane（${opts.label}）`
            : `推送失败: ${resp?.error || "请先启动 TurboLane 并安装 Native Host"}`
        );
      }
    );
  };

  const btnProbe = makeBtn(
    "选画质",
    "#2563eb",
    "推送至 TurboLane 解析清晰度后选择下载",
    () => pushAction({ selectFormat: true, label: "解析画质" })
  );
  const btnBest = makeBtn(
    "下载",
    "#059669",
    "按最高画质直接下载",
    () => pushAction({ selectFormat: false, label: "最高画质" })
  );
  const btnAudio = makeBtn(
    "仅音频",
    "#334155",
    "仅提取/下载音频轨道",
    () => pushAction({ audioOnly: true, label: "仅音频" })
  );

  const btnClose = document.createElement("button");
  btnClose.type = "button";
  btnClose.textContent = "×";
  btnClose.title = "在当前视频页隐藏此浮窗";
  btnClose.style.cssText =
    "width:20px;height:20px;border-radius:50%;border:none;background:transparent;color:#94a3b8;font-size:14px;cursor:pointer;display:flex;align-items:center;justify-content:center;";
  btnClose.addEventListener("click", (e) => {
    e.preventDefault();
    e.stopPropagation();
    dismissedForUrl = target.url;
    removeFloatingPill();
  });

  pill.append(badge, btnProbe, btnBest, btnAudio, btnClose);
  document.documentElement.appendChild(pill);
}

/** 2-5. 整页嗅探：在线视频页 + DOM 音视频 + Telegram t.me + 标准磁力 + 纯文本磁力 + 上下文裸 InfoHash + .torrent */
function scanPageResources() {
  if (window.location.href !== lastKnownHref) {
    lastKnownHref = window.location.href;
    dismissedForUrl = null;
  }

  const dedup = new Map<string, SniffedItem>();

  // 0. 在线音视频平台与 DOM <video>/<audio> 侦测
  const { primaryTarget } = collectMediaItems(dedup);
  updateFloatingMediaPill(primaryTarget);

  // 0.5 若当前页面本身就是 Telegram 单条消息页（如 t.me/channel/123），直接纳入清单
  const currentPageTg = normalizeTelegramMessageUrl(window.location.href);
  if (currentPageTg && !dedup.has(currentPageTg)) {
    dedup.set(currentPageTg, {
      id: currentPageTg,
      kind: "telegram",
      url: currentPageTg,
      label: formatTelegramLinkLabel(currentPageTg),
      source: "link",
    });
  }

  // A. 标准 <a> 标签中的 magnet:、.torrent 与 Telegram t.me/ 消息链接
  const anchors = document.querySelectorAll<HTMLAnchorElement>("a[href]");
  for (const a of anchors) {
    const href = a.href || "";
    const lower = href.toLowerCase();
    if (smartMagnetEnabled && lower.startsWith("magnet:?")) {
      const hash = normalizeInfoHash(href);
      if (hash && !dedup.has(hash)) {
        dedup.set(hash, {
          id: hash,
          kind: "magnet",
          url: href,
          label:
            extractMagnetDisplayName(href) ||
            a.textContent?.trim() ||
            `magnet-${hash.slice(0, 8)}`,
          source: "link",
        });
      }
    } else if (smartMagnetEnabled && lower.split("?")[0].endsWith(".torrent")) {
      if (!dedup.has(href)) {
        const seg = href.split("?")[0].split("/").pop() || "download.torrent";
        dedup.set(href, {
          id: href,
          kind: "torrent",
          url: href,
          label: decodeURIComponent(seg),
          source: "link",
        });
      }
    } else {
      const tgUrl = normalizeTelegramMessageUrl(href);
      if (tgUrl && !dedup.has(tgUrl)) {
        const anchorText = a.textContent?.trim();
        const label =
          anchorText &&
          anchorText.length > 0 &&
          anchorText.length <= 48 &&
          !anchorText.startsWith("http")
            ? `${formatTelegramLinkLabel(tgUrl)} · ${anchorText}`
            : formatTelegramLinkLabel(tgUrl);
        dedup.set(tgUrl, {
          id: tgUrl,
          kind: "telegram",
          url: tgUrl,
          label,
          source: "link",
        });
      }
    }
  }

  // B. TreeWalker 扫描可见文本节点（跳过 script/style/input/textarea/contenteditable）
  if (document.body) {
    const walker = document.createTreeWalker(
      document.body,
      NodeFilter.SHOW_TEXT,
      {
        acceptNode(node) {
          const parent = node.parentElement;
          if (!parent) return NodeFilter.FILTER_REJECT;
          if (SKIP_TAGS.has(parent.tagName)) return NodeFilter.FILTER_REJECT;
          if (parent.isContentEditable) return NodeFilter.FILTER_REJECT;
          if (parent.closest("a[href]")) return NodeFilter.FILTER_SKIP;
          if (parent.closest(`[${BADGE_ATTR}]`)) return NodeFilter.FILTER_REJECT;
          const text = node.nodeValue || "";
          if (text.length < 16) return NodeFilter.FILTER_SKIP;
          return NodeFilter.FILTER_ACCEPT;
        },
      }
    );

    let current: Node | null;
    let scannedNodes = 0;
    while ((current = walker.nextNode()) && scannedNodes < 2500) {
      scannedNodes++;
      const text = current.nodeValue || "";

      // 纯文本 Telegram t.me 消息链接
      const tgLinks = extractTelegramLinks(text);
      for (const tgUrl of tgLinks) {
        if (!dedup.has(tgUrl)) {
          dedup.set(tgUrl, {
            id: tgUrl,
            kind: "telegram",
            url: tgUrl,
            label: formatTelegramLinkLabel(tgUrl),
            source: "plaintext",
          });
        }
      }

      if (smartMagnetEnabled && text.length >= 32) {
        // 纯文本完整 magnet 链接：纳入嗅探清单并注入轻量按钮
        const magnets = extractFullMagnets(text);
        for (const mag of magnets) {
          const hash = normalizeInfoHash(mag);
          if (hash) {
            if (!dedup.has(hash)) {
              dedup.set(hash, {
                id: hash,
                kind: "magnet",
                url: mag,
                label: extractMagnetDisplayName(mag) || `magnet-${hash.slice(0, 8)}`,
                source: "plaintext",
              });
            }
            injectInlineMagnetButton(current, mag);
          }
        }

        // 裸 InfoHash 智能识别：仅在上下文含磁力/种子/hash/magnet/BT 关键词时纳入嗅探清单（不改写正文）
        const contextText = current.parentElement?.textContent || text;
        const bareHashes = extractContextualBareHashes(contextText);
        for (const hash of bareHashes) {
          if (!dedup.has(hash)) {
            dedup.set(hash, {
              id: hash,
              kind: "magnet",
              url: toMagnetUri(hash),
              label: `InfoHash: ${hash.slice(0, 12)}...`,
              source: "bare_hash",
            });
          }
        }
      }
    }
  }

  chrome.runtime.sendMessage({
    type: "REPORT_SNIFFED",
    items: Array.from(dedup.values()),
  });
}

let scanTimer: number | null = null;
function scheduleScan() {
  if (scanTimer !== null) {
    window.clearTimeout(scanTimer);
  }
  scanTimer = window.setTimeout(() => {
    scanTimer = null;
    const idle = (window as unknown as { requestIdleCallback?: (cb: () => void) => void })
      .requestIdleCallback;
    if (idle) {
      idle(() => scanPageResources());
    } else {
      scanPageResources();
    }
  }, 450);
}

// 初始扫描 + SPA 路由变化监听（YouTube / X / Bilibili / 抖音）+ 防抖 MutationObserver
scheduleScan();
window.addEventListener("popstate", () => scheduleScan());
window.addEventListener("yt-navigate-finish", () => scheduleScan());

if (document.body) {
  const observer = new MutationObserver(() => scheduleScan());
  observer.observe(document.body, { childList: true, subtree: true });
}

function showMiniToast(text: string) {
  const existing = document.getElementById("turbolane-mini-toast");
  if (existing) existing.remove();

  const el = document.createElement("div");
  el.id = "turbolane-mini-toast";
  el.textContent = text;
  el.style.cssText =
    "position:fixed;right:20px;bottom:68px;z-index:2147483647;padding:9px 14px;border-radius:10px;background:#141c2c;border:1px solid #3b82f6;color:#e6edf3;font-size:12.5px;font-family:system-ui,sans-serif;box-shadow:0 8px 24px rgba(0,0,0,0.45);";
  document.documentElement.appendChild(el);
  window.setTimeout(() => el.remove(), 2800);
}
