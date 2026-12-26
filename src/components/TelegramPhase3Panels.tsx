import React, { useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  ArrowDown,
  ArrowUp,
  CheckCircle2,
  FileUp,
  Filter,
  FolderPlus,
  Forward,
  GitBranch,
  Loader2,
  Pause,
  Play,
  Plus,
  RefreshCw,
  ShieldAlert,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { api, isTauriRuntime } from "../api/tauri";
import type {
  TelegramDialogItem,
  TelegramForwardJob,
  TelegramForwardRouteRule,
  TelegramUploadJob,
} from "../types/download";
import { formatBytes, formatSpeedZero } from "../utils/format";

const RULE_MEDIA_TYPES: { id: string; label: string }[] = [
  { id: "video", label: "视频" },
  { id: "photo", label: "图片" },
  { id: "document", label: "文档/压缩包" },
  { id: "audio", label: "音频" },
  { id: "voice", label: "语音" },
  { id: "sticker", label: "贴纸" },
];

function statusBadge(status: string) {
  switch (status) {
    case "running":
    case "uploading":
      return (
        <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-sky-500/15 text-sky-300 border border-sky-500/35 text-[11px]">
          <Loader2 className="w-3 h-3 animate-spin" />
          {status === "uploading" ? "上传中" : "转发中"}
        </span>
      );
    case "queued":
      return (
        <span className="px-2 py-0.5 rounded-full bg-indigo-500/15 text-indigo-300 border border-indigo-500/35 text-[11px]">
          排队中
        </span>
      );
    case "paused":
      return (
        <span className="px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-300 border border-amber-500/35 text-[11px]">
          已暂停（可续传）
        </span>
      );
    case "completed":
      return (
        <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-300 border border-emerald-500/35 text-[11px]">
          <CheckCircle2 className="w-3 h-3" />
          已完成
        </span>
      );
    default:
      return (
        <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-rose-500/15 text-rose-300 border border-rose-500/35 text-[11px]">
          <ShieldAlert className="w-3 h-3" />
          异常
        </span>
      );
  }
}

function modeLabel(mode: TelegramForwardJob["mode"]): string {
  switch (mode) {
    case "auto":
      return "智能自动";
    case "clone":
      return "克隆无来源";
    case "direct":
      return "原样转发";
    case "reupload":
      return "下载重传";
    default:
      return mode;
  }
}

/* ===========================
 * 1. 断点转发任务面板
 * =========================== */
interface ForwardJobsPanelProps {
  jobs: TelegramForwardJob[];
  onRefresh: () => void;
  onNotify: (msg: string) => void;
}

export const ForwardJobsPanel: React.FC<ForwardJobsPanelProps> = ({
  jobs,
  onRefresh,
  onNotify,
}) => {
  const [busyId, setBusyId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const runAction = async (id: string, fn: () => Promise<void>, okMsg: string) => {
    setBusyId(id);
    setError(null);
    try {
      await fn();
      onNotify(okMsg);
      onRefresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="flex-1 min-h-0 flex flex-col">
      <div className="px-4 py-2.5 border-b border-[#1c2638] bg-[#141b2a] flex items-center justify-between text-[12px] shrink-0">
        <div className="flex items-center gap-2 text-[#c5d0e3]">
          <Forward className="w-4 h-4 text-sky-400" />
          <span>
            SQLite 持久化断点转发队列（每批自动写入检查点，暂停或重启后跳过已完成消息继续执行）
          </span>
        </div>
        <button
          type="button"
          onClick={onRefresh}
          className="px-2.5 py-1 rounded-lg bg-[#182235] hover:bg-[#22304a] border border-[#2a3854] text-[#dce5f4] inline-flex items-center gap-1 cursor-pointer shrink-0"
        >
          <RefreshCw className="w-3.5 h-3.5" />
          刷新
        </button>
      </div>

      {error && (
        <div className="mx-4 mt-2.5 px-3 py-2 rounded-lg bg-rose-500/15 border border-rose-500/35 text-rose-300 text-[12px] shrink-0">
          {error}
        </div>
      )}

      <div className="flex-1 min-h-0 overflow-y-auto p-4 space-y-3">
        {jobs.length === 0 ? (
          <div className="h-full flex flex-col items-center justify-center text-center text-[12.5px] text-[#6d7c96] gap-2">
            <Forward className="w-8 h-8 text-sky-400/50" />
            <div>暂无断点转发任务</div>
            <div className="text-[11.5px] text-[#5c6b86]">
              在「频道扫描」标签勾选消息并点击「转发 → 创建断点转发任务」即可建立持久化队列
            </div>
          </div>
        ) : (
          jobs.map((job) => {
            const total = Math.max(1, job.messageIds.length);
            const done = job.completedIds.length + job.skippedIds.length;
            const pct = Math.min(100, Math.round((done / total) * 100));
            const isBusy = busyId === job.id;
            const canPause = job.status === "running" || job.status === "queued";
            const canResume = job.status === "paused" || job.status === "error";

            return (
              <div
                key={job.id}
                className="rounded-xl bg-[#141c2c] border border-[#24324c] p-3.5 space-y-2.5"
              >
                <div className="flex items-start justify-between gap-3">
                  <div className="min-w-0 space-y-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-[13px] font-semibold text-[#eef3fb] truncate max-w-[260px]">
                        {job.sourceTitle || `频道 ${job.sourcePeerId}`}
                      </span>
                      <span className="text-[#6d7c96]">→</span>
                      <span className="text-[13px] font-semibold text-sky-300 truncate max-w-[260px]">
                        {job.targetTitle || job.targetPeer}
                      </span>
                      {statusBadge(job.status)}
                      <span className="px-1.5 py-0.5 rounded bg-[#1d273c] text-[#9bb0d4] text-[10.5px]">
                        {modeLabel(job.mode)}
                      </span>
                      {job.useRouteRules && (
                        <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-purple-500/15 text-purple-300 border border-purple-500/30 text-[10.5px]">
                          <GitBranch className="w-3 h-3" />
                          规则路由 ({job.routeRules.filter((r) => r.enabled).length})
                        </span>
                      )}
                    </div>

                    <div className="flex flex-wrap items-center gap-3 text-[11.5px] text-[#8fa1be] tabular-nums">
                      <span>
                        进度: <strong className="text-[#e6edf3]">{done}</strong> /{" "}
                        {job.messageIds.length} ({pct}%)
                      </span>
                      <span>直转: {job.directCount}</span>
                      <span>重传: {job.reuploadedCount}</span>
                      {job.routedCount > 0 && (
                        <span className="text-purple-300">规则分流: {job.routedCount}</span>
                      )}
                      {job.skippedIds.length > 0 && (
                        <span className="text-amber-300">跳过: {job.skippedIds.length}</span>
                      )}
                      {job.failedIds.length > 0 && (
                        <span className="text-rose-300">失败: {job.failedIds.length}</span>
                      )}
                    </div>
                  </div>

                  <div className="flex items-center gap-1.5 shrink-0">
                    {canPause && (
                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() =>
                          runAction(
                            job.id,
                            () => api.tgPauseForwardJob(job.id),
                            "已暂停转发任务（检查点已保存）"
                          )
                        }
                        className="px-2.5 py-1 rounded-lg bg-amber-500/15 hover:bg-amber-500/25 border border-amber-500/35 text-amber-200 text-[11.5px] inline-flex items-center gap-1 cursor-pointer"
                      >
                        <Pause className="w-3.5 h-3.5" />
                        暂停
                      </button>
                    )}
                    {canResume && (
                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() =>
                          runAction(
                            job.id,
                            () => api.tgResumeForwardJob(job.id),
                            "已从检查点断点续传转发任务"
                          )
                        }
                        className="px-2.5 py-1 rounded-lg bg-sky-600 hover:bg-sky-500 text-white text-[11.5px] inline-flex items-center gap-1 cursor-pointer"
                      >
                        <Play className="w-3.5 h-3.5" />
                        断点续传
                      </button>
                    )}
                    <button
                      type="button"
                      disabled={isBusy}
                      onClick={() =>
                        runAction(
                          job.id,
                          () => api.tgDeleteForwardJob(job.id),
                          "已移除转发任务记录"
                        )
                      }
                      title="删除任务"
                      className="p-1.5 rounded-lg bg-[#192338] hover:bg-rose-500/20 border border-[#283854] hover:border-rose-500/40 text-[#9fb0cc] hover:text-rose-300 cursor-pointer"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>

                {/* 进度条 */}
                <div className="h-1.5 rounded-full bg-[#0d131f] overflow-hidden">
                  <div
                    className={`h-full transition-all duration-300 ${
                      job.status === "completed"
                        ? "bg-emerald-500"
                        : job.status === "error"
                        ? "bg-rose-500"
                        : job.status === "paused"
                        ? "bg-amber-500"
                        : "bg-sky-500"
                    }`}
                    style={{ width: `${pct}%` }}
                  />
                </div>

                {(job.lastError || job.errors.length > 0) && (
                  <div className="px-2.5 py-1.5 rounded-lg bg-rose-500/10 border border-rose-500/25 text-rose-300 text-[11px] break-all">
                    {job.lastError || job.errors.slice(-2).join("；")}
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>
    </div>
  );
};

/* ===========================
 * 2. 大文件并发上传面板
 * =========================== */
interface UploadPanelProps {
  dialogs: TelegramDialogItem[];
  jobs: TelegramUploadJob[];
  defaultThreads: number;
  selectedTargetPeer: string;
  onChangeTargetPeer: (peer: string) => void;
  onRefresh: () => void;
  onNotify: (msg: string) => void;
}

export const UploadPanel: React.FC<UploadPanelProps> = ({
  dialogs,
  jobs,
  defaultThreads,
  selectedTargetPeer,
  onChangeTargetPeer,
  onRefresh,
  onNotify,
}) => {
  const inTauri = isTauriRuntime();
  const [filePaths, setFilePaths] = useState<string[]>([]);
  const [customTarget, setCustomTarget] = useState("");
  const [caption, setCaption] = useState("");
  const [asPhoto, setAsPhoto] = useState(false);
  const [threads, setThreads] = useState(Math.min(8, Math.max(1, defaultThreads || 4)));
  const [submitting, setSubmitting] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const resolveTargetTitle = (peer: string): string => {
    if (peer === "me") return "收藏夹 (Saved Messages)";
    const found = dialogs.find((d) => String(d.peerId) === peer);
    if (found) return found.title;
    return peer;
  };

  const handlePickFiles = async () => {
    if (!inTauri) {
      setError("预览模式无法打开本地文件选择器，请在桌面端使用");
      return;
    }
    const picked = await openDialog({ multiple: true, directory: false });
    if (!picked) return;
    const arr = Array.isArray(picked) ? picked : [picked];
    setFilePaths((prev) => {
      const seen = new Set(prev);
      const next = [...prev];
      for (const p of arr) {
        if (typeof p === "string" && !seen.has(p)) {
          seen.add(p);
          next.push(p);
        }
      }
      return next;
    });
  };

  const handleStartUpload = async () => {
    if (filePaths.length === 0) {
      setError("请先选择至少一个本地文件");
      return;
    }
    const targetPeer =
      selectedTargetPeer === "__custom__" ? customTarget.trim() : selectedTargetPeer;
    if (!targetPeer) {
      setError("请选择目标频道/收藏夹或填写 @username / 频道 ID");
      return;
    }

    setSubmitting(true);
    setError(null);
    try {
      const created = await api.tgCreateUploadJobs({
        filePaths,
        targetPeer,
        targetTitle: resolveTargetTitle(targetPeer),
        caption: caption.trim(),
        asPhoto,
        threads,
      });
      setFilePaths([]);
      setCaption("");
      onNotify(`已加入 ${created.length} 个 Telegram 多连接并发上传任务`);
      onRefresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setSubmitting(false);
    }
  };

  const runJobAction = async (id: string, fn: () => Promise<void>, okMsg: string) => {
    setBusyId(id);
    setError(null);
    try {
      await fn();
      onNotify(okMsg);
      onRefresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="flex-1 min-h-0 flex flex-col">
      {/* 顶部上传创建表单 */}
      <div className="p-4 border-b border-[#1f293d] bg-[#141b2a] space-y-3 shrink-0 text-[12px]">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2 font-semibold text-[#e6edf3] text-[13px]">
            <Upload className="w-4 h-4 text-sky-400" />
            <span>大文件并发上传至 Telegram 频道 / 收藏夹</span>
            <span className="text-[11px] font-normal text-[#7f8fa9]">
              (&gt;10MB 自动启用多连接 512KB 并行 SaveBigFilePart 引擎，单文件最高 2GB/4GB)
            </span>
          </div>
          <button
            type="button"
            onClick={handlePickFiles}
            className="px-3 py-1.5 rounded-lg bg-[#1a263d] hover:bg-[#243452] border border-[#2f4469] text-sky-200 font-medium inline-flex items-center gap-1.5 cursor-pointer shrink-0"
          >
            <FolderPlus className="w-3.5 h-3.5 text-sky-400" />
            选择本地文件
          </button>
        </div>

        {filePaths.length > 0 && (
          <div className="max-h-[84px] overflow-y-auto rounded-lg bg-[#0d121d] border border-[#22304a] p-2 space-y-1">
            {filePaths.map((fp) => {
              const base = fp.split(/[\\/]/).pop() || fp;
              return (
                <div
                  key={fp}
                  className="flex items-center justify-between gap-2 px-2 py-1 rounded bg-[#151e30] text-[11.5px]"
                >
                  <span className="truncate text-[#dce5f4]" title={fp}>
                    {base}
                  </span>
                  <button
                    type="button"
                    onClick={() => setFilePaths((prev) => prev.filter((x) => x !== fp))}
                    className="text-[#7f8fa9] hover:text-rose-300 cursor-pointer shrink-0"
                  >
                    <X className="w-3.5 h-3.5" />
                  </button>
                </div>
              );
            })}
          </div>
        )}

        <div className="grid grid-cols-3 gap-2.5">
          <div>
            <label className="block text-[11px] text-[#8fa1be] mb-1">
              目标对话（也可点击左侧对话快速切换）
            </label>
            <select
              value={selectedTargetPeer}
              onChange={(e) => onChangeTargetPeer(e.target.value)}
              className="w-full h-8 px-2 rounded-lg bg-[#0e131e] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-sky-500"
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
            <label className="block text-[11px] text-[#8fa1be] mb-1">
              {selectedTargetPeer === "__custom__" ? "自定义目标 @username / ID" : "附带消息说明（可选）"}
            </label>
            {selectedTargetPeer === "__custom__" ? (
              <input
                type="text"
                value={customTarget}
                onChange={(e) => setCustomTarget(e.target.value)}
                placeholder="@my_channel 或 -1001234567890"
                className="w-full h-8 px-2.5 rounded-lg bg-[#0e131e] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-sky-500"
              />
            ) : (
              <input
                type="text"
                value={caption}
                onChange={(e) => setCaption(e.target.value)}
                placeholder="文件说明 / 标签（可选）"
                className="w-full h-8 px-2.5 rounded-lg bg-[#0e131e] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-sky-500"
              />
            )}
          </div>

          <div>
            <label className="block text-[11px] text-[#8fa1be] mb-1">
              并发上传线程 ({threads} 线程 · 512KB/片)
            </label>
            <input
              type="range"
              min={1}
              max={8}
              value={threads}
              onChange={(e) => setThreads(Number(e.target.value))}
              className="w-full accent-sky-500 mt-1"
            />
          </div>
        </div>

        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-4 text-[#c5d0e3]">
            <label className="flex items-center gap-1.5 cursor-pointer">
              <input
                type="checkbox"
                checked={asPhoto}
                onChange={(e) => setAsPhoto(e.target.checked)}
                className="accent-sky-500"
              />
              以压缩图片发送（取消勾选则按无损原始文件发送）
            </label>
            {selectedTargetPeer === "__custom__" && (
              <input
                type="text"
                value={caption}
                onChange={(e) => setCaption(e.target.value)}
                placeholder="附带说明（可选）"
                className="h-7 px-2 rounded bg-[#0e131e] border border-[#27344d] text-[#e6edf3] w-[200px]"
              />
            )}
          </div>

          <button
            type="button"
            disabled={submitting || filePaths.length === 0}
            onClick={handleStartUpload}
            className="h-8 px-4 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-45 text-white font-medium inline-flex items-center gap-1.5 cursor-pointer shrink-0"
          >
            {submitting ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            ) : (
              <FileUp className="w-3.5 h-3.5" />
            )}
            开始并发上传 ({filePaths.length})
          </button>
        </div>

        {error && (
          <div className="px-3 py-2 rounded-lg bg-rose-500/15 border border-rose-500/35 text-rose-300 text-[12px]">
            {error}
          </div>
        )}
      </div>

      {/* 上传队列列表 */}
      <div className="flex-1 min-h-0 overflow-y-auto p-4 space-y-3">
        {jobs.length === 0 ? (
          <div className="h-full flex flex-col items-center justify-center text-center text-[12.5px] text-[#6d7c96] gap-2">
            <FileUp className="w-8 h-8 text-sky-400/50" />
            <div>暂无上传任务</div>
            <div className="text-[11.5px] text-[#5c6b86]">
              点击上方「选择本地文件」可批量并发上传视频、压缩包、备份文件至 Telegram 云端
            </div>
          </div>
        ) : (
          jobs.map((job) => {
            const pct =
              job.fileSize > 0
                ? Math.min(100, Math.round((job.uploadedBytes / job.fileSize) * 100))
                : job.status === "completed"
                ? 100
                : 0;
            const isBusy = busyId === job.id;
            const canPause = job.status === "uploading" || job.status === "queued";
            const canResume = job.status === "paused" || job.status === "error";

            return (
              <div
                key={job.id}
                className="rounded-xl bg-[#141c2c] border border-[#24324c] p-3.5 space-y-2"
              >
                <div className="flex items-start justify-between gap-3">
                  <div className="min-w-0 space-y-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span
                        className="text-[13px] font-semibold text-[#eef3fb] truncate max-w-[340px]"
                        title={job.filePath}
                      >
                        {job.filename}
                      </span>
                      {statusBadge(job.status)}
                      <span className="px-1.5 py-0.5 rounded bg-[#1d273c] text-[#9bb0d4] text-[10.5px]">
                        {job.threads} 线程
                      </span>
                      <span className="text-[11.5px] text-sky-300 truncate max-w-[200px]">
                        → {job.targetTitle || job.targetPeer}
                      </span>
                    </div>
                    <div className="flex flex-wrap items-center gap-3 text-[11.5px] text-[#8fa1be] tabular-nums">
                      <span>
                        {formatBytes(job.uploadedBytes)} / {formatBytes(job.fileSize)} ({pct}%)
                      </span>
                      {job.status === "uploading" && (
                        <span className="text-emerald-400 font-medium">
                          ↑ {formatSpeedZero(job.uploadSpeed)}
                        </span>
                      )}
                      {job.caption && (
                        <span className="text-[#7c8ba4] truncate max-w-[260px]">
                          说明: {job.caption}
                        </span>
                      )}
                    </div>
                  </div>

                  <div className="flex items-center gap-1.5 shrink-0">
                    {canPause && (
                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() =>
                          runJobAction(
                            job.id,
                            () => api.tgPauseUploadJob(job.id),
                            `已暂停上传: ${job.filename}`
                          )
                        }
                        className="px-2.5 py-1 rounded-lg bg-amber-500/15 hover:bg-amber-500/25 border border-amber-500/35 text-amber-200 text-[11.5px] inline-flex items-center gap-1 cursor-pointer"
                      >
                        <Pause className="w-3.5 h-3.5" />
                        暂停
                      </button>
                    )}
                    {canResume && (
                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() =>
                          runJobAction(
                            job.id,
                            () => api.tgResumeUploadJob(job.id),
                            `已重新启动上传: ${job.filename}`
                          )
                        }
                        className="px-2.5 py-1 rounded-lg bg-sky-600 hover:bg-sky-500 text-white text-[11.5px] inline-flex items-center gap-1 cursor-pointer"
                      >
                        <Play className="w-3.5 h-3.5" />
                        继续
                      </button>
                    )}
                    <button
                      type="button"
                      disabled={isBusy}
                      onClick={() =>
                        runJobAction(
                          job.id,
                          () => api.tgDeleteUploadJob(job.id),
                          "已移除上传记录"
                        )
                      }
                      title="删除任务"
                      className="p-1.5 rounded-lg bg-[#192338] hover:bg-rose-500/20 border border-[#283854] hover:border-rose-500/40 text-[#9fb0cc] hover:text-rose-300 cursor-pointer"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>

                <div className="h-1.5 rounded-full bg-[#0d131f] overflow-hidden">
                  <div
                    className={`h-full transition-all duration-300 ${
                      job.status === "completed"
                        ? "bg-emerald-500"
                        : job.status === "error"
                        ? "bg-rose-500"
                        : job.status === "paused"
                        ? "bg-amber-500"
                        : "bg-sky-500"
                    }`}
                    style={{ width: `${pct}%` }}
                  />
                </div>

                {job.errorMessage && (
                  <div className="px-2.5 py-1.5 rounded-lg bg-rose-500/10 border border-rose-500/25 text-rose-300 text-[11px] break-all">
                    {job.errorMessage}
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>
    </div>
  );
};

/* ===========================
 * 3. 桌面端规则路由编辑器
 * =========================== */
interface RouteRulesPanelProps {
  dialogs: TelegramDialogItem[];
  rules: TelegramForwardRouteRule[];
  onSaveRules: (next: TelegramForwardRouteRule[]) => Promise<void>;
  onNotify: (msg: string) => void;
}

export const RouteRulesPanel: React.FC<RouteRulesPanelProps> = ({
  dialogs,
  rules,
  onSaveRules,
  onNotify,
}) => {
  const [name, setName] = useState("");
  const [mediaTypes, setMediaTypes] = useState<Set<string>>(new Set());
  const [extensions, setExtensions] = useState("");
  const [keyword, setKeyword] = useState("");
  const [minMb, setMinMb] = useState("");
  const [maxMb, setMaxMb] = useState("");
  const [action, setAction] = useState<"forward" | "skip">("forward");
  const [targetPeer, setTargetPeer] = useState("me");
  const [customTarget, setCustomTarget] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const toggleType = (t: string) => {
    setMediaTypes((prev) => {
      const next = new Set(prev);
      if (next.has(t)) next.delete(t);
      else next.add(t);
      return next;
    });
  };

  const resolveTitle = (peer: string): string => {
    if (peer === "me") return "收藏夹 (Saved Messages)";
    const d = dialogs.find((x) => String(x.peerId) === peer);
    return d ? d.title : peer;
  };

  const persist = async (next: TelegramForwardRouteRule[], toastMsg: string) => {
    setSaving(true);
    setError(null);
    try {
      await onSaveRules(next);
      onNotify(toastMsg);
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const handleAddRule = async () => {
    const cleanName = name.trim();
    if (!cleanName) {
      setError("请填写规则名称，例如「4K 视频自动归档」或「跳过广告」");
      return;
    }
    const resolvedTarget =
      action === "skip"
        ? ""
        : targetPeer === "__custom__"
        ? customTarget.trim()
        : targetPeer;
    if (action === "forward" && !resolvedTarget) {
      setError("请选择分流目标频道或输入 @username / 频道 ID");
      return;
    }

    const exts = extensions
      .split(/[,，\s]+/)
      .map((s) => s.trim().replace(/^\./, "").toLowerCase())
      .filter(Boolean);
    const minBytes = minMb.trim()
      ? Math.max(0, Math.round(Number(minMb) * 1024 * 1024))
      : null;
    const maxBytes = maxMb.trim()
      ? Math.max(0, Math.round(Number(maxMb) * 1024 * 1024))
      : null;

    const newRule: TelegramForwardRouteRule = {
      id: `rule-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      name: cleanName,
      enabled: true,
      mediaTypes: Array.from(mediaTypes),
      extensions: exts,
      keyword: keyword.trim() || null,
      minSizeBytes: Number.isFinite(minBytes as number) ? minBytes : null,
      maxSizeBytes: Number.isFinite(maxBytes as number) ? maxBytes : null,
      action,
      targetPeer: resolvedTarget,
      targetTitle: action === "skip" ? "跳过不转发" : resolveTitle(resolvedTarget),
    };

    await persist([...rules, newRule], `已添加路由规则: ${cleanName}`);
    setName("");
    setMediaTypes(new Set());
    setExtensions("");
    setKeyword("");
    setMinMb("");
    setMaxMb("");
  };

  const handleToggleRule = (id: string) => {
    const next = rules.map((r) => (r.id === id ? { ...r, enabled: !r.enabled } : r));
    persist(next, "已更新规则启用状态");
  };

  const handleMove = (index: number, delta: -1 | 1) => {
    const target = index + delta;
    if (target < 0 || target >= rules.length) return;
    const next = [...rules];
    const [item] = next.splice(index, 1);
    next.splice(target, 0, item);
    persist(next, "已调整规则匹配优先级");
  };

  const handleDelete = (id: string) => {
    persist(
      rules.filter((r) => r.id !== id),
      "已删除路由规则"
    );
  };

  return (
    <div className="flex-1 min-h-0 flex flex-col">
      {/* 新建规则表单 */}
      <div className="p-4 border-b border-[#1f293d] bg-[#141b2a] space-y-2.5 shrink-0 text-[12px]">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 font-semibold text-[#e6edf3] text-[13px]">
            <GitBranch className="w-4 h-4 text-purple-400" />
            <span>桌面端智能规则路由（按顺序自上而下匹配第一条命中规则）</span>
          </div>
          <span className="text-[11px] text-[#7c8ba4]">
            未命中任何规则的消息将按转发任务默认目标处理
          </span>
        </div>

        <div className="grid grid-cols-4 gap-2">
          <input
            type="text"
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="规则名称（如: 大视频归档 / 跳过广告）"
            className="h-8 px-2.5 rounded-lg bg-[#0e131e] border border-[#27344d] text-[#e6edf3] placeholder-[#5e6e8a] focus:outline-none focus:border-purple-500"
          />
          <input
            type="text"
            value={keyword}
            onChange={(e) => setKeyword(e.target.value)}
            placeholder="文件名/正文关键词（可选）"
            className="h-8 px-2.5 rounded-lg bg-[#0e131e] border border-[#27344d] text-[#e6edf3] placeholder-[#5e6e8a] focus:outline-none focus:border-purple-500"
          />
          <input
            type="text"
            value={extensions}
            onChange={(e) => setExtensions(e.target.value)}
            placeholder="扩展名如 mp4,mkv,zip（可选）"
            className="h-8 px-2.5 rounded-lg bg-[#0e131e] border border-[#27344d] text-[#e6edf3] placeholder-[#5e6e8a] focus:outline-none focus:border-purple-500"
          />
          <div className="flex items-center gap-1">
            <input
              type="number"
              min={0}
              value={minMb}
              onChange={(e) => setMinMb(e.target.value)}
              placeholder="最小 MB"
              className="w-full h-8 px-2 rounded-lg bg-[#0e131e] border border-[#27344d] text-[#e6edf3] placeholder-[#5e6e8a] focus:outline-none focus:border-purple-500"
            />
            <span className="text-[#5e6e8a]">-</span>
            <input
              type="number"
              min={0}
              value={maxMb}
              onChange={(e) => setMaxMb(e.target.value)}
              placeholder="最大 MB"
              className="w-full h-8 px-2 rounded-lg bg-[#0e131e] border border-[#27344d] text-[#e6edf3] placeholder-[#5e6e8a] focus:outline-none focus:border-purple-500"
            />
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <span className="inline-flex items-center gap-1 text-[11.5px] text-[#8fa1be]">
            <Filter className="w-3.5 h-3.5 text-purple-400" />
            媒体类型:
          </span>
          {RULE_MEDIA_TYPES.map((opt) => {
            const active = mediaTypes.has(opt.id);
            return (
              <button
                key={opt.id}
                type="button"
                onClick={() => toggleType(opt.id)}
                className={`px-2 py-0.5 rounded-md text-[11px] border cursor-pointer ${
                  active
                    ? "bg-purple-500/20 border-purple-500 text-purple-200 font-medium"
                    : "bg-[#101622] border-[#25324a] text-[#8d9cb5] hover:text-white"
                }`}
              >
                {opt.label}
              </button>
            );
          })}

          <div className="flex-1" />

          <select
            value={action}
            onChange={(e) => setAction(e.target.value as "forward" | "skip")}
            className="h-8 px-2 rounded-lg bg-[#0e131e] border border-[#27344d] text-[#e6edf3]"
          >
            <option value="forward">命中后分流转发至 →</option>
            <option value="skip">命中后直接跳过（过滤广告）</option>
          </select>

          {action === "forward" && (
            <>
              <select
                value={targetPeer}
                onChange={(e) => setTargetPeer(e.target.value)}
                className="h-8 px-2 rounded-lg bg-[#0e131e] border border-[#27344d] text-[#e6edf3] max-w-[200px]"
              >
                <option value="me">收藏夹 (Saved Messages)</option>
                {dialogs
                  .filter((d) => d.dialogKind !== "saved")
                  .map((d) => (
                    <option key={d.peerId} value={String(d.peerId)}>
                      {d.title}
                    </option>
                  ))}
                <option value="__custom__">自定义 @username / ID...</option>
              </select>
              {targetPeer === "__custom__" && (
                <input
                  type="text"
                  value={customTarget}
                  onChange={(e) => setCustomTarget(e.target.value)}
                  placeholder="@target 或 -100..."
                  className="h-8 px-2 rounded-lg bg-[#0e131e] border border-[#27344d] text-[#e6edf3] w-[150px]"
                />
              )}
            </>
          )}

          <button
            type="button"
            disabled={saving}
            onClick={handleAddRule}
            className="h-8 px-3.5 rounded-lg bg-purple-600 hover:bg-purple-500 disabled:opacity-45 text-white font-medium inline-flex items-center gap-1 cursor-pointer shrink-0"
          >
            <Plus className="w-3.5 h-3.5" />
            添加规则
          </button>
        </div>

        {error && (
          <div className="px-3 py-1.5 rounded-lg bg-rose-500/15 border border-rose-500/35 text-rose-300 text-[12px]">
            {error}
          </div>
        )}
      </div>

      {/* 规则列表 */}
      <div className="flex-1 min-h-0 overflow-y-auto p-4 space-y-2.5">
        {rules.length === 0 ? (
          <div className="h-full flex flex-col items-center justify-center text-center text-[12.5px] text-[#6d7c96] gap-2">
            <GitBranch className="w-8 h-8 text-purple-400/50" />
            <div>尚未配置转发路由规则</div>
            <div className="text-[11.5px] text-[#5c6b86]">
              可按视频/文档/扩展名/关键词/体积自动将消息分流到不同归档频道，或自动跳过广告
            </div>
          </div>
        ) : (
          rules.map((rule, idx) => (
            <div
              key={rule.id}
              className={`rounded-xl border p-3 flex items-center justify-between gap-3 transition-colors ${
                rule.enabled
                  ? "bg-[#141c2c] border-[#263552]"
                  : "bg-[#111622] border-[#1d2638] opacity-60"
              }`}
            >
              <div className="min-w-0 space-y-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-[11px] font-mono px-1.5 py-0.5 rounded bg-[#1d273c] text-[#9fb2cf]">
                    #{idx + 1}
                  </span>
                  <span className="text-[13px] font-semibold text-[#eef3fb]">{rule.name}</span>
                  {rule.action === "skip" ? (
                    <span className="px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-300 border border-amber-500/30 text-[11px]">
                      动作: 跳过不转发
                    </span>
                  ) : (
                    <span className="px-2 py-0.5 rounded-full bg-purple-500/15 text-purple-200 border border-purple-500/35 text-[11px]">
                      分流 → {rule.targetTitle || rule.targetPeer}
                    </span>
                  )}
                </div>

                <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-[#8fa1be]">
                  <span>
                    类型:{" "}
                    {rule.mediaTypes.length > 0 ? rule.mediaTypes.join("/") : "全部"}
                  </span>
                  {rule.extensions.length > 0 && (
                    <span className="px-1.5 py-0.5 rounded bg-[#192338] text-[#bcd0f0]">
                      .{rule.extensions.join(" .")}
                    </span>
                  )}
                  {rule.keyword && (
                    <span className="px-1.5 py-0.5 rounded bg-[#192338] text-sky-300">
                      关键词: {rule.keyword}
                    </span>
                  )}
                  {(rule.minSizeBytes !== null || rule.maxSizeBytes !== null) && (
                    <span className="px-1.5 py-0.5 rounded bg-[#192338] text-emerald-300">
                      体积: {rule.minSizeBytes ? formatBytes(rule.minSizeBytes) : "0"} ~{" "}
                      {rule.maxSizeBytes ? formatBytes(rule.maxSizeBytes) : "∞"}
                    </span>
                  )}
                </div>
              </div>

              <div className="flex items-center gap-1.5 shrink-0">
                <button
                  type="button"
                  onClick={() => handleToggleRule(rule.id)}
                  className={`px-2.5 py-1 rounded-lg border text-[11.5px] cursor-pointer ${
                    rule.enabled
                      ? "bg-emerald-500/15 border-emerald-500/35 text-emerald-300"
                      : "bg-[#1a2233] border-[#29354d] text-[#8d9cb5]"
                  }`}
                >
                  {rule.enabled ? "已启用" : "已停用"}
                </button>
                <button
                  type="button"
                  disabled={idx === 0}
                  onClick={() => handleMove(idx, -1)}
                  title="提高优先级"
                  className="p-1.5 rounded-lg bg-[#192338] hover:bg-[#22304a] disabled:opacity-35 border border-[#283854] text-[#9fb0cc] cursor-pointer"
                >
                  <ArrowUp className="w-3.5 h-3.5" />
                </button>
                <button
                  type="button"
                  disabled={idx === rules.length - 1}
                  onClick={() => handleMove(idx, 1)}
                  title="降低优先级"
                  className="p-1.5 rounded-lg bg-[#192338] hover:bg-[#22304a] disabled:opacity-35 border border-[#283854] text-[#9fb0cc] cursor-pointer"
                >
                  <ArrowDown className="w-3.5 h-3.5" />
                </button>
                <button
                  type="button"
                  onClick={() => handleDelete(rule.id)}
                  title="删除规则"
                  className="p-1.5 rounded-lg bg-[#192338] hover:bg-rose-500/20 border border-[#283854] hover:border-rose-500/40 text-[#9fb0cc] hover:text-rose-300 cursor-pointer"
                >
                  <Trash2 className="w-3.5 h-3.5" />
                </button>
              </div>
            </div>
          ))
        )}
      </div>
    </div>
  );
};
