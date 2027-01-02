use crate::bridge::native_host::{NativeMessage, NativeResponse, NativeTaskPayload};
use crate::core::bt_engine::{detect_private_torrent, parse_magnet_hints, BtEngine};
use crate::core::buffer_pool::BufferPool;
use crate::core::disk_io::{unique_path_if_needed, DiskIoEngine};
use crate::core::http_engine::HttpEngine;
use crate::core::media_engine::{
    detect_media_site, validate_format_selector, MediaEngine, MediaNetworkOptions,
};
use crate::core::rate_limiter::RateLimiter;
use crate::core::tg_engine::{
    export_scanned_media, parse_tg_links, render_tg_filename_template, TgEngine, TgFilenameContext,
};
use crate::core::{
    normalize_info_hash, resolve_safe_path, sanitize_filename, AppSettings, ChunkCellState,
    DownloadTask, GlobalTelemetry, MediaProbeResult, MediaToolchainStatus, TaskKind, TaskStatus,
    TelegramAuthStepResult, TelegramCreateForwardJobRequest, TelegramDialogItem,
    TelegramExportResult, TelegramForwardJob, TelegramForwardRequest, TelegramForwardResult,
    TelegramMediaPreview, TelegramQrLoginState, TelegramScanFilter, TelegramScanResult,
    TelegramScannedMedia, TelegramStatus, TelegramUploadJob, TelegramUploadRequest,
};
use crate::db::Database;
use base64::Engine as _;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::time::Duration;
use tokio_util::sync::CancellationToken;

/// 全局应用核心状态（持有任务表、缓冲池、限速器、HTTP/BT/音视频/Telegram 引擎与 SQLite）
pub struct AppState {
    pub db: Database,
    pub disk_io: DiskIoEngine,
    pub buffer_pool: BufferPool,
    pub rate_limiter: RateLimiter,
    pub http_engine: Arc<HttpEngine>,
    pub bt_engine: Arc<BtEngine>,
    pub media_engine: Arc<MediaEngine>,
    pub tg_engine: Arc<TgEngine>,
    pub tasks: Arc<Mutex<HashMap<String, DownloadTask>>>,
    pub cancellations: Arc<Mutex<HashMap<String, CancellationToken>>>,
    pub tg_forward_jobs: Arc<Mutex<HashMap<String, TelegramForwardJob>>>,
    pub tg_forward_cancellations: Arc<Mutex<HashMap<String, CancellationToken>>>,
    pub tg_upload_jobs: Arc<Mutex<HashMap<String, TelegramUploadJob>>>,
    pub tg_upload_cancellations: Arc<Mutex<HashMap<String, CancellationToken>>>,
    /// 仅保存在内存中的在线视频 Cookie（不落盘 SQLite，保障隐私安全）
    pub media_cookies: Arc<Mutex<HashMap<String, String>>>,
    pub settings: Arc<Mutex<AppSettings>>,
    pub speed_sparkline: Arc<Mutex<Vec<u64>>>,
    pub native_host_running: Arc<AtomicBool>,
}

impl AppState {
    pub fn initialize(data_dir: PathBuf) -> Result<Arc<Self>, String> {
        let db = Database::open(&data_dir.join("turbolane.db"))?;
        let mut settings = db.load_settings();
        settings.auto_start = crate::bridge::autostart::is_autostart_enabled();

        let disk_io = DiskIoEngine::new(128);
        let buffer_pool = BufferPool::new(
            settings.buffer_pool_mb,
            settings.block_size_mb,
            disk_io.clone(),
        );
        let rate_limiter = RateLimiter::new(
            settings.max_download_speed_kbps.saturating_mul(1024),
            settings.max_upload_speed_kbps.saturating_mul(1024),
        );

        let http_engine = Arc::new(HttpEngine::new(
            buffer_pool.clone(),
            rate_limiter.clone(),
            db.clone(),
        ));
        let _ = http_engine.reconfigure_proxy(&settings);
        let bt_engine = Arc::new(BtEngine::new(PathBuf::from(&settings.download_dir), db.clone()));
        bt_engine.reconfigure_proxy(&settings);
        let media_engine = Arc::new(MediaEngine::new(data_dir.clone(), db.clone()));
        let tg_engine = Arc::new(TgEngine::new(
            data_dir.join("telegram_session.json"),
            buffer_pool.clone(),
            rate_limiter.clone(),
            db.clone(),
        ));

        let loaded = db.load_all_tasks().unwrap_or_default();
        let mut map = HashMap::new();
        for t in loaded {
            map.insert(t.id.clone(), t);
        }

        let mut fwd_map = HashMap::new();
        for j in db.load_tg_forward_jobs().unwrap_or_default() {
            fwd_map.insert(j.id.clone(), j);
        }

        let mut up_map = HashMap::new();
        for j in db.load_tg_upload_jobs().unwrap_or_default() {
            up_map.insert(j.id.clone(), j);
        }

        let state = Arc::new(Self {
            db,
            disk_io,
            buffer_pool,
            rate_limiter,
            http_engine,
            bt_engine,
            media_engine,
            tg_engine,
            tasks: Arc::new(Mutex::new(map)),
            cancellations: Arc::new(Mutex::new(HashMap::new())),
            tg_forward_jobs: Arc::new(Mutex::new(fwd_map)),
            tg_forward_cancellations: Arc::new(Mutex::new(HashMap::new())),
            tg_upload_jobs: Arc::new(Mutex::new(up_map)),
            tg_upload_cancellations: Arc::new(Mutex::new(HashMap::new())),
            media_cookies: Arc::new(Mutex::new(HashMap::new())),
            settings: Arc::new(Mutex::new(settings)),
            speed_sparkline: Arc::new(Mutex::new(vec![0; 24])),
            native_host_running: Arc::new(AtomicBool::new(false)),
        });

        state.spawn_telemetry_loop();
        Ok(state)
    }

