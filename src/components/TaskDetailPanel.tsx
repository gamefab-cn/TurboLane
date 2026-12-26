import React, { useMemo, useState } from "react";
import {
  AlertTriangle,
  Check,
  Copy,
  FileDown,
  FolderOpen,
  HardDrive,
  Radio,
  RefreshCw,
  ShieldCheck,
} from "lucide-react";
import type {
  AppSettings,
  ChunkCellState,
  DownloadTask,
  GlobalTelemetry,
} from "../types/download";
import {
  formatBytes,
  formatDuration,
  formatMediaQualityLabel,
  formatMediaSiteLabel,
  formatSpeedZero,
} from "../utils/format";

type DetailTab = "chunks" | "buffer" | "files" | "tracker";

interface TaskDetailPanelProps {
  task: DownloadTask | null;
  telemetry: GlobalTelemetry;
  settings: AppSettings;
  onOpenTaskFolder: (task: DownloadTask) => void;
  onRetryTask?: (task: DownloadTask) => void;
  onConfirmBtFiles: (
    taskId: string,
    selectedIndices: number[],
    sequential: boolean
  ) => void;
}

const CELL_STYLES: Record<ChunkCellState, string> = {
  flushed: "bg-[#17b26a]",
  downloading: "bg-[#3b82f6]",
  buffered: "bg-[#f59e0b]",
  pending: "bg-[#242e42]",
};

function buildSmoothPath(points: { x: number; y: number }[]): string {
  if (points.length === 0) return "";
  if (points.length === 1) return `M ${points[0].x} ${points[0].y}`;
  let d = `M ${points[0].x} ${points[0].y}`;
  for (let i = 0; i < points.length - 1; i++) {
    const p0 = points[i];
    const p1 = points[i + 1];
    const cx = (p0.x + p1.x) / 2;
    d += ` C ${cx} ${p0.y}, ${cx} ${p1.y}, ${p1.x} ${p1.y}`;
  }
  return d;
}

