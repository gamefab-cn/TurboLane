use crate::bridge::native_host::{NativeMessage, NativeResponse, NativeTaskPayload};
use crate::core::bt_engine::{detect_private_torrent, parse_magnet_hints, BtEngine};
use crate::core::buffer_pool::BufferPool;
use crate::core::disk_io::{unique_path_if_needed, DiskIoEngine};
use crate::core::http_engine::HttpEngine;
use crate::core::rate_limiter::RateLimiter;
use crate::core::{
    normalize_info_hash, resolve_safe_path, sanitize_filename, AppSettings, ChunkCellState,
    DownloadTask, GlobalTelemetry, TaskKind, TaskStatus,
};
use crate::db::Database;
use base64::Engine as _;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::time::Duration;
use tokio_util::sync::CancellationToken;

/// 全局应用核心状态（持有任务表、缓冲池、限速器、HTTP/BT 引擎与 SQLite）
pub struct AppState {
    pub db: Database,
    pub disk_io: DiskIoEngine,
    pub buffer_pool: BufferPool,
    pub rate_limiter: RateLimiter,
    pub http_engine: Arc<HttpEngine>,
    pub bt_engine: Arc<BtEngine>,
    pub tasks: Arc<Mutex<HashMap<String, DownloadTask>>>,
    pub cancellations: Arc<Mutex<HashMap<String, CancellationToken>>>,
    pub settings: Arc<Mutex<AppSettings>>,
    pub speed_sparkline: Arc<Mutex<Vec<u64>>>,
    pub native_host_running: Arc<AtomicBool>,
}

impl AppState {
    pub fn initialize(data_dir: PathBuf) -> Result<Arc<Self>, String> {
        let db = Database::open(&data_dir.join("turbolane.db"))?;
        let settings = db.load_settings();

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
        let bt_engine = Arc::new(BtEngine::new(PathBuf::from(&settings.download_dir), db.clone()));

        let loaded = db.load_all_tasks().unwrap_or_default();
        let mut map = HashMap::new();
        for t in loaded {
            map.insert(t.id.clone(), t);
        }

        let state = Arc::new(Self {
            db,
            disk_io,
            buffer_pool,
            rate_limiter,
            http_engine,
            bt_engine,
            tasks: Arc::new(Mutex::new(map)),
            cancellations: Arc::new(Mutex::new(HashMap::new())),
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
            let d = guard.values().map(|t| t.download_speed).sum();
            let u = guard.values().map(|t| t.upload_speed).sum();
            (d, u)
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

    pub async fn pause_task(&self, task_id: &str) -> Result<(), String> {
        let kind = {
            let guard = self.tasks.lock().unwrap();
            guard
                .get(task_id)
                .map(|t| t.kind.clone())
                .ok_or_else(|| "任务不存在".to_string())?
        };

        match kind {
            TaskKind::Http => {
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

    /// 刷新已过期 HTTP 任务的下载 URL 与请求头（Cookie/Referer）并自动续传
    pub async fn refresh_task_link(
        self: &Arc<Self>,
        task_id: &str,
        new_url: String,
        new_headers: HashMap<String, String>,
    ) -> Result<(), String> {
        let updated = {
            let mut guard = self.tasks.lock().unwrap();
            let Some(t) = guard.get_mut(task_id) else {
                return Err("任务不存在".to_string());
            };
            t.url = new_url;
            for (k, v) in new_headers {
                t.headers.insert(k, v);
            }
            t.status = TaskStatus::Queued;
            t.error_message = None;
            t.updated_at = chrono::Utc::now().timestamp();
            t.clone()
        };
        self.db.upsert_task(&updated)?;
        self.spawn_http_runner(task_id.to_string());
        Ok(())
    }

    pub async fn delete_task(&self, task_id: &str, delete_files: bool) -> Result<(), String> {
        if let Some(tok) = self.cancellations.lock().unwrap().remove(task_id) {
            tok.cancel();
        }
        let removed = self.tasks.lock().unwrap().remove(task_id);
        if let Some(task) = removed {
            match task.kind {
                TaskKind::Http => {
                    if delete_files {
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

    pub fn get_settings(&self) -> AppSettings {
        self.settings.lock().unwrap().clone()
    }

    pub fn update_settings(&self, new_settings: AppSettings) -> Result<AppSettings, String> {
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
            other => NativeResponse {
                ok: false,
                resp_type: "ERROR".to_string(),
                message: Some(format!("不支持的任务类型: {other}")),
                data: None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::native_host;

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
}

