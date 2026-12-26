import {
  formatShortBytes,
  SITE_DISPLAY_NAMES,
  type MediaSiteId,
  type SniffedItem,
} from "../utils/media";

type TabFilter = "all" | "media" | "bt";

const statusDot = document.getElementById("status-dot") as HTMLSpanElement;
const statusText = document.getElementById("status-text") as HTMLSpanElement;
const listEl = document.getElementById("resource-list") as HTMLDivElement;
const pushAllBtn = document.getElementById("push-all-btn") as HTMLButtonElement;
const probeCurrentBtn = document.getElementById("probe-current-btn") as HTMLButtonElement;
const feedbackEl = document.getElementById("feedback-msg") as HTMLDivElement;
const prefMedia = document.getElementById("pref-media") as HTMLInputElement;
const prefTakeover = document.getElementById("pref-takeover") as HTMLInputElement;
const prefMagnet = document.getElementById("pref-magnet") as HTMLInputElement;

const heroCard = document.getElementById("hero-card") as HTMLDivElement;
const heroSiteTag = document.getElementById("hero-site-tag") as HTMLSpanElement;
const heroTitle = document.getElementById("hero-title") as HTMLSpanElement;
const heroBtnProbe = document.getElementById("hero-btn-probe") as HTMLButtonElement;
const heroBtnBest = document.getElementById("hero-btn-best") as HTMLButtonElement;
const heroBtnAudio = document.getElementById("hero-btn-audio") as HTMLButtonElement;

const tabAll = document.getElementById("tab-all") as HTMLButtonElement;
const tabMedia = document.getElementById("tab-media") as HTMLButtonElement;
const tabBt = document.getElementById("tab-bt") as HTMLButtonElement;

let currentItems: SniffedItem[] = [];
let currentTabUrl = "";
let currentTabTitle = "";
let activeFilter: TabFilter = "all";
let primaryMediaPage: SniffedItem | null = null;

function setFeedback(text: string, isError = false) {
  feedbackEl.textContent = text;
  feedbackEl.style.color = isError ? "#f87171" : "#34d399";
}

function siteTagClass(site?: MediaSiteId): string {
  if (site === "youtube") return "tag youtube";
  if (site === "bilibili") return "tag bilibili";
  if (site === "douyin") return "tag douyin";
  if (site === "x") return "tag x";
  return "tag media";
}

function pushMediaItem(
  item: {
    url: string;
    label: string;
    mediaSite?: MediaSiteId;
    streamType?: string;
  },
  opts: { selectFormat?: boolean; audioOnly?: boolean; forceYtdlp?: boolean }
) {
  chrome.runtime.sendMessage(
    {
      type: "PUSH_MEDIA",
      url: item.url,
      filename: item.label,
      referrer: currentTabUrl,
      mediaSite: item.mediaSite,
      streamType: item.streamType,
      selectFormat: Boolean(opts.selectFormat),
      audioOnly: Boolean(opts.audioOnly),
      forceYtdlp: Boolean(opts.forceYtdlp),
    },
    (resp) => {
      if (resp?.ok) {
        const suffix = opts.selectFormat
          ? "（请在桌面端选择清晰度）"
          : opts.audioOnly
          ? "（仅音频）"
          : "";
        setFeedback(`已推送: ${item.label}${suffix}`);
      } else {
        setFeedback(`推送失败: ${resp?.error || "未连接桌面端"}`, true);
      }
    }
  );
}

function renderHero() {
  primaryMediaPage =
    currentItems.find((i) => i.kind === "media" && i.source === "media_page") || null;

  if (!primaryMediaPage) {
    heroCard.classList.remove("visible");
    return;
  }

  const site = primaryMediaPage.mediaSite || "generic";
  heroSiteTag.className = siteTagClass(site);
  heroSiteTag.textContent = SITE_DISPLAY_NAMES[site] || "VIDEO";
  heroTitle.textContent = primaryMediaPage.label;
  heroTitle.title = primaryMediaPage.url;
  heroCard.classList.add("visible");
}

function updateTabButtons() {
  const mediaCount = currentItems.filter((i) => i.kind === "media").length;
  const btCount = currentItems.filter((i) => i.kind !== "media").length;
  tabAll.textContent = `全部 (${currentItems.length})`;
  tabMedia.textContent = `音视频 (${mediaCount})`;
  tabBt.textContent = `磁力/TG (${btCount})`;

  tabAll.classList.toggle("active", activeFilter === "all");
  tabMedia.classList.toggle("active", activeFilter === "media");
  tabBt.classList.toggle("active", activeFilter === "bt");
}

