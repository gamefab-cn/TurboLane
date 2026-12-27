import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  ArrowDown,
  ArrowUp,
  Film,
  Magnet,
  Pause,
  Play,
  Plus,
  Puzzle,
  Search,
  Send,
  Settings,
} from "lucide-react";
import { api, isTauriRuntime } from "./api/tauri";
import { ExtensionPanel } from "./components/ExtensionPanel";
import {
  BtFileSelectionModal,
  MediaFormatSelectionModal,
  NewTaskModal,
  RefreshLinkModal,
  SettingsModal,
} from "./components/Modals";
import { NavFilter, Sidebar } from "./components/Sidebar";
import { TaskDetailPanel } from "./components/TaskDetailPanel";
import { TaskTable } from "./components/TaskTable";
import { TelegramExplorerModal } from "./components/TelegramExplorerModal";
import { TelegramModal } from "./components/TelegramModal";
import type {
  AppSettings,
  BrowserIntegrationStatus,
  ChunkCellState,
  DownloadTask,
  GlobalTelemetry,
  MediaToolchainStatus,
  TelegramStatus,
} from "./types/download";
import { formatSpeedZero } from "./utils/format";

const DEFAULT_SETTINGS: AppSettings = {
  downloadDir: "~/Downloads",
  maxConcurrentTasks: 5,
  defaultThreads: 8,
  bufferPoolMb: 32,
  blockSizeMb: 2,
  maxDownloadSpeedKbps: 0,
  maxUploadSpeedKbps: 0,
  btAutoSelectAll: false,
  btEnableDht: true,
  btEnablePex: true,
  btEnableLsd: true,
  smartMagnetDetect: true,
  takeoverBrowserDownloads: true,
  minTakeoverSizeKb: 1024,
  mediaSniffing: true,
  mediaDefaultQuality: "best",
  ytdlpPath: "",
  ffmpegPath: "",
  mediaProxyUrl: "",
  mediaDirectCnSites: true,
  mediaCookiesBrowser: "",
  tgApiId: 0,
  tgApiHash: "",
  tgProxyUrl: "",
  tgDcPoolSize: 4,
  tgThreads: 4,
  tgUseTakeout: true,
  tgFilenameTemplate: "{name}",
  tgRouteRules: [],
};

const DEFAULT_MEDIA_TOOLCHAIN: MediaToolchainStatus = {
  ytdlpFound: false,
  ytdlpPath: null,
  ytdlpVersion: null,
  ffmpegFound: false,
  ffmpegPath: null,
  ffmpegVersion: null,
  jsRuntimeFound: false,
  jsRuntimeKind: null,
  jsRuntimePath: null,
  jsRuntimeVersion: null,
};

const DEFAULT_TG_STATUS: TelegramStatus = {
  configured: false,
  connected: false,
  authorized: false,
  userId: null,
  username: null,
  displayName: null,
  phone: null,
  homeDc: 2,
  poolSize: 4,
  proxyUrl: "",
  useTakeout: true,
};

const DEFAULT_TELEMETRY: GlobalTelemetry = {
  totalDownloadSpeed: 0,
  totalUploadSpeed: 0,
  diskWriteSpeed: 0,
  bufferUsedBytes: 0,
  bufferCapacityBytes: 32 * 1024 * 1024,
  bufferActiveBlocks: 0,
  bufferPendingFlushes: 0,
  totalFlushedBytes: 0,
  dhtNodes: 0,
  dhtStatus: "待机",
  nativeMessagingRunning: false,
  speedSparkline: [0, 0, 0, 0, 0, 0, 0, 0],
};

const DEFAULT_INTEGRATION: BrowserIntegrationStatus = {
  chromeDetected: true,
  chromeHostInstalled: false,
  edgeDetected: true,
  edgeHostInstalled: false,
  braveDetected: true,
  braveHostInstalled: false,
  firefoxDetected: true,
  firefoxHostInstalled: false,
  magnetProtocolRegistered: false,
  torrentAssociationRegistered: false,
  extensionDir: "",
  nativeHostRunning: false,
};

