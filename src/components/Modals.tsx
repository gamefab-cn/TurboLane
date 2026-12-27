import React, { useEffect, useState } from "react";
import {
  CheckCircle2,
  Download,
  ExternalLink,
  Film,
  FolderOpen,
  Globe,
  Loader2,
  Magnet,
  Music,
  RefreshCw,
  Search,
  Send,
  Settings,
  SlidersHorizontal,
  Upload,
  X,
} from "lucide-react";
import { getVersion } from "@tauri-apps/api/app";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import type {
  AppSettings,
  AppUpdateInfo,
  DownloadTask,
  MediaProbeResult,
  MediaToolchainStatus,
} from "../types/download";
import { api, isTauriRuntime } from "../api/tauri";
import {
  formatBytes,
  formatDuration,
  formatMediaSiteLabel,
} from "../utils/format";

const QUALITY_PRESETS: {
  id: string;
  label: string;
  audioOnly: boolean;
}[] = [
  { id: "best", label: "最高画质", audioOnly: false },
  { id: "2160", label: "4K 2160P", audioOnly: false },
  { id: "1080", label: "1080P HD", audioOnly: false },
  { id: "720", label: "720P", audioOnly: false },
  { id: "audio_m4a", label: "仅音频 M4A", audioOnly: true },
  { id: "audio_mp3", label: "仅音频 MP3", audioOnly: true },
];

interface NewTaskModalProps {
  initialMode: "http" | "media" | "magnet" | "telegram";
  defaultDir: string;
  defaultThreads: number;
  defaultQuality: string;
  mediaToolchain: MediaToolchainStatus;
  onInstallYtdlp: () => Promise<void>;
  defaultTgThreads: number;
  tgAuthorized: boolean;
  onOpenTelegramLogin: () => void;
  onOpenTelegramExplorer?: () => void;
  onClose: () => void;
  onSubmitHttp: (payload: {
    url: string;
    filename?: string;
    saveDir?: string;
    threads: number;
    headers?: Record<string, string>;
  }) => Promise<void>;
  onSubmitMedia: (payload: {
    url: string;
    title?: string;
    saveDir?: string;
    mediaSite?: string;
    formatSelector?: string;
    audioOnly: boolean;
    headers?: Record<string, string>;
  }) => Promise<void>;
  onSubmitMagnet: (payload: {
    magnet: string;
    saveDir?: string;
    sequential: boolean;
  }) => Promise<void>;
  onSubmitTorrentFile: (payload: {
    filePath: string;
    saveDir?: string;
    sequential: boolean;
  }) => Promise<void>;
  onSubmitTelegram: (payload: {
    links: string;
    saveDir?: string;
    threads: number;
    expandAlbum: boolean;
  }) => Promise<void>;
}

