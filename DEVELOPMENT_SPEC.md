# 多线程缓冲与磁力下载器（IDM-like）开发规格说明书

> 本文档面向 AI 编程代理（如 Antigravity）与人类开发者，定义项目目标、技术选型、目录结构、核心模块规格、通信协议与分阶段里程碑，可直接作为项目根目录 `DEVELOPMENT_SPEC.md` 启动开发。

---

## 1. 项目概述

开发一款对标 IDM 的高性能桌面下载工具，具备以下核心能力：

1. **HTTP/HTTPS 多线程动态分块下载**：支持工作窃取（Work-Stealing）消除尾延迟、断点续传、令牌桶限速。
2. **内存缓冲与异步随机写 I/O**：磁盘预分配、分级共享内存缓冲池、独立 I/O 协程 `pwrite` 刷盘。
3. **BT / 磁力链接支持**：支持 `magnet:`（v1/v2）、`.torrent` 文件、DHT/PEX/LSD、元数据拉取与文件勾选、私有种子（PT）自动保护。
4. **内置浏览器扩展（Manifest V3）**：支持常规下载接管、媒体嗅探、标准/纯文本磁力与裸 InfoHash 智能识别、`.torrent` 接管及批量推送。
5. **一键安装集成**：客户端自动注册 Native Messaging Host、系统 `magnet:` / `.torrent` 协议关联，并按浏览器策略引导/自动安装扩展。

---

## 2. 技术栈选型

| 模块 | 技术选型 | 关键依赖 / 说明 |
| :--- | :--- | :--- |
| **桌面外壳 & UI** | Tauri v2 + React + TypeScript + Tailwind CSS | 轻量跨平台、内置 IPC 与系统托盘 |
| **下载核心 (Core)** | Rust (`tokio`) | `reqwest`、`tokio-util`、异步文件 I/O、统一内存缓冲池 |
| **BT / 磁力引擎** | `librqbit`（优先） | 纯 Rust 异步实现，易与 Tauri 主程序内嵌；备选方案为 Sidecar 进程 |
| **本地持久化** | SQLite (`sqlx` 或 `rusqlite`) | 任务元数据、分片偏移量、设置项 |
| **浏览器扩展** | Manifest V3 + TypeScript + Vite | 零运行时重依赖、体积小、易打包进客户端资源目录 |
| **跨进程通信** | Native Messaging (`stdin`/`stdout`) + 本地 IPC | 扩展 ↔ 桌面端（4 字节小端长度前缀 + UTF-8 JSON）；单实例唤醒用 Named Pipe / Unix Socket |

---

## 3. 推荐目录结构

```text
flash-downloader/
├── DEVELOPMENT_SPEC.md          # 本规格文档
├── src-tauri/                   # Rust 后端与 Tauri 配置
│   ├── Cargo.toml
│   ├── tauri.conf.json
│   └── src/
│       ├── main.rs              # 入口、单实例唤醒、CLI magnet/.torrent 参数处理
│       ├── state.rs             # 全局 AppState（任务管理器、缓冲池、限速器）
│       ├── core/
│       │   ├── mod.rs
│       │   ├── buffer_pool.rs   # 全局分级内存缓冲池与刷盘队列
│       │   ├── disk_io.rs       # 磁盘预分配、异步 pwrite 写入协程
│       │   ├── rate_limiter.rs  # 双向令牌桶限速器（下载/上传）
│       │   ├── http_engine.rs   # HTTP 探测、动态分块、工作窃取、断点续传
│       │   └── bt_engine.rs     # 磁力/BT 封装（librqbit）、PT 保护、文件勾选
│       ├── db/
│       │   └── mod.rs           # SQLite 表结构与任务持久化
│       ├── bridge/
│       │   ├── mod.rs
│       │   ├── native_host.rs   # Native Messaging 协议收发（--native-host 模式）
│       │   └── installer.rs     # 一键注册 Native Host、扩展引导、系统协议关联
│       └── commands/
│           └── mod.rs           # 暴露给前端 UI 的 Tauri Commands
├── src/                         # Tauri 前端 UI (React + TS)
│   ├── App.tsx
│   ├── components/              # 任务列表、新建任务弹窗、BT 文件勾选弹窗、设置页
│   └── types/                   # 与 Rust 对应的任务与配置类型
├── browser-extension/           # 内置 Manifest V3 扩展
│   ├── manifest.json
│   ├── vite.config.ts
│   └── src/
│       ├── background.ts        # 下载接管、.torrent 拦截、右键菜单、Native Messaging
│       ├── content.ts           # 标准磁力拦截、纯文本磁力/裸 InfoHash 智能识别
│       ├── popup/               # 当前页面嗅探列表、批量推送、连接状态
│       └── utils/magnet.ts      # InfoHash 标准化与正则工具
└── scripts/
    └── bundle-extension.ts      # 构建扩展并复制到 src-tauri/resources/extension/
```

