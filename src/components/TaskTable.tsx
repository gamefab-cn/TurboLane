import React from "react";
import {
  AlertTriangle,
  Archive,
  Check,
  FileCode2,
  Film,
  FolderCheck,
  FolderOpen,
  HardDrive,
  Loader2,
  Magnet,
  Music,
  RefreshCw,
  Send,
  ShieldCheck,
  SlidersHorizontal,
  Trash2,
} from "lucide-react";
import type { DownloadTask } from "../types/download";
import {
  computePercent,
  formatBytes,
  formatEta,
  formatMediaQualityLabel,
  formatMediaSiteLabel,
  formatSpeed,
} from "../utils/format";

interface TaskTableProps {
  tasks: DownloadTask[];
  selectedTaskId: string | null;
  checkedIds: Set<string>;
  onSelectTask: (id: string) => void;
  onToggleCheck: (id: string) => void;
  onToggleCheckAll: () => void;
  onOpenFileSelection: (task: DownloadTask) => void;
  onOpenRefreshLink: (task: DownloadTask) => void;
  onOpenTaskFolder: (task: DownloadTask) => void;
  onOpenTaskFile: (task: DownloadTask) => void;
  onRetryTask?: (task: DownloadTask) => void;
  onDeleteTask: (task: DownloadTask) => void;
}

function renderFileIcon(task: DownloadTask) {
  if (task.kind === "media") {
    return task.mediaAudioOnly ? (
      <Music className="w-4 h-4 text-emerald-400" />
    ) : (
      <Film className="w-4 h-4 text-sky-400" />
    );
  }
  if (task.kind === "telegram") {
    return <Send className="w-4 h-4 text-sky-400" />;
  }
  const lower = task.name.toLowerCase();
  if (lower.endsWith(".mkv") || lower.endsWith(".mp4") || lower.endsWith(".avi")) {
    return <Film className="w-4 h-4 text-[#8b98ae]" />;
  }
  if (lower.endsWith(".iso") || lower.endsWith(".dmg") || lower.endsWith(".img")) {
    return <HardDrive className="w-4 h-4 text-[#9fb2cf]" />;
  }
  if (lower.endsWith(".zip") || lower.endsWith(".tar.gz") || lower.endsWith(".7z") || lower.endsWith(".rar")) {
    return <Archive className="w-4 h-4 text-[#8b98ae]" />;
  }
  if (lower.endsWith(".exe") || lower.endsWith(".msi") || lower.endsWith(".deb") || lower.endsWith(".appimage")) {
    return <FileCode2 className="w-4 h-4 text-[#60a5fa]" />;
  }
  if (task.kind === "magnet" || task.kind === "torrent") {
    return <Magnet className="w-4 h-4 text-[#a78bfa]" />;
  }
  return <HardDrive className="w-4 h-4 text-[#8b98ae]" />;
}

function mediaSiteBadgeClass(site: string | null): string {
  switch ((site || "").toLowerCase()) {
    case "youtube":
      return "bg-rose-500/15 text-rose-300 border-rose-500/30";
    case "bilibili":
      return "bg-pink-500/15 text-pink-300 border-pink-500/30";
    case "douyin":
      return "bg-teal-500/15 text-teal-300 border-teal-500/30";
    case "x":
      return "bg-slate-400/15 text-slate-200 border-slate-400/30";
    default:
      return "bg-sky-500/15 text-sky-300 border-sky-500/30";
  }
}

