import React, { useState } from "react";
import { FolderOpen, Globe, Magnet, RefreshCw, Settings, Upload, X } from "lucide-react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import type { AppSettings, DownloadTask } from "../types/download";
import { isTauriRuntime } from "../api/tauri";
import { formatBytes } from "../utils/format";

interface NewTaskModalProps {
  initialMode: "http" | "magnet";
  defaultDir: string;
  defaultThreads: number;
  onClose: () => void;
  onSubmitHttp: (payload: {
    url: string;
    filename?: string;
    saveDir?: string;
    threads: number;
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
}

export const NewTaskModal: React.FC<NewTaskModalProps> = ({
  initialMode,
  defaultDir,
  defaultThreads,
  onClose,
  onSubmitHttp,
  onSubmitMagnet,
  onSubmitTorrentFile,
}) => {
  const [mode, setMode] = useState<"http" | "magnet">(initialMode);
  const [url, setUrl] = useState("");
  const [filename, setFilename] = useState("");
  const [saveDir, setSaveDir] = useState(defaultDir);
  const [threads, setThreads] = useState(defaultThreads);
  const [referer, setReferer] = useState("");
  const [cookie, setCookie] = useState("");
  const [magnet, setMagnet] = useState("");
  const [sequential, setSequential] = useState(false);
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
      } else {
        if (!magnet.trim()) throw new Error("请输入磁力链接或 40 位/32 位 InfoHash");
        await onSubmitMagnet({
          magnet: magnet.trim(),
          saveDir: saveDir.trim() || undefined,
          sequential,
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
      title={mode === "http" ? "新建多线程下载任务" : "新建磁力 / BT 种子任务"}
      icon={
        mode === "http" ? (
          <Globe className="w-4 h-4 text-blue-400" />
        ) : (
          <Magnet className="w-4 h-4 text-purple-400" />
        )
      }
      onClose={onClose}
    >
      <div className="flex gap-2 mb-4">
        <button
          type="button"
          onClick={() => setMode("http")}
          className={`flex-1 py-2 rounded-lg text-[13px] font-medium border transition-colors cursor-pointer ${
            mode === "http"
              ? "bg-blue-600/20 border-blue-500 text-blue-300"
              : "bg-[#141b28] border-[#253147] text-[#8d9cb5] hover:text-white"
          }`}
        >
          HTTP / HTTPS 直链
        </button>
        <button
          type="button"
          onClick={() => setMode("magnet")}
          className={`flex-1 py-2 rounded-lg text-[13px] font-medium border transition-colors cursor-pointer ${
            mode === "magnet"
              ? "bg-blue-600/20 border-blue-500 text-blue-300"
              : "bg-[#141b28] border-[#253147] text-[#8d9cb5] hover:text-white"
          }`}
        >
          磁力链接 / .torrent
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
        ) : (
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
            {submitting ? "正在创建..." : "立即下载"}
          </button>
        </div>
      </form>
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
}> = ({ settings, onClose, onSave }) => {
  const [form, setForm] = useState<AppSettings>({ ...settings });
  const [saving, setSaving] = useState(false);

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
      className="w-full max-w-[560px] rounded-2xl bg-[#131a27] border border-[#27344d] shadow-2xl overflow-hidden"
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
      <div className="p-5">{children}</div>
    </div>
  </div>
);
