pub mod bt_engine;
pub mod buffer_pool;
pub mod disk_io;
pub mod http_engine;
pub mod media_engine;
pub mod proxy;
pub mod rate_limiter;
pub mod tg_engine;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

/// 任务类型
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Http,
    Magnet,
    Torrent,
    Media,
    Telegram,
}

/// 任务生命周期状态
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    MetadataFetching,
    AwaitingFileSelection,
    Downloading,
    Paused,
    Seeding,
    Completed,
    NeedRefresh,
    Error,
}

/// HTTP / Telegram 分片状态
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentState {
    pub id: u32,
    pub start: u64,
    pub current: u64,
    pub end: u64,
    pub completed: bool,
    pub speed_bps: u64,
}

/// 单个分块格子的可视化状态（供前端 100 格分块图渲染）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChunkCellState {
    Flushed,
    Downloading,
    Buffered,
    Pending,
}

/// BT/磁力种子内的单个文件条目
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskFileEntry {
    pub index: usize,
    pub path: String,
    pub size: u64,
    pub downloaded: u64,
    pub selected: bool,
}

/// Tracker 状态信息
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackerInfo {
    pub url: String,
    pub status: String,
    pub peers: u32,
}

/// 在线音视频单个可用流/格式条目（参考 yt-dlp formats）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaFormatItem {
    pub format_id: String,
    pub ext: String,
    pub resolution: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub vcodec: String,
    pub acodec: String,
    pub abr: Option<f64>,
    pub tbr: Option<f64>,
    pub filesize: Option<u64>,
    pub format_note: String,
    pub has_video: bool,
    pub has_audio: bool,
}

/// 在线音视频探测结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaProbeResult {
    pub url: String,
    pub webpage_url: String,
    pub site: String,
    pub title: String,
    pub uploader: Option<String>,
    pub duration_seconds: Option<u64>,
    pub thumbnail: Option<String>,
    pub extractor: String,
    pub formats: Vec<MediaFormatItem>,
}

/// yt-dlp / FFmpeg / JS 运行时工具链状态
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaToolchainStatus {
    pub ytdlp_found: bool,
    pub ytdlp_path: Option<String>,
    pub ytdlp_version: Option<String>,
    pub ffmpeg_found: bool,
    pub ffmpeg_path: Option<String>,
    pub ffmpeg_version: Option<String>,
    #[serde(default)]
    pub js_runtime_found: bool,
    #[serde(default)]
    pub js_runtime_kind: Option<String>,
    #[serde(default)]
    pub js_runtime_path: Option<String>,
    #[serde(default)]
    pub js_runtime_version: Option<String>,
}

/// 任务完整视图模型（前后端共享）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadTask {
    pub id: String,
    pub kind: TaskKind,
    pub name: String,
    pub url: String,
    pub save_dir: String,
    pub save_path: String,
    pub total_size: u64,
    pub downloaded_size: u64,
    pub uploaded_size: u64,
    pub download_speed: u64,
    pub upload_speed: u64,
    pub disk_write_speed: u64,
    pub eta_seconds: Option<u64>,
    pub status: TaskStatus,
    pub error_message: Option<String>,
    pub threads: u32,
    pub active_threads: u32,
    pub supports_range: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub headers: HashMap<String, String>,
    pub segments: Vec<SegmentState>,
    pub chunk_map: Vec<ChunkCellState>,
    pub speed_history: Vec<u64>,
    pub buffered_bytes: u64,
    // BT / Magnet 专有字段
    pub info_hash: Option<String>,
    pub is_private: bool,
    pub sequential: bool,
    pub peers: u32,
    pub seeds: u32,
    pub files: Vec<TaskFileEntry>,
    pub trackers: Vec<TrackerInfo>,
    // 在线音视频（yt-dlp）专有字段
    #[serde(default)]
    pub media_site: Option<String>,
    #[serde(default)]
    pub media_format: Option<String>,
    #[serde(default)]
    pub media_audio_only: bool,
    #[serde(default)]
    pub media_thumbnail: Option<String>,
    #[serde(default)]
    pub media_duration: Option<u64>,
    #[serde(default)]
    pub media_formats: Vec<MediaFormatItem>,
    pub created_at: i64,
    pub updated_at: i64,
}