function renderStatusBadge(task: DownloadTask) {
  switch (task.status) {
    case "completed":
      return (
        <span className="inline-flex items-center px-2.5 py-0.5 rounded-md text-[11.5px] font-medium bg-emerald-500/15 text-emerald-400 border border-emerald-500/25">
          已完成
        </span>
      );
    case "metadata_fetching":
      return (
        <span className="inline-flex items-center px-2.5 py-0.5 rounded-md text-[11.5px] font-medium bg-[#1e2638] text-[#9fb0cc] border border-[#2d3850]">
          {task.kind === "media" ? "解析音视频" : "DHT 获取中"}
        </span>
      );
    case "awaiting_file_selection":
      return (
        <span className="inline-flex items-center px-2.5 py-0.5 rounded-md text-[11.5px] font-medium bg-amber-500/15 text-amber-400 border border-amber-500/30">
          {task.kind === "media" ? "待选画质" : "待选文件"}
        </span>
      );
    case "need_refresh":
      return (
        <span className="inline-flex items-center gap-1 px-2.5 py-0.5 rounded-md text-[11.5px] font-medium bg-rose-500/15 text-rose-400 border border-rose-500/30">
          <AlertTriangle className="w-3 h-3" />
          链接过期
        </span>
      );
    case "error":
      return (
        <span
          title={task.errorMessage ?? "下载出错"}
          className="inline-flex items-center px-2.5 py-0.5 rounded-md text-[11.5px] font-medium bg-rose-500/15 text-rose-400 border border-rose-500/30"
        >
          出错
        </span>
      );
    case "paused":
      return (
        <span className="inline-flex items-center px-2.5 py-0.5 rounded-md text-[11.5px] font-medium bg-[#1d2434] text-[#8d9cb5] border border-[#2b354b]">
          已暂停
        </span>
      );
    default:
      if (task.kind === "media") {
        return (
          <span className="inline-flex items-center px-2.5 py-0.5 rounded-md text-[11.5px] font-medium bg-sky-500/15 text-sky-300 border border-sky-500/30">
            {formatMediaQualityLabel(task.mediaFormat, task.mediaAudioOnly)}
          </span>
        );
      }
      if (task.kind === "telegram") {
        return (
          <span className="inline-flex items-center px-2.5 py-0.5 rounded-md text-[11.5px] font-medium bg-sky-500/15 text-sky-300 border border-sky-500/30">
            TG ({task.activeThreads > 0 ? task.activeThreads : task.threads} 线程)
          </span>
        );
      }
      if (task.kind === "magnet" || task.kind === "torrent") {
        return (
          <span className="inline-flex items-center px-2.5 py-0.5 rounded-md text-[11.5px] font-medium bg-[#1d2638] text-[#9cb0cf] border border-[#2d3a54]">
            BT ({task.peers} Peers)
          </span>
        );
      }
      return (
        <span className="inline-flex items-center px-2.5 py-0.5 rounded-md text-[11.5px] font-medium bg-[#1d2638] text-[#9cb0cf] border border-[#2d3a54]">
          {task.activeThreads > 0 ? task.activeThreads : task.threads} 线程
        </span>
      );
  }
}