export const TaskDetailPanel: React.FC<TaskDetailPanelProps> = ({
  task,
  telemetry,
  settings,
  onOpenTaskFolder,
  onRetryTask,
  onConfirmBtFiles,
}) => {
  const [activeTab, setActiveTab] = useState<DetailTab>("chunks");
  const [copiedHash, setCopiedHash] = useState(false);

  const cells: ChunkCellState[] = useMemo(() => {
    if (!task) return Array.from({ length: 100 }, () => "pending");
    if (task.chunkMap && task.chunkMap.length === 100) return task.chunkMap;
    return Array.from({ length: 100 }, () =>
      task.status === "completed" ? "flushed" : "pending"
    );
  }, [task]);

  const chartData = useMemo(() => {
    const raw =
      task && task.speedHistory.length > 1
        ? task.speedHistory
        : [0, 0, 0, 0, 0, 0, 0, 0];
    const mbps = raw.map((bps) => bps / (1024 * 1024));
    const peak = Math.max(...mbps, 1);
    const yMax = Math.max(10, Math.ceil(peak / 10) * 10);
    const width = 360;
    const height = 148;
    const padLeft = 48;
    const padRight = 14;
    const padTop = 18;
    const padBottom = 14;
    const plotW = width - padLeft - padRight;
    const plotH = height - padTop - padBottom;

    const pts = mbps.map((val, idx) => ({
      x: padLeft + (idx / Math.max(1, mbps.length - 1)) * plotW,
      y: padTop + plotH - (Math.min(val, yMax) / yMax) * plotH,
    }));

    const line = buildSmoothPath(pts);
    const area =
      pts.length > 1
        ? `${line} L ${pts[pts.length - 1].x} ${padTop + plotH} L ${pts[0].x} ${
            padTop + plotH
          } Z`
        : "";
    const lastPt = pts[pts.length - 1] ?? { x: padLeft, y: padTop + plotH };
    const ticks = [yMax, Math.round(yMax * 0.75), Math.round(yMax * 0.5), Math.round(yMax * 0.25), 0];

    return { width, height, padLeft, padTop, plotH, line, area, lastPt, ticks, yMax };
  }, [task]);

  if (!task) {
    return (
      <div className="flex-1 rounded-xl bg-[#131925] border border-[#222c40] flex items-center justify-center text-[13px] text-[#6d7c96]">
        选择一个任务以查看分块进度、内存缓冲、文件列表与 Tracker 详情
      </div>
    );
  }

  const tabs: { id: DetailTab; label: string }[] = [
    { id: "chunks", label: "分块进度" },
    { id: "buffer", label: "内存缓冲" },
    { id: "files", label: "文件列表" },
    { id: "tracker", label: "Tracker" },
  ];

  const handleCopyHash = () => {
    if (!task.infoHash) return;
    navigator.clipboard?.writeText(task.infoHash).catch(() => {});
    setCopiedHash(true);
    setTimeout(() => setCopiedHash(false), 1500);
  };

  return (
    <div className="flex-1 min-h-0 flex flex-col pt-1">
      {/* 选中任务文件名标题 */}
      <div className="flex items-center justify-between gap-3 mb-2 px-0.5">
        <div className="flex items-center gap-2 min-w-0">
          <FileDown className="w-4 h-4 text-[#8fa1be] shrink-0" />
          <span className="text-[14px] font-semibold text-[#e6edf3] truncate">
            {task.name}
          </span>
          {task.isPrivate && (
            <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-[11px] bg-amber-500/15 text-amber-300 border border-amber-500/30">
              <ShieldCheck className="w-3 h-3" />
              PT 保护模式
            </span>
          )}
        </div>
        <div className="flex items-center gap-2 shrink-0">
          <span
            className="text-[12px] text-[#7c8ba4] truncate max-w-[260px]"
            title={task.savePath}
          >
            保存至: {task.saveDir}
          </span>
          <button
            type="button"
            onClick={() => onOpenTaskFolder(task)}
            title="打开文件所在文件夹"
            className="inline-flex items-center gap-1 px-2.5 py-1 rounded-md bg-[#182235] hover:bg-[#22314d] border border-[#2a3956] text-[11.5px] font-medium text-[#cfe0fb] transition-colors cursor-pointer"
          >
            <FolderOpen className="w-3.5 h-3.5 text-blue-400" />
            打开文件夹
          </button>
        </div>
      </div>

      {/* 错误诊断条（任务出错时直接在顶部醒目展示原因与一键重试，无需切换 Tab） */}
      {(task.status === "error" || task.errorMessage) && (
        <div className="mb-2.5 px-3 py-2 rounded-lg bg-rose-500/12 border border-rose-500/35 flex items-start justify-between gap-3 text-[12px]">
          <div className="flex items-start gap-2 min-w-0 text-rose-200 leading-relaxed">
            <AlertTriangle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
            <span className="break-all select-text">
              {task.errorMessage || "任务下载失败，请检查网络、代理或工具链配置后重试"}
            </span>
          </div>
          {onRetryTask && (
            <button
              type="button"
              onClick={() => onRetryTask(task)}
              className="px-2.5 py-1 rounded-md bg-rose-500/20 hover:bg-rose-500/35 border border-rose-400/40 text-rose-100 text-[11.5px] font-medium inline-flex items-center gap-1 shrink-0 cursor-pointer"
            >
              <RefreshCw className="w-3 h-3" />
              立即重试
            </button>
          )}
        </div>
      )}

      {/* 标签页切换 */}
      <div className="flex items-center gap-6 border-b border-[#202a3d] mb-3 px-0.5 select-none">
        {tabs.map((tab) => {
          const active = activeTab === tab.id;
          return (
            <button
              key={tab.id}
              type="button"
              onClick={() => setActiveTab(tab.id)}
              className={`pb-2.5 text-[13px] font-medium transition-colors relative cursor-pointer ${
                active ? "text-[#60a5fa]" : "text-[#8392ac] hover:text-[#d5dfef]"
              }`}
            >
              {tab.label}
              {active && (
                <span className="absolute left-0 right-0 -bottom-[1px] h-[2px] bg-[#3b82f6] rounded-full" />
              )}
            </button>
          );
        })}
      </div>

      {/* Tab 1: 分块进度（20x5 网格 + 实时速度曲线，高保真复刻原型图） */}
      {activeTab === "chunks" && (
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-3 flex-1 min-h-0">
          {/* 左侧：100 格分块图 */}
          <div className="rounded-xl bg-[#131925] border border-[#222c40] p-4 flex flex-col justify-between">
            <div className="grid grid-cols-20 gap-1.5">
              {cells.map((state, idx) => (
                <div
                  key={idx}
                  title={`分块 #${idx + 1}: ${
                    state === "flushed"
                      ? "已落盘"
                      : state === "downloading"
                      ? "下载中"
                      : state === "buffered"
                      ? "缓冲中"
                      : "待下载"
                  }`}
                  className={`h-3.5 rounded-[3px] transition-colors duration-300 ${CELL_STYLES[state]}`}
                />
              ))}
            </div>

            <div className="mt-3 space-y-2">
              {/* 图例 */}
              <div className="flex items-center gap-4 text-[11.5px] text-[#8c9bb5]">
                <span className="flex items-center gap-1.5">
                  <span className="w-2.5 h-2.5 rounded-[2px] bg-[#17b26a]" />
                  已落盘
                </span>
                <span className="flex items-center gap-1.5">
                  <span className="w-2.5 h-2.5 rounded-[2px] bg-[#3b82f6]" />
                  下载中
                </span>
                <span className="flex items-center gap-1.5">
                  <span className="w-2.5 h-2.5 rounded-[2px] bg-[#f59e0b]" />
                  缓冲中
                </span>
                <span className="flex items-center gap-1.5">
                  <span className="w-2.5 h-2.5 rounded-[2px] bg-[#242e42]" />
                  待下载
                </span>
              </div>

              {/* 底部指标摘要 */}
              <div className="text-[12px] text-[#98a8c2] tabular-nums">
                {task.kind === "http" || task.kind === "telegram"
                  ? `${task.activeThreads > 0 ? task.activeThreads : task.threads} 活跃线程${
                      task.kind === "telegram" && task.etag ? ` (${task.etag})` : ""
                    }`
                  : task.kind === "media"
                  ? `yt-dlp · ${formatMediaSiteLabel(task.mediaSite)} · ${formatMediaQualityLabel(
                      task.mediaFormat,
                      task.mediaAudioOnly
                    )}`
                  : `${task.peers} 活跃节点`}
                <span className="mx-2 text-[#3c4a63]">|</span>
                分块大小: {task.kind === "telegram" ? "512KB" : `${settings.blockSizeMb}MB`}
                <span className="mx-2 text-[#3c4a63]">|</span>
                异步磁盘写入:{" "}
                {formatSpeedZero(
                  task.diskWriteSpeed > 0
                    ? task.diskWriteSpeed
                    : telemetry.diskWriteSpeed
                )}
              </div>
            </div>
          </div>

          {/* 右侧：实时速率曲线 */}
          <div className="rounded-xl bg-[#131925] border border-[#222c40] p-4 flex flex-col justify-between relative overflow-hidden">
            <div className="flex items-center justify-end mb-1">
              <span className="px-2.5 py-0.5 rounded-md bg-[#1c263b] border border-[#2f4062] text-[12px] font-semibold text-[#e6edf3] tabular-nums">
                {formatSpeedZero(task.downloadSpeed)}
              </span>
            </div>

            <svg
              viewBox={`0 0 ${chartData.width} ${chartData.height}`}
              className="w-full h-[145px] overflow-visible"
              preserveAspectRatio="none"
            >
              <defs>
                <linearGradient id="speed-area-grad" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stopColor="#3b82f6" stopOpacity="0.32" />
                  <stop offset="100%" stopColor="#3b82f6" stopOpacity="0.0" />
                </linearGradient>
              </defs>

              {/* 网格与 Y 轴标签 */}
              {chartData.ticks.map((val, i) => {
                const y =
                  chartData.padTop +
                  (i / (chartData.ticks.length - 1)) * chartData.plotH;
                return (
                  <g key={i}>
                    <line
                      x1={chartData.padLeft}
                      y1={y}
                      x2={chartData.width - 10}
                      y2={y}
                      stroke="#1f293d"
                      strokeWidth="1"
                    />
                    <text
                      x={chartData.padLeft - 8}
                      y={y + 3.5}
                      textAnchor="end"
                      fill="#7c8ba4"
                      fontSize="10"
                    >
                      {val} MB/s
                    </text>
                  </g>
                );
              })}

              {/* 渐变面积 */}
              {chartData.area && (
                <path d={chartData.area} fill="url(#speed-area-grad)" />
              )}

              {/* 平滑折线 */}
              {chartData.line && (
                <path
                  d={chartData.line}
                  fill="none"
                  stroke="#3b82f6"
                  strokeWidth="2.4"
                  strokeLinecap="round"
                />
              )}

              {/* 当前终点光点 */}
              <circle
                cx={chartData.lastPt.x}
                cy={chartData.lastPt.y}
                r="4"
                fill="#60a5fa"
                stroke="#0f172a"
                strokeWidth="2"
              />
            </svg>
          </div>
        </div>
      )}

      {/* Tab 2: 内存缓冲与分片明细 */}
      {activeTab === "buffer" && (
        <div className="rounded-xl bg-[#131925] border border-[#222c40] p-4 flex-1 min-h-0 overflow-y-auto space-y-3">
          <div className="grid grid-cols-4 gap-3">
            <div className="rounded-lg bg-[#171f30] border border-[#243047] p-3">
              <div className="text-[11.5px] text-[#7e8da8]">当前任务缓冲</div>
              <div className="text-[15px] font-semibold text-amber-400 mt-1 tabular-nums">
                {formatBytes(task.bufferedBytes)}
              </div>
            </div>
            <div className="rounded-lg bg-[#171f30] border border-[#243047] p-3">
              <div className="text-[11.5px] text-[#7e8da8]">全局缓冲池占用</div>
              <div className="text-[15px] font-semibold text-blue-400 mt-1 tabular-nums">
                {formatBytes(telemetry.bufferUsedBytes)} /{" "}
                {formatBytes(telemetry.bufferCapacityBytes)}
              </div>
            </div>
            <div className="rounded-lg bg-[#171f30] border border-[#243047] p-3">
              <div className="text-[11.5px] text-[#7e8da8]">活跃缓冲块 / 刷盘队列</div>
              <div className="text-[15px] font-semibold text-[#e6edf3] mt-1 tabular-nums">
                {telemetry.bufferActiveBlocks} 块 / {telemetry.bufferPendingFlushes} 待写
              </div>
            </div>
            <div className="rounded-lg bg-[#171f30] border border-[#243047] p-3">
              <div className="text-[11.5px] text-[#7e8da8]">累计异步落盘</div>
              <div className="text-[15px] font-semibold text-emerald-400 mt-1 tabular-nums">
                {formatBytes(telemetry.totalFlushedBytes)}
              </div>
            </div>
          </div>

          {task.segments.length > 0 && (
            <div>
              <div className="text-[12px] font-medium text-[#9fb0cc] mb-2">
                动态工作窃取分片表（{task.segments.length} 个分片）
              </div>
              <div className="grid grid-cols-2 gap-2">
                {task.segments.map((seg) => {
                  const len = Math.max(1, seg.end - seg.start + 1);
                  const done = seg.completed
                    ? len
                    : Math.min(len, Math.max(0, seg.current - seg.start));
                  const pct = Math.round((done / len) * 100);
                  return (
                    <div
                      key={seg.id}
                      className="rounded-lg bg-[#161e2e] border border-[#232f45] px-3 py-2 text-[11.5px]"
                    >
                      <div className="flex justify-between text-[#c5d0e3] mb-1 tabular-nums">
                        <span>分片 #{seg.id}</span>
                        <span>
                          {pct}% · {seg.completed ? "已落盘" : formatSpeedZero(seg.speedBps)}
                        </span>
                      </div>
                      <div className="h-1 rounded-full bg-[#243047] overflow-hidden">
                        <div
                          className={`h-full ${
                            seg.completed ? "bg-emerald-400" : "bg-blue-500"
                          }`}
                          style={{ width: `${pct}%` }}
                        />
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          )}
        </div>
      )}

      {/* Tab 3: 文件列表（支持 HTTP / 在线音视频 / BT 文件勾选与边下边播） */}
      {activeTab === "files" && (
        <div className="rounded-xl bg-[#131925] border border-[#222c40] p-4 flex-1 min-h-0 overflow-y-auto">
          {task.kind === "http" || task.kind === "telegram" ? (
            <div className="space-y-2.5 text-[12.5px]">
              <div className="flex items-center gap-2 text-[#e6edf3]">
                <HardDrive className="w-4 h-4 text-blue-400" />
                <span className="font-medium">{task.savePath}</span>
              </div>
              <div className="grid grid-cols-2 gap-2 text-[#8d9cb5] pt-1">
                <div>
                  协议模式:{" "}
                  {task.kind === "telegram"
                    ? `Telegram MTProto 多 DC 并发 (${task.etag || "DC"})`
                    : task.supportsRange
                    ? "HTTP Range 206 断点续传"
                    : "HTTP 单流"}
                </div>
                <div>{task.kind === "telegram" ? `数据中心: ${task.etag || "--"}` : `ETag: ${task.etag || "--"}`}</div>
                <div>Last-Modified: {task.lastModified || "--"}</div>
                <div className="truncate" title={task.url}>
                  源地址: {task.url}
                </div>
              </div>
            </div>
          ) : task.kind === "media" ? (
            <div className="space-y-2.5 text-[12.5px]">
              <div className="flex items-center gap-2 text-[#e6edf3]">
                <HardDrive className="w-4 h-4 text-sky-400" />
                <span className="font-medium truncate" title={task.savePath}>
                  {task.savePath}
                </span>
              </div>
              <div className="grid grid-cols-2 gap-2 text-[#8d9cb5] pt-1">
                <div>平台来源: {formatMediaSiteLabel(task.mediaSite)}</div>
                <div>
                  画质 / 音轨: {formatMediaQualityLabel(task.mediaFormat, task.mediaAudioOnly)}
                </div>
                <div>时长: {formatDuration(task.mediaDuration)}</div>
                <div>已探测轨道数: {task.mediaFormats.length || "自动匹配"}</div>
                <div className="col-span-2 truncate" title={task.url}>
                  视频页面: {task.url}
                </div>
                {task.errorMessage && (
                  <div className="col-span-2 text-rose-400">
                    错误详情: {task.errorMessage}
                  </div>
                )}
              </div>
            </div>
          ) : task.files.length === 0 ? (
            <div className="text-[12.5px] text-[#7c8ba4]">
              正在通过 DHT / Tracker 拉取种子元数据文件清单...
            </div>
          ) : (
            <BtInlineFileList
              task={task}
              onApply={(indices, seq) => onConfirmBtFiles(task.id, indices, seq)}
            />
          )}
        </div>
      )}

      {/* Tab 4: Tracker & DHT/PT 状态 */}
      {activeTab === "tracker" && (
        <div className="rounded-xl bg-[#131925] border border-[#222c40] p-4 flex-1 min-h-0 overflow-y-auto space-y-3">
          <div className="flex flex-wrap items-center gap-3 text-[12px]">
            <span className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md bg-[#182133] border border-[#27344d] text-[#c5d0e3]">
              <Radio className="w-3.5 h-3.5 text-emerald-400" />
              DHT 节点: {task.isPrivate ? "已禁用 (PT保护)" : telemetry.dhtNodes}
            </span>
            <span className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md bg-[#182133] border border-[#27344d] text-[#c5d0e3]">
              PEX / LSD: {task.isPrivate ? "已自动禁用" : "已启用"}
            </span>
            {task.infoHash && (
              <button
                type="button"
                onClick={handleCopyHash}
                className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md bg-[#182133] border border-[#27344d] text-[#9fb2cf] hover:text-white cursor-pointer"
              >
                <span className="font-mono text-[11px]">
                  InfoHash: {task.infoHash}
                </span>
                {copiedHash ? (
                  <Check className="w-3.5 h-3.5 text-emerald-400" />
                ) : (
                  <Copy className="w-3.5 h-3.5" />
                )}
              </button>
            )}
          </div>

          {task.trackers.length === 0 ? (
            <div className="text-[12px] text-[#7c8ba4]">
              {task.kind === "http"
                ? "HTTP 多线程任务不使用 BitTorrent Tracker。"
                : task.kind === "media"
                ? "在线音视频任务由 yt-dlp + FFmpeg 引擎解析并下载。"
                : task.kind === "telegram"
                ? "Telegram MTProto 任务通过多 DC 并发连接下载，不使用 BitTorrent Tracker。"
                : "当前种子主要通过 DHT / PEX 发现节点，暂无显式 Tracker 条目。"}
            </div>
          ) : (
            <div className="divide-y divide-[#1f293c] border border-[#232f45] rounded-lg overflow-hidden">
              {task.trackers.map((tr, idx) => (
                <div
                  key={idx}
                  className="flex items-center justify-between px-3 py-2 text-[12px] bg-[#161e2e]"
                >
                  <span className="font-mono text-[#c5d0e3] truncate pr-4">
                    {tr.url}
                  </span>
                  <span className="text-[#8899b5] shrink-0">
                    {tr.status} · {tr.peers} Peers
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
};

const BtInlineFileList: React.FC<{
  task: DownloadTask;
  onApply: (indices: number[], sequential: boolean) => void;
}> = ({ task, onApply }) => {
  const [selected, setSelected] = useState<Set<number>>(
    () => new Set(task.files.filter((f) => f.selected).map((f) => f.index))
  );
  const [sequential, setSequential] = useState(task.sequential);

  const toggle = (idx: number) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(idx)) next.delete(idx);
      else next.add(idx);
      return next;
    });
  };

  return (
    <div className="space-y-2.5">
      <div className="flex items-center justify-between">
        <label className="flex items-center gap-2 text-[12px] text-[#b9c6db] cursor-pointer">
          <input
            type="checkbox"
            checked={sequential}
            onChange={(e) => setSequential(e.target.checked)}
            className="accent-blue-500"
          />
          <span>顺序下载优先（边下边播）</span>
        </label>
        <button
          type="button"
          onClick={() => onApply(Array.from(selected), sequential)}
          className="px-3 py-1 rounded-md text-[12px] font-medium bg-blue-600 hover:bg-blue-500 text-white cursor-pointer"
        >
          应用勾选 ({selected.size}/{task.files.length})
        </button>
      </div>
      <div className="space-y-1.5">
        {task.files.map((f) => {
          const pct =
            f.size > 0 ? Math.min(100, Math.round((f.downloaded / f.size) * 100)) : 0;
          return (
            <label
              key={f.index}
              className="flex items-center justify-between gap-3 px-2.5 py-1.5 rounded-lg bg-[#161e2e] border border-[#222d43] text-[12px] cursor-pointer hover:border-[#324363]"
            >
              <div className="flex items-center gap-2 min-w-0">
                <input
                  type="checkbox"
                  checked={selected.has(f.index)}
                  onChange={() => toggle(f.index)}
                  className="accent-blue-500"
                />
                <span className="truncate text-[#dce5f4]">{f.path}</span>
              </div>
              <div className="flex items-center gap-3 shrink-0 text-[#8b9bb5] tabular-nums">
                <span>{pct}%</span>
                <span>{formatBytes(f.size)}</span>
              </div>
            </label>
          );
        })}
      </div>
    </div>
  );
};