/** 仅在脱离 Tauri 的纯浏览器 UI 预览模式下用于展示原型效果；在 Tauri 桌面端完全使用真实后端数据 */
function createPreviewFallbackTasks(): DownloadTask[] {
  const map: ChunkCellState[] = Array.from({ length: 100 }, (_, i) => {
    if (i < 13) return "flushed";
    if (i < 30) return "downloading";
    if (i < 36) return "buffered";
    if (i >= 40 && i < 48) return "downloading";
    return "pending";
  });
  const MB = 1024 * 1024;
  const GB = 1024 * MB;
  return [
    {
      id: "preview-1",
      kind: "http",
      name: "ubuntu-24.04-desktop.iso",
      url: "https://releases.ubuntu.com/24.04/ubuntu-24.04-desktop-amd64.iso",
      saveDir: "~/Downloads",
      savePath: "~/Downloads/ubuntu-24.04-desktop.iso",
      totalSize: Math.round(5.8 * GB),
      downloadedSize: Math.round(5.8 * 0.68 * GB),
      uploadedSize: 0,
      downloadSpeed: Math.round(31.4 * MB),
      uploadSpeed: 0,
      diskWriteSpeed: Math.round(31.4 * MB),
      etaSeconds: 64,
      status: "downloading",
      errorMessage: null,
      threads: 16,
      activeThreads: 16,
      supportsRange: true,
      etag: '"ubuntu-2404"',
      lastModified: null,
      headers: {},
      segments: [],
      chunkMap: map,
      speedHistory: [1, 8, 12, 8, 16, 15, 29, 25, 21, 31.4].map((v) => v * MB),
      bufferedBytes: 18 * MB,
      infoHash: null,
      isPrivate: false,
      sequential: false,
      peers: 0,
      seeds: 0,
      files: [],
      trackers: [],
      mediaSite: null,
      mediaFormat: null,
      mediaAudioOnly: false,
      mediaThumbnail: null,
      mediaDuration: null,
      mediaFormats: [],
      createdAt: 4,
      updatedAt: 4,
    },
    {
      id: "preview-2",
      kind: "magnet",
      name: "open-movie-4k.mkv",
      url: "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
      saveDir: "~/Downloads",
      savePath: "~/Downloads/open-movie-4k.mkv",
      totalSize: Math.round(12.4 * GB),
      downloadedSize: Math.round(12.4 * 0.45 * GB),
      uploadedSize: Math.round(320 * MB),
      downloadSpeed: Math.round(11.2 * MB),
      uploadSpeed: Math.round(3.2 * MB),
      diskWriteSpeed: Math.round(11.2 * MB),
      etaSeconds: 980,
      status: "downloading",
      errorMessage: null,
      threads: 0,
      activeThreads: 0,
      supportsRange: false,
      etag: null,
      lastModified: null,
      headers: {},
      segments: [],
      chunkMap: Array.from({ length: 100 }, (_, i) =>
        i < 45 ? "flushed" : i === 45 ? "downloading" : "pending"
      ),
      speedHistory: [4, 7, 9, 10, 12, 11.2].map((v) => v * MB),
      bufferedBytes: 0,
      infoHash: "0123456789abcdef0123456789abcdef01234567",
      isPrivate: false,
      sequential: true,
      peers: 36,
      seeds: 14,
      files: [
        {
          index: 0,
          path: "open-movie-4k.mkv",
          size: Math.round(12.3 * GB),
          downloaded: Math.round(5.5 * GB),
          selected: true,
        },
        {
          index: 1,
          path: "subtitles/zh-CN.srt",
          size: 128000,
          downloaded: 128000,
          selected: true,
        },
      ],
      trackers: [
        {
          url: "udp://tracker.opentrackr.org:1337/announce",
          status: "已连接",
          peers: 36,
        },
      ],
      mediaSite: null,
      mediaFormat: null,
      mediaAudioOnly: false,
      mediaThumbnail: null,
      mediaDuration: null,
      mediaFormats: [],
      createdAt: 3,
      updatedAt: 3,
    },
    {
      id: "preview-3",
      kind: "magnet",
      name: "assets-pack-v2",
      url: "magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01",
      saveDir: "~/Downloads",
      savePath: "~/Downloads/assets-pack-v2",
      totalSize: 0,
      downloadedSize: 0,
      uploadedSize: 0,
      downloadSpeed: 0,
      uploadSpeed: 0,
      diskWriteSpeed: 0,
      etaSeconds: null,
      status: "metadata_fetching",
      errorMessage: null,
      threads: 0,
      activeThreads: 0,
      supportsRange: false,
      etag: null,
      lastModified: null,
      headers: {},
      segments: [],
      chunkMap: Array.from({ length: 100 }, () => "pending"),
      speedHistory: [],
      bufferedBytes: 0,
      infoHash: "abcdef0123456789abcdef0123456789abcdef01",
      isPrivate: false,
      sequential: false,
      peers: 0,
      seeds: 0,
      files: [],
      trackers: [],
      mediaSite: null,
      mediaFormat: null,
      mediaAudioOnly: false,
      mediaThumbnail: null,
      mediaDuration: null,
      mediaFormats: [],
      createdAt: 2,
      updatedAt: 2,
    },
    {
      id: "preview-4",
      kind: "http",
      name: "sdk-setup.exe",
      url: "https://example.com/sdk-setup.exe",
      saveDir: "~/Downloads",
      savePath: "~/Downloads/sdk-setup.exe",
      totalSize: Math.round(1.2 * GB),
      downloadedSize: Math.round(1.2 * GB),
      uploadedSize: 0,
      downloadSpeed: 0,
      uploadSpeed: 0,
      diskWriteSpeed: 0,
      etaSeconds: 0,
      status: "completed",
      errorMessage: null,
      threads: 8,
      activeThreads: 0,
      supportsRange: true,
      etag: null,
      lastModified: null,
      headers: {},
      segments: [],
      chunkMap: Array.from({ length: 100 }, () => "flushed"),
      speedHistory: [],
      bufferedBytes: 0,
      infoHash: null,
      isPrivate: false,
      sequential: false,
      peers: 0,
      seeds: 0,
      files: [],
      trackers: [],
      mediaSite: null,
      mediaFormat: null,
      mediaAudioOnly: false,
      mediaThumbnail: null,
      mediaDuration: null,
      mediaFormats: [],
      createdAt: 1,
      updatedAt: 1,
    },
  ];
}