export const NewTaskModal: React.FC<NewTaskModalProps> = ({
  initialMode,
  defaultDir,
  defaultThreads,
  defaultQuality,
  mediaToolchain,
  onInstallYtdlp,
  defaultTgThreads,
  tgAuthorized,
  onOpenTelegramLogin,
  onOpenTelegramExplorer,
  onClose,
  onSubmitHttp,
  onSubmitMedia,
  onSubmitMagnet,
  onSubmitTorrentFile,
  onSubmitTelegram,
}) => {
  const [mode, setMode] = useState<"http" | "media" | "magnet" | "telegram">(initialMode);
  const [url, setUrl] = useState("");
  const [filename, setFilename] = useState("");
  const [saveDir, setSaveDir] = useState(defaultDir);
  const [threads, setThreads] = useState(defaultThreads);
  const [tgThreads, setTgThreads] = useState(defaultTgThreads);
  const [tgLinks, setTgLinks] = useState("");
  const [expandAlbum, setExpandAlbum] = useState(true);
  const [referer, setReferer] = useState("");
  const [cookie, setCookie] = useState("");
  const [magnet, setMagnet] = useState("");
  const [sequential, setSequential] = useState(false);

  // 在线音视频（yt-dlp）状态
  const [mediaUrl, setMediaUrl] = useState("");
  const [mediaTitle, setMediaTitle] = useState("");
  const [mediaCookie, setMediaCookie] = useState("");
  const [formatSelector, setFormatSelector] = useState(defaultQuality || "best");
  const [audioOnly, setAudioOnly] = useState(
    defaultQuality === "audio_m4a" || defaultQuality === "audio_mp3" || defaultQuality === "audio"
  );
  const [probing, setProbing] = useState(false);
  const [probeResult, setProbeResult] = useState<MediaProbeResult | null>(null);
  const [installingYtdlp, setInstallingYtdlp] = useState(false);

  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handlePickDir = async () => {
    if (!isTauriRuntime()) return;
    const selected = await openDialog({
      directory: true,
      multiple: false,
      defaultPath: saveDir || undefined,
    });
    if (typeof selected === "string") {
      setSaveDir(selected);
    }
  };

  const handlePickTorrent = async () => {
    if (!isTauriRuntime()) {
      setError("浏览器预览模式无法读取本地种子路径，请在桌面端使用");
      return;
    }
    const selected = await openDialog({
      multiple: false,
      filters: [{ name: "BitTorrent 种子", extensions: ["torrent"] }],
    });
    if (typeof selected === "string") {
      setSubmitting(true);
      setError(null);
      try {
        await onSubmitTorrentFile({
          filePath: selected,
          saveDir: saveDir || undefined,
          sequential,
        });
        onClose();
      } catch (e) {
        setError(String(e));
      } finally {
        setSubmitting(false);
      }
    }
  };

  const handleProbeMedia = async () => {
    if (!mediaUrl.trim()) {
      setError("请先粘贴 YouTube / X / 哔哩哔哩 / 抖音等视频链接");
      return;
    }
    if (!isTauriRuntime()) {
      setError("浏览器预览模式不支持调用本机 yt-dlp 解析，请在桌面端使用");
      return;
    }
    setProbing(true);
    setError(null);
    try {
      const headers: Record<string, string> = {};
      if (mediaCookie.trim()) headers["Cookie"] = mediaCookie.trim();
      const result = await api.probeMediaUrl({
        url: mediaUrl.trim(),
        headers: Object.keys(headers).length > 0 ? headers : undefined,
      });
      setProbeResult(result);
      if (result.title && !mediaTitle.trim()) {
        setMediaTitle(result.title);
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setProbing(false);
    }
  };

  const handleInstallYtdlpHere = async () => {
    setInstallingYtdlp(true);
    setError(null);
    try {
      await onInstallYtdlp();
    } catch (e) {
      setError(String(e));
    } finally {
      setInstallingYtdlp(false);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSubmitting(true);
    setError(null);
    try {
      if (mode === "http") {
        if (!url.trim()) throw new Error("请输入 HTTP/HTTPS 下载链接");
        const headers: Record<string, string> = {};
        if (referer.trim()) headers["Referer"] = referer.trim();
        if (cookie.trim()) headers["Cookie"] = cookie.trim();
        await onSubmitHttp({
          url: url.trim(),
          filename: filename.trim() || undefined,
          saveDir: saveDir.trim() || undefined,
          threads,
          headers: Object.keys(headers).length > 0 ? headers : undefined,
        });
      } else if (mode === "media") {
        if (!mediaUrl.trim()) throw new Error("请输入在线视频或音频页面链接");
        const headers: Record<string, string> = {};
        if (mediaCookie.trim()) headers["Cookie"] = mediaCookie.trim();
        await onSubmitMedia({
          url: mediaUrl.trim(),
          title: mediaTitle.trim() || probeResult?.title || undefined,
          saveDir: saveDir.trim() || undefined,
          mediaSite: probeResult?.site || undefined,
          formatSelector: formatSelector || "best",
          audioOnly,
          headers: Object.keys(headers).length > 0 ? headers : undefined,
        });
      } else if (mode === "magnet") {
        if (!magnet.trim()) throw new Error("请输入磁力链接或 40 位/32 位 InfoHash");
        await onSubmitMagnet({
          magnet: magnet.trim(),
          saveDir: saveDir.trim() || undefined,
          sequential,
        });
      } else {
        if (!tgLinks.trim()) {
          throw new Error("请输入 Telegram 消息链接（支持公开/私有/受限频道及范围）");
        }
        await onSubmitTelegram({
          links: tgLinks.trim(),
          saveDir: saveDir.trim() || undefined,
          threads: tgThreads,
          expandAlbum,
        });
      }
      onClose();
    } catch (err) {
      setError(String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <ModalShell
      title={
        mode === "http"
          ? "新建多线程下载任务"
          : mode === "media"
          ? "新建在线音视频任务 (yt-dlp)"
          : mode === "magnet"
          ? "新建磁力 / BT 种子任务"
          : "新建 Telegram 多线程下载任务"
      }
      icon={
        mode === "http" ? (
          <Globe className="w-4 h-4 text-blue-400" />
        ) : mode === "media" ? (
          <Film className="w-4 h-4 text-sky-400" />
        ) : mode === "magnet" ? (
          <Magnet className="w-4 h-4 text-purple-400" />
        ) : (
          <Send className="w-4 h-4 text-sky-400" />
        )
      }
      onClose={onClose}
    >
      <div className="flex gap-2 mb-4">
        <button
          type="button"
          onClick={() => setMode("http")}
          className={`flex-1 py-2 rounded-lg text-[12.5px] font-medium border transition-colors cursor-pointer ${
            mode === "http"
              ? "bg-blue-600/20 border-blue-500 text-blue-300"
              : "bg-[#141b28] border-[#253147] text-[#8d9cb5] hover:text-white"
          }`}
        >
          HTTP 直链
        </button>
        <button
          type="button"
          onClick={() => setMode("media")}
          className={`flex-1 py-2 rounded-lg text-[12.5px] font-medium border transition-colors cursor-pointer ${
            mode === "media"
              ? "bg-sky-600/20 border-sky-500 text-sky-300"
              : "bg-[#141b28] border-[#253147] text-[#8d9cb5] hover:text-white"
          }`}
        >
          在线音视频
        </button>
        <button
          type="button"
          onClick={() => setMode("magnet")}
          className={`flex-1 py-2 rounded-lg text-[12.5px] font-medium border transition-colors cursor-pointer ${
            mode === "magnet"
              ? "bg-blue-600/20 border-blue-500 text-blue-300"
              : "bg-[#141b28] border-[#253147] text-[#8d9cb5] hover:text-white"
          }`}
        >
          磁力 / .torrent
        </button>
        <button
          type="button"
          onClick={() => setMode("telegram")}
          className={`flex-1 py-2 rounded-lg text-[12.5px] font-medium border transition-colors cursor-pointer ${
            mode === "telegram"
              ? "bg-sky-600/20 border-sky-500 text-sky-300"
              : "bg-[#141b28] border-[#253147] text-[#8d9cb5] hover:text-white"
          }`}
        >
          Telegram
        </button>
      </div>

      <form onSubmit={handleSubmit} className="space-y-3.5 text-[13px]">
        {mode === "http" ? (
          <>
            <div>
              <label className="block text-[#9fb0cc] mb-1">下载链接 (URL)</label>
              <input
                type="url"
                required
                value={url}
                onChange={(e) => setUrl(e.target.value)}
                placeholder="https://releases.ubuntu.com/24.04/ubuntu-24.04-desktop-amd64.iso"
                className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-blue-500"
              />
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-[#9fb0cc] mb-1">自定义文件名（可选）</label>
                <input
                  type="text"
                  value={filename}
                  onChange={(e) => setFilename(e.target.value)}
                  placeholder="自动识别"
                  className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-blue-500"
                />
              </div>
              <div>
                <label className="block text-[#9fb0cc] mb-1">
                  并发线程数 ({threads} 线程，支持工作窃取)
                </label>
                <input
                  type="range"
                  min={1}
                  max={32}
                  value={threads}
                  onChange={(e) => setThreads(Number(e.target.value))}
                  className="w-full mt-2 accent-blue-500"
                />
              </div>
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-[#9fb0cc] mb-1">Referer（可选）</label>
                <input
                  type="text"
                  value={referer}
                  onChange={(e) => setReferer(e.target.value)}
                  placeholder="https://example.com/"
                  className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-blue-500"
                />
              </div>
              <div>
                <label className="block text-[#9fb0cc] mb-1">Cookie（可选）</label>
                <input
                  type="text"
                  value={cookie}
                  onChange={(e) => setCookie(e.target.value)}
                  placeholder="session=..."
                  className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-blue-500"
                />
              </div>
            </div>
          </>
        ) : mode === "media" ? (
          <>
            {!mediaToolchain.ytdlpFound && (
              <div className="flex items-center justify-between gap-3 px-3 py-2.5 rounded-lg bg-amber-500/12 border border-amber-500/35 text-[12px] text-amber-200">
                <span>未检测到 yt-dlp，安装后即可解析 YouTube / X / B站 / 抖音</span>
                <button
                  type="button"
                  disabled={installingYtdlp}
                  onClick={handleInstallYtdlpHere}
                  className="px-2.5 py-1 rounded-md bg-amber-500/25 hover:bg-amber-500/35 text-amber-100 font-medium inline-flex items-center gap-1 shrink-0 cursor-pointer"
                >
                  {installingYtdlp ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  ) : (
                    <Download className="w-3.5 h-3.5" />
                  )}
                  一键安装
                </button>
              </div>
            )}

            <div>
              <label className="block text-[#9fb0cc] mb-1">
                视频页面链接（支持 YouTube / X / 哔哩哔哩 / 抖音 / M3U8 等）
              </label>
              <div className="flex gap-2">
                <input
                  type="url"
                  required
                  value={mediaUrl}
                  onChange={(e) => setMediaUrl(e.target.value)}
                  placeholder="https://www.youtube.com/watch?v=... 或 B站 / 抖音 / X 链接"
                  className="flex-1 px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-sky-500"
                />
                <button
                  type="button"
                  disabled={probing}
                  onClick={handleProbeMedia}
                  className="px-3 py-2 rounded-lg bg-[#18253d] hover:bg-[#203252] border border-[#2e4268] text-[#cfe0fb] inline-flex items-center gap-1.5 shrink-0 cursor-pointer"
                >
                  {probing ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  ) : (
                    <Search className="w-3.5 h-3.5 text-sky-400" />
                  )}
                  {probing ? "解析中" : "解析画质"}
                </button>
              </div>
            </div>

            {/* 快捷画质与音频预设 */}
            <div>
              <label className="block text-[#9fb0cc] mb-1.5">画质 / 音频模式</label>
              <div className="grid grid-cols-3 gap-1.5">
                {QUALITY_PRESETS.map((p) => {
                  const active = formatSelector === p.id;
                  return (
                    <button
                      key={p.id}
                      type="button"
                      onClick={() => {
                        setFormatSelector(p.id);
                        setAudioOnly(p.audioOnly);
                      }}
                      className={`py-1.5 px-2 rounded-lg text-[12px] border transition-colors cursor-pointer ${
                        active
                          ? "bg-sky-500/20 border-sky-500 text-sky-200 font-medium"
                          : "bg-[#101622] border-[#243047] text-[#94a3b8] hover:text-white"
                      }`}
                    >
                      {p.label}
                    </button>
                  );
                })}
              </div>
            </div>

            {/* 解析出的视频信息与精准轨道选择 */}
            {probeResult && (
              <div className="rounded-lg bg-[#101622] border border-[#26344f] p-3 space-y-2">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[12.5px] font-semibold text-[#e6edf3] truncate">
                    {probeResult.title}
                  </span>
                  <span className="text-[11px] px-2 py-0.5 rounded bg-sky-500/15 text-sky-300 border border-sky-500/30 shrink-0">
                    {formatMediaSiteLabel(probeResult.site)} ·{" "}
                    {formatDuration(probeResult.durationSeconds)}
                  </span>
                </div>
                {probeResult.formats.length > 0 && (
                  <div className="max-h-[135px] overflow-y-auto space-y-1 pr-1">
                    {probeResult.formats.slice(0, 18).map((f) => {
                      const selId =
                        f.hasVideo && !f.hasAudio && mediaToolchain.ffmpegFound
                          ? `${f.formatId}+bestaudio/best`
                          : f.formatId;
                      const active = formatSelector === selId || formatSelector === f.formatId;
                      return (
                        <button
                          key={f.formatId}
                          type="button"
                          onClick={() => {
                            setFormatSelector(selId);
                            setAudioOnly(!f.hasVideo && f.hasAudio);
                          }}
                          className={`w-full flex items-center justify-between px-2.5 py-1.5 rounded-md text-[11.5px] border text-left cursor-pointer ${
                            active
                              ? "bg-sky-500/20 border-sky-500 text-sky-200"
                              : "bg-[#141c2c] border-[#222f46] text-[#c5d0e3] hover:border-[#34486b]"
                          }`}
                        >
                          <span className="inline-flex items-center gap-1.5 min-w-0">
                            {f.hasVideo ? (
                              <Film className="w-3 h-3 text-sky-400 shrink-0" />
                            ) : (
                              <Music className="w-3 h-3 text-emerald-400 shrink-0" />
                            )}
                            <span className="font-medium">{f.resolution}</span>
                            <span className="text-[#7c8ba4] uppercase">{f.ext}</span>
                            {f.formatNote && (
                              <span className="text-[#8d9cb5] truncate">{f.formatNote}</span>
                            )}
                          </span>
                          <span className="text-[#8d9cb5] tabular-nums shrink-0 ml-2">
                            {f.filesize ? formatBytes(f.filesize) : f.tbr ? `${Math.round(f.tbr)}k` : f.formatId}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                )}
              </div>
            )}

            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-[#9fb0cc] mb-1">自定义文件名（可选）</label>
                <input
                  type="text"
                  value={mediaTitle}
                  onChange={(e) => setMediaTitle(e.target.value)}
                  placeholder="默认使用视频标题"
                  className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-sky-500"
                />
              </div>
              <div>
                <label className="block text-[#9fb0cc] mb-1">Cookie（可选，浏览器推送自动携带）</label>
                <input
                  type="text"
                  value={mediaCookie}
                  onChange={(e) => setMediaCookie(e.target.value)}
                  placeholder="SESSDATA=... / 登录态 Cookie"
                  className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-sky-500"
                />
              </div>
            </div>
          </>
        ) : mode === "magnet" ? (
          <>
            <div>
              <label className="block text-[#9fb0cc] mb-1">
                磁力链接或裸 InfoHash（支持 v1 Hex / Base32 / v2 btmh）
              </label>
              <textarea
                rows={3}
                value={magnet}
                onChange={(e) => setMagnet(e.target.value)}
                placeholder="magnet:?xt=urn:btih:... 或粘贴 40 位十六进制 InfoHash"
                className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] font-mono text-[12px] focus:outline-none focus:border-blue-500"
              />
            </div>

            <div className="flex items-center justify-between gap-3">
              <button
                type="button"
                onClick={handlePickTorrent}
                className="px-3 py-2 rounded-lg bg-[#172033] hover:bg-[#1f2b45] border border-[#2a3854] text-[#c8d6ec] inline-flex items-center gap-1.5 cursor-pointer"
              >
                <Upload className="w-3.5 h-3.5 text-blue-400" />
                从本地导入 .torrent 文件
              </button>
              <label className="flex items-center gap-2 text-[#b9c6db] cursor-pointer">
                <input
                  type="checkbox"
                  checked={sequential}
                  onChange={(e) => setSequential(e.target.checked)}
                  className="accent-blue-500"
                />
                <span>顺序下载（边下边播）</span>
              </label>
            </div>
          </>
        ) : (
          <>
            {!tgAuthorized && (
              <div className="flex items-center justify-between px-3 py-2 rounded-lg bg-amber-500/15 border border-amber-500/30 text-amber-200 text-[12px]">
                <span>尚未登录 Telegram 账号，需先扫码或手机号登录后下载</span>
                <button
                  type="button"
                  onClick={() => {
                    onClose();
                    onOpenTelegramLogin();
                  }}
                  className="px-2.5 py-1 rounded bg-sky-600 hover:bg-sky-500 text-white font-medium shrink-0 cursor-pointer"
                >
                  去登录
                </button>
              </div>
            )}

            <div>
              <div className="flex items-center justify-between mb-1">
                <label className="text-[#9fb0cc]">
                  Telegram 消息链接（支持公开、私有/受限频道、范围批量，每行一条）
                </label>
                {tgAuthorized && onOpenTelegramExplorer && (
                  <button
                    type="button"
                    onClick={() => {
                      onClose();
                      onOpenTelegramExplorer();
                    }}
                    className="text-[11.5px] text-sky-400 hover:text-sky-300 cursor-pointer shrink-0"
                  >
                    从频道浏览挑选 →
                  </button>
                )}
              </div>
              <textarea
                rows={3}
                value={tgLinks}
                onChange={(e) => setTgLinks(e.target.value)}
                placeholder={"https://t.me/channel_name/1234\nhttps://t.me/c/1987654321/100-105"}
                className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] font-mono text-[12px] focus:outline-none focus:border-sky-500"
              />
            </div>

            <div className="grid grid-cols-2 gap-3 items-center">
              <div>
                <label className="block text-[#9fb0cc] mb-1">
                  单文件分块线程 ({tgThreads} 线程 · 多 DC 连接池)
                </label>
                <input
                  type="range"
                  min={1}
                  max={16}
                  value={tgThreads}
                  onChange={(e) => setTgThreads(Number(e.target.value))}
                  className="w-full accent-sky-500"
                />
              </div>
              <label className="flex items-center gap-2 text-[#b9c6db] cursor-pointer mt-4">
                <input
                  type="checkbox"
                  checked={expandAlbum}
                  onChange={(e) => setExpandAlbum(e.target.checked)}
                  className="accent-sky-500"
                />
                <span>自动展开同组相册媒体</span>
              </label>
            </div>
          </>
        )}

        {/* 保存路径 */}
        <div>
          <label className="block text-[#9fb0cc] mb-1">保存到目录</label>
          <div className="flex gap-2">
            <input
              type="text"
              value={saveDir}
              onChange={(e) => setSaveDir(e.target.value)}
              className="flex-1 px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-blue-500"
            />
            <button
              type="button"
              onClick={handlePickDir}
              className="px-3 py-2 rounded-lg bg-[#182133] hover:bg-[#212d44] border border-[#2b3954] text-[#c8d6ec] inline-flex items-center gap-1.5 cursor-pointer"
            >
              <FolderOpen className="w-4 h-4" />
              浏览
            </button>
          </div>
        </div>

        {error && (
          <div className="px-3 py-2 rounded-lg bg-rose-500/15 border border-rose-500/30 text-rose-300 text-[12px]">
            {error}
          </div>
        )}

        <div className="flex justify-end gap-2.5 pt-2">
          <button
            type="button"
            onClick={onClose}
            className="px-4 py-2 rounded-lg bg-[#1a2233] hover:bg-[#232d43] text-[#b4c2d9] cursor-pointer"
          >
            取消
          </button>
          <button
            type="submit"
            disabled={submitting}
            className="px-5 py-2 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-60 text-white font-medium cursor-pointer"
          >
            {submitting ? "正在解析并创建..." : "立即下载"}
          </button>
        </div>
      </form>
    </ModalShell>
  );
};

export const MediaFormatSelectionModal: React.FC<{
  task: DownloadTask;
  hasFfmpeg: boolean;
  onClose: () => void;
  onConfirm: (
    formatSelector: string,
    audioOnly: boolean,
    customName?: string
  ) => Promise<void>;
}> = ({ task, hasFfmpeg, onClose, onConfirm }) => {
  const [selectedFormat, setSelectedFormat] = useState(
    task.mediaFormat || (task.mediaAudioOnly ? "audio_m4a" : "best")
  );
  const [audioOnly, setAudioOnly] = useState(task.mediaAudioOnly);
  const [customName, setCustomName] = useState(task.name);
  const [submitting, setSubmitting] = useState(false);

  const handleConfirm = async () => {
    setSubmitting(true);
    try {
      await onConfirm(selectedFormat, audioOnly, customName.trim() || undefined);
      onClose();
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <ModalShell
      title={`选择清晰度 / 音轨 · ${formatMediaSiteLabel(task.mediaSite)}`}
      icon={<SlidersHorizontal className="w-4 h-4 text-sky-400" />}
      onClose={onClose}
    >
      <div className="space-y-3.5 text-[13px]">
        <div className="flex items-center justify-between gap-2 text-[12px] text-[#9fb0cc]">
          <span className="truncate font-medium text-[#e6edf3]" title={task.name}>
            {task.name}
          </span>
          <span className="shrink-0 tabular-nums">
            时长: {formatDuration(task.mediaDuration)}
          </span>
        </div>

        <div>
          <label className="block text-[#9fb0cc] mb-1">保存文件名</label>
          <input
            type="text"
            value={customName}
            onChange={(e) => setCustomName(e.target.value)}
            className="w-full px-3 py-1.5 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] focus:outline-none focus:border-sky-500"
          />
        </div>

        {/* 快捷预设 */}
        <div className="grid grid-cols-3 gap-1.5">
          {QUALITY_PRESETS.map((p) => {
            const active = selectedFormat === p.id;
            return (
              <button
                key={p.id}
                type="button"
                onClick={() => {
                  setSelectedFormat(p.id);
                  setAudioOnly(p.audioOnly);
                }}
                className={`py-1.5 px-2 rounded-lg text-[12px] border transition-colors cursor-pointer ${
                  active
                    ? "bg-sky-500/20 border-sky-500 text-sky-200 font-medium"
                    : "bg-[#101622] border-[#243047] text-[#94a3b8] hover:text-white"
                }`}
              >
                {p.label}
              </button>
            );
          })}
        </div>

        {/* 已解析的可用音视频流清单 */}
        {task.mediaFormats.length > 0 && (
          <div>
            <div className="text-[11.5px] text-[#8d9cb5] mb-1.5">
              已探测到 {task.mediaFormats.length} 条可用音视频轨道（
              {hasFfmpeg ? "将自动用 FFmpeg 合并音视频" : "未检测到 FFmpeg，建议选含音视频的合流或单轨"}
              ）
            </div>
            <div className="max-h-[220px] overflow-y-auto space-y-1.5 pr-1">
              {task.mediaFormats.map((f) => {
                const selector =
                  f.hasVideo && !f.hasAudio && hasFfmpeg
                    ? `${f.formatId}+bestaudio/best`
                    : f.formatId;
                const active =
                  selectedFormat === selector || selectedFormat === f.formatId;
                return (
                  <button
                    key={f.formatId}
                    type="button"
                    onClick={() => {
                      setSelectedFormat(selector);
                      setAudioOnly(!f.hasVideo && f.hasAudio);
                    }}
                    className={`w-full flex items-center justify-between gap-2 px-3 py-2 rounded-lg border text-left transition-colors cursor-pointer ${
                      active
                        ? "bg-sky-500/20 border-sky-500 text-sky-100"
                        : "bg-[#101622] border-[#222e45] hover:border-[#344668] text-[#dce5f4]"
                    }`}
                  >
                    <div className="flex items-center gap-2 min-w-0">
                      {f.hasVideo ? (
                        <Film className="w-3.5 h-3.5 text-sky-400 shrink-0" />
                      ) : (
                        <Music className="w-3.5 h-3.5 text-emerald-400 shrink-0" />
                      )}
                      <span className="font-semibold">{f.resolution}</span>
                      <span className="text-[11px] uppercase px-1.5 py-0.5 rounded bg-[#1b2436] text-[#9fb0cc]">
                        {f.ext}
                      </span>
                      <span className="text-[11px] text-[#7c8ba4] truncate">
                        {f.hasVideo && f.hasAudio
                          ? "音视频合流"
                          : f.hasVideo
                          ? `视频轨 (${f.vcodec.split(".")[0]})`
                          : `音频轨 (${f.acodec.split(".")[0]})`}
                        {f.formatNote ? ` · ${f.formatNote}` : ""}
                      </span>
                    </div>
                    <span className="text-[11.5px] text-[#8d9cb5] shrink-0 tabular-nums">
                      {f.filesize
                        ? formatBytes(f.filesize)
                        : f.tbr
                        ? `${Math.round(f.tbr)} kbps`
                        : f.formatId}
                    </span>
                  </button>
                );
              })}
            </div>
          </div>
        )}

        <div className="flex justify-end gap-2 pt-2">
          <button
            type="button"
            onClick={onClose}
            className="px-4 py-2 rounded-lg bg-[#1a2233] text-[#b4c2d9] cursor-pointer"
          >
            稍后
          </button>
          <button
            type="button"
            disabled={submitting}
            onClick={handleConfirm}
            className="px-5 py-2 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-50 text-white font-medium cursor-pointer"
          >
            {submitting ? "正在启动..." : "开始下载"}
          </button>
        </div>
      </div>
    </ModalShell>
  );
};

export const BtFileSelectionModal: React.FC<{
  task: DownloadTask;
  onClose: () => void;
  onConfirm: (selectedIndices: number[], sequential: boolean) => Promise<void>;
}> = ({ task, onClose, onConfirm }) => {
  const [selected, setSelected] = useState<Set<number>>(
    () => new Set(task.files.map((f) => f.index))
  );
  const [sequential, setSequential] = useState(task.sequential);
  const [submitting, setSubmitting] = useState(false);

  const selectedBytes = task.files
    .filter((f) => selected.has(f.index))
    .reduce((acc, f) => acc + f.size, 0);

  const toggle = (idx: number) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(idx)) next.delete(idx);
      else next.add(idx);
      return next;
    });
  };

  const handleConfirm = async () => {
    if (selected.size === 0) return;
    setSubmitting(true);
    try {
      await onConfirm(Array.from(selected), sequential);
      onClose();
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <ModalShell
      title={`选择要下载的文件 · ${task.name}`}
      icon={<Magnet className="w-4 h-4 text-purple-400" />}
      onClose={onClose}
    >
      <div className="space-y-3 text-[13px]">
        <div className="flex items-center justify-between text-[12px] text-[#9fb0cc]">
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => setSelected(new Set(task.files.map((f) => f.index)))}
              className="px-2.5 py-1 rounded bg-[#182235] hover:bg-[#222f47] text-[#dce5f4] cursor-pointer"
            >
              全选
            </button>
            <button
              type="button"
              onClick={() => setSelected(new Set())}
              className="px-2.5 py-1 rounded bg-[#182235] hover:bg-[#222f47] text-[#dce5f4] cursor-pointer"
            >
              全不选
            </button>
            {task.isPrivate && (
              <span className="px-2 py-0.5 rounded bg-amber-500/15 text-amber-300 border border-amber-500/30">
                PT 私有种子：已自动禁用 DHT/PEX/LSD
              </span>
            )}
          </div>
          <span className="tabular-nums">
            已选 {selected.size}/{task.files.length} 个文件 ({formatBytes(selectedBytes)})
          </span>
        </div>

        <div className="max-h-[280px] overflow-y-auto space-y-1.5 pr-1">
          {task.files.map((f) => (
            <label
              key={f.index}
              className="flex items-center justify-between gap-3 px-3 py-2 rounded-lg bg-[#101622] border border-[#222e45] hover:border-[#344668] cursor-pointer"
            >
              <div className="flex items-center gap-2.5 min-w-0">
                <input
                  type="checkbox"
                  checked={selected.has(f.index)}
                  onChange={() => toggle(f.index)}
                  className="accent-blue-500"
                />
                <span className="truncate text-[#e6edf3]">{f.path}</span>
              </div>
              <span className="text-[12px] text-[#8d9cb5] shrink-0 tabular-nums">
                {formatBytes(f.size)}
              </span>
            </label>
          ))}
        </div>

        <div className="flex items-center justify-between pt-2">
          <label className="flex items-center gap-2 text-[#b9c6db] cursor-pointer">
            <input
              type="checkbox"
              checked={sequential}
              onChange={(e) => setSequential(e.target.checked)}
              className="accent-blue-500"
            />
            <span>顺序下载优先（边下边播）</span>
          </label>
          <div className="flex gap-2">
            <button
              type="button"
              onClick={onClose}
              className="px-4 py-2 rounded-lg bg-[#1a2233] text-[#b4c2d9] cursor-pointer"
            >
              稍后
            </button>
            <button
              type="button"
              disabled={submitting || selected.size === 0}
              onClick={handleConfirm}
              className="px-5 py-2 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-50 text-white font-medium cursor-pointer"
            >
              {submitting ? "正在启动..." : "开始下载"}
            </button>
          </div>
        </div>
      </div>
    </ModalShell>
  );
};

export const SettingsModal: React.FC<{
  settings: AppSettings;
  onClose: () => void;
  onSave: (next: AppSettings) => Promise<void>;
  onDownloadUpdateAsset?: (
    url: string,
    filename: string,
    autoInstall: boolean
  ) => Promise<void>;
}> = ({ settings, onClose, onSave, onDownloadUpdateAsset }) => {
  const inTauri = isTauriRuntime();
  const [form, setForm] = useState<AppSettings>({ ...settings });
  const [saving, setSaving] = useState(false);

  const [currentVersion, setCurrentVersion] = useState("0.2.4");
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [downloadingMode, setDownloadingMode] = useState<
    "download" | "install" | null
  >(null);
  const [updateInfo, setUpdateInfo] = useState<AppUpdateInfo | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);

  useEffect(() => {
    if (!inTauri) return;
    getVersion()
      .then((v) => setCurrentVersion(v))
      .catch(() => {});
  }, [inTauri]);

  const handleCheckUpdate = async () => {
    if (!inTauri) {
      setUpdateError("浏览器预览模式无法调用桌面端 GitHub 更新检查");
      return;
    }
    setCheckingUpdate(true);
    setUpdateError(null);
    try {
      const info = await api.checkGithubUpdate();
      setCurrentVersion(info.currentVersion);
      setUpdateInfo(info);
    } catch (e) {
      setUpdateError(String(e));
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleOpenReleaseUrl = async (url: string) => {
    if (!inTauri) {
      window.open(url, "_blank", "noopener,noreferrer");
      return;
    }
    try {
      await api.openExternalUrl(url);
    } catch (e) {
      setUpdateError(String(e));
    }
  };

  const handleDownloadAsset = async (autoInstall: boolean) => {
    if (!updateInfo?.assetDownloadUrl || !onDownloadUpdateAsset) return;
    setDownloadingMode(autoInstall ? "install" : "download");
    setUpdateError(null);
    try {
      await onDownloadUpdateAsset(
        updateInfo.assetDownloadUrl,
        updateInfo.assetName || `TurboLane-${updateInfo.tagName}`,
        autoInstall
      );
    } catch (e) {
      setUpdateError(String(e));
    } finally {
      setDownloadingMode(null);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      await onSave(form);
      onClose();
    } finally {
      setSaving(false);
    }
  };

  return (
    <ModalShell
      title="全局性能与下载设置"
      icon={<Settings className="w-4 h-4 text-blue-400" />}
      onClose={onClose}
    >
      <form onSubmit={handleSubmit} className="space-y-4 text-[13px]">
        <div>
          <label className="block text-[#9fb0cc] mb-1">默认下载目录</label>
          <input
            type="text"
            value={form.downloadDir}
            onChange={(e) => setForm({ ...form, downloadDir: e.target.value })}
            className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3]"
          />
        </div>

        <div className="grid grid-cols-2 gap-3">
          <div>
            <label className="block text-[#9fb0cc] mb-1">
              默认 HTTP 线程数 ({form.defaultThreads})
            </label>
            <input
              type="range"
              min={1}
              max={32}
              value={form.defaultThreads}
              onChange={(e) =>
                setForm({ ...form, defaultThreads: Number(e.target.value) })
              }
              className="w-full accent-blue-500"
            />
          </div>
          <div>
            <label className="block text-[#9fb0cc] mb-1">
              全局内存缓冲池 ({form.bufferPoolMb} MB)
            </label>
            <input
              type="range"
              min={16}
              max={128}
              step={8}
              value={form.bufferPoolMb}
              onChange={(e) =>
                setForm({ ...form, bufferPoolMb: Number(e.target.value) })
              }
              className="w-full accent-blue-500"
            />
          </div>
        </div>

        <div className="grid grid-cols-2 gap-3">
          <div>
            <label className="block text-[#9fb0cc] mb-1">
              下载限速 (KB/s，0 为不限速)
            </label>
            <input
              type="number"
              min={0}
              value={form.maxDownloadSpeedKbps}
              onChange={(e) =>
                setForm({
                  ...form,
                  maxDownloadSpeedKbps: Math.max(0, Number(e.target.value)),
                })
              }
              className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3]"
            />
          </div>
          <div>
            <label className="block text-[#9fb0cc] mb-1">
              上传限速 (KB/s，0 为不限速)
            </label>
            <input
              type="number"
              min={0}
              value={form.maxUploadSpeedKbps}
              onChange={(e) =>
                setForm({
                  ...form,
                  maxUploadSpeedKbps: Math.max(0, Number(e.target.value)),
                })
              }
              className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3]"
            />
          </div>
        </div>

        {/* 在线音视频 yt-dlp / FFmpeg 配置 */}
        <div className="pt-2 border-t border-[#1e283b] space-y-3">
          <div className="grid grid-cols-2 gap-3">
            <div>
              <label className="block text-[#9fb0cc] mb-1">
                在线视频默认画质
              </label>
              <select
                value={form.mediaDefaultQuality}
                onChange={(e) =>
                  setForm({ ...form, mediaDefaultQuality: e.target.value })
                }
                className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3]"
              >
                {QUALITY_PRESETS.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.label}
                  </option>
                ))}
              </select>
            </div>
            <div>
              <label className="block text-[#9fb0cc] mb-1">
                自定义 yt-dlp 路径（留空自动查找）
              </label>
              <input
                type="text"
                value={form.ytdlpPath}
                onChange={(e) => setForm({ ...form, ytdlpPath: e.target.value })}
                placeholder="自动检测内置或系统 PATH"
                className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3]"
              />
            </div>
          </div>
          <div>
            <label className="block text-[#9fb0cc] mb-1">
              自定义 FFmpeg 路径（留空自动查找，用于 1080P/4K 音视频混流）
            </label>
            <input
              type="text"
              value={form.ffmpegPath}
              onChange={(e) => setForm({ ...form, ffmpegPath: e.target.value })}
              placeholder="自动检测内置或系统 PATH"
              className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3]"
            />
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div>
              <label className="block text-[#9fb0cc] mb-1">
                在线视频代理（YouTube/X 等，留空跟随系统）
              </label>
              <input
                type="text"
                value={form.mediaProxyUrl || ""}
                onChange={(e) =>
                  setForm({ ...form, mediaProxyUrl: e.target.value })
                }
                placeholder="http://127.0.0.1:7890 或 socks5://..."
                className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3] font-mono text-[12px]"
              />
            </div>
            <div>
              <label className="block text-[#9fb0cc] mb-1">
                无 Cookie 时自动读取浏览器登录态
              </label>
              <select
                value={form.mediaCookiesBrowser || ""}
                onChange={(e) =>
                  setForm({ ...form, mediaCookiesBrowser: e.target.value })
                }
                className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3]"
              >
                <option value="">不自动读取（优先使用扩展推送 Cookie）</option>
                <option value="chrome">Chrome</option>
                <option value="edge">Edge</option>
                <option value="brave">Brave</option>
                <option value="firefox">Firefox</option>
              </select>
            </div>
          </div>
          <label className="flex items-center gap-2 text-[#c5d0e3] cursor-pointer">
            <input
              type="checkbox"
              checked={form.mediaDirectCnSites ?? true}
              onChange={(e) =>
                setForm({ ...form, mediaDirectCnSites: e.target.checked })
              }
              className="accent-sky-500"
            />
            <span>国内站点（B站 / 抖音 / 小红书）自动直连（绕过海外代理，避免 HTTP 412 风控）</span>
          </label>
        </div>

        <div className="grid grid-cols-2 gap-3 pt-1">
          <label className="flex items-center gap-2 text-[#c5d0e3] cursor-pointer">
            <input
              type="checkbox"
              checked={form.btEnableDht}
              onChange={(e) =>
                setForm({ ...form, btEnableDht: e.target.checked })
              }
              className="accent-blue-500"
            />
            <span>启用 DHT 分布式网络</span>
          </label>
          <label className="flex items-center gap-2 text-[#c5d0e3] cursor-pointer">
            <input
              type="checkbox"
              checked={form.btEnableLsd}
              onChange={(e) =>
                setForm({ ...form, btEnableLsd: e.target.checked })
              }
              className="accent-blue-500"
            />
            <span>启用局域网节点发现 (LSD)</span>
          </label>
          <label className="flex items-center gap-2 text-[#c5d0e3] cursor-pointer">
            <input
              type="checkbox"
              checked={form.btAutoSelectAll}
              onChange={(e) =>
                setForm({ ...form, btAutoSelectAll: e.target.checked })
              }
              className="accent-blue-500"
            />
            <span>BT 种子默认全选并直接下载</span>
          </label>
          <label className="flex items-center gap-2 text-[#c5d0e3] cursor-pointer">
            <input
              type="checkbox"
              checked={form.smartMagnetDetect}
              onChange={(e) =>
                setForm({ ...form, smartMagnetDetect: e.target.checked })
              }
              className="accent-blue-500"
            />
            <span>网页磁力与裸 Hash 智能识别</span>
          </label>
          <label className="flex items-center gap-2 text-[#c5d0e3] cursor-pointer col-span-2">
            <input
              type="checkbox"
              checked={form.mediaSniffing}
              onChange={(e) =>
                setForm({ ...form, mediaSniffing: e.target.checked })
              }
              className="accent-blue-500"
            />
            <span>启用浏览器在线音视频侦测（YouTube / X / 哔哩哔哩 / 抖音 / M3U8）</span>
          </label>
        </div>

        {/* 软件版本与 GitHub Releases 更新检查 */}
        <div className="pt-3 border-t border-[#1e283b] space-y-2.5">
          <div className="flex items-center justify-between gap-3">
            <div>
              <div className="text-[13px] font-medium text-[#e6edf3]">
                软件版本与 GitHub 更新
              </div>
              <div className="text-[11.5px] text-[#7c8ba4] mt-0.5">
                当前版本: <span className="font-mono text-[#c5d0e3]">v{currentVersion}</span>
                {" · "}仓库: <span className="font-mono">gamefab-cn/TurboLane</span>
              </div>
            </div>
            <div className="flex items-center gap-2 shrink-0">
              <button
                type="button"
                onClick={() =>
                  handleOpenReleaseUrl("https://github.com/gamefab-cn/TurboLane/releases")
                }
                className="px-2.5 py-1.5 rounded-lg bg-[#161e2e] hover:bg-[#1e2940] border border-[#27344d] text-[12px] text-[#b4c2d9] inline-flex items-center gap-1 cursor-pointer"
              >
                <ExternalLink className="w-3.5 h-3.5" />
                Releases
              </button>
              <button
                type="button"
                disabled={checkingUpdate}
                onClick={handleCheckUpdate}
                className="px-3 py-1.5 rounded-lg bg-[#1a2740] hover:bg-[#233454] disabled:opacity-60 border border-[#2f456e] text-[12px] font-medium text-sky-200 inline-flex items-center gap-1.5 cursor-pointer"
              >
                {checkingUpdate ? (
                  <Loader2 className="w-3.5 h-3.5 animate-spin" />
                ) : (
                  <RefreshCw className="w-3.5 h-3.5 text-sky-400" />
                )}
                {checkingUpdate ? "检查中..." : "检查 GitHub 更新"}
              </button>
            </div>
          </div>

          {updateError && (
            <div className="px-3 py-2 rounded-lg bg-rose-500/15 border border-rose-500/35 text-rose-300 text-[12px] break-all">
              {updateError}
            </div>
          )}

          {updateInfo && (
            <div
              className={`rounded-xl border p-3 space-y-2 text-[12px] ${
                updateInfo.hasUpdate
                  ? "bg-sky-500/10 border-sky-500/35"
                  : "bg-emerald-500/10 border-emerald-500/30"
              }`}
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-1.5 font-medium">
                  {updateInfo.hasUpdate ? (
                    <>
                      <Download className="w-4 h-4 text-sky-400 shrink-0" />
                      <span className="text-sky-200">
                        发现新版本 {updateInfo.tagName}（当前 v{updateInfo.currentVersion}）
                      </span>
                    </>
                  ) : (
                    <>
                      <CheckCircle2 className="w-4 h-4 text-emerald-400 shrink-0" />
                      <span className="text-emerald-200">
                        当前已是最新版本（{updateInfo.tagName}）
                      </span>
                    </>
                  )}
                </div>
                {updateInfo.publishedAt && (
                  <span className="text-[11px] text-[#8d9cb5] shrink-0">
                    {updateInfo.publishedAt.slice(0, 10)}
                  </span>
                )}
              </div>

              {updateInfo.releaseNotes && (
                <div className="max-h-[96px] overflow-y-auto rounded-lg bg-[#0d121d] border border-[#22304a] px-2.5 py-2 text-[11.5px] text-[#b9c6db] whitespace-pre-wrap leading-relaxed">
                  {updateInfo.releaseNotes}
                </div>
              )}

              {updateInfo.assetDownloadUrl && updateInfo.assetName ? (
                <div className="text-[11.5px] text-[#9fb0cc] flex items-center justify-between gap-2">
                  <span className="truncate font-mono" title={updateInfo.assetName}>
                    适配安装包: {updateInfo.assetName}
                  </span>
                  {updateInfo.assetSize && (
                    <span className="shrink-0 tabular-nums text-[#7c8ba4]">
                      {formatBytes(updateInfo.assetSize)}
                    </span>
                  )}
                </div>
              ) : (
                <div className="text-[11.5px] text-amber-300/90">
                  未在当前发布页检测到适配本系统的安装包，可点击「打开发布页」手动查看。
                </div>
              )}

              <div className="flex flex-wrap items-center justify-end gap-2 pt-0.5">
                <button
                  type="button"
                  onClick={() => handleOpenReleaseUrl(updateInfo.releaseUrl)}
                  className="px-2.5 py-1.5 rounded-lg bg-[#172133] hover:bg-[#202e47] border border-[#2b3b59] text-[#cfe0fb] text-[11.5px] inline-flex items-center gap-1 cursor-pointer"
                >
                  <ExternalLink className="w-3.5 h-3.5" />
                  打开发布页
                </button>
                {updateInfo.assetDownloadUrl && onDownloadUpdateAsset && (
                  <>
                    <button
                      type="button"
                      disabled={downloadingMode !== null}
                      onClick={() => handleDownloadAsset(false)}
                      className="px-2.5 py-1.5 rounded-lg bg-[#17263d] hover:bg-[#203454] disabled:opacity-60 border border-[#2d4468] text-sky-200 text-[11.5px] font-medium inline-flex items-center gap-1.5 cursor-pointer"
                    >
                      {downloadingMode === "download" ? (
                        <Loader2 className="w-3.5 h-3.5 animate-spin" />
                      ) : (
                        <Download className="w-3.5 h-3.5" />
                      )}
                      {downloadingMode === "download" ? "正在创建下载..." : "仅下载安装包"}
                    </button>
                    <button
                      type="button"
                      disabled={downloadingMode !== null}
                      onClick={() => handleDownloadAsset(true)}
                      className="px-3 py-1.5 rounded-lg bg-sky-600 hover:bg-sky-500 disabled:opacity-60 text-white text-[11.5px] font-medium inline-flex items-center gap-1.5 cursor-pointer"
                    >
                      {downloadingMode === "install" ? (
                        <Loader2 className="w-3.5 h-3.5 animate-spin" />
                      ) : (
                        <Download className="w-3.5 h-3.5" />
                      )}
                      {downloadingMode === "install"
                        ? "正在下载安装包..."
                        : `${updateInfo.hasUpdate ? "下载并安装" : "重新下载并安装"}${
                            updateInfo.assetSize
                              ? ` (${formatBytes(updateInfo.assetSize)})`
                              : ""
                          }`}
                    </button>
                  </>
                )}
              </div>
            </div>
          )}
        </div>

        <div className="flex justify-end gap-2.5 pt-2">
          <button
            type="button"
            onClick={onClose}
            className="px-4 py-2 rounded-lg bg-[#1a2233] text-[#b4c2d9] cursor-pointer"
          >
            取消
          </button>
          <button
            type="submit"
            disabled={saving}
            className="px-5 py-2 rounded-lg bg-blue-600 hover:bg-blue-500 text-white font-medium cursor-pointer"
          >
            {saving ? "保存中..." : "保存配置"}
          </button>
        </div>
      </form>
    </ModalShell>
  );
};

