use crate::core::buffer_pool::BufferPool;
use crate::core::disk_io::DiskIoEngine;
use crate::core::rate_limiter::RateLimiter;
use crate::core::{
    compute_chunk_map, sanitize_filename, DownloadTask, SegmentState, TaskStatus,
};
use crate::db::Database;
use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, IF_RANGE, RANGE, USER_AGENT};
use reqwest::{Client, StatusCode};
use std::collections::HashMap;
use std::fs::File;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// 触发动态工作窃取（Work-Stealing）的最小剩余分片阈值（1MB）
const WORK_STEAL_MIN_REMAINING: u64 = 1024 * 1024;
const DEFAULT_USER_AGENT: &str = "TurboLane/0.1 (Multi-Thread Downloader)";

#[derive(Debug, Clone)]
pub struct ProbeResult {
    pub total_size: Option<u64>,
    pub supports_range: bool,
    pub filename: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

/// 从 URL 或 Content-Disposition 推导安全文件名
fn extract_filename(url_str: &str, headers: &HeaderMap) -> String {
    if let Some(cd) = headers
        .get(reqwest::header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
    {
        // 支持 filename*=UTF-8''... 与 filename="..."
        for part in cd.split(';') {
            let trimmed = part.trim();
            if let Some(rest) = trimmed.strip_prefix("filename*=") {
                let decoded = rest
                    .trim_matches('"')
                    .split("''")
                    .nth(1)
                    .unwrap_or(rest)
                    .replace("%20", " ");
                if !decoded.is_empty() {
                    return sanitize_filename(&decoded);
                }
            } else if let Some(rest) = trimmed.strip_prefix("filename=") {
                let name = rest.trim_matches('"').trim();
                if !name.is_empty() {
                    return sanitize_filename(name);
                }
            }
        }
    }

    if let Ok(parsed) = url::Url::parse(url_str) {
        if let Some(mut segs) = parsed.path_segments() {
            if let Some(last) = segs.next_back() {
                if !last.is_empty() {
                    return sanitize_filename(last);
                }
            }
        }
    }

    sanitize_filename("download.bin")
}

fn build_header_map(custom: &HashMap<String, String>) -> HeaderMap {
    let mut map = HeaderMap::new();
    map.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_USER_AGENT));
    for (k, v) in custom {
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            map.insert(name, val);
        }
    }
    map
}

