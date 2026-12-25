import {
  extractContextualBareHashes,
  extractFullMagnets,
  extractMagnetDisplayName,
  normalizeInfoHash,
  toMagnetUri,
} from "./utils/magnet";

interface SniffedItem {
  id: string;
  kind: "magnet" | "torrent";
  url: string;
  label: string;
  source: "link" | "plaintext" | "bare_hash";
}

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

/** 2-4. 整页嗅探：标准磁力 + 纯文本磁力 + 上下文裸 InfoHash + .torrent 链接 */
function scanPageResources() {
  const dedup = new Map<string, SniffedItem>();

  // A. 标准 <a> 标签中的 magnet: 与 .torrent
  const anchors = document.querySelectorAll<HTMLAnchorElement>("a[href]");
  for (const a of anchors) {
    const href = a.href || "";
    const lower = href.toLowerCase();
    if (lower.startsWith("magnet:?")) {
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
    } else if (lower.split("?")[0].endsWith(".torrent")) {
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
          const text = node.nodeValue || "";
          if (text.length < 32) return NodeFilter.FILTER_SKIP;
          return NodeFilter.FILTER_ACCEPT;
        },
      }
    );

    let current: Node | null;
    let scannedNodes = 0;
    while ((current = walker.nextNode()) && scannedNodes < 2500) {
      scannedNodes++;
      const text = current.nodeValue || "";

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

// 初始扫描 + 防抖 MutationObserver 监听动态加载内容
scheduleScan();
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
    "position:fixed;right:20px;bottom:20px;z-index:2147483647;padding:9px 14px;border-radius:10px;background:#141c2c;border:1px solid #3b82f6;color:#e6edf3;font-size:12.5px;font-family:system-ui,sans-serif;box-shadow:0 8px 24px rgba(0,0,0,0.45);";
  document.documentElement.appendChild(el);
  window.setTimeout(() => el.remove(), 2600);
}