export const RefreshLinkModal: React.FC<{
  task: DownloadTask;
  onClose: () => void;
  onSubmit: (newUrl: string, headers: Record<string, string>) => Promise<void>;
}> = ({ task, onClose, onSubmit }) => {
  const [newUrl, setNewUrl] = useState(task.url);
  const [cookie, setCookie] = useState(task.headers?.Cookie || "");
  const [submitting, setSubmitting] = useState(false);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSubmitting(true);
    try {
      const headers: Record<string, string> = {};
      if (cookie.trim()) headers["Cookie"] = cookie.trim();
      await onSubmit(newUrl.trim(), headers);
      onClose();
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <ModalShell
      title={`刷新过期下载链接 · ${task.name}`}
      icon={<RefreshCw className="w-4 h-4 text-rose-400" />}
      onClose={onClose}
    >
      <form onSubmit={handleSubmit} className="space-y-3.5 text-[13px]">
        <p className="text-[12px] text-[#9fb0cc]">
          保留已下载的分片进度，仅更新有效下载链接与 Cookie 后继续断点续传。
        </p>
        <div>
          <label className="block text-[#9fb0cc] mb-1">新下载链接</label>
          <input
            type="url"
            required
            value={newUrl}
            onChange={(e) => setNewUrl(e.target.value)}
            className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3]"
          />
        </div>
        <div>
          <label className="block text-[#9fb0cc] mb-1">更新 Cookie（可选）</label>
          <input
            type="text"
            value={cookie}
            onChange={(e) => setCookie(e.target.value)}
            className="w-full px-3 py-2 rounded-lg bg-[#0f141f] border border-[#27344d] text-[#e6edf3]"
          />
        </div>
        <div className="flex justify-end gap-2 pt-2">
          <button
            type="button"
            onClick={onClose}
            className="px-4 py-2 rounded-lg bg-[#1a2233] text-[#b4c2d9] cursor-pointer"
          >
            取消
          </button>
          <button
            type="submit"
            disabled={submitting}
            className="px-5 py-2 rounded-lg bg-blue-600 hover:bg-blue-500 text-white font-medium cursor-pointer"
          >
            更新并续传
          </button>
        </div>
      </form>
    </ModalShell>
  );
};

const ModalShell: React.FC<{
  title: string;
  icon: React.ReactNode;
  onClose: () => void;
  children: React.ReactNode;
}> = ({ title, icon, onClose, children }) => (
  <div
    className="fixed inset-0 z-50 bg-black/65 backdrop-blur-xs flex items-center justify-center p-4"
    onClick={onClose}
  >
    <div
      className="w-full max-w-[580px] rounded-2xl bg-[#131a27] border border-[#27344d] shadow-2xl overflow-hidden"
      onClick={(e) => e.stopPropagation()}
    >
      <div className="flex items-center justify-between px-5 py-3.5 border-b border-[#202b40] bg-[#161e2e]">
        <div className="flex items-center gap-2 text-[14px] font-semibold text-[#e6edf3]">
          {icon}
          <span className="truncate">{title}</span>
        </div>
        <button
          type="button"
          onClick={onClose}
          className="p-1 rounded-lg hover:bg-[#222f47] text-[#8d9cb5] hover:text-white cursor-pointer"
        >
          <X className="w-4 h-4" />
        </button>
      </div>
      <div className="p-5 max-h-[82vh] overflow-y-auto">{children}</div>
    </div>
  </div>
);
