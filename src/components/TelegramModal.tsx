import React, { useEffect, useRef, useState } from "react";
import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  KeyRound,
  Loader2,
  LogOut,
  QrCode,
  RefreshCw,
  Send,
  Shield,
  Smartphone,
  X,
} from "lucide-react";
import { api, isTauriRuntime } from "../api/tauri";
import type { AppSettings, TelegramStatus } from "../types/download";

interface TelegramModalProps {
  settings: AppSettings;
  status: TelegramStatus;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onStatusUpdated: (next: TelegramStatus) => void;
  onOpenExplorer?: () => void;
  onClose: () => void;
}

export const TelegramModal: React.FC<TelegramModalProps> = ({
  settings,
  status,
  onSaveSettings,
  onStatusUpdated,
  onOpenExplorer,
  onClose,
}) => {
  const inTauri = isTauriRuntime();
  const [apiId, setApiId] = useState(settings.tgApiId ? String(settings.tgApiId) : "");
  const [apiHash, setApiHash] = useState(settings.tgApiHash || "");
  const [showCustomApi, setShowCustomApi] = useState(
    Boolean(settings.tgApiId && settings.tgApiHash)
  );
  const [proxyUrl, setProxyUrl] = useState(settings.tgProxyUrl || "");
  const [dcPoolSize, setDcPoolSize] = useState(settings.tgDcPoolSize || 4);
  const [tgThreads, setTgThreads] = useState(settings.tgThreads || 4);
  const [useTakeout, setUseTakeout] = useState(settings.tgUseTakeout ?? true);
  const [filenameTemplate, setFilenameTemplate] = useState(
    settings.tgFilenameTemplate || "{name}"
  );

  const [loginMode, setLoginMode] = useState<"qr" | "phone">("qr");
  const [qrSvg, setQrSvg] = useState<string | null>(null);
  const [qrPolling, setQrPolling] = useState(false);

  const [phone, setPhone] = useState("");
  const [code, setCode] = useState("");
  const [codeSent, setCodeSent] = useState(false);
  const [needPassword, setNeedPassword] = useState(false);
  const [passwordHint, setPasswordHint] = useState<string | null>(null);
  const [password, setPassword] = useState("");

  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const pollTimerRef = useRef<number | null>(null);

  const stopPolling = () => {
    if (pollTimerRef.current !== null) {
      window.clearInterval(pollTimerRef.current);
      pollTimerRef.current = null;
    }
    setQrPolling(false);
  };

  useEffect(() => {
    return () => stopPolling();
  }, []);

  const hasCustomApi = Boolean(apiId.trim() && apiHash.trim());

  const persistTgConfig = async (): Promise<boolean> => {
    const trimmedId = apiId.trim();
    const trimmedHash = apiHash.trim();
    let parsedId = 0;
    if (trimmedId || trimmedHash) {
      parsedId = Number.parseInt(trimmedId, 10);
      if (!Number.isFinite(parsedId) || parsedId <= 0 || !trimmedHash) {
        setError("自定义 API ID 与 API Hash 需同时填写；若使用内置凭证请将两项留空");
        return false;
      }
    }
    const cleanProxy = proxyUrl.trim();
    if (cleanProxy && !cleanProxy.toLowerCase().startsWith("socks5://")) {
      setError("代理地址请以 socks5:// 开头，例如 socks5://127.0.0.1:7890");
      return false;
    }

    await onSaveSettings({
      ...settings,
      tgApiId: parsedId,
      tgApiHash: trimmedHash,
      tgProxyUrl: cleanProxy,
      tgDcPoolSize: dcPoolSize,
      tgThreads: tgThreads,
      tgUseTakeout: useTakeout,
      tgFilenameTemplate: filenameTemplate.trim() || "{name}",
    });
    return true;
  };

  const handleSaveConfig = async () => {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      const ok = await persistTgConfig();
      if (ok && inTauri) {
        const nextStatus = await api.tgGetStatus();
        onStatusUpdated(nextStatus);
        setMessage("Telegram 连接池与代理配置已保存");
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const runQrPollOnce = async () => {
    const res = await api.tgPollQrLogin();
    if (res.status === "authorized") {
      stopPolling();
      setQrSvg(null);
      setNeedPassword(false);
      if (res.account) onStatusUpdated(res.account);
      setMessage("扫码登录成功！现在可以直接粘贴公开/私有/受限频道链接进行多线程高速下载。");
    } else if (res.status === "password_required") {
      stopPolling();
      setQrSvg(null);
      setNeedPassword(true);
      setPasswordHint(res.passwordHint);
      setMessage("已扫码确认，请输入两步验证（2FA）云密码完成登录");
    } else if (res.qrSvg) {
      setQrSvg(res.qrSvg);
    }
  };

  const handleStartQrLogin = async () => {
    setError(null);
    setMessage(null);
    setNeedPassword(false);
    setBusy(true);
    try {
      const ok = await persistTgConfig();
      if (!ok) return;
      if (!inTauri) {
        setMessage("预览模式：桌面端将实时连接 MTProto 并生成扫码二维码");
        return;
      }
      await runQrPollOnce();
      stopPolling();
      setQrPolling(true);
      pollTimerRef.current = window.setInterval(() => {
        runQrPollOnce().catch((err) => {
          stopPolling();
          setError(String(err));
        });
      }, 2500);
    } catch (e) {
      stopPolling();
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleSendPhoneCode = async () => {
    if (!phone.trim()) {
      setError("请输入含国家区号的手机号，例如 +8613800138000");
      return;
    }
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      const ok = await persistTgConfig();
      if (!ok || !inTauri) return;
      await api.tgRequestPhoneCode(phone.trim());
      setCodeSent(true);
      setMessage("验证码已发送至您的 Telegram 客户端或短信，请查收");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleSubmitCode = async () => {
    if (!code.trim()) return;
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      const res = await api.tgSubmitPhoneCode(code.trim());
      if (res.status === "authorized") {
        if (res.account) onStatusUpdated(res.account);
        setCodeSent(false);
        setMessage("Telegram 登录成功！");
      } else if (res.status === "password_required") {
        setNeedPassword(true);
        setPasswordHint(res.passwordHint);
        setMessage("账号开启了两步验证，请输入 2FA 云密码");
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleSubmit2fa = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!password) return;
    setBusy(true);
    setError(null);
    try {
      const res = await api.tgSubmit2faPassword(password);
      if (res.status === "authorized") {
        if (res.account) onStatusUpdated(res.account);
        setNeedPassword(false);
        setPassword("");
        setMessage("2FA 校验通过，Telegram 登录成功！");
      }
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleLogout = async () => {
    if (!inTauri) return;
    setBusy(true);
    setError(null);
    try {
      stopPolling();
      await api.tgLogout();
      const next = await api.tgGetStatus();
      onStatusUpdated(next);
      setMessage("已退出 Telegram 账号并清理本地会话");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 bg-black/65 backdrop-blur-xs flex items-center justify-center p-4"
      onClick={onClose}
    >
      <div
        className="w-full max-w-[600px] max-h-[90vh] flex flex-col rounded-2xl bg-[#131a27] border border-[#27344d] shadow-2xl overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        {/* 标题栏 */}
        <div className="flex items-center justify-between px-5 py-3.5 border-b border-[#202b40] bg-[#161e2e] shrink-0">
          <div className="flex items-center gap-2 text-[14px] font-semibold text-[#e6edf3]">
            <Send className="w-4 h-4 text-sky-400" />
            <span>Telegram MTProto 引擎 · 账号与多 DC 连接池</span>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="p-1 rounded-lg hover:bg-[#222f47] text-[#8d9cb5] hover:text-white cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="p-5 overflow-y-auto space-y-4 text-[13px]">
          {/* 登录状态卡片 */}
          <div className="rounded-xl bg-[#101622] border border-[#222f46] p-3.5 flex items-center justify-between gap-3">
            <div className="flex items-center gap-3 min-w-0">
              <div
                className={`w-9 h-9 rounded-full flex items-center justify-center shrink-0 ${
                  status.authorized
                    ? "bg-emerald-500/15 text-emerald-400 border border-emerald-500/30"
                    : "bg-sky-500/15 text-sky-400 border border-sky-500/30"
                }`}
              >
                {status.authorized ? (
                  <CheckCircle2 className="w-5 h-5" />
                ) : (
                  <Send className="w-4 h-4" />
                )}
              </div>
              <div className="min-w-0">
                <div className="font-semibold text-[#e6edf3] truncate">
                  {status.authorized
                    ? `${status.displayName || "已登录"}${
                        status.username ? ` (@${status.username})` : ""
                      }`
                    : "未登录 Telegram 账号"}
                </div>
                <div className="text-[11.5px] text-[#7f8fa9]">
                  {status.authorized
                    ? `Home DC${status.homeDc} · ${status.poolSize} 条并发连接 · ${
                        status.useTakeout ? "Takeout 防限流已启用" : "标准通道"
                      }`
                    : "登录后可高速多线程下载公开频道、私有频道及防转发受限媒体"}
                </div>
              </div>
            </div>

            {status.authorized && (
              <div className="flex items-center gap-2 shrink-0">
                {onOpenExplorer && (
                  <button
                    type="button"
                    onClick={onOpenExplorer}
                    className="px-3 py-1.5 rounded-lg bg-sky-600 hover:bg-sky-500 text-white text-[12px] font-medium inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    <Send className="w-3.5 h-3.5" />
                    浏览频道与转发
                  </button>
                )}
                <button
                  type="button"
                  disabled={busy}
                  onClick={handleLogout}
                  className="px-3 py-1.5 rounded-lg bg-rose-500/15 hover:bg-rose-500/25 border border-rose-500/30 text-rose-300 text-[12px] inline-flex items-center gap-1.5 cursor-pointer"
                >
                  <LogOut className="w-3.5 h-3.5" />
                  退出登录
                </button>
              </div>
            )}
          </div>

          {/* 代理 + 多 DC 连接池 + 可选自定义 API 凭证 */}
          <div className="rounded-xl bg-[#101622] border border-[#222f46] p-4 space-y-3">
            <div className="flex items-center justify-between gap-2">
              <span className="text-[12.5px] font-semibold text-[#dce5f4]">
                SOCKS5 代理与多 DC 连接池
              </span>
              <span
                className={`text-[11px] px-2 py-0.5 rounded-full border ${
                  hasCustomApi
                    ? "bg-sky-500/10 border-sky-500/30 text-sky-300"
                    : "bg-emerald-500/10 border-emerald-500/30 text-emerald-300"
                }`}
              >
                {hasCustomApi ? "使用自定义 API 凭证" : "已内置默认 API 凭证 · 免申请直登"}
              </span>
            </div>

            <div>
              <label className="block text-[12px] text-[#9fb0cc] mb-1">
                SOCKS5 代理地址（可选，如使用 Clash / v2ray 等代理）
              </label>
              <input
                type="text"
                value={proxyUrl}
                onChange={(e) => setProxyUrl(e.target.value)}
                placeholder="socks5://127.0.0.1:7890"
                className="w-full px-3 py-1.5 rounded-lg bg-[#0c111a] border border-[#27344d] text-[#e6edf3] font-mono text-[12px]"
              />
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-[12px] text-[#9fb0cc] mb-1">
                  多 DC 连接池大小 ({dcPoolSize} 条并发连接)
                </label>
                <input
                  type="range"
                  min={1}
                  max={8}
                  value={dcPoolSize}
                  onChange={(e) => setDcPoolSize(Number(e.target.value))}
                  className="w-full accent-sky-500"
                />
              </div>
              <div>
                <label className="block text-[12px] text-[#9fb0cc] mb-1">
                  单文件分块线程数 ({tgThreads} 线程 · 512KB/块)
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
            </div>

            <div>
              <div className="flex items-center justify-between mb-1">
                <label className="text-[12px] text-[#9fb0cc]">
                  自定义下载文件名模板
                </label>
                <span className="text-[11px] text-[#7c8ba4] font-mono">
                  预览:{" "}
                  {(filenameTemplate.trim() || "{name}")
                    .replace(/\{name\}/g, "demo_4k.mp4")
                    .replace(/\{stem\}/g, "demo_4k")
                    .replace(/\{ext\}/g, "mp4")
                    .replace(/\{id\}/g, "4096")
                    .replace(/\{peer\}/g, "TechChannel")
                    .replace(/\{date\}/g, "20260520")
                    .replace(/\{time\}/g, "143022")
                    .replace(/\{type\}/g, "video")
                    .replace(/\{dc\}/g, "2")}
                </span>
              </div>
              <input
                type="text"
                value={filenameTemplate}
                onChange={(e) => setFilenameTemplate(e.target.value)}
                placeholder="{name}"
                className="w-full px-3 py-1.5 rounded-lg bg-[#0c111a] border border-[#27344d] text-[#e6edf3] font-mono text-[12px]"
              />
              <div className="flex flex-wrap items-center gap-1.5 mt-1.5">
                {[
                  "{name}",
                  "{id}_{name}",
                  "{date}_{id}_{name}",
                  "{peer}_{id}_{name}",
                  "{type}_{date}_{stem}.{ext}",
                ].map((preset) => (
                  <button
                    key={preset}
                    type="button"
                    onClick={() => setFilenameTemplate(preset)}
                    className={`px-2 py-0.5 rounded text-[11px] font-mono border cursor-pointer transition-colors ${
                      filenameTemplate === preset
                        ? "bg-sky-500/20 border-sky-500/60 text-sky-300"
                        : "bg-[#141c2b] border-[#25324a] text-[#8d9cb5] hover:text-white"
                    }`}
                  >
                    {preset}
                  </button>
                ))}
              </div>
              <div className="text-[10.5px] text-[#6d7c96] mt-1">
                支持占位符: {"{name}"} 原名 · {"{stem}"} 主名 · {"{ext}"} 扩展名 · {"{id}"} 消息ID ·{" "}
                {"{peer}"} 频道 · {"{date}"} 日期 · {"{time}"} 时间 · {"{type}"} 类型 · {"{dc}"} DC
              </div>
            </div>

            {/* 可选高级项：自定义 API ID / API Hash */}
            <div className="rounded-lg bg-[#0c111a]/70 border border-[#202c42] px-3 py-2">
              <div className="flex items-center justify-between gap-2">
                <button
                  type="button"
                  onClick={() => setShowCustomApi((v) => !v)}
                  className="flex items-center gap-1.5 text-[12px] text-[#9fb0cc] hover:text-[#e6edf3] cursor-pointer"
                >
                  {showCustomApi ? (
                    <ChevronDown className="w-3.5 h-3.5 text-sky-400" />
                  ) : (
                    <ChevronRight className="w-3.5 h-3.5 text-[#7c8ba4]" />
                  )}
                  <span>高级：自定义 API 凭证（可选，留空自动使用内置默认）</span>
                </button>
                {(apiId.trim() || apiHash.trim()) && (
                  <button
                    type="button"
                    onClick={() => {
                      setApiId("");
                      setApiHash("");
                    }}
                    className="text-[11px] text-sky-400 hover:text-sky-300 cursor-pointer"
                  >
                    恢复内置默认
                  </button>
                )}
              </div>

              {showCustomApi && (
                <div className="mt-2.5 space-y-2">
                  <div className="grid grid-cols-2 gap-3">
                    <div>
                      <label className="block text-[11.5px] text-[#8d9cb5] mb-1">
                        自定义 API ID
                      </label>
                      <input
                        type="text"
                        value={apiId}
                        onChange={(e) => setApiId(e.target.value)}
                        placeholder="留空使用内置凭证"
                        className="w-full px-3 py-1.5 rounded-lg bg-[#0c111a] border border-[#27344d] text-[#e6edf3] font-mono text-[12px]"
                      />
                    </div>
                    <div>
                      <label className="block text-[11.5px] text-[#8d9cb5] mb-1">
                        自定义 API Hash
                      </label>
                      <input
                        type="password"
                        value={apiHash}
                        onChange={(e) => setApiHash(e.target.value)}
                        placeholder="留空使用内置凭证"
                        className="w-full px-3 py-1.5 rounded-lg bg-[#0c111a] border border-[#27344d] text-[#e6edf3] font-mono text-[12px]"
                      />
                    </div>
                  </div>
                  <div className="text-[11px] text-[#6d7c96]">
                    默认已内置凭证，无需申请即可直接扫码登录；若长期高频批量下载，可在 my.telegram.org 申请个人凭证填入以降低风控概率。
                  </div>
                </div>
              )}
            </div>

            <div className="flex items-center justify-between pt-1">
              <label className="flex items-center gap-2 text-[12px] text-[#c5d0e3] cursor-pointer">
                <input
                  type="checkbox"
                  checked={useTakeout}
                  onChange={(e) => setUseTakeout(e.target.checked)}
                  className="accent-sky-500"
                />
                <Shield className="w-3.5 h-3.5 text-emerald-400" />
                <span>启用 Takeout 会话（降低批量下载限流与 FLOOD_WAIT）</span>
              </label>
              <button
                type="button"
                disabled={busy}
                onClick={handleSaveConfig}
                className="px-3.5 py-1.5 rounded-lg bg-[#1c273d] hover:bg-[#253452] border border-[#32466b] text-[12px] text-[#e6edf3] cursor-pointer"
              >
                保存配置
              </button>
            </div>
          </div>

          {/* 登录区域（未登录时展示） */}
          {!status.authorized && (
            <div className="rounded-xl bg-[#101622] border border-[#222f46] p-4 space-y-3.5">
              {needPassword ? (
                <form onSubmit={handleSubmit2fa} className="space-y-3">
                  <div className="flex items-center gap-2 text-[#e6edf3] font-medium">
                    <KeyRound className="w-4 h-4 text-amber-400" />
                    <span>输入 Telegram 两步验证（2FA）云密码</span>
                  </div>
                  {passwordHint && (
                    <div className="text-[12px] text-[#8d9cb5]">
                      密码提示: {passwordHint}
                    </div>
                  )}
                  <input
                    type="password"
                    required
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    placeholder="请输入 2FA 云密码"
                    className="w-full px-3 py-2 rounded-lg bg-[#0c111a] border border-[#27344d] text-[#e6edf3]"
                  />
                  <button
                    type="submit"
                    disabled={busy}
                    className="px-4 py-2 rounded-lg bg-sky-600 hover:bg-sky-500 text-white font-medium cursor-pointer"
                  >
                    {busy ? "验证中..." : "确认登录"}
                  </button>
                </form>
              ) : (
                <>
                  <div className="flex gap-2">
                    <button
                      type="button"
                      onClick={() => {
                        stopPolling();
                        setLoginMode("qr");
                      }}
                      className={`flex-1 py-2 rounded-lg text-[12.5px] font-medium border inline-flex items-center justify-center gap-1.5 cursor-pointer ${
                        loginMode === "qr"
                          ? "bg-sky-600/20 border-sky-500 text-sky-300"
                          : "bg-[#141b28] border-[#253147] text-[#8d9cb5]"
                      }`}
                    >
                      <QrCode className="w-4 h-4" />
                      扫码登录（推荐）
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        stopPolling();
                        setLoginMode("phone");
                      }}
                      className={`flex-1 py-2 rounded-lg text-[12.5px] font-medium border inline-flex items-center justify-center gap-1.5 cursor-pointer ${
                        loginMode === "phone"
                          ? "bg-sky-600/20 border-sky-500 text-sky-300"
                          : "bg-[#141b28] border-[#253147] text-[#8d9cb5]"
                      }`}
                    >
                      <Smartphone className="w-4 h-4" />
                      手机号验证码登录
                    </button>
                  </div>

                  {loginMode === "qr" ? (
                    <div className="flex flex-col items-center py-2 space-y-3">
                      {qrSvg ? (
                        <>
                          <div
                            className="p-3 rounded-xl bg-white shadow-lg"
                            dangerouslySetInnerHTML={{ __html: qrSvg }}
                          />
                          <div className="text-[12px] text-[#9fb0cc] text-center">
                            打开手机 Telegram → 设置 → 设备 → 关联桌面设备，扫描上方二维码
                          </div>
                          {qrPolling && (
                            <div className="inline-flex items-center gap-1.5 text-[11.5px] text-sky-400">
                              <Loader2 className="w-3.5 h-3.5 animate-spin" />
                              等待手机端确认登录...
                            </div>
                          )}
                        </>
                      ) : (
                        <button
                          type="button"
                          disabled={busy}
                          onClick={handleStartQrLogin}
                          className="px-5 py-2.5 rounded-lg bg-sky-600 hover:bg-sky-500 disabled:opacity-50 text-white font-medium inline-flex items-center gap-2 cursor-pointer"
                        >
                          {busy ? (
                            <Loader2 className="w-4 h-4 animate-spin" />
                          ) : (
                            <QrCode className="w-4 h-4" />
                          )}
                          生成扫码登录二维码
                        </button>
                      )}
                      {qrSvg && (
                        <button
                          type="button"
                          onClick={handleStartQrLogin}
                          className="text-[11.5px] text-[#8d9cb5] hover:text-white inline-flex items-center gap-1 cursor-pointer"
                        >
                          <RefreshCw className="w-3 h-3" />
                          刷新二维码
                        </button>
                      )}
                    </div>
                  ) : (
                    <div className="space-y-3">
                      <div className="flex gap-2">
                        <input
                          type="text"
                          value={phone}
                          onChange={(e) => setPhone(e.target.value)}
                          placeholder="+8613800138000"
                          className="flex-1 px-3 py-2 rounded-lg bg-[#0c111a] border border-[#27344d] text-[#e6edf3]"
                        />
                        <button
                          type="button"
                          disabled={busy}
                          onClick={handleSendPhoneCode}
                          className="px-4 py-2 rounded-lg bg-sky-600 hover:bg-sky-500 text-white font-medium shrink-0 cursor-pointer"
                        >
                          发送验证码
                        </button>
                      </div>
                      {codeSent && (
                        <div className="flex gap-2">
                          <input
                            type="text"
                            value={code}
                            onChange={(e) => setCode(e.target.value)}
                            placeholder="输入 5 位登录验证码"
                            className="flex-1 px-3 py-2 rounded-lg bg-[#0c111a] border border-[#27344d] text-[#e6edf3]"
                          />
                          <button
                            type="button"
                            disabled={busy}
                            onClick={handleSubmitCode}
                            className="px-4 py-2 rounded-lg bg-emerald-600 hover:bg-emerald-500 text-white font-medium shrink-0 cursor-pointer"
                          >
                            验证并登录
                          </button>
                        </div>
                      )}
                    </div>
                  )}
                </>
              )}
            </div>
          )}

          {message && (
            <div className="px-3 py-2 rounded-lg bg-emerald-500/15 border border-emerald-500/30 text-emerald-300 text-[12px]">
              {message}
            </div>
          )}
          {error && (
            <div className="px-3 py-2 rounded-lg bg-rose-500/15 border border-rose-500/30 text-rose-300 text-[12px]">
              {error}
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
