import React from "react";
import {
  CheckCircle2,
  CircleArrowDown,
  Film,
  List,
  Magnet,
  Puzzle,
  Send,
} from "lucide-react";
import type { GlobalTelemetry } from "../types/download";

export type NavFilter = "all" | "downloading" | "completed" | "media" | "bt" | "telegram";

interface SidebarProps {
  activeFilter: NavFilter;
  onSelectFilter: (filter: NavFilter) => void;
  showExtensionPanel: boolean;
  onToggleExtensionPanel: () => void;
  counts: {
    all: number;
    downloading: number;
    completed: number;
    media: number;
    bt: number;
    telegram: number;
  };
  telemetry: GlobalTelemetry;
}

export const Sidebar: React.FC<SidebarProps> = ({
  activeFilter,
  onSelectFilter,
  showExtensionPanel,
  onToggleExtensionPanel,
  counts,
  telemetry,
}) => {
  const navItems: {
    id: NavFilter;
    label: string;
    icon: React.ReactNode;
    count: number;
  }[] = [
    {
      id: "all",
      label: "全部任务",
      icon: <List className="w-4 h-4" />,
      count: counts.all,
    },
    {
      id: "downloading",
      label: "下载中",
      icon: <CircleArrowDown className="w-4 h-4" />,
      count: counts.downloading,
    },
    {
      id: "completed",
      label: "已完成",
      icon: <CheckCircle2 className="w-4 h-4" />,
      count: counts.completed,
    },
    {
      id: "media",
      label: "在线音视频",
      icon: <Film className="w-4 h-4" />,
      count: counts.media,
    },
    {
      id: "bt",
      label: "磁力/BT",
      icon: <Magnet className="w-4 h-4" />,
      count: counts.bt,
    },
    {
      id: "telegram",
      label: "Telegram",
      icon: <Send className="w-4 h-4 text-sky-400" />,
      count: counts.telegram,
    },
  ];

  const usedMb = Math.round(telemetry.bufferUsedBytes / (1024 * 1024));
  const capMb = Math.max(
    1,
    Math.round(telemetry.bufferCapacityBytes / (1024 * 1024))
  );
  const bufferPct = Math.min(
    100,
    Math.round((telemetry.bufferUsedBytes / Math.max(1, telemetry.bufferCapacityBytes)) * 100)
  );

  return (
    <aside className="w-[216px] shrink-0 bg-[#101520] border-r border-[#1e2636] flex flex-col justify-between p-3 select-none">
      {/* 导航菜单 */}
      <nav className="space-y-1">
        {navItems.map((item) => {
          const active = activeFilter === item.id;
          return (
            <button
              key={item.id}
              type="button"
              onClick={() => onSelectFilter(item.id)}
              className={`w-full flex items-center justify-between px-3 py-2.5 rounded-lg text-[13.5px] font-medium transition-colors cursor-pointer ${
                active
                  ? "bg-[#1a2438] text-[#60a5fa] shadow-[inset_0_0_0_1px_rgba(59,130,246,0.28)]"
                  : "text-[#9aa7bd] hover:text-[#e6edf3] hover:bg-[#161d2c]"
              }`}
            >
              <span className="flex items-center gap-2.5">
                {item.icon}
                <span>{item.label}</span>
              </span>
              <span
                className={`text-[11px] font-semibold px-2 py-0.5 rounded-full min-w-[24px] text-center ${
                  active
                    ? "bg-blue-500/20 text-blue-400"
                    : "bg-[#1c2434] text-[#7f8da6]"
                }`}
              >
                {item.count}
              </span>
            </button>
          );
        })}

        <div className="pt-1">
          <button
            type="button"
            onClick={onToggleExtensionPanel}
            className={`w-full flex items-center justify-between px-3 py-2.5 rounded-lg text-[13.5px] font-medium transition-colors cursor-pointer ${
              showExtensionPanel
                ? "text-[#e6edf3] bg-[#161d2c]"
                : "text-[#9aa7bd] hover:text-[#e6edf3] hover:bg-[#161d2c]"
            }`}
          >
            <span className="flex items-center gap-2.5">
              <Puzzle className="w-4 h-4" />
              <span>浏览器扩展</span>
            </span>
          </button>
        </div>
      </nav>

      {/* 底部实时状态卡片：内存缓冲 + DHT 节点 */}
      <div className="space-y-2.5">
        <div className="rounded-xl bg-[#141b28] border border-[#222c40] p-3">
          <div className="flex items-center justify-between text-[12px] mb-2">
            <span className="text-[#c5d0e3] font-medium">内存缓冲</span>
            <span className="text-[#7c8ba4] tabular-nums">
              缓冲池 {usedMb}/{capMb} MB
            </span>
          </div>
          <div className="h-1.5 w-full rounded-full bg-[#222c3f] overflow-hidden">
            <div
              className="h-full rounded-full bg-gradient-to-r from-[#60a5fa] to-[#38bdf8] transition-all duration-300"
              style={{ width: `${Math.max(bufferPct, telemetry.bufferUsedBytes > 0 ? 6 : 0)}%` }}
            />
          </div>
        </div>

        <div className="rounded-xl bg-[#141b28] border border-[#222c40] p-3">
          <div className="flex items-center justify-between mb-1">
            <span className="text-[12.5px] text-[#c5d0e3] font-medium">DHT 节点</span>
            <span className="flex items-center gap-1.5 text-[13px] font-semibold text-[#e6edf3] tabular-nums">
              <span>{telemetry.dhtNodes}</span>
              <span
                className={`w-2 h-2 rounded-full ${
                  telemetry.dhtNodes > 0
                    ? "bg-emerald-400 shadow-[0_0_8px_rgba(52,211,153,0.8)]"
                    : "bg-slate-500"
                }`}
              />
            </span>
          </div>
          <div className="text-[11.5px] text-[#7c8ba4]">
            网络连接: {telemetry.dhtStatus}
          </div>
        </div>
      </div>
    </aside>
  );
};