fn default_tg_dc_pool_size() -> u32 {
    4
}

fn default_tg_threads() -> u32 {
    4
}

fn default_tg_filename_template() -> String {
    "{name}".to_string()
}

fn default_true() -> bool {
    true
}

fn default_media_quality() -> String {
    "best".to_string()
}

fn default_proxy_mode() -> String {
    "system".to_string()
}

/// 代理连通性测试结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyTestResult {
    pub ok: bool,
    pub effective_proxy: Option<String>,
    pub latency_ms: Option<u64>,
    pub message: String,
}

/// 全局应用设置
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub auto_start: bool,
    pub download_dir: String,
    pub max_concurrent_tasks: u32,
    pub default_threads: u32,
    pub buffer_pool_mb: u32,
    pub block_size_mb: u32,
    pub max_download_speed_kbps: u64,
    pub max_upload_speed_kbps: u64,
    pub bt_auto_select_all: bool,
    pub bt_enable_dht: bool,
    pub bt_enable_pex: bool,
    pub bt_enable_lsd: bool,
    pub smart_magnet_detect: bool,
    pub takeover_browser_downloads: bool,
    pub min_takeover_size_kb: u64,
    #[serde(default = "default_proxy_mode")]
    pub proxy_mode: String,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub proxy_username: String,
    #[serde(default)]
    pub proxy_password: String,
    #[serde(default)]
    pub proxy_apply_to_bt: bool,
    #[serde(default = "default_true")]
    pub media_sniffing: bool,
    #[serde(default = "default_media_quality")]
    pub media_default_quality: String,
    #[serde(default)]
    pub ytdlp_path: String,
    #[serde(default)]
    pub ffmpeg_path: String,
    #[serde(default)]
    pub media_proxy_url: String,
    #[serde(default = "default_true")]
    pub media_direct_cn_sites: bool,
    #[serde(default)]
    pub media_cookies_browser: String,
    // Telegram MTProto 配置（兼容旧版 SQLite JSON 反序列化）
    #[serde(default)]
    pub tg_api_id: i32,
    #[serde(default)]
    pub tg_api_hash: String,
    #[serde(default)]
    pub tg_proxy_url: String,
    #[serde(default = "default_tg_dc_pool_size")]
    pub tg_dc_pool_size: u32,
    #[serde(default = "default_tg_threads")]
    pub tg_threads: u32,
    #[serde(default = "default_true")]
    pub tg_use_takeout: bool,
    #[serde(default = "default_tg_filename_template")]
    pub tg_filename_template: String,
    #[serde(default)]
    pub tg_route_rules: Vec<TelegramForwardRouteRule>,
}

impl Default for AppSettings {
    fn default() -> Self {
        let download_dir = dirs::download_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .to_string_lossy()
            .to_string();
        Self {
            auto_start: false,
            download_dir,
            max_concurrent_tasks: 5,
            default_threads: 8,
            buffer_pool_mb: 32,
            block_size_mb: 2,
            max_download_speed_kbps: 0,
            max_upload_speed_kbps: 0,
            bt_auto_select_all: false,
            bt_enable_dht: true,
            bt_enable_pex: true,
            bt_enable_lsd: true,
            smart_magnet_detect: true,
            takeover_browser_downloads: true,
            min_takeover_size_kb: 1024,
            proxy_mode: "system".to_string(),
            proxy_url: String::new(),
            proxy_username: String::new(),
            proxy_password: String::new(),
            proxy_apply_to_bt: false,
            media_sniffing: true,
            media_default_quality: "best".to_string(),
            ytdlp_path: String::new(),
            ffmpeg_path: String::new(),
            media_proxy_url: String::new(),
            media_direct_cn_sites: true,
            media_cookies_browser: String::new(),
            tg_api_id: 0,
            tg_api_hash: String::new(),
            tg_proxy_url: String::new(),
            tg_dc_pool_size: 4,
            tg_threads: 4,
            tg_use_takeout: true,
            tg_filename_template: default_tg_filename_template(),
            tg_route_rules: Vec::new(),
        }
    }
}

/// Telegram 账号与连接池状态
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramStatus {
    pub configured: bool,
    pub connected: bool,
    pub authorized: bool,
    pub user_id: Option<i64>,
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub phone: Option<String>,
    pub home_dc: i32,
    pub pool_size: u32,
    pub proxy_url: String,
    pub use_takeout: bool,
}