/// 探测 HTTP 资源元信息：先发 HEAD，失败或缺失 Content-Length 时回退 Range: bytes=0-0
pub async fn probe_http_resource(
    client: &Client,
    url: &str,
    headers: &HashMap<String, String>,
) -> Result<ProbeResult, String> {
    let hdrs = build_header_map(headers);

    // 1. 优先尝试 HEAD
    if let Ok(resp) = client.head(url).headers(hdrs.clone()).send().await {
        if resp.status().is_success() {
            let resp_headers = resp.headers().clone();
            let accept_ranges = resp_headers
                .get(reqwest::header::ACCEPT_RANGES)
                .and_then(|v| v.to_str().ok())
                .map(|v| v.to_ascii_lowercase().contains("bytes"))
                .unwrap_or(false);
            let total_size = resp_headers
                .get(reqwest::header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok());
            let etag = resp_headers
                .get(reqwest::header::ETAG)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let last_modified = resp_headers
                .get(reqwest::header::LAST_MODIFIED)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());

            if total_size.is_some() && accept_ranges {
                return Ok(ProbeResult {
                    total_size,
                    supports_range: true,
                    filename: extract_filename(url, &resp_headers),
                    etag,
                    last_modified,
                });
            }
        }
    }

    // 2. 回退 GET Range: bytes=0-0
    let resp = client
        .get(url)
        .headers(hdrs)
        .header(RANGE, "bytes=0-0")
        .send()
        .await
        .map_err(|e| format!("HTTP 探测连接失败: {e}"))?;

    let status = resp.status();
    if status == StatusCode::FORBIDDEN || status == StatusCode::GONE {
        return Err(format!("LINK_EXPIRED: HTTP {status}"));
    }
    if !status.is_success() && status != StatusCode::PARTIAL_CONTENT {
        return Err(format!("HTTP 探测返回异常状态码: {status}"));
    }

    let resp_headers = resp.headers().clone();
    let supports_range = status == StatusCode::PARTIAL_CONTENT
        || resp_headers
            .get(reqwest::header::ACCEPT_RANGES)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.to_ascii_lowercase().contains("bytes"))
            .unwrap_or(false);

    // 解析 Content-Range: bytes 0-0/123456
    let total_size = resp_headers
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|cr| cr.rsplit('/').next())
        .and_then(|s| s.parse::<u64>().ok())
        .or_else(|| {
            resp_headers
                .get(reqwest::header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
        });

    let etag = resp_headers
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let last_modified = resp_headers
        .get(reqwest::header::LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    Ok(ProbeResult {
        total_size,
        supports_range: supports_range && total_size.unwrap_or(0) > 0,
        filename: extract_filename(url, &resp_headers),
        etag,
        last_modified,
    })
}

/// 初始均分分片（按线程数切分 [0, total_size - 1]）
pub fn build_initial_segments(total_size: u64, threads: u32) -> Vec<SegmentState> {
    if total_size == 0 {
        return Vec::new();
    }
    let count = threads.clamp(1, 32) as u64;
    // 若文件小于 256KB 则无需多线程切分
    let actual_count = if total_size < 256 * 1024 {
        1
    } else {
        count.min((total_size / (256 * 1024)).max(1))
    };

    let base_chunk = total_size / actual_count;
    let mut segments = Vec::with_capacity(actual_count as usize);

    for i in 0..actual_count {
        let start = i * base_chunk;
        let end = if i == actual_count - 1 {
            total_size - 1
        } else {
            (i + 1) * base_chunk - 1
        };
        segments.push(SegmentState {
            id: i as u32,
            start,
            current: start,
            end,
            completed: false,
            speed_bps: 0,
        });
    }
    segments
}

/// 动态工作窃取（Work-Stealing）：
/// 查找剩余未下载字节数最大（且剩余字节 >= min_remaining）的活跃分片，将其对半拆分
pub fn try_steal_segment(segments: &mut Vec<SegmentState>, min_remaining: u64) -> Option<u32> {
    let mut best_idx: Option<usize> = None;
    let mut max_rem: u64 = 0;

    for (idx, seg) in segments.iter().enumerate() {
        if seg.completed || seg.current > seg.end {
            continue;
        }
        let rem = seg.end.saturating_sub(seg.current) + 1;
        if rem >= min_remaining && rem > max_rem {
            max_rem = rem;
            best_idx = Some(idx);
        }
    }

    let victim_idx = best_idx?;
    let new_id = segments.iter().map(|s| s.id).max().unwrap_or(0) + 1;

    let (new_start, old_end) = {
        let victim = &mut segments[victim_idx];
        let rem = victim.end.saturating_sub(victim.current);
        let mid = victim.current + rem / 2;
        if mid >= victim.end {
            return None;
        }
        let old_end = victim.end;
        victim.end = mid;
        (mid + 1, old_end)
    };

    segments.push(SegmentState {
        id: new_id,
        start: new_start,
        current: new_start,
        end: old_end,
        completed: false,
        speed_bps: 0,
    });

    Some(new_id)
}

struct ProxyClientState {
    settings: crate::core::AppSettings,
    resolved_proxy_url: Option<String>,
    client: Client,
}

fn build_http_engine_client(settings: &crate::core::AppSettings) -> Result<(Option<String>, Client), String> {
    let effective = crate::core::proxy::resolve_effective_proxy(settings)?;
    let resolved_url = effective.as_ref().map(|p| p.url.clone());
    let client = crate::core::proxy::build_reqwest_client_for_proxy(
        effective.as_ref(),
        DEFAULT_USER_AGENT,
        Duration::from_secs(20),
        None,
    )?;
    Ok((resolved_url, client))
}

/// HTTP 下载运行时上下文（供 State 持有与实时采样）
pub struct HttpEngine {
    proxy_state: Mutex<ProxyClientState>,
    buffer_pool: BufferPool,
    rate_limiter: RateLimiter,
    db: Database,
}

impl HttpEngine {
    pub fn new(buffer_pool: BufferPool, rate_limiter: RateLimiter, db: Database) -> Self {
        let defaults = crate::core::AppSettings::default();
        let (resolved_proxy_url, client) = build_http_engine_client(&defaults).unwrap_or_else(|_| {
            let fallback = Client::builder()
                .connect_timeout(Duration::from_secs(20))
                .pool_max_idle_per_host(32)
                .redirect(reqwest::redirect::Policy::limited(10))
                .build()
                .unwrap_or_else(|_| Client::new());
            (None, fallback)
        });
        Self {
            proxy_state: Mutex::new(ProxyClientState {
                settings: defaults,
                resolved_proxy_url,
                client,
            }),
            buffer_pool,
            rate_limiter,
            db,
        }
    }

    /// 根据最新全局设置热更新 HTTP 代理客户端（支持 HTTP / HTTPS / SOCKS5 与系统代理）
    pub fn reconfigure_proxy(&self, settings: &crate::core::AppSettings) -> Result<(), String> {
        let (resolved_proxy_url, client) = build_http_engine_client(settings)?;
        let mut guard = self.proxy_state.lock().unwrap();
        guard.settings = settings.clone();
        guard.resolved_proxy_url = resolved_proxy_url;
        guard.client = client;
        Ok(())
    }

    /// 获取当前可用 HTTP 客户端；若处于「跟随系统代理」模式则实时感知系统代理开关变化
    fn current_client(&self) -> Client {
        let mut guard = self.proxy_state.lock().unwrap();
        let mode = guard.settings.proxy_mode.trim().to_ascii_lowercase();
        if mode.is_empty() || mode == "system" {
            let live_proxy = crate::core::proxy::detect_system_proxy();
            if live_proxy != guard.resolved_proxy_url {
                if let Ok((resolved_url, new_client)) = build_http_engine_client(&guard.settings) {
                    guard.resolved_proxy_url = resolved_url;
                    guard.client = new_client;
                }
            }
        }
        guard.client.clone()
    }

    pub async fn probe(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
    ) -> Result<ProbeResult, String> {
        let client = self.current_client();
        probe_http_resource(&client, url, headers).await
    }

    /// 启动或恢复一个 HTTP 多线程任务，实时同步状态到共享任务表并每 1s 持久化到 SQLite
    pub async fn run_task(
        &self,
        task_id: String,
        tasks: Arc<Mutex<HashMap<String, DownloadTask>>>,
        cancel: CancellationToken,
    ) {
        let initial_task = {
            let guard = tasks.lock().unwrap();
            match guard.get(&task_id) {
                Some(t) => t.clone(),
                None => return,
            }
        };

        // 如果尚未探测总大小或尚未初始化分片，则先执行探测
        let mut task = initial_task;
        if task.total_size == 0 || task.segments.is_empty() {
            match self.probe(&task.url, &task.headers).await {
                Ok(probe) => {
                    task.supports_range = probe.supports_range;
                    task.etag = probe.etag;
                    task.last_modified = probe.last_modified;
                    if let Some(sz) = probe.total_size {
                        task.total_size = sz;
                    }
                    if task.name.is_empty() {
                        task.name = probe.filename;
                    }
                    if task.supports_range && task.total_size > 0 {
                        task.segments = build_initial_segments(task.total_size, task.threads);
                    } else {
                        task.segments = vec![SegmentState {
                            id: 0,
                            start: 0,
                            current: 0,
                            end: task.total_size.saturating_sub(1),
                            completed: false,
                            speed_bps: 0,
                        }];
                    }
                    task.status = TaskStatus::Downloading;
                    task.error_message = None;
                    task.updated_at = chrono::Utc::now().timestamp();

                    {
                        let mut guard = tasks.lock().unwrap();
                        if let Some(entry) = guard.get_mut(&task_id) {
                            *entry = task.clone();
                        }
                    }
                    let _ = self.db.upsert_task(&task);
                    let _ = self.db.save_segments(&task_id, &task.segments);
                }
                Err(err) => {
                    let next_status = if err.starts_with("LINK_EXPIRED:") {
                        TaskStatus::NeedRefresh
                    } else {
                        TaskStatus::Error
                    };
                    self.mark_status(&tasks, &task_id, next_status, Some(err));
                    return;
                }
            }
        } else {
            self.mark_status(&tasks, &task_id, TaskStatus::Downloading, None);
        }

        // 磁盘预分配（异步阻塞池执行，不阻塞 Tokio 工作线程）
        let target_path = PathBuf::from(&task.save_path);
        let prealloc = if task.total_size > 0 {
            Some(task.total_size)
        } else {
            None
        };
        let file = match DiskIoEngine::prepare_file(target_path, prealloc).await {
            Ok(f) => f,
            Err(e) => {
                self.mark_status(
                    &tasks,
                    &task_id,
                    TaskStatus::Error,
                    Some(format!("预分配文件失败: {e}")),
                );
                return;
            }
        };

        let shared_segments = Arc::new(Mutex::new(task.segments.clone()));
        let active_workers = Arc::new(AtomicU32::new(0));
        let window_bytes = Arc::new(AtomicU64::new(0));
        let link_expired = Arc::new(AtomicBool::new(false));
        let fatal_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        // 启动每 1 秒一次的进度采样、热图计算与 SQLite 断点持久化协程
        let monitor_cancel = cancel.child_token();
        let monitor_handle = {
            let task_id = task_id.clone();
            let tasks = tasks.clone();
            let segs = shared_segments.clone();
            let active = active_workers.clone();
            let win_bytes = window_bytes.clone();
            let pool = self.buffer_pool.clone();
            let db = self.db.clone();
            let cancel_tok = monitor_cancel.clone();

            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_secs(1));
                loop {
                    tokio::select! {
                        _ = cancel_tok.cancelled() => break,
                        _ = ticker.tick() => {
                            let bps = win_bytes.swap(0, Ordering::Relaxed);
                            let seg_snapshot = segs.lock().unwrap().clone();
                            let downloaded: u64 = seg_snapshot
                                .iter()
                                .map(|s| s.current.saturating_sub(s.start))
                                .sum();
                            let (buffered_bytes, buffered_ranges) = pool.task_buffered_info(&task_id);
                            let active_cnt = active.load(Ordering::Relaxed);

                            let updated_task = {
                                let mut guard = tasks.lock().unwrap();
                                if let Some(t) = guard.get_mut(&task_id) {
                                    t.downloaded_size = downloaded.min(if t.total_size > 0 { t.total_size } else { downloaded });
                                    t.download_speed = bps;
                                    t.active_threads = active_cnt;
                                    t.buffered_bytes = buffered_bytes;
                                    t.segments = seg_snapshot.clone();
                                    t.chunk_map = compute_chunk_map(t.total_size, &seg_snapshot, &buffered_ranges, 100);
                                    t.eta_seconds = if bps > 0 && t.total_size > t.downloaded_size {
                                        Some((t.total_size - t.downloaded_size) / bps)
                                    } else {
                                        None
                                    };
                                    t.speed_history.push(bps);
                                    if t.speed_history.len() > 60 {
                                        t.speed_history.remove(0);
                                    }
                                    t.updated_at = chrono::Utc::now().timestamp();
                                    Some(t.clone())
                                } else {
                                    None
                                }
                            };

                            if let Some(t) = updated_task {
                                let _ = db.upsert_task(&t);
                                let _ = db.save_segments(&task_id, &seg_snapshot);
                            }
                        }
                    }
                }
            })
        };

        // 决定初始待运行的分片列表
        let initial_seg_ids: Vec<u32> = {
            let guard = shared_segments.lock().unwrap();
            guard
                .iter()
                .filter(|s| !s.completed)
                .map(|s| s.id)
                .collect()
        };

        let mut handles = Vec::new();

        if !task.supports_range {
            // 单线程流式降级路径
            let h = self.spawn_single_stream_worker(
                task_id.clone(),
                task.url.clone(),
                task.headers.clone(),
                file.clone(),
                shared_segments.clone(),
                active_workers.clone(),
                window_bytes.clone(),
                link_expired.clone(),
                fatal_error.clone(),
                cancel.clone(),
            );
            handles.push(h);
        } else {
            // 多线程动态工作窃取路径
            let if_range_val = task.etag.clone().or_else(|| task.last_modified.clone());
            for seg_id in initial_seg_ids {
                let h = self.spawn_segment_worker(
                    task_id.clone(),
                    task.url.clone(),
                    task.headers.clone(),
                    if_range_val.clone(),
                    file.clone(),
                    seg_id,
                    shared_segments.clone(),
                    active_workers.clone(),
                    window_bytes.clone(),
                    link_expired.clone(),
                    fatal_error.clone(),
                    cancel.clone(),
                    WORK_STEAL_MIN_REMAINING,
                );
                handles.push(h);
            }
        }

        for h in handles {
            let _ = h.await;
        }

        monitor_cancel.cancel();
        let _ = monitor_handle.await;

        // 刷盘所有残留内存缓冲块并 sync_data
        let _ = self.buffer_pool.flush_task(&task_id).await;
        let _ = DiskIoEngine::sync_file(file).await;

        // 最终状态收敛与持久化
        let final_segments = shared_segments.lock().unwrap().clone();
        let all_done = !final_segments.is_empty() && final_segments.iter().all(|s| s.completed);
        let expired = link_expired.load(Ordering::Relaxed);
        let err_msg = fatal_error.lock().unwrap().clone();

        let (final_status, final_err) = if cancel.is_cancelled() {
            (TaskStatus::Paused, None)
        } else if expired {
            (
                TaskStatus::NeedRefresh,
                Some("下载链接已过期 (403/410)，请通过浏览器扩展刷新链接".to_string()),
            )
        } else if let Some(msg) = err_msg {
            (TaskStatus::Error, Some(msg))
        } else if all_done {
            (TaskStatus::Completed, None)
        } else {
            (TaskStatus::Paused, None)
        };

        let updated_task = {
            let mut guard = tasks.lock().unwrap();
            if let Some(t) = guard.get_mut(&task_id) {
                let downloaded: u64 = final_segments
                    .iter()
                    .map(|s| s.current.saturating_sub(s.start))
                    .sum();
                if t.total_size == 0 && all_done {
                    t.total_size = downloaded;
                }
                t.downloaded_size = if final_status == TaskStatus::Completed && t.total_size > 0 {
                    t.total_size
                } else {
                    downloaded
                };
                t.download_speed = 0;
                t.active_threads = 0;
                t.buffered_bytes = 0;
                t.eta_seconds = None;
                t.status = final_status;
                t.error_message = final_err;
                t.segments = final_segments.clone();
                t.chunk_map = compute_chunk_map(t.total_size, &final_segments, &[], 100);
                t.updated_at = chrono::Utc::now().timestamp();
                Some(t.clone())
            } else {
                None
            }
        };

        if let Some(t) = updated_task {
            let _ = self.db.upsert_task(&t);
            let _ = self.db.save_segments(&task_id, &final_segments);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_segment_worker(
        &self,
        task_id: String,
        url: String,
        headers: HashMap<String, String>,
        if_range: Option<String>,
        file: Arc<File>,
        initial_seg_id: u32,
        segments: Arc<Mutex<Vec<SegmentState>>>,
        active_workers: Arc<AtomicU32>,
        window_bytes: Arc<AtomicU64>,
        link_expired: Arc<AtomicBool>,
        fatal_error: Arc<Mutex<Option<String>>>,
        cancel: CancellationToken,
        steal_threshold: u64,
    ) -> tokio::task::JoinHandle<()> {
        let client = self.current_client();
        let buffer_pool = self.buffer_pool.clone();
        let rate_limiter = self.rate_limiter.clone();

        tokio::spawn(async move {
            active_workers.fetch_add(1, Ordering::Relaxed);
            let mut current_seg_id = Some(initial_seg_id);

            while let Some(seg_id) = current_seg_id {
                if cancel.is_cancelled() || link_expired.load(Ordering::Relaxed) {
                    break;
                }

                let mut retries = 0u32;
                let mut seg_completed = false;

                while retries < 4 && !cancel.is_cancelled() {
                    let (req_start, req_end) = {
                        let guard = segments.lock().unwrap();
                        let Some(seg) = guard.iter().find(|s| s.id == seg_id) else {
                            seg_completed = true;
                            break;
                        };
                        if seg.completed || seg.current > seg.end {
                            seg_completed = true;
                            break;
                        }
                        (seg.current, seg.end)
                    };

                    let mut req = client
                        .get(&url)
                        .headers(build_header_map(&headers))
                        .header(RANGE, format!("bytes={req_start}-{req_end}"));

                    if let Some(ref ir) = if_range {
                        if let Ok(val) = HeaderValue::from_str(ir) {
                            req = req.header(IF_RANGE, val);
                        }
                    }

                    let resp = tokio::select! {
                        _ = cancel.cancelled() => break,
                        res = req.send() => res,
                    };

                    let resp = match resp {
                        Ok(r) => r,
                        Err(e) => {
                            retries += 1;
                            if retries >= 4 {
                                *fatal_error.lock().unwrap() =
                                    Some(format!("分片 #{seg_id} 网络请求失败: {e}"));
                            } else {
                                tokio::time::sleep(Duration::from_millis(400 * retries as u64))
                                    .await;
                            }
                            continue;
                        }
                    };

                    let status = resp.status();
                    if status == StatusCode::FORBIDDEN || status == StatusCode::GONE {
                        link_expired.store(true, Ordering::Relaxed);
                        break;
                    }
                    if status != StatusCode::PARTIAL_CONTENT && status != StatusCode::OK {
                        retries += 1;
                        if retries >= 4 {
                            *fatal_error.lock().unwrap() =
                                Some(format!("分片 #{seg_id} 返回异常 HTTP {status}"));
                        }
                        continue;
                    }

                    let mut stream = resp.bytes_stream();
                    let mut write_offset = req_start;
                    let mut seg_window_bytes = 0u64;
                    let mut seg_window_start = Instant::now();
                    let mut stream_err = false;

                    loop {
                        let chunk_opt = tokio::select! {
                            _ = cancel.cancelled() => break,
                            next = stream.next() => next,
                        };

                        let Some(chunk_res) = chunk_opt else {
                            break;
                        };

                        let chunk = match chunk_res {
                            Ok(c) => c,
                            Err(e) => {
                                stream_err = true;
                                retries += 1;
                                if retries >= 4 {
                                    *fatal_error.lock().unwrap() =
                                        Some(format!("分片 #{seg_id} 读取流中断: {e}"));
                                }
                                break;
                            }
                        };

                        // 检查当前分片的 end 是否已被其他空闲线程通过工作窃取缩减
                        let allowed_end = {
                            let guard = segments.lock().unwrap();
                            guard
                                .iter()
                                .find(|s| s.id == seg_id)
                                .map(|s| s.end)
                                .unwrap_or(req_end)
                        };

                        if write_offset > allowed_end {
                            // 剩余区间已被窃取，本分片提前完成
                            break;
                        }

                        let max_needed = (allowed_end - write_offset + 1) as usize;
                        let slice_len = chunk.len().min(max_needed);
                        if slice_len == 0 {
                            break;
                        }

                        // 令牌桶限速
                        rate_limiter.download.acquire(slice_len).await;

                        // 写入共享内存缓冲池（满块自动异步 pwrite 刷盘）
                        if let Err(e) = buffer_pool
                            .write_buffered(
                                &task_id,
                                seg_id,
                                file.clone(),
                                write_offset,
                                &chunk[..slice_len],
                            )
                            .await
                        {
                            *fatal_error.lock().unwrap() =
                                Some(format!("写入磁盘缓冲失败: {e}"));
                            stream_err = true;
                            retries = 4;
                            break;
                        }

                        write_offset += slice_len as u64;
                        window_bytes.fetch_add(slice_len as u64, Ordering::Relaxed);
                        seg_window_bytes += slice_len as u64;

                        let elapsed = seg_window_start.elapsed().as_secs_f64();
                        let seg_bps = if elapsed >= 0.5 {
                            let v = (seg_window_bytes as f64 / elapsed) as u64;
                            seg_window_bytes = 0;
                            seg_window_start = Instant::now();
                            Some(v)
                        } else {
                            None
                        };

                        let reached_end = {
                            let mut guard = segments.lock().unwrap();
                            if let Some(seg) = guard.iter_mut().find(|s| s.id == seg_id) {
                                seg.current = write_offset;
                                if let Some(v) = seg_bps {
                                    seg.speed_bps = v;
                                }
                                seg.current > seg.end
                            } else {
                                true
                            }
                        };

                        if reached_end {
                            break;
                        }
                    }

                    // 刷盘当前分片剩余数据
                    let _ = buffer_pool.flush_segment(&task_id, seg_id).await;

                    if !stream_err && !cancel.is_cancelled() {
                        let mut guard = segments.lock().unwrap();
                        if let Some(seg) = guard.iter_mut().find(|s| s.id == seg_id) {
                            if seg.current > seg.end {
                                seg.completed = true;
                                seg.speed_bps = 0;
                                seg_completed = true;
                                break;
                            }
                        }
                        // 如果服务端提前关闭连接但尚未到达 end，进行重试续传
                        retries += 1;
                    }
                }

                if !seg_completed || cancel.is_cancelled() || link_expired.load(Ordering::Relaxed) {
                    break;
                }

                // 本分片完成！尝试动态工作窃取，接管最慢/剩余最多分片的后半段
                current_seg_id = {
                    let mut guard = segments.lock().unwrap();
                    try_steal_segment(&mut guard, steal_threshold)
                };
            }

            active_workers.fetch_sub(1, Ordering::Relaxed);
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_single_stream_worker(
        &self,
        task_id: String,
        url: String,
        headers: HashMap<String, String>,
        file: Arc<File>,
        segments: Arc<Mutex<Vec<SegmentState>>>,
        active_workers: Arc<AtomicU32>,
        window_bytes: Arc<AtomicU64>,
        link_expired: Arc<AtomicBool>,
        fatal_error: Arc<Mutex<Option<String>>>,
        cancel: CancellationToken,
    ) -> tokio::task::JoinHandle<()> {
        let client = self.current_client();
        let buffer_pool = self.buffer_pool.clone();
        let rate_limiter = self.rate_limiter.clone();

        tokio::spawn(async move {
            active_workers.fetch_add(1, Ordering::Relaxed);

            let resp = tokio::select! {
                _ = cancel.cancelled() => {
                    active_workers.fetch_sub(1, Ordering::Relaxed);
                    return;
                }
                r = client.get(&url).headers(build_header_map(&headers)).send() => r,
            };

            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    *fatal_error.lock().unwrap() = Some(format!("单线程连接失败: {e}"));
                    active_workers.fetch_sub(1, Ordering::Relaxed);
                    return;
                }
            };

            if resp.status() == StatusCode::FORBIDDEN || resp.status() == StatusCode::GONE {
                link_expired.store(true, Ordering::Relaxed);
                active_workers.fetch_sub(1, Ordering::Relaxed);
                return;
            }
            if !resp.status().is_success() {
                *fatal_error.lock().unwrap() =
                    Some(format!("单线程下载失败: HTTP {}", resp.status()));
                active_workers.fetch_sub(1, Ordering::Relaxed);
                return;
            }

            let mut stream = resp.bytes_stream();
            let mut offset = 0u64;

            loop {
                let next_chunk = tokio::select! {
                    _ = cancel.cancelled() => break,
                    c = stream.next() => c,
                };
                let Some(chunk_res) = next_chunk else {
                    let mut guard = segments.lock().unwrap();
                    if let Some(seg) = guard.get_mut(0) {
                        seg.end = offset.saturating_sub(1);
                        seg.current = offset;
                        seg.completed = true;
                    }
                    break;
                };

                match chunk_res {
                    Ok(chunk) => {
                        rate_limiter.download.acquire(chunk.len()).await;
                        if let Err(e) = buffer_pool
                            .write_buffered(&task_id, 0, file.clone(), offset, &chunk)
                            .await
                        {
                            *fatal_error.lock().unwrap() = Some(format!("写入磁盘失败: {e}"));
                            break;
                        }
                        offset += chunk.len() as u64;
                        window_bytes.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                        let mut guard = segments.lock().unwrap();
                        if let Some(seg) = guard.get_mut(0) {
                            seg.current = offset;
                            if seg.end < offset {
                                seg.end = offset;
                            }
                        }
                    }
                    Err(e) => {
                        *fatal_error.lock().unwrap() = Some(format!("下载流中断: {e}"));
                        break;
                    }
                }
            }

            let _ = buffer_pool.flush_segment(&task_id, 0).await;
            active_workers.fetch_sub(1, Ordering::Relaxed);
        })
    }

    fn mark_status(
        &self,
        tasks: &Arc<Mutex<HashMap<String, DownloadTask>>>,
        task_id: &str,
        status: TaskStatus,
        error: Option<String>,
    ) {
        let updated = {
            let mut guard = tasks.lock().unwrap();
            if let Some(t) = guard.get_mut(task_id) {
                t.status = status;
                t.error_message = error;
                t.updated_at = chrono::Utc::now().timestamp();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::TaskKind;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn test_work_stealing_splits_largest_remaining() {
        let mut segs = vec![
            SegmentState {
                id: 0,
                start: 0,
                current: 500_000,
                end: 999_999,
                completed: false,
                speed_bps: 0,
            },
            SegmentState {
                id: 1,
                start: 1_000_000,
                current: 1_000_000,
                end: 4_999_999,
                completed: false,
                speed_bps: 0,
            },
        ];

        let stolen_id = try_steal_segment(&mut segs, WORK_STEAL_MIN_REMAINING).unwrap();
        assert_eq!(stolen_id, 2);
        assert_eq!(segs.len(), 3);
        // Victim #1 had [1_000_000..=4_999_999] -> split into [1_000_000..=2_999_999] and [3_000_000..=4_999_999]
        assert_eq!(segs[1].end, 2_999_999);
        assert_eq!(segs[2].start, 3_000_000);
        assert_eq!(segs[2].end, 4_999_999);
    }

    #[tokio::test]
    async fn test_http_multithread_download_end_to_end() {
        // 启动支持 HEAD + Range 206 的本地测试 HTTP 服务
        let payload: Arc<Vec<u8>> = Arc::new((0..1_200_000usize).map(|i| ((i * 31) % 251) as u8).collect());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let payload_srv = payload.clone();
        let server_task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let data = payload_srv.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let Ok(n) = socket.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let is_head = first_line.starts_with("HEAD ");
                    let range_hdr = req
                        .lines()
                        .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                        .and_then(|l| l.split(':').nth(1))
                        .map(|s| s.trim().to_string());

                    if is_head {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                    } else if let Some(r) = range_hdr.and_then(|v| v.strip_prefix("bytes=").map(|s| s.to_string())) {
                        let mut parts = r.split('-');
                        let start: usize = parts.next().unwrap_or("0").parse().unwrap_or(0);
                        let end: usize = parts
                            .next()
                            .and_then(|s| if s.is_empty() { None } else { s.parse().ok() })
                            .unwrap_or(data.len() - 1)
                            .min(data.len() - 1);
                        let slice = &data[start..=end];
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                            slice.len(),
                            start,
                            end,
                            data.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(slice).await;
                    } else {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(&data).await;
                    }
                });
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.db")).unwrap();
        let disk = DiskIoEngine::new(64);
        let pool = BufferPool::with_exact_bytes(512 * 1024, 64 * 1024, disk);
        let limiter = RateLimiter::new(0, 0);
        let engine = HttpEngine::new(pool, limiter, db.clone());

        let save_path = dir.path().join("downloaded.bin");
        let task_id = "http-e2e-1".to_string();
        let task = DownloadTask {
            id: task_id.clone(),
            kind: TaskKind::Http,
            name: "downloaded.bin".into(),
            url: format!("http://{addr}/downloaded.bin"),
            save_dir: dir.path().to_string_lossy().to_string(),
            save_path: save_path.to_string_lossy().to_string(),
            total_size: 0,
            downloaded_size: 0,
            uploaded_size: 0,
            download_speed: 0,
            upload_speed: 0,
            disk_write_speed: 0,
            eta_seconds: None,
            status: TaskStatus::Queued,
            error_message: None,
            threads: 4,
            active_threads: 0,
            supports_range: false,
            etag: None,
            last_modified: None,
            headers: HashMap::new(),
            segments: vec![],
            chunk_map: vec![],
            speed_history: vec![],
            buffered_bytes: 0,
            info_hash: None,
            is_private: false,
            sequential: false,
            peers: 0,
            seeds: 0,
            files: vec![],
            trackers: vec![],
            media_site: None,
            media_format: None,
            media_audio_only: false,
            media_thumbnail: None,
            media_duration: None,
            media_formats: vec![],
            created_at: 0,
            updated_at: 0,
        };
        db.upsert_task(&task).unwrap();

        let tasks = Arc::new(Mutex::new(HashMap::from([(task_id.clone(), task)])));
        let cancel = CancellationToken::new();
        engine.run_task(task_id.clone(), tasks.clone(), cancel).await;

        server_task.abort();

        let final_task = tasks.lock().unwrap().get(&task_id).unwrap().clone();
        assert_eq!(final_task.status, TaskStatus::Completed);
        assert_eq!(final_task.downloaded_size, payload.len() as u64);
        let written = std::fs::read(&save_path).unwrap();
        assert_eq!(written, *payload);
    }
}
