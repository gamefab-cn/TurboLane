# TurboLane 极道

> 高性能跨平台桌面下载器（Rust + Tauri v2 + React）：HTTP/HTTPS 多线程动态工作窃取 + 分级内存缓冲异步随机写 + BT/磁力（含 PT 私有种子保护）+ 内置 `yt-dlp`/`FFmpeg` 在线音视频下载 + 纯 Rust Telegram MTProto 多 DC 高速下载与管理 + 内置 Manifest V3 浏览器扩展。

最新版本：**`v0.2.8`** · [下载发布安装包（GitHub Releases）](https://github.com/gamefab-cn/TurboLane/releases)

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
   - 支持 `magnet:`（v1 40 位 Hex / 32 位 Base32 及 v2 `btmh:1220` + 64 位 Hex）与 `.torrent` 文件导入。
   - 两阶段任务流：拉取元数据 → 勾选下载文件（支持“边下边播”顺序优先）→ 仅分配勾选文件空间。
   - **PT 私有种子自动保护**：检测到 `private = 1` 时自动路由至独立私有会话，强制禁用 DHT 与 LSD。
   - 以标准化小写 InfoHash 作为全局唯一主键去重。

4. **内置引擎在线视频与音频下载（`yt-dlp` + `FFmpeg`）**
   - **开箱即用**：三端安装包直接内置最新 `yt-dlp` 与 `FFmpeg`，并强制锁定使用安装包内置版本，避免外部旧版干扰或手动配置。
   - **主流站点专项优化**：
     - **YouTube**：自动探测本机 Deno / Node / QuickJS 运行时求解 EJS 挑战，支持多客户端（`tv`/`android_vr`/`web_safari`/`web`）自动回退重试。
     - **哔哩哔哩**：支持「国内站点自动直连」规避 HTTP 412 风控，并透传浏览器登录态 Cookie 下载高码率音视频。
     - **抖音**：内置移动端分享页 SSR 免 Cookie 无水印直链解析通道（支持 `/video/`、`/note/`、`/jingxuan/`、`modal_id` 及 `v.douyin.com` 短链），支持代理/直连自动回退与直链免 Cookie 下载。
   - 支持多清晰度（4K / 2K / 1080P / 720P）选择、仅音频提取（M4A / MP3）、实时进度条、限速、暂停与 `.part` 断点续传（严格跳过 DRM 加密流），并提供中文错误排查建议。

5. **Telegram 原生 MTProto 多 DC 下载与资源管理（`grammers-client`）**
   - 纯 Rust 实现，内置默认 API 凭证（也支持在设置中自定义 `api_id` / `api_hash`），支持扫码登录、手机号验证码与 2FA 密码认证，以及 SOCKS5/HTTP 代理与 Takeout 会话。
   - 支持公开/私有频道、群组、话题消息链接及相册批量解析，多 DC 连接池并发分片高速下载与断点续传。
   - 内置 **Telegram 资源浏览器**：浏览对话列表、按媒体类型/文件大小/时间范围多维过滤扫描、列表即时内联缩略图与弹窗高清预览（支持原图缩放、短视频/音频播放、文本代码查看、文档首页缩略图与键盘翻页），以及导出媒体清单（JSON / CSV / Markdown）。
   - 支持跨频道断点续传转发、本地大文件并发分片上传、自定义文件名模板与按规则自动路由保存目录。

6. **内置 Manifest V3 浏览器扩展与一键安装**
   - 拦截大文件与 `.torrent` 下载，自动提取 Cookie / Referer / User-Agent，登录态 `.torrent` 自动 Base64 直传客户端。
   - 自动识别 YouTube、X (Twitter)、哔哩哔哩、抖音、TikTok、小红书、快手、Vimeo、Twitch 等视频页面并提供右下角悬浮快捷下载条；被动嗅探网页 HLS (`.m3u8`)、DASH (`.mpd`) 及直链音视频流（临时 Cookie 文件下载后即刻销毁，不落盘数据库）。
   - 四层磁力识别：标准 `magnet:` 点击拦截（按住 `Alt` 临时放行）、纯文本磁力注入按钮、上下文相关裸 InfoHash 智能识别、划词右键补全与整页嗅探批量推送。
   - 客户端内一键注册 Chrome / Edge / Brave / Firefox Native Messaging Host、打开离线扩展目录引导加载，并注册系统 `magnet:` / `.torrent` 协议关联（Windows 写入 `HKCU`，无需管理员权限）。

7. **桌面端体验与版本更新**
   - 窗口左上角标题栏与系统托盘实时显示当前版本号（如 `TurboLane 极道 v0.2.8`），支持最小化常驻托盘与单实例唤醒。
   - 支持双击已完成任务直接打开本地文件，或一键定位文件所在文件夹。
   - 内置跨平台开机自启动开关（Windows 注册表 `HKCU\...\Run` / macOS LaunchAgent / Linux `~/.config/autostart`）。
   - 设置中内置 GitHub 版本更新检查、更新说明预览，以及一键调用 TurboLane 高速下载最新版安装包并自动启动安装。

## 目录结构

```text
TurboLane/
├── DEVELOPMENT_SPEC.md          # 开发规格说明书
├── .github/workflows/
│   └── release.yml              # Windows / macOS / Linux 三平台打包与发布工作流
├── src/                         # React + TypeScript + Tailwind CSS 桌面前端
├── src-tauri/                   # Rust + Tauri v2 后端
│   ├── src/core/                # HTTP / BT / Media / Telegram / BufferPool / DiskIO / RateLimiter 引擎
│   ├── src/bridge/              # Native Messaging Host、浏览器集成安装器、开机自启动
│   ├── src/db/                  # SQLite 任务与配置持久化
│   └── resources/               # 打包内置的扩展与平台音视频工具目录（extension/、bin/）
├── browser-extension/           # 内置 Manifest V3 浏览器扩展（TypeScript + Vite）
└── scripts/
    ├── bundle-extension.ts      # 构建扩展并复制到 src-tauri/resources/extension/
    └── fetch-media-bins.mjs     # 打包阶段拉取各平台 yt-dlp 与 FFmpeg 至 src-tauri/resources/bin/
```

## 本地开发与验证

```bash
# 1. 安装依赖
npm install
cd browser-extension && npm install && cd ..

# 2. 构建浏览器扩展与桌面前端
npm run build:all

# 3. 运行 Rust 单元测试与集成测试
cargo test --manifest-path src-tauri/Cargo.toml

# 4. （可选）拉取当前平台内置 yt-dlp 与 FFmpeg 二进制
node scripts/fetch-media-bins.mjs

# 5. 启动桌面端开发模式
npm run tauri dev
```

## Win / Mac / Linux 三平台自动打包

项目已配置 [.github/workflows/release.yml](.github/workflows/release.yml)，每次发布自动拉取对应平台的 `yt-dlp` 与 `FFmpeg` 内置进安装包，并产出以下产物：

| 平台 | 目标架构 | 产出安装包 |
| :--- | :--- | :--- |
| **Windows** | `x86_64-pc-windows-msvc` | NSIS (`.exe`)、MSI (`.msi`) |
| **macOS** | `aarch64-apple-darwin` & `x86_64-apple-darwin` | `.dmg`、`.app.tar.gz` |
| **Linux** | `x86_64-unknown-linux-gnu` | `.deb`、`.rpm`、`.AppImage` |
| **浏览器扩展** | Chrome / Edge / Brave / Firefox (MV3) | `turbolane-browser-extension-mv3.zip` |

触发方式：
- **推送版本标签自动发版**：`git tag -a v0.2.8 -m "发布 TurboLane v0.2.8" && git push origin v0.2.8`
- **手动触发构建**：在 GitHub 仓库 `Actions` → `Build & Package TurboLane (Win / Mac / Linux)` → 点击 `Run workflow`。
