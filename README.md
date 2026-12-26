# TurboLane 极道

> 高性能跨平台桌面下载器：HTTP/HTTPS 多线程动态工作窃取 + 分级内存缓冲异步随机写 + BT/磁力（含 PT 私有种子保护）+ 内置 Manifest V3 浏览器扩展。

## 核心特性

1. **HTTP/HTTPS 多线程动态工作窃取（Work-Stealing）**
   - 自动 `HEAD` / `Range: bytes=0-0` 资源探测，支持 1–32 线程动态分片。
   - 空闲线程自动对半拆分剩余字节最多的活跃分片（阈值 `>= 1MB`），彻底消除尾延迟。
   - 每秒 SQLite 持久化分片偏移，支持 `If-Range` 断点续传与 `403/410` 链接过期后无损刷新续传。
   - 全局双向令牌桶限速器（下载/上传独立限速）。

2. **全局分级内存缓冲池与异步随机写 I/O**
   - 磁盘预分配（无需下载后合并临时文件）。
   - 全局可配置缓冲池（`16MB`–`128MB`，默认 `32MB`），满块立即刷盘 + `500ms` 定时刷盘双触发。
   - 独立 OS 磁盘 I/O 工作线程执行 `pwrite`（Unix）/ `seek_write`（Windows），彻底解耦网络收包与磁盘阻塞。

3. **BT / 磁力链接引擎（`librqbit`）**
   - 支持 `magnet:`（v1 40位 Hex / 32位 Base32 及 v2 `btmh:1220` + 64位 Hex）与 `.torrent` 文件导入。
   - 两阶段任务流：拉取元数据 → 勾选下载文件（支持“边下边播”顺序优先）→ 仅分配勾选文件空间。
   - **PT 私有种子自动保护**：检测到 `private = 1` 时自动路由至独立私有会话，强制禁用 DHT 与 LSD。
   - 以标准化小写 InfoHash 作为全局唯一主键去重。

4. **在线视频与音频侦测下载（参考 `yt-dlp`）**
   - 浏览器扩展自动识别 **YouTube、X (Twitter)、哔哩哔哩、抖音**（含推荐流 `modal_id`）、TikTok、小红书、快手、Vimeo、Twitch 等主流视频页面，并在右下角提供悬浮快捷下载条（选画质 / 最高画质 / 仅音频）。
   - 被动监听网络响应头，实时嗅探网页中的 **HLS (`.m3u8`)、DASH (`.mpd`)、MP4/WebM/M4A/MP3** 等音视频流与 DOM `<video>`/`<audio>` 元素；自动导出 Netscape 格式登录态 Cookie（不落盘 SQLite，下载完毕即刻销毁临时文件）。
   - 桌面端集成 `yt-dlp` + `FFmpeg` 解析与混流引擎（支持客户端内一键安装/更新官方 `yt-dlp`），支持多清晰度（4K/1080P/720P）选择、仅音频提取（M4A/MP3）、限速、暂停与 `.part` 断点续传（严格跳过 DRM 加密流）。

5. **内置 Manifest V3 浏览器扩展与一键安装**
   - 拦截大文件与 `.torrent` 下载，提取 Cookie / Referer / User-Agent，登录态 `.torrent` 自动 Base64 直传客户端。
   - 四层磁力识别：标准 `magnet:` 点击拦截（按住 `Alt` 临时放行）、纯文本磁力注入按钮、上下文相关裸 InfoHash 智能识别、划词右键补全与整页嗅探批量推送。
   - 客户端内一键注册 Chrome / Edge / Brave / Firefox Native Messaging Host 及系统 `magnet:` / `.torrent` 协议关联（Windows 写入 `HKCU`，无需管理员权限）。

## 目录结构

```text
TurboLane/
├── DEVELOPMENT_SPEC.md          # 开发规格说明书
├── .github/workflows/
│   └── release.yml              # Windows / macOS / Linux 三平台打包与发布工作流
├── src/                         # React + TypeScript + Tailwind CSS 桌面前端
├── src-tauri/                   # Rust + Tauri v2 后端（核心引擎、SQLite、Native Host、安装器）
├── browser-extension/           # 内置 Manifest V3 浏览器扩展（TypeScript + Vite）
└── scripts/
    └── bundle-extension.ts      # 构建扩展并复制到 src-tauri/resources/extension/
```

## 本地开发与验证

```bash
# 1. 安装依赖
npm install
cd browser-extension && npm install && cd ..

# 2. 构建浏览器扩展与桌面前端
npm run build:all

# 3. 运行 Rust 单元测试与端到端 HTTP 多线程集成测试
cargo test --manifest-path src-tauri/Cargo.toml

# 4. 启动桌面端开发模式
npm run tauri dev
```

## Win / Mac / Linux 三平台自动打包

项目已配置 [.github/workflows/release.yml](.github/workflows/release.yml)，支持打包以下产物：

| 平台 | 目标架构 | 产出安装包 |
| :--- | :--- | :--- |
| **Windows** | `x86_64-pc-windows-msvc` | NSIS (`.exe`)、MSI (`.msi`) |
| **macOS** | `aarch64-apple-darwin` & `x86_64-apple-darwin` | `.dmg`、`.app.tar.gz` |
| **Linux** | `x86_64-unknown-linux-gnu` | `.deb`、`.rpm`、`.AppImage` |
| **浏览器扩展** | Chrome / Edge / Firefox (MV3) | `turbolane-browser-extension-mv3.zip` |

触发方式：
- **推送版本标签自动发版**：`git tag v0.1.0 && git push origin v0.1.0`
- **手动触发构建**：在 GitHub 仓库 `Actions` → `Build & Package TurboLane (Win / Mac / Linux)` → 点击 `Run workflow`。
