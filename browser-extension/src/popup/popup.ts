interface SniffedItem {
  id: string;
  kind: "magnet" | "torrent";
  url: string;
  label: string;
  source: "link" | "plaintext" | "bare_hash";
}

const statusDot = document.getElementById("status-dot") as HTMLSpanElement;
const statusText = document.getElementById("status-text") as HTMLSpanElement;
const listEl = document.getElementById("resource-list") as HTMLDivElement;
const pushAllBtn = document.getElementById("push-all-btn") as HTMLButtonElement;
const feedbackEl = document.getElementById("feedback-msg") as HTMLDivElement;
const prefTakeover = document.getElementById("pref-takeover") as HTMLInputElement;
const prefMagnet = document.getElementById("pref-magnet") as HTMLInputElement;

let currentItems: SniffedItem[] = [];
let currentTabUrl = "";

function setFeedback(text: string, isError = false) {
  feedbackEl.textContent = text;
  feedbackEl.style.color = isError ? "#f87171" : "#34d399";
}

function renderList() {
  listEl.innerHTML = "";
  if (currentItems.length === 0) {
    listEl.innerHTML =
      '<div class="empty">当前页面未嗅探到磁力链接、裸 InfoHash 或 .torrent 种子</div>';
    pushAllBtn.disabled = true;
    return;
  }

  pushAllBtn.disabled = false;
  pushAllBtn.textContent = `一键批量推送 (${currentItems.length} 项) 至 TurboLane`;

  for (const item of currentItems) {
    const row = document.createElement("div");
    row.className = "item";

    const left = document.createElement("div");
    left.className = "item-left";

    const tag = document.createElement("span");
    tag.className = "tag";
    tag.textContent =
      item.kind === "torrent"
        ? "TORRENT"
        : item.source === "bare_hash"
        ? "HASH"
        : "MAGNET";

    const label = document.createElement("span");
    label.className = "item-label";
    label.textContent = item.label;
    label.title = item.url;

    left.append(tag, label);

    const btn = document.createElement("button");
    btn.className = "btn-sm";
    btn.textContent = "下载";
    btn.addEventListener("click", () => {
      const msgType = item.kind === "torrent" ? "PUSH_TORRENT" : "PUSH_MAGNET";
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

    row.append(left, btn);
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
      prefTakeover.checked = Boolean(resp.prefs.takeoverDownloads);
      prefMagnet.checked = Boolean(resp.prefs.smartMagnetDetect);
    }
  });

  const savePrefs = () => {
    chrome.runtime.sendMessage({
      type: "SET_PREFS",
      prefs: {
        takeoverDownloads: prefTakeover.checked,
        smartMagnetDetect: prefMagnet.checked,
      },
    });
  };
  prefTakeover.addEventListener("change", savePrefs);
  prefMagnet.addEventListener("change", savePrefs);

  // 3. 获取当前激活标签页嗅探结果
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab?.id !== undefined) {
    currentTabUrl = tab.url || "";
    chrome.runtime.sendMessage(
      { type: "GET_TAB_SNIFFED", tabId: tab.id },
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