---

## 4. 核心模块详细规格

### 4.1 全局内存缓冲池与异步磁盘 I/O（`buffer_pool.rs` & `disk_io.rs`）

* **磁盘预分配**：HTTP 任务启动时按 `Content-Length` 预分配文件空间（Windows: `SetFilePointerEx` + `SetEndOfFile`；Unix: `fallocate` / `set_len`），避免下载结束后合并临时文件。
* **分级缓冲池**：全局默认上限 `32MB`（可配置 `16MB`–`128MB`）。每个活跃 HTTP 分片持有独立写块（如 `2MB`）；BT 任务按 `Piece` 聚合并校验 SHA 后提交。
* **双触发刷盘**：
  1. 满额触发：缓冲块写满立即推送至异步 I/O 队列。
  2. 定时触发：每 `500ms` 扫描未满但有数据的缓冲块，避免低速断电丢失大量进度。
* **原子随机写**：独立 I/O 工作线程从队列取出 `(file_handle, offset, buffer_slice)` 执行 `pwrite`（Windows 使用 `seek_write`），完成后归还缓冲块到池中，彻底解耦网络收包与磁盘阻塞。

### 4.2 HTTP 多线程与动态工作窃取（`http_engine.rs`）

1. **资源探测**：发起 `HEAD`（失败回退 `Range: bytes=0-0`），检查 `206 Partial Content`、`Accept-Ranges: bytes`、`Content-Length`、`ETag`、`Last-Modified`。不支持则降级为单线程流式下载。
2. **动态分块与工作窃取**：
   * 初始按用户配置线程数（默认 `8`，上限 `32`）均分 `[start, end]`。
   * 当某分片完成时，调度器查找剩余未下载字节数最大（且剩余字节 `>= 1MB`）的活跃分片，将其 `[current, end]` 对半拆分：原分片更新 `end = mid`，空闲线程接管 `[mid + 1, old_end]`。
3. **断点续传**：每 `1s` 将各分片 `[start, current, end]` 持久化到 SQLite。恢复时携带 `If-Range`；若返回 `403/410`（链接过期），标记为 `NEED_REFRESH` 状态以待浏览器更新 URL/Cookie。

### 4.3 BT / 磁力引擎（`bt_engine.rs`）

* **两阶段任务流**：
  1. `METADATA_FETCHING`：提取 InfoHash（支持 v1 40 位 Hex / 32 位 Base32 及 v2 `btmh:1220`+64 位 Hex）与 Tracker，通过 DHT/PEX/LSD/Tracker 拉取元数据。
  2. `AWAITING_FILE_SELECTION` → `DOWNLOADING`：弹出文件列表供用户勾选（支持配置默认全选），仅对已勾选文件分配空间。
* **私有种子（PT）保护**：检测到元数据 `private = 1` 时，自动禁用 DHT、PEX 与 LSD。
* **顺序下载**：支持“边下边播”顺序优先开关。
* **去重策略**：以标准化小写 **InfoHash** 作为全局唯一主键，防止重复添加。

### 4.4 浏览器扩展（`browser-extension/`）

* **下载接管**：在 `chrome.downloads.onDeterminingFilename` 中拦截常规大文件下载，提取 `url`、`filename`、`referrer`、Cookie（需 `cookies` 权限）与 `userAgent`，取消浏览器默认下载并推送至客户端。
* **四层磁力/种子识别**：
  1. **标准链接拦截**：事件委托监听 `a[href^="magnet:"]` 点击，`preventDefault()` 阻止系统双弹窗（按住 `Alt` 临时放行）。
  2. **纯文本磁力识别**：`TreeWalker` + 防抖 `MutationObserver` + `requestIdleCallback` 扫描可见文本（跳过 `script`/`style`/`input`/`textarea`/`contenteditable`），对完整 `magnet:` 链接注入轻量下载图标。
  3. **裸 InfoHash 智能识别**：避免与 Git SHA-1 误撞，默认不直接改写正文；仅在上下文含 `磁力/种子/hash/magnet/BT` 关键词，或用户划词右键时提供补全为 `magnet:?xt=urn:btih:...` 并下载。
  4. **`.torrent` 接管**：识别后缀或 `application/x-bittorrent`；若遇需登录态站点，由扩展携带凭证 `fetch` 并以 Base64 经 Native Messaging 直传桌面端。