export const TaskTable: React.FC<TaskTableProps> = ({
  tasks,
  selectedTaskId,
  checkedIds,
  onSelectTask,
  onToggleCheck,
  onToggleCheckAll,
  onOpenFileSelection,
  onOpenRefreshLink,
  onOpenTaskFolder,
  onOpenTaskFile,
  onRetryTask,
  onDeleteTask,
}) => {
  const allChecked = tasks.length > 0 && tasks.every((t) => checkedIds.has(t.id));

  return (
    <div className="rounded-xl bg-[#131925] border border-[#222c40] overflow-hidden flex flex-col">
      {/* 表头 */}
      <div className="grid grid-cols-[36px_minmax(190px,2.2fr)_88px_minmax(150px,1.5fr)_96px_118px_92px_64px] items-center px-3 py-2.5 text-[12px] font-medium text-[#7e8da8] border-b border-[#202a3d] bg-[#151c2a] select-none">
        <div className="flex justify-center">
          <button
            type="button"
            aria-label="全选任务"
            onClick={onToggleCheckAll}
            className={`w-4 h-4 rounded flex items-center justify-center border transition-colors cursor-pointer ${
              allChecked
                ? "bg-blue-500 border-blue-500 text-white"
                : "border-[#3a4761] bg-[#111722] hover:border-[#55678a]"
            }`}
          >
            {allChecked && <Check className="w-3 h-3 stroke-[3]" />}
          </button>
        </div>
        <div>文件名</div>
        <div>大小</div>
        <div>进度</div>
        <div>速度</div>
        <div>状态 / 线程</div>
        <div>剩余时间</div>
        <div className="text-right pr-1">操作</div>
      </div>

      {/* 任务行 */}
      <div className="divide-y divide-[#1c2434] max-h-[275px] overflow-y-auto">
        {tasks.length === 0 ? (
          <div className="py-12 text-center text-[13px] text-[#6d7c96]">
            暂无下载任务，点击左上角「新建任务」或「磁力链接」开始高速下载
          </div>
        ) : (
          tasks.map((task) => {
            const isSelected = task.id === selectedTaskId;
            const isChecked = checkedIds.has(task.id);
            const pct = computePercent(
              task.downloadedSize,
              task.totalSize,
              task.status
            );

            return (
              <div
                key={task.id}
                onClick={() => onSelectTask(task.id)}
                onDoubleClick={() => {
                  if (task.status === "completed") {
                    onOpenTaskFile(task);
                  }
                }}
                title={task.status === "completed" ? "双击打开文件" : undefined}
                className={`group grid grid-cols-[36px_minmax(190px,2.2fr)_88px_minmax(150px,1.5fr)_96px_118px_92px_64px] items-center px-3 py-3 text-[13px] transition-colors cursor-pointer select-none ${
                  isSelected
                    ? "bg-[#192438] shadow-[inset_0_0_0_1px_rgba(59,130,246,0.65)]"
                    : "hover:bg-[#171e2d]"
                }`}
              >
                {/* 复选框 */}
                <div
                  className="flex justify-center"
                  onClick={(e) => {
                    e.stopPropagation();
                    onToggleCheck(task.id);
                  }}
                  onDoubleClick={(e) => e.stopPropagation()}
                >
                  <button
                    type="button"
                    aria-label={`选择 ${task.name}`}
                    className={`w-4 h-4 rounded flex items-center justify-center border transition-colors cursor-pointer ${
                      isChecked
                        ? "bg-blue-500 border-blue-500 text-white"
                        : "border-[#3a4761] bg-[#111722] hover:border-[#55678a]"
                    }`}
                  >
                    {isChecked && <Check className="w-3 h-3 stroke-[3]" />}
                  </button>
                </div>

                {/* 文件名 */}
                <div className="flex items-center gap-2.5 min-w-0 pr-3">
                  <div className="w-6 h-6 rounded-md bg-[#1d2536] border border-[#2a354d] flex items-center justify-center shrink-0">
                    {renderFileIcon(task)}
                  </div>
                  <span
                    className="truncate text-[#e6edf3] font-medium"
                    title={
                      task.status === "completed"
                        ? `${task.name}（双击打开）`
                        : task.name
                    }
                  >
                    {task.name}
                  </span>
                  {task.kind === "media" && task.mediaSite && (
                    <span
                      className={`inline-flex items-center px-1.5 py-0.5 text-[10px] font-semibold rounded border shrink-0 ${mediaSiteBadgeClass(
                        task.mediaSite
                      )}`}
                    >
                      {formatMediaSiteLabel(task.mediaSite)}
                    </span>
                  )}
                  {task.isPrivate && (
                    <span
                      title="私有种子（PT）：已自动禁用 DHT/PEX/LSD"
                      className="inline-flex items-center gap-0.5 px-1.5 py-0.5 text-[10px] font-semibold rounded bg-amber-500/15 text-amber-300 border border-amber-500/30 shrink-0"
                    >
                      <ShieldCheck className="w-3 h-3" />
                      PT
                    </span>
                  )}
                </div>

                {/* 大小 */}
                <div className="text-[#c1cde0] tabular-nums text-[12.5px]">
                  {formatBytes(task.totalSize)}
                </div>

                {/* 进度 */}
                <div className="pr-4">
                  {task.status === "metadata_fetching" ? (
                    <div className="flex items-center gap-1.5 text-[12px] text-[#95a6c2]">
                      <Loader2 className="w-3.5 h-3.5 animate-spin text-blue-400" />
                      <span>{task.kind === "media" ? "解析音视频轨道" : "解析元数据"}</span>
                    </div>
                  ) : task.status === "awaiting_file_selection" ? (
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        onOpenFileSelection(task);
                      }}
                      className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md text-[11.5px] font-medium bg-amber-500/20 text-amber-300 hover:bg-amber-500/30 border border-amber-500/40 cursor-pointer"
                    >
                      {task.kind === "media" ? (
                        <>
                          <SlidersHorizontal className="w-3.5 h-3.5" />
                          选择画质 ({task.mediaFormats.length})
                        </>
                      ) : (
                        <>
                          <FolderCheck className="w-3.5 h-3.5" />
                          勾选文件 ({task.files.length})
                        </>
                      )}
                    </button>
                  ) : task.status === "need_refresh" ? (
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        onOpenRefreshLink(task);
                      }}
                      className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md text-[11.5px] font-medium bg-rose-500/20 text-rose-300 hover:bg-rose-500/30 border border-rose-500/40 cursor-pointer"
                    >
                      <RefreshCw className="w-3 h-3" />
                      刷新链接续传
                    </button>
                  ) : (
                    <div className="flex items-center gap-2.5">
                      <div className="flex-1 h-1.5 rounded-full bg-[#253047] overflow-hidden">
                        <div
                          className={`h-full rounded-full transition-all duration-300 ${
                            task.status === "completed"
                              ? "bg-emerald-400"
                              : task.kind === "media"
                              ? "bg-gradient-to-r from-[#0ea5e9] to-[#34d399]"
                              : task.kind === "magnet" || task.kind === "torrent"
                              ? "bg-[#63789b]"
                              : "bg-gradient-to-r from-[#2563eb] to-[#38bdf8]"
                          }`}
                          style={{ width: `${pct}%` }}
                        />
                      </div>
                      <span className="text-[12px] text-[#b4c1d6] tabular-nums w-9 text-right">
                        {pct}%
                      </span>
                    </div>
                  )}
                </div>

                {/* 速度 */}
                <div className="text-[#d6e0f0] tabular-nums text-[12.5px]">
                  {task.status === "downloading"
                    ? formatSpeed(task.downloadSpeed)
                    : "--"}
                </div>

                {/* 状态 / 线程 */}
                <div>{renderStatusBadge(task)}</div>

                {/* 剩余时间 */}
                <div className="text-[#9fb0cc] tabular-nums text-[12.5px]">
                  {formatEta(task.etaSeconds, task.status)}
                </div>

                {/* 快捷操作：出错重试 + 打开所在文件夹 + 移除任务 */}
                <div
                  className="flex items-center justify-end gap-1"
                  onDoubleClick={(e) => e.stopPropagation()}
                >
                  {task.status === "error" && onRetryTask && (
                    <button
                      type="button"
                      title="重新尝试下载此任务"
                      onClick={(e) => {
                        e.stopPropagation();
                        onRetryTask(task);
                      }}
                      className="p-1 rounded hover:bg-sky-500/20 text-sky-400 hover:text-sky-300 transition-all cursor-pointer"
                    >
                      <RefreshCw className="w-3.5 h-3.5" />
                    </button>
                  )}
                  <button
                    type="button"
                    title="打开文件所在文件夹"
                    onClick={(e) => {
                      e.stopPropagation();
                      onOpenTaskFolder(task);
                    }}
                    className={`p-1 rounded hover:bg-blue-500/15 text-[#7a89a6] hover:text-blue-400 transition-all cursor-pointer ${
                      task.status === "completed" || isSelected
                        ? "opacity-100"
                        : "opacity-0 group-hover:opacity-100"
                    }`}
                  >
                    <FolderOpen className="w-3.5 h-3.5" />
                  </button>
                  <button
                    type="button"
                    title="移除任务"
                    onClick={(e) => {
                      e.stopPropagation();
                      onDeleteTask(task);
                    }}
                    className="opacity-0 group-hover:opacity-100 p-1 rounded hover:bg-rose-500/15 text-[#7a89a6] hover:text-rose-400 transition-all cursor-pointer"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
            );
          })
        )}
      </div>
    </div>
  );
};
