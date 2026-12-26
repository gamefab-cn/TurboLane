import React, { useState } from "react";
import { Check, Copy, Download, Film, FolderOpen, Link2, Loader2 } from "lucide-react";
import type {
  AppSettings,
  BrowserIntegrationStatus,
  MediaToolchainStatus,
} from "../types/download";
import { BraveIcon, ChromeIcon, EdgeIcon, FirefoxIcon } from "./BrandIcons";

interface ExtensionPanelProps {
  status: BrowserIntegrationStatus;
  mediaToolchain: MediaToolchainStatus;
  settings: AppSettings;
  onInstallBrowser: (
    browser: "chrome" | "edge" | "brave" | "firefox",
    customExtensionId?: string
  ) => Promise<void>;
  onOpenExtensionDir: () => Promise<void>;
  onRegisterProtocols: () => Promise<void>;
  onInstallYtdlp: () => Promise<void>;
  onInstallDeno: () => Promise<void>;
  onInstallFfmpeg: () => Promise<void>;
  onToggleSetting: (
    key: "smartMagnetDetect" | "takeoverBrowserDownloads" | "mediaSniffing",
    value: boolean
  ) => void;
}

export const ExtensionPanel: React.FC<ExtensionPanelProps> = ({
  status,
  mediaToolchain,
  settings,
  onInstallBrowser,
  onOpenExtensionDir,
  onRegisterProtocols,
  onInstallYtdlp,
  onInstallDeno,
  onInstallFfmpeg,
  onToggleSetting,
}) => {
  const [installing, setInstalling] = useState<string | null>(null);
  const [openingDir, setOpeningDir] = useState(false);
  const [copiedPath, setCopiedPath] = useState(false);
  const [registering, setRegistering] = useState(false);
  const [installingYtdlp, setInstallingYtdlp] = useState(false);
  const [installingDeno, setInstallingDeno] = useState(false);
  const [installingFfmpeg, setInstallingFfmpeg] = useState(false);
  const [customExtId, setCustomExtId] = useState("");

  const browsers: {
    id: "chrome" | "edge" | "brave" | "firefox";
    name: string;
    installed: boolean;
    icon: React.ReactNode;
  }[] = [
    {
      id: "chrome",
      name: "Chrome 浏览器扩展",
      installed: status.chromeHostInstalled,
      icon: <ChromeIcon className="w-6 h-6 shrink-0" />,
    },
    {
      id: "edge",
      name: "Edge 浏览器扩展",
      installed: status.edgeHostInstalled,
      icon: <EdgeIcon className="w-6 h-6 shrink-0" />,
    },
    {
      id: "brave",
      name: "Brave 浏览器扩展",
      installed: status.braveHostInstalled,
      icon: <BraveIcon className="w-6 h-6 shrink-0" />,
    },
    {
      id: "firefox",
      name: "Firefox 浏览器扩展",
      installed: status.firefoxHostInstalled,
      icon: <FirefoxIcon className="w-6 h-6 shrink-0" />,
    },
  ];

  const handleInstall = async (id: "chrome" | "edge" | "brave" | "firefox") => {
    setInstalling(id);
    try {
      await onInstallBrowser(id, customExtId.trim() || undefined);
    } finally {
      setInstalling(null);
    }
  };

  const handleOpenDir = async () => {
    setOpeningDir(true);
    try {
      await onOpenExtensionDir();
    } finally {
      setOpeningDir(false);
    }
  };

  const handleCopyPath = () => {
    if (!status.extensionDir) return;
    navigator.clipboard?.writeText(status.extensionDir).catch(() => {});
    setCopiedPath(true);
    setTimeout(() => setCopiedPath(false), 1800);
  };

  const handleRegister = async () => {
    setRegistering(true);
    try {
      await onRegisterProtocols();
    } finally {
      setRegistering(false);
    }
  };

  const handleInstallYtdlp = async () => {
    setInstallingYtdlp(true);
    try {
      await onInstallYtdlp();
    } finally {
      setInstallingYtdlp(false);
    }
  };

  const handleInstallDeno = async () => {
    setInstallingDeno(true);
    try {
      await onInstallDeno();
    } finally {
      setInstallingDeno(false);
    }
  };

  const handleInstallFfmpeg = async () => {
    setInstallingFfmpeg(true);
    try {
      await onInstallFfmpeg();
    } finally {
      setInstallingFfmpeg(false);
    }
  };

  return (
    <aside className="w-[276px] shrink-0 bg-[#101520] border-l border-[#1e2636] p-4 flex flex-col justify-between overflow-y-auto select-none">
      <div>
        <div className="mb-4">
          <h2 className="text-[15px] font-semibold text-[#e6edf3]">浏览器扩展</h2>
          <p className="text-[12px] text-[#7c8ba4] mt-1">
            注册通信桥并加载离线扩展目录
          </p>
        </div>

        {/* 浏览器一键注册卡片列表 */}
        <div className="space-y-2.5">
          {browsers.map((b) => (
            <div
              key={b.id}
              className="rounded-xl bg-[#151c2a] border border-[#232f45] px-3 py-2.5 flex items-center justify-between gap-2"
            >
              <div className="flex items-center gap-2.5 min-w-0">
                {b.icon}
                <span className="text-[13px] font-medium text-[#dce5f4] truncate">
                  {b.name}
                </span>
              </div>

              {b.installed ? (
                <button
                  type="button"
                  disabled={installing === b.id}
                  onClick={() => handleInstall(b.id)}
                  title="Native Host 已注册；点击可刷新离线扩展并自动打开目录"
                  className="px-2 py-1 rounded-md text-[11px] font-medium bg-emerald-500/15 text-emerald-400 border border-emerald-500/30 hover:bg-emerald-500/25 shrink-0 inline-flex items-center gap-1 cursor-pointer"
                >
                  {installing === b.id && (
                    <Loader2 className="w-3 h-3 animate-spin" />
                  )}
                  Host 已注册
                </button>
              ) : (
                <button
                  type="button"
                  disabled={installing === b.id}
                  onClick={() => handleInstall(b.id)}
                  className="px-2.5 py-1 rounded-md text-[11.5px] font-medium bg-blue-600 hover:bg-blue-500 disabled:opacity-60 text-white shrink-0 inline-flex items-center gap-1 cursor-pointer"
                >
                  {installing === b.id && (
                    <Loader2 className="w-3 h-3 animate-spin" />
                  )}
                  注册并打开
                </button>
              )}
            </div>
          ))}
        </div>

        {/* 离线扩展目录与两步加载指引（Chromium/Brave 禁止静默注入未上架扩展，需手动选择一次目录） */}
        <div className="mt-3 rounded-xl bg-[#131a28] border border-[#222e45] p-2.5 space-y-2">
          <div className="flex items-center justify-between text-[11.5px]">
            <span className="font-medium text-[#cbd5e1]">离线扩展目录</span>
            <span className="text-[10.5px] text-[#6d7d99]">未打包加载</span>
          </div>
          {status.extensionDir && (
            <div
              title={status.extensionDir}
              className="px-2 py-1 rounded bg-[#0e1420] border border-[#1d273b] text-[10.5px] font-mono text-[#93a8c8] truncate select-text"
            >
              {status.extensionDir}
            </div>
          )}
          <div className="grid grid-cols-2 gap-1.5">
            <button
              type="button"
              disabled={openingDir}
              onClick={handleOpenDir}
              className="py-1.5 px-2 rounded-lg bg-[#1a253b] hover:bg-[#22314f] border border-[#2c3d5e] text-[11.5px] font-medium text-[#d8e6fc] inline-flex items-center justify-center gap-1 cursor-pointer"
            >
              {openingDir ? (
                <Loader2 className="w-3 h-3 animate-spin" />
              ) : (
                <FolderOpen className="w-3.5 h-3.5 text-blue-400" />
              )}
              打开目录
            </button>
            <button
              type="button"
              onClick={handleCopyPath}
              disabled={!status.extensionDir}
              className="py-1.5 px-2 rounded-lg bg-[#161e2e] hover:bg-[#1e2940] border border-[#26344f] text-[11.5px] font-medium text-[#cbd5e1] inline-flex items-center justify-center gap-1 cursor-pointer disabled:opacity-50"
            >
              {copiedPath ? (
                <Check className="w-3.5 h-3.5 text-emerald-400" />
              ) : (
                <Copy className="w-3.5 h-3.5 text-[#8da2c2]" />
              )}
              {copiedPath ? "已复制" : "复制路径"}
            </button>
          </div>
          <div className="text-[10.5px] text-[#7c8ba4] leading-relaxed">
            在浏览器扩展页开启「开发者模式」→ 点击「加载未打包的扩展程序」→ 选择上方目录即可。
          </div>
        </div>

        {/* 可选：手动补充自定义扩展 ID（默认已内置固定扩展 ID，无需填写） */}
        <div className="mt-2.5">
          <input
            type="text"
            value={customExtId}
            onChange={(e) => setCustomExtId(e.target.value)}
            placeholder="自定义扩展 ID（可选，默认自动匹配）"
            className="w-full px-2.5 py-1.5 rounded-lg bg-[#121824] border border-[#222e45] text-[11.5px] font-mono text-[#c5d4ec] placeholder-[#5f6f8a] focus:outline-none focus:border-blue-500"
          />
        </div>

        <div className="my-4 border-t border-[#1e273a]" />

        {/* 音视频引擎（yt-dlp / JS 运行时 / FFmpeg）状态卡 */}
        <div className="rounded-xl bg-[#151c2a] border border-[#232f45] p-3 mb-4 space-y-2.5">
          <div className="flex items-center justify-between">
            <span className="inline-flex items-center gap-1.5 text-[12.5px] font-semibold text-[#e6edf3]">
              <Film className="w-3.5 h-3.5 text-sky-400" />
              音视频引擎 (yt-dlp)
            </span>
            <span
              className={`text-[10.5px] px-1.5 py-0.5 rounded font-medium ${
                mediaToolchain.ytdlpFound
                  ? "bg-emerald-500/15 text-emerald-400"
                  : "bg-amber-500/15 text-amber-300"
              }`}
            >
              {mediaToolchain.ytdlpFound
                ? mediaToolchain.ytdlpVersion || "就绪"
                : "未安装"}
            </span>
          </div>

          {/* 依赖状态明细：YouTube EJS JS 运行时 & FFmpeg 混流器 */}
          <div className="space-y-1.5 text-[11px]">
            <div className="flex items-center justify-between gap-2 px-2 py-1 rounded bg-[#101624] border border-[#1e2940]">
              <span className="text-[#9fb0cc] truncate" title="YouTube 新版解签名必需 (Deno / Node)">
                JS 运行时 (YouTube)
              </span>
              {mediaToolchain.jsRuntimeFound ? (
                <span className="text-emerald-400 font-medium shrink-0">
                  {mediaToolchain.jsRuntimeKind?.toUpperCase() || "就绪"}
                </span>
              ) : (
                <button
                  type="button"
                  disabled={installingDeno}
                  onClick={handleInstallDeno}
                  className="px-1.5 py-0.5 rounded bg-amber-500/20 hover:bg-amber-500/30 text-amber-300 border border-amber-500/35 inline-flex items-center gap-1 cursor-pointer shrink-0"
                >
                  {installingDeno && <Loader2 className="w-2.5 h-2.5 animate-spin" />}
                  {installingDeno ? "安装中..." : "安装 Deno"}
                </button>
              )}
            </div>

            <div className="flex items-center justify-between gap-2 px-2 py-1 rounded bg-[#101624] border border-[#1e2940]">
              <span className="text-[#9fb0cc] truncate" title="B站 / YouTube 1080P+ DASH 音视频混流必需">
                FFmpeg 混流 (HD/4K)
              </span>
              {mediaToolchain.ffmpegFound ? (
                <span className="text-emerald-400 font-medium shrink-0">已就绪</span>
              ) : (
                <button
                  type="button"
                  disabled={installingFfmpeg}
                  onClick={handleInstallFfmpeg}
                  className="px-1.5 py-0.5 rounded bg-amber-500/20 hover:bg-amber-500/30 text-amber-300 border border-amber-500/35 inline-flex items-center gap-1 cursor-pointer shrink-0"
                >
                  {installingFfmpeg && <Loader2 className="w-2.5 h-2.5 animate-spin" />}
                  {installingFfmpeg ? "安装中..." : "安装 FFmpeg"}
                </button>
              )}
            </div>
          </div>

          <button
            type="button"
            disabled={installingYtdlp}
            onClick={handleInstallYtdlp}
            className="w-full py-1.5 px-2.5 rounded-lg bg-[#1b273e] hover:bg-[#233250] disabled:opacity-60 border border-[#2e4063] text-[11.5px] font-medium text-[#d8e6fc] flex items-center justify-center gap-1.5 transition-colors cursor-pointer"
          >
            {installingYtdlp ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            ) : (
              <Download className="w-3.5 h-3.5 text-sky-400" />
            )}
            <span>
              {installingYtdlp
                ? "正在下载官方 yt-dlp..."
                : mediaToolchain.ytdlpFound
                ? "更新内置 yt-dlp"
                : "一键安装 yt-dlp"}
            </span>
          </button>
        </div>

        {/* 接管与智能识别开关 */}
        <div className="space-y-3.5">
          <div className="flex items-start justify-between gap-3">
            <div>
              <div className="text-[13px] font-medium text-[#e6edf3]">
                在线音视频侦测
              </div>
              <div className="text-[11px] text-[#7c8ba4] mt-0.5">
                YouTube / X / B站 / 抖音 / M3U8
              </div>
            </div>
            <ToggleSwitch
              checked={settings.mediaSniffing}
              onChange={(val) => onToggleSetting("mediaSniffing", val)}
            />
          </div>

          <div className="flex items-start justify-between gap-3">
            <div>
              <div className="text-[13px] font-medium text-[#e6edf3]">
                磁力智能识别
              </div>
              <div className="text-[11px] text-[#7c8ba4] mt-0.5">
                自动识别网页磁力链接与 Hash
              </div>
            </div>
            <ToggleSwitch
              checked={settings.smartMagnetDetect}
              onChange={(val) => onToggleSetting("smartMagnetDetect", val)}
            />
          </div>

          <div className="flex items-start justify-between gap-3">
            <div>
              <div className="text-[13px] font-medium text-[#e6edf3]">
                接管系统下载
              </div>
              <div className="text-[11px] text-[#7c8ba4] mt-0.5">
                拦截浏览器默认下载任务
              </div>
            </div>
            <ToggleSwitch
              checked={settings.takeoverBrowserDownloads}
              onChange={(val) =>
                onToggleSetting("takeoverBrowserDownloads", val)
              }
            />
          </div>
        </div>

        {/* 系统 magnet: / .torrent 协议关联 */}
        <div className="mt-4 pt-4 border-t border-[#1e273a]">
          <button
            type="button"
            disabled={registering}
            onClick={handleRegister}
            className="w-full py-2 px-3 rounded-lg bg-[#172033] hover:bg-[#1d2840] border border-[#283652] text-[12px] text-[#c5d4ec] flex items-center justify-center gap-1.5 transition-colors cursor-pointer"
          >
            {registering ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            ) : status.magnetProtocolRegistered ? (
              <Check className="w-3.5 h-3.5 text-emerald-400" />
            ) : (
              <Link2 className="w-3.5 h-3.5 text-blue-400" />
            )}
            <span>
              {status.magnetProtocolRegistered
                ? "已关联 magnet: 与 .torrent"
                : "注册 magnet: / .torrent 协议"}
            </span>
          </button>
        </div>
      </div>

      {/* 底部 Native Messaging 运行状态 */}
      <div className="pt-4 mt-4 border-t border-[#1e273a] flex items-center gap-2 text-[12px] text-[#8b9bb5]">
        <span
          className={`w-2 h-2 rounded-full ${
            status.nativeHostRunning
              ? "bg-emerald-400 shadow-[0_0_8px_rgba(52,211,153,0.8)]"
              : "bg-amber-400"
          }`}
        />
        <span>
          Native Messaging 服务:{" "}
          <strong className="text-[#c8d5ea] font-medium">
            {status.nativeHostRunning ? "运行中" : "待机"}
          </strong>
        </span>
      </div>
    </aside>
  );
};

const ToggleSwitch: React.FC<{
  checked: boolean;
  onChange: (next: boolean) => void;
}> = ({ checked, onChange }) => (
  <button
    type="button"
    role="switch"
    aria-checked={checked}
    onClick={() => onChange(!checked)}
    className={`w-10 h-5.5 rounded-full transition-colors p-0.5 shrink-0 cursor-pointer ${
      checked ? "bg-emerald-500" : "bg-[#2a3449]"
    }`}
  >
    <div
      className={`w-4.5 h-4.5 rounded-full bg-white shadow transition-transform ${
        checked ? "translate-x-[18px]" : "translate-x-0"
      }`}
    />
  </button>
);