/// Telegram 二维码登录状态响应
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramQrLoginState {
    /// "pending" | "authorized" | "password_required"
    pub status: String,
    pub qr_svg: Option<String>,
    pub qr_url: Option<String>,
    pub expires_at: Option<i32>,
    pub password_hint: Option<String>,
    pub account: Option<TelegramStatus>,
}

/// Telegram 手机号验证码/2FA 登录响应
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramAuthStepResult {
    /// "code_sent" | "authorized" | "password_required"
    pub status: String,
    pub password_hint: Option<String>,
    pub account: Option<TelegramStatus>,
}

/// Telegram 对话列表项（频道 / 超级群 / 普通群 / 私聊 / 机器人 / 收藏夹）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramDialogItem {
    /// Bot API 风格对话 ID（频道 -100xxx、群组 -xxx、用户正数）
    pub peer_id: i64,
    pub bare_id: i64,
    /// "saved" | "channel" | "supergroup" | "group" | "user" | "bot"
    pub dialog_kind: String,
    pub title: String,
    pub username: Option<String>,
    pub unread_count: i32,
    pub restricted: bool,
}

/// Telegram 频道/对话媒体扫描过滤条件
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TelegramScanFilter {
    /// Bot API 对话 ID（优先于 chat_input）
    pub peer_id: Option<i64>,
    /// 可选：手动输入 `@username`、`https://t.me/channel`、`me` 或频道 ID
    pub chat_input: Option<String>,
    /// 媒体类型白名单："video" | "photo" | "audio" | "document" | "voice" | "sticker"（空表示全部）
    #[serde(default)]
    pub media_types: Vec<String>,
    /// 文件名或消息正文关键词（不区分大小写）
    pub keyword: Option<String>,
    /// 扩展名白名单（如 ["mp4", "mkv", "zip"]，不区分大小写，空表示全部）
    #[serde(default)]
    pub extensions: Vec<String>,
    /// 最小文件体积（字节）
    pub min_size_bytes: Option<u64>,
    /// 最大文件体积（字节）
    pub max_size_bytes: Option<u64>,
    /// 起始时间（Unix 秒）
    pub date_from: Option<i64>,
    /// 截止时间（Unix 秒）
    pub date_to: Option<i64>,
    /// 单页返回条数上限（默认 60，最大 300）
    pub limit: Option<usize>,
    /// 分页游标（从该消息 ID 之前继续扫描）
    pub offset_id: Option<i32>,
}

/// 扫描得到的单条 Telegram 媒体元数据
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramScannedMedia {
    pub canonical_url: String,
    pub peer_id: i64,
    pub msg_id: i32,
    pub date: i64,
    /// "video" | "photo" | "audio" | "document" | "voice" | "sticker"
    pub media_type: String,
    pub filename: String,
    pub ext: String,
    pub mime_type: Option<String>,
    pub size: u64,
    pub dc_id: i32,
    pub caption: String,
    pub grouped_id: Option<i64>,
    pub restricted: bool,
    /// 列表即时内联缩略图（`data:image/jpeg;base64,...`，零额外网络请求）
    #[serde(default)]
    pub thumb_data_url: Option<String>,
    #[serde(default)]
    pub width: Option<i32>,
    #[serde(default)]
    pub height: Option<i32>,
    #[serde(default)]
    pub duration: Option<f64>,
}

/// Telegram 频道/对话扫描文件的实时预览负载
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramMediaPreview {
    pub peer_id: i64,
    pub msg_id: i32,
    /// "image" | "video" | "audio" | "text" | "metadata"
    pub preview_kind: String,
    pub mime_type: String,
    pub data_url: Option<String>,
    pub text_content: Option<String>,
    pub is_thumbnail: bool,
    pub truncated: bool,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub duration: Option<f64>,
    pub size: u64,
    pub note: Option<String>,
}

/// 频道/对话媒体扫描分页响应
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramScanResult {
    pub peer_id: i64,
    pub peer_title: String,
    pub peer_username: Option<String>,
    pub restricted: bool,
    pub items: Vec<TelegramScannedMedia>,
    pub scanned_messages: usize,
    pub next_offset_id: Option<i32>,
    pub has_more: bool,
}