* **整页嗅探与角标**：汇总当前标签页去重后的磁力与 `.torrent`，更新图标 Badge 并支持 Popup 内一键批量推送。

### 4.5 Native Messaging 与一键安装（`bridge/`）

* **协议格式**：每条消息为 `4 字节小端无符号整数（长度）` + `UTF-8 JSON`，主程序以 `--native-host` 参数启动时进入 stdio 通信模式。
* **消息 Schema 示例**：

```json
{
  "version": 1,
  "type": "ADD_TASK",
  "payload": {
    "kind": "http | magnet | torrent_base64",
    "url": "https://example.com/file.zip",
    "filename": "file.zip",
    "headers": {
      "Referer": "https://example.com/",
      "User-Agent": "...",
      "Cookie": "..."
    },
    "torrentBase64": null
  }
}
```

* **一键安装执行流（`installer.rs`）**：
  1. 释放 `host_manifest.json`（指向当前主程序绝对路径及扩展 `allowed_origins`）。
  2. 自动检测 Chrome / Edge / Firefox 并写入对应 Native Messaging 注册表（Windows `HKCU\Software\...\NativeMessagingHosts\<host_id>`）或系统目录（macOS/Linux）。
  3. 注册系统级 `magnet:` 协议与可选 `.torrent` 关联（Windows 写入 `HKCU\Software\Classes\magnet\shell\open\command`，无需管理员权限）。
  4. 扩展部署引导：
     * 商店发行版：写入浏览器商店更新策略（如 Chrome `update_url`）并打开确认页。
     * Firefox：调用 `firefox.exe "<内置签名.xpi>"`。
     * 开发/离线版：释放内置扩展目录并自动打开 `chrome://extensions/` 及文件管理器提示拖入加载。

---

## 5. 分阶段开发里程碑（Milestones）

* \[ \] **M1 — 工程脚手架与核心缓冲 I/O**
  * 初始化 Tauri v2 + React + TS 工程与目录结构。
  * 实现 `buffer_pool.rs`、`disk_io.rs`、`rate_limiter.rs` 及基础单元测试。
* \[ \] **M2 — HTTP 多线程动态分块引擎**
  * 实现 `http_engine.rs`（探测、静态分片、工作窃取、断点续传、SQLite 持久化）。
  * 前端完成任务列表、实时速度/分片进度条、新建 HTTP 任务弹窗。
* \[ \] **M3 — 磁力 / BT 引擎集成**
  * 集成 `librqbit` 实现 `bt_engine.rs`（磁力元数据拉取、`.torrent` 导入、文件勾选、PT 保护、InfoHash 去重）。
  * 前端完成 BT 文件勾选弹窗与 DHT/Tracker 状态展示。
* \[ \] **M4 — Manifest V3 浏览器扩展**
  * 开发 `background.ts`、`content.ts`、`popup` 与 `magnet.ts`。
  * 验证标准磁力拦截、纯文本识别、裸哈希右键补全、`.torrent` Base64 直传与整页嗅探。
* \[ \] **M5 — Native Messaging 与一键安装器**
  * 实现 `native_host.rs`（`--native-host`）、单实例唤醒 IPC 与 `installer.rs`。
  * 端到端联调：浏览器点击下载/磁力 → 自动唤醒客户端 → 入队并开始下载。

---

## 6. AI 编码约束（给 Antigravity 的指引）

1. **按里程碑推进**：每次聚焦一个 Milestone，完成后确保 `cargo check` / `npm run build` 通过并附上简要验证方式。
2. **异步边界清晰**：磁盘 I/O 与阻塞操作不得直接卡住 `tokio` 工作线程或 Tauri UI 线程；统一走 `disk_io` 通道。
3. **安全与去重**：所有外部传入（浏览器扩展、CLI、`.torrent`）的 URL、文件名与 InfoHash 必须做校验与路径穿越防护（禁止 `../` 写入目标目录外）。
4. **跨平台兼容**：注册表与系统 API 使用 `#[cfg(target_os = "windows")]` 等条件编译隔离，确保非 Windows 环境仍可编译通过。
5. **扩展轻量化**：`browser-extension` 保持 Manifest V3 合规，避免引入无必要的重型前端库。