function renderList() {
  renderHero();
  updateTabButtons();

  const filtered = currentItems.filter((item) => {
    // 顶部 Hero 卡已展示主视频页，在“全部/音视频”列表中避免重复占用列表项（仅当列表有其他流时隐藏，否则保留）
    if (
      primaryMediaPage &&
      item.id === primaryMediaPage.id &&
      currentItems.length > 1
    ) {
      return false;
    }
    if (activeFilter === "media") return item.kind === "media";
    if (activeFilter === "bt") return item.kind !== "media";
    return true;
  });

  listEl.innerHTML = "";
  if (filtered.length === 0) {
    if (primaryMediaPage && activeFilter !== "bt") {
      listEl.innerHTML =
        '<div class="empty">已识别当前页面视频，点击上方按钮即可选画质 / 直接下载 / 提取音频</div>';
    } else {
      listEl.innerHTML =
        '<div class="empty">当前页面未侦测到音视频流、磁力链接、.torrent 或 t.me 链接<br/>可点击左下角「解析当前页」尝试用 yt-dlp 探测</div>';
    }
    pushAllBtn.disabled = currentItems.length === 0;
    pushAllBtn.textContent =
      currentItems.length > 0
        ? `批量推送 (${currentItems.length} 项)`
        : "批量推送至 TurboLane";
    return;
  }

  pushAllBtn.disabled = false;
  pushAllBtn.textContent = `批量推送 (${currentItems.length} 项)`;

  for (const item of filtered) {
    const row = document.createElement("div");
    row.className = "item";

    const left = document.createElement("div");
    left.className = "item-left";

    const tag = document.createElement("span");
    if (item.kind === "media") {
      tag.className = siteTagClass(item.mediaSite);
      if (item.streamType === "hls") {
        tag.textContent = "M3U8";
      } else if (item.streamType === "dash") {
        tag.textContent = "MPD";
      } else if (item.streamType === "audio") {
        tag.textContent = "AUDIO";
      } else if (item.source === "media_page" && item.mediaSite) {
        tag.textContent = SITE_DISPLAY_NAMES[item.mediaSite];
      } else {
        tag.textContent = "VIDEO";
      }
    } else if (item.kind === "telegram") {
      tag.className = "tag tg";
      tag.textContent = "TG";
    } else {
      tag.className = "tag";
      tag.textContent =
        item.kind === "torrent"
          ? "TORRENT"
          : item.source === "bare_hash"
          ? "HASH"
          : "MAGNET";
    }

    const meta = document.createElement("div");
    meta.className = "item-meta";

    const label = document.createElement("span");
    label.className = "item-label";
    label.textContent = item.label;
    label.title = item.url;
    meta.appendChild(label);

    if (item.kind === "media") {
      const subParts: string[] = [];
      if (item.mediaSite && item.mediaSite !== "generic") {
        subParts.push(SITE_DISPLAY_NAMES[item.mediaSite]);
      }
      if (item.sizeBytes) {
        subParts.push(formatShortBytes(item.sizeBytes));
      }
      if (item.mimeType) {
        subParts.push(item.mimeType);
      }
      if (subParts.length > 0) {
        const sub = document.createElement("span");
        sub.className = "item-sub";
        sub.textContent = subParts.join(" · ");
        meta.appendChild(sub);
      }
    }

    left.append(tag, meta);

    const actions = document.createElement("div");
    actions.className = "btn-group";

    if (item.kind === "media") {
      if (
        item.streamType === "page" ||
        item.streamType === "hls" ||
        item.streamType === "dash"
      ) {
        const probeBtn = document.createElement("button");
        probeBtn.className = "btn-sm ghost";
        probeBtn.textContent = "选画质";
        probeBtn.addEventListener("click", () =>
          pushMediaItem(item, { selectFormat: true, forceYtdlp: true })
        );
        actions.appendChild(probeBtn);
      }
      const dlBtn = document.createElement("button");
      dlBtn.className = "btn-sm";
      dlBtn.textContent = "下载";
      dlBtn.addEventListener("click", () =>
        pushMediaItem(item, { selectFormat: false })
      );
      actions.appendChild(dlBtn);
    } else {
      const btn = document.createElement("button");
      btn.className = "btn-sm";
      btn.textContent = "下载";
      btn.addEventListener("click", () => {
        const msgType =
          item.kind === "telegram"
            ? "PUSH_TELEGRAM"
            : item.kind === "torrent"
            ? "PUSH_TORRENT"
            : "PUSH_MAGNET";
        chrome.runtime.sendMessage(
          { type: msgType, url: item.url, filename: item.label, referrer: currentTabUrl },
          (resp) => {
            if (resp?.ok) {
              setFeedback(`已推送: ${item.label}`);
            } else {
              setFeedback(`推送失败: ${resp?.error || "未连接桌面端"}`, true);
            }
          }
        );
      });
      actions.appendChild(btn);
    }

    row.append(left, actions);
    listEl.appendChild(row);
  }
}