/// 批量导出结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramExportResult {
    pub file_path: String,
    pub format: String,
    pub count: usize,
}

/// 跨频道 / 收藏夹转发请求
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramForwardRequest {
    pub source_peer_id: i64,
    pub message_ids: Vec<i32>,
    /// "me"（收藏夹）、"@username" 或 Bot API 对话 ID 字符串（如 "-1001234567890"）
    pub target_peer: String,
    /// "auto" | "direct" | "clone" | "reupload"
    pub mode: String,
    #[serde(default)]
    pub drop_author: bool,
    #[serde(default)]
    pub drop_caption: bool,
}

/// 跨频道 / 收藏夹转发执行报告
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramForwardResult {
    pub total: usize,
    pub succeeded: usize,
    pub direct_count: usize,
    pub reuploaded_count: usize,
    pub failed: usize,
    pub errors: Vec<String>,
}

/// 桌面端转发规则路由（按媒体类型/扩展名/关键词/体积自动分流目标频道或跳过）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TelegramForwardRouteRule {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 媒体类型白名单（空表示匹配任意类型）："video" | "photo" | "audio" | "document" | "voice" | "sticker"
    #[serde(default)]
    pub media_types: Vec<String>,
    /// 扩展名白名单（空表示匹配任意扩展名）
    #[serde(default)]
    pub extensions: Vec<String>,
    /// 文件名或正文关键词（不区分大小写）
    #[serde(default)]
    pub keyword: Option<String>,
    #[serde(default)]
    pub min_size_bytes: Option<u64>,
    #[serde(default)]
    pub max_size_bytes: Option<u64>,
    /// "forward" | "skip"
    #[serde(default = "default_route_action")]
    pub action: String,
    /// 动作=forward 时的目标对话（"me" / "@username" / Bot API 对话 ID）
    #[serde(default)]
    pub target_peer: String,
    #[serde(default)]
    pub target_title: String,
}

fn default_route_action() -> String {
    "forward".to_string()
}

/// 可持久化断点续传的 Telegram 转发任务
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramForwardJob {
    pub id: String,
    pub source_peer_id: i64,
    pub source_title: String,
    pub target_peer: String,
    pub target_title: String,
    /// "auto" | "direct" | "clone" | "reupload"
    pub mode: String,
    pub drop_author: bool,
    pub drop_caption: bool,
    #[serde(default)]
    pub use_route_rules: bool,
    #[serde(default)]
    pub route_rules: Vec<TelegramForwardRouteRule>,
    pub message_ids: Vec<i32>,
    /// 已完成检查点消息 ID（用于暂停/崩溃/重启后跳过已完成条目断点续传）
    #[serde(default)]
    pub completed_ids: Vec<i32>,
    #[serde(default)]
    pub skipped_ids: Vec<i32>,
    #[serde(default)]
    pub failed_ids: Vec<i32>,
    pub direct_count: usize,
    pub reuploaded_count: usize,
    pub routed_count: usize,
    /// "queued" | "running" | "paused" | "completed" | "error"
    pub status: String,
    pub last_error: Option<String>,
    #[serde(default)]
    pub errors: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 创建断点转发任务请求
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramCreateForwardJobRequest {
    pub source_peer_id: i64,
    pub source_title: String,
    pub message_ids: Vec<i32>,
    pub target_peer: String,
    pub target_title: String,
    pub mode: String,
    #[serde(default)]
    pub drop_author: bool,
    #[serde(default)]
    pub drop_caption: bool,
    #[serde(default)]
    pub use_route_rules: bool,
}

/// 并发上传大文件至 Telegram 频道 / 收藏夹任务
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramUploadJob {
    pub id: String,
    pub file_path: String,
    pub filename: String,
    pub file_size: u64,
    pub uploaded_bytes: u64,
    pub upload_speed: u64,
    pub target_peer: String,
    pub target_title: String,
    pub caption: String,
    pub as_photo: bool,
    pub threads: u32,
    /// "queued" | "uploading" | "paused" | "completed" | "error"
    pub status: String,
    pub error_message: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 批量创建 Telegram 并发上传任务请求
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramUploadRequest {
    pub file_paths: Vec<String>,
    pub target_peer: String,
    pub target_title: String,
    #[serde(default)]
    pub caption: String,
    #[serde(default)]
    pub as_photo: bool,
    pub threads: Option<u32>,
}

/// GitHub 最新版本检查结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub tag_name: String,
    pub has_update: bool,
    pub release_name: String,
    pub release_notes: String,
    pub published_at: Option<String>,
    pub release_url: String,
    pub asset_name: Option<String>,
    pub asset_download_url: Option<String>,
    pub asset_size: Option<u64>,
}

/// 解析版本号（兼容前缀 `v` 与后缀 `-beta`），判断 `latest` 是否新于 `current`
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    fn parse_tuple(s: &str) -> (u64, u64, u64) {
        let core = s
            .trim()
            .trim_start_matches(['v', 'V'])
            .split(['-', '+'])
            .next()
            .unwrap_or("");
        let mut parts = core.split('.');
        let major = parts.next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
        let minor = parts.next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
        let patch = parts.next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
        (major, minor, patch)
    }
    parse_tuple(latest) > parse_tuple(current)
}

