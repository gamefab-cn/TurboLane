use crate::core::{
    compute_chunk_map, normalize_info_hash, sanitize_filename, ChunkCellState, DownloadTask,
    TaskFileEntry, TaskStatus, TrackerInfo,
};
use crate::db::Database;
use bytes::Bytes;
use librqbit::api::TorrentIdOrHash;
use librqbit::limits::LimitsConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ManagedTorrent, Session,
    SessionOptions, TorrentStatsState,
};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;

/// 检测 bencode `.torrent` 元数据中的 `info` 字典是否声明 `private = 1`（PT 私有种子保护）
pub fn detect_private_torrent(torrent_bytes: &[u8]) -> bool {
    // 简洁且严谨的 bencode 扫描：查找 `7:privatei1e`（仅当 `4:info` 字典出现之后）
    let info_marker = b"4:info";
    let Some(info_pos) = find_subsequence(torrent_bytes, info_marker) else {
        return false;
    };
    let tail = &torrent_bytes[info_pos + info_marker.len()..];
    find_subsequence(tail, b"7:privatei1e").is_some()
}

/// 从 magnet URL 提取 tr= tracker 列表与 dn= 显示名
pub fn parse_magnet_hints(magnet_url: &str) -> (Option<String>, Vec<TrackerInfo>) {
    let mut display_name = None;
    let mut trackers = Vec::new();
    let mut seen = HashSet::new();

    if let Ok(parsed) = url::Url::parse(magnet_url) {
        for (k, v) in parsed.query_pairs() {
            if k.eq_ignore_ascii_case("dn") && display_name.is_none() && !v.trim().is_empty() {
                display_name = Some(sanitize_filename(&v));
            } else if k.eq_ignore_ascii_case("tr") {
                let tr = v.trim().to_string();
                if !tr.is_empty() && seen.insert(tr.clone()) {
                    trackers.push(TrackerInfo {
                        url: tr,
                        status: "等待连接".to_string(),
                        peers: 0,
                    });
                }
            }
        }
    }

    (display_name, trackers)
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

struct PendingSelection {
    torrent_bytes: Bytes,
    save_dir: String,
    is_private: bool,
}

struct ActiveTorrent {
    handle: Arc<ManagedTorrent>,
    is_private: bool,
}

/// 基于 `librqbit` v9 的内置 BT / 磁力引擎：
/// - 公开会话（DHT + LSD）与 PT 私有会话（强制禁用 DHT 与 LSD）物理隔离
/// - 两阶段任务流：`MetadataFetching` -> `AwaitingFileSelection` -> `Downloading`
/// - 以标准化小写 InfoHash 作为全局唯一主键去重
pub struct BtEngine {
    default_dir: PathBuf,
    public_session: AsyncMutex<Option<Arc<Session>>>,
    private_session: AsyncMutex<Option<Arc<Session>>>,
    /// 可选 SOCKS5 代理地址（仅当开启 `proxy_apply_to_bt` 且生效代理为 SOCKS5 时非空）
    socks_proxy_url: Mutex<Option<String>>,
    /// 等待用户勾选文件阶段的原始元数据缓存 (task_id -> PendingSelection)
    pending_selections: Mutex<HashMap<String, PendingSelection>>,
    /// 已启动的活跃种子句柄 (task_id -> ActiveTorrent)
    active_torrents: Mutex<HashMap<String, ActiveTorrent>>,
    db: Database,
}

impl BtEngine {
    pub fn new(default_dir: PathBuf, db: Database) -> Self {
        Self {
            default_dir,
            public_session: AsyncMutex::new(None),
            private_session: AsyncMutex::new(None),
            socks_proxy_url: Mutex::new(None),
            pending_selections: Mutex::new(HashMap::new()),
            active_torrents: Mutex::new(HashMap::new()),
            db,
        }
    }

    /// 根据最新全局设置更新 BT/磁力 SOCKS5 代理；若当前无活跃种子，立即重建会话以应用新代理
    pub fn reconfigure_proxy(&self, settings: &crate::core::AppSettings) {
        let next_proxy = crate::core::proxy::resolve_bt_socks_proxy(settings);
        let changed = {
            let mut guard = self.socks_proxy_url.lock().unwrap();
            if *guard != next_proxy {
                *guard = next_proxy;
                true
            } else {
                false
            }
        };

        if changed && self.active_torrents.lock().unwrap().is_empty() {
            if let Ok(mut pub_guard) = self.public_session.try_lock() {
                *pub_guard = None;
            }
            if let Ok(mut priv_guard) = self.private_session.try_lock() {
                *priv_guard = None;
            }
        }
    }

    async fn get_session(
        &self,
        is_private: bool,
        enable_dht: bool,
        enable_lsd: bool,
        download_kbps: u64,
        upload_kbps: u64,
    ) -> Result<Arc<Session>, String> {
        let mut limits = LimitsConfig::default();
        if download_kbps > 0 {
            limits.download_bps = NonZeroU32::new((download_kbps * 1024).min(u32::MAX as u64) as u32);
        }
        if upload_kbps > 0 {
            limits.upload_bps = NonZeroU32::new((upload_kbps * 1024).min(u32::MAX as u64) as u32);
        }

        let connect_opts = self
            .socks_proxy_url
            .lock()
            .unwrap()
            .clone()
            .map(|proxy_url| librqbit::ConnectionOptions {
                proxy_url: Some(proxy_url),
                ..Default::default()
            });

        if is_private {
            let mut guard = self.private_session.lock().await;
            if let Some(s) = guard.as_ref() {
                return Ok(s.clone());
            }
            // PT 保护：强制关闭 DHT 与 LSD，仅走 Tracker
            let opts = SessionOptions {
                dht: None,
                disable_local_service_discovery: true,
                fastresume: true,
                ratelimits: limits,
                connect: connect_opts,
                client_name_and_version: Some("TurboLane/0.1".to_string()),
                ..Default::default()
            };
            let _ = std::fs::create_dir_all(&self.default_dir);
            let session = Session::new_with_opts(self.default_dir.clone(), opts)
                .await
                .map_err(|e| format!("初始化 PT 私有 BT 会话失败: {e}"))?;
            *guard = Some(session.clone());
            Ok(session)
        } else {
            let mut guard = self.public_session.lock().await;
            if let Some(s) = guard.as_ref() {
                return Ok(s.clone());
            }
            let opts = SessionOptions {
                dht: if enable_dht {
                    Some(DhtSessionConfig::default())
                } else {
                    None
                },
                disable_local_service_discovery: !enable_lsd,
                fastresume: true,
                ratelimits: limits,
                connect: connect_opts,
                client_name_and_version: Some("TurboLane/0.1".to_string()),
                ..Default::default()
            };
            let _ = std::fs::create_dir_all(&self.default_dir);
            let session = Session::new_with_opts(self.default_dir.clone(), opts)
                .await
                .map_err(|e| format!("初始化 BT/DHT 会话失败: {e}"))?;
            *guard = Some(session.clone());
            Ok(session)
        }
    }

    /// 阶段 1：拉取磁力链接或 `.torrent` 字节的元数据，解析文件列表与 PT 属性
    #[allow(clippy::too_many_arguments)]
    pub async fn fetch_metadata(
        &self,
        task_id: String,
        magnet_or_bytes: Result<String, Vec<u8>>,
        save_dir: String,
        auto_select_all: bool,
        sequential: bool,
        enable_dht: bool,
        enable_lsd: bool,
        download_kbps: u64,
        upload_kbps: u64,
        tasks: Arc<Mutex<HashMap<String, DownloadTask>>>,
    ) {
        let initial_private = match &magnet_or_bytes {
            Err(bytes) => detect_private_torrent(bytes),
            Ok(_) => false,
        };

        let session = match self
            .get_session(
                initial_private,
                enable_dht,
                enable_lsd,
                download_kbps,
                upload_kbps,
            )
            .await
        {
            Ok(s) => s,
            Err(e) => {
                self.mark_error(&tasks, &task_id, e);
                return;
            }
        };

        let add_torrent = match &magnet_or_bytes {
            Ok(magnet) => AddTorrent::from_url(magnet.as_str()),
            Err(bytes) => AddTorrent::from_bytes(Bytes::from(bytes.clone())),
        };

        let opts = AddTorrentOptions {
            list_only: true,
            output_folder: Some(save_dir.clone()),
            overwrite: true,
            ..Default::default()
        };

        let list_res = match session.add_torrent(add_torrent, Some(opts)).await {
            Ok(AddTorrentResponse::ListOnly(resp)) => resp,
            Ok(_) => {
                self.mark_error(&tasks, &task_id, "元数据返回格式异常".to_string());
                return;
            }
            Err(e) => {
                self.mark_error(&tasks, &task_id, format!("解析种子元数据失败: {e}"));
                return;
            }
        };

        let is_private = initial_private || detect_private_torrent(&list_res.torrent_bytes);
        let info_hash_hex = hex::encode(list_res.info_hash.0);
        let name = list_res
            .info
            .name()
            .map(|n| sanitize_filename(&n))
            .unwrap_or_else(|| format!("torrent_{}", &info_hash_hex[..8]));

        let mut files = Vec::new();
        let mut total_size = 0u64;
        for (idx, f) in list_res.info.iter_file_details().enumerate() {
            let rel_path = f
                .filename
                .to_string()
                .replace('\\', "/");
            // 过滤路径穿越段
            let safe_rel = rel_path
                .split('/')
                .filter(|seg| !seg.is_empty() && *seg != "." && *seg != "..")
                .map(sanitize_filename)
                .collect::<Vec<_>>()
                .join("/");
            files.push(TaskFileEntry {
                index: idx,
                path: if safe_rel.is_empty() {
                    format!("file_{idx}")
                } else {
                    safe_rel
                },
                size: f.len,
                downloaded: 0,
                selected: true,
            });
            total_size = total_size.saturating_add(f.len);
        }

        let torrent_bytes = list_res.torrent_bytes;
        let all_indices: Vec<usize> = (0..files.len()).collect();

        {
            let mut pending = self.pending_selections.lock().unwrap();
            pending.insert(
                task_id.clone(),
                PendingSelection {
                    torrent_bytes: torrent_bytes.clone(),
                    save_dir: save_dir.clone(),
                    is_private,
                },
            );
        }

        let updated = {
            let mut guard = tasks.lock().unwrap();
            if let Some(t) = guard.get_mut(&task_id) {
                t.name = name;
                t.info_hash = Some(info_hash_hex);
                t.is_private = is_private;
                t.total_size = total_size;
                t.files = files;
                t.status = if auto_select_all {
                    TaskStatus::Downloading
                } else {
                    TaskStatus::AwaitingFileSelection
                };
                t.error_message = None;
                t.updated_at = chrono::Utc::now().timestamp();
                Some(t.clone())
            } else {
                None
            }
        };

        if let Some(t) = updated {
            let _ = self.db.upsert_task(&t);
        }

        // 若用户配置默认全选，直接进入下载阶段
        if auto_select_all {
            let _ = self
                .confirm_files_and_start(
                    &task_id,
                    all_indices,
                    sequential,
                    enable_dht,
                    enable_lsd,
                    download_kbps,
                    upload_kbps,
                    tasks,
                )
                .await;
        }
    }

    /// 阶段 2：用户勾选文件后启动实际下载（PT 种子自动路由至禁用 DHT/LSD 的私有会话）
    #[allow(clippy::too_many_arguments)]
    pub async fn confirm_files_and_start(
        &self,
        task_id: &str,
        selected_indices: Vec<usize>,
        sequential: bool,
        enable_dht: bool,
        enable_lsd: bool,
        download_kbps: u64,
        upload_kbps: u64,
        tasks: Arc<Mutex<HashMap<String, DownloadTask>>>,
    ) -> Result<(), String> {
        // 如果已存在活跃 handle，则动态更新文件选择
        let existing = {
            let guard = self.active_torrents.lock().unwrap();
            guard
                .get(task_id)
                .map(|a| (a.handle.clone(), a.is_private))
        };

        if let Some((handle, is_private)) = existing {
            let session = self
                .get_session(is_private, enable_dht, enable_lsd, download_kbps, upload_kbps)
                .await?;
            let set: HashSet<usize> = selected_indices.iter().copied().collect();
            session
                .update_only_files(&handle, &set)
                .await
                .map_err(|e| format!("更新勾选文件失败: {e}"))?;
            self.update_selected_files_in_state(&tasks, task_id, &selected_indices, sequential);
            return Ok(());
        }

        let pending = {
            let mut guard = self.pending_selections.lock().unwrap();
            guard.remove(task_id)
        };

        let Some(pending) = pending else {
            return Err("未找到待确认的种子元数据缓存".to_string());
        };

        let session = self
            .get_session(
                pending.is_private,
                enable_dht,
                enable_lsd,
                download_kbps,
                upload_kbps,
            )
            .await?;

        let opts = AddTorrentOptions {
            paused: false,
            only_files: Some(selected_indices.clone()),
            overwrite: true,
            output_folder: Some(pending.save_dir.clone()),
            ..Default::default()
        };

        let resp = session
            .add_torrent(AddTorrent::from_bytes(pending.torrent_bytes), Some(opts))
            .await
            .map_err(|e| format!("启动 BT 下载失败: {e}"))?;

        let Some(handle) = resp.into_handle() else {
            return Err("无法获取 BT 任务句柄".to_string());
        };

        {
            let mut guard = self.active_torrents.lock().unwrap();
            guard.insert(
                task_id.to_string(),
                ActiveTorrent {
                    handle,
                    is_private: pending.is_private,
                },
            );
        }

        self.update_selected_files_in_state(&tasks, task_id, &selected_indices, sequential);
        Ok(())
    }

    pub async fn pause_task(&self, task_id: &str) -> Result<(), String> {
        let target = {
            let guard = self.active_torrents.lock().unwrap();
            guard
                .get(task_id)
                .map(|a| (a.handle.clone(), a.is_private))
        };
        if let Some((handle, is_private)) = target {
            let session = if is_private {
                self.private_session.lock().await.clone()
            } else {
                self.public_session.lock().await.clone()
            };
            if let Some(s) = session {
                s.pause(&handle)
                    .await
                    .map_err(|e| format!("暂停 BT 任务失败: {e}"))?;
            }
        }
        Ok(())
    }

    pub async fn resume_task(&self, task_id: &str) -> Result<(), String> {
        let target = {
            let guard = self.active_torrents.lock().unwrap();
            guard
                .get(task_id)
                .map(|a| (a.handle.clone(), a.is_private))
        };
        if let Some((handle, is_private)) = target {
            let session = if is_private {
                self.private_session.lock().await.clone()
            } else {
                self.public_session.lock().await.clone()
            };
            if let Some(s) = session {
                s.unpause(&handle)
                    .await
                    .map_err(|e| format!("恢复 BT 任务失败: {e}"))?;
            }
        }
        Ok(())
    }

    pub async fn remove_task(&self, task_id: &str, delete_files: bool) -> Result<(), String> {
        self.pending_selections.lock().unwrap().remove(task_id);
        let removed = self.active_torrents.lock().unwrap().remove(task_id);
        if let Some(active) = removed {
            let session = if active.is_private {
                self.private_session.lock().await.clone()
            } else {
                self.public_session.lock().await.clone()
            };
            if let Some(s) = session {
                let id = TorrentIdOrHash::Id(active.handle.id());
                let _ = s.delete(id, delete_files).await;
            }
        }
        Ok(())
    }

    /// 定期同步所有活跃 BT 任务的进度、速度、Peer 数、文件进度到全局任务表
    pub fn sync_live_stats(&self, tasks: &Arc<Mutex<HashMap<String, DownloadTask>>>) {
        let handles: Vec<(String, Arc<ManagedTorrent>)> = {
            let guard = self.active_torrents.lock().unwrap();
            guard
                .iter()
                .map(|(k, v)| (k.clone(), v.handle.clone()))
                .collect()
        };

        for (task_id, handle) in handles {
            let st = handle.stats();
            let mut guard = tasks.lock().unwrap();
            let Some(task) = guard.get_mut(&task_id) else {
                continue;
            };

            task.downloaded_size = st.progress_bytes;
            task.uploaded_size = st.uploaded_bytes;
            if st.total_bytes > 0 {
                task.total_size = st.total_bytes;
            }

            if let Some(live) = &st.live {
                task.download_speed = live.download_speed.as_bytes();
                task.upload_speed = live.upload_speed.as_bytes();
                task.peers = live.snapshot.peer_stats.live as u32;
                task.seeds = live.snapshot.peer_stats.seen as u32;
                task.eta_seconds = if task.download_speed > 0 && task.total_size > task.downloaded_size
                {
                    Some((task.total_size - task.downloaded_size) / task.download_speed)
                } else {
                    None
                };
            } else {
                task.download_speed = 0;
                task.upload_speed = 0;
                task.eta_seconds = None;
            }

            // 更新每个子文件进度
            for (idx, prog) in st.file_progress.iter().enumerate() {
                if let Some(f) = task.files.get_mut(idx) {
                    f.downloaded = *prog;
                }
            }

            // 生成 BT 进度热图
            let done_cells = if task.total_size > 0 {
                ((task.downloaded_size as f64 / task.total_size as f64) * 100.0).round() as usize
            } else {
                0
            }
            .min(100);
            let mut map = vec![ChunkCellState::Pending; 100];
            for cell in map.iter_mut().take(done_cells) {
                *cell = ChunkCellState::Flushed;
            }
            if !st.finished && done_cells < 100 && task.download_speed > 0 {
                map[done_cells] = ChunkCellState::Downloading;
            }
            task.chunk_map = map;

            task.speed_history.push(task.download_speed);
            if task.speed_history.len() > 60 {
                task.speed_history.remove(0);
            }

            task.status = if st.finished {
                TaskStatus::Completed
            } else {
                match st.state {
                    TorrentStatsState::Live => TaskStatus::Downloading,
                    TorrentStatsState::Paused => TaskStatus::Paused,
                    TorrentStatsState::Error => {
                        task.error_message = st.error.clone();
                        TaskStatus::Error
                    }
                    TorrentStatsState::Initializing { .. } => TaskStatus::MetadataFetching,
                }
            };
            task.updated_at = chrono::Utc::now().timestamp();
            let cloned = task.clone();
            drop(guard);
            let _ = self.db.upsert_task(&cloned);
        }
    }

    /// 获取 DHT 路由表节点数量与状态
    pub async fn dht_telemetry(&self) -> (u32, String) {
        let guard = self.public_session.lock().await;
        if let Some(session) = guard.as_ref() {
            if let Some(dht) = session.get_dht() {
                let stats = dht.stats();
                let nodes = stats.routing_table_size as u32;
                let status = if nodes > 20 {
                    "良好".to_string()
                } else if nodes > 0 {
                    "正在引导".to_string()
                } else {
                    "连接中".to_string()
                };
                return (nodes, status);
            }
        }
        (0, "待机".to_string())
    }

    /// 辅助：检查标准化 InfoHash 是否已存在于任务表
    pub fn normalize_and_check_duplicate(
        &self,
        raw: &str,
    ) -> (Option<String>, Option<String>) {
        let hash = normalize_info_hash(raw);
        let existing = hash
            .as_deref()
            .and_then(|h| self.db.find_task_id_by_info_hash(h));
        (hash, existing)
    }

    fn update_selected_files_in_state(
        &self,
        tasks: &Arc<Mutex<HashMap<String, DownloadTask>>>,
        task_id: &str,
        selected_indices: &[usize],
        sequential: bool,
    ) {
        let set: HashSet<usize> = selected_indices.iter().copied().collect();
        let updated = {
            let mut guard = tasks.lock().unwrap();
            if let Some(t) = guard.get_mut(task_id) {
                let mut selected_total = 0u64;
                for f in &mut t.files {
                    f.selected = set.contains(&f.index);
                    if f.selected {
                        selected_total = selected_total.saturating_add(f.size);
                    }
                }
                t.total_size = selected_total;
                t.sequential = sequential;
                t.status = TaskStatus::Downloading;
                t.error_message = None;
                t.updated_at = chrono::Utc::now().timestamp();
                Some(t.clone())
            } else {
                None
            }
        };
        if let Some(t) = updated {
            let _ = self.db.upsert_task(&t);
            let _ = compute_chunk_map(t.total_size, &[], &[], 100);
        }
    }

    fn mark_error(
        &self,
        tasks: &Arc<Mutex<HashMap<String, DownloadTask>>>,
        task_id: &str,
        msg: String,
    ) {
        let updated = {
            let mut guard = tasks.lock().unwrap();
            if let Some(t) = guard.get_mut(task_id) {
                t.status = TaskStatus::Error;
                t.error_message = Some(msg);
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

    #[test]
    fn test_detect_private_torrent_bencode() {
        let public_torrent = b"d8:announce15:http://t.co/ann4:infod4:name4:test6:lengthi1024eee";
        let pt_torrent =
            b"d8:announce15:http://t.co/ann4:infod4:name4:test7:privatei1e6:lengthi1024eee";
        assert!(!detect_private_torrent(public_torrent));
        assert!(detect_private_torrent(pt_torrent));
    }

    #[test]
    fn test_parse_magnet_hints() {
        let mag = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Ubuntu+24.04&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337";
        let (dn, trackers) = parse_magnet_hints(mag);
        assert_eq!(dn.as_deref(), Some("Ubuntu 24.04"));
        assert_eq!(trackers.len(), 1);
        assert_eq!(trackers[0].url, "udp://tracker.opentrackr.org:1337");
    }
}
