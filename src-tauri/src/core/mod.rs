pub mod bt_engine;
pub mod buffer_pool;
pub mod disk_io;
pub mod http_engine;
pub mod media_engine;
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

/// yt-dlp / FFmpeg 工具链状态
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaToolchainStatus {
    pub ytdlp_found: bool,
    pub ytdlp_path: Option<String>,
    pub ytdlp_version: Option<String>,
    pub ffmpeg_found: bool,
    pub ffmpeg_path: Option<String>,
    pub ffmpeg_version: Option<String>,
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

fn default_true() -> bool {
    true
}

fn default_media_quality() -> String {
    "best".to_string()
}

/// 全局应用设置
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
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
    #[serde(default = "default_true")]
    pub media_sniffing: bool,
    #[serde(default = "default_media_quality")]
    pub media_default_quality: String,
    #[serde(default)]
    pub ytdlp_path: String,
    #[serde(default)]
    pub ffmpeg_path: String,
    // Telegram MTProto 阶段 1 配置（兼容旧版 SQLite JSON 反序列化）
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
}

impl Default for AppSettings {
    fn default() -> Self {
        let download_dir = dirs::download_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .to_string_lossy()
            .to_string();
        Self {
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
            media_sniffing: true,
            media_default_quality: "best".to_string(),
            ytdlp_path: String::new(),
            ffmpeg_path: String::new(),
            tg_api_id: 0,
            tg_api_hash: String::new(),
            tg_proxy_url: String::new(),
            tg_dc_pool_size: 4,
            tg_threads: 4,
            tg_use_takeout: true,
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
}