    fn spawn_telemetry_loop(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let fut = async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(1));
            loop {
                ticker.tick().await;
                let Some(state) = weak.upgrade() else {
                    break;
                };
                state.bt_engine.sync_live_stats(&state.tasks);

                let total_down: u64 = {
                    let guard = state.tasks.lock().unwrap();
                    guard.values().map(|t| t.download_speed).sum()
                };
                let mut spark = state.speed_sparkline.lock().unwrap();
                spark.push(total_down);
                if spark.len() > 30 {
                    spark.remove(0);
                }
            }
        };

        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(fut);
        } else {
            tauri::async_runtime::spawn(fut);
        }
    }

    /// 列出所有任务（按创建时间倒序）
    pub fn list_tasks(&self) -> Vec<DownloadTask> {
        let mut list: Vec<DownloadTask> = self.tasks.lock().unwrap().values().cloned().collect();
        let disk_bps = self.disk_io.current_write_bps();
        for t in &mut list {
            if t.status == TaskStatus::Downloading {
                t.disk_write_speed = disk_bps;
            }
        }
        list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        list
    }

    /// 汇总全局实时遥测（缓冲池、DHT 节点、总速率、Sparkline）
    pub async fn get_telemetry(&self) -> GlobalTelemetry {
        let (total_down, total_up) = {
            let guard = self.tasks.lock().unwrap();
            let d: u64 = guard.values().map(|t| t.download_speed).sum();
            let task_up: u64 = guard.values().map(|t| t.upload_speed).sum();
            let tg_up: u64 = self
                .tg_upload_jobs
                .lock()
                .unwrap()
                .values()
                .map(|u| u.upload_speed)
                .sum();
            (d, task_up.saturating_add(tg_up))
        };
        let buf = self.buffer_pool.snapshot();
        let (dht_nodes, dht_status) = self.bt_engine.dht_telemetry().await;
        let sparkline = self.speed_sparkline.lock().unwrap().clone();

        GlobalTelemetry {
            total_download_speed: total_down,
            total_upload_speed: total_up,
            disk_write_speed: self.disk_io.current_write_bps(),
            buffer_used_bytes: buf.used_bytes,
            buffer_capacity_bytes: buf.capacity_bytes,
            buffer_active_blocks: buf.active_blocks,
            buffer_pending_flushes: buf.pending_flushes,
            total_flushed_bytes: buf.total_flushed_bytes,
            dht_nodes,
            dht_status,
            native_messaging_running: self.native_host_running.load(Ordering::Relaxed),
            speed_sparkline: sparkline,
        }
    }

    /// 创建并启动 HTTP/HTTPS 多线程任务
    pub async fn add_http_task(
        self: &Arc<Self>,
        url: String,
        filename: Option<String>,
        save_dir: Option<String>,
        threads: Option<u32>,
        headers: HashMap<String, String>,
    ) -> Result<DownloadTask, String> {
        let parsed = url::Url::parse(url.trim()).map_err(|e| format!("URL 格式非法: {e}"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("仅支持 http:// 或 https:// 协议链接".to_string());
        }

        let settings = self.settings.lock().unwrap().clone();
        let target_dir = PathBuf::from(
            save_dir
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| settings.download_dir.clone()),
        );
        let raw_name = filename
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                parsed
                    .path_segments()
                    .and_then(|mut s| s.next_back())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("download.bin")
                    .to_string()
            });
        let safe_name = sanitize_filename(&raw_name);
        let safe_path = resolve_safe_path(&target_dir, &safe_name)?;
        let final_path = unique_path_if_needed(&safe_path);
        let final_name = final_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or(safe_name);

        let now = chrono::Utc::now().timestamp();
        let task_id = uuid::Uuid::new_v4().to_string();
        let task = DownloadTask {
            id: task_id.clone(),
            kind: TaskKind::Http,
            name: final_name,
            url: url.trim().to_string(),
            save_dir: target_dir.to_string_lossy().to_string(),
            save_path: final_path.to_string_lossy().to_string(),
            total_size: 0,
            downloaded_size: 0,
            uploaded_size: 0,
            download_speed: 0,
            upload_speed: 0,
            disk_write_speed: 0,
            eta_seconds: None,
            status: TaskStatus::Queued,
            error_message: None,
            threads: threads.unwrap_or(settings.default_threads).clamp(1, 32),
            active_threads: 0,
            supports_range: false,
            etag: None,
            last_modified: None,
            headers,
            segments: Vec::new(),
            chunk_map: vec![ChunkCellState::Pending; 100],
            speed_history: Vec::new(),
            buffered_bytes: 0,
            info_hash: None,
            is_private: false,
            sequential: false,
            peers: 0,
            seeds: 0,
            files: Vec::new(),
            trackers: Vec::new(),
            media_site: None,
            media_format: None,
            media_audio_only: false,
            media_thumbnail: None,
            media_duration: None,
            media_formats: Vec::new(),
            created_at: now,
            updated_at: now,
        };

        self.db.upsert_task(&task)?;
        self.tasks
            .lock()
            .unwrap()
            .insert(task_id.clone(), task.clone());

        self.spawn_http_runner(task_id);
        Ok(task)
    }

    /// 创建磁力链接任务（支持 v1 Hex/Base32、v2 btmh 以及裸 InfoHash 自动补全，带全局 InfoHash 去重）
    pub async fn add_magnet_task(
        self: &Arc<Self>,
        raw_input: String,
        save_dir: Option<String>,
        sequential: bool,
    ) -> Result<DownloadTask, String> {
        let trimmed = raw_input.trim();
        let (info_hash_opt, dup_id) = self.bt_engine.normalize_and_check_duplicate(trimmed);
        let Some(info_hash) = info_hash_opt else {
            return Err("无法识别有效的磁力链接或 InfoHash（支持 v1 40位 Hex / 32位 Base32 及 v2 btmh）".to_string());
        };

        if let Some(existing_id) = dup_id {
            if let Some(existing) = self.tasks.lock().unwrap().get(&existing_id).cloned() {
                return Ok(existing);
            }
        }

        let magnet_url = if trimmed.to_ascii_lowercase().starts_with("magnet:?") {
            trimmed.to_string()
        } else if let Some(rest) = info_hash.strip_prefix("btmh:1220") {
            format!("magnet:?xt=urn:btmh:1220{rest}")
        } else {
            format!("magnet:?xt=urn:btih:{info_hash}")
        };

        let (dn_opt, trackers) = parse_magnet_hints(&magnet_url);
        let settings = self.settings.lock().unwrap().clone();
        let target_dir = save_dir
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| settings.download_dir.clone());
        let name = dn_opt.unwrap_or_else(|| format!("magnet-{}", &info_hash[..8.min(info_hash.len())]));

        let now = chrono::Utc::now().timestamp();
        let task_id = uuid::Uuid::new_v4().to_string();
        let task = DownloadTask {
            id: task_id.clone(),
            kind: TaskKind::Magnet,
            name,
            url: magnet_url.clone(),
            save_dir: target_dir.clone(),
            save_path: target_dir.clone(),
            total_size: 0,
            downloaded_size: 0,
            uploaded_size: 0,
            download_speed: 0,
            upload_speed: 0,
            disk_write_speed: 0,
            eta_seconds: None,
            status: TaskStatus::MetadataFetching,
            error_message: None,
            threads: 0,
            active_threads: 0,
            supports_range: false,
            etag: None,
            last_modified: None,
            headers: HashMap::new(),
            segments: Vec::new(),
            chunk_map: vec![ChunkCellState::Pending; 100],
            speed_history: Vec::new(),
            buffered_bytes: 0,
            info_hash: Some(info_hash),
            is_private: false,
            sequential,
            peers: 0,
            seeds: 0,
            files: Vec::new(),
            trackers,
            media_site: None,
            media_format: None,
            media_audio_only: false,
            media_thumbnail: None,
            media_duration: None,
            media_formats: Vec::new(),
            created_at: now,
            updated_at: now,
        };

        self.db.upsert_task(&task)?;
        self.tasks
            .lock()
            .unwrap()
            .insert(task_id.clone(), task.clone());

        let bt = self.bt_engine.clone();
        let tasks = self.tasks.clone();
        tokio::spawn(async move {
            bt.fetch_metadata(
                task_id,
                Ok(magnet_url),
                target_dir,
                settings.bt_auto_select_all,
                sequential,
                settings.bt_enable_dht,
                settings.bt_enable_lsd,
                settings.max_download_speed_kbps,
                settings.max_upload_speed_kbps,
                tasks,
            )
            .await;
        });

        Ok(task)
    }

    /// 通过 `.torrent` 原始字节创建任务（支持本地导入与扩展 Base64 直传，自动检测 PT 私有标志）
    pub async fn add_torrent_bytes_task(
        self: &Arc<Self>,
        torrent_bytes: Vec<u8>,
        filename_hint: Option<String>,
        save_dir: Option<String>,
        sequential: bool,
    ) -> Result<DownloadTask, String> {
        if torrent_bytes.is_empty() {
            return Err("种子文件内容为空".to_string());
        }
        let is_private = detect_private_torrent(&torrent_bytes);

        // 预先解析 InfoHash 做去重
        let parsed_hash = librqbit::torrent_from_bytes(&torrent_bytes)
            .ok()
            .map(|meta| hex::encode(meta.info_hash.0));

        if let Some(ref hash) = parsed_hash {
            if let Some(existing_id) = self.db.find_task_id_by_info_hash(hash) {
                if let Some(existing) = self.tasks.lock().unwrap().get(&existing_id).cloned() {
                    return Ok(existing);
                }
            }
        }

        let settings = self.settings.lock().unwrap().clone();
        let target_dir = save_dir
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| settings.download_dir.clone());
        let name = filename_hint
            .map(|n| sanitize_filename(&n))
            .unwrap_or_else(|| "torrent-task".to_string());

        let now = chrono::Utc::now().timestamp();
        let task_id = uuid::Uuid::new_v4().to_string();
        let task = DownloadTask {
            id: task_id.clone(),
            kind: TaskKind::Torrent,
            name,
            url: "torrent://local".to_string(),
            save_dir: target_dir.clone(),
            save_path: target_dir.clone(),
            total_size: 0,
            downloaded_size: 0,
            uploaded_size: 0,
            download_speed: 0,
            upload_speed: 0,
            disk_write_speed: 0,
            eta_seconds: None,
            status: TaskStatus::MetadataFetching,
            error_message: None,
            threads: 0,
            active_threads: 0,
            supports_range: false,
            etag: None,
            last_modified: None,
            headers: HashMap::new(),
            segments: Vec::new(),
            chunk_map: vec![ChunkCellState::Pending; 100],
            speed_history: Vec::new(),
            buffered_bytes: 0,
            info_hash: parsed_hash,
            is_private,
            sequential,
            peers: 0,
            seeds: 0,
            files: Vec::new(),
            trackers: Vec::new(),
            media_site: None,
            media_format: None,
            media_audio_only: false,
            media_thumbnail: None,
            media_duration: None,
            media_formats: Vec::new(),
            created_at: now,
            updated_at: now,
        };

        self.db.upsert_task(&task)?;
        self.tasks
            .lock()
            .unwrap()
            .insert(task_id.clone(), task.clone());

        let bt = self.bt_engine.clone();
        let tasks = self.tasks.clone();
        tokio::spawn(async move {
            bt.fetch_metadata(
                task_id,
                Err(torrent_bytes),
                target_dir,
                settings.bt_auto_select_all,
                sequential,
                settings.bt_enable_dht,
                settings.bt_enable_lsd,
                settings.max_download_speed_kbps,
                settings.max_upload_speed_kbps,
                tasks,
            )
            .await;
        });

        Ok(task)
    }

    fn build_media_net_opts(&self) -> MediaNetworkOptions {
        let settings = self.settings.lock().unwrap().clone();
        let (proxy_url, force_direct_proxy) = match crate::core::proxy::resolve_media_proxy_arg(&settings) {
            Ok(crate::core::proxy::YtdlpProxyArg::Direct) => (String::new(), true),
            Ok(crate::core::proxy::YtdlpProxyArg::Url(u)) => (u, false),
            Ok(crate::core::proxy::YtdlpProxyArg::None) | Err(_) => (String::new(), false),
        };
        MediaNetworkOptions {
            custom_ytdlp: settings.ytdlp_path,
            custom_ffmpeg: settings.ffmpeg_path,
            proxy_url,
            force_direct_proxy,
            direct_cn_sites: settings.media_direct_cn_sites,
            cookies_browser: settings.media_cookies_browser,
        }
    }

    fn resolve_installer_proxy(&self) -> String {
        let settings = self.settings.lock().unwrap().clone();
        crate::core::proxy::resolve_media_effective_proxy(&settings)
            .ok()
            .flatten()
            .map(|p| p.url)
            .unwrap_or_default()
    }

    /// 检测 yt-dlp / FFmpeg / JS 运行时工具链状态
    pub async fn get_media_toolchain_status(&self) -> MediaToolchainStatus {
        let settings = self.settings.lock().unwrap().clone();
        self.media_engine
            .detect_toolchain(&settings.ytdlp_path, &settings.ffmpeg_path)
            .await
    }

    /// 一键下载并安装官方 yt-dlp 到应用数据目录
    pub async fn install_ytdlp(&self) -> Result<MediaToolchainStatus, String> {
        let proxy = self.resolve_installer_proxy();
        self.media_engine.install_ytdlp(&proxy).await
    }

    /// 一键下载并安装 Deno JS 运行时到应用数据目录（解决 YouTube EJS 挑战）
    pub async fn install_deno(&self) -> Result<MediaToolchainStatus, String> {
        let proxy = self.resolve_installer_proxy();
        self.media_engine.install_deno(&proxy).await
    }

    /// 一键下载并安装 FFmpeg 混流器到应用数据目录（支持 YouTube/B站 1080P/4K DASH 合并）
    pub async fn install_ffmpeg(&self) -> Result<MediaToolchainStatus, String> {
        let proxy = self.resolve_installer_proxy();
        self.media_engine.install_ffmpeg(&proxy).await
    }

    /// 探测在线视频/音频元数据与可选清晰度格式（YouTube / X / Bilibili / 抖音等）
    pub async fn probe_media_url(
        &self,
        url: String,
        headers: HashMap<String, String>,
        cookies_txt: Option<String>,
    ) -> Result<MediaProbeResult, String> {
        let net_opts = self.build_media_net_opts();
        self.media_engine
            .probe_media(&url, &headers, cookies_txt.as_deref(), &net_opts)
            .await
    }

    /// 创建在线音视频任务（支持直接按预设下载，或先探测格式等待用户在弹窗选择清晰度/音频）
    pub async fn add_media_task(
        self: &Arc<Self>,
        url: String,
        title: Option<String>,
        save_dir: Option<String>,
        media_site: Option<String>,
        format_selector: Option<String>,
        audio_only: bool,
        select_format: bool,
        headers: HashMap<String, String>,
        cookies_txt: Option<String>,
    ) -> Result<DownloadTask, String> {
        let parsed = url::Url::parse(url.trim()).map_err(|e| format!("URL 格式非法: {e}"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("仅支持 http:// 或 https:// 在线音视频链接".to_string());
        }

        let settings = self.settings.lock().unwrap().clone();
        let target_dir = PathBuf::from(
            save_dir
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| settings.download_dir.clone()),
        );
        let site = media_site
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| detect_media_site(url.trim()));

        let chosen_format = format_selector
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if audio_only {
                    "audio_m4a".to_string()
                } else {
                    settings.media_default_quality.clone()
                }
            });
        let validated_format = validate_format_selector(&chosen_format)?;

        let display_name = title
            .filter(|s| !s.trim().is_empty())
            .map(|s| sanitize_filename(&s))
            .unwrap_or_else(|| "在线音视频任务".to_string());

        let now = chrono::Utc::now().timestamp();
        let task_id = uuid::Uuid::new_v4().to_string();
        let initial_status = if select_format {
            TaskStatus::MetadataFetching
        } else {
            TaskStatus::Queued
        };

        // 移除 headers 中可能重复的敏感 Cookie 字段后持久化（Cookie 仅存于内存 media_cookies 中）
        let mut persisted_headers = headers.clone();
        let header_cookie = persisted_headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
            .map(|(k, v)| (k.clone(), v.clone()));
        if let Some((cookie_key, _)) = &header_cookie {
            persisted_headers.remove(cookie_key);
        }

        let effective_cookies_txt = cookies_txt
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                header_cookie.and_then(|(_, raw)| {
                    crate::core::media_engine::raw_cookie_header_to_netscape(url.trim(), &raw)
                })
            });

        if let Some(ref c) = effective_cookies_txt {
            self.media_cookies
                .lock()
                .unwrap()
                .insert(task_id.clone(), c.clone());
        }

        let task = DownloadTask {
            id: task_id.clone(),
            kind: TaskKind::Media,
            name: display_name,
            url: url.trim().to_string(),
            save_dir: target_dir.to_string_lossy().to_string(),
            save_path: target_dir.to_string_lossy().to_string(),
            total_size: 0,
            downloaded_size: 0,
            uploaded_size: 0,
            download_speed: 0,
            upload_speed: 0,
            disk_write_speed: 0,
            eta_seconds: None,
            status: initial_status,
            error_message: None,
            threads: settings.default_threads.clamp(1, 8),
            active_threads: 0,
            supports_range: true,
            etag: None,
            last_modified: None,
            headers: persisted_headers,
            segments: Vec::new(),
            chunk_map: vec![ChunkCellState::Pending; 100],
            speed_history: Vec::new(),
            buffered_bytes: 0,
            info_hash: None,
            is_private: false,
            sequential: false,
            peers: 0,
            seeds: 0,
            files: Vec::new(),
            trackers: Vec::new(),
            media_site: Some(site),
            media_format: Some(validated_format),
            media_audio_only: audio_only,
            media_thumbnail: None,
            media_duration: None,
            media_formats: Vec::new(),
            created_at: now,
            updated_at: now,
        };

        self.db.upsert_task(&task)?;
        self.tasks
            .lock()
            .unwrap()
            .insert(task_id.clone(), task.clone());

        if select_format {
            // 两阶段：后台异步探测可用清晰度/音频轨道，就绪后进入 AwaitingFileSelection
            let state_clone = self.clone();
            let tid = task_id.clone();
            let probe_url = url.trim().to_string();
            let probe_headers = headers;
            tokio::spawn(async move {
                let cookies = state_clone.media_cookies.lock().unwrap().get(&tid).cloned();
                let net_opts = state_clone.build_media_net_opts();
                match state_clone
                    .media_engine
                    .probe_media(&probe_url, &probe_headers, cookies.as_deref(), &net_opts)
                    .await
                {
                    Ok(probe) => {
                        let updated = {
                            let mut guard = state_clone.tasks.lock().unwrap();
                            if let Some(t) = guard.get_mut(&tid) {
                                if !probe.title.trim().is_empty() {
                                    t.name = sanitize_filename(&probe.title);
                                }
                                t.media_site = Some(probe.site);
                                t.media_thumbnail = probe.thumbnail;
                                t.media_duration = probe.duration_seconds;
                                t.media_formats = probe.formats;
                                t.status = TaskStatus::AwaitingFileSelection;
                                t.error_message = None;
                                t.updated_at = chrono::Utc::now().timestamp();
                                Some(t.clone())
                            } else {
                                None
                            }
                        };
                        if let Some(t) = updated {
                            let _ = state_clone.db.upsert_task(&t);
                        }
                    }
                    Err(e) => {
                        let updated = {
                            let mut guard = state_clone.tasks.lock().unwrap();
                            if let Some(t) = guard.get_mut(&tid) {
                                t.status = TaskStatus::Error;
                                t.error_message = Some(e);
                                t.updated_at = chrono::Utc::now().timestamp();
                                Some(t.clone())
                            } else {
                                None
                            }
                        };
                        if let Some(t) = updated {
                            let _ = state_clone.db.upsert_task(&t);
                        }
                    }
                }
            });
        } else {
            self.spawn_media_runner(task_id);
        }

        Ok(task)
    }

    /// 确认在线音视频任务的清晰度/音频格式并启动下载
    pub async fn confirm_media_format(
        self: &Arc<Self>,
        task_id: &str,
        format_selector: String,
        audio_only: bool,
        custom_name: Option<String>,
    ) -> Result<(), String> {
        let validated = validate_format_selector(&format_selector)?;
        let updated = {
            let mut guard = self.tasks.lock().unwrap();
            let Some(t) = guard.get_mut(task_id) else {
                return Err("任务不存在".to_string());
            };
            if t.kind != TaskKind::Media {
                return Err("仅在线音视频任务支持格式选择".to_string());
            }
            if let Some(name) = custom_name.filter(|s| !s.trim().is_empty()) {
                t.name = sanitize_filename(&name);
            }
            t.media_format = Some(validated);
            t.media_audio_only = audio_only;
            t.status = TaskStatus::Queued;
            t.error_message = None;
            t.updated_at = chrono::Utc::now().timestamp();
            t.clone()
        };
        self.db.upsert_task(&updated)?;
        self.spawn_media_runner(task_id.to_string());
        Ok(())
    }

    /// 确认 BT/磁力文件勾选并开始下载
    pub async fn confirm_bt_files(
        &self,
        task_id: &str,
        selected_indices: Vec<usize>,
        sequential: bool,
    ) -> Result<(), String> {
        if selected_indices.is_empty() {
            return Err("请至少勾选一个需要下载的文件".to_string());
        }
        let settings = self.settings.lock().unwrap().clone();
        self.bt_engine
            .confirm_files_and_start(
                task_id,
                selected_indices,
                sequential,
                settings.bt_enable_dht,
                settings.bt_enable_lsd,
                settings.max_download_speed_kbps,
                settings.max_upload_speed_kbps,
                self.tasks.clone(),
            )
            .await
    }

    /// 解析单条或多条 Telegram 链接（支持公开/私有/受限频道、话题与范围批量）并创建多线程下载任务
    pub async fn add_telegram_tasks(
        self: &Arc<Self>,
        raw_links: String,
        save_dir: Option<String>,
        threads: Option<u32>,
        expand_album: bool,
    ) -> Result<Vec<DownloadTask>, String> {
        let targets = parse_tg_links(&raw_links);
        if targets.is_empty() {
            return Err("未识别到有效的 Telegram 链接（支持 https://t.me/<频道>/<消息ID> 或 https://t.me/c/<私有频道ID>/<消息ID>）".to_string());
        }

        let settings = self.settings.lock().unwrap().clone();
        let target_dir = PathBuf::from(
            save_dir
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| settings.download_dir.clone()),
        );
        let thread_count = threads.unwrap_or(settings.tg_threads).clamp(1, 16);

        let mut created = Vec::new();
        let mut seen_urls = std::collections::HashSet::new();

        for target in targets {
            let media_list = self
                .tg_engine
                .resolve_link_media(&settings, &target, expand_album)
                .await?;

            for media in media_list {
                if !seen_urls.insert(media.canonical_url.clone()) {
                    continue;
                }
                let rendered_name = render_tg_filename_template(
                    &settings.tg_filename_template,
                    &TgFilenameContext {
                        filename: &media.filename,
                        msg_id: media.message_id,
                        peer_label: &media.peer_label,
                        media_type: &media.media_type,
                        dc_id: media.dc_id,
                        date_ts: media.date,
                    },
                );
                let safe_name = sanitize_filename(&rendered_name);
                let safe_path = resolve_safe_path(&target_dir, &safe_name)?;
                let final_path = unique_path_if_needed(&safe_path);
                let final_name = final_path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or(safe_name);

                let now = chrono::Utc::now().timestamp();
                let task_id = uuid::Uuid::new_v4().to_string();
                let task = DownloadTask {
                    id: task_id.clone(),
                    kind: TaskKind::Telegram,
                    name: final_name,
                    url: media.canonical_url,
                    save_dir: target_dir.to_string_lossy().to_string(),
                    save_path: final_path.to_string_lossy().to_string(),
                    total_size: media.total_size,
                    downloaded_size: 0,
                    uploaded_size: 0,
                    download_speed: 0,
                    upload_speed: 0,
                    disk_write_speed: 0,
                    eta_seconds: None,
                    status: TaskStatus::Queued,
                    error_message: None,
                    threads: thread_count,
                    active_threads: 0,
                    supports_range: true,
                    etag: Some(format!("DC{}", media.dc_id)),
                    last_modified: None,
                    headers: HashMap::new(),
                    segments: Vec::new(),
                    chunk_map: vec![ChunkCellState::Pending; 100],
                    speed_history: Vec::new(),
                    buffered_bytes: 0,
                    info_hash: None,
                    is_private: false,
                    sequential: false,
                    peers: 0,
                    seeds: 0,
                    files: Vec::new(),
                    trackers: Vec::new(),
                    media_site: None,
                    media_format: None,
                    media_audio_only: false,
                    media_thumbnail: None,
                    media_duration: None,
                    media_formats: Vec::new(),
                    created_at: now,
                    updated_at: now,
                };

                self.db.upsert_task(&task)?;
                self.tasks
                    .lock()
                    .unwrap()
                    .insert(task_id.clone(), task.clone());

                self.spawn_tg_runner(task_id);
                created.push(task);
            }
        }

        if created.is_empty() {
            return Err("所选 Telegram 链接中未包含可下载的媒体文件".to_string());
        }

        Ok(created)
    }

    pub async fn tg_get_status(&self) -> TelegramStatus {
        let settings = self.get_settings();
        self.tg_engine.get_status(&settings).await
    }

    pub async fn tg_poll_qr_login(&self) -> Result<TelegramQrLoginState, String> {
        let settings = self.get_settings();
        self.tg_engine.poll_qr_login(&settings).await
    }

    pub async fn tg_request_phone_code(&self, phone: &str) -> Result<TelegramAuthStepResult, String> {
        let settings = self.get_settings();
        self.tg_engine.request_phone_code(&settings, phone).await
    }

    pub async fn tg_submit_phone_code(&self, code: &str) -> Result<TelegramAuthStepResult, String> {
        let settings = self.get_settings();
        self.tg_engine.submit_phone_code(&settings, code).await
    }

    pub async fn tg_submit_2fa_password(
        &self,
        password: &str,
    ) -> Result<TelegramAuthStepResult, String> {
        let settings = self.get_settings();
        self.tg_engine.submit_2fa_password(&settings, password).await
    }

    pub async fn tg_logout(&self) -> Result<(), String> {
        self.tg_engine.logout().await
    }

    pub async fn tg_list_dialogs(
        &self,
        limit: Option<usize>,
    ) -> Result<Vec<TelegramDialogItem>, String> {
        let settings = self.get_settings();
        self.tg_engine
            .list_dialogs(&settings, limit.unwrap_or(200))
            .await
    }

    pub async fn tg_scan_chat_media(
        &self,
        filter: TelegramScanFilter,
    ) -> Result<TelegramScanResult, String> {
        let settings = self.get_settings();
        self.tg_engine.scan_chat_media(&settings, &filter).await
    }

    pub async fn tg_fetch_media_preview(
        &self,
        peer_id: i64,
        msg_id: i32,
    ) -> Result<TelegramMediaPreview, String> {
        let settings = self.get_settings();
        self.tg_engine
            .fetch_media_preview(&settings, peer_id, msg_id)
            .await
    }

    /// 将已扫描的 Telegram 媒体项直接批量入队（应用文件名模板 + 免重复拉取消息元数据 + 并发信号量平滑排队）
    pub async fn tg_enqueue_scanned_items(
        self: &Arc<Self>,
        items: Vec<TelegramScannedMedia>,
        save_dir: Option<String>,
        threads: Option<u32>,
        peer_label: Option<String>,
        filename_template: Option<String>,
    ) -> Result<Vec<DownloadTask>, String> {
        if items.is_empty() {
            return Err("请至少勾选一个要下载的 Telegram 媒体文件".to_string());
        }
        let settings = self.get_settings();
        let target_dir = PathBuf::from(
            save_dir
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| settings.download_dir.clone()),
        );
        let thread_count = threads.unwrap_or(settings.tg_threads).clamp(1, 16);
        let active_tpl = filename_template
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| settings.tg_filename_template.clone());

        let mut created = Vec::new();
        let mut seen_urls = std::collections::HashSet::new();

        for item in items {
            if !seen_urls.insert(item.canonical_url.clone()) {
                continue;
            }
            let effective_peer = peer_label
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("peer_{}", item.peer_id.abs()));
            let rendered_name = render_tg_filename_template(
                &active_tpl,
                &TgFilenameContext {
                    filename: &item.filename,
                    msg_id: item.msg_id,
                    peer_label: &effective_peer,
                    media_type: &item.media_type,
                    dc_id: item.dc_id,
                    date_ts: item.date,
                },
            );
            let safe_name = sanitize_filename(&rendered_name);
            let safe_path = resolve_safe_path(&target_dir, &safe_name)?;
            let final_path = unique_path_if_needed(&safe_path);
            let final_name = final_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or(safe_name);

            let now = chrono::Utc::now().timestamp();
            let task_id = uuid::Uuid::new_v4().to_string();
            let task = DownloadTask {
                id: task_id.clone(),
                kind: TaskKind::Telegram,
                name: final_name,
                url: item.canonical_url,
                save_dir: target_dir.to_string_lossy().to_string(),
                save_path: final_path.to_string_lossy().to_string(),
                total_size: item.size,
                downloaded_size: 0,
                uploaded_size: 0,
                download_speed: 0,
                upload_speed: 0,
                disk_write_speed: 0,
                eta_seconds: None,
                status: TaskStatus::Queued,
                error_message: None,
                threads: thread_count,
                active_threads: 0,
                supports_range: true,
                etag: Some(format!("DC{}", item.dc_id)),
                last_modified: None,
                headers: HashMap::new(),
                segments: Vec::new(),
                chunk_map: vec![ChunkCellState::Pending; 100],
                speed_history: Vec::new(),
                buffered_bytes: 0,
                info_hash: None,
                is_private: item.restricted,
                sequential: false,
                peers: 0,
                seeds: 0,
                files: Vec::new(),
                trackers: Vec::new(),
                media_site: None,
                media_format: None,
                media_audio_only: false,
                media_thumbnail: None,
                media_duration: None,
                media_formats: Vec::new(),
                created_at: now,
                updated_at: now,
            };

            self.db.upsert_task(&task)?;
            self.tasks
                .lock()
                .unwrap()
                .insert(task_id.clone(), task.clone());

            self.spawn_tg_runner(task_id);
            created.push(task);
        }

        Ok(created)
    }

    pub fn tg_export_scanned_media(
        &self,
        items: Vec<TelegramScannedMedia>,
        peer_id: i64,
        format: String,
        dest_path: Option<String>,
    ) -> Result<TelegramExportResult, String> {
        if items.is_empty() {
            return Err("没有可导出的媒体条目".to_string());
        }
        let path = if let Some(p) = dest_path.filter(|s| !s.trim().is_empty()) {
            PathBuf::from(p)
        } else {
            let settings = self.get_settings();
            let ext = if format.eq_ignore_ascii_case("links") || format.eq_ignore_ascii_case("txt")
            {
                "txt"
            } else {
                "json"
            };
            let ts = chrono::Utc::now().timestamp();
            let fname = format!("tg_export_{}_{ts}.{ext}", peer_id.abs());
            PathBuf::from(settings.download_dir).join(fname)
        };
        export_scanned_media(&items, peer_id, &format, &path)
    }

    pub async fn tg_forward_messages(
        &self,
        req: TelegramForwardRequest,
    ) -> Result<TelegramForwardResult, String> {
        let settings = self.get_settings();
        self.tg_engine.forward_messages(&settings, &req).await
    }

    /// 列出所有 SQLite 持久化的断点转发任务（按更新时间倒序）
    pub fn tg_list_forward_jobs(&self) -> Vec<TelegramForwardJob> {
        let mut list: Vec<TelegramForwardJob> = self
            .tg_forward_jobs
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect();
        list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        list
    }

    /// 创建并启动一个支持 SQLite 断点续传与规则路由的 Telegram 转发任务
    pub fn tg_create_forward_job(
        self: &Arc<Self>,
        req: TelegramCreateForwardJobRequest,
    ) -> Result<TelegramForwardJob, String> {
        if req.message_ids.is_empty() {
            return Err("请至少勾选一条要转发的消息".to_string());
        }
        if req.target_peer.trim().is_empty() {
            return Err("请选择目标对话或填写目标 @username / 频道 ID".to_string());
        }
        let mut msg_ids = req.message_ids;
        msg_ids.sort_unstable();
        msg_ids.dedup();

        let settings = self.get_settings();
        let now = chrono::Utc::now().timestamp();
        let job_id = uuid::Uuid::new_v4().to_string();
        let job = TelegramForwardJob {
            id: job_id.clone(),
            source_peer_id: req.source_peer_id,
            source_title: if req.source_title.trim().is_empty() {
                format!("对话 {}", req.source_peer_id)
            } else {
                req.source_title
            },
            target_peer: req.target_peer.trim().to_string(),
            target_title: if req.target_title.trim().is_empty() {
                req.target_peer.trim().to_string()
            } else {
                req.target_title
            },
            mode: req.mode,
            drop_author: req.drop_author,
            drop_caption: req.drop_caption,
            use_route_rules: req.use_route_rules,
            route_rules: if req.use_route_rules {
                settings.tg_route_rules.clone()
            } else {
                Vec::new()
            },
            message_ids: msg_ids,
            completed_ids: Vec::new(),
            skipped_ids: Vec::new(),
            failed_ids: Vec::new(),
            direct_count: 0,
            reuploaded_count: 0,
            routed_count: 0,
            status: "queued".to_string(),
            last_error: None,
            errors: Vec::new(),
            created_at: now,
            updated_at: now,
        };

        self.db.upsert_tg_forward_job(&job)?;
        self.tg_forward_jobs
            .lock()
            .unwrap()
            .insert(job_id.clone(), job.clone());
        self.spawn_tg_forward_job(job_id);
        Ok(job)
    }

    pub fn tg_pause_forward_job(&self, job_id: &str) -> Result<(), String> {
        if let Some(tok) = self.tg_forward_cancellations.lock().unwrap().remove(job_id) {
            tok.cancel();
        }
        let mut guard = self.tg_forward_jobs.lock().unwrap();
        if let Some(j) = guard.get_mut(job_id) {
            if j.status != "completed" {
                j.status = "paused".to_string();
                j.updated_at = chrono::Utc::now().timestamp();
                let _ = self.db.upsert_tg_forward_job(j);
            }
        }
        Ok(())
    }

    pub fn tg_resume_forward_job(self: &Arc<Self>, job_id: &str) -> Result<(), String> {
        {
            let guard = self.tg_forward_jobs.lock().unwrap();
            let Some(job) = guard.get(job_id) else {
                return Err("转发任务不存在".to_string());
            };
            if job.status == "completed" {
                return Ok(());
            }
        }
        self.spawn_tg_forward_job(job_id.to_string());
        Ok(())
    }

    pub fn tg_delete_forward_job(&self, job_id: &str) -> Result<(), String> {
        if let Some(tok) = self.tg_forward_cancellations.lock().unwrap().remove(job_id) {
            tok.cancel();
        }
        self.tg_forward_jobs.lock().unwrap().remove(job_id);
        self.db.delete_tg_forward_job(job_id)?;
        Ok(())
    }

    fn spawn_tg_forward_job(self: &Arc<Self>, job_id: String) {
        let cancel = CancellationToken::new();
        {
            let mut map = self.tg_forward_cancellations.lock().unwrap();
            if let Some(old) = map.insert(job_id.clone(), cancel.clone()) {
                old.cancel();
            }
        }
        let engine = self.tg_engine.clone();
        let settings = self.get_settings();
        let jobs = self.tg_forward_jobs.clone();
        let cancels = self.tg_forward_cancellations.clone();
        let jid = job_id.clone();

        tokio::spawn(async move {
            engine.run_forward_job(jid.clone(), settings, jobs, cancel).await;
            cancels.lock().unwrap().remove(&jid);
        });
    }

    /// 列出所有 Telegram 大文件并发上传任务（按更新时间倒序）
    pub fn tg_list_upload_jobs(&self) -> Vec<TelegramUploadJob> {
        let mut list: Vec<TelegramUploadJob> = self
            .tg_upload_jobs
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect();
        list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        list
    }

    /// 批量创建本地大文件并发上传至 Telegram 频道 / 收藏夹任务
    pub fn tg_create_upload_jobs(
        self: &Arc<Self>,
        req: TelegramUploadRequest,
    ) -> Result<Vec<TelegramUploadJob>, String> {
        if req.file_paths.is_empty() {
            return Err("请至少选择一个本地文件".to_string());
        }
        if req.target_peer.trim().is_empty() {
            return Err("请选择目标对话或输入 @username / 频道 ID".to_string());
        }

        let settings = self.get_settings();
        let threads = req.threads.unwrap_or(settings.tg_threads).clamp(1, 8);
        let mut created = Vec::new();

        for raw_path in req.file_paths {
            let trimmed = raw_path.trim();
            if trimmed.is_empty() {
                continue;
            }
            let p = PathBuf::from(trimmed);
            let meta = std::fs::metadata(&p)
                .map_err(|e| format!("无法读取文件 {trimmed}: {e}"))?;
            if !meta.is_file() {
                return Err(format!("路径不是普通文件: {trimmed}"));
            }
            let filename = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "upload.bin".to_string());

            let now = chrono::Utc::now().timestamp();
            let job_id = uuid::Uuid::new_v4().to_string();
            let job = TelegramUploadJob {
                id: job_id.clone(),
                file_path: trimmed.to_string(),
                filename,
                file_size: meta.len(),
                uploaded_bytes: 0,
                upload_speed: 0,
                target_peer: req.target_peer.trim().to_string(),
                target_title: if req.target_title.trim().is_empty() {
                    req.target_peer.trim().to_string()
                } else {
                    req.target_title.clone()
                },
                caption: req.caption.clone(),
                as_photo: req.as_photo,
                threads,
                status: "queued".to_string(),
                error_message: None,
                created_at: now,
                updated_at: now,
            };

            self.db.upsert_tg_upload_job(&job)?;
            self.tg_upload_jobs
                .lock()
                .unwrap()
                .insert(job_id.clone(), job.clone());
            self.spawn_tg_upload_job(job_id);
            created.push(job);
        }

        if created.is_empty() {
            return Err("未选中任何有效文件".to_string());
        }

        Ok(created)
    }

    pub fn tg_pause_upload_job(&self, job_id: &str) -> Result<(), String> {
        if let Some(tok) = self.tg_upload_cancellations.lock().unwrap().remove(job_id) {
            tok.cancel();
        }
        let mut guard = self.tg_upload_jobs.lock().unwrap();
        if let Some(j) = guard.get_mut(job_id) {
            if j.status != "completed" {
                j.status = "paused".to_string();
                j.upload_speed = 0;
                j.updated_at = chrono::Utc::now().timestamp();
                let _ = self.db.upsert_tg_upload_job(j);
            }
        }
        Ok(())
    }

    pub fn tg_resume_upload_job(self: &Arc<Self>, job_id: &str) -> Result<(), String> {
        {
            let guard = self.tg_upload_jobs.lock().unwrap();
            let Some(job) = guard.get(job_id) else {
                return Err("上传任务不存在".to_string());
            };
            if job.status == "completed" {
                return Ok(());
            }
        }
        self.spawn_tg_upload_job(job_id.to_string());
        Ok(())
    }

    pub fn tg_delete_upload_job(&self, job_id: &str) -> Result<(), String> {
        if let Some(tok) = self.tg_upload_cancellations.lock().unwrap().remove(job_id) {
            tok.cancel();
        }
        self.tg_upload_jobs.lock().unwrap().remove(job_id);
        self.db.delete_tg_upload_job(job_id)?;
        Ok(())
    }

    fn spawn_tg_upload_job(self: &Arc<Self>, job_id: String) {
        let cancel = CancellationToken::new();
        {
            let mut map = self.tg_upload_cancellations.lock().unwrap();
            if let Some(old) = map.insert(job_id.clone(), cancel.clone()) {
                old.cancel();
            }
        }
        let engine = self.tg_engine.clone();
        let settings = self.get_settings();
        let jobs = self.tg_upload_jobs.clone();
        let cancels = self.tg_upload_cancellations.clone();
        let jid = job_id.clone();

        tokio::spawn(async move {
            engine.run_upload_job(jid.clone(), settings, jobs, cancel).await;
            cancels.lock().unwrap().remove(&jid);
        });
    }

    pub async fn pause_task(&self, task_id: &str) -> Result<(), String> {
        let kind = {
            let guard = self.tasks.lock().unwrap();
            guard
                .get(task_id)
                .map(|t| t.kind.clone())
                .ok_or_else(|| "任务不存在".to_string())?
        };

        match kind {
            TaskKind::Http | TaskKind::Media | TaskKind::Telegram => {
                if let Some(tok) = self.cancellations.lock().unwrap().remove(task_id) {
                    tok.cancel();
                }
                let updated = {
                    let mut guard = self.tasks.lock().unwrap();
                    if let Some(t) = guard.get_mut(task_id) {
                        if t.status != TaskStatus::Completed {
                            t.status = TaskStatus::Paused;
                            t.download_speed = 0;
                            t.active_threads = 0;
                            t.eta_seconds = None;
                        }
                        Some(t.clone())
                    } else {
                        None
                    }
                };
                if let Some(t) = updated {
                    let _ = self.db.upsert_task(&t);
                }
            }
            TaskKind::Magnet | TaskKind::Torrent => {
                self.bt_engine.pause_task(task_id).await?;
                let updated = {
                    let mut guard = self.tasks.lock().unwrap();
                    if let Some(t) = guard.get_mut(task_id) {
                        t.status = TaskStatus::Paused;
                        t.download_speed = 0;
                        t.upload_speed = 0;
                        Some(t.clone())
                    } else {
                        None
                    }
                };
                if let Some(t) = updated {
                    let _ = self.db.upsert_task(&t);
                }
            }
        }
        Ok(())
    }

    pub async fn resume_task(self: &Arc<Self>, task_id: &str) -> Result<(), String> {
        let task = {
            let guard = self.tasks.lock().unwrap();
            guard
                .get(task_id)
                .cloned()
                .ok_or_else(|| "任务不存在".to_string())?
        };

        if task.status == TaskStatus::Completed {
            return Ok(());
        }

        match task.kind {
            TaskKind::Http => {
                self.spawn_http_runner(task_id.to_string());
            }
            TaskKind::Media => {
                self.spawn_media_runner(task_id.to_string());
            }
            TaskKind::Telegram => {
                self.spawn_tg_runner(task_id.to_string());
            }
            TaskKind::Magnet | TaskKind::Torrent => {
                self.bt_engine.resume_task(task_id).await?;
                let mut guard = self.tasks.lock().unwrap();
                if let Some(t) = guard.get_mut(task_id) {
                    t.status = TaskStatus::Downloading;
                }
            }
        }
        Ok(())
    }

    /// 刷新已过期 HTTP/Media 任务的下载 URL 与请求头（Cookie/Referer）并自动续传
    pub async fn refresh_task_link(
        self: &Arc<Self>,
        task_id: &str,
        new_url: String,
        new_headers: HashMap<String, String>,
    ) -> Result<(), String> {
        let (updated, kind) = {
            let mut guard = self.tasks.lock().unwrap();
            let Some(t) = guard.get_mut(task_id) else {
                return Err("任务不存在".to_string());
            };
            t.url = new_url.clone();
            for (k, v) in new_headers {
                if t.kind == TaskKind::Media && k.eq_ignore_ascii_case("cookie") {
                    if let Some(ns) =
                        crate::core::media_engine::raw_cookie_header_to_netscape(&new_url, &v)
                    {
                        self.media_cookies
                            .lock()
                            .unwrap()
                            .insert(task_id.to_string(), ns);
                    }
                } else {
                    t.headers.insert(k, v);
                }
            }
            t.status = TaskStatus::Queued;
            t.error_message = None;
            t.updated_at = chrono::Utc::now().timestamp();
            (t.clone(), t.kind.clone())
        };
        self.db.upsert_task(&updated)?;
        match kind {
            TaskKind::Media => self.spawn_media_runner(task_id.to_string()),
            TaskKind::Telegram => self.spawn_tg_runner(task_id.to_string()),
            _ => self.spawn_http_runner(task_id.to_string()),
        }
        Ok(())
    }

    pub async fn delete_task(&self, task_id: &str, delete_files: bool) -> Result<(), String> {
        if let Some(tok) = self.cancellations.lock().unwrap().remove(task_id) {
            tok.cancel();
        }
        self.media_cookies.lock().unwrap().remove(task_id);
        let removed = self.tasks.lock().unwrap().remove(task_id);
        if let Some(task) = removed {
            match task.kind {
                TaskKind::Http | TaskKind::Telegram => {
                    if delete_files {
                        let _ = std::fs::remove_file(&task.save_path);
                    }
                }
                TaskKind::Media => {
                    if delete_files && task.save_path != task.save_dir {
                        let _ = std::fs::remove_file(&task.save_path);
                    }
                }
                TaskKind::Magnet | TaskKind::Torrent => {
                    let _ = self.bt_engine.remove_task(task_id, delete_files).await;
                }
            }
        }
        self.db.delete_task(task_id)?;
        Ok(())
    }

    /// 打开指定下载任务的文件所在文件夹（文件存在时自动在资源管理器/Finder 中定位选中）
    pub fn open_task_folder(&self, task_id: &str) -> Result<(), String> {
        let (save_path, save_dir) = {
            let guard = self.tasks.lock().unwrap();
            let Some(task) = guard.get(task_id) else {
                return Err("任务不存在".to_string());
            };
            (task.save_path.clone(), task.save_dir.clone())
        };
        crate::bridge::installer::reveal_in_file_manager(&save_path, &save_dir)
    }

    /// 解析已完成下载任务对应的可打开本地路径（仅允许打开已完成任务）
    pub fn resolve_openable_task_path(&self, task_id: &str) -> Result<PathBuf, String> {
        let task = {
            let guard = self.tasks.lock().unwrap();
            let Some(task) = guard.get(task_id) else {
                return Err("任务不存在".to_string());
            };
            task.clone()
        };
        resolve_completed_task_open_path(&task)
    }

    pub fn get_settings(&self) -> AppSettings {
        self.settings.lock().unwrap().clone()
    }

    pub fn get_settings_synced(&self) -> AppSettings {
        let os_enabled = crate::bridge::autostart::is_autostart_enabled();
        let mut guard = self.settings.lock().unwrap();
        guard.auto_start = os_enabled;
        guard.clone()
    }

    pub fn update_settings(&self, mut new_settings: AppSettings) -> Result<AppSettings, String> {
        let mode = new_settings.proxy_mode.trim().to_ascii_lowercase();
        new_settings.proxy_mode = match mode.as_str() {
            "custom" => "custom".to_string(),
            "direct" | "off" | "none" => "direct".to_string(),
            _ => "system".to_string(),
        };
        new_settings.proxy_url = new_settings.proxy_url.trim().to_string();
        new_settings.proxy_username = new_settings.proxy_username.trim().to_string();
        new_settings.media_proxy_url = new_settings.media_proxy_url.trim().to_string();

        if !new_settings.media_proxy_url.is_empty() {
            // 仅校验格式（保留原值以便展示或重新编辑，运行时由 normalize_proxy_url 补全协议）
            crate::core::proxy::normalize_proxy_url(&new_settings.media_proxy_url, None, None)
                .map_err(|e| format!("在线视频专用代理地址无效：{e}"))?;
        }

        // 先校验并应用全局代理，避免非法自定义代理地址落盘
        self.http_engine.reconfigure_proxy(&new_settings)?;

        let prev_auto_start = self.settings.lock().unwrap().auto_start;
        if new_settings.auto_start != prev_auto_start {
            crate::bridge::autostart::set_autostart_enabled(new_settings.auto_start)?;
        }
        self.bt_engine.reconfigure_proxy(&new_settings);
        self.buffer_pool
            .reconfigure(new_settings.buffer_pool_mb, new_settings.block_size_mb);
        self.rate_limiter.update_limits_kbps(
            new_settings.max_download_speed_kbps,
            new_settings.max_upload_speed_kbps,
        );
        self.db.save_settings(&new_settings)?;
        *self.settings.lock().unwrap() = new_settings.clone();
        Ok(new_settings)
    }

    fn spawn_http_runner(self: &Arc<Self>, task_id: String) {
        let cancel = CancellationToken::new();
        {
            let mut map = self.cancellations.lock().unwrap();
            if let Some(old) = map.insert(task_id.clone(), cancel.clone()) {
                old.cancel();
            }
        }

        let engine = self.http_engine.clone();
        let tasks = self.tasks.clone();
        let cancellations = self.cancellations.clone();
        let tid = task_id.clone();

        tokio::spawn(async move {
            engine.run_task(tid.clone(), tasks, cancel).await;
            cancellations.lock().unwrap().remove(&tid);
        });
    }

    fn spawn_media_runner(self: &Arc<Self>, task_id: String) {
        let cancel = CancellationToken::new();
        {
            let mut map = self.cancellations.lock().unwrap();
            if let Some(old) = map.insert(task_id.clone(), cancel.clone()) {
                old.cancel();
            }
        }

        let engine = self.media_engine.clone();
        let tasks = self.tasks.clone();
        let cancellations = self.cancellations.clone();
        let cookies = self.media_cookies.lock().unwrap().get(&task_id).cloned();
        let net_opts = self.build_media_net_opts();
        let max_speed = self.settings.lock().unwrap().max_download_speed_kbps;
        let tid = task_id.clone();

        tokio::spawn(async move {
            engine
                .run_task(tid.clone(), tasks, cookies, net_opts, max_speed, cancel)
                .await;
            cancellations.lock().unwrap().remove(&tid);
        });
    }

    fn spawn_tg_runner(self: &Arc<Self>, task_id: String) {
        let cancel = CancellationToken::new();
        {
            let mut map = self.cancellations.lock().unwrap();
            if let Some(old) = map.insert(task_id.clone(), cancel.clone()) {
                old.cancel();
            }
        }

        let engine = self.tg_engine.clone();
        let settings = self.get_settings();
        let tasks = self.tasks.clone();
        let cancellations = self.cancellations.clone();
        let tid = task_id.clone();

        tokio::spawn(async move {
            engine.run_task(tid.clone(), settings, tasks, cancel).await;
            cancellations.lock().unwrap().remove(&tid);
        });
    }

    /// 处理来自浏览器扩展（Native Messaging）或 CLI 单实例唤醒的统一消息入口
    pub async fn handle_ipc_message(self: &Arc<Self>, msg: NativeMessage) -> NativeResponse {
        match msg.msg_type.as_str() {
            "PING" => NativeResponse {
                ok: true,
                resp_type: "PONG".to_string(),
                message: Some("TurboLane 桌面端运行中".to_string()),
                data: Some(serde_json::json!({
                    "appRunning": true,
                    "version": env!("CARGO_PKG_VERSION"),
                    "settings": self.get_settings(),
                })),
            },
            "GET_SETTINGS" => NativeResponse {
                ok: true,
                resp_type: "SETTINGS".to_string(),
                message: None,
                data: serde_json::to_value(self.get_settings()).ok(),
            },
            "ADD_TASK" => {
                let parsed: Result<NativeTaskPayload, _> = serde_json::from_value(msg.payload);
                match parsed {
                    Ok(p) => self.ingest_native_payload(p).await,
                    Err(e) => NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some(format!("无效任务载荷: {e}")),
                        data: None,
                    },
                }
            }
            "ADD_BATCH" => {
                let items: Vec<NativeTaskPayload> = msg
                    .payload
                    .get("items")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let mut added_ids = Vec::new();
                for item in items {
                    let r = self.ingest_native_payload(item).await;
                    if r.ok {
                        if let Some(id) = r.data.and_then(|d| d.get("taskId").cloned()) {
                            added_ids.push(id);
                        }
                    }
                }
                NativeResponse {
                    ok: true,
                    resp_type: "BATCH_ADDED".to_string(),
                    message: Some(format!("已批量入队 {} 个任务", added_ids.len())),
                    data: Some(serde_json::json!({ "taskIds": added_ids })),
                }
            }
            "REFRESH_LINK" => {
                let parsed: Result<NativeTaskPayload, _> = serde_json::from_value(msg.payload);
                match parsed {
                    Ok(p) => {
                        if let (Some(tid), Some(url)) = (p.task_id, p.url) {
                            match self.refresh_task_link(&tid, url, p.headers).await {
                                Ok(()) => NativeResponse {
                                    ok: true,
                                    resp_type: "REFRESHED".to_string(),
                                    message: Some("链接已刷新并继续下载".to_string()),
                                    data: None,
                                },
                                Err(e) => NativeResponse {
                                    ok: false,
                                    resp_type: "ERROR".to_string(),
                                    message: Some(e),
                                    data: None,
                                },
                            }
                        } else {
                            NativeResponse {
                                ok: false,
                                resp_type: "ERROR".to_string(),
                                message: Some("缺少 taskId 或 url".to_string()),
                                data: None,
                            }
                        }
                    }
                    Err(e) => NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some(e.to_string()),
                        data: None,
                    },
                }
            }
            "PROBE_MEDIA" => {
                let parsed: Result<NativeTaskPayload, _> = serde_json::from_value(msg.payload);
                match parsed {
                    Ok(p) => {
                        let Some(url) = p.url else {
                            return NativeResponse {
                                ok: false,
                                resp_type: "ERROR".to_string(),
                                message: Some("缺少待解析的视频链接".to_string()),
                                data: None,
                            };
                        };
                        match self.probe_media_url(url, p.headers, p.cookies_txt).await {
                            Ok(probe) => NativeResponse {
                                ok: true,
                                resp_type: "MEDIA_PROBED".to_string(),
                                message: Some(format!("解析成功: {}", probe.title)),
                                data: serde_json::to_value(probe).ok(),
                            },
                            Err(e) => NativeResponse {
                                ok: false,
                                resp_type: "ERROR".to_string(),
                                message: Some(e),
                                data: None,
                            },
                        }
                    }
                    Err(e) => NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some(e.to_string()),
                        data: None,
                    },
                }
            }
            other => NativeResponse {
                ok: false,
                resp_type: "ERROR".to_string(),
                message: Some(format!("未知消息类型: {other}")),
                data: None,
            },
        }
    }

    async fn ingest_native_payload(self: &Arc<Self>, p: NativeTaskPayload) -> NativeResponse {
        match p.kind.as_str() {
            "http" => {
                let Some(url) = p.url else {
                    return NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some("HTTP 任务缺少 url".to_string()),
                        data: None,
                    };
                };
                match self
                    .add_http_task(url, p.filename, None, None, p.headers)
                    .await
                {
                    Ok(task) => NativeResponse {
                        ok: true,
                        resp_type: "TASK_ADDED".to_string(),
                        message: Some(format!("已创建 HTTP 任务: {}", task.name)),
                        data: Some(serde_json::json!({ "taskId": task.id })),
                    },
                    Err(e) => NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some(e),
                        data: None,
                    },
                }
            }
            "media" => {
                let Some(url) = p.url else {
                    return NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some("在线音视频任务缺少 url".to_string()),
                        data: None,
                    };
                };
                match self
                    .add_media_task(
                        url,
                        p.filename,
                        None,
                        p.media_site,
                        p.format_selector,
                        p.audio_only.unwrap_or(false),
                        p.select_format.unwrap_or(false),
                        p.headers,
                        p.cookies_txt,
                    )
                    .await
                {
                    Ok(task) => NativeResponse {
                        ok: true,
                        resp_type: "TASK_ADDED".to_string(),
                        message: Some(format!("已创建音视频任务: {}", task.name)),
                        data: Some(serde_json::json!({ "taskId": task.id })),
                    },
                    Err(e) => NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some(e),
                        data: None,
                    },
                }
            }
            "magnet" => {
                let Some(url) = p.url else {
                    return NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some("磁力任务缺少 url".to_string()),
                        data: None,
                    };
                };
                // 预先校验合法性
                if normalize_info_hash(&url).is_none() {
                    return NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some("无效的磁力链接或 InfoHash".to_string()),
                        data: None,
                    };
                }
                match self.add_magnet_task(url, None, false).await {
                    Ok(task) => NativeResponse {
                        ok: true,
                        resp_type: "TASK_ADDED".to_string(),
                        message: Some(format!("已创建磁力任务: {}", task.name)),
                        data: Some(serde_json::json!({ "taskId": task.id })),
                    },
                    Err(e) => NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some(e),
                        data: None,
                    },
                }
            }
            "torrent_base64" => {
                let Some(b64) = p.torrent_base64 else {
                    return NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some("缺少 torrentBase64 数据".to_string()),
                        data: None,
                    };
                };
                let bytes = match base64::engine::general_purpose::STANDARD.decode(b64.trim()) {
                    Ok(b) => b,
                    Err(e) => {
                        return NativeResponse {
                            ok: false,
                            resp_type: "ERROR".to_string(),
                            message: Some(format!("Base64 解码失败: {e}")),
                            data: None,
                        }
                    }
                };
                match self
                    .add_torrent_bytes_task(bytes, p.filename, None, false)
                    .await
                {
                    Ok(task) => NativeResponse {
                        ok: true,
                        resp_type: "TASK_ADDED".to_string(),
                        message: Some(format!("已导入种子任务: {}", task.name)),
                        data: Some(serde_json::json!({ "taskId": task.id })),
                    },
                    Err(e) => NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some(e),
                        data: None,
                    },
                }
            }
            "telegram" => {
                let Some(url) = p.url else {
                    return NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some("Telegram 任务缺少链接".to_string()),
                        data: None,
                    };
                };
                match self.add_telegram_tasks(url, None, None, true).await {
                    Ok(list) => NativeResponse {
                        ok: true,
                        resp_type: "TASK_ADDED".to_string(),
                        message: Some(format!("已创建 {} 个 Telegram 下载任务", list.len())),
                        data: Some(serde_json::json!({
                            "taskIds": list.iter().map(|t| t.id.clone()).collect::<Vec<_>>()
                        })),
                    },
                    Err(e) => NativeResponse {
                        ok: false,
                        resp_type: "ERROR".to_string(),
                        message: Some(e),
                        data: None,
                    },
                }
            }
            other => NativeResponse {
                ok: false,
                resp_type: "ERROR".to_string(),
                message: Some(format!("不支持的任务类型: {other}")),
                data: None,
            },
        }
    }
}

