import React, { useState } from "react";
import { Check, Download, Film, Link2, Loader2 } from "lucide-react";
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
  onRegisterProtocols: () => Promise<void>;
  onInstallYtdlp: () => Promise<void>;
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
  onRegisterProtocols,
  onInstallYtdlp,
  onToggleSetting,
}) => {
  const [installing, setInstalling] = useState<string | null>(null);
  const [registering, setRegistering] = useState(false);
  const [installingYtdlp, setInstallingYtdlp] = useState(false);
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

  return (
    <aside className="w-[276px] shrink-0 bg-[#101520] border-l border-[#1e2636] p-4 flex flex-col justify-between overflow-y-auto select-none">
      <div>
        <div className="mb-4">
          <h2 className="text-[15px] font-semibold text-[#e6edf3]">浏览器扩展</h2>
          <p className="text-[12px] text-[#7c8ba4] mt-1">
            一键安装扩展、音视频侦测与接管
          </p>
        </div>

        {/* 浏览器一键安装卡片列表 */}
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
                  onClick={() => handleInstall(b.id)}
                  title="点击重新注册并更新离线扩展"
                  className="px-2.5 py-1 rounded-md text-[11.5px] font-medium bg-emerald-500/15 text-emerald-400 border border-emerald-500/30 hover:bg-emerald-500/25 shrink-0 cursor-pointer"
                >
                  已安装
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
                  点击安装
                </button>
              )}
            </div>
          ))}
        </div>

        {/* 可选：手动补充自定义扩展 ID（默认已内置固定扩展 ID，无需填写） */}
        <div className="mt-3">
          <input
            type="text"
            value={customExtId}
            onChange={(e) => setCustomExtId(e.target.value)}
            placeholder="自定义扩展 ID（可选，默认自动匹配）"
            className="w-full px-2.5 py-1.5 rounded-lg bg-[#121824] border border-[#222e45] text-[11.5px] font-mono text-[#c5d4ec] placeholder-[#5f6f8a] focus:outline-none focus:border-blue-500"
          />
        </div>

        <div className="my-4 border-t border-[#1e273a]" />

        {/* 音视频引擎（yt-dlp / FFmpeg）状态卡 */}
        <div className="rounded-xl bg-[#151c2a] border border-[#232f45] p-3 mb-4 space-y-2">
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
          <div className="text-[11px] text-[#7c8ba4] leading-relaxed">
            支持 YouTube / X / 哔哩哔哩 / 抖音等音视频解析下载
            {mediaToolchain.ffmpegFound
              ? " · FFmpeg 混流已就绪"
              : " · 未检测到 FFmpeg（将优先单文件流）"}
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