export function App() {
  const inTauri = isTauriRuntime();
  const [tasks, setTasks] = useState<DownloadTask[]>(() =>
    inTauri ? [] : createPreviewFallbackTasks()
  );
  const [telemetry, setTelemetry] = useState<GlobalTelemetry>(() =>
    inTauri
      ? DEFAULT_TELEMETRY
      : {
          ...DEFAULT_TELEMETRY,
          totalDownloadSpeed: Math.round(42.6 * 1024 * 1024),
          totalUploadSpeed: Math.round(3.2 * 1024 * 1024),
          diskWriteSpeed: Math.round(31.4 * 1024 * 1024),
          bufferUsedBytes: 18 * 1024 * 1024,
          dhtNodes: 312,
          dhtStatus: "良好",
          nativeMessagingRunning: true,
          speedSparkline: [8, 12, 10, 18, 22, 19, 34, 28, 42.6].map(
            (v) => v * 1024 * 1024
          ),
        }
  );
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [integration, setIntegration] = useState<BrowserIntegrationStatus>(
    () =>
      inTauri
        ? DEFAULT_INTEGRATION
        : {
            ...DEFAULT_INTEGRATION,
            chromeHostInstalled: true,
            nativeHostRunning: true,
          }
  );
  const [mediaToolchain, setMediaToolchain] = useState<MediaToolchainStatus>(
    DEFAULT_MEDIA_TOOLCHAIN
  );

  const [activeFilter, setActiveFilter] = useState<NavFilter>("all");
  const [searchQuery, setSearchQuery] = useState("");
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(() =>
    inTauri ? null : "preview-1"
  );
  const [checkedIds, setCheckedIds] = useState<Set<string>>(() =>
    inTauri ? new Set() : new Set(["preview-1"])
  );
  const [showExtensionPanel, setShowExtensionPanel] = useState(true);
  const [newTaskMode, setNewTaskMode] = useState<
    "http" | "media" | "magnet" | "telegram" | null
  >(null);
  const [showTelegramModal, setShowTelegramModal] = useState(false);
  const [showTelegramExplorer, setShowTelegramExplorer] = useState(false);
  const [tgStatus, setTgStatus] = useState<TelegramStatus>(DEFAULT_TG_STATUS);
  const [showSettings, setShowSettings] = useState(false);
  const [fileSelectTask, setFileSelectTask] = useState<DownloadTask | null>(null);
  const [refreshTask, setRefreshTask] = useState<DownloadTask | null>(null);
  const [pendingInstallTaskId, setPendingInstallTaskId] = useState<string | null>(
    null
  );
  const [toast, setToast] = useState<string | null>(null);

  const searchInputRef = useRef<HTMLInputElement>(null);
  const autoInstallHandledRef = useRef<Set<string>>(new Set());

  const showToast = useCallback((msg: string) => {
    setToast(msg);
    setTimeout(() => {
      setToast((prev) => (prev === msg ? null : prev));
    }, 5500);
  }, []);

  useEffect(() => {
    if (!pendingInstallTaskId || !inTauri) return;
    const target = tasks.find((t) => t.id === pendingInstallTaskId);
    if (!target) return;
    if (target.status === "completed") {
      if (autoInstallHandledRef.current.has(target.id)) return;
      autoInstallHandledRef.current.add(target.id);
      setPendingInstallTaskId(null);
      api
        .openTaskFile(target.id)
        .then(() => {
          showToast(`新版安装包下载完成，正在启动安装程序: ${target.name}`);
        })
        .catch((e) => {
          showToast(`自动启动安装程序失败，请双击任务手动安装: ${String(e)}`);
        });
    } else if (target.status === "error") {
      setPendingInstallTaskId(null);
      showToast(
        `新版安装包下载失败: ${target.errorMessage || target.name}`
      );
    }
  }, [tasks, pendingInstallTaskId, inTauri, showToast]);

  const refreshAll = useCallback(async () => {
    if (!inTauri) return;
    try {
      const [taskList, tel] = await Promise.all([
        api.listTasks(),
        api.getTelemetry(),
      ]);
      setTasks(taskList);
      setTelemetry(tel);
      setSelectedTaskId((prev) => {
        if (prev && taskList.some((t) => t.id === prev)) return prev;
        return taskList[0]?.id ?? null;
      });
    } catch {
      // 忽略单次轮询抖动
    }
  }, [inTauri]);

  useEffect(() => {
    if (!inTauri) return;
    api.getSettings().then(setSettings).catch(() => {});
    api.getBrowserIntegrationStatus().then(setIntegration).catch(() => {});
    api.getMediaToolchainStatus().then(setMediaToolchain).catch(() => {});
    api.tgGetStatus().then(setTgStatus).catch(() => {});
    refreshAll();

    const timer = setInterval(refreshAll, 1000);
    const unlistenPromise = listen("turbolane://tasks-updated", () => {
      refreshAll();
    });

    return () => {
      clearInterval(timer);
      unlistenPromise.then((fn) => fn()).catch(() => {});
    };
  }, [inTauri, refreshAll]);

  // ⌘K / Ctrl+K 搜索快捷键
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        searchInputRef.current?.focus();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const counts = useMemo(
    () => ({
      all: tasks.length,
      downloading: tasks.filter((t) =>
        ["downloading", "queued", "metadata_fetching", "awaiting_file_selection"].includes(
          t.status
        )
      ).length,
      completed: tasks.filter((t) => t.status === "completed").length,
      media: tasks.filter((t) => t.kind === "media").length,
      bt: tasks.filter((t) => t.kind === "magnet" || t.kind === "torrent").length,
      telegram: tasks.filter((t) => t.kind === "telegram").length,
    }),
    [tasks]
  );

  const filteredTasks = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return tasks.filter((t) => {
      if (
        activeFilter === "downloading" &&
        !["downloading", "queued", "metadata_fetching", "awaiting_file_selection"].includes(
          t.status
        )
      ) {
        return false;
      }
      if (activeFilter === "completed" && t.status !== "completed") return false;
      if (activeFilter === "media" && t.kind !== "media") return false;
      if (activeFilter === "bt" && t.kind !== "magnet" && t.kind !== "torrent") return false;
      if (activeFilter === "telegram" && t.kind !== "telegram") return false;
      if (q && !t.name.toLowerCase().includes(q) && !t.url.toLowerCase().includes(q)) {
        return false;
      }
      return true;
    });
  }, [tasks, activeFilter, searchQuery]);

  const selectedTask = useMemo(
    () => tasks.find((t) => t.id === selectedTaskId) ?? filteredTasks[0] ?? null,
    [tasks, selectedTaskId, filteredTasks]
  );

  const targetIds = (): string[] => {
    if (checkedIds.size > 0) return Array.from(checkedIds);
    return selectedTask ? [selectedTask.id] : [];
  };

  const handleBatchResume = async () => {
    const ids = targetIds();
    if (!inTauri || ids.length === 0) return;
    for (const id of ids) {
      await api.resumeTask(id).catch(() => {});
    }
    await refreshAll();
  };

  const handleBatchPause = async () => {
    const ids = targetIds();
    if (!inTauri || ids.length === 0) return;
    for (const id of ids) {
      await api.pauseTask(id).catch(() => {});
    }
    await refreshAll();
  };

  const handleToggleCheck = (id: string) => {
    setCheckedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const handleToggleCheckAll = () => {
    const allChecked =
      filteredTasks.length > 0 && filteredTasks.every((t) => checkedIds.has(t.id));
    if (allChecked) {
      setCheckedIds(new Set());
    } else {
      setCheckedIds(new Set(filteredTasks.map((t) => t.id)));
    }
  };

  const handleInstallBrowser = async (
    browser: "chrome" | "edge" | "brave" | "firefox",
    customExtensionId?: string
  ) => {
    if (!inTauri) {
      showToast(`浏览器预览模式：将自动注册 ${browser.toUpperCase()} Native Host 并释放扩展`);
      return;
    }
    try {
      const msg = await api.installBrowserExtension(browser, customExtensionId);
      const nextStatus = await api.getBrowserIntegrationStatus();
      setIntegration(nextStatus);
      showToast(msg);
    } catch (e) {
      showToast(`安装失败: ${String(e)}`);
    }
  };

  const handleOpenExtensionDir = async () => {
    if (!inTauri) {
      showToast("浏览器预览模式：将在桌面端打开离线扩展目录");
      return;
    }
    try {
      const dir = await api.openExtensionDirectory();
      const nextStatus = await api.getBrowserIntegrationStatus();
      setIntegration(nextStatus);
      showToast(`已打开离线扩展目录: ${dir}`);
    } catch (e) {
      showToast(`打开扩展目录失败: ${String(e)}`);
    }
  };

  const handleRegisterProtocols = async () => {
    if (!inTauri) {
      showToast("浏览器预览模式：将在桌面端注册 magnet: 与 .torrent 关联");
      return;
    }
    try {
      const msg = await api.registerSystemProtocols();
      const nextStatus = await api.getBrowserIntegrationStatus();
      setIntegration(nextStatus);
      showToast(msg);
    } catch (e) {
      showToast(`注册失败: ${String(e)}`);
    }
  };

  const handleInstallYtdlp = async () => {
    if (!inTauri) {
      showToast("浏览器预览模式：将在桌面端自动下载官方 yt-dlp 二进制文件");
      return;
    }
    try {
      const next = await api.installYtdlp();
      setMediaToolchain(next);
      showToast(
        `yt-dlp 安装/更新成功 (${next.ytdlpVersion || "已就绪"})`
      );
    } catch (e) {
      showToast(`安装 yt-dlp 失败: ${String(e)}`);
    }
  };

  const handleInstallDeno = async () => {
    if (!inTauri) {
      showToast("浏览器预览模式：将在桌面端自动下载并解压官方 Deno 运行时");
      return;
    }
    try {
      const next = await api.installDeno();
      setMediaToolchain(next);
      showToast(
        `Deno 安装成功 (${next.jsRuntimeVersion || "已就绪"})，YouTube EJS 求解已解锁`
      );
    } catch (e) {
      showToast(`安装 Deno 失败: ${String(e)}`);
    }
  };

  const handleInstallFfmpeg = async () => {
    if (!inTauri) {
      showToast("浏览器预览模式：将在桌面端自动下载官方 FFmpeg 混流器");
      return;
    }
    try {
      const next = await api.installFfmpeg();
      setMediaToolchain(next);
      showToast(
        `FFmpeg 安装成功 (${next.ffmpegVersion || "已就绪"})，现已支持 1080P/4K DASH 混流`
      );
    } catch (e) {
      showToast(`安装 FFmpeg 失败: ${String(e)}`);
    }
  };

  const handleRetryTask = async (task: DownloadTask) => {
    if (!inTauri) {
      showToast(`预览模式：重试任务 ${task.name}`);
      return;
    }
    try {
      await api.resumeTask(task.id);
      await refreshAll();
      showToast(`已重新启动任务: ${task.name}`);
    } catch (e) {
      showToast(`重试失败: ${String(e)}`);
    }
  };

  const handleUpdateSettings = async (next: AppSettings) => {
    setSettings(next);
    if (inTauri) {
      const saved = await api.updateSettings(next);
      setSettings(saved);
      api.getMediaToolchainStatus().then(setMediaToolchain).catch(() => {});
      showToast("设置已保存并立即生效");
    }
  };

  const sparklinePath = useMemo(() => {
    const vals = telemetry.speedSparkline.length > 1 ? telemetry.speedSparkline : [0, 0];
    const maxVal = Math.max(...vals, 1);
    const w = 68;
    const h = 24;
    return vals
      .map((v, i) => {
        const x = (i / Math.max(1, vals.length - 1)) * w;
        const y = h - 3 - (v / maxVal) * (h - 6);
        return `${i === 0 ? "M" : "L"} ${x.toFixed(1)} ${y.toFixed(1)}`;
      })
      .join(" ");
  }, [telemetry.speedSparkline]);

  return (
    <div className="h-screen w-screen bg-[#0d1118] text-[#e6edf3] flex flex-col overflow-hidden">
      {/* 主操作工具栏 */}
      <div className="h-14 px-4 bg-[#111723] border-b border-[#1e2636] flex items-center justify-between gap-3 shrink-0 select-none">
        {/* 左侧操作按钮组 */}
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => setNewTaskMode("http")}
            className="h-9 px-3.5 rounded-lg bg-[#182030] hover:bg-[#202b40] border border-[#28354e] text-[13px] font-medium text-[#e6edf3] inline-flex items-center gap-1.5 transition-colors cursor-pointer"
          >
            <Plus className="w-4 h-4 text-[#9fb2cf]" />
            新建任务
          </button>

          <button
            type="button"
            onClick={() => setNewTaskMode("media")}
            className="h-9 px-3.5 rounded-lg bg-[#182030] hover:bg-[#202b40] border border-[#28354e] text-[13px] font-medium text-[#e6edf3] inline-flex items-center gap-1.5 transition-colors cursor-pointer"
          >
            <Film className="w-4 h-4 text-sky-400" />
            在线视频
          </button>

          <button
            type="button"
            onClick={() => setNewTaskMode("magnet")}
            className="h-9 px-3.5 rounded-lg bg-[#182030] hover:bg-[#202b40] border border-[#28354e] text-[13px] font-medium text-[#e6edf3] inline-flex items-center gap-1.5 transition-colors cursor-pointer"
          >
            <Magnet className="w-4 h-4 text-[#9fb2cf]" />
            磁力链接
          </button>

          <button
            type="button"
            onClick={() => {
              if (tgStatus.authorized) {
                setShowTelegramExplorer(true);
              } else {
                setShowTelegramModal(true);
              }
            }}
            className="h-9 px-3.5 rounded-lg bg-[#182030] hover:bg-[#202b40] border border-[#28354e] text-[13px] font-medium text-[#e6edf3] inline-flex items-center gap-1.5 transition-colors cursor-pointer"
            title={
              tgStatus.authorized
                ? `Telegram 已登录 (${tgStatus.displayName || tgStatus.username || "账号"})，点击浏览频道/导出/转发`
                : "点击配置代理并扫码登录 Telegram"
            }
          >
            <Send className="w-3.5 h-3.5 text-sky-400" />
            <span>Telegram</span>
            <span
              className={`w-1.5 h-1.5 rounded-full ${
                tgStatus.authorized ? "bg-emerald-400" : "bg-slate-500"
              }`}
            />
          </button>

          <button
            type="button"
            onClick={handleBatchResume}
            className="h-9 px-3 rounded-lg bg-[#161e2d] hover:bg-[#1e293d] border border-[#26324a] text-[13px] font-medium text-[#cdd8ea] inline-flex items-center gap-1.5 transition-colors cursor-pointer"
          >
            <Play className="w-3.5 h-3.5" />
            开始
          </button>

          <button
            type="button"
            onClick={handleBatchPause}
            className="h-9 px-3 rounded-lg bg-[#161e2d] hover:bg-[#1e293d] border border-[#26324a] text-[13px] font-medium text-[#cdd8ea] inline-flex items-center gap-1.5 transition-colors cursor-pointer"
          >
            <Pause className="w-3.5 h-3.5" />
            暂停
          </button>

          <button
            type="button"
            onClick={() => setShowExtensionPanel((v) => !v)}
            className="h-9 px-4 rounded-lg bg-[#2563eb] hover:bg-[#3b82f6] text-[13px] font-medium text-white shadow-[0_0_20px_rgba(37,99,235,0.35)] inline-flex items-center gap-1.5 transition-colors cursor-pointer"
          >
            <Puzzle className="w-4 h-4" />
            安装浏览器扩展
          </button>
        </div>

        {/* 右侧搜索框 + 全局实时速度 Sparkline + 设置 */}
        <div className="flex items-center gap-4">
          <div className="relative w-[220px]">
            <Search className="w-3.5 h-3.5 text-[#6d7c96] absolute left-3 top-1/2 -translate-y-1/2" />
            <input
              ref={searchInputRef}
              type="text"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="搜索任务..."
              className="w-full h-9 pl-8 pr-11 rounded-lg bg-[#151c2a] border border-[#243047] text-[12.5px] text-[#e6edf3] placeholder-[#6d7c96] focus:outline-none focus:border-blue-500"
            />
            <span className="absolute right-2.5 top-1/2 -translate-y-1/2 text-[11px] text-[#6d7c96] font-mono">
              ⌘K
            </span>
          </div>

          <div className="flex items-center gap-2.5">
            <div className="text-[11.5px] font-medium leading-tight tabular-nums">
              <div className="flex items-center gap-1 text-[#60a5fa]">
                <ArrowDown className="w-3 h-3" />
                <span>{formatSpeedZero(telemetry.totalDownloadSpeed)}</span>
              </div>
              <div className="flex items-center gap-1 text-emerald-400 mt-0.5">
                <ArrowUp className="w-3 h-3" />
                <span>{formatSpeedZero(telemetry.totalUploadSpeed)}</span>
              </div>
            </div>

            <svg viewBox="0 0 68 24" className="w-[68px] h-6 overflow-visible">
              <defs>
                <linearGradient id="spark-stroke" x1="0" y1="0" x2="1" y2="0">
                  <stop offset="0%" stopColor="#38bdf8" />
                  <stop offset="100%" stopColor="#34d399" />
                </linearGradient>
              </defs>
              <path
                d={sparklinePath}
                fill="none"
                stroke="url(#spark-stroke)"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            </svg>
          </div>

          <button
            type="button"
            aria-label="打开全局设置"
            onClick={() => setShowSettings(true)}
            className="w-9 h-9 rounded-lg bg-[#161e2d] hover:bg-[#1f2a40] border border-[#253147] flex items-center justify-center text-[#9fb0cc] hover:text-white transition-colors cursor-pointer"
          >
            <Settings className="w-4 h-4" />
          </button>
        </div>
      </div>

      {/* 三栏主体区 */}
      <div className="flex-1 min-h-0 flex overflow-hidden">
        <Sidebar
          activeFilter={activeFilter}
          onSelectFilter={setActiveFilter}
          showExtensionPanel={showExtensionPanel}
          onToggleExtensionPanel={() => setShowExtensionPanel((v) => !v)}
          counts={counts}
          telemetry={telemetry}
        />

        <main className="flex-1 min-w-0 p-4 flex flex-col gap-4 overflow-hidden">
          <TaskTable
            tasks={filteredTasks}
            selectedTaskId={selectedTask?.id ?? null}
            checkedIds={checkedIds}
            onSelectTask={setSelectedTaskId}
            onToggleCheck={handleToggleCheck}
            onToggleCheckAll={handleToggleCheckAll}
            onOpenFileSelection={setFileSelectTask}
            onOpenRefreshLink={setRefreshTask}
            onOpenTaskFolder={async (task) => {
              if (!inTauri) {
                showToast(`预览模式：打开目录 ${task.saveDir}`);
                return;
              }
              try {
                await api.openTaskFolder(task.id);
              } catch (e) {
                showToast(`打开文件夹失败: ${String(e)}`);
              }
            }}
            onOpenTaskFile={async (task) => {
              if (task.status !== "completed") return;
              if (!inTauri) {
                showToast(`预览模式：打开文件 ${task.savePath}`);
                return;
              }
              try {
                await api.openTaskFile(task.id);
              } catch (e) {
                showToast(`打开文件失败: ${String(e)}`);
              }
            }}
            onRetryTask={handleRetryTask}
            onDeleteTask={async (task) => {
              if (task.id === pendingInstallTaskId) {
                setPendingInstallTaskId(null);
              }
              if (!inTauri) {
                setTasks((prev) => prev.filter((t) => t.id !== task.id));
                return;
              }
              await api.deleteTask(task.id, false);
              await refreshAll();
              showToast(`已移除任务: ${task.name}`);
            }}
          />

          <TaskDetailPanel
            task={selectedTask}
            telemetry={telemetry}
            settings={settings}
            onRetryTask={handleRetryTask}
            onOpenTaskFolder={async (task) => {
              if (!inTauri) {
                showToast(`预览模式：打开目录 ${task.saveDir}`);
                return;
              }
              try {
                await api.openTaskFolder(task.id);
              } catch (e) {
                showToast(`打开文件夹失败: ${String(e)}`);
              }
            }}
            onConfirmBtFiles={async (taskId, indices, seq) => {
              if (!inTauri) return;
              try {
                await api.confirmBtFiles({
                  taskId,
                  selectedIndices: indices,
                  sequential: seq,
                });
                await refreshAll();
                showToast("已更新 BT 文件选择");
              } catch (e) {
                showToast(String(e));
              }
            }}
          />
        </main>

        {showExtensionPanel && (
          <ExtensionPanel
            status={integration}
            mediaToolchain={mediaToolchain}
            settings={settings}
            onInstallBrowser={handleInstallBrowser}
            onOpenExtensionDir={handleOpenExtensionDir}
            onRegisterProtocols={handleRegisterProtocols}
            onInstallYtdlp={handleInstallYtdlp}
            onInstallDeno={handleInstallDeno}
            onInstallFfmpeg={handleInstallFfmpeg}
            onToggleSetting={(key, value) => {
              handleUpdateSettings({ ...settings, [key]: value });
            }}
          />
        )}
      </div>

      {/* 弹窗 */}
      {newTaskMode && (
        <NewTaskModal
          initialMode={newTaskMode}
          defaultDir={settings.downloadDir}
          defaultThreads={settings.defaultThreads}
          defaultQuality={settings.mediaDefaultQuality}
          mediaToolchain={mediaToolchain}
          onInstallYtdlp={handleInstallYtdlp}
          defaultTgThreads={settings.tgThreads || 4}
          tgAuthorized={tgStatus.authorized}
          onOpenTelegramLogin={() => setShowTelegramModal(true)}
          onOpenTelegramExplorer={() => setShowTelegramExplorer(true)}
          onClose={() => setNewTaskMode(null)}
          onSubmitHttp={async (payload) => {
            if (!inTauri) {
              showToast(`预览模式：已创建 HTTP 任务 ${payload.url}`);
              return;
            }
            const task = await api.addHttpTask(payload);
            setSelectedTaskId(task.id);
            await refreshAll();
            showToast(`已开始多线程下载: ${task.name}`);
          }}
          onSubmitMedia={async (payload) => {
            if (!inTauri) {
              showToast(`预览模式：已创建在线音视频任务 ${payload.url}`);
              return;
            }
            const task = await api.addMediaTask(payload);
            setSelectedTaskId(task.id);
            await refreshAll();
            showToast(`已创建在线音视频下载: ${task.name}`);
          }}
          onSubmitMagnet={async (payload) => {
            if (!inTauri) {
              showToast("预览模式：已创建磁力任务");
              return;
            }
            const task = await api.addMagnetTask(payload);
            setSelectedTaskId(task.id);
            await refreshAll();
            showToast(`正在解析磁力元数据: ${task.name}`);
          }}
          onSubmitTorrentFile={async (payload) => {
            const task = await api.addTorrentFile(payload);
            setSelectedTaskId(task.id);
            await refreshAll();
            showToast(`已导入种子: ${task.name}`);
          }}
          onSubmitTelegram={async (payload) => {
            if (!inTauri) {
              showToast("预览模式：已解析并创建 Telegram 多线程下载任务");
              return;
            }
            const created = await api.addTelegramTasks(payload);
            if (created[0]) setSelectedTaskId(created[0].id);
            await refreshAll();
            showToast(`已创建 ${created.length} 个 Telegram 多线程下载任务`);
          }}
        />
      )}

      {showTelegramModal && (
        <TelegramModal
          settings={settings}
          status={tgStatus}
          onSaveSettings={handleUpdateSettings}
          onStatusUpdated={setTgStatus}
          onOpenExplorer={() => {
            setShowTelegramModal(false);
            setShowTelegramExplorer(true);
          }}
          onClose={() => setShowTelegramModal(false)}
        />
      )}

      {showTelegramExplorer && (
        <TelegramExplorerModal
          settings={settings}
          status={tgStatus}
          onSaveSettings={handleUpdateSettings}
          onOpenAccountSettings={() => {
            setShowTelegramExplorer(false);
            setShowTelegramModal(true);
          }}
          onTasksCreated={async (_count, firstTaskId) => {
            if (firstTaskId) setSelectedTaskId(firstTaskId);
            await refreshAll();
          }}
          onNotify={showToast}
          onClose={() => setShowTelegramExplorer(false)}
        />
      )}

      {fileSelectTask && fileSelectTask.kind === "media" && (
        <MediaFormatSelectionModal
          task={fileSelectTask}
          hasFfmpeg={mediaToolchain.ffmpegFound}
          onClose={() => setFileSelectTask(null)}
          onConfirm={async (formatSelector, audioOnly, customName) => {
            if (!inTauri) return;
            await api.confirmMediaFormat({
              taskId: fileSelectTask.id,
              formatSelector,
              audioOnly,
              customName,
            });
            await refreshAll();
            showToast(`已开始下载音视频: ${customName || fileSelectTask.name}`);
          }}
        />
      )}

      {fileSelectTask && fileSelectTask.kind !== "media" && (
        <BtFileSelectionModal
          task={fileSelectTask}
          onClose={() => setFileSelectTask(null)}
          onConfirm={async (indices, seq) => {
            if (!inTauri) return;
            await api.confirmBtFiles({
              taskId: fileSelectTask.id,
              selectedIndices: indices,
              sequential: seq,
            });
            await refreshAll();
            showToast(`已开始下载 ${indices.length} 个选中文件`);
          }}
        />
      )}

      {refreshTask && (
        <RefreshLinkModal
          task={refreshTask}
          onClose={() => setRefreshTask(null)}
          onSubmit={async (newUrl, headers) => {
            if (!inTauri) return;
            await api.refreshTaskLink({
              taskId: refreshTask.id,
              newUrl,
              headers,
            });
            await refreshAll();
            showToast("已刷新链接并继续断点续传");
          }}
        />
      )}

      {showSettings && (
        <SettingsModal
          settings={settings}
          onClose={() => setShowSettings(false)}
          onSave={handleUpdateSettings}
          onDownloadUpdateAsset={async (url, filename, autoInstall) => {
            if (!inTauri) {
              showToast(
                `预览模式：将${autoInstall ? "下载并自动安装" : "高速下载"}安装包 ${filename}`
              );
              return;
            }
            const task = await api.addHttpTask({ url, filename });
            setSelectedTaskId(task.id);
            if (autoInstall) {
              setPendingInstallTaskId(task.id);
            }
            await refreshAll();
            setShowSettings(false);
            showToast(
              autoInstall
                ? `正在高速下载新版安装包，完成后将自动启动安装: ${task.name}`
                : `已开始高速下载新版安装包: ${task.name}`
            );
          }}
        />
      )}

      {/* 底部 Toast 通知 */}
      {toast && (
        <div className="fixed bottom-5 right-5 z-50 max-w-[440px] px-4 py-2.5 rounded-xl bg-[#182338] border border-blue-500/40 text-[12.5px] text-[#e6edf3] shadow-xl">
          {toast}
        </div>
      )}
    </div>
  );
}

export default App;
