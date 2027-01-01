import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { save as saveDialog, open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  Bookmark,
  Check,
  ChevronLeft,
  ChevronRight,
  Copy,
  Download,
  Eye,
  FileArchive,
  FileDown,
  FileText,
  FileUp,
  Film,
  Filter,
  FolderOpen,
  Forward,
  GitBranch,
  Image as ImageIcon,
  ListChecks,
  Loader2,
  Lock,
  Mic,
  Music,
  Play,
  RefreshCw,
  Search,
  Send,
  Settings,
  Tag,
  User,
  Users,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { api, isTauriRuntime } from "../api/tauri";
import type {
  AppSettings,
  TelegramDialogItem,
  TelegramForwardJob,
  TelegramForwardResult,
  TelegramMediaPreview,
  TelegramScannedMedia,
  TelegramScanResult,
  TelegramStatus,
  TelegramUploadJob,
} from "../types/download";
import { formatBytes } from "../utils/format";
import {
  ForwardJobsPanel,
  RouteRulesPanel,
  UploadPanel,
} from "./TelegramPhase3Panels";

interface TelegramExplorerModalProps {
  settings: AppSettings;
  status: TelegramStatus;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onOpenAccountSettings: () => void;
  onTasksCreated: (count: number, firstTaskId?: string) => void;
  onNotify: (msg: string) => void;
  onClose: () => void;
}

type WorkspaceTab = "scan" | "forward_jobs" | "upload" | "rules";

const MEDIA_TYPE_OPTIONS: { id: string; label: string }[] = [
  { id: "video", label: "视频" },
  { id: "photo", label: "图片" },
  { id: "document", label: "文档/压缩包" },
  { id: "audio", label: "音频" },
  { id: "voice", label: "语音" },
];

function formatUnixDate(ts: number): string {
  if (!ts) return "--";
  const d = new Date(ts * 1000);
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  return `${y}-${m}-${day} ${hh}:${mm}`;
}

function formatMediaDuration(seconds?: number | null): string | null {
  if (typeof seconds !== "number" || !Number.isFinite(seconds) || seconds <= 0) {
    return null;
  }
  const total = Math.round(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) {
    return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  }
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

function renderDialogIcon(kind: TelegramDialogItem["dialogKind"]) {
  switch (kind) {
    case "saved":
      return <Bookmark className="w-4 h-4 text-amber-400 shrink-0" />;
    case "channel":
      return <Send className="w-4 h-4 text-sky-400 shrink-0" />;
    case "supergroup":
    case "group":
      return <Users className="w-4 h-4 text-indigo-400 shrink-0" />;
    default:
      return <User className="w-4 h-4 text-emerald-400 shrink-0" />;
  }
}

function renderMediaIcon(mediaType: TelegramScannedMedia["mediaType"]) {
  switch (mediaType) {
    case "video":
      return <Film className="w-3.5 h-3.5 text-sky-400 shrink-0" />;
    case "photo":
      return <ImageIcon className="w-3.5 h-3.5 text-emerald-400 shrink-0" />;
    case "audio":
      return <Music className="w-3.5 h-3.5 text-purple-400 shrink-0" />;
    case "voice":
      return <Mic className="w-3.5 h-3.5 text-amber-400 shrink-0" />;
    default:
      return <FileArchive className="w-3.5 h-3.5 text-blue-400 shrink-0" />;
  }
}

export const TelegramExplorerModal: React.FC<TelegramExplorerModalProps> = ({
  settings,
  status,
  onSaveSettings,
  onOpenAccountSettings,
  onTasksCreated,
  onNotify,
  onClose,
}) => {
  const inTauri = isTauriRuntime();
  const [activeTab, setActiveTab] = useState<WorkspaceTab>("scan");

  // 左侧对话列表状态
  const [dialogs, setDialogs] = useState<TelegramDialogItem[]>([]);
  const [loadingDialogs, setLoadingDialogs] = useState(false);
  const [dialogSearch, setDialogSearch] = useState("");
  const [dialogTab, setDialogTab] = useState<"all" | "channel" | "group" | "user">("all");
  const [selectedDialog, setSelectedDialog] = useState<TelegramDialogItem | null>(null);
  const [manualChatInput, setManualChatInput] = useState("");

  // 右侧扫描与过滤条件
  const [selectedTypes, setSelectedTypes] = useState<Set<string>>(new Set());
  const [keyword, setKeyword] = useState("");
  const [extInput, setExtInput] = useState("");
  const [minSizeMb, setMinSizeMb] = useState("");
  const [maxSizeMb, setMaxSizeMb] = useState("");
  const [dateFrom, setDateFrom] = useState("");
  const [dateTo, setDateTo] = useState("");

  // 扫描结果与勾选状态
  const [scanResult, setScanResult] = useState<TelegramScanResult | null>(null);
  const [items, setItems] = useState<TelegramScannedMedia[]>([]);
  const [checkedUrls, setCheckedUrls] = useState<Set<string>>(new Set());
  const [scanning, setScanning] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);

  // 下载与导出设置（支持阶段 3 文件名模板）
  const [saveDir, setSaveDir] = useState(settings.downloadDir);
  const [filenameTemplate, setFilenameTemplate] = useState(
    settings.tgFilenameTemplate || "{name}"
  );
  const [exportFormat, setExportFormat] = useState<"tdl_json" | "json" | "links">("tdl_json");
  const [enqueueing, setEnqueueing] = useState(false);
  const [exporting, setExporting] = useState(false);

  // 转发工具面板状态（支持阶段 3 断点转发任务 + 规则路由）
  const [showForwardPanel, setShowForwardPanel] = useState(false);
  const [forwardTarget, setForwardTarget] = useState("me");
  const [forwardCustomTarget, setForwardCustomTarget] = useState("");
  const [forwardMode, setForwardMode] = useState<"auto" | "direct" | "clone" | "reupload">("auto");
  const [dropAuthor, setDropAuthor] = useState(false);
  const [dropCaption, setDropCaption] = useState(false);
  const [useRouteRules, setUseRouteRules] = useState(false);
  const [forwarding, setForwarding] = useState(false);
  const [forwardReport, setForwardReport] = useState<TelegramForwardResult | null>(null);

  // 阶段 3：断点转发任务队列、大文件并发上传队列
  const [forwardJobs, setForwardJobs] = useState<TelegramForwardJob[]>([]);
  const [uploadJobs, setUploadJobs] = useState<TelegramUploadJob[]>([]);
  const [uploadTargetPeer, setUploadTargetPeer] = useState("me");

  const [error, setError] = useState<string | null>(null);

  // 文件预览灯箱状态与前端缓存
  const [previewItem, setPreviewItem] = useState<TelegramScannedMedia | null>(null);
  const [previewData, setPreviewData] = useState<TelegramMediaPreview | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [previewZoomed, setPreviewZoomed] = useState(false);
  const [previewCopied, setPreviewCopied] = useState(false);
  const previewCacheRef = useRef<Map<string, TelegramMediaPreview>>(new Map());
  const previewReqIdRef = useRef(0);

  const previewIndex = useMemo(() => {
    if (!previewItem) return -1;
    return items.findIndex((i) => i.canonicalUrl === previewItem.canonicalUrl);
  }, [items, previewItem]);

  const closePreview = useCallback(() => {
    previewReqIdRef.current += 1;
    setPreviewItem(null);
    setPreviewData(null);
    setPreviewLoading(false);
    setPreviewError(null);
    setPreviewZoomed(false);
    setPreviewCopied(false);
  }, []);

  const openPreview = useCallback(
    async (item: TelegramScannedMedia) => {
      const reqId = ++previewReqIdRef.current;
      const cacheKey = `${item.peerId}:${item.msgId}`;
      setPreviewItem(item);
      setPreviewZoomed(false);
      setPreviewCopied(false);
      setPreviewError(null);

      const cached = previewCacheRef.current.get(cacheKey);
      if (cached) {
        setPreviewData(cached);
        setPreviewLoading(false);
        return;
      }

      setPreviewData(null);
      if (!inTauri) {
        setPreviewLoading(false);
        setPreviewError("浏览器预览模式无法拉取 Telegram 文件内容，请在桌面端使用");
        return;
      }

      setPreviewLoading(true);
      try {
        const res = await api.tgFetchMediaPreview(item.peerId, item.msgId);
        if (previewReqIdRef.current !== reqId) return;
        if (previewCacheRef.current.size >= 40) {
          const oldest = previewCacheRef.current.keys().next().value;
          if (oldest) previewCacheRef.current.delete(oldest);
        }
        previewCacheRef.current.set(cacheKey, res);
        setPreviewData(res);
      } catch (e) {
        if (previewReqIdRef.current !== reqId) return;
        setPreviewError(String(e));
      } finally {
        if (previewReqIdRef.current === reqId) {
          setPreviewLoading(false);
        }
      }
    },
    [inTauri]
  );

  const stepPreview = useCallback(
    (delta: number) => {
      if (previewIndex < 0 || items.length === 0) return;
      const nextIdx = previewIndex + delta;
      if (nextIdx >= 0 && nextIdx < items.length) {
        openPreview(items[nextIdx]);
      }
    },
    [items, previewIndex, openPreview]
  );

  useEffect(() => {
    if (!previewItem) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        closePreview();
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        stepPreview(-1);
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        stepPreview(1);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [previewItem, closePreview, stepPreview]);

  const enabledRulesCount = useMemo(
    () => (settings.tgRouteRules || []).filter((r) => r.enabled).length,
    [settings.tgRouteRules]
  );

  const activeForwardCount = useMemo(
    () => forwardJobs.filter((j) => j.status === "running" || j.status === "queued").length,
    [forwardJobs]
  );

  const activeUploadCount = useMemo(
    () => uploadJobs.filter((j) => j.status === "uploading" || j.status === "queued").length,
    [uploadJobs]
  );

  const refreshPhase3Jobs = useCallback(async () => {
    if (!inTauri || !status.authorized) return;
    try {
      const [fJobs, uJobs] = await Promise.all([
        api.tgListForwardJobs(),
        api.tgListUploadJobs(),
      ]);
      setForwardJobs(fJobs);
      setUploadJobs(uJobs);
    } catch {
      // 忽略单次轮询抖动
    }
  }, [inTauri, status.authorized]);

  const loadDialogs = async () => {
    if (!inTauri || !status.authorized) return;
    setLoadingDialogs(true);
    setError(null);
    try {
      const list = await api.tgListDialogs(250);
      setDialogs(list);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoadingDialogs(false);
    }
  };

  useEffect(() => {
    setFilenameTemplate(settings.tgFilenameTemplate || "{name}");
  }, [settings.tgFilenameTemplate]);

  useEffect(() => {
    if (status.authorized && inTauri) {
      loadDialogs();
      refreshPhase3Jobs();
      const timer = window.setInterval(refreshPhase3Jobs, 1500);
      return () => window.clearInterval(timer);
    }
  }, [status.authorized, inTauri, refreshPhase3Jobs]);

  const filteredDialogs = useMemo(() => {
    const q = dialogSearch.trim().toLowerCase();
    return dialogs.filter((d) => {
      if (dialogTab === "channel" && d.dialogKind !== "channel") return false;
      if (
        dialogTab === "group" &&
        d.dialogKind !== "group" &&
        d.dialogKind !== "supergroup"
      ) {
        return false;
      }
      if (
        dialogTab === "user" &&
        d.dialogKind !== "user" &&
        d.dialogKind !== "bot" &&
        d.dialogKind !== "saved"
      ) {
        return false;
      }
      if (q) {
        const hay = `${d.title} ${d.username || ""} ${d.peerId}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [dialogs, dialogSearch, dialogTab]);

  const buildFilterPayload = (
    overridePeerId?: number | null,
    overrideChatInput?: string | null,
    offsetId?: number | null
  ) => {
    const exts = extInput
      .split(/[,，\s]+/)
      .map((s) => s.trim().replace(/^\./, ""))
      .filter(Boolean);
    const minBytes = minSizeMb.trim()
      ? Math.max(0, Math.round(Number(minSizeMb) * 1024 * 1024))
      : null;
    const maxBytes = maxSizeMb.trim()
      ? Math.max(0, Math.round(Number(maxSizeMb) * 1024 * 1024))
      : null;
    const df = dateFrom ? Math.floor(new Date(`${dateFrom}T00:00:00`).getTime() / 1000) : null;
    const dt = dateTo ? Math.floor(new Date(`${dateTo}T23:59:59`).getTime() / 1000) : null;

    return {
      peerId: overridePeerId ?? selectedDialog?.peerId ?? null,
      chatInput:
        overrideChatInput !== undefined
          ? overrideChatInput
          : selectedDialog
          ? null
          : manualChatInput.trim() || null,
      mediaTypes: Array.from(selectedTypes),
      keyword: keyword.trim() || null,
      extensions: exts,
      minSizeBytes: Number.isFinite(minBytes as number) ? minBytes : null,
      maxSizeBytes: Number.isFinite(maxBytes as number) ? maxBytes : null,
      dateFrom: Number.isFinite(df as number) ? df : null,
      dateTo: Number.isFinite(dt as number) ? dt : null,
      limit: 60,
      offsetId: offsetId ?? null,
    };
  };

  const runScan = async (
    opts?: {
      peerId?: number | null;
      chatInput?: string | null;
      append?: boolean;
      offsetId?: number | null;
    }
  ) => {
    if (!inTauri) {
      setError("浏览器预览模式无法直连 MTProto，请在桌面端使用");
      return;
    }
    const append = Boolean(opts?.append);
    if (append) setLoadingMore(true);
    else setScanning(true);
    setError(null);
    setForwardReport(null);

    try {
      const payload = buildFilterPayload(opts?.peerId, opts?.chatInput, opts?.offsetId);
      const res = await api.tgScanChatMedia(payload);
      setScanResult(res);
      if (append) {
        setItems((prev) => {
          const seen = new Set(prev.map((i) => i.canonicalUrl));
          const merged = [...prev];
          for (const it of res.items) {
            if (!seen.has(it.canonicalUrl)) {
              seen.add(it.canonicalUrl);
              merged.push(it);
            }
          }
          return merged;
        });
      } else {
        setItems(res.items);
        setCheckedUrls(new Set());
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setScanning(false);
      setLoadingMore(false);
    }
  };

  const handleSelectDialog = (d: TelegramDialogItem) => {
    setSelectedDialog(d);
    setManualChatInput("");
    if (activeTab === "upload") {
      setUploadTargetPeer(d.dialogKind === "saved" ? "me" : String(d.peerId));
      return;
    }
    if (activeTab !== "scan") {
      setActiveTab("scan");
    }
    runScan({ peerId: d.peerId, chatInput: null, append: false, offsetId: null });
  };

  const handleManualScan = () => {
    if (!manualChatInput.trim()) return;
    setSelectedDialog(null);
    setActiveTab("scan");
    runScan({ peerId: null, chatInput: manualChatInput.trim(), append: false, offsetId: null });
  };

  const toggleMediaType = (t: string) => {
    setSelectedTypes((prev) => {
      const next = new Set(prev);
      if (next.has(t)) next.delete(t);
      else next.add(t);
      return next;
    });
  };

  const toggleItemCheck = (url: string) => {
    setCheckedUrls((prev) => {
      const next = new Set(prev);
      if (next.has(url)) next.delete(url);
      else next.add(url);
      return next;
    });
  };

  const allChecked = items.length > 0 && items.every((i) => checkedUrls.has(i.canonicalUrl));
  const toggleCheckAll = () => {
    if (allChecked) setCheckedUrls(new Set());
    else setCheckedUrls(new Set(items.map((i) => i.canonicalUrl)));
  };

  const selectedItems = useMemo(
    () => items.filter((i) => checkedUrls.has(i.canonicalUrl)),
    [items, checkedUrls]
  );

  const selectedTotalBytes = useMemo(
    () => selectedItems.reduce((acc, i) => acc + i.size, 0),
    [selectedItems]
  );

  const handlePickSaveDir = async () => {
    if (!inTauri) return;
    const dir = await openDialog({
      directory: true,
      multiple: false,
      defaultPath: saveDir || undefined,
    });
    if (typeof dir === "string") setSaveDir(dir);
  };

  const handleBatchDownload = async (subset?: TelegramScannedMedia[]) => {
    const targetItems = subset ?? (selectedItems.length > 0 ? selectedItems : items);
    if (targetItems.length === 0) return;
    setEnqueueing(true);
    setError(null);
    try {
      const peerLabel =
        scanResult?.peerUsername || scanResult?.peerTitle || undefined;
      const created = await api.tgEnqueueScannedItems({
        items: targetItems,
        saveDir: saveDir.trim() || undefined,
        threads: settings.tgThreads || 4,
        peerLabel,
        filenameTemplate: filenameTemplate.trim() || undefined,
      });
      onTasksCreated(created.length, created[0]?.id);
      onNotify(
        `已批量加入 ${created.length} 个 Telegram 多线程下载任务（模板: ${
          filenameTemplate.trim() || "{name}"
        }）`
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setEnqueueing(false);
    }
  };

  const handleExport = async () => {
    const targetItems = selectedItems.length > 0 ? selectedItems : items;
    if (targetItems.length === 0 || !scanResult) return;
    setExporting(true);
    setError(null);
    try {
      const isTxt = exportFormat === "links";
      let destPath: string | undefined;
      if (inTauri) {
        const picked = await saveDialog({
          defaultPath: `${saveDir || settings.downloadDir}/tg_export_${Math.abs(
            scanResult.peerId
          )}.${isTxt ? "txt" : "json"}`,
          filters: isTxt
            ? [{ name: "链接清单文本", extensions: ["txt"] }]
            : [{ name: "JSON 数据文件", extensions: ["json"] }],
        });
        if (!picked) {
          setExporting(false);
          return;
        }
        destPath = picked;
      }
      const res = await api.tgExportScannedMedia({
        items: targetItems,
        peerId: scanResult.peerId,
        format: exportFormat,
        destPath,
      });
      onNotify(`已导出 ${res.count} 条媒体清单至: ${res.filePath}`);
    } catch (e) {
      setError(String(e));
    } finally {
      setExporting(false);
    }
  };

  const resolveForwardTargetTitle = (peer: string): string => {
    if (peer === "me") return "收藏夹 (Saved Messages)";
    const d = dialogs.find((x) => String(x.peerId) === peer);
    return d ? d.title : peer;
  };

  const handleCreateForwardJob = async () => {
    if (!scanResult) return;
    const targetItems = selectedItems.length > 0 ? selectedItems : [];
    if (targetItems.length === 0) {
      setError("请先在右侧列表中勾选需要转发的消息");
      return;
    }
    const target =
      forwardTarget === "__custom__" ? forwardCustomTarget.trim() : forwardTarget;
    if (!target) {
      setError("请选择目标对话或输入目标 @username / 频道 ID");
      return;
    }

    setForwarding(true);
    setError(null);
    setForwardReport(null);
    try {
      await api.tgCreateForwardJob({
        sourcePeerId: scanResult.peerId,
        sourceTitle: scanResult.peerTitle,
        messageIds: targetItems.map((i) => i.msgId),
        targetPeer: target,
        targetTitle: resolveForwardTargetTitle(target),
        mode: forwardMode,
        dropAuthor: dropAuthor || forwardMode === "clone",
        dropCaption,
        useRouteRules,
      });
      setShowForwardPanel(false);
      await refreshPhase3Jobs();
      setActiveTab("forward_jobs");
      onNotify(
        `已创建断点转发任务（共 ${targetItems.length} 条，支持暂停/重启续传${
          useRouteRules ? " · 已启用规则路由" : ""
        }）`
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setForwarding(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 bg-black/70 backdrop-blur-xs flex items-center justify-center p-4"
      onClick={onClose}
    >
      <div
        className="w-full max-w-[1160px] h-[87vh] flex flex-col rounded-2xl bg-[#111723] border border-[#27344d] shadow-2xl overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        {/* 顶栏 */}
        <div className="flex items-center justify-between px-5 py-3 border-b border-[#1f293d] bg-[#141c2b] shrink-0">
          <div className="flex items-center gap-2.5">
            <Send className="w-4 h-4 text-sky-400" />
            <h2 className="text-[14.5px] font-semibold text-[#eef3fb]">
              Telegram 极速工作台 · 频道下载 / 断点转发 / 大文件上传 / 规则路由
            </h2>
            {status.authorized && (
              <span className="text-[11px] px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-300 border border-emerald-500/30">
                {status.displayName || status.username || "已登录"} · DC{status.homeDc} · 池{" "}
                {status.poolSize}
              </span>
            )}
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onOpenAccountSettings}
              className="px-2.5 py-1.5 rounded-lg bg-[#1a2438] hover:bg-[#23314c] border border-[#2c3c5a] text-[12px] text-[#cfe0fb] inline-flex items-center gap-1.5 cursor-pointer"
            >
              <Settings className="w-3.5 h-3.5 text-sky-400" />
              账号与代理
            </button>
            <button
              type="button"
              onClick={onClose}
              className="p-1.5 rounded-lg text-[#7f8fa9] hover:text-white hover:bg-[#1e283b] cursor-pointer"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>

        {!status.authorized ? (
          <div className="flex-1 flex flex-col items-center justify-center gap-3 p-8 text-center">
            <Send className="w-10 h-10 text-sky-400/80" />
            <div className="text-[15px] font-semibold text-[#e6edf3]">
              尚未登录 Telegram 账号
            </div>
            <div className="text-[12.5px] text-[#8d9cb5] max-w-[420px]">
              登录后即可浏览全部已加入的公开/私有/受限频道、按文件类型/大小/扩展名/日期精准筛选媒体，并支持批量高速下载、导出清单或跨频道转发。
            </div>
            <button
              type="button"
              onClick={onOpenAccountSettings}
              className="mt-2 px-4 py-2 rounded-lg bg-sky-600 hover:bg-sky-500 text-white text-[13px] font-medium cursor-pointer"
            >
              前往配置代理并扫码登录
            </button>
          </div>
        ) : (
          <div className="flex-1 min-h-0 flex overflow-hidden">
            {/* 左栏：对话列表 */}
            <aside className="w-[290px] shrink-0 border-r border-[#1f293d] bg-[#101622] flex flex-col">
              <div className="p-3 border-b border-[#1c2638] space-y-2">
                <div className="flex items-center gap-1.5">
                  <div className="relative flex-1">
                    <Search className="w-3.5 h-3.5 text-[#6d7c96] absolute left-2.5 top-1/2 -translate-y-1/2" />
                    <input
                      type="text"
                      value={dialogSearch}
                      onChange={(e) => setDialogSearch(e.target.value)}
                      placeholder="搜索频道 / 群组 / 用户名..."
                      className="w-full h-8 pl-8 pr-2.5 rounded-lg bg-[#151d2d] border border-[#243047] text-[12px] text-[#e6edf3] placeholder-[#6d7c96] focus:outline-none focus:border-sky-500"
                    />
                  </div>
                  <button
                    type="button"
                    onClick={loadDialogs}
                    disabled={loadingDialogs}
                    title="刷新对话列表"
                    className="h-8 w-8 rounded-lg bg-[#172033] hover:bg-[#1f2c46] border border-[#273552] flex items-center justify-center text-[#9fb2cf] cursor-pointer"
                  >
                    <RefreshCw className={`w-3.5 h-3.5 ${loadingDialogs ? "animate-spin" : ""}`} />
                  </button>
                </div>

                {/* 分类筛选 */}
                <div className="grid grid-cols-4 gap-1 text-[11px]">
                  {(
                    [
                      ["all", "全部"],
                      ["channel", "频道"],
                      ["group", "群组"],
                      ["user", "私聊"],
                    ] as const
                  ).map(([id, label]) => (
                    <button
                      key={id}
                      type="button"
                      onClick={() => setDialogTab(id)}
                      className={`py-1 rounded-md font-medium cursor-pointer transition-colors ${
                        dialogTab === id
                          ? "bg-sky-500/20 text-sky-300 border border-sky-500/40"
                          : "bg-[#151d2c] text-[#8392ac] border border-transparent hover:text-white"
                      }`}
                    >
                      {label}
                    </button>
                  ))}
                </div>

                {/* 手动输入任意公开频道 @username 或链接 */}
                <div className="flex gap-1.5 pt-0.5">
                  <input
                    type="text"
                    value={manualChatInput}
                    onChange={(e) => setManualChatInput(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") handleManualScan();
                    }}
                    placeholder="直接输入 @频道 或 t.me/c/..."
                    className="flex-1 h-7 px-2 rounded-md bg-[#0d121c] border border-[#233049] text-[11.5px] text-[#dce5f4] placeholder-[#5e6e8a] focus:outline-none focus:border-sky-500"
                  />
                  <button
                    type="button"
                    onClick={handleManualScan}
                    disabled={scanning || !manualChatInput.trim()}
                    className="px-2.5 h-7 rounded-md bg-sky-600/80 hover:bg-sky-500 disabled:opacity-45 text-white text-[11.5px] font-medium cursor-pointer shrink-0"
                  >
                    定位
                  </button>
                </div>
              </div>

              <div className="flex-1 overflow-y-auto divide-y divide-[#182132]">
                {loadingDialogs && dialogs.length === 0 ? (
                  <div className="p-6 flex items-center justify-center gap-2 text-[12px] text-[#7c8ba4]">
                    <Loader2 className="w-4 h-4 animate-spin text-sky-400" />
                    正在拉取对话列表...
                  </div>
                ) : filteredDialogs.length === 0 ? (
                  <div className="p-6 text-center text-[12px] text-[#6d7c96]">
                    未找到匹配的对话
                  </div>
                ) : (
                  filteredDialogs.map((d) => {
                    const active = selectedDialog?.peerId === d.peerId;
                    return (
                      <button
                        key={d.peerId}
                        type="button"
                        onClick={() => handleSelectDialog(d)}
                        className={`w-full text-left px-3 py-2.5 flex items-start gap-2.5 transition-colors cursor-pointer ${
                          active
                            ? "bg-[#1a263d] shadow-[inset_2px_0_0_#38bdf8]"
                            : "hover:bg-[#151e2e]"
                        }`}
                      >
                        <div className="mt-0.5">{renderDialogIcon(d.dialogKind)}</div>
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center justify-between gap-1.5">
                            <span className="text-[12.5px] font-medium text-[#e6edf3] truncate">
                              {d.title}
                            </span>
                            {d.restricted && (
                              <span
                                title="禁止保存/转发的受限频道"
                                className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-amber-500/15 text-amber-300 text-[10px] shrink-0"
                              >
                                <Lock className="w-2.5 h-2.5" />
                                受限
                              </span>
                            )}
                          </div>
                          <div className="flex items-center justify-between text-[11px] text-[#7585a0] mt-0.5">
                            <span className="truncate">
                              {d.username ? `@${d.username}` : `ID: ${d.peerId}`}
                            </span>
                            {d.unreadCount > 0 && (
                              <span className="px-1.5 rounded-full bg-sky-500/20 text-sky-300 text-[10px] tabular-nums">
                                {d.unreadCount}
                              </span>
                            )}
                          </div>
                        </div>
                      </button>
                    );
                  })
                )}
              </div>
            </aside>

            {/* 右栏：阶段 3 多工作区（频道扫描 / 断点转发任务 / 大文件并发上传 / 规则路由） */}
            <div className="flex-1 min-w-0 flex flex-col bg-[#121825]">
              {/* 顶部功能标签栏 */}
              <div className="px-3.5 pt-2.5 pb-0 border-b border-[#1f293d] bg-[#131a29] flex items-center gap-1.5 shrink-0">
                <button
                  type="button"
                  onClick={() => setActiveTab("scan")}
                  className={`px-3 py-2 text-[12.5px] font-medium rounded-t-lg border-b-2 inline-flex items-center gap-1.5 cursor-pointer transition-colors ${
                    activeTab === "scan"
                      ? "border-sky-400 text-sky-300 bg-[#172235]"
                      : "border-transparent text-[#8d9cb5] hover:text-white"
                  }`}
                >
                  <Search className="w-3.5 h-3.5" />
                  频道扫描与下载
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setActiveTab("forward_jobs");
                    refreshPhase3Jobs();
                  }}
                  className={`px-3 py-2 text-[12.5px] font-medium rounded-t-lg border-b-2 inline-flex items-center gap-1.5 cursor-pointer transition-colors ${
                    activeTab === "forward_jobs"
                      ? "border-sky-400 text-sky-300 bg-[#172235]"
                      : "border-transparent text-[#8d9cb5] hover:text-white"
                  }`}
                >
                  <ListChecks className="w-3.5 h-3.5" />
                  断点转发任务
                  {forwardJobs.length > 0 && (
                    <span
                      className={`px-1.5 py-0.2 rounded-full text-[10.5px] tabular-nums ${
                        activeForwardCount > 0
                          ? "bg-sky-500/25 text-sky-200"
                          : "bg-[#1f2a40] text-[#9fb0cc]"
                      }`}
                    >
                      {activeForwardCount > 0 ? activeForwardCount : forwardJobs.length}
                    </span>
                  )}
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setActiveTab("upload");
                    refreshPhase3Jobs();
                  }}
                  className={`px-3 py-2 text-[12.5px] font-medium rounded-t-lg border-b-2 inline-flex items-center gap-1.5 cursor-pointer transition-colors ${
                    activeTab === "upload"
                      ? "border-sky-400 text-sky-300 bg-[#172235]"
                      : "border-transparent text-[#8d9cb5] hover:text-white"
                  }`}
                >
                  <FileUp className="w-3.5 h-3.5" />
                  大文件并发上传
                  {uploadJobs.length > 0 && (
                    <span
                      className={`px-1.5 py-0.2 rounded-full text-[10.5px] tabular-nums ${
                        activeUploadCount > 0
                          ? "bg-emerald-500/25 text-emerald-200"
                          : "bg-[#1f2a40] text-[#9fb0cc]"
                      }`}
                    >
                      {activeUploadCount > 0 ? activeUploadCount : uploadJobs.length}
                    </span>
                  )}
                </button>
                <button
                  type="button"
                  onClick={() => setActiveTab("rules")}
                  className={`px-3 py-2 text-[12.5px] font-medium rounded-t-lg border-b-2 inline-flex items-center gap-1.5 cursor-pointer transition-colors ${
                    activeTab === "rules"
                      ? "border-purple-400 text-purple-300 bg-[#172235]"
                      : "border-transparent text-[#8d9cb5] hover:text-white"
                  }`}
                >
                  <GitBranch className="w-3.5 h-3.5" />
                  规则路由
                  {enabledRulesCount > 0 && (
                    <span className="px-1.5 py-0.2 rounded-full text-[10.5px] bg-purple-500/25 text-purple-200 tabular-nums">
                      {enabledRulesCount}
                    </span>
                  )}
                </button>
              </div>

              {activeTab === "forward_jobs" && (
                <ForwardJobsPanel
                  jobs={forwardJobs}
                  onRefresh={refreshPhase3Jobs}
                  onNotify={onNotify}
                />
              )}

              {activeTab === "upload" && (
                <UploadPanel
                  dialogs={dialogs}
                  jobs={uploadJobs}
                  defaultThreads={settings.tgThreads || 4}
                  selectedTargetPeer={uploadTargetPeer}
                  onChangeTargetPeer={setUploadTargetPeer}
                  onRefresh={refreshPhase3Jobs}
                  onNotify={onNotify}
                />
              )}

              {activeTab === "rules" && (
                <RouteRulesPanel
                  dialogs={dialogs}
                  rules={settings.tgRouteRules || []}
                  onSaveRules={async (nextRules) => {
                    await onSaveSettings({
                      ...settings,
                      tgRouteRules: nextRules,
                    });
                  }}
                  onNotify={onNotify}
                />
              )}

              {activeTab === "scan" && (
                <>
              {/* 多维过滤器 */}
              <div className="p-3 border-b border-[#1f293d] bg-[#141b2a] space-y-2.5 shrink-0">
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="inline-flex items-center gap-1 text-[11.5px] text-[#8fa1be] mr-1">
                    <Filter className="w-3.5 h-3.5 text-sky-400" />
                    类型:
                  </span>
                  {MEDIA_TYPE_OPTIONS.map((opt) => {
                    const active = selectedTypes.has(opt.id);
                    return (
                      <button
                        key={opt.id}
                        type="button"
                        onClick={() => toggleMediaType(opt.id)}
                        className={`px-2 py-0.5 rounded-md text-[11.5px] border transition-colors cursor-pointer ${
                          active
                            ? "bg-sky-500/20 border-sky-500 text-sky-200 font-medium"
                            : "bg-[#101622] border-[#25324a] text-[#8d9cb5] hover:text-white"
                        }`}
                      >
                        {opt.label}
                      </button>
                    );
                  })}

                  <div className="flex-1" />

                  <button
                    type="button"
                    onClick={() => {
                      setSelectedTypes(new Set());
                      setKeyword("");
                      setExtInput("");
                      setMinSizeMb("");
                      setMaxSizeMb("");
                      setDateFrom("");
                      setDateTo("");
                    }}
                    className="text-[11.5px] text-[#8392ac] hover:text-white px-2 py-0.5 cursor-pointer"
                  >
                    重置过滤
                  </button>
                  <button
                    type="button"
                    disabled={scanning || (!selectedDialog && !manualChatInput.trim())}
                    onClick={() => runScan({ append: false, offsetId: null })}
                    className="px-3 py-1 rounded-lg bg-sky-600 hover:bg-sky-500 disabled:opacity-45 text-white text-[12px] font-medium inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    {scanning ? (
                      <Loader2 className="w-3.5 h-3.5 animate-spin" />
                    ) : (
                      <Search className="w-3.5 h-3.5" />
                    )}
                    {scanning ? "扫描中..." : "按条件扫描"}
                  </button>
                </div>

                <div className="grid grid-cols-5 gap-2 text-[11.5px]">
                  <input
                    type="text"
                    value={keyword}
                    onChange={(e) => setKeyword(e.target.value)}
                    placeholder="文件名/说明关键词"
                    className="h-7 px-2.5 rounded-md bg-[#0e131e] border border-[#243047] text-[#e6edf3] placeholder-[#5e6e8a] focus:outline-none focus:border-sky-500"
                  />
                  <input
                    type="text"
                    value={extInput}
                    onChange={(e) => setExtInput(e.target.value)}
                    placeholder="扩展名如 mp4,mkv,zip"
                    className="h-7 px-2.5 rounded-md bg-[#0e131e] border border-[#243047] text-[#e6edf3] placeholder-[#5e6e8a] focus:outline-none focus:border-sky-500"
                  />
                  <div className="flex items-center gap-1">
                    <input
                      type="number"
                      min={0}
                      value={minSizeMb}
                      onChange={(e) => setMinSizeMb(e.target.value)}
                      placeholder="最小 MB"
                      className="w-full h-7 px-2 rounded-md bg-[#0e131e] border border-[#243047] text-[#e6edf3] placeholder-[#5e6e8a] focus:outline-none focus:border-sky-500"
                    />
                    <span className="text-[#5e6e8a]">-</span>
                    <input
                      type="number"
                      min={0}
                      value={maxSizeMb}
                      onChange={(e) => setMaxSizeMb(e.target.value)}
                      placeholder="最大 MB"
                      className="w-full h-7 px-2 rounded-md bg-[#0e131e] border border-[#243047] text-[#e6edf3] placeholder-[#5e6e8a] focus:outline-none focus:border-sky-500"
                    />
                  </div>
                  <input
                    type="date"
                    value={dateFrom}
                    onChange={(e) => setDateFrom(e.target.value)}
                    title="起始日期"
                    className="h-7 px-2 rounded-md bg-[#0e131e] border border-[#243047] text-[#c5d0e3] focus:outline-none focus:border-sky-500"
                  />
                  <input
                    type="date"
                    value={dateTo}
                    onChange={(e) => setDateTo(e.target.value)}
                    title="截止日期"
                    className="h-7 px-2 rounded-md bg-[#0e131e] border border-[#243047] text-[#c5d0e3] focus:outline-none focus:border-sky-500"
                  />
                </div>
              </div>

              {/* 扫描摘要条 */}
              <div className="px-3.5 py-2 border-b border-[#1c2638] bg-[#131a28] flex items-center justify-between text-[12px] shrink-0">
                <div className="flex items-center gap-2 min-w-0">
                  <button
                    type="button"
                    onClick={toggleCheckAll}
                    disabled={items.length === 0}
                    className={`w-4 h-4 rounded flex items-center justify-center border cursor-pointer shrink-0 ${
                      allChecked
                        ? "bg-sky-500 border-sky-500 text-white"
                        : "border-[#3a4761] bg-[#0e131e]"
                    }`}
                  >
                    {allChecked && <Check className="w-3 h-3 stroke-[3]" />}
                  </button>
                  <span className="font-medium text-[#dce5f4] truncate">
                    {scanResult ? scanResult.peerTitle : "请从左侧选择一个频道或对话"}
                  </span>
                  {scanResult?.restricted && (
                    <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-amber-500/15 text-amber-300 border border-amber-500/30 text-[10.5px] shrink-0">
                      <Lock className="w-3 h-3" />
                      受限保护（支持直下 & 自动重传转发）
                    </span>
                  )}
                </div>
                <div className="text-[#8899b5] tabular-nums shrink-0">
                  {scanResult
                    ? `已匹配 ${items.length} 项（已扫 ${scanResult.scannedMessages} 条） · 已选 ${
                        selectedItems.length
                      } 项 (${formatBytes(selectedTotalBytes)})`
                    : ""}
                </div>
              </div>

              {error && (
                <div className="mx-3 mt-2 px-3 py-2 rounded-lg bg-rose-500/15 border border-rose-500/35 text-rose-300 text-[12px] shrink-0">
                  {error}
                </div>
              )}

              {forwardReport && (
                <div className="mx-3 mt-2 px-3 py-2 rounded-lg bg-emerald-500/15 border border-emerald-500/35 text-emerald-200 text-[12px] shrink-0 space-y-1">
                  <div>
                    转发报告：总计 {forwardReport.total} 条 · 成功 {forwardReport.succeeded} 条（直转{" "}
                    {forwardReport.directCount}，重传 {forwardReport.reuploadedCount}）· 失败{" "}
                    {forwardReport.failed} 条
                  </div>
                  {forwardReport.errors.length > 0 && (
                    <div className="text-amber-300 text-[11px]">
                      {forwardReport.errors.slice(0, 3).join("；")}
                    </div>
                  )}
                </div>
              )}

              {/* 媒体条目滚动表格 */}
              <div className="flex-1 min-h-0 overflow-y-auto divide-y divide-[#1a2334]">
                {scanning ? (
                  <div className="h-full flex items-center justify-center gap-2 text-[13px] text-[#8fa1be]">
                    <Loader2 className="w-4 h-4 animate-spin text-sky-400" />
                    正在通过 MTProto 扫描频道媒体...
                  </div>
                ) : items.length === 0 ? (
                  <div className="h-full flex flex-col items-center justify-center text-[12.5px] text-[#6d7c96] p-6 text-center">
                    {scanResult
                      ? "当前过滤条件下未扫描到媒体文件，可放宽过滤条件或点击「加载更早消息」"
                      : "点击左侧任意频道/群组/收藏夹，或在左上角输入 @频道名 立即扫描可下载媒体"}
                  </div>
                ) : (
                  <>
                    {items.map((item) => {
                      const checked = checkedUrls.has(item.canonicalUrl);
                      const durLabel = formatMediaDuration(item.duration);
                      return (
                        <div
                          key={item.canonicalUrl}
                          onClick={() => toggleItemCheck(item.canonicalUrl)}
                          className={`px-3.5 py-2 flex items-center gap-3 text-[12.5px] transition-colors cursor-pointer ${
                            checked ? "bg-[#18243a]" : "hover:bg-[#161e2e]"
                          }`}
                        >
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              toggleItemCheck(item.canonicalUrl);
                            }}
                            className={`w-4 h-4 rounded flex items-center justify-center border shrink-0 cursor-pointer ${
                              checked
                                ? "bg-sky-500 border-sky-500 text-white"
                                : "border-[#3a4761] bg-[#0e131e]"
                            }`}
                          >
                            {checked && <Check className="w-3 h-3 stroke-[3]" />}
                          </button>

                          <button
                            type="button"
                            title="点击预览此文件"
                            onClick={(e) => {
                              e.stopPropagation();
                              openPreview(item);
                            }}
                            className="group/thumb relative w-11 h-11 rounded-lg bg-[#192234] border border-[#283652] hover:border-sky-400/70 overflow-hidden flex items-center justify-center shrink-0 cursor-pointer transition-colors"
                          >
                            {item.thumbDataUrl ? (
                              <>
                                <img
                                  src={item.thumbDataUrl}
                                  alt={item.filename}
                                  loading="lazy"
                                  className="w-full h-full object-cover"
                                />
                                {item.mediaType === "video" && (
                                  <span className="absolute inset-0 flex items-center justify-center bg-black/25 group-hover/thumb:opacity-0 transition-opacity">
                                    <span className="w-5 h-5 rounded-full bg-black/65 flex items-center justify-center">
                                      <Play className="w-2.5 h-2.5 text-white fill-white ml-0.5" />
                                    </span>
                                  </span>
                                )}
                                <span className="absolute inset-0 bg-black/55 opacity-0 group-hover/thumb:opacity-100 transition-opacity flex items-center justify-center">
                                  <Eye className="w-4 h-4 text-white" />
                                </span>
                              </>
                            ) : (
                              <>
                                <span className="group-hover/thumb:opacity-0 transition-opacity">
                                  {renderMediaIcon(item.mediaType)}
                                </span>
                                <span className="absolute inset-0 opacity-0 group-hover/thumb:opacity-100 transition-opacity flex items-center justify-center bg-sky-500/15">
                                  <Eye className="w-4 h-4 text-sky-300" />
                                </span>
                              </>
                            )}
                          </button>

                          <div className="min-w-0 flex-1">
                            <div className="flex items-center gap-1.5">
                              <span
                                className="font-medium text-[#e6edf3] truncate"
                                title={item.filename}
                              >
                                {item.filename}
                              </span>
                              <span className="text-[10px] uppercase px-1.5 py-0.5 rounded bg-[#1d273c] text-[#8fa6cc] shrink-0">
                                {item.mediaType}
                              </span>
                              {item.width && item.height ? (
                                <span className="text-[10px] px-1.5 py-0.5 rounded bg-[#172133] text-[#8ca0be] tabular-nums shrink-0">
                                  {item.width}×{item.height}
                                </span>
                              ) : null}
                              {durLabel && (
                                <span className="text-[10px] px-1.5 py-0.5 rounded bg-indigo-500/15 text-indigo-300 tabular-nums shrink-0">
                                  {durLabel}
                                </span>
                              )}
                              <span className="text-[10px] px-1.5 py-0.5 rounded bg-sky-500/10 text-sky-300 shrink-0">
                                DC{item.dcId}
                              </span>
                              <span className="text-[10.5px] text-[#6d7c96] font-mono shrink-0">
                                #{item.msgId}
                              </span>
                            </div>
                            {item.caption && (
                              <div
                                className="text-[11px] text-[#7f8fa9] truncate mt-0.5"
                                title={item.caption}
                              >
                                {item.caption}
                              </div>
                            )}
                          </div>

                          <div className="text-right tabular-nums shrink-0 w-[86px]">
                            <div className="text-[#cdd8ea] font-medium">
                              {formatBytes(item.size)}
                            </div>
                            <div className="text-[10.5px] text-[#6f7f9a]">
                              {formatUnixDate(item.date).slice(0, 10)}
                            </div>
                          </div>

                          <div className="flex items-center gap-1.5 shrink-0">
                            <button
                              type="button"
                              title="预览文件内容"
                              onClick={(e) => {
                                e.stopPropagation();
                                openPreview(item);
                              }}
                              className="p-1.5 rounded-lg bg-[#19253b] hover:bg-indigo-600 text-[#9fb2cf] hover:text-white border border-[#293a59] transition-colors cursor-pointer"
                            >
                              <Eye className="w-3.5 h-3.5" />
                            </button>
                            <button
                              type="button"
                              title="立即多线程下载此文件"
                              onClick={(e) => {
                                e.stopPropagation();
                                handleBatchDownload([item]);
                              }}
                              className="p-1.5 rounded-lg bg-[#19253b] hover:bg-sky-600 text-[#9fb2cf] hover:text-white border border-[#293a59] transition-colors cursor-pointer"
                            >
                              <Download className="w-3.5 h-3.5" />
                            </button>
                          </div>
                        </div>
                      );
                    })}

                    {scanResult?.hasMore && scanResult.nextOffsetId && (
                      <div className="p-3 flex justify-center">
                        <button
                          type="button"
                          disabled={loadingMore}
                          onClick={() =>
                            runScan({
                              peerId: scanResult.peerId,
                              chatInput: null,
                              append: true,
                              offsetId: scanResult.nextOffsetId,
                            })
                          }
                          className="px-4 py-1.5 rounded-lg bg-[#172235] hover:bg-[#1f2e47] border border-[#2a3b5a] text-[12px] text-[#cfe0fb] inline-flex items-center gap-1.5 cursor-pointer"
                        >
                          {loadingMore && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
                          {loadingMore ? "加载中..." : "加载更早消息"}
                        </button>
                      </div>
                    )}
                  </>
                )}
              </div>

              {/* 可折叠：跨频道 / 收藏夹断点转发面板 */}
              {showForwardPanel && (
                <div className="px-4 py-3 border-t border-[#22304a] bg-[#151e30] space-y-2.5 text-[12px] shrink-0">
                  <div className="flex items-center justify-between">
                    <div className="flex items-center gap-2 font-medium text-[#e6edf3]">
                      <Forward className="w-4 h-4 text-sky-400" />
                      <span>
                        创建持久化断点转发任务（已选 {selectedItems.length} 条 · 支持暂停/重启续传）
                      </span>
                    </div>
                    <button
                      type="button"
                      onClick={() => setShowForwardPanel(false)}
                      className="text-[#7f8fa9] hover:text-white cursor-pointer"
                    >
                      <X className="w-3.5 h-3.5" />
                    </button>
                  </div>

                  <div className="grid grid-cols-3 gap-2.5">
                    <div>
                      <label className="block text-[11px] text-[#8fa1be] mb-1">默认目标对话</label>
                      <select
                        value={forwardTarget}
                        onChange={(e) => setForwardTarget(e.target.value)}
                        className="w-full h-8 px-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-sky-500"
                      >
                        <option value="me">收藏夹 (Saved Messages)</option>
                        {dialogs
                          .filter((d) => d.dialogKind !== "saved")
                          .map((d) => (
                            <option key={d.peerId} value={String(d.peerId)}>
                              {d.title} {d.username ? `(@${d.username})` : ""}
                            </option>
                          ))}
                        <option value="__custom__">手动输入 @username / 频道 ID...</option>
                      </select>
                    </div>

                    <div>
                      <label className="block text-[11px] text-[#8fa1be] mb-1">转发模式</label>
                      <select
                        value={forwardMode}
                        onChange={(e) =>
                          setForwardMode(
                            e.target.value as "auto" | "direct" | "clone" | "reupload"
                          )
                        }
                        className="w-full h-8 px-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-sky-500"
                      >
                        <option value="auto">智能自动（受限频道自动降级重传）</option>
                        <option value="clone">克隆模式（隐藏转发来源）</option>
                        <option value="direct">原样转发（保留来源引用）</option>
                        <option value="reupload">强制下载重传（完全脱离原频道）</option>
                      </select>
                    </div>

                    <div className="flex items-end gap-2">
                      {forwardTarget === "__custom__" ? (
                        <input
                          type="text"
                          value={forwardCustomTarget}
                          onChange={(e) => setForwardCustomTarget(e.target.value)}
                          placeholder="@target_channel 或 -100..."
                          className="flex-1 h-8 px-2.5 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-sky-500"
                        />
                      ) : (
                        <div className="flex items-center gap-3 h-8 text-[#b9c6db]">
                          <label className="flex items-center gap-1.5 cursor-pointer">
                            <input
                              type="checkbox"
                              checked={dropAuthor || forwardMode === "clone"}
                              onChange={(e) => setDropAuthor(e.target.checked)}
                              className="accent-sky-500"
                            />
                            隐藏来源
                          </label>
                          <label className="flex items-center gap-1.5 cursor-pointer">
                            <input
                              type="checkbox"
                              checked={dropCaption}
                              onChange={(e) => setDropCaption(e.target.checked)}
                              className="accent-sky-500"
                            />
                            去说明
                          </label>
                        </div>
                      )}
                      <button
                        type="button"
                        disabled={forwarding || selectedItems.length === 0}
                        onClick={handleCreateForwardJob}
                        className="h-8 px-3.5 rounded-lg bg-sky-600 hover:bg-sky-500 disabled:opacity-45 text-white font-medium inline-flex items-center gap-1.5 cursor-pointer shrink-0"
                      >
                        {forwarding ? (
                          <Loader2 className="w-3.5 h-3.5 animate-spin" />
                        ) : (
                          <Forward className="w-3.5 h-3.5" />
                        )}
                        {forwarding ? "创建中..." : "加入断点转发"}
                      </button>
                    </div>
                  </div>

                  {/* 规则路由开关 */}
                  <div className="flex items-center justify-between pt-1 border-t border-[#1f2c45] text-[11.5px]">
                    <label className="flex items-center gap-2 text-purple-200 cursor-pointer">
                      <input
                        type="checkbox"
                        checked={useRouteRules}
                        onChange={(e) => setUseRouteRules(e.target.checked)}
                        className="accent-purple-500"
                      />
                      <GitBranch className="w-3.5 h-3.5 text-purple-400" />
                      <span>
                        启用桌面端规则路由（当前已启用 {enabledRulesCount} 条规则，按条件自动分流或跳过）
                      </span>
                    </label>
                    <button
                      type="button"
                      onClick={() => setActiveTab("rules")}
                      className="text-purple-300 hover:text-purple-200 underline cursor-pointer"
                    >
                      配置路由规则 →
                    </button>
                  </div>
                </div>
              )}

              {/* 底部主操作栏：保存路径 + 文件名模板 + 导出 + 转发 + 批量下载 */}
              <div className="px-4 py-3 border-t border-[#1f293d] bg-[#141c2b] flex flex-wrap items-center justify-between gap-2 shrink-0">
                <div className="flex items-center gap-1.5 min-w-0">
                  <button
                    type="button"
                    onClick={handlePickSaveDir}
                    title={`保存目录: ${saveDir}`}
                    className="h-8 px-2.5 rounded-lg bg-[#182235] hover:bg-[#202e47] border border-[#2a3854] text-[11.5px] text-[#c5d0e3] inline-flex items-center gap-1.5 max-w-[165px] truncate cursor-pointer"
                  >
                    <FolderOpen className="w-3.5 h-3.5 text-sky-400 shrink-0" />
                    <span className="truncate">{saveDir || "默认目录"}</span>
                  </button>

                  <div
                    className="inline-flex items-center h-8 rounded-lg bg-[#0f141f] border border-[#27344d] px-2 gap-1.5"
                    title="自定义文件名模板：支持 {name} {stem} {ext} {id} {peer} {date} {time} {type} {dc}"
                  >
                    <Tag className="w-3.5 h-3.5 text-sky-400 shrink-0" />
                    <input
                      type="text"
                      value={filenameTemplate}
                      onChange={(e) => setFilenameTemplate(e.target.value)}
                      onBlur={() => {
                        const clean = filenameTemplate.trim() || "{name}";
                        if (clean !== settings.tgFilenameTemplate) {
                          onSaveSettings({ ...settings, tgFilenameTemplate: clean }).catch(() => {});
                        }
                      }}
                      placeholder="{name}"
                      className="w-[140px] bg-transparent text-[11.5px] font-mono text-[#dce5f4] placeholder-[#5e6e8a] focus:outline-none"
                    />
                  </div>
                </div>

                <div className="flex items-center gap-2">
                  {/* 导出格式与按钮 */}
                  <div className="inline-flex items-center rounded-lg border border-[#27344d] bg-[#0f141f] overflow-hidden">
                    <select
                      value={exportFormat}
                      onChange={(e) =>
                        setExportFormat(e.target.value as "tdl_json" | "json" | "links")
                      }
                      className="h-8 px-2 bg-transparent text-[11.5px] text-[#c5d0e3] focus:outline-none"
                    >
                      <option value="tdl_json">tdl 兼容 JSON</option>
                      <option value="json">完整元数据 JSON</option>
                      <option value="links">纯链接清单 (.txt)</option>
                    </select>
                    <button
                      type="button"
                      disabled={exporting || items.length === 0}
                      onClick={handleExport}
                      className="h-8 px-2.5 bg-[#182235] hover:bg-[#22304a] disabled:opacity-45 border-l border-[#27344d] text-[12px] text-[#dce5f4] inline-flex items-center gap-1 cursor-pointer"
                    >
                      {exporting ? (
                        <Loader2 className="w-3.5 h-3.5 animate-spin" />
                      ) : (
                        <FileText className="w-3.5 h-3.5 text-sky-400" />
                      )}
                      导出
                    </button>
                  </div>

                  {/* 转发开关 */}
                  <button
                    type="button"
                    disabled={items.length === 0}
                    onClick={() => setShowForwardPanel((v) => !v)}
                    className={`h-8 px-3 rounded-lg border text-[12px] font-medium inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-45 ${
                      showForwardPanel
                        ? "bg-sky-500/20 border-sky-500 text-sky-200"
                        : "bg-[#182235] hover:bg-[#212f48] border-[#2a3854] text-[#dce5f4]"
                    }`}
                  >
                    <Forward className="w-3.5 h-3.5 text-sky-400" />
                    转发
                  </button>

                  {/* 批量下载按钮 */}
                  <button
                    type="button"
                    disabled={enqueueing || items.length === 0}
                    onClick={() => handleBatchDownload()}
                    className="h-8 px-4 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-45 text-white text-[12.5px] font-medium inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    {enqueueing ? (
                      <Loader2 className="w-3.5 h-3.5 animate-spin" />
                    ) : (
                      <FileDown className="w-3.5 h-3.5" />
                    )}
                    {selectedItems.length > 0
                      ? `批量下载已选 (${selectedItems.length})`
                      : `下载当前页全部 (${items.length})`}
                  </button>
                </div>
              </div>
                </>
              )}
            </div>
          </div>
        )}
      </div>

      {/* 文件预览灯箱（支持原图/缩放、短视频/音频播放、文本代码查看、文档缩略图与左右翻页） */}
      {previewItem && (
        <div
          className="fixed inset-0 z-[60] bg-black/80 backdrop-blur-sm flex items-center justify-center p-5"
          onClick={(e) => {
            e.stopPropagation();
            closePreview();
          }}
        >
          <div
            className="w-full max-w-[920px] max-h-[88vh] flex flex-col rounded-2xl bg-[#111723] border border-[#2b3a57] shadow-2xl overflow-hidden"
            onClick={(e) => e.stopPropagation()}
          >
            {/* 预览顶栏 */}
            <div className="px-4 py-3 border-b border-[#1f293d] bg-[#141c2b] flex items-center justify-between gap-3 shrink-0">
              <div className="flex items-center gap-2 min-w-0">
                <span className="w-7 h-7 rounded-lg bg-[#1a253a] border border-[#2b3b59] flex items-center justify-center shrink-0">
                  {renderMediaIcon(previewItem.mediaType)}
                </span>
                <div className="min-w-0">
                  <div
                    className="text-[13.5px] font-semibold text-[#eef3fb] truncate"
                    title={previewItem.filename}
                  >
                    {previewItem.filename}
                  </div>
                  <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-[#8899b5] mt-0.5 tabular-nums">
                    <span className="uppercase">{previewItem.mediaType}</span>
                    <span>·</span>
                    <span>{formatBytes(previewItem.size)}</span>
                    {(previewData?.width ?? previewItem.width) &&
                    (previewData?.height ?? previewItem.height) ? (
                      <>
                        <span>·</span>
                        <span>
                          {previewData?.width ?? previewItem.width}×
                          {previewData?.height ?? previewItem.height}
                        </span>
                      </>
                    ) : null}
                    {formatMediaDuration(previewData?.duration ?? previewItem.duration) && (
                      <>
                        <span>·</span>
                        <span>
                          {formatMediaDuration(previewData?.duration ?? previewItem.duration)}
                        </span>
                      </>
                    )}
                    <span>·</span>
                    <span>DC{previewItem.dcId}</span>
                    <span>·</span>
                    <span className="font-mono">#{previewItem.msgId}</span>
                    <span>·</span>
                    <span>{formatUnixDate(previewItem.date)}</span>
                  </div>
                </div>
              </div>

              <div className="flex items-center gap-1.5 shrink-0">
                {items.length > 1 && previewIndex >= 0 && (
                  <div className="inline-flex items-center gap-1 mr-1">
                    <button
                      type="button"
                      disabled={previewIndex <= 0}
                      onClick={() => stepPreview(-1)}
                      title="上一项 (←)"
                      className="p-1.5 rounded-lg bg-[#192338] hover:bg-[#243350] disabled:opacity-35 text-[#cfe0fb] border border-[#2a3956] cursor-pointer"
                    >
                      <ChevronLeft className="w-4 h-4" />
                    </button>
                    <span className="text-[11.5px] text-[#8fa1be] tabular-nums px-1.5">
                      {previewIndex + 1} / {items.length}
                    </span>
                    <button
                      type="button"
                      disabled={previewIndex >= items.length - 1}
                      onClick={() => stepPreview(1)}
                      title="下一项 (→)"
                      className="p-1.5 rounded-lg bg-[#192338] hover:bg-[#243350] disabled:opacity-35 text-[#cfe0fb] border border-[#2a3956] cursor-pointer"
                    >
                      <ChevronRight className="w-4 h-4" />
                    </button>
                  </div>
                )}

                {previewData?.previewKind === "image" && previewData.dataUrl && (
                  <button
                    type="button"
                    onClick={() => setPreviewZoomed((v) => !v)}
                    title={previewZoomed ? "适应窗口大小" : "查看原始尺寸"}
                    className="p-1.5 rounded-lg bg-[#192338] hover:bg-[#243350] text-[#cfe0fb] border border-[#2a3956] cursor-pointer"
                  >
                    {previewZoomed ? (
                      <ZoomOut className="w-4 h-4" />
                    ) : (
                      <ZoomIn className="w-4 h-4" />
                    )}
                  </button>
                )}

                <button
                  type="button"
                  onClick={closePreview}
                  title="关闭预览 (Esc)"
                  className="p-1.5 rounded-lg text-[#8fa1be] hover:text-white hover:bg-[#1e283b] cursor-pointer"
                >
                  <X className="w-4 h-4" />
                </button>
              </div>
            </div>

            {/* 预览主舞台 */}
            <div className="flex-1 min-h-[280px] bg-[#0a0f18] overflow-auto flex items-center justify-center p-4 relative">
              {previewLoading ? (
                <div className="relative flex flex-col items-center justify-center gap-3 w-full h-full min-h-[260px]">
                  {previewItem.thumbDataUrl && (
                    <img
                      src={previewItem.thumbDataUrl}
                      alt={previewItem.filename}
                      className="max-h-[54vh] max-w-full object-contain rounded-lg opacity-60 blur-[1px] select-none"
                    />
                  )}
                  <div className="absolute inline-flex items-center gap-2 px-3.5 py-2 rounded-xl bg-[#121a2b]/90 border border-[#2b3c5c] text-[12.5px] text-[#dce7f9] shadow-lg">
                    <Loader2 className="w-4 h-4 animate-spin text-sky-400" />
                    <span>正在从 Telegram DC{previewItem.dcId} 加载预览...</span>
                  </div>
                </div>
              ) : previewError ? (
                <div className="flex flex-col items-center gap-3 text-center max-w-[460px] p-4">
                  {previewItem.thumbDataUrl && (
                    <img
                      src={previewItem.thumbDataUrl}
                      alt={previewItem.filename}
                      className="max-h-[38vh] rounded-lg border border-[#263450] object-contain"
                    />
                  )}
                  <div className="px-3 py-2 rounded-lg bg-rose-500/15 border border-rose-500/35 text-rose-300 text-[12px]">
                    预览加载失败：{previewError}
                  </div>
                  <button
                    type="button"
                    onClick={() => openPreview(previewItem)}
                    className="px-3 py-1.5 rounded-lg bg-[#1a263d] hover:bg-[#243454] border border-[#2d4063] text-[12px] text-[#dce7f9] inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    <RefreshCw className="w-3.5 h-3.5" />
                    重新加载预览
                  </button>
                </div>
              ) : previewData?.previewKind === "image" && previewData.dataUrl ? (
                <div className="relative flex items-center justify-center w-full h-full">
                  <img
                    src={previewData.dataUrl}
                    alt={previewItem.filename}
                    onClick={() => setPreviewZoomed((v) => !v)}
                    className={`rounded-lg shadow-xl transition-all ${
                      previewZoomed
                        ? "max-w-none max-h-none cursor-zoom-out"
                        : "max-h-[58vh] max-w-full object-contain cursor-zoom-in"
                    }`}
                  />
                  {previewData.isThumbnail && (
                    <span className="absolute top-2 left-2 px-2 py-0.5 rounded-md bg-black/70 border border-white/15 text-[11px] text-[#dce7f9]">
                      高清缩略图预览
                    </span>
                  )}
                </div>
              ) : previewData?.previewKind === "video" && previewData.dataUrl ? (
                <video
                  key={`${previewItem.peerId}:${previewItem.msgId}`}
                  src={previewData.dataUrl}
                  controls
                  autoPlay
                  playsInline
                  className="max-h-[58vh] max-w-full rounded-lg bg-black shadow-xl"
                />
              ) : previewData?.previewKind === "audio" && previewData.dataUrl ? (
                <div className="w-full max-w-[520px] rounded-2xl bg-[#131b2b] border border-[#263552] p-6 flex flex-col items-center gap-4 shadow-xl">
                  <div className="w-14 h-14 rounded-2xl bg-purple-500/15 border border-purple-500/30 flex items-center justify-center">
                    {previewItem.mediaType === "voice" ? (
                      <Mic className="w-7 h-7 text-amber-400" />
                    ) : (
                      <Music className="w-7 h-7 text-purple-400" />
                    )}
                  </div>
                  <div className="text-center min-w-0 max-w-full">
                    <div className="text-[13.5px] font-medium text-[#e6edf3] truncate">
                      {previewItem.filename}
                    </div>
                    <div className="text-[11.5px] text-[#7f8fa9] mt-0.5">
                      {previewData.mimeType} · {formatBytes(previewItem.size)}
                    </div>
                  </div>
                  <audio
                    key={`${previewItem.peerId}:${previewItem.msgId}`}
                    src={previewData.dataUrl}
                    controls
                    autoPlay
                    className="w-full"
                  />
                </div>
              ) : previewData?.previewKind === "text" && previewData.textContent != null ? (
                <div className="w-full h-full max-h-[58vh] flex flex-col rounded-xl bg-[#0e1420] border border-[#24324c] overflow-hidden">
                  <div className="px-3 py-1.5 border-b border-[#1d2940] bg-[#131b2b] flex items-center justify-between text-[11px] text-[#8fa1be]">
                    <span>
                      {previewData.mimeType}
                      {previewData.truncated ? " · 已截断前 128 KB" : ""}
                    </span>
                    <button
                      type="button"
                      onClick={() => {
                        navigator.clipboard
                          ?.writeText(previewData.textContent || "")
                          .then(() => {
                            setPreviewCopied(true);
                            window.setTimeout(() => setPreviewCopied(false), 1800);
                          })
                          .catch(() => {});
                      }}
                      className="inline-flex items-center gap-1 px-2 py-0.5 rounded bg-[#1b2740] hover:bg-[#253556] text-[#cfe0fb] cursor-pointer"
                    >
                      <Copy className="w-3 h-3" />
                      {previewCopied ? "已复制" : "复制内容"}
                    </button>
                  </div>
                  <pre className="flex-1 overflow-auto p-3.5 text-[12px] leading-relaxed font-mono text-[#d8e3f4] whitespace-pre-wrap break-words select-text">
                    {previewData.textContent}
                  </pre>
                </div>
              ) : (
                <div className="w-full max-w-[460px] rounded-2xl bg-[#131b2b] border border-[#263552] p-6 flex flex-col items-center text-center gap-3">
                  <div className="w-14 h-14 rounded-2xl bg-[#1a253b] border border-[#2c3d5e] flex items-center justify-center">
                    {renderMediaIcon(previewItem.mediaType)}
                  </div>
                  <div className="text-[13.5px] font-medium text-[#e6edf3] break-all">
                    {previewItem.filename}
                  </div>
                  <div className="text-[11.5px] text-[#8899b5] space-y-0.5">
                    <div>
                      MIME: {previewData?.mimeType || previewItem.mimeType || "未知"} · 大小:{" "}
                      {formatBytes(previewItem.size)}
                    </div>
                    <div>
                      节点: DC{previewItem.dcId} · 消息 ID: #{previewItem.msgId}
                    </div>
                  </div>
                </div>
              )}
            </div>

            {/* 预览底栏：说明文字 + 提示 + 立即下载 */}
            <div className="px-4 py-3 border-t border-[#1f293d] bg-[#141c2b] flex items-center justify-between gap-3 shrink-0">
              <div className="min-w-0 flex-1 space-y-0.5">
                {previewItem.caption && (
                  <div
                    className="text-[12px] text-[#d5e0f2] line-clamp-2"
                    title={previewItem.caption}
                  >
                    {previewItem.caption}
                  </div>
                )}
                {previewData?.note && (
                  <div className="text-[11px] text-amber-300/90">{previewData.note}</div>
                )}
              </div>

              <button
                type="button"
                disabled={enqueueing}
                onClick={() => handleBatchDownload([previewItem])}
                className="h-8 px-4 rounded-lg bg-sky-600 hover:bg-sky-500 disabled:opacity-45 text-white text-[12.5px] font-medium inline-flex items-center gap-1.5 shrink-0 cursor-pointer"
              >
                <Download className="w-3.5 h-3.5" />
                立即多线程下载
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