fn resolve_completed_task_open_path(task: &DownloadTask) -> Result<PathBuf, String> {
    if task.status != TaskStatus::Completed {
        return Err("任务尚未下载完成，无法打开文件".to_string());
    }

    let save_path_trimmed = task.save_path.trim();
    let save_dir_trimmed = task.save_dir.trim();
    let save_path = PathBuf::from(save_path_trimmed);
    let save_dir = PathBuf::from(save_dir_trimmed);

    // 1. 优先打开已落盘的精确文件路径（覆盖 HTTP / Telegram / Media 等单文件任务）
    if !save_path_trimmed.is_empty() && save_path.is_file() {
        return Ok(save_path);
    }

    // 2. BT / 磁力任务：单文件直接打开该文件，多文件则打开任务目录（回退至保存目录）
    if matches!(task.kind, TaskKind::Magnet | TaskKind::Torrent) {
        if !save_dir_trimmed.is_empty() {
            let selected_files: Vec<_> = task.files.iter().filter(|f| f.selected).collect();
            let target_files = if selected_files.is_empty() {
                task.files.iter().collect::<Vec<_>>()
            } else {
                selected_files
            };

            if target_files.len() == 1 {
                let rel = target_files[0].path.trim();
                if !rel.is_empty() {
                    let direct = save_dir.join(rel);
                    if direct.is_file() {
                        return Ok(direct);
                    }
                    let task_name = task.name.trim();
                    if !task_name.is_empty() {
                        let nested = save_dir.join(task_name).join(rel);
                        if nested.is_file() {
                            return Ok(nested);
                        }
                    }
                }
                return Err("目标文件不存在，可能已被移动或删除".to_string());
            }

            if target_files.len() > 1 {
                let task_name = task.name.trim();
                if !task_name.is_empty() {
                    let torrent_dir = save_dir.join(task_name);
                    if torrent_dir.is_dir() {
                        return Ok(torrent_dir);
                    }
                }
                let first_seg = target_files[0].path.split('/').next().unwrap_or("").trim();
                if !first_seg.is_empty()
                    && target_files
                        .iter()
                        .all(|f| f.path.split('/').next().map(str::trim) == Some(first_seg))
                {
                    let shared_dir = save_dir.join(first_seg);
                    if shared_dir.is_dir() {
                        return Ok(shared_dir);
                    }
                }
            }
        }
        if !save_path_trimmed.is_empty() && save_path.is_dir() {
            return Ok(save_path);
        }
        if !save_dir_trimmed.is_empty() && save_dir.is_dir() {
            return Ok(save_dir);
        }
    }

    // 3. 在线音视频任务若未回写精确 save_path（仍等于 save_dir），尝试按文件名或目录打开
    if task.kind == TaskKind::Media && !save_dir_trimmed.is_empty() {
        let task_name = task.name.trim();
        if !task_name.is_empty() {
            let candidate = save_dir.join(task_name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        if save_path_trimmed == save_dir_trimmed && save_dir.is_dir() {
            return Ok(save_dir);
        }
    }

    Err("目标文件不存在，可能已被移动或删除".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::native_host;
    use crate::core::TaskFileEntry;

    fn make_test_task(
        kind: TaskKind,
        status: TaskStatus,
        name: &str,
        save_dir: &str,
        save_path: &str,
    ) -> DownloadTask {
        DownloadTask {
            id: "task-1".to_string(),
            kind,
            name: name.to_string(),
            url: "https://example.com/file.bin".to_string(),
            save_dir: save_dir.to_string(),
            save_path: save_path.to_string(),
            total_size: 1024,
            downloaded_size: 1024,
            uploaded_size: 0,
            download_speed: 0,
            upload_speed: 0,
            disk_write_speed: 0,
            eta_seconds: Some(0),
            status,
            error_message: None,
            threads: 4,
            active_threads: 0,
            supports_range: true,
            etag: None,
            last_modified: None,
            headers: HashMap::new(),
            segments: Vec::new(),
            chunk_map: vec![ChunkCellState::Flushed; 100],
            speed_history: Vec::new(),
            buffered_bytes: 0,
            info_hash: None,
            is_private: false,
            sequential: false,
            peers: 0,
            seeds: 0,
            files: Vec::new(),
            trackers: Vec::new(),
            media_site: None,
            media_format: None,
            media_audio_only: false,
            media_thumbnail: None,
            media_duration: None,
            media_formats: Vec::new(),
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn test_app_state_and_ipc_initialize_on_sync_thread() {
        // 模拟 Tauri v2 setup() 在主线程（非 Tokio 上下文）执行初始化，验证不会因缺少 Tokio reactor 而 panic 秒退
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::initialize(dir.path().to_path_buf()).unwrap();
        assert!(state.list_tasks().is_empty());

        let ipc_state = state.clone();
        let started = native_host::spawn_ipc_server(move |msg| {
            let st = ipc_state.clone();
            async move { st.handle_ipc_message(msg).await }
        });
        assert!(started);
    }

    #[test]
    fn test_resolve_completed_task_open_path_http_and_incomplete() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ZCode-4.2.1-win-x64.exe");
        std::fs::write(&file, b"binary").unwrap();

        let dir_str = dir.path().to_string_lossy().to_string();
        let file_str = file.to_string_lossy().to_string();

        let incomplete = make_test_task(
            TaskKind::Http,
            TaskStatus::Downloading,
            "ZCode-4.2.1-win-x64.exe",
            &dir_str,
            &file_str,
        );
        assert!(resolve_completed_task_open_path(&incomplete).is_err());

        let completed = make_test_task(
            TaskKind::Http,
            TaskStatus::Completed,
            "ZCode-4.2.1-win-x64.exe",
            &dir_str,
            &file_str,
        );
        assert_eq!(resolve_completed_task_open_path(&completed).unwrap(), file);

        std::fs::remove_file(&file).unwrap();
        assert!(resolve_completed_task_open_path(&completed).is_err());
    }

    #[test]
    fn test_resolve_completed_task_open_path_bt_single_and_multi_file() {
        let dir = tempfile::tempdir().unwrap();
        let dir_str = dir.path().to_string_lossy().to_string();

        // 单文件 BT 任务直接定位到该文件
        let single_file = dir.path().join("movie.mkv");
        std::fs::write(&single_file, b"video").unwrap();
        let mut single_bt = make_test_task(
            TaskKind::Magnet,
            TaskStatus::Completed,
            "movie.mkv",
            &dir_str,
            &dir_str,
        );
        single_bt.files = vec![TaskFileEntry {
            index: 0,
            path: "movie.mkv".to_string(),
            size: 5,
            downloaded: 5,
            selected: true,
        }];
        assert_eq!(
            resolve_completed_task_open_path(&single_bt).unwrap(),
            single_file
        );

        // 多文件 BT 任务打开对应任务文件夹
        let pack_dir = dir.path().join("pack");
        std::fs::create_dir_all(&pack_dir).unwrap();
        std::fs::write(pack_dir.join("a.mkv"), b"a").unwrap();
        std::fs::write(pack_dir.join("b.srt"), b"b").unwrap();
        let mut multi_bt = make_test_task(
            TaskKind::Torrent,
            TaskStatus::Completed,
            "pack",
            &dir_str,
            &dir_str,
        );
        multi_bt.files = vec![
            TaskFileEntry {
                index: 0,
                path: "pack/a.mkv".to_string(),
                size: 1,
                downloaded: 1,
                selected: true,
            },
            TaskFileEntry {
                index: 1,
                path: "pack/b.srt".to_string(),
                size: 1,
                downloaded: 1,
                selected: true,
            },
        ];
        assert_eq!(
            resolve_completed_task_open_path(&multi_bt).unwrap(),
            pack_dir
        );
    }
}