/// 全局实时遥测（驱动侧栏与顶栏仪表）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalTelemetry {
    pub total_download_speed: u64,
    pub total_upload_speed: u64,
    pub disk_write_speed: u64,
    pub buffer_used_bytes: u64,
    pub buffer_capacity_bytes: u64,
    pub buffer_active_blocks: usize,
    pub buffer_pending_flushes: usize,
    pub total_flushed_bytes: u64,
    pub dht_nodes: u32,
    pub dht_status: String,
    pub native_messaging_running: bool,
    pub speed_sparkline: Vec<u64>,
}

/// 浏览器扩展检测与安装状态
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserIntegrationStatus {
    pub chrome_detected: bool,
    pub chrome_host_installed: bool,
    pub edge_detected: bool,
    pub edge_host_installed: bool,
    pub brave_detected: bool,
    pub brave_host_installed: bool,
    pub firefox_detected: bool,
    pub firefox_host_installed: bool,
    pub magnet_protocol_registered: bool,
    pub torrent_association_registered: bool,
    pub extension_dir: String,
    pub native_host_running: bool,
}

/// 路径穿越防护：净化单个文件名，移除非法字符和路径分隔符
pub fn sanitize_filename(raw: &str) -> String {
    let trimmed = raw.trim();
    // 仅保留最后一段 basename，阻止任何目录穿越
    let base = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim();

    let cleaned: String = base
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();

    let cleaned = cleaned.trim_matches([' ', '.']).to_string();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        format!("download_{}", chrono::Utc::now().timestamp())
    } else {
        cleaned
    }
}

/// 路径穿越防护：将相对路径安全拼接到目标根目录，拒绝 `..` 与绝对路径逃逸
pub fn resolve_safe_path(base_dir: &Path, relative_path: &str) -> Result<PathBuf, String> {
    let mut result = base_dir.to_path_buf();
    let candidate = Path::new(relative_path);

    let mut has_normal = false;
    for comp in candidate.components() {
        match comp {
            Component::Normal(part) => {
                let safe_part = sanitize_filename(&part.to_string_lossy());
                result.push(safe_part);
                has_normal = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("检测到非法路径穿越组件: {relative_path}"));
            }
        }
    }

    if !has_normal {
        return Err("目标文件名为空".to_string());
    }

    Ok(result)
}

/// 标准化 InfoHash：支持 v1 40位 Hex、v1 32位 Base32 及 v2 `btmh:1220` + 64位 Hex
pub fn normalize_info_hash(input: &str) -> Option<String> {
    let s = input.trim();

    // 1. 若是完整 magnet 链接，提取 xt 参数
    if s.to_ascii_lowercase().starts_with("magnet:?") {
        if let Ok(parsed) = url::Url::parse(s) {
            for (k, v) in parsed.query_pairs() {
                if k.eq_ignore_ascii_case("xt") {
                    if let Some(hash) = extract_xt_hash(&v) {
                        return Some(hash);
                    }
                }
            }
        }
        return None;
    }

    // 2. 尝试作为 xt 值或裸 Hash 解析
    extract_xt_hash(s)
}