async function init() {
  // 1. 检测 Native Messaging 连接状态
  chrome.runtime.sendMessage({ type: "PING_NATIVE" }, (resp) => {
    if (resp?.ok && resp.response?.ok) {
      statusDot.classList.add("ok");
      statusText.textContent = resp.response.data?.appRunning
        ? "桌面端运行中"
        : "Native Host 就绪";
    } else {
      const errMsg = String(resp?.error || "");
      statusText.textContent = "未连接桌面端";
      if (errMsg.toLowerCase().includes("forbidden")) {
        setFeedback(
          `扩展 ID (${chrome.runtime.id}) 未授权，请在桌面端重新点击「安装浏览器扩展」或填写该 ID`,
          true
        );
      }
    }
  });

  // 2. 加载扩展设置
  chrome.runtime.sendMessage({ type: "GET_PREFS" }, (resp) => {
    if (resp?.ok && resp.prefs) {
      prefMedia.checked = resp.prefs.mediaSniffing !== false;
      prefTakeover.checked = Boolean(resp.prefs.takeoverDownloads);
      prefMagnet.checked = Boolean(resp.prefs.smartMagnetDetect);
    }
  });

  const savePrefs = () => {
    chrome.runtime.sendMessage({
      type: "SET_PREFS",
      prefs: {
        mediaSniffing: prefMedia.checked,
        takeoverDownloads: prefTakeover.checked,
        smartMagnetDetect: prefMagnet.checked,
      },
    });
  };
  prefMedia.addEventListener("change", savePrefs);
  prefTakeover.addEventListener("change", savePrefs);
  prefMagnet.addEventListener("change", savePrefs);

  tabAll.addEventListener("click", () => {
    activeFilter = "all";
    renderList();
  });
  tabMedia.addEventListener("click", () => {
    activeFilter = "media";
    renderList();
  });
  tabBt.addEventListener("click", () => {
    activeFilter = "bt";
    renderList();
  });

  heroBtnProbe.addEventListener("click", () => {
    if (primaryMediaPage) {
      pushMediaItem(primaryMediaPage, { selectFormat: true, forceYtdlp: true });
    }
  });
  heroBtnBest.addEventListener("click", () => {
    if (primaryMediaPage) {
      pushMediaItem(primaryMediaPage, { selectFormat: false, forceYtdlp: true });
    }
  });
  heroBtnAudio.addEventListener("click", () => {
    if (primaryMediaPage) {
      pushMediaItem(primaryMediaPage, { audioOnly: true, forceYtdlp: true });
    }
  });

  probeCurrentBtn.addEventListener("click", () => {
    if (!currentTabUrl || !currentTabUrl.startsWith("http")) {
      setFeedback("当前标签页不是有效的 HTTP/HTTPS 网页", true);
      return;
    }
    pushMediaItem(
      {
        url: primaryMediaPage?.url || currentTabUrl,
        label: primaryMediaPage?.label || currentTabTitle || "当前网页音视频",
        mediaSite: primaryMediaPage?.mediaSite,
        streamType: "page",
      },
      { selectFormat: true, forceYtdlp: true }
    );
  });

  // 3. 获取当前激活标签页嗅探结果
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab?.id !== undefined) {
    currentTabUrl = tab.url || "";
    currentTabTitle = tab.title || "";
    chrome.runtime.sendMessage(
      {
        type: "GET_TAB_SNIFFED",
        tabId: tab.id,
        tabUrl: currentTabUrl,
        tabTitle: currentTabTitle,
      },
      (resp) => {
        currentItems = resp?.items || [];
        renderList();
      }
    );
  } else {
    renderList();
  }

  pushAllBtn.addEventListener("click", () => {
    if (currentItems.length === 0) return;
    pushAllBtn.disabled = true;
    chrome.runtime.sendMessage(
      { type: "PUSH_BATCH", items: currentItems, referrer: currentTabUrl },
      (resp) => {
        pushAllBtn.disabled = false;
        if (resp?.ok) {
          setFeedback(`已成功批量推送 ${resp.count} 个任务至 TurboLane`);
        } else {
          setFeedback(`批量推送失败: ${resp?.error || "请检查 Native Host"}`, true);
        }
      }
    );
  });
}

init();