fn extract_xt_hash(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();

    // v2: urn:btmh:1220<64-hex>
    if let Some(rest) = lower.strip_prefix("urn:btmh:1220") {
        if rest.len() == 64 && rest.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(format!("btmh:1220{rest}"));
        }
    }
    if let Some(rest) = lower.strip_prefix("btmh:1220") {
        if rest.len() == 64 && rest.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(format!("btmh:1220{rest}"));
        }
    }

    // v1: urn:btih:<hash>
    let bare = lower.strip_prefix("urn:btih:").unwrap_or(&lower);

    // v1 40-char Hex
    if bare.len() == 40 && bare.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(bare.to_string());
    }

    // v1 32-char Base32 -> 20 bytes -> 40-char lowercase Hex
    if bare.len() == 32 {
        let upper = bare.to_ascii_uppercase();
        if let Ok(decoded) = data_encoding::BASE32.decode(upper.as_bytes()) {
            if decoded.len() == 20 {
                return Some(hex::encode(decoded));
            }
        }
    }

    None
}

/// 根据分片与缓冲状态生成 100 格分块热图
pub fn compute_chunk_map(
    total_size: u64,
    segments: &[SegmentState],
    buffered_ranges: &[(u64, u64)],
    cells: usize,
) -> Vec<ChunkCellState> {
    if cells == 0 {
        return Vec::new();
    }
    if total_size == 0 {
        return vec![ChunkCellState::Pending; cells];
    }

    let mut map = vec![ChunkCellState::Pending; cells];
    let cell_size = (total_size as f64) / (cells as f64);

    for (idx, cell) in map.iter_mut().enumerate() {
        let c_start = (idx as f64 * cell_size).floor() as u64;
        let c_end = (((idx + 1) as f64 * cell_size).ceil() as u64)
            .min(total_size)
            .saturating_sub(1);

        // 先检查是否正在缓冲中
        let is_buffered = buffered_ranges
            .iter()
            .any(|&(b_start, b_end)| b_start <= c_end && b_end >= c_start);
        if is_buffered {
            *cell = ChunkCellState::Buffered;
            continue;
        }

        // 再检查分片下载进度
        let mut fully_covered = false;
        let mut active_here = false;

        for seg in segments {
            if seg.end < c_start || seg.start > c_end {
                continue;
            }
            if seg.completed || seg.current > c_end {
                fully_covered = true;
            } else if seg.current >= c_start && seg.current <= c_end && !seg.completed {
                active_here = true;
            }
        }

        if active_here {
            *cell = ChunkCellState::Downloading;
        } else if fully_covered {
            *cell = ChunkCellState::Flushed;
        }
    }

    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_and_safe_path() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("ubuntu:24.04?.iso"), "ubuntu_24.04_.iso");
        let base = Path::new("/tmp/downloads");
        assert!(resolve_safe_path(base, "../escape.txt").is_err());
        assert!(resolve_safe_path(base, "/etc/shadow").is_err());
        let ok = resolve_safe_path(base, "sub/dir/file.bin").unwrap();
        assert_eq!(ok, PathBuf::from("/tmp/downloads/sub/dir/file.bin"));
    }

    #[test]
    fn test_normalize_info_hash() {
        let hex_hash = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(
            normalize_info_hash(&format!("magnet:?xt=urn:btih:{hex_hash}&dn=test")),
            Some(hex_hash.to_string())
        );

        // Base32 编码 20 字节全 0xAB -> 32 字符
        let raw = [0xABu8; 20];
        let b32 = data_encoding::BASE32.encode(&raw);
        assert_eq!(b32.len(), 32);
        assert_eq!(
            normalize_info_hash(&format!("magnet:?xt=urn:btih:{b32}")),
            Some(hex::encode(raw))
        );

        let v2 = "a".repeat(64);
        assert_eq!(
            normalize_info_hash(&format!("magnet:?xt=urn:btmh:1220{v2}")),
            Some(format!("btmh:1220{v2}"))
        );
    }

    #[test]
    fn test_is_newer_version() {
        assert!(is_newer_version("0.2.1", "v0.2.2"));
        assert!(is_newer_version("0.2.1", "0.3.0"));
        assert!(is_newer_version("0.2.1", "1.0.0"));
        assert!(!is_newer_version("0.2.1", "v0.2.1"));
        assert!(!is_newer_version("0.2.1", "0.2.0"));
        assert!(!is_newer_version("0.2.1", "0.1.9"));
    }
}
