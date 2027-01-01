use crate::core::buffer_pool::BufferPool;
use crate::core::disk_io::DiskIoEngine;
use crate::core::rate_limiter::RateLimiter;
use crate::core::{
    compute_chunk_map, sanitize_filename, AppSettings, DownloadTask, SegmentState, TaskStatus,
    TelegramAuthStepResult, TelegramDialogItem, TelegramExportResult, TelegramForwardJob,
    TelegramForwardRequest, TelegramForwardResult, TelegramForwardRouteRule, TelegramMediaPreview,
    TelegramQrLoginState, TelegramScanFilter, TelegramScanResult, TelegramScannedMedia,
    TelegramStatus, TelegramUploadJob,
};
use crate::db::Database;
use base64::Engine as _;
use grammers_client::client::{LoginToken, PasswordToken};
use grammers_client::media::{Downloadable, Media, PhotoSize, Uploaded};
use grammers_client::message::{InputMessage, Message};
use grammers_client::peer::Peer;
use grammers_client::Client;
use grammers_mtsender::{ConnectionParams, InvocationError, SenderPool, SenderPoolHandle};
use grammers_session::types::{
    ChannelState, DcOption, PeerId, PeerInfo, PeerKind, PeerRef, UpdateState, UpdatesState,
};
use grammers_session::{BoxFuture, Session, SessionData};
use grammers_tl_types as tl;
use qrcode::render::svg;
use qrcode::QrCode;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Poll};
use tokio::io::{AsyncRead, AsyncWriteExt, ReadBuf};
use tokio::sync::{Mutex as AsyncMutex, Semaphore};
use tokio::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// Telegram `upload.getFile` / `saveBigFilePart` 对齐块大小（512KB）
pub const TG_CHUNK_SIZE: u64 = 512 * 1024;
/// MTProto 协议大文件阈值（超过 10MB 使用 `upload.saveBigFilePart` 并发分块上传）
pub const TG_BIG_FILE_THRESHOLD: u64 = 10 * 1024 * 1024;
const FILE_MIGRATE_ERROR: i32 = 303;

/// 默认内置 Telegram Desktop 开源客户端公开凭证（与 iyear/tdl 默认一致，用户免申请直接扫码登录）
/// 可在编译期通过环境变量 `TURBOLANE_TG_API_ID` / `TURBOLANE_TG_API_HASH` 替换为专属应用凭证
const FALLBACK_TG_API_ID: i32 = 2040;
const FALLBACK_TG_API_HASH: &str = "b18441a1ff607e10a989891a5462e627";

pub fn default_tg_api_credentials() -> (i32, &'static str) {
    if let (Some(id_str), Some(hash)) = (
        option_env!("TURBOLANE_TG_API_ID"),
        option_env!("TURBOLANE_TG_API_HASH"),
    ) {
        let hash_trimmed = hash.trim();
        if let Ok(id) = id_str.trim().parse::<i32>() {
            if id > 0 && !hash_trimmed.is_empty() {
                return (id, hash_trimmed);
            }
        }
    }
    (FALLBACK_TG_API_ID, FALLBACK_TG_API_HASH)
}

/// 解析实际生效的 Telegram API 凭证：用户填写自定义凭证时优先使用，留空时回退至内置默认凭证
pub fn resolve_tg_api_credentials(settings: &AppSettings) -> Result<(i32, String), String> {
    let custom_id = settings.tg_api_id;
    let custom_hash = settings.tg_api_hash.trim();
    if custom_id > 0 && !custom_hash.is_empty() {
        return Ok((custom_id, custom_hash.to_string()));
    }
    if custom_id > 0 || !custom_hash.is_empty() {
        return Err(
            "自定义 Telegram API ID 与 API Hash 需同时填写；若使用内置凭证请将两项都留空"
                .to_string(),
        );
    }
    let (id, hash) = default_tg_api_credentials();
    Ok((id, hash.to_string()))
}

#[derive(Serialize, Deserialize)]
struct PersistedSession {
    home_dc: i32,
    dc_options: HashMap<i32, DcOption>,
    peer_infos: HashMap<PeerId, PeerInfo>,
    updates_state: UpdatesState,
}

impl PersistedSession {
    fn from_data(d: &SessionData) -> Self {
        Self {
            home_dc: d.home_dc,
            dc_options: d.dc_options.clone(),
            peer_infos: d.peer_infos.clone(),
            updates_state: d.updates_state.clone(),
        }
    }

    fn into_data(self) -> SessionData {
        SessionData {
            home_dc: self.home_dc,
            dc_options: self.dc_options,
            peer_infos: self.peer_infos,
            updates_state: self.updates_state,
        }
    }
}

/// 基于本地 JSON 文件的持久化 `grammers_session::Session`（无额外 SQLite/libsql C 依赖）
pub struct TgSessionStore {
    path: PathBuf,
    data: Mutex<SessionData>,
}

#[derive(Debug)]
pub enum TgSessionError {
    Poisoned,
}

impl fmt::Display for TgSessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "telegram session lock poisoned")
    }
}

impl std::error::Error for TgSessionError {}

impl TgSessionStore {
    pub fn open(path: PathBuf) -> Self {
        let loaded = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<PersistedSession>(&raw).ok())
            .map(PersistedSession::into_data)
            .unwrap_or_default();
        Self {
            path,
            data: Mutex::new(loaded),
        }
    }

    pub fn persist(&self) {
        let snapshot = match self.data.lock() {
            Ok(g) => PersistedSession::from_data(&g),
            Err(_) => return,
        };
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&snapshot) {
            let tmp = self.path.with_extension("json.tmp");
            if std::fs::write(&tmp, &json).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            } else {
                let _ = std::fs::write(&self.path, &json);
            }
        }
    }

    pub fn clear(&self) {
        if let Ok(mut g) = self.data.lock() {
            *g = SessionData::default();
        }
        let _ = std::fs::remove_file(&self.path);
    }

    pub fn home_dc_sync(&self) -> i32 {
        self.data.lock().map(|g| g.home_dc).unwrap_or(2)
    }

    pub fn get_cached_peer_ref(&self, peer_id: PeerId) -> Option<PeerRef> {
        let g = self.data.lock().ok()?;
        let info = g.peer_infos.get(&peer_id)?;
        let auth = info.auth()?;
        Some(PeerRef { id: peer_id, auth })
    }

    pub fn has_saved_session(&self) -> bool {
        self.data
            .lock()
            .map(|g| g.dc_options.values().any(|dc| dc.auth_key.is_some()))
            .unwrap_or(false)
    }
}

impl Session for TgSessionStore {
    type Error = TgSessionError;

    fn home_dc_id(&self) -> Result<i32, Self::Error> {
        Ok(self.data.lock().map_err(|_| TgSessionError::Poisoned)?.home_dc)
    }

    fn set_home_dc_id(&self, dc_id: i32) -> BoxFuture<'_, Result<(), Self::Error>> {
        Box::pin(async move {
            self.data.lock().map_err(|_| TgSessionError::Poisoned)?.home_dc = dc_id;
            self.persist();
            Ok(())
        })
    }

    fn dc_option(&self, dc_id: i32) -> Result<Option<DcOption>, Self::Error> {
        Ok(self
            .data
            .lock()
            .map_err(|_| TgSessionError::Poisoned)?
            .dc_options
            .get(&dc_id)
            .cloned())
    }

    fn set_dc_option(&self, dc_option: &DcOption) -> BoxFuture<'_, Result<(), Self::Error>> {
        let dc_option = dc_option.clone();
        Box::pin(async move {
            self.data
                .lock()
                .map_err(|_| TgSessionError::Poisoned)?
                .dc_options
                .insert(dc_option.id, dc_option);
            self.persist();
            Ok(())
        })
    }

    fn peer(&self, peer: PeerId) -> BoxFuture<'_, Result<Option<PeerInfo>, Self::Error>> {
        Box::pin(async move {
            Ok(self
                .data
                .lock()
                .map_err(|_| TgSessionError::Poisoned)?
                .peer_infos
                .get(&peer)
                .cloned())
        })
    }

    fn cache_peer(&self, peer: PeerInfo) -> BoxFuture<'_, Result<(), Self::Error>> {
        Box::pin(async move {
            {
                let mut g = self.data.lock().map_err(|_| TgSessionError::Poisoned)?;
                g.peer_infos
                    .entry(peer.id())
                    .or_insert_with(|| peer.clone())
                    .extend_info(&peer);
            }
            self.persist();
            Ok(())
        })
    }

    fn updates_state(&self) -> BoxFuture<'_, Result<UpdatesState, Self::Error>> {
        Box::pin(async move {
            Ok(self
                .data
                .lock()
                .map_err(|_| TgSessionError::Poisoned)?
                .updates_state
                .clone())
        })
    }

    fn set_update_state(&self, update: UpdateState) -> BoxFuture<'_, Result<(), Self::Error>> {
        Box::pin(async move {
            {
                let mut data = self.data.lock().map_err(|_| TgSessionError::Poisoned)?;
                match update {
                    UpdateState::All(updates_state) => data.updates_state = updates_state,
                    UpdateState::Primary { pts, date, seq } => {
                        data.updates_state.pts = pts;
                        data.updates_state.date = date;
                        data.updates_state.seq = seq;
                    }
                    UpdateState::Secondary { qts } => data.updates_state.qts = qts,
                    UpdateState::Channel { id, pts } => {
                        data.updates_state.channels.retain(|c| c.id != id);
                        data.updates_state.channels.push(ChannelState { id, pts });
                    }
                }
            }
            self.persist();
            Ok(())
        })
    }
}

/// 解析后的 Telegram 消息链接目标（支持公开频道、私有/受限频道、任意对话 ID、收藏夹与范围批量）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TgPeerTarget {
    Username(String),
    PrivateChannel(i64),
    DialogId(i64),
    SelfUser,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TgLinkTarget {
    pub peer: TgPeerTarget,
    pub message_id: i32,
    pub canonical_url: String,
}

/// 解析对话目标输入（支持 "me" / "@username" / "https://t.me/channel" / "https://t.me/c/123" / Bot API 数字 ID）
pub fn parse_peer_spec(raw: &str) -> Result<TgPeerTarget, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("目标对话不能为空".to_string());
    }
    if trimmed.eq_ignore_ascii_case("me")
        || trimmed.eq_ignore_ascii_case("saved")
        || trimmed == "收藏夹"
    {
        return Ok(TgPeerTarget::SelfUser);
    }

    if let Ok(num) = trimmed.parse::<i64>() {
        if PeerId::from_bot_api_dialog_id(num).is_some() {
            return Ok(TgPeerTarget::DialogId(num));
        }
        if num > 0 {
            return Ok(TgPeerTarget::PrivateChannel(num));
        }
        return Err(format!("无效的 Telegram 对话 ID: {trimmed}"));
    }

    let normalized = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.starts_with("t.me/") || trimmed.starts_with("telegram.me/") {
        format!("https://{trimmed}")
    } else {
        let handle = trimmed.trim_start_matches('@');
        if !handle.is_empty() && handle.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Ok(TgPeerTarget::Username(handle.to_string()));
        }
        return Err(format!("无法识别的 Telegram 对话标识: {trimmed}"));
    };

    let parsed = url::Url::parse(&normalized).map_err(|_| format!("无效链接: {trimmed}"))?;
    let segs: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();

    if segs.first().is_some_and(|s| s.eq_ignore_ascii_case("c")) && segs.len() >= 2 {
        if let Ok(cid) = segs[1].parse::<i64>() {
            return Ok(TgPeerTarget::PrivateChannel(cid));
        }
    }
    if segs.first().is_some_and(|s| s.eq_ignore_ascii_case("s")) && segs.len() >= 2 {
        return Ok(TgPeerTarget::Username(
            segs[1].trim_start_matches('@').to_string(),
        ));
    }
    if let Some(first) = segs.first() {
        let u = first.trim_start_matches('@');
        if !u.is_empty() && !u.starts_with('+') {
            return Ok(TgPeerTarget::Username(u.to_string()));
        }
    }
    Err(format!("无法从链接解析 Telegram 对话: {trimmed}"))
}

/// 解析单条或多条 Telegram 链接：
/// - `https://t.me/<username>/<msg_id>` 或 `https://t.me/s/<username>/<msg_id>`
/// - `https://t.me/<username>/<topic_id>/<msg_id>`
/// - `https://t.me/c/<channel_id>/<msg_id>` 或 `https://t.me/c/<channel_id>/<topic_id>/<msg_id>`
/// - `tg://peer/<bot_api_dialog_id|me>/<msg_id>`（内部通用对话链接，兼容收藏夹、私聊与基础群组）
/// - 支持范围：`https://t.me/c/123456/100-105`（单次上限展开 50 条）
pub fn parse_tg_links(raw_input: &str) -> Vec<TgLinkTarget> {
    let mut results = Vec::new();
    let mut seen = HashSet::new();

    for token in raw_input.split_whitespace() {
        let cleaned = token
            .trim()
            .trim_matches(|c| matches!(c, ',' | ';' | '"' | '\''));
        if cleaned.is_empty() {
            continue;
        }

        // 支持内部通用对话链接：tg://peer/<bot_api_id|me>/<msg_id>
        if let Some(rest) = cleaned.strip_prefix("tg://peer/") {
            let clean_rest = rest.split(['?', '#']).next().unwrap_or("");
            let parts: Vec<&str> = clean_rest.split('/').filter(|s| !s.is_empty()).collect();
            if parts.len() >= 2 {
                let peer = if parts[0].eq_ignore_ascii_case("me") {
                    Some(TgPeerTarget::SelfUser)
                } else {
                    parts[0].parse::<i64>().ok().map(TgPeerTarget::DialogId)
                };
                if let Some(peer) = peer {
                    for msg_id in expand_message_ids(parts[1]) {
                        let canonical_url = match &peer {
                            TgPeerTarget::SelfUser => format!("tg://peer/me/{msg_id}"),
                            TgPeerTarget::DialogId(id) => format!("tg://peer/{id}/{msg_id}"),
                            _ => unreachable!(),
                        };
                        if seen.insert(canonical_url.clone()) {
                            results.push(TgLinkTarget {
                                peer: peer.clone(),
                                message_id: msg_id,
                                canonical_url,
                            });
                        }
                    }
                }
            }
            continue;
        }

        let normalized = if cleaned.starts_with("http://") || cleaned.starts_with("https://") {
            cleaned.to_string()
        } else if cleaned.starts_with("t.me/") || cleaned.starts_with("telegram.me/") {
            format!("https://{cleaned}")
        } else {
            continue;
        };

        let Ok(parsed) = url::Url::parse(&normalized) else {
            continue;
        };
        let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
        if !matches!(host.as_str(), "t.me" | "telegram.me" | "telegram.dog") {
            continue;
        }

        let segs: Vec<&str> = parsed
            .path_segments()
            .map(|s| s.filter(|p| !p.is_empty()).collect())
            .unwrap_or_default();

        if segs.len() < 2 {
            continue;
        }

        let (peer, msg_spec) = if segs[0].eq_ignore_ascii_case("c") && segs.len() >= 3 {
            let Ok(cid) = segs[1].parse::<i64>() else {
                continue;
            };
            let msg_part = if segs.len() >= 4 { segs[3] } else { segs[2] };
            (TgPeerTarget::PrivateChannel(cid), msg_part)
        } else if segs[0].eq_ignore_ascii_case("s") && segs.len() >= 3 {
            let username = segs[1].trim_start_matches('@').to_string();
            let msg_part = if segs.len() >= 4 { segs[3] } else { segs[2] };
            (TgPeerTarget::Username(username), msg_part)
        } else {
            let username = segs[0].trim_start_matches('@').to_string();
            if username.is_empty() || username.starts_with('+') {
                continue;
            }
            let msg_part = if segs.len() >= 3 { segs[2] } else { segs[1] };
            (TgPeerTarget::Username(username), msg_part)
        };

        for msg_id in expand_message_ids(msg_spec) {
            let canonical_url = match &peer {
                TgPeerTarget::Username(u) => format!("https://t.me/{u}/{msg_id}"),
                TgPeerTarget::PrivateChannel(cid) => format!("https://t.me/c/{cid}/{msg_id}"),
                TgPeerTarget::DialogId(id) => format!("tg://peer/{id}/{msg_id}"),
                TgPeerTarget::SelfUser => format!("tg://peer/me/{msg_id}"),
            };
            if seen.insert(canonical_url.clone()) {
                results.push(TgLinkTarget {
                    peer: peer.clone(),
                    message_id: msg_id,
                    canonical_url,
                });
            }
        }
    }

    results
}

fn expand_message_ids(spec: &str) -> Vec<i32> {
    if let Some((a, b)) = spec.split_once('-') {
        if let (Ok(start), Ok(end)) = (a.parse::<i32>(), b.parse::<i32>()) {
            if start > 0 && end >= start {
                let capped_end = end.min(start.saturating_add(49));
                return (start..=capped_end).collect();
            }
        }
    }
    if let Ok(id) = spec.parse::<i32>() {
        if id > 0 {
            return vec![id];
        }
    }
    Vec::new()
}

/// 生成 512KB 对齐的 Telegram 多线程分片（保证每一片起点均为 512KB 整数倍，完全符合 MTProto 要求）
pub fn build_tg_aligned_segments(total_size: u64, threads: u32) -> Vec<SegmentState> {
    if total_size == 0 {
        return Vec::new();
    }
    let total_chunks = total_size.div_ceil(TG_CHUNK_SIZE);
    let worker_count = (threads.clamp(1, 16) as u64).min(total_chunks.max(1));
    let chunks_per_worker = total_chunks.div_ceil(worker_count);

    let mut segments = Vec::with_capacity(worker_count as usize);
    for i in 0..worker_count {
        let start_chunk = i * chunks_per_worker;
        if start_chunk >= total_chunks {
            break;
        }
        let end_chunk = ((i + 1) * chunks_per_worker).min(total_chunks);
        let start = start_chunk * TG_CHUNK_SIZE;
        let end = (end_chunk * TG_CHUNK_SIZE).min(total_size).saturating_sub(1);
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

/// 活跃多 DC 并发连接池（主 Client 控制面 + N 条并行数据面 SenderPoolHandle）
struct TgRuntime {
    api_id: i32,
    api_hash: String,
    proxy_url: String,
    pool_size: u32,
    client: Client,
    primary_handle: SenderPoolHandle,
    /// 数据面并发连接池（支持同一 DC 多 TCP/MTProto 连接并行拉取 512KB 块）
    worker_handles: Vec<SenderPoolHandle>,
    rr_cursor: AtomicUsize,
    /// 已完成跨 DC 授权拷贝（`exportAuthorization` -> `importAuthorization`）的 DC 集合
    authorized_dcs: AsyncMutex<HashSet<i32>>,
    /// 复用的 Takeout 会话 ID（防限流）
    takeout_id: AsyncMutex<Option<i64>>,
}

impl TgRuntime {
    fn build_conn_params(proxy_url: &str) -> ConnectionParams {
        let proxy = proxy_url.trim();
        let mut params = ConnectionParams {
            device_model: "TurboLane Desktop".to_string(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            ..Default::default()
        };
        if !proxy.is_empty() {
            params.proxy_url = Some(proxy.to_string());
        }
        params
    }

    fn spawn(
        session: Arc<TgSessionStore>,
        api_id: i32,
        api_hash: String,
        proxy_url: String,
        pool_size: u32,
    ) -> Arc<Self> {
        let pool_size = pool_size.clamp(1, 8);
        let primary_pool =
            SenderPool::with_configuration(session.clone(), api_id, Self::build_conn_params(&proxy_url));
        let primary_handle = primary_pool.handle.thin.clone();
        let client = Client::new(primary_pool.handle);
        let primary_runner = primary_pool.runner;
        let mut primary_updates = primary_pool.updates;

        // 驱动主连接池 I/O 循环，并清空未消费 updates 防止背压
        spawn_on_runtime(async move {
            primary_runner.run().await;
        });
        spawn_on_runtime(async move {
            while primary_updates.recv().await.is_some() {}
        });

        let mut worker_handles = Vec::with_capacity(pool_size as usize);
        worker_handles.push(primary_handle.clone());

        // 创建额外的并行数据面 SenderPool（共享持久化后的 TgSessionStore，每个连接拥有独立 TCP 通道）
        for _ in 1..pool_size {
            let wp = SenderPool::with_configuration(
                session.clone(),
                api_id,
                Self::build_conn_params(&proxy_url),
            );
            let wh = wp.handle.thin.clone();
            let wr = wp.runner;
            let mut wu = wp.updates;
            spawn_on_runtime(async move {
                wr.run().await;
            });
            spawn_on_runtime(async move {
                while wu.recv().await.is_some() {}
            });
            worker_handles.push(wh);
        }

        let mut auth_set = HashSet::new();
        auth_set.insert(session.home_dc_sync());

        Arc::new(Self {
            api_id,
            api_hash,
            proxy_url,
            pool_size,
            client,
            primary_handle,
            worker_handles,
            rr_cursor: AtomicUsize::new(0),
            authorized_dcs: AsyncMutex::new(auth_set),
            takeout_id: AsyncMutex::new(None),
        })
    }

    fn next_worker_handle(&self) -> SenderPoolHandle {
        let idx = self.rr_cursor.fetch_add(1, Ordering::Relaxed) % self.worker_handles.len();
        self.worker_handles[idx].clone()
    }

    fn shutdown(&self) {
        self.primary_handle.quit();
        for h in &self.worker_handles {
            h.quit();
        }
    }

    /// 跨 DC 授权：当目标文件位于非 Home DC 时，执行 `auth.exportAuthorization` + `auth.importAuthorization`
    async fn ensure_dc_authorized(&self, target_dc: i32, session: &TgSessionStore) -> Result<(), String> {
        let home_dc = session.home_dc_sync();
        if target_dc == home_dc {
            return Ok(());
        }
        let mut guard = self.authorized_dcs.lock().await;
        if guard.contains(&target_dc) {
            return Ok(());
        }

        let tl::enums::auth::ExportedAuthorization::Authorization(exported) = self
            .client
            .invoke(&tl::functions::auth::ExportAuthorization { dc_id: target_dc })
            .await
            .map_err(|e| format!("跨 DC ({target_dc}) 导出授权失败: {e}"))?;

        self.primary_handle
            .invoke_in_dc(
                target_dc,
                &tl::functions::auth::ImportAuthorization {
                    id: exported.id,
                    bytes: exported.bytes,
                },
            )
            .await
            .map_err(|e| format!("跨 DC ({target_dc}) 导入授权失败: {e}"))?;

        guard.insert(target_dc);
        Ok(())
    }

    /// 懒初始化 Takeout 会话（可显著缓解批量/大文件下载时的限流与 FLOOD_WAIT）
    async fn get_or_init_takeout(&self) -> Option<i64> {
        let mut guard = self.takeout_id.lock().await;
        if let Some(id) = *guard {
            return Some(id);
        }
        let req = tl::functions::account::InitTakeoutSession {
            contacts: false,
            message_users: false,
            message_chats: false,
            message_megagroups: true,
            message_channels: true,
            files: true,
            file_max_size: Some(4000 * 1024 * 1024),
        };
        match self.client.invoke(&req).await {
            Ok(tl::enums::account::Takeout::Takeout(t)) => {
                *guard = Some(t.id);
                Some(t.id)
            }
            Err(_) => {
                // 若返回 TAKEOUT_INIT_DELAY 等限制，自动降级为标准下载，不影响正常使用
                None
            }
        }
    }

    async fn invalidate_takeout(&self) {
        let mut guard = self.takeout_id.lock().await;
        *guard = None;
    }
}

fn spawn_on_runtime<F>(fut: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(fut);
    } else {
        tauri::async_runtime::spawn(fut);
    }
}

/// 解析出的可下载 Telegram 媒体元信息
#[derive(Debug, Clone)]
pub struct ResolvedTgMedia {
    pub canonical_url: String,
    pub peer_ref: PeerRef,
    pub message_id: i32,
    pub filename: String,
    pub media_type: String,
    pub date: i64,
    pub peer_label: String,
    pub total_size: u64,
    pub dc_id: i32,
    pub location: tl::enums::InputFileLocation,
}

/// 纯 Rust Telegram MTProto 引擎（阶段 1–3）：
/// - 扫码/手机号/2FA 登录 + SOCKS5 代理 + 多 DC 并发池 + Takeout 防限流
/// - 公开/私有/受限频道/收藏夹下载 + 512KB 多线程分片直通 `BufferPool` & `DiskIoEngine`
/// - 对话列表浏览 + 多维媒体扫描过滤 + 多格式批量导出
/// - 断点转发持久化 + 规则路由自动分流 + 512KB 多连接并发大文件上传 + 自定义文件名模板
pub struct TgEngine {
    session: Arc<TgSessionStore>,
    runtime: AsyncMutex<Option<Arc<TgRuntime>>>,
    pending_phone_token: AsyncMutex<Option<LoginToken>>,
    pending_password_token: AsyncMutex<Option<PasswordToken>>,
    download_semaphore: Arc<Semaphore>,
    upload_semaphore: Arc<Semaphore>,
    preview_cache: Mutex<HashMap<(i64, i32), TelegramMediaPreview>>,
    buffer_pool: BufferPool,
    rate_limiter: RateLimiter,
    db: Database,
}

impl TgEngine {
    pub fn new(
        session_path: PathBuf,
        buffer_pool: BufferPool,
        rate_limiter: RateLimiter,
        db: Database,
    ) -> Self {
        Self {
            session: Arc::new(TgSessionStore::open(session_path)),
            runtime: AsyncMutex::new(None),
            pending_phone_token: AsyncMutex::new(None),
            pending_password_token: AsyncMutex::new(None),
            download_semaphore: Arc::new(Semaphore::new(3)),
            upload_semaphore: Arc::new(Semaphore::new(2)),
            preview_cache: Mutex::new(HashMap::new()),
            buffer_pool,
            rate_limiter,
            db,
        }
    }

    /// 确保已按最新配置（`api_id` / `api_hash` / `proxy_url` / `dc_pool_size`）建立连接池
    async fn ensure_runtime(&self, settings: &AppSettings) -> Result<Arc<TgRuntime>, String> {
        let (api_id, api_hash) = resolve_tg_api_credentials(settings)?;

        let proxy = settings.tg_proxy_url.trim().to_string();
        if !proxy.is_empty() && !proxy.to_ascii_lowercase().starts_with("socks5://") {
            return Err("Telegram 代理地址请使用 socks5://host:port 或 socks5://user:pass@host:port 格式".to_string());
        }

        let pool_size = settings.tg_dc_pool_size.clamp(1, 8);
        let mut guard = self.runtime.lock().await;
        if let Some(rt) = guard.as_ref() {
            if rt.api_id == api_id
                && rt.api_hash == api_hash
                && rt.proxy_url == proxy
                && rt.pool_size == pool_size
            {
                return Ok(rt.clone());
            }
            rt.shutdown();
        }

        let rt = TgRuntime::spawn(
            self.session.clone(),
            api_id,
            api_hash,
            proxy,
            pool_size,
        );
        *guard = Some(rt.clone());
        Ok(rt)
    }

    pub async fn reset_runtime(&self) {
        let mut guard = self.runtime.lock().await;
        if let Some(rt) = guard.take() {
            rt.shutdown();
        }
    }

    /// 查询当前 Telegram 登录与连接池状态
    pub async fn get_status(&self, settings: &AppSettings) -> TelegramStatus {
        let configured = resolve_tg_api_credentials(settings).is_ok();
        let base = TelegramStatus {
            configured,
            connected: false,
            authorized: false,
            user_id: None,
            username: None,
            display_name: None,
            phone: None,
            home_dc: self.session.home_dc_sync(),
            pool_size: settings.tg_dc_pool_size.clamp(1, 8),
            proxy_url: settings.tg_proxy_url.clone(),
            use_takeout: settings.tg_use_takeout,
        };

        if !configured {
            return base;
        }

        // 未曾登录过且当前无活跃连接池时，不主动在启动阶段建立 MTProto 网络握手
        //（避免尚未登录或尚未配置代理的用户启动时无谓等待超时）
        let has_active_runtime = self.runtime.lock().await.is_some();
        if !has_active_runtime && !self.session.has_saved_session() {
            return base;
        }

        let Ok(rt) = self.ensure_runtime(settings).await else {
            return base;
        };

        match tokio::time::timeout(Duration::from_secs(12), rt.client.is_authorized()).await {
            Ok(Ok(true)) => {
                let mut status = base;
                status.connected = true;
                status.authorized = true;
                status.home_dc = self.session.home_dc_sync();
                if let Ok(me) = rt.client.get_me().await {
                    status.user_id = Some(me.id().bare_id_unchecked());
                    status.username = me.username().map(|s| s.to_string());
                    status.phone = me.phone().map(|s| s.to_string());
                    let full = [me.first_name(), me.last_name()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" ");
                    status.display_name = if full.is_empty() {
                        status.username.clone()
                    } else {
                        Some(full)
                    };
                }
                status
            }
            Ok(Ok(false)) => {
                let mut status = base;
                status.connected = true;
                status
            }
            _ => base,
        }
    }

    /// 发起或轮询 Telegram 二维码扫码登录（支持 DC 迁移与 2FA 密码自动衔接）
    pub async fn poll_qr_login(&self, settings: &AppSettings) -> Result<TelegramQrLoginState, String> {
        let rt = self.ensure_runtime(settings).await?;

        if rt.client.is_authorized().await.unwrap_or(false) {
            let acc = self.get_status(settings).await;
            return Ok(TelegramQrLoginState {
                status: "authorized".to_string(),
                qr_svg: None,
                qr_url: None,
                expires_at: None,
                password_hint: None,
                account: Some(acc),
            });
        }

        let req = tl::functions::auth::ExportLoginToken {
            api_id: rt.api_id,
            api_hash: rt.api_hash.clone(),
            except_ids: Vec::new(),
        };

        let token_resp = match rt.client.invoke(&req).await {
            Ok(r) => r,
            Err(InvocationError::Rpc(err)) if err.name == "SESSION_PASSWORD_NEEDED" => {
                return self.handle_qr_password_needed(&rt).await;
            }
            Err(e) => return Err(format!("获取扫码登录令牌失败: {e}")),
        };

        match token_resp {
            tl::enums::auth::LoginToken::Token(tok) => {
                let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&tok.token);
                let qr_url = format!("tg://login?token={b64}");
                let qr_svg = render_qr_svg(&qr_url)?;
                Ok(TelegramQrLoginState {
                    status: "pending".to_string(),
                    qr_svg: Some(qr_svg),
                    qr_url: Some(qr_url),
                    expires_at: Some(tok.expires),
                    password_hint: None,
                    account: None,
                })
            }
            tl::enums::auth::LoginToken::MigrateTo(mig) => {
                let old_dc = self.session.home_dc_sync();
                rt.primary_handle.disconnect_from_dc(old_dc);
                self.session
                    .set_home_dc_id(mig.dc_id)
                    .await
                    .map_err(|e| e.to_string())?;

                let import_req = tl::functions::auth::ImportLoginToken { token: mig.token };
                match rt.client.invoke(&import_req).await {
                    Ok(tl::enums::auth::LoginToken::Success(_)) => {
                        self.session.persist();
                        let acc = self.get_status(settings).await;
                        Ok(TelegramQrLoginState {
                            status: "authorized".to_string(),
                            qr_svg: None,
                            qr_url: None,
                            expires_at: None,
                            password_hint: None,
                            account: Some(acc),
                        })
                    }
                    Ok(_) => Ok(TelegramQrLoginState {
                        status: "pending".to_string(),
                        qr_svg: None,
                        qr_url: None,
                        expires_at: None,
                        password_hint: None,
                        account: None,
                    }),
                    Err(InvocationError::Rpc(err)) if err.name == "SESSION_PASSWORD_NEEDED" => {
                        self.handle_qr_password_needed(&rt).await
                    }
                    Err(e) => Err(format!("扫码迁移 DC ({}) 失败: {e}", mig.dc_id)),
                }
            }
            tl::enums::auth::LoginToken::Success(_) => {
                self.session.persist();
                let acc = self.get_status(settings).await;
                Ok(TelegramQrLoginState {
                    status: "authorized".to_string(),
                    qr_svg: None,
                    qr_url: None,
                    expires_at: None,
                    password_hint: None,
                    account: Some(acc),
                })
            }
        }
    }

    async fn handle_qr_password_needed(
        &self,
        rt: &TgRuntime,
    ) -> Result<TelegramQrLoginState, String> {
        let pwd: tl::types::account::Password = rt
            .client
            .invoke(&tl::functions::account::GetPassword {})
            .await
            .map_err(|e| format!("拉取 2FA 密码参数失败: {e}"))?
            .into();
        let hint = pwd.hint.clone();
        *self.pending_password_token.lock().await = Some(PasswordToken::new(pwd));
        Ok(TelegramQrLoginState {
            status: "password_required".to_string(),
            qr_svg: None,
            qr_url: None,
            expires_at: None,
            password_hint: hint,
            account: None,
        })
    }

    /// 手机号登录第 1 步：发送验证码
    pub async fn request_phone_code(
        &self,
        settings: &AppSettings,
        phone: &str,
    ) -> Result<TelegramAuthStepResult, String> {
        let rt = self.ensure_runtime(settings).await?;
        let token = rt
            .client
            .request_login_code(phone.trim(), &rt.api_hash)
            .await
            .map_err(|e| format!("发送登录验证码失败: {e}"))?;
        *self.pending_phone_token.lock().await = Some(token);
        Ok(TelegramAuthStepResult {
            status: "code_sent".to_string(),
            password_hint: None,
            account: None,
        })
    }

    /// 手机号登录第 2 步：提交验证码（如开启 2FA 将返回 `password_required`）
    pub async fn submit_phone_code(
        &self,
        settings: &AppSettings,
        code: &str,
    ) -> Result<TelegramAuthStepResult, String> {
        let rt = self.ensure_runtime(settings).await?;
        let token = self
            .pending_phone_token
            .lock()
            .await
            .take()
            .ok_or_else(|| "请先获取登录验证码".to_string())?;

        match rt.client.sign_in(&token, code.trim()).await {
            Ok(_) => {
                self.session.persist();
                let acc = self.get_status(settings).await;
                Ok(TelegramAuthStepResult {
                    status: "authorized".to_string(),
                    password_hint: None,
                    account: Some(acc),
                })
            }
            Err(grammers_client::SignInError::PasswordRequired(pwd_token)) => {
                let hint = pwd_token.hint().map(|s| s.to_string());
                *self.pending_password_token.lock().await = Some(pwd_token);
                Ok(TelegramAuthStepResult {
                    status: "password_required".to_string(),
                    password_hint: hint,
                    account: None,
                })
            }
            Err(e) => {
                // 验证码错误时保留 token 便于用户重试
                *self.pending_phone_token.lock().await = Some(token);
                Err(format!("验证码校验失败: {e}"))
            }
        }
    }

    /// 2FA 两步验证密码提交（同时服务于扫码登录与手机号登录）
    pub async fn submit_2fa_password(
        &self,
        settings: &AppSettings,
        password: &str,
    ) -> Result<TelegramAuthStepResult, String> {
        let rt = self.ensure_runtime(settings).await?;
        let pwd_token = self
            .pending_password_token
            .lock()
            .await
            .take()
            .ok_or_else(|| "当前没有待验证的 2FA 会话".to_string())?;

        match rt.client.check_password(pwd_token, password).await {
            Ok(_) => {
                self.session.persist();
                let acc = self.get_status(settings).await;
                Ok(TelegramAuthStepResult {
                    status: "authorized".to_string(),
                    password_hint: None,
                    account: Some(acc),
                })
            }
            Err(grammers_client::SignInError::InvalidPassword(retry_token)) => {
                *self.pending_password_token.lock().await = Some(retry_token);
                Err("2FA 两步验证密码错误，请重试".to_string())
            }
            Err(e) => Err(format!("2FA 校验失败: {e}")),
        }
    }

    /// 退出 Telegram 登录并清除本地会话
    pub async fn logout(&self) -> Result<(), String> {
        let rt_opt = self.runtime.lock().await.take();
        if let Some(rt) = rt_opt {
            let _ = rt.client.sign_out().await;
            rt.shutdown();
        }
        *self.pending_phone_token.lock().await = None;
        *self.pending_password_token.lock().await = None;
        if let Ok(mut cache) = self.preview_cache.lock() {
            cache.clear();
        }
        self.session.clear();
        Ok(())
    }

    /// 解析单条 Telegram 消息链接为可下载媒体列表（支持公开频道、私有/受限频道及相册组自动展开）
    pub async fn resolve_link_media(
        &self,
        settings: &AppSettings,
        target: &TgLinkTarget,
        expand_album: bool,
    ) -> Result<Vec<ResolvedTgMedia>, String> {
        let rt = self.ensure_runtime(settings).await?;
        if !rt.client.is_authorized().await.unwrap_or(false) {
            return Err("Telegram 尚未登录，请先在「Telegram 账号」中扫码或手机号登录".to_string());
        }

        let peer_ref = self.resolve_peer_ref(&rt.client, &target.peer).await?;
        let msgs = rt
            .client
            .get_messages_by_id(peer_ref, &[target.message_id])
            .await
            .map_err(|e| format!("获取消息 #{} 失败: {e}", target.message_id))?;

        let root_msg = msgs
            .into_iter()
            .flatten()
            .next()
            .ok_or_else(|| format!("未找到消息 #{}（请确认账号已加入该频道/群组）", target.message_id))?;

        let mut candidate_msgs = vec![root_msg.clone()];

        // 若该消息属于相册组（grouped_id），自动展开同组相邻媒体
        if expand_album {
            if let Some(gid) = root_msg.grouped_id() {
                let start_id = (target.message_id - 9).max(1);
                let ids: Vec<i32> = (start_id..=(target.message_id + 9))
                    .filter(|&id| id != target.message_id)
                    .collect();
                if let Ok(neighbors) = rt.client.get_messages_by_id(peer_ref, &ids).await {
                    for m in neighbors.into_iter().flatten() {
                        if m.grouped_id() == Some(gid) {
                            candidate_msgs.push(m);
                        }
                    }
                    candidate_msgs.sort_by_key(|m| m.id());
                }
            }
        }

        let home_dc = self.session.home_dc_sync();
        let mut resolved = Vec::new();
        for msg in candidate_msgs {
            if let Some(item) = extract_media_from_message(&target.peer, peer_ref, &msg, home_dc) {
                resolved.push(item);
            }
        }

        if resolved.is_empty() {
            return Err(format!("消息 #{} 不包含可下载的文档/视频/图片媒体", target.message_id));
        }

        Ok(resolved)
    }

    /// 拉取当前账号对话列表（收藏夹 / 公开与私有频道 / 超级群 / 普通群 / 私聊 / 机器人）
    pub async fn list_dialogs(
        &self,
        settings: &AppSettings,
        limit: usize,
    ) -> Result<Vec<TelegramDialogItem>, String> {
        let rt = self.ensure_runtime(settings).await?;
        if !rt.client.is_authorized().await.unwrap_or(false) {
            return Err("Telegram 尚未登录，请先扫码或手机号登录".to_string());
        }

        let max_items = limit.clamp(1, 500);
        let mut dialogs = rt.client.iter_dialogs();
        let mut items = Vec::new();
        let mut seen = HashSet::new();

        while items.len() < max_items {
            let Some(dialog) = dialogs
                .next()
                .await
                .map_err(|e| format!("拉取 Telegram 对话列表失败: {e}"))?
            else {
                break;
            };

            let peer = dialog.peer();
            let pid = peer.id();
            let bot_api_id = pid.bot_api_dialog_id_unchecked();
            if !seen.insert(bot_api_id) {
                continue;
            }
            let bare_id = pid.bare_id_unchecked();
            let unread_count = match &dialog.raw {
                tl::enums::Dialog::Dialog(d) => d.unread_count,
                _ => 0,
            };

            let (dialog_kind, title, username, restricted) = describe_peer(peer);
            items.push(TelegramDialogItem {
                peer_id: bot_api_id,
                bare_id,
                dialog_kind,
                title,
                username,
                unread_count,
                restricted,
            });
        }

        // 若收藏夹尚未出现在前列，主动补一条置顶入口方便快速浏览与转发
        if let Ok(me) = rt.client.get_me().await {
            let my_id = me.id().bot_api_dialog_id_unchecked();
            if !seen.contains(&my_id) {
                items.insert(
                    0,
                    TelegramDialogItem {
                        peer_id: my_id,
                        bare_id: me.id().bare_id_unchecked(),
                        dialog_kind: "saved".to_string(),
                        title: "收藏夹 (Saved Messages)".to_string(),
                        username: me.username().map(|s| s.to_string()),
                        unread_count: 0,
                        restricted: false,
                    },
                );
            }
        }

        Ok(items)
    }

    /// 扫描指定频道/群组/私聊/收藏夹中的媒体消息，支持多维度过滤与分页游标
    pub async fn scan_chat_media(
        &self,
        settings: &AppSettings,
        filter: &TelegramScanFilter,
    ) -> Result<TelegramScanResult, String> {
        let rt = self.ensure_runtime(settings).await?;
        if !rt.client.is_authorized().await.unwrap_or(false) {
            return Err("Telegram 尚未登录，请先扫码或手机号登录".to_string());
        }

        let target = if let Some(pid) = filter.peer_id {
            TgPeerTarget::DialogId(pid)
        } else if let Some(raw) = filter.chat_input.as_deref().filter(|s| !s.trim().is_empty()) {
            parse_peer_spec(raw)?
        } else {
            return Err("请选择一个对话或输入频道 @username / 链接".to_string());
        };

        let (peer_ref, peer_title, peer_username, peer_restricted) =
            self.resolve_peer_with_meta(&rt.client, &target).await?;
        let bot_api_id = peer_ref.id.bot_api_dialog_id_unchecked();
        let bare_id = peer_ref.id.bare_id_unchecked();
        let home_dc = self.session.home_dc_sync();

        let target_limit = filter.limit.unwrap_or(60).clamp(1, 300);
        let max_scan_msgs = (target_limit * 12).clamp(200, 3000);

        let mut iter = rt.client.iter_messages(peer_ref);
        if let Some(oid) = filter.offset_id {
            if oid > 0 {
                iter = iter.offset_id(oid);
            }
        }

        let mut items = Vec::new();
        let mut scanned_messages = 0usize;
        let mut last_msg_id: Option<i32> = None;
        let mut reached_end = false;

        while items.len() < target_limit && scanned_messages < max_scan_msgs {
            let next_msg = match iter.next().await {
                Ok(Some(m)) => m,
                Ok(None) => {
                    reached_end = true;
                    break;
                }
                Err(InvocationError::Rpc(err)) if err.name == "FLOOD_WAIT" => {
                    let wait = err.value.unwrap_or(3).min(20) as u64;
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                    continue;
                }
                Err(e) => {
                    if items.is_empty() {
                        return Err(format!("扫描对话媒体失败: {e}"));
                    }
                    break;
                }
            };

            scanned_messages += 1;
            last_msg_id = Some(next_msg.id());

            let msg_date = next_msg.date().as_second();
            if let Some(date_to) = filter.date_to {
                if msg_date > date_to {
                    continue;
                }
            }
            if let Some(date_from) = filter.date_from {
                if msg_date < date_from {
                    reached_end = true;
                    break;
                }
            }

            let Some(scanned) = extract_scanned_media(
                &next_msg,
                peer_ref.id,
                bot_api_id,
                bare_id,
                peer_username.as_deref(),
                peer_restricted,
                home_dc,
            ) else {
                continue;
            };

            if matches_scan_filter(&scanned, filter) {
                items.push(scanned);
            }
        }

        let has_more = !reached_end && last_msg_id.is_some();
        Ok(TelegramScanResult {
            peer_id: bot_api_id,
            peer_title,
            peer_username,
            restricted: peer_restricted,
            items,
            scanned_messages,
            next_offset_id: if has_more { last_msg_id } else { None },
            has_more,
        })
    }

    /// 按需拉取指定消息文件的预览内容（原图/高清缩略图、短视频、音频/语音或文本片段），内置内存缓存避免重复请求
    pub async fn fetch_media_preview(
        &self,
        settings: &AppSettings,
        peer_id: i64,
        msg_id: i32,
    ) -> Result<TelegramMediaPreview, String> {
        if let Ok(cache) = self.preview_cache.lock() {
            if let Some(hit) = cache.get(&(peer_id, msg_id)) {
                return Ok(hit.clone());
            }
        }

        let rt = self.ensure_runtime(settings).await?;
        if !rt.client.is_authorized().await.unwrap_or(false) {
            return Err("Telegram 尚未登录，请先扫码或手机号登录".to_string());
        }

        let peer_ref = self
            .resolve_peer_ref(&rt.client, &TgPeerTarget::DialogId(peer_id))
            .await?;
        let msgs = rt
            .client
            .get_messages_by_id(peer_ref, &[msg_id])
            .await
            .map_err(|e| format!("拉取消息 #{msg_id} 失败: {e}"))?;
        let msg = msgs
            .into_iter()
            .flatten()
            .next()
            .ok_or_else(|| format!("消息 #{msg_id} 不存在或无权访问"))?;
        let media = msg
            .media()
            .ok_or_else(|| format!("消息 #{msg_id} 不包含可预览的媒体文件"))?;

        let home_dc = self.session.home_dc_sync();
        let dc_id = media.dc_id().unwrap_or(home_dc).max(1);
        let size = media.size().unwrap_or(0) as u64;
        let (width, height, duration) = extract_media_dimensions(&media);
        let inline_thumb = extract_inline_thumbnail(&media);

        const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
        const MAX_AV_BYTES: usize = 10 * 1024 * 1024;
        const MAX_TEXT_BYTES: usize = 128 * 1024;
        const MAX_THUMB_BYTES: usize = 1024 * 1024;

        let preview = match &media {
            Media::Photo(photo) => {
                let mut fetched: Option<(Vec<u8>, bool)> = None;
                if let Some(loc) = photo.to_raw_input_location() {
                    if let Ok(bytes) = self
                        .fetch_bytes_from_location(&rt, settings, dc_id, loc, MAX_IMAGE_BYTES)
                        .await
                    {
                        if !bytes.is_empty() {
                            fetched = Some((bytes, false));
                        }
                    }
                }
                if fetched.is_none() {
                    if let Some(thumb) = pick_best_downloadable_thumb(&photo.thumbs()) {
                        if let Some(loc) = thumb.to_raw_input_location() {
                            if let Ok(bytes) = self
                                .fetch_bytes_from_location(
                                    &rt,
                                    settings,
                                    dc_id,
                                    loc,
                                    MAX_THUMB_BYTES,
                                )
                                .await
                            {
                                if !bytes.is_empty() {
                                    fetched = Some((bytes, true));
                                }
                            }
                        }
                    }
                }

                match fetched {
                    Some((bytes, is_thumb)) => TelegramMediaPreview {
                        peer_id,
                        msg_id,
                        preview_kind: "image".to_string(),
                        mime_type: "image/jpeg".to_string(),
                        data_url: Some(encode_data_url("image/jpeg", &bytes)),
                        text_content: None,
                        is_thumbnail: is_thumb,
                        truncated: false,
                        width,
                        height,
                        duration,
                        size,
                        note: None,
                    },
                    None => TelegramMediaPreview {
                        peer_id,
                        msg_id,
                        preview_kind: if inline_thumb.is_some() {
                            "image".to_string()
                        } else {
                            "metadata".to_string()
                        },
                        mime_type: "image/jpeg".to_string(),
                        data_url: inline_thumb,
                        text_content: None,
                        is_thumbnail: true,
                        truncated: false,
                        width,
                        height,
                        duration,
                        size,
                        note: Some("拉取高清原图失败，当前展示低清缩略图".to_string()),
                    },
                }
            }
            Media::Sticker(st) => {
                let raw_mime = st
                    .document
                    .mime_type()
                    .unwrap_or("image/webp")
                    .to_ascii_lowercase();
                if raw_mime == "image/webp" || raw_mime == "image/png" {
                    let data = match st.document.to_raw_input_location() {
                        Some(loc) => self
                            .fetch_bytes_from_location(&rt, settings, dc_id, loc, MAX_IMAGE_BYTES)
                            .await
                            .ok()
                            .filter(|b| !b.is_empty()),
                        None => None,
                    };
                    TelegramMediaPreview {
                        peer_id,
                        msg_id,
                        preview_kind: if data.is_some() || inline_thumb.is_some() {
                            "image".to_string()
                        } else {
                            "metadata".to_string()
                        },
                        mime_type: raw_mime.clone(),
                        data_url: data
                            .map(|b| encode_data_url(&raw_mime, &b))
                            .or(inline_thumb),
                        text_content: None,
                        is_thumbnail: false,
                        truncated: false,
                        width,
                        height,
                        duration,
                        size,
                        note: None,
                    }
                } else if raw_mime == "video/webm" && size > 0 && (size as usize) <= MAX_AV_BYTES {
                    let data = match st.document.to_raw_input_location() {
                        Some(loc) => self
                            .fetch_bytes_from_location(&rt, settings, dc_id, loc, MAX_AV_BYTES)
                            .await
                            .ok()
                            .filter(|b| !b.is_empty()),
                        None => None,
                    };
                    if let Some(bytes) = data {
                        TelegramMediaPreview {
                            peer_id,
                            msg_id,
                            preview_kind: "video".to_string(),
                            mime_type: "video/webm".to_string(),
                            data_url: Some(encode_data_url("video/webm", &bytes)),
                            text_content: None,
                            is_thumbnail: false,
                            truncated: false,
                            width,
                            height,
                            duration,
                            size,
                            note: None,
                        }
                    } else {
                        TelegramMediaPreview {
                            peer_id,
                            msg_id,
                            preview_kind: if inline_thumb.is_some() {
                                "image".to_string()
                            } else {
                                "metadata".to_string()
                            },
                            mime_type: "image/jpeg".to_string(),
                            data_url: inline_thumb,
                            text_content: None,
                            is_thumbnail: true,
                            truncated: false,
                            width,
                            height,
                            duration,
                            size,
                            note: Some("动态贴纸预览加载失败，可点击下载本地查看".to_string()),
                        }
                    }
                } else {
                    let thumb_bytes = match pick_best_downloadable_thumb(&st.document.thumbs())
                        .and_then(|t| t.to_raw_input_location())
                    {
                        Some(loc) => self
                            .fetch_bytes_from_location(&rt, settings, dc_id, loc, MAX_THUMB_BYTES)
                            .await
                            .ok()
                            .filter(|b| !b.is_empty()),
                        None => None,
                    };
                    let data_url = thumb_bytes
                        .map(|b| encode_data_url("image/webp", &b))
                        .or(inline_thumb);
                    TelegramMediaPreview {
                        peer_id,
                        msg_id,
                        preview_kind: if data_url.is_some() {
                            "image".to_string()
                        } else {
                            "metadata".to_string()
                        },
                        mime_type: raw_mime,
                        data_url,
                        text_content: None,
                        is_thumbnail: true,
                        truncated: false,
                        width,
                        height,
                        duration,
                        size,
                        note: Some("矢量/动态贴纸当前展示静态缩略图".to_string()),
                    }
                }
            }
            Media::Document(doc) => {
                let filename = infer_media_filename(&media, msg_id);
                let ext = Path::new(&filename)
                    .extension()
                    .map(|e| e.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                let (kind, mime_opt) =
                    classify_media_kind(&media).unwrap_or(("document", doc.mime_type().map(|s| s.to_string())));
                let mime = guess_preview_mime(mime_opt.as_deref(), &ext);

                // 辅助：拉取文档中最高清的可下载缩略图（封面帧 / PDF 首页 / 大图预览）
                let fetch_doc_thumb = || async {
                    if let Some(thumb) = pick_best_downloadable_thumb(&doc.thumbs()) {
                        if let Some(loc) = thumb.to_raw_input_location() {
                            if let Ok(bytes) = self
                                .fetch_bytes_from_location(
                                    &rt,
                                    settings,
                                    dc_id,
                                    loc,
                                    MAX_THUMB_BYTES,
                                )
                                .await
                            {
                                if !bytes.is_empty() {
                                    return Some(encode_data_url("image/jpeg", &bytes));
                                }
                            }
                        }
                    }
                    None
                };

                if is_previewable_image(&mime, &ext) {
                    if size > 0 && (size as usize) <= MAX_IMAGE_BYTES {
                        if let Some(loc) = doc.to_raw_input_location() {
                            if let Ok(bytes) = self
                                .fetch_bytes_from_location(
                                    &rt,
                                    settings,
                                    dc_id,
                                    loc,
                                    MAX_IMAGE_BYTES,
                                )
                                .await
                            {
                                if !bytes.is_empty() {
                                    let p = TelegramMediaPreview {
                                        peer_id,
                                        msg_id,
                                        preview_kind: "image".to_string(),
                                        mime_type: mime.clone(),
                                        data_url: Some(encode_data_url(&mime, &bytes)),
                                        text_content: None,
                                        is_thumbnail: false,
                                        truncated: false,
                                        width,
                                        height,
                                        duration,
                                        size,
                                        note: None,
                                    };
                                    self.store_preview_cache(peer_id, msg_id, &p);
                                    return Ok(p);
                                }
                            }
                        }
                    }
                    let thumb_url = fetch_doc_thumb().await.or(inline_thumb);
                    TelegramMediaPreview {
                        peer_id,
                        msg_id,
                        preview_kind: if thumb_url.is_some() {
                            "image".to_string()
                        } else {
                            "metadata".to_string()
                        },
                        mime_type: "image/jpeg".to_string(),
                        data_url: thumb_url,
                        text_content: None,
                        is_thumbnail: true,
                        truncated: false,
                        width,
                        height,
                        duration,
                        size,
                        note: Some("原图体积超过 8 MB，当前显示高清缩略图，可点击下载获取无损原图".to_string()),
                    }
                } else if kind == "video" {
                    if size > 0
                        && (size as usize) <= MAX_AV_BYTES
                        && is_previewable_video(&mime, &ext)
                    {
                        if let Some(loc) = doc.to_raw_input_location() {
                            if let Ok(bytes) = self
                                .fetch_bytes_from_location(&rt, settings, dc_id, loc, MAX_AV_BYTES)
                                .await
                            {
                                if !bytes.is_empty() {
                                    let p = TelegramMediaPreview {
                                        peer_id,
                                        msg_id,
                                        preview_kind: "video".to_string(),
                                        mime_type: mime.clone(),
                                        data_url: Some(encode_data_url(&mime, &bytes)),
                                        text_content: None,
                                        is_thumbnail: false,
                                        truncated: false,
                                        width,
                                        height,
                                        duration,
                                        size,
                                        note: None,
                                    };
                                    self.store_preview_cache(peer_id, msg_id, &p);
                                    return Ok(p);
                                }
                            }
                        }
                    }
                    let thumb_url = fetch_doc_thumb().await.or(inline_thumb);
                    TelegramMediaPreview {
                        peer_id,
                        msg_id,
                        preview_kind: if thumb_url.is_some() {
                            "image".to_string()
                        } else {
                            "metadata".to_string()
                        },
                        mime_type: if thumb_url.is_some() {
                            "image/jpeg".to_string()
                        } else {
                            mime
                        },
                        data_url: thumb_url,
                        text_content: None,
                        is_thumbnail: true,
                        truncated: false,
                        width,
                        height,
                        duration,
                        size,
                        note: Some(
                            "视频体积超过 10 MB 或容器格式需本地播放，当前展示高清封面帧，请点击下方按钮高速下载"
                                .to_string(),
                        ),
                    }
                } else if kind == "audio" || kind == "voice" {
                    if size > 0
                        && (size as usize) <= MAX_AV_BYTES
                        && is_previewable_audio(&mime, &ext)
                    {
                        if let Some(loc) = doc.to_raw_input_location() {
                            if let Ok(bytes) = self
                                .fetch_bytes_from_location(&rt, settings, dc_id, loc, MAX_AV_BYTES)
                                .await
                            {
                                if !bytes.is_empty() {
                                    let p = TelegramMediaPreview {
                                        peer_id,
                                        msg_id,
                                        preview_kind: "audio".to_string(),
                                        mime_type: mime.clone(),
                                        data_url: Some(encode_data_url(&mime, &bytes)),
                                        text_content: None,
                                        is_thumbnail: false,
                                        truncated: false,
                                        width,
                                        height,
                                        duration,
                                        size,
                                        note: None,
                                    };
                                    self.store_preview_cache(peer_id, msg_id, &p);
                                    return Ok(p);
                                }
                            }
                        }
                    }
                    let thumb_url = fetch_doc_thumb().await.or(inline_thumb);
                    TelegramMediaPreview {
                        peer_id,
                        msg_id,
                        preview_kind: if thumb_url.is_some() {
                            "image".to_string()
                        } else {
                            "metadata".to_string()
                        },
                        mime_type: mime,
                        data_url: thumb_url,
                        text_content: None,
                        is_thumbnail: true,
                        truncated: false,
                        width,
                        height,
                        duration,
                        size,
                        note: Some("音频体积超过 10 MB 或格式不支持内联播放，请下载后本地播放".to_string()),
                    }
                } else if is_previewable_text(&mime, &ext) {
                    if let Some(loc) = doc.to_raw_input_location() {
                        match self
                            .fetch_bytes_from_location(&rt, settings, dc_id, loc, MAX_TEXT_BYTES)
                            .await
                        {
                            Ok(bytes) if !bytes.is_empty() => {
                                let truncated = size > bytes.len() as u64;
                                let text = String::from_utf8_lossy(&bytes).to_string();
                                let p = TelegramMediaPreview {
                                    peer_id,
                                    msg_id,
                                    preview_kind: "text".to_string(),
                                    mime_type: mime,
                                    data_url: None,
                                    text_content: Some(text),
                                    is_thumbnail: false,
                                    truncated,
                                    width,
                                    height,
                                    duration,
                                    size,
                                    note: if truncated {
                                        Some("仅展示前 128 KB 文本预览，下载后可查看完整文件".to_string())
                                    } else {
                                        None
                                    },
                                };
                                self.store_preview_cache(peer_id, msg_id, &p);
                                return Ok(p);
                            }
                            _ => {}
                        }
                    }
                    TelegramMediaPreview {
                        peer_id,
                        msg_id,
                        preview_kind: "metadata".to_string(),
                        mime_type: mime,
                        data_url: None,
                        text_content: None,
                        is_thumbnail: false,
                        truncated: false,
                        width,
                        height,
                        duration,
                        size,
                        note: Some("文本预览读取失败，请点击下载获取完整文件".to_string()),
                    }
                } else {
                    let thumb_url = fetch_doc_thumb().await.or(inline_thumb);
                    let has_thumb = thumb_url.is_some();
                    TelegramMediaPreview {
                        peer_id,
                        msg_id,
                        preview_kind: if has_thumb {
                            "image".to_string()
                        } else {
                            "metadata".to_string()
                        },
                        mime_type: mime,
                        data_url: thumb_url,
                        text_content: None,
                        is_thumbnail: has_thumb,
                        truncated: false,
                        width,
                        height,
                        duration,
                        size,
                        note: Some(if has_thumb {
                            "当前展示 Telegram 生成的文档首页缩略图，下载后可查看完整内容".to_string()
                        } else {
                            "该文件类型暂不支持内联预览，可点击下方按钮高速下载到本地查看".to_string()
                        }),
                    }
                }
            }
            _ => TelegramMediaPreview {
                peer_id,
                msg_id,
                preview_kind: "metadata".to_string(),
                mime_type: "application/octet-stream".to_string(),
                data_url: inline_thumb,
                text_content: None,
                is_thumbnail: true,
                truncated: false,
                width,
                height,
                duration,
                size,
                note: Some("该消息类型暂不支持内联预览".to_string()),
            },
        };

        self.store_preview_cache(peer_id, msg_id, &preview);
        Ok(preview)
    }

    fn store_preview_cache(&self, peer_id: i64, msg_id: i32, preview: &TelegramMediaPreview) {
        if let Ok(mut cache) = self.preview_cache.lock() {
            if cache.len() >= 48 {
                cache.clear();
            }
            cache.insert((peer_id, msg_id), preview.clone());
        }
    }

    /// 通过 `upload.getFile` 按需拉取内存字节（上限 `max_bytes`，自动处理 DC 迁移与限流）
    async fn fetch_bytes_from_location(
        &self,
        rt: &Arc<TgRuntime>,
        settings: &AppSettings,
        initial_dc: i32,
        location: tl::enums::InputFileLocation,
        max_bytes: usize,
    ) -> Result<Vec<u8>, String> {
        let mut current_dc = initial_dc.max(1);
        rt.ensure_dc_authorized(current_dc, &self.session).await?;
        let takeout_id = if settings.tg_use_takeout {
            rt.get_or_init_takeout().await
        } else {
            None
        };

        // Telegram 要求 limit 为 4096 整数倍且能整除 1MB；小缩略图/文本使用 128KB，常规媒体使用 512KB
        let chunk_limit: usize = if max_bytes <= 128 * 1024 {
            128 * 1024
        } else {
            TG_CHUNK_SIZE as usize
        };

        let mut buf: Vec<u8> = Vec::with_capacity(max_bytes.min(256 * 1024));
        let mut offset: usize = 0;
        let handle = rt.next_worker_handle();

        while buf.len() < max_bytes {
            let get_file_req = tl::functions::upload::GetFile {
                precise: true,
                cdn_supported: false,
                location: location.clone(),
                offset: offset as i64,
                limit: chunk_limit as i32,
            };

            let resp = if let Some(tid) = takeout_id {
                let wrapped = tl::functions::InvokeWithTakeout {
                    takeout_id: tid,
                    query: get_file_req,
                };
                handle.invoke_in_dc(current_dc, &wrapped).await
            } else {
                handle.invoke_in_dc(current_dc, &get_file_req).await
            };

            match resp {
                Ok(tl::enums::upload::File::File(f)) => {
                    if f.bytes.is_empty() {
                        break;
                    }
                    let got = f.bytes.len();
                    let remain = max_bytes.saturating_sub(buf.len());
                    buf.extend_from_slice(&f.bytes[..got.min(remain)]);
                    offset += got;
                    if got < chunk_limit {
                        break;
                    }
                }
                Ok(tl::enums::upload::File::CdnRedirect(_)) => {
                    return Err("暂不支持 CDN 重定向预览".to_string());
                }
                Err(InvocationError::Rpc(err)) if err.code == FILE_MIGRATE_ERROR => {
                    if let Some(new_dc) = err.value {
                        current_dc = new_dc as i32;
                        rt.ensure_dc_authorized(current_dc, &self.session).await?;
                        continue;
                    }
                    return Err(format!("预览文件 DC 迁移失败: {err}"));
                }
                Err(InvocationError::Rpc(err)) if err.name == "FLOOD_WAIT" => {
                    let wait = err.value.unwrap_or(2).min(10) as u64;
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                }
                Err(e) => return Err(format!("拉取预览分块失败: {e}")),
            }
        }

        Ok(buf)
    }

    /// 跨频道 / 收藏夹转发（支持 direct 原样转发、clone 隐藏来源、reupload 受限频道下载重传、auto 自动降级）
    pub async fn forward_messages(
        &self,
        settings: &AppSettings,
        req: &TelegramForwardRequest,
    ) -> Result<TelegramForwardResult, String> {
        let rt = self.ensure_runtime(settings).await?;
        if !rt.client.is_authorized().await.unwrap_or(false) {
            return Err("Telegram 尚未登录，请先扫码或手机号登录".to_string());
        }
        if req.message_ids.is_empty() {
            return Err("请至少选择一条要转发的消息".to_string());
        }

        let source_ref = self
            .resolve_peer_ref(&rt.client, &TgPeerTarget::DialogId(req.source_peer_id))
            .await?;
        let target_spec = parse_peer_spec(&req.target_peer)?;
        let target_ref = self.resolve_peer_ref(&rt.client, &target_spec).await?;

        let mode = req.mode.trim().to_ascii_lowercase();
        let drop_author = req.drop_author || mode == "clone";
        let mut sorted_ids = req.message_ids.clone();
        sorted_ids.sort_unstable();
        sorted_ids.dedup();

        let mut report = TelegramForwardResult {
            total: sorted_ids.len(),
            succeeded: 0,
            direct_count: 0,
            reuploaded_count: 0,
            failed: 0,
            errors: Vec::new(),
        };

        for chunk in sorted_ids.chunks(20) {
            if mode == "reupload" {
                self.reupload_batch(
                    &rt,
                    settings,
                    source_ref,
                    target_ref,
                    chunk,
                    req.drop_caption,
                    &mut report,
                )
                .await;
                continue;
            }

            let random_ids: Vec<i64> = chunk
                .iter()
                .map(|_| uuid::Uuid::new_v4().as_u128() as i64)
                .collect();

            let fwd_req = tl::functions::messages::ForwardMessages {
                silent: false,
                background: false,
                with_my_score: false,
                drop_author,
                drop_media_captions: req.drop_caption,
                noforwards: false,
                allow_paid_floodskip: false,
                from_peer: source_ref.into(),
                id: chunk.to_vec(),
                random_id: random_ids,
                to_peer: target_ref.into(),
                top_msg_id: None,
                reply_to: None,
                schedule_date: None,
                schedule_repeat_period: None,
                send_as: None,
                quick_reply_shortcut: None,
                effect: None,
                video_timestamp: None,
                allow_paid_stars: None,
                suggested_post: None,
                from_ephemeral: false,
            };

            match rt.client.invoke(&fwd_req).await {
                Ok(_) => {
                    report.direct_count += chunk.len();
                    report.succeeded += chunk.len();
                }
                Err(InvocationError::Rpc(err))
                    if mode == "auto"
                        && (err.name.contains("FORWARDS_RESTRICTED")
                            || err.name.contains("PROTECTED")
                            || err.name == "MESSAGE_ID_INVALID") =>
                {
                    // 受限频道禁止直接转发时，auto 模式自动降级为下载后重传
                    self.reupload_batch(
                        &rt,
                        settings,
                        source_ref,
                        target_ref,
                        chunk,
                        req.drop_caption,
                        &mut report,
                    )
                    .await;
                }
                Err(InvocationError::Rpc(err)) if err.name == "FLOOD_WAIT" => {
                    let wait = err.value.unwrap_or(5).min(30) as u64;
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                    match rt.client.invoke(&fwd_req).await {
                        Ok(_) => {
                            report.direct_count += chunk.len();
                            report.succeeded += chunk.len();
                        }
                        Err(e2) => {
                            report.failed += chunk.len();
                            report.errors.push(format!("转发批次失败: {e2}"));
                        }
                    }
                }
                Err(e) => {
                    report.failed += chunk.len();
                    report.errors.push(format!("转发失败: {e}"));
                }
            }
        }

        Ok(report)
    }

    /// 执行或断点续传一个 SQLite 持久化的转发任务（支持规则路由分流、受限频道降级重传、随时暂停与恢复）
    pub async fn run_forward_job(
        &self,
        job_id: String,
        settings: AppSettings,
        jobs: Arc<Mutex<HashMap<String, TelegramForwardJob>>>,
        cancel: CancellationToken,
    ) {
        let initial_job = {
            let mut guard = jobs.lock().unwrap();
            let Some(j) = guard.get_mut(&job_id) else {
                return;
            };
            j.status = "running".to_string();
            j.last_error = None;
            j.updated_at = chrono::Utc::now().timestamp();
            let cloned = j.clone();
            let _ = self.db.upsert_tg_forward_job(&cloned);
            cloned
        };

        let rt = match self.ensure_runtime(&settings).await {
            Ok(r) => r,
            Err(e) => {
                self.finish_forward_job(&jobs, &job_id, "error", Some(e));
                return;
            }
        };
        if !rt.client.is_authorized().await.unwrap_or(false) {
            self.finish_forward_job(
                &jobs,
                &job_id,
                "error",
                Some("Telegram 尚未登录，请先扫码或手机号登录".to_string()),
            );
            return;
        }

        let source_ref = match self
            .resolve_peer_ref(&rt.client, &TgPeerTarget::DialogId(initial_job.source_peer_id))
            .await
        {
            Ok(r) => r,
            Err(e) => {
                self.finish_forward_job(&jobs, &job_id, "error", Some(e));
                return;
            }
        };

        let done_set: HashSet<i32> = initial_job
            .completed_ids
            .iter()
            .chain(initial_job.skipped_ids.iter())
            .copied()
            .collect();
        let pending_ids: Vec<i32> = initial_job
            .message_ids
            .iter()
            .copied()
            .filter(|id| !done_set.contains(id))
            .collect();

        if pending_ids.is_empty() {
            self.finish_forward_job(&jobs, &job_id, "completed", None);
            return;
        }

        // 重试时先清理本轮待重跑的 failed_ids
        {
            let pending_set: HashSet<i32> = pending_ids.iter().copied().collect();
            let mut guard = jobs.lock().unwrap();
            if let Some(j) = guard.get_mut(&job_id) {
                j.failed_ids.retain(|id| !pending_set.contains(id));
                let _ = self.db.upsert_tg_forward_job(j);
            }
        }

        let mode = initial_job.mode.trim().to_ascii_lowercase();
        let drop_author = initial_job.drop_author || mode == "clone";
        let drop_caption = initial_job.drop_caption;
        let use_rules = initial_job.use_route_rules && !initial_job.route_rules.is_empty();
        let home_dc = self.session.home_dc_sync();
        let bot_api_id = source_ref.id.bot_api_dialog_id_unchecked();
        let bare_id = source_ref.id.bare_id_unchecked();
        let mut target_ref_cache: HashMap<String, PeerRef> = HashMap::new();

        for chunk in pending_ids.chunks(10) {
            if cancel.is_cancelled() {
                self.finish_forward_job(&jobs, &job_id, "paused", None);
                return;
            }

            // 1. 按规则路由将本批次消息分桶（或跳过）
            let mut buckets: HashMap<String, Vec<(i32, bool)>> = HashMap::new();
            let mut batch_skipped: Vec<i32> = Vec::new();

            if use_rules {
                match rt.client.get_messages_by_id(source_ref, chunk).await {
                    Ok(msg_opts) => {
                        for (idx, msg_opt) in msg_opts.into_iter().enumerate() {
                            let mid = chunk[idx];
                            let Some(msg) = msg_opt else {
                                buckets
                                    .entry(initial_job.target_peer.clone())
                                    .or_default()
                                    .push((mid, false));
                                continue;
                            };
                            let probe_item = extract_scanned_media(
                                &msg,
                                source_ref.id,
                                bot_api_id,
                                bare_id,
                                None,
                                false,
                                home_dc,
                            )
                            .unwrap_or_else(|| TelegramScannedMedia {
                                canonical_url: format!("tg://peer/{bot_api_id}/{mid}"),
                                peer_id: bot_api_id,
                                msg_id: mid,
                                date: msg.date().as_second(),
                                media_type: "text".to_string(),
                                filename: String::new(),
                                ext: String::new(),
                                mime_type: None,
                                size: 0,
                                dc_id: home_dc,
                                caption: msg.text().to_string(),
                                grouped_id: msg.grouped_id(),
                                restricted: false,
                                thumb_data_url: None,
                                width: None,
                                height: None,
                                duration: None,
                            });

                            match evaluate_route_rules(
                                &probe_item,
                                &initial_job.route_rules,
                                &initial_job.target_peer,
                            ) {
                                RouteDecision::Skip => batch_skipped.push(mid),
                                RouteDecision::Forward {
                                    target_peer,
                                    matched_rule,
                                } => {
                                    buckets
                                        .entry(target_peer)
                                        .or_default()
                                        .push((mid, matched_rule));
                                }
                            }
                        }
                    }
                    Err(_) => {
                        for &mid in chunk {
                            buckets
                                .entry(initial_job.target_peer.clone())
                                .or_default()
                                .push((mid, false));
                        }
                    }
                }
            } else {
                for &mid in chunk {
                    buckets
                        .entry(initial_job.target_peer.clone())
                        .or_default()
                        .push((mid, false));
                }
            }

            if !batch_skipped.is_empty() {
                let mut guard = jobs.lock().unwrap();
                if let Some(j) = guard.get_mut(&job_id) {
                    for id in &batch_skipped {
                        if !j.skipped_ids.contains(id) {
                            j.skipped_ids.push(*id);
                        }
                    }
                    j.updated_at = chrono::Utc::now().timestamp();
                    let _ = self.db.upsert_tg_forward_job(j);
                }
            }

            // 2. 逐个目标桶执行转发并即时落盘检查点
            for (target_spec_str, entries) in buckets {
                if cancel.is_cancelled() {
                    self.finish_forward_job(&jobs, &job_id, "paused", None);
                    return;
                }

                let ids: Vec<i32> = entries.iter().map(|(id, _)| *id).collect();
                let routed_hits = entries.iter().filter(|(_, matched)| *matched).count();

                let target_ref = if let Some(cached) = target_ref_cache.get(&target_spec_str) {
                    *cached
                } else {
                    match parse_peer_spec(&target_spec_str) {
                        Ok(parsed) => match self.resolve_peer_ref(&rt.client, &parsed).await {
                            Ok(r) => {
                                target_ref_cache.insert(target_spec_str.clone(), r);
                                r
                            }
                            Err(e) => {
                                self.record_forward_checkpoint(
                                    &jobs,
                                    &job_id,
                                    &[],
                                    &ids,
                                    0,
                                    0,
                                    0,
                                    vec![format!("解析目标 {target_spec_str} 失败: {e}")],
                                );
                                continue;
                            }
                        },
                        Err(e) => {
                            self.record_forward_checkpoint(
                                &jobs,
                                &job_id,
                                &[],
                                &ids,
                                0,
                                0,
                                0,
                                vec![format!("目标格式无效 ({target_spec_str}): {e}")],
                            );
                            continue;
                        }
                    }
                };

                if mode == "reupload" {
                    let mut sub = TelegramForwardResult {
                        total: ids.len(),
                        succeeded: 0,
                        direct_count: 0,
                        reuploaded_count: 0,
                        failed: 0,
                        errors: Vec::new(),
                    };
                    self.reupload_batch(
                        &rt,
                        &settings,
                        source_ref,
                        target_ref,
                        &ids,
                        drop_caption,
                        &mut sub,
                    )
                    .await;
                    let (ok_ids, fail_ids) = if sub.failed == 0 {
                        (ids.as_slice(), &[][..])
                    } else if sub.succeeded == 0 {
                        (&[][..], ids.as_slice())
                    } else {
                        (&ids[..sub.succeeded.min(ids.len())], &ids[sub.succeeded.min(ids.len())..])
                    };
                    self.record_forward_checkpoint(
                        &jobs,
                        &job_id,
                        ok_ids,
                        fail_ids,
                        0,
                        sub.reuploaded_count,
                        if sub.succeeded > 0 { routed_hits.min(sub.succeeded) } else { 0 },
                        sub.errors,
                    );
                    continue;
                }

                let random_ids: Vec<i64> = ids
                    .iter()
                    .map(|_| uuid::Uuid::new_v4().as_u128() as i64)
                    .collect();

                let fwd_req = tl::functions::messages::ForwardMessages {
                    silent: false,
                    background: false,
                    with_my_score: false,
                    drop_author,
                    drop_media_captions: drop_caption,
                    noforwards: false,
                    allow_paid_floodskip: false,
                    from_peer: source_ref.into(),
                    id: ids.clone(),
                    random_id: random_ids,
                    to_peer: target_ref.into(),
                    top_msg_id: None,
                    reply_to: None,
                    schedule_date: None,
                    schedule_repeat_period: None,
                    send_as: None,
                    quick_reply_shortcut: None,
                    effect: None,
                    video_timestamp: None,
                    allow_paid_stars: None,
                    suggested_post: None,
                    from_ephemeral: false,
                };

                match rt.client.invoke(&fwd_req).await {
                    Ok(_) => {
                        self.record_forward_checkpoint(
                            &jobs,
                            &job_id,
                            &ids,
                            &[],
                            ids.len(),
                            0,
                            routed_hits,
                            Vec::new(),
                        );
                    }
                    Err(InvocationError::Rpc(err))
                        if mode == "auto"
                            && (err.name.contains("FORWARDS_RESTRICTED")
                                || err.name.contains("PROTECTED")
                                || err.name == "MESSAGE_ID_INVALID") =>
                    {
                        let mut sub = TelegramForwardResult {
                            total: ids.len(),
                            succeeded: 0,
                            direct_count: 0,
                            reuploaded_count: 0,
                            failed: 0,
                            errors: Vec::new(),
                        };
                        self.reupload_batch(
                            &rt,
                            &settings,
                            source_ref,
                            target_ref,
                            &ids,
                            drop_caption,
                            &mut sub,
                        )
                        .await;
                        let split = sub.succeeded.min(ids.len());
                        self.record_forward_checkpoint(
                            &jobs,
                            &job_id,
                            &ids[..split],
                            &ids[split..],
                            0,
                            sub.reuploaded_count,
                            routed_hits.min(split),
                            sub.errors,
                        );
                    }
                    Err(InvocationError::Rpc(err)) if err.name == "FLOOD_WAIT" => {
                        let wait = err.value.unwrap_or(5).min(30) as u64;
                        tokio::select! {
                            _ = cancel.cancelled() => {
                                self.finish_forward_job(&jobs, &job_id, "paused", None);
                                return;
                            }
                            _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
                        }
                        match rt.client.invoke(&fwd_req).await {
                            Ok(_) => {
                                self.record_forward_checkpoint(
                                    &jobs,
                                    &job_id,
                                    &ids,
                                    &[],
                                    ids.len(),
                                    0,
                                    routed_hits,
                                    Vec::new(),
                                );
                            }
                            Err(e2) => {
                                self.record_forward_checkpoint(
                                    &jobs,
                                    &job_id,
                                    &[],
                                    &ids,
                                    0,
                                    0,
                                    0,
                                    vec![format!("转发批次失败: {e2}")],
                                );
                            }
                        }
                    }
                    Err(e) => {
                        self.record_forward_checkpoint(
                            &jobs,
                            &job_id,
                            &[],
                            &ids,
                            0,
                            0,
                            0,
                            vec![format!("转发失败: {e}")],
                        );
                    }
                }
            }
        }

        let final_status = {
            let guard = jobs.lock().unwrap();
            if let Some(j) = guard.get(&job_id) {
                if !j.failed_ids.is_empty() && j.completed_ids.is_empty() && j.skipped_ids.is_empty() {
                    "error"
                } else {
                    "completed"
                }
            } else {
                "completed"
            }
        };
        self.finish_forward_job(&jobs, &job_id, final_status, None);
    }

    #[allow(clippy::too_many_arguments)]
    fn record_forward_checkpoint(
        &self,
        jobs: &Arc<Mutex<HashMap<String, TelegramForwardJob>>>,
        job_id: &str,
        ok_ids: &[i32],
        fail_ids: &[i32],
        direct_inc: usize,
        reupload_inc: usize,
        routed_inc: usize,
        new_errors: Vec<String>,
    ) {
        let mut guard = jobs.lock().unwrap();
        if let Some(j) = guard.get_mut(job_id) {
            for id in ok_ids {
                if !j.completed_ids.contains(id) {
                    j.completed_ids.push(*id);
                }
                j.failed_ids.retain(|f| f != id);
            }
            for id in fail_ids {
                if !j.failed_ids.contains(id) && !j.completed_ids.contains(id) {
                    j.failed_ids.push(*id);
                }
            }
            j.direct_count += direct_inc;
            j.reuploaded_count += reupload_inc;
            j.routed_count += routed_inc;
            for err in new_errors {
                if j.errors.len() < 30 {
                    j.errors.push(err);
                }
            }
            j.updated_at = chrono::Utc::now().timestamp();
            let _ = self.db.upsert_tg_forward_job(j);
        }
    }

    fn finish_forward_job(
        &self,
        jobs: &Arc<Mutex<HashMap<String, TelegramForwardJob>>>,
        job_id: &str,
        status: &str,
        error: Option<String>,
    ) {
        let mut guard = jobs.lock().unwrap();
        if let Some(j) = guard.get_mut(job_id) {
            j.status = status.to_string();
            j.last_error = error;
            j.updated_at = chrono::Utc::now().timestamp();
            let _ = self.db.upsert_tg_forward_job(j);
        }
    }

    /// 并发上传本地大文件至 Telegram 频道 / 收藏夹（>10MB 使用多连接池并行 512KB `saveBigFilePart`，≤10MB 使用带进度计数 `upload_stream`）
    pub async fn run_upload_job(
        &self,
        job_id: String,
        settings: AppSettings,
        jobs: Arc<Mutex<HashMap<String, TelegramUploadJob>>>,
        cancel: CancellationToken,
    ) {
        let _permit = tokio::select! {
            _ = cancel.cancelled() => {
                self.finish_upload_job(&jobs, &job_id, "paused", None, None);
                return;
            }
            res = self.upload_semaphore.clone().acquire_owned() => {
                match res {
                    Ok(p) => p,
                    Err(_) => return,
                }
            }
        };

        let job = {
            let mut guard = jobs.lock().unwrap();
            let Some(j) = guard.get_mut(&job_id) else {
                return;
            };
            j.status = "uploading".to_string();
            j.error_message = None;
            j.uploaded_bytes = 0;
            j.upload_speed = 0;
            j.updated_at = chrono::Utc::now().timestamp();
            let cloned = j.clone();
            let _ = self.db.upsert_tg_upload_job(&cloned);
            cloned
        };

        let meta = match tokio::fs::metadata(&job.file_path).await {
            Ok(m) if m.is_file() => m,
            Ok(_) => {
                self.finish_upload_job(
                    &jobs,
                    &job_id,
                    "error",
                    Some("所选路径不是普通文件".to_string()),
                    None,
                );
                return;
            }
            Err(e) => {
                self.finish_upload_job(
                    &jobs,
                    &job_id,
                    "error",
                    Some(format!("读取本地文件失败: {e}")),
                    None,
                );
                return;
            }
        };
        let file_size = meta.len();
        if file_size == 0 {
            self.finish_upload_job(
                &jobs,
                &job_id,
                "error",
                Some("不支持上传 0 字节空文件".to_string()),
                None,
            );
            return;
        }

        let rt = match self.ensure_runtime(&settings).await {
            Ok(r) => r,
            Err(e) => {
                self.finish_upload_job(&jobs, &job_id, "error", Some(e), None);
                return;
            }
        };
        if !rt.client.is_authorized().await.unwrap_or(false) {
            self.finish_upload_job(
                &jobs,
                &job_id,
                "error",
                Some("Telegram 尚未登录，请先扫码或手机号登录".to_string()),
                None,
            );
            return;
        }

        let target_spec = match parse_peer_spec(&job.target_peer) {
            Ok(s) => s,
            Err(e) => {
                self.finish_upload_job(&jobs, &job_id, "error", Some(e), None);
                return;
            }
        };
        let target_ref = match self.resolve_peer_ref(&rt.client, &target_spec).await {
            Ok(r) => r,
            Err(e) => {
                self.finish_upload_job(&jobs, &job_id, "error", Some(e), None);
                return;
            }
        };

        let uploaded_total = Arc::new(AtomicU64::new(0));
        let window_bytes = Arc::new(AtomicU64::new(0));
        let monitor_cancel = cancel.child_token();

        let monitor_handle = {
            let jobs = jobs.clone();
            let job_id = job_id.clone();
            let uploaded_total = uploaded_total.clone();
            let window_bytes = window_bytes.clone();
            let tok = monitor_cancel.clone();
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_secs(1));
                loop {
                    tokio::select! {
                        _ = tok.cancelled() => break,
                        _ = ticker.tick() => {
                            let bps = window_bytes.swap(0, Ordering::Relaxed);
                            let done = uploaded_total.load(Ordering::Relaxed).min(file_size);
                            let mut guard = jobs.lock().unwrap();
                            if let Some(j) = guard.get_mut(&job_id) {
                                j.file_size = file_size;
                                j.uploaded_bytes = done;
                                j.upload_speed = bps;
                                j.updated_at = chrono::Utc::now().timestamp();
                            }
                        }
                    }
                }
            })
        };

        let upload_res: Result<Uploaded, String> = if file_size > TG_BIG_FILE_THRESHOLD {
            self.upload_big_file_concurrent(
                &rt,
                PathBuf::from(&job.file_path),
                job.filename.clone(),
                file_size,
                job.threads.clamp(1, 8),
                uploaded_total.clone(),
                window_bytes.clone(),
                cancel.clone(),
            )
            .await
        } else {
            match tokio::fs::File::open(&job.file_path).await {
                Ok(file) => {
                    let mut reader = CountingCancelReader {
                        inner: file,
                        uploaded_total: uploaded_total.clone(),
                        window_bytes: window_bytes.clone(),
                        cancel: cancel.clone(),
                    };
                    rt.client
                        .upload_stream(&mut reader, file_size as usize, job.filename.clone())
                        .await
                        .map_err(|e| format!("上传文件失败: {e}"))
                }
                Err(e) => Err(format!("打开本地文件失败: {e}")),
            }
        };

        monitor_cancel.cancel();
        let _ = monitor_handle.await;

        if cancel.is_cancelled() {
            self.finish_upload_job(
                &jobs,
                &job_id,
                "paused",
                None,
                Some(uploaded_total.load(Ordering::Relaxed)),
            );
            return;
        }

        let uploaded = match upload_res {
            Ok(u) => u,
            Err(e) => {
                self.finish_upload_job(
                    &jobs,
                    &job_id,
                    "error",
                    Some(e),
                    Some(uploaded_total.load(Ordering::Relaxed)),
                );
                return;
            }
        };

        let mut out_msg = InputMessage::new();
        if !job.caption.trim().is_empty() {
            out_msg = out_msg.text(job.caption.trim());
        }
        out_msg = if job.as_photo {
            out_msg.photo(uploaded)
        } else {
            let mut m = out_msg.document(uploaded);
            if let Some(mime) = guess_mime_from_path(Path::new(&job.file_path)) {
                m = m.mime_type(mime);
            }
            m
        };

        match rt.client.send_message(target_ref, out_msg).await {
            Ok(_) => {
                self.finish_upload_job(&jobs, &job_id, "completed", None, Some(file_size));
            }
            Err(e) => {
                self.finish_upload_job(
                    &jobs,
                    &job_id,
                    "error",
                    Some(format!("文件已上传但发送消息失败: {e}")),
                    Some(file_size),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn upload_big_file_concurrent(
        &self,
        rt: &Arc<TgRuntime>,
        file_path: PathBuf,
        filename: String,
        file_size: u64,
        threads: u32,
        uploaded_total: Arc<AtomicU64>,
        window_bytes: Arc<AtomicU64>,
        cancel: CancellationToken,
    ) -> Result<Uploaded, String> {
        let total_parts = file_size.div_ceil(TG_CHUNK_SIZE) as i32;
        if total_parts <= 0 {
            return Err("文件分片数无效".to_string());
        }

        let file_id = uuid::Uuid::new_v4().as_u128() as i64;
        let home_dc = self.session.home_dc_sync();
        let next_part = Arc::new(AtomicI32::new(0));
        let fatal_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let worker_count = (threads.clamp(1, 8) as i32).min(total_parts);

        let mut handles = Vec::with_capacity(worker_count as usize);
        for _ in 0..worker_count {
            let sender = rt.next_worker_handle();
            let path = file_path.clone();
            let next_part = next_part.clone();
            let uploaded_total = uploaded_total.clone();
            let window_bytes = window_bytes.clone();
            let limiter = self.rate_limiter.clone();
            let cancel = cancel.clone();
            let fatal_err = fatal_err.clone();

            handles.push(tokio::spawn(async move {
                loop {
                    if cancel.is_cancelled() || fatal_err.lock().unwrap().is_some() {
                        break;
                    }
                    let part = next_part.fetch_add(1, Ordering::Relaxed);
                    if part >= total_parts {
                        break;
                    }

                    let offset = (part as u64) * TG_CHUNK_SIZE;
                    let expected_len = (file_size - offset).min(TG_CHUNK_SIZE) as usize;
                    let p_clone = path.clone();

                    let chunk_bytes = match tokio::task::spawn_blocking(move || {
                        let mut f = std::fs::File::open(&p_clone)?;
                        f.seek(SeekFrom::Start(offset))?;
                        let mut buf = vec![0u8; expected_len];
                        f.read_exact(&mut buf)?;
                        Ok::<Vec<u8>, std::io::Error>(buf)
                    })
                    .await
                    {
                        Ok(Ok(b)) => b,
                        Ok(Err(e)) => {
                            *fatal_err.lock().unwrap() = Some(format!("读取分片 #{part} 失败: {e}"));
                            break;
                        }
                        Err(e) => {
                            *fatal_err.lock().unwrap() = Some(format!("读取线程异常: {e}"));
                            break;
                        }
                    };

                    limiter.upload.acquire(chunk_bytes.len()).await;

                    let mut attempts = 0u32;
                    loop {
                        if cancel.is_cancelled() {
                            break;
                        }
                        let req = tl::functions::upload::SaveBigFilePart {
                            file_id,
                            file_part: part,
                            file_total_parts: total_parts,
                            bytes: chunk_bytes.clone(),
                        };
                        match sender.invoke_in_dc(home_dc, &req).await {
                            Ok(true) => {
                                uploaded_total
                                    .fetch_add(chunk_bytes.len() as u64, Ordering::Relaxed);
                                window_bytes
                                    .fetch_add(chunk_bytes.len() as u64, Ordering::Relaxed);
                                break;
                            }
                            Ok(false) => {
                                attempts += 1;
                                if attempts >= 3 {
                                    *fatal_err.lock().unwrap() =
                                        Some(format!("Telegram 拒绝写入分片 #{part}"));
                                    break;
                                }
                                tokio::time::sleep(Duration::from_millis(400)).await;
                            }
                            Err(InvocationError::Rpc(err)) if err.name == "FLOOD_WAIT" => {
                                let wait = err.value.unwrap_or(3).min(30) as u64;
                                tokio::select! {
                                    _ = cancel.cancelled() => break,
                                    _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
                                }
                            }
                            Err(e) => {
                                attempts += 1;
                                if attempts >= 3 {
                                    *fatal_err.lock().unwrap() =
                                        Some(format!("上传分片 #{part} 失败: {e}"));
                                    break;
                                }
                                tokio::time::sleep(Duration::from_millis(500)).await;
                            }
                        }
                    }
                }
            }));
        }

        for h in handles {
            let _ = h.await;
        }

        if cancel.is_cancelled() {
            return Err("上传已暂停".to_string());
        }
        if let Some(err) = fatal_err.lock().unwrap().take() {
            return Err(err);
        }

        Ok(Uploaded::from_raw(
            tl::types::InputFileBig {
                id: file_id,
                parts: total_parts,
                name: filename,
            }
            .into(),
        ))
    }

    fn finish_upload_job(
        &self,
        jobs: &Arc<Mutex<HashMap<String, TelegramUploadJob>>>,
        job_id: &str,
        status: &str,
        error: Option<String>,
        uploaded_override: Option<u64>,
    ) {
        let mut guard = jobs.lock().unwrap();
        if let Some(j) = guard.get_mut(job_id) {
            j.status = status.to_string();
            j.upload_speed = 0;
            j.error_message = error;
            if let Some(done) = uploaded_override {
                j.uploaded_bytes = done.min(j.file_size);
            }
            j.updated_at = chrono::Utc::now().timestamp();
            let _ = self.db.upsert_tg_upload_job(j);
        }
    }

    async fn reupload_batch(
        &self,
        rt: &Arc<TgRuntime>,
        settings: &AppSettings,
        source_ref: PeerRef,
        target_ref: PeerRef,
        msg_ids: &[i32],
        drop_caption: bool,
        report: &mut TelegramForwardResult,
    ) {
        let msgs = match rt.client.get_messages_by_id(source_ref, msg_ids).await {
            Ok(m) => m,
            Err(e) => {
                report.failed += msg_ids.len();
                report.errors.push(format!("读取源消息失败: {e}"));
                return;
            }
        };

        let home_dc = self.session.home_dc_sync();
        let peer_target = TgPeerTarget::DialogId(source_ref.id.bot_api_dialog_id_unchecked());

        for msg_opt in msgs {
            let Some(msg) = msg_opt else {
                report.failed += 1;
                report.errors.push("部分源消息不存在或已删除".to_string());
                continue;
            };

            let caption = if drop_caption {
                String::new()
            } else {
                msg.text().to_string()
            };

            let Some(media) = msg.media() else {
                if !caption.is_empty() {
                    match rt
                        .client
                        .send_message(target_ref, InputMessage::new().text(caption))
                        .await
                    {
                        Ok(_) => {
                            report.reuploaded_count += 1;
                            report.succeeded += 1;
                        }
                        Err(e) => {
                            report.failed += 1;
                            report.errors.push(format!("消息 #{} 重发文本失败: {e}", msg.id()));
                        }
                    }
                } else {
                    report.failed += 1;
                    report.errors.push(format!("消息 #{} 无可转发内容", msg.id()));
                }
                continue;
            };

            let Some(resolved) =
                extract_media_from_message(&peer_target, source_ref, &msg, home_dc)
            else {
                report.failed += 1;
                report.errors.push(format!("消息 #{} 媒体类型暂不支持重传", msg.id()));
                continue;
            };

            let is_photo = matches!(media, Media::Photo(_));
            let mime_opt = match &media {
                Media::Document(d) => d.mime_type().map(|s| s.to_string()),
                _ => None,
            };

            let tmp_name = format!(
                "turbolane_tg_reup_{}_{}",
                uuid::Uuid::new_v4().simple(),
                sanitize_filename(&resolved.filename)
            );
            let tmp_path = std::env::temp_dir().join(tmp_name);

            let dl_res = self
                .download_media_to_temp(rt, settings, &resolved, &tmp_path)
                .await;
            if let Err(e) = dl_res {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                report.failed += 1;
                report.errors.push(format!("消息 #{} 下载中转失败: {e}", msg.id()));
                continue;
            }

            let mut up_file = match tokio::fs::File::open(&tmp_path).await {
                Ok(f) => f,
                Err(e) => {
                    let _ = tokio::fs::remove_file(&tmp_path).await;
                    report.failed += 1;
                    report.errors.push(format!("消息 #{} 打开临时文件失败: {e}", msg.id()));
                    continue;
                }
            };
            let file_size = up_file
                .metadata()
                .await
                .map(|m| m.len() as usize)
                .unwrap_or(0);
            let uploaded = match rt
                .client
                .upload_stream(&mut up_file, file_size, resolved.filename.clone())
                .await
            {
                Ok(u) => u,
                Err(e) => {
                    drop(up_file);
                    let _ = tokio::fs::remove_file(&tmp_path).await;
                    report.failed += 1;
                    report.errors.push(format!("消息 #{} 上传失败: {e}", msg.id()));
                    continue;
                }
            };
            drop(up_file);
            let _ = tokio::fs::remove_file(&tmp_path).await;

            let mut out_msg = InputMessage::new();
            if !caption.is_empty() {
                out_msg = out_msg.text(caption);
            }
            out_msg = if is_photo {
                out_msg.photo(uploaded)
            } else {
                let mut m = out_msg.document(uploaded);
                if let Some(mime) = mime_opt.as_deref() {
                    m = m.mime_type(mime);
                }
                m
            };

            match rt.client.send_message(target_ref, out_msg).await {
                Ok(_) => {
                    report.reuploaded_count += 1;
                    report.succeeded += 1;
                }
                Err(e) => {
                    report.failed += 1;
                    report.errors.push(format!("消息 #{} 发送至目标对话失败: {e}", msg.id()));
                }
            }

            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn download_media_to_temp(
        &self,
        rt: &Arc<TgRuntime>,
        settings: &AppSettings,
        media: &ResolvedTgMedia,
        dest: &Path,
    ) -> Result<(), String> {
        let mut current_dc = media.dc_id.max(1);
        rt.ensure_dc_authorized(current_dc, &self.session).await?;
        let takeout_id = if settings.tg_use_takeout {
            rt.get_or_init_takeout().await
        } else {
            None
        };

        let mut file = tokio::fs::File::create(dest)
            .await
            .map_err(|e| format!("创建临时中转文件失败: {e}"))?;
        let mut offset: u64 = 0;
        let handle = rt.next_worker_handle();

        loop {
            let get_file_req = tl::functions::upload::GetFile {
                precise: true,
                cdn_supported: false,
                location: media.location.clone(),
                offset: offset as i64,
                limit: TG_CHUNK_SIZE as i32,
            };

            let resp = if let Some(tid) = takeout_id {
                let wrapped = tl::functions::InvokeWithTakeout {
                    takeout_id: tid,
                    query: get_file_req,
                };
                handle.invoke_in_dc(current_dc, &wrapped).await
            } else {
                handle.invoke_in_dc(current_dc, &get_file_req).await
            };

            match resp {
                Ok(tl::enums::upload::File::File(f)) => {
                    if f.bytes.is_empty() {
                        break;
                    }
                    file.write_all(&f.bytes)
                        .await
                        .map_err(|e| format!("写入临时文件失败: {e}"))?;
                    offset += f.bytes.len() as u64;
                    if (f.bytes.len() as u64) < TG_CHUNK_SIZE
                        || (media.total_size > 0 && offset >= media.total_size)
                    {
                        break;
                    }
                }
                Ok(tl::enums::upload::File::CdnRedirect(_)) => {
                    return Err("暂不支持 CDN 重定向中转".to_string());
                }
                Err(InvocationError::Rpc(err)) if err.code == FILE_MIGRATE_ERROR => {
                    if let Some(new_dc) = err.value {
                        current_dc = new_dc as i32;
                        rt.ensure_dc_authorized(current_dc, &self.session).await?;
                        continue;
                    }
                    return Err(format!("文件 DC 迁移失败: {err}"));
                }
                Err(InvocationError::Rpc(err)) if err.name == "FLOOD_WAIT" => {
                    let wait = err.value.unwrap_or(3).min(30) as u64;
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                }
                Err(e) => return Err(format!("拉取文件分块失败: {e}")),
            }
        }

        file.flush().await.map_err(|e| e.to_string())?;
        Ok(())
    }

    async fn resolve_peer_with_meta(
        &self,
        client: &Client,
        peer: &TgPeerTarget,
    ) -> Result<(PeerRef, String, Option<String>, bool), String> {
        match peer {
            TgPeerTarget::SelfUser => {
                let me = client
                    .get_me()
                    .await
                    .map_err(|e| format!("获取当前用户信息失败: {e}"))?;
                let pref = me
                    .to_ref()
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| PeerId::self_user().to_ambient_ref());
                Ok((
                    pref,
                    "收藏夹 (Saved Messages)".to_string(),
                    me.username().map(|s| s.to_string()),
                    false,
                ))
            }
            TgPeerTarget::Username(username) => {
                let resolved = client
                    .resolve_username(username)
                    .await
                    .map_err(|e| format!("解析公开频道 @{username} 失败: {e}"))?
                    .ok_or_else(|| format!("未找到频道或用户 @{username}"))?;
                let (_, title, uname, restricted) = describe_peer(&resolved);
                let pref = resolved
                    .to_ref()
                    .await
                    .map_err(|e| format!("读取 @{username} 凭证失败: {e}"))?
                    .ok_or_else(|| format!("无法获取 @{username} 的访问凭证"))?;
                Ok((pref, title, uname, restricted))
            }
            TgPeerTarget::PrivateChannel(channel_id) => {
                let pid = PeerId::channel(*channel_id)
                    .ok_or_else(|| format!("非法的私有频道 ID: {channel_id}"))?;
                self.find_dialog_meta_by_pid(client, pid).await
            }
            TgPeerTarget::DialogId(bot_api_id) => {
                let pid = PeerId::from_bot_api_dialog_id(*bot_api_id)
                    .ok_or_else(|| format!("非法的对话 ID: {bot_api_id}"))?;
                self.find_dialog_meta_by_pid(client, pid).await
            }
        }
    }

    async fn find_dialog_meta_by_pid(
        &self,
        client: &Client,
        pid: PeerId,
    ) -> Result<(PeerRef, String, Option<String>, bool), String> {
        if let Ok(me) = client.get_me().await {
            if me.id() == pid {
                let pref = me
                    .to_ref()
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| PeerId::self_user().to_ambient_ref());
                return Ok((
                    pref,
                    "收藏夹 (Saved Messages)".to_string(),
                    me.username().map(|s| s.to_string()),
                    false,
                ));
            }
        }

        let mut dialogs = client.iter_dialogs();
        while let Some(dialog) = dialogs
            .next()
            .await
            .map_err(|e| format!("检索对话元数据失败: {e}"))?
        {
            let p = dialog.peer();
            if p.id() == pid {
                let (_, title, uname, restricted) = describe_peer(p);
                let pref = p
                    .to_ref()
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| dialog.peer_ref());
                return Ok((pref, title, uname, restricted));
            }
        }

        if pid.kind() == PeerKind::Chat {
            return Ok((
                pid.to_ambient_ref(),
                format!("群组 {}", pid.bare_id_unchecked()),
                None,
                false,
            ));
        }

        if let Some(cached) = self.session.get_cached_peer_ref(pid) {
            return Ok((
                cached,
                format!("对话 {}", pid.bot_api_dialog_id_unchecked()),
                None,
                false,
            ));
        }

        Err(format!(
            "未在对话列表中找到 ID 为 {} 的对话，请确认账号已加入该频道/群组",
            pid.bot_api_dialog_id_unchecked()
        ))
    }

    async fn resolve_peer_ref(
        &self,
        client: &Client,
        peer: &TgPeerTarget,
    ) -> Result<PeerRef, String> {
        match peer {
            TgPeerTarget::SelfUser => Ok(PeerId::self_user().to_ambient_ref()),
            TgPeerTarget::Username(username) => {
                let resolved = client
                    .resolve_username(username)
                    .await
                    .map_err(|e| format!("解析公开频道 @{username} 失败: {e}"))?
                    .ok_or_else(|| format!("未找到频道或用户 @{username}"))?;
                resolved
                    .to_ref()
                    .await
                    .map_err(|e| format!("读取 @{username} 凭证失败: {e}"))?
                    .ok_or_else(|| format!("无法获取 @{username} 的访问凭证"))
            }
            TgPeerTarget::PrivateChannel(channel_id) => {
                let pid = PeerId::channel(*channel_id)
                    .ok_or_else(|| format!("非法的私有频道 ID: {channel_id}"))?;
                self.resolve_peer_ref_by_pid(client, pid).await
            }
            TgPeerTarget::DialogId(bot_api_id) => {
                let pid = PeerId::from_bot_api_dialog_id(*bot_api_id)
                    .ok_or_else(|| format!("非法的对话 ID: {bot_api_id}"))?;
                self.resolve_peer_ref_by_pid(client, pid).await
            }
        }
    }

    async fn resolve_peer_ref_by_pid(
        &self,
        client: &Client,
        pid: PeerId,
    ) -> Result<PeerRef, String> {
        if pid.kind() == PeerKind::Chat {
            return Ok(pid.to_ambient_ref());
        }
        if let Some(cached) = self.session.get_cached_peer_ref(pid) {
            return Ok(cached);
        }
        if let Ok(me) = client.get_me().await {
            if me.id() == pid {
                return Ok(PeerId::self_user().to_ambient_ref());
            }
        }
        // 缓存未命中时扫描账号会话列表预热 access_hash（支持所有私有/防转发频道、群组与私聊）
        let mut dialogs = client.iter_dialogs();
        while let Some(dialog) = dialogs
            .next()
            .await
            .map_err(|e| format!("加载对话列表失败: {e}"))?
        {
            let peer = dialog.peer();
            if peer.id() == pid {
                if let Ok(Some(pref)) = peer.to_ref().await {
                    return Ok(pref);
                }
                return Ok(dialog.peer_ref());
            }
        }
        if let Some(cached) = self.session.get_cached_peer_ref(pid) {
            return Ok(cached);
        }
        Err(format!(
            "未在当前账号对话列表中找到目标对话 {}，请确认账号已加入该频道或群组",
            pid.bot_api_dialog_id_unchecked()
        ))
    }

    /// 执行或断点续传一个 Telegram 多线程分块下载任务（并发队列控制 + 多 DC 池 + Takeout + BufferPool + 异步随机写）
    pub async fn run_task(
        &self,
        task_id: String,
        settings: AppSettings,
        tasks: Arc<Mutex<HashMap<String, DownloadTask>>>,
        cancel: CancellationToken,
    ) {
        // 批量入队时通过并发信号量平滑排队（默认最多 3 个文件同时并发多 DC 拉取），防止瞬时 FLOOD_WAIT
        let _permit = tokio::select! {
            _ = cancel.cancelled() => {
                self.mark_status(&tasks, &task_id, TaskStatus::Paused, None);
                return;
            }
            res = self.download_semaphore.clone().acquire_owned() => {
                match res {
                    Ok(p) => p,
                    Err(_) => return,
                }
            }
        };

        let task = {
            let guard = tasks.lock().unwrap();
            match guard.get(&task_id) {
                Some(t) => t.clone(),
                None => return,
            }
        };

        let rt = match self.ensure_runtime(&settings).await {
            Ok(r) => r,
            Err(e) => {
                self.mark_status(&tasks, &task_id, TaskStatus::Error, Some(e));
                return;
            }
        };

        let targets = parse_tg_links(&task.url);
        let Some(target) = targets.into_iter().next() else {
            self.mark_status(
                &tasks,
                &task_id,
                TaskStatus::Error,
                Some("无效的 Telegram 消息链接".to_string()),
            );
            return;
        };

        // 1. 每次启动/续传均重新解析最新 file_reference，避免暂停后过期
        let media = match self.resolve_link_media(&settings, &target, false).await {
            Ok(mut list) if !list.is_empty() => list.remove(0),
            Ok(_) => {
                self.mark_status(
                    &tasks,
                    &task_id,
                    TaskStatus::Error,
                    Some("消息中未找到可下载媒体".to_string()),
                );
                return;
            }
            Err(e) => {
                self.mark_status(&tasks, &task_id, TaskStatus::Error, Some(e));
                return;
            }
        };

        let total_size = media.total_size;
        let threads = task.threads.clamp(1, 16);

        let initial_segments = if !task.segments.is_empty() && task.total_size == total_size {
            task.segments.clone()
        } else {
            build_tg_aligned_segments(total_size, threads)
        };

        {
            let updated = {
                let mut guard = tasks.lock().unwrap();
                if let Some(t) = guard.get_mut(&task_id) {
                    t.total_size = total_size;
                    if t.name.is_empty() || t.name.starts_with("tg_") {
                        t.name = media.filename.clone();
                    }
                    t.supports_range = true;
                    t.segments = initial_segments.clone();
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
                let _ = self.db.save_segments(&task_id, &initial_segments);
            }
        }

        // 2. 异步磁盘预分配
        let file = match DiskIoEngine::prepare_file(
            PathBuf::from(&task.save_path),
            if total_size > 0 { Some(total_size) } else { None },
        )
        .await
        {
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

        // 3. 准备跨 DC 授权与可选 Takeout 会话
        let shared_dc = Arc::new(AtomicU32::new(media.dc_id.max(1) as u32));
        if let Err(e) = rt.ensure_dc_authorized(media.dc_id, &self.session).await {
            self.mark_status(&tasks, &task_id, TaskStatus::Error, Some(e));
            return;
        }
        let takeout_id = if settings.tg_use_takeout {
            rt.get_or_init_takeout().await
        } else {
            None
        };

        let shared_location = Arc::new(AsyncMutex::new(media.location));
        let shared_segments = Arc::new(Mutex::new(initial_segments));
        let active_workers = Arc::new(AtomicU32::new(0));
        let window_bytes = Arc::new(AtomicU64::new(0));
        let fatal_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        // 4. 每 1 秒采样进度、100 格热图与 SQLite 断点持久化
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

                            let updated = {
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

                            if let Some(t) = updated {
                                let _ = db.upsert_task(&t);
                                let _ = db.save_segments(&task_id, &seg_snapshot);
                            }
                        }
                    }
                }
            })
        };

        // 5. 为每个未完成 512KB 对齐分片启动并发下载协程（轮询多 DC 连接池）
        let pending_seg_ids: Vec<u32> = {
            let guard = shared_segments.lock().unwrap();
            guard
                .iter()
                .filter(|s| !s.completed)
                .map(|s| s.id)
                .collect()
        };

        let mut handles = Vec::new();
        for seg_id in pending_seg_ids {
            let rt_clone = rt.clone();
            let session_clone = self.session.clone();
            let buffer_pool = self.buffer_pool.clone();
            let rate_limiter = self.rate_limiter.clone();
            let file_clone = file.clone();
            let task_id_clone = task_id.clone();
            let segs = shared_segments.clone();
            let active = active_workers.clone();
            let win_bytes = window_bytes.clone();
            let err_slot = fatal_error.clone();
            let loc_mutex = shared_location.clone();
            let dc_atomic = shared_dc.clone();
            let cancel_tok = cancel.clone();
            let peer_ref = media.peer_ref;
            let msg_id = media.message_id;
            let peer_target = target.peer.clone();

            handles.push(tokio::spawn(async move {
                active.fetch_add(1, Ordering::Relaxed);
                let mut use_takeout_id = takeout_id;
                let mut seg_window_bytes = 0u64;
                let mut seg_window_start = Instant::now();

                loop {
                    if cancel_tok.is_cancelled() || err_slot.lock().unwrap().is_some() {
                        break;
                    }

                    let (offset, end) = {
                        let guard = segs.lock().unwrap();
                        let Some(seg) = guard.iter().find(|s| s.id == seg_id) else {
                            break;
                        };
                        if seg.completed || seg.current > seg.end {
                            break;
                        }
                        // 对齐到 TG_CHUNK_SIZE 边界以支持崩溃断点续传
                        let aligned = (seg.current / TG_CHUNK_SIZE) * TG_CHUNK_SIZE;
                        (aligned, seg.end)
                    };

                    let mut attempts = 0u32;
                    let chunk_bytes: Option<Vec<u8>> = loop {
                        if cancel_tok.is_cancelled() {
                            break None;
                        }
                        attempts += 1;
                        let dc = dc_atomic.load(Ordering::Relaxed) as i32;
                        let location = loc_mutex.lock().await.clone();
                        let get_file_req = tl::functions::upload::GetFile {
                            precise: true,
                            cdn_supported: false,
                            location,
                            offset: offset as i64,
                            limit: TG_CHUNK_SIZE as i32,
                        };

                        let worker = rt_clone.next_worker_handle();
                        let call_fut = async {
                            if let Some(tid) = use_takeout_id {
                                let wrapped = tl::functions::InvokeWithTakeout {
                                    takeout_id: tid,
                                    query: get_file_req,
                                };
                                worker.invoke_in_dc(dc, &wrapped).await
                            } else {
                                worker.invoke_in_dc(dc, &get_file_req).await
                            }
                        };

                        let rpc_res = tokio::select! {
                            _ = cancel_tok.cancelled() => break None,
                            r = call_fut => r,
                        };

                        match rpc_res {
                            Ok(tl::enums::upload::File::File(f)) => break Some(f.bytes),
                            Ok(tl::enums::upload::File::CdnRedirect(_)) => {
                                *err_slot.lock().unwrap() =
                                    Some("目标文件触发了 Telegram CDN 重定向，暂不支持".to_string());
                                break None;
                            }
                            Err(InvocationError::Rpc(err)) if err.code == FILE_MIGRATE_ERROR => {
                                if let Some(new_dc) = err.value {
                                    dc_atomic.store(new_dc, Ordering::Relaxed);
                                    let _ = rt_clone
                                        .ensure_dc_authorized(new_dc as i32, &session_clone)
                                        .await;
                                    continue;
                                }
                            }
                            Err(InvocationError::Rpc(err))
                                if err.name == "AUTH_KEY_UNREGISTERED" =>
                            {
                                let _ = rt_clone.ensure_dc_authorized(dc, &session_clone).await;
                                if attempts < 5 {
                                    continue;
                                }
                            }
                            Err(InvocationError::Rpc(err))
                                if err.name.starts_with("FILE_REFERENCE_") =>
                            {
                                // 自动重新拉取消息刷新 file_reference
                                if let Ok(msgs) =
                                    rt_clone.client.get_messages_by_id(peer_ref, &[msg_id]).await
                                {
                                    if let Some(m) = msgs.into_iter().flatten().next() {
                                        if let Some(refreshed) = extract_media_from_message(
                                            &peer_target,
                                            peer_ref,
                                            &m,
                                            session_clone.home_dc_sync(),
                                        ) {
                                            *loc_mutex.lock().await = refreshed.location;
                                            if attempts < 5 {
                                                continue;
                                            }
                                        }
                                    }
                                }
                            }
                            Err(InvocationError::Rpc(err))
                                if err.name.starts_with("TAKEOUT_") =>
                            {
                                // Takeout 失效或受限时平滑降级为普通 RPC
                                use_takeout_id = None;
                                rt_clone.invalidate_takeout().await;
                                continue;
                            }
                            Err(InvocationError::Rpc(err)) if err.name == "FLOOD_WAIT" => {
                                let wait_secs = err.value.unwrap_or(5).min(120) as u64 + 1;
                                tokio::select! {
                                    _ = cancel_tok.cancelled() => break None,
                                    _ = tokio::time::sleep(Duration::from_secs(wait_secs)) => {}
                                }
                                if attempts < 8 {
                                    continue;
                                }
                            }
                            Err(e) => {
                                if attempts >= 5 {
                                    *err_slot.lock().unwrap() =
                                        Some(format!("Telegram 分片 #{seg_id} 拉取失败: {e}"));
                                    break None;
                                }
                                tokio::select! {
                                    _ = cancel_tok.cancelled() => break None,
                                    _ = tokio::time::sleep(Duration::from_millis(500 * attempts as u64)) => {}
                                }
                            }
                        }
                    };

                    let Some(bytes) = chunk_bytes else {
                        break;
                    };

                    if bytes.is_empty() {
                        let mut guard = segs.lock().unwrap();
                        if let Some(seg) = guard.iter_mut().find(|s| s.id == seg_id) {
                            seg.completed = true;
                            seg.speed_bps = 0;
                        }
                        break;
                    }

                    let max_needed = (end.saturating_sub(offset) + 1) as usize;
                    let write_len = bytes.len().min(max_needed);
                    if write_len == 0 {
                        break;
                    }

                    // 令牌桶限速 + 写入全局内存缓冲池（满块自动异步 pwrite 落盘）
                    rate_limiter.download.acquire(write_len).await;
                    if let Err(e) = buffer_pool
                        .write_buffered(
                            &task_id_clone,
                            seg_id,
                            file_clone.clone(),
                            offset,
                            &bytes[..write_len],
                        )
                        .await
                    {
                        *err_slot.lock().unwrap() = Some(format!("写入磁盘缓冲失败: {e}"));
                        break;
                    }

                    let next_offset = offset + write_len as u64;
                    win_bytes.fetch_add(write_len as u64, Ordering::Relaxed);
                    seg_window_bytes += write_len as u64;

                    let elapsed = seg_window_start.elapsed().as_secs_f64();
                    let seg_bps = if elapsed >= 0.5 {
                        let v = (seg_window_bytes as f64 / elapsed) as u64;
                        seg_window_bytes = 0;
                        seg_window_start = Instant::now();
                        Some(v)
                    } else {
                        None
                    };

                    let seg_done = {
                        let mut guard = segs.lock().unwrap();
                        if let Some(seg) = guard.iter_mut().find(|s| s.id == seg_id) {
                            seg.current = next_offset;
                            if let Some(v) = seg_bps {
                                seg.speed_bps = v;
                            }
                            if seg.current > seg.end || (bytes.len() as u64) < TG_CHUNK_SIZE {
                                seg.completed = true;
                                seg.speed_bps = 0;
                                true
                            } else {
                                false
                            }
                        } else {
                            true
                        }
                    };

                    if seg_done {
                        break;
                    }
                }

                let _ = buffer_pool.flush_segment(&task_id_clone, seg_id).await;
                active.fetch_sub(1, Ordering::Relaxed);
            }));
        }

        for h in handles {
            let _ = h.await;
        }

        monitor_cancel.cancel();
        let _ = monitor_handle.await;

        let _ = self.buffer_pool.flush_task(&task_id).await;
        let _ = DiskIoEngine::sync_file(file).await;

        let final_segments = shared_segments.lock().unwrap().clone();
        let all_done = !final_segments.is_empty() && final_segments.iter().all(|s| s.completed);
        let err_msg = fatal_error.lock().unwrap().clone();

        let (final_status, final_err) = if cancel.is_cancelled() {
            (TaskStatus::Paused, None)
        } else if let Some(msg) = err_msg {
            (TaskStatus::Error, Some(msg))
        } else if all_done {
            (TaskStatus::Completed, None)
        } else {
            (TaskStatus::Paused, None)
        };

        let updated = {
            let mut guard = tasks.lock().unwrap();
            if let Some(t) = guard.get_mut(&task_id) {
                let downloaded: u64 = final_segments
                    .iter()
                    .map(|s| s.current.saturating_sub(s.start))
                    .sum();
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

        if let Some(t) = updated {
            let _ = self.db.upsert_task(&t);
            let _ = self.db.save_segments(&task_id, &final_segments);
        }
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

fn describe_peer(peer: &Peer) -> (String, String, Option<String>, bool) {
    match peer {
        Peer::User(u) => {
            if u.is_self() {
                (
                    "saved".to_string(),
                    "收藏夹 (Saved Messages)".to_string(),
                    u.username().map(|s| s.to_string()),
                    false,
                )
            } else {
                let kind = if u.is_bot() { "bot" } else { "user" };
                let name = u.full_name();
                let title = if name.trim().is_empty() {
                    u.username()
                        .map(|s| format!("@{s}"))
                        .unwrap_or_else(|| format!("用户 {}", u.id().bare_id_unchecked()))
                } else {
                    name
                };
                (
                    kind.to_string(),
                    title,
                    u.username().map(|s| s.to_string()),
                    u.restricted(),
                )
            }
        }
        Peer::Group(g) => {
            let kind = if g.is_megagroup() {
                "supergroup"
            } else {
                "group"
            };
            let restricted = match &g.raw {
                tl::enums::Chat::Chat(c) => c.noforwards,
                tl::enums::Chat::Channel(c) => c.noforwards,
                _ => false,
            };
            let title = g
                .title()
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("群组 {}", g.id().bare_id_unchecked()));
            (
                kind.to_string(),
                title,
                g.username().map(|s| s.to_string()),
                restricted,
            )
        }
        Peer::Channel(c) => {
            let kind = if c.raw.megagroup {
                "supergroup"
            } else {
                "channel"
            };
            (
                kind.to_string(),
                c.title().to_string(),
                c.username().map(|s| s.to_string()),
                c.raw.noforwards,
            )
        }
        Peer::Community(_) => (
            "channel".to_string(),
            peer.name().unwrap_or("社区").to_string(),
            peer.username().map(|s| s.to_string()),
            false,
        ),
    }
}

fn extract_media_from_message(
    peer: &TgPeerTarget,
    peer_ref: PeerRef,
    msg: &Message,
    home_dc: i32,
) -> Option<ResolvedTgMedia> {
    let media = msg.media()?;
    let location = media.to_raw_input_location()?;
    let total_size = media.size().unwrap_or(0) as u64;
    let dc_id = media.dc_id().unwrap_or(home_dc);
    let filename = infer_media_filename(&media, msg.id());
    let media_type = classify_media_kind(&media)
        .map(|(k, _)| k.to_string())
        .unwrap_or_else(|| "document".to_string());
    let date = msg.date().as_second();

    let (canonical_url, peer_label) = match peer {
        TgPeerTarget::Username(u) => (format!("https://t.me/{u}/{}", msg.id()), u.clone()),
        TgPeerTarget::PrivateChannel(cid) => {
            (format!("https://t.me/c/{cid}/{}", msg.id()), format!("c_{cid}"))
        }
        TgPeerTarget::DialogId(id) => (
            format!("tg://peer/{id}/{}", msg.id()),
            format!("peer_{}", id.abs()),
        ),
        TgPeerTarget::SelfUser => (format!("tg://peer/me/{}", msg.id()), "saved".to_string()),
    };

    Some(ResolvedTgMedia {
        canonical_url,
        peer_ref,
        message_id: msg.id(),
        filename,
        media_type,
        date,
        peer_label,
        total_size,
        dc_id,
        location,
    })
}

/// 小文件（≤ 10MB）流式上传计数与取消包装器
struct CountingCancelReader {
    inner: tokio::fs::File,
    uploaded_total: Arc<AtomicU64>,
    window_bytes: Arc<AtomicU64>,
    cancel: CancellationToken,
}

impl AsyncRead for CountingCancelReader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.cancel.is_cancelled() {
            return Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "上传已暂停",
            )));
        }
        let before = buf.filled().len();
        let res = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = &res {
            let delta = buf.filled().len().saturating_sub(before) as u64;
            if delta > 0 {
                self.uploaded_total.fetch_add(delta, Ordering::Relaxed);
                self.window_bytes.fetch_add(delta, Ordering::Relaxed);
            }
        }
        res
    }
}

/// 自定义文件名模板上下文
pub struct TgFilenameContext<'a> {
    pub filename: &'a str,
    pub msg_id: i32,
    pub peer_label: &'a str,
    pub media_type: &'a str,
    pub dc_id: i32,
    pub date_ts: i64,
}

/// 根据模板渲染 Telegram 下载文件名：
/// 支持占位符 `{name}`、`{stem}`、`{ext}`、`{id}`、`{peer}`、`{date}`、`{time}`、`{type}`、`{dc}`
pub fn render_tg_filename_template(template: &str, ctx: &TgFilenameContext<'_>) -> String {
    let orig_clean = sanitize_filename(ctx.filename);
    let tpl = template.trim();
    if tpl.is_empty() || tpl == "{name}" {
        return orig_clean;
    }

    let orig_path = Path::new(&orig_clean);
    let orig_ext = orig_path
        .extension()
        .map(|e| e.to_string_lossy().to_string())
        .unwrap_or_default();
    let orig_stem = orig_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| orig_clean.clone());

    let dt = chrono::DateTime::<chrono::Utc>::from_timestamp(ctx.date_ts, 0)
        .unwrap_or_else(chrono::Utc::now);
    let date_str = dt.format("%Y-%m-%d").to_string();
    let time_str = dt.format("%H-%M-%S").to_string();
    let safe_peer = sanitize_filename(if ctx.peer_label.trim().is_empty() {
        "telegram"
    } else {
        ctx.peer_label
    });

    let rendered = tpl
        .replace("{name}", &orig_clean)
        .replace("{stem}", &orig_stem)
        .replace("{ext}", &orig_ext)
        .replace("{id}", &ctx.msg_id.to_string())
        .replace("{peer}", &safe_peer)
        .replace("{date}", &date_str)
        .replace("{time}", &time_str)
        .replace("{type}", ctx.media_type)
        .replace("{dc}", &format!("DC{}", ctx.dc_id.max(1)));

    let mut final_name = sanitize_filename(&rendered);
    // 若模板未显式包含扩展名且原文件有扩展名，自动补全扩展名避免失去文件关联
    if !orig_ext.is_empty() {
        let suffix = format!(".{}", orig_ext.to_ascii_lowercase());
        if !final_name.to_ascii_lowercase().ends_with(&suffix) {
            final_name.push('.');
            final_name.push_str(&orig_ext);
        }
    }
    final_name
}

/// 规则路由求值结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteDecision {
    Forward {
        target_peer: String,
        matched_rule: bool,
    },
    Skip,
}

/// 纯函数：按顺序匹配启用的规则路由，首条命中生效；无命中则回退默认目标
pub fn evaluate_route_rules(
    item: &TelegramScannedMedia,
    rules: &[TelegramForwardRouteRule],
    default_target: &str,
) -> RouteDecision {
    for rule in rules {
        if !rule.enabled {
            continue;
        }
        let filter = TelegramScanFilter {
            peer_id: None,
            chat_input: None,
            media_types: rule.media_types.clone(),
            keyword: rule.keyword.clone(),
            extensions: rule.extensions.clone(),
            min_size_bytes: rule.min_size_bytes,
            max_size_bytes: rule.max_size_bytes,
            date_from: None,
            date_to: None,
            limit: None,
            offset_id: None,
        };
        if matches_scan_filter(item, &filter) {
            if rule.action.eq_ignore_ascii_case("skip") {
                return RouteDecision::Skip;
            }
            let target = rule.target_peer.trim();
            if !target.is_empty() {
                return RouteDecision::Forward {
                    target_peer: target.to_string(),
                    matched_rule: true,
                };
            }
        }
    }

    RouteDecision::Forward {
        target_peer: default_target.to_string(),
        matched_rule: false,
    }
}

fn infer_media_filename(media: &Media, msg_id: i32) -> String {
    match media {
        Media::Document(doc) => {
            if let Some(name) = doc.name() {
                if !name.trim().is_empty() {
                    sanitize_filename(name)
                } else {
                    fallback_doc_name(msg_id, doc.mime_type())
                }
            } else {
                fallback_doc_name(msg_id, doc.mime_type())
            }
        }
        Media::Photo(_) => format!("tg_photo_{msg_id}.jpg"),
        Media::Sticker(st) => {
            let ext = match st.document.mime_type() {
                Some("video/webm") => "webm",
                Some("application/x-tgsticker") => "tgs",
                _ => "webp",
            };
            format!("tg_sticker_{msg_id}.{ext}")
        }
        _ => format!("tg_media_{msg_id}.bin"),
    }
}

fn classify_media_kind(media: &Media) -> Option<(&'static str, Option<String>)> {
    match media {
        Media::Photo(_) => Some(("photo", Some("image/jpeg".to_string()))),
        Media::Sticker(st) => Some(("sticker", st.document.mime_type().map(|s| s.to_string()))),
        Media::Document(doc) => {
            let mime_raw = doc.mime_type().map(|s| s.to_string());
            let mime = mime_raw.as_deref().unwrap_or("").to_ascii_lowercase();
            let kind = if mime.starts_with("video/")
                || (doc.resolution().is_some() && doc.duration().is_some())
            {
                "video"
            } else if mime == "audio/ogg"
                && doc.audio_title().is_none()
                && doc.performer().is_none()
            {
                "voice"
            } else if mime.starts_with("audio/")
                || doc.audio_title().is_some()
                || doc.performer().is_some()
            {
                "audio"
            } else {
                "document"
            };
            Some((kind, mime_raw))
        }
        _ => None,
    }
}

fn extract_scanned_media(
    msg: &Message,
    pid: PeerId,
    bot_api_id: i64,
    bare_id: i64,
    username: Option<&str>,
    peer_restricted: bool,
    home_dc: i32,
) -> Option<TelegramScannedMedia> {
    let media = msg.media()?;
    media.to_raw_input_location()?;
    let (media_type, mime_type) = classify_media_kind(&media)?;
    let filename = infer_media_filename(&media, msg.id());
    let ext = Path::new(&filename)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    let size = media.size().unwrap_or(0) as u64;
    let dc_id = media.dc_id().unwrap_or(home_dc);
    let msg_noforwards = match &msg.raw {
        tl::enums::Message::Message(m) => m.noforwards,
        _ => false,
    };

    let canonical_url = if let Some(u) = username.filter(|s| !s.is_empty()) {
        format!("https://t.me/{u}/{}", msg.id())
    } else if pid.kind() == PeerKind::Channel {
        format!("https://t.me/c/{bare_id}/{}", msg.id())
    } else {
        format!("tg://peer/{bot_api_id}/{}", msg.id())
    };

    let (width, height, duration) = extract_media_dimensions(&media);
    let thumb_data_url = extract_inline_thumbnail(&media);

    Some(TelegramScannedMedia {
        canonical_url,
        peer_id: bot_api_id,
        msg_id: msg.id(),
        date: msg.date().as_second(),
        media_type: media_type.to_string(),
        filename,
        ext,
        mime_type,
        size,
        dc_id,
        caption: msg.text().to_string(),
        grouped_id: msg.grouped_id(),
        restricted: peer_restricted || msg_noforwards,
        thumb_data_url,
        width,
        height,
        duration,
    })
}

fn encode_data_url(mime: &str, bytes: &[u8]) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("data:{mime};base64,{b64}")
}

/// 从消息自带的内联缩略图（`Cached` / `Stripped` / `Path`）解码 Data URL，不产生额外网络请求
fn extract_inline_thumbnail(media: &Media) -> Option<String> {
    let thumbs = match media {
        Media::Photo(p) => p.thumbs(),
        Media::Document(d) => d.thumbs(),
        Media::Sticker(st) => st.document.thumbs(),
        _ => return None,
    };
    extract_inline_thumbnail_from_sizes(&thumbs)
}

fn extract_inline_thumbnail_from_sizes(thumbs: &[PhotoSize]) -> Option<String> {
    // 1. 优先使用未裁切的内联 JPEG（Cached）
    for t in thumbs {
        if let PhotoSize::Cached(c) = t {
            if !c.bytes.is_empty() {
                return Some(encode_data_url("image/jpeg", &c.bytes));
            }
        }
    }
    // 2. 其次使用 Telegram 40px 极简内联 JPEG（Stripped），grammers 已内置 JPEG 头还原
    for t in thumbs {
        if matches!(t, PhotoSize::Stripped(_)) {
            if let Some(bytes) = t.to_data() {
                if !bytes.is_empty() {
                    return Some(encode_data_url("image/jpeg", &bytes));
                }
            }
        }
    }
    // 3. 动态贴纸矢量轮廓兜底（Path -> SVG）
    for t in thumbs {
        if matches!(t, PhotoSize::Path(_)) {
            if let Some(bytes) = t.to_data() {
                if !bytes.is_empty() {
                    return Some(encode_data_url("image/svg+xml", &bytes));
                }
            }
        }
    }
    None
}

/// 从 `PhotoSize` 列表中挑选清晰度最高的可下载缩略图（跳过无远端地址的内联/空条目）
fn pick_best_downloadable_thumb(thumbs: &[PhotoSize]) -> Option<PhotoSize> {
    thumbs
        .iter()
        .filter(|t| t.to_raw_input_location().is_some())
        .max_by_key(|t| match t {
            PhotoSize::Size(s) => (s.width.max(0) as u64) * (s.height.max(0) as u64) + (s.size.max(0) as u64),
            PhotoSize::Progressive(p) => {
                (p.width.max(0) as u64) * (p.height.max(0) as u64)
                    + (*p.sizes.iter().max().unwrap_or(&0).max(&0) as u64)
            }
            _ => t.size() as u64,
        })
        .cloned()
}

fn extract_media_dimensions(media: &Media) -> (Option<i32>, Option<i32>, Option<f64>) {
    match media {
        Media::Photo(p) => {
            let best = p
                .thumbs()
                .into_iter()
                .filter_map(|t| match t {
                    PhotoSize::Size(s) => Some((s.width, s.height)),
                    PhotoSize::Progressive(p) => Some((p.width, p.height)),
                    PhotoSize::Cached(c) => Some((c.width, c.height)),
                    _ => None,
                })
                .max_by_key(|(w, h)| (*w as i64) * (*h as i64));
            match best {
                Some((w, h)) if w > 0 && h > 0 => (Some(w), Some(h), None),
                _ => (None, None, None),
            }
        }
        Media::Document(d) => {
            let (w, h) = match d.resolution() {
                Some((w, h)) if w > 0 && h > 0 => (Some(w), Some(h)),
                _ => (None, None),
            };
            (w, h, d.duration().filter(|v| v.is_finite() && *v > 0.0))
        }
        Media::Sticker(st) => {
            let (w, h) = match st.document.resolution() {
                Some((w, h)) if w > 0 && h > 0 => (Some(w), Some(h)),
                _ => (None, None),
            };
            (w, h, st.document.duration().filter(|v| v.is_finite() && *v > 0.0))
        }
        _ => (None, None, None),
    }
}

fn guess_preview_mime(mime: Option<&str>, ext: &str) -> String {
    if let Some(m) = mime.map(str::trim).filter(|s| !s.is_empty() && *s != "application/octet-stream") {
        return m.to_ascii_lowercase();
    }
    match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" | "aac" => "audio/mp4",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "json" => "application/json",
        "xml" => "application/xml",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" | "cjs" => "text/javascript",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "txt" | "log" | "ini" | "conf" | "cfg" | "toml" | "yaml" | "yml" | "sh" | "py" | "rs"
        | "ts" | "tsx" | "jsx" | "go" | "java" | "c" | "cpp" | "h" | "hpp" | "sql" | "env" => {
            "text/plain"
        }
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
    .to_string()
}

fn is_previewable_image(mime: &str, ext: &str) -> bool {
    let m = mime.to_ascii_lowercase();
    if matches!(
        m.as_str(),
        "image/jpeg" | "image/jpg" | "image/png" | "image/webp" | "image/gif" | "image/bmp" | "image/svg+xml" | "image/avif"
    ) {
        return true;
    }
    matches!(
        ext.trim_start_matches('.').to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "svg" | "avif"
    )
}

fn is_previewable_video(mime: &str, ext: &str) -> bool {
    let m = mime.to_ascii_lowercase();
    if matches!(m.as_str(), "video/mp4" | "video/webm" | "video/quicktime") {
        return true;
    }
    matches!(
        ext.trim_start_matches('.').to_ascii_lowercase().as_str(),
        "mp4" | "m4v" | "webm" | "mov"
    )
}

fn is_previewable_audio(mime: &str, ext: &str) -> bool {
    let m = mime.to_ascii_lowercase();
    if matches!(
        m.as_str(),
        "audio/mpeg" | "audio/mp3" | "audio/mp4" | "audio/x-m4a" | "audio/aac" | "audio/ogg" | "audio/opus" | "audio/wav" | "audio/x-wav" | "audio/webm" | "audio/flac"
    ) {
        return true;
    }
    matches!(
        ext.trim_start_matches('.').to_ascii_lowercase().as_str(),
        "mp3" | "m4a" | "aac" | "ogg" | "oga" | "opus" | "wav" | "flac"
    )
}

fn is_previewable_text(mime: &str, ext: &str) -> bool {
    let m = mime.to_ascii_lowercase();
    if m.starts_with("text/")
        || matches!(
            m.as_str(),
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/x-javascript"
                | "application/x-yaml"
                | "application/toml"
                | "application/x-sh"
        )
    {
        return true;
    }
    matches!(
        ext.trim_start_matches('.').to_ascii_lowercase().as_str(),
        "txt"
            | "md"
            | "markdown"
            | "json"
            | "jsonl"
            | "log"
            | "csv"
            | "tsv"
            | "xml"
            | "yaml"
            | "yml"
            | "toml"
            | "ini"
            | "conf"
            | "cfg"
            | "env"
            | "sh"
            | "bash"
            | "zsh"
            | "bat"
            | "ps1"
            | "py"
            | "js"
            | "mjs"
            | "cjs"
            | "ts"
            | "tsx"
            | "jsx"
            | "rs"
            | "go"
            | "java"
            | "kt"
            | "swift"
            | "c"
            | "cpp"
            | "cc"
            | "h"
            | "hpp"
            | "cs"
            | "php"
            | "rb"
            | "css"
            | "scss"
            | "html"
            | "htm"
            | "sql"
            | "dockerfile"
    )
}

/// 纯函数：按类型、扩展名、文件名/正文关键词、体积区间与时间区间过滤扫描媒体
pub fn matches_scan_filter(item: &TelegramScannedMedia, filter: &TelegramScanFilter) -> bool {
    if !filter.media_types.is_empty()
        && !filter
            .media_types
            .iter()
            .any(|t| t.eq_ignore_ascii_case(&item.media_type))
    {
        return false;
    }

    if !filter.extensions.is_empty() {
        let item_ext = item.ext.trim_start_matches('.').to_ascii_lowercase();
        let matched = filter
            .extensions
            .iter()
            .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .any(|e| e == item_ext);
        if !matched {
            return false;
        }
    }

    if let Some(min_sz) = filter.min_size_bytes {
        if item.size < min_sz {
            return false;
        }
    }
    if let Some(max_sz) = filter.max_size_bytes {
        if max_sz > 0 && item.size > max_sz {
            return false;
        }
    }

    if let Some(df) = filter.date_from {
        if item.date < df {
            return false;
        }
    }
    if let Some(dt) = filter.date_to {
        if item.date > dt {
            return false;
        }
    }

    if let Some(kw) = filter.keyword.as_deref() {
        let kw_lower = kw.trim().to_ascii_lowercase();
        if !kw_lower.is_empty() {
            let in_name = item.filename.to_ascii_lowercase().contains(&kw_lower);
            let in_cap = item.caption.to_ascii_lowercase().contains(&kw_lower);
            if !in_name && !in_cap {
                return false;
            }
        }
    }

    true
}

/// 批量导出扫描结果到本地文件：支持 `json`、`tdl_json`（兼容 tdl 导出结构）与 `links`（纯链接清单）
pub fn export_scanned_media(
    items: &[TelegramScannedMedia],
    peer_id: i64,
    format: &str,
    dest_path: &Path,
) -> Result<TelegramExportResult, String> {
    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建导出目录失败: {e}"))?;
    }

    let fmt_norm = format.trim().to_ascii_lowercase();
    let content = match fmt_norm.as_str() {
        "links" | "txt" => items
            .iter()
            .map(|i| i.canonical_url.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        "tdl_json" => {
            let messages: Vec<serde_json::Value> = items
                .iter()
                .map(|i| {
                    serde_json::json!({
                        "id": i.msg_id,
                        "type": "message",
                        "file": i.filename,
                        "date": i.date,
                        "text": i.caption,
                        "size": i.size,
                        "mediaType": i.media_type,
                        "url": i.canonical_url,
                    })
                })
                .collect();
            let payload = serde_json::json!({
                "id": peer_id,
                "messages": messages,
            });
            serde_json::to_string_pretty(&payload)
                .map_err(|e| format!("序列化 tdl JSON 失败: {e}"))?
        }
        _ => {
            let payload = serde_json::json!({
                "exportedAt": chrono::Utc::now().to_rfc3339(),
                "peerId": peer_id,
                "count": items.len(),
                "items": items,
            });
            serde_json::to_string_pretty(&payload)
                .map_err(|e| format!("序列化 JSON 失败: {e}"))?
        }
    };

    std::fs::write(dest_path, content).map_err(|e| format!("写入导出文件失败: {e}"))?;

    Ok(TelegramExportResult {
        file_path: dest_path.to_string_lossy().to_string(),
        format: if fmt_norm.is_empty() {
            "json".to_string()
        } else {
            fmt_norm
        },
        count: items.len(),
    })
}

fn fallback_doc_name(msg_id: i32, mime: Option<&str>) -> String {
    let ext = match mime {
        Some("video/mp4") => "mp4",
        Some("video/x-matroska") => "mkv",
        Some("video/webm") => "webm",
        Some("audio/mpeg") => "mp3",
        Some("audio/ogg") => "ogg",
        Some("application/zip") => "zip",
        Some("application/pdf") => "pdf",
        Some("image/jpeg") => "jpg",
        Some("image/png") => "png",
        _ => "bin",
    };
    format!("tg_media_{msg_id}.{ext}")
}

fn guess_mime_from_path(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" => Some("video/mp4"),
        "mkv" => Some("video/x-matroska"),
        "webm" => Some("video/webm"),
        "mov" => Some("video/quicktime"),
        "avi" => Some("video/x-msvideo"),
        "flv" => Some("video/x-flv"),
        "ts" => Some("video/mp2t"),
        "mp3" => Some("audio/mpeg"),
        "flac" => Some("audio/flac"),
        "wav" => Some("audio/wav"),
        "ogg" | "opus" => Some("audio/ogg"),
        "m4a" | "aac" => Some("audio/mp4"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "svg" => Some("image/svg+xml"),
        "pdf" => Some("application/pdf"),
        "zip" => Some("application/zip"),
        "7z" => Some("application/x-7z-compressed"),
        "rar" => Some("application/vnd.rar"),
        "tar" => Some("application/x-tar"),
        "gz" | "tgz" => Some("application/gzip"),
        "txt" | "log" | "md" => Some("text/plain"),
        "json" => Some("application/json"),
        "csv" => Some("text/csv"),
        "apk" => Some("application/vnd.android.package-archive"),
        "dmg" => Some("application/x-apple-diskimage"),
        "iso" => Some("application/x-iso9660-image"),
        "exe" => Some("application/vnd.microsoft.portable-executable"),
        _ => None,
    }
}

fn render_qr_svg(content: &str) -> Result<String, String> {
    let code = QrCode::new(content.as_bytes()).map_err(|e| format!("生成二维码失败: {e}"))?;
    Ok(code
        .render::<svg::Color>()
        .min_dimensions(200, 200)
        .dark_color(svg::Color("#0f172a"))
        .light_color(svg::Color("#ffffff"))
        .quiet_zone(true)
        .build())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_tg_links_public_private_topic_and_range() {
        let input = "\
            https://t.me/durov/123 \
            https://t.me/s/rustlang/45 \
            https://t.me/c/1987654321/99 \
            https://t.me/c/1987654321/12/200-202 \
            t.me/my_forum/8/77 \
            tg://peer/-1001234567890/55 \
            tg://peer/me/9";

        let links = parse_tg_links(input);
        assert_eq!(links.len(), 9);
        assert_eq!(links[0].peer, TgPeerTarget::Username("durov".into()));
        assert_eq!(links[0].message_id, 123);
        assert_eq!(links[1].peer, TgPeerTarget::Username("rustlang".into()));
        assert_eq!(links[1].message_id, 45);
        assert_eq!(links[2].peer, TgPeerTarget::PrivateChannel(1987654321));
        assert_eq!(links[2].message_id, 99);
        assert_eq!(links[3].message_id, 200);
        assert_eq!(links[4].message_id, 201);
        assert_eq!(links[5].message_id, 202);
        assert_eq!(links[6].peer, TgPeerTarget::Username("my_forum".into()));
        assert_eq!(links[6].message_id, 77);
        assert_eq!(links[7].peer, TgPeerTarget::DialogId(-1001234567890));
        assert_eq!(links[7].message_id, 55);
        assert_eq!(links[8].peer, TgPeerTarget::SelfUser);
        assert_eq!(links[8].message_id, 9);
    }

    #[test]
    fn test_parse_peer_spec_variants() {
        assert_eq!(parse_peer_spec("me").unwrap(), TgPeerTarget::SelfUser);
        assert_eq!(parse_peer_spec("收藏夹").unwrap(), TgPeerTarget::SelfUser);
        assert_eq!(
            parse_peer_spec("@rustlang").unwrap(),
            TgPeerTarget::Username("rustlang".into())
        );
        assert_eq!(
            parse_peer_spec("https://t.me/c/1987654321/55").unwrap(),
            TgPeerTarget::PrivateChannel(1987654321)
        );
        assert_eq!(
            parse_peer_spec("-1001987654321").unwrap(),
            TgPeerTarget::DialogId(-1001987654321)
        );
    }

    #[test]
    fn test_matches_scan_filter_dimensions() {
        let item = TelegramScannedMedia {
            canonical_url: "https://t.me/demo/42".into(),
            peer_id: -100123456,
            msg_id: 42,
            date: 1_700_000_000,
            media_type: "video".into(),
            filename: "4K_Trailer_Final.mkv".into(),
            ext: "mkv".into(),
            mime_type: Some("video/x-matroska".into()),
            size: 120 * 1024 * 1024,
            dc_id: 2,
            caption: "Official release sample".into(),
            grouped_id: None,
            restricted: true,
            thumb_data_url: None,
            width: Some(3840),
            height: Some(2160),
            duration: Some(125.0),
        };

        let mut f = TelegramScanFilter::default();
        assert!(matches_scan_filter(&item, &f));

        f.media_types = vec!["video".into()];
        f.extensions = vec![".MKV".into(), "mp4".into()];
        f.keyword = Some("trailer".into());
        f.min_size_bytes = Some(50 * 1024 * 1024);
        f.max_size_bytes = Some(500 * 1024 * 1024);
        f.date_from = Some(1_699_000_000);
        f.date_to = Some(1_701_000_000);
        assert!(matches_scan_filter(&item, &f));

        f.media_types = vec!["photo".into()];
        assert!(!matches_scan_filter(&item, &f));
    }

    #[test]
    fn test_export_scanned_media_all_formats() {
        let dir = tempfile::tempdir().unwrap();
        let items = vec![TelegramScannedMedia {
            canonical_url: "https://t.me/c/123456/88".into(),
            peer_id: -100123456,
            msg_id: 88,
            date: 1_700_000_123,
            media_type: "document".into(),
            filename: "archive.zip".into(),
            ext: "zip".into(),
            mime_type: Some("application/zip".into()),
            size: 1024,
            dc_id: 5,
            caption: "backup".into(),
            grouped_id: None,
            restricted: false,
            thumb_data_url: None,
            width: None,
            height: None,
            duration: None,
        }];

        let p_links = dir.path().join("links.txt");
        let r1 = export_scanned_media(&items, -100123456, "links", &p_links).unwrap();
        assert_eq!(r1.count, 1);
        assert_eq!(
            std::fs::read_to_string(&p_links).unwrap().trim(),
            "https://t.me/c/123456/88"
        );

        let p_tdl = dir.path().join("tdl.json");
        let r2 = export_scanned_media(&items, -100123456, "tdl_json", &p_tdl).unwrap();
        assert_eq!(r2.count, 1);
        let parsed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&p_tdl).unwrap()).unwrap();
        assert_eq!(parsed["id"], -100123456);
        assert_eq!(parsed["messages"][0]["id"], 88);
        assert_eq!(parsed["messages"][0]["file"], "archive.zip");

        let p_json = dir.path().join("full.json");
        let r3 = export_scanned_media(&items, -100123456, "json", &p_json).unwrap();
        assert_eq!(r3.count, 1);
        let parsed_full: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&p_json).unwrap()).unwrap();
        assert_eq!(parsed_full["count"], 1);
        assert_eq!(parsed_full["items"][0]["filename"], "archive.zip");
    }

    #[test]
    fn test_build_tg_aligned_segments() {
        // 5MB 文件切分为 4 线程：每片起点必须严格为 512KB (524288) 整数倍
        let total = 5 * 1024 * 1024 + 12345;
        let segs = build_tg_aligned_segments(total, 4);
        assert_eq!(segs.len(), 4);
        for seg in &segs {
            assert_eq!(seg.start % TG_CHUNK_SIZE, 0);
        }
        assert_eq!(segs.first().unwrap().start, 0);
        assert_eq!(segs.last().unwrap().end, total - 1);
    }

    #[test]
    fn test_qr_svg_renders_valid_svg() {
        let svg_str = render_qr_svg("tg://login?token=abc123").unwrap();
        assert!(svg_str.contains("<svg"));
        assert!(svg_str.contains("</svg>"));
    }

    #[tokio::test]
    async fn test_tg_session_store_persists_home_dc() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tg_session.json");
        {
            let store = TgSessionStore::open(path.clone());
            store.set_home_dc_id(5).await.unwrap();
        }
        let reloaded = TgSessionStore::open(path);
        assert_eq!(reloaded.home_dc_sync(), 5);
    }

    #[test]
    fn test_render_tg_filename_template_variants() {
        let ctx = TgFilenameContext {
            filename: "sample_movie.mkv",
            msg_id: 4096,
            peer_label: "cinema_hub",
            media_type: "video",
            dc_id: 4,
            date_ts: 1_700_000_000, // 2023-11-14 22:13:20 UTC
        };

        assert_eq!(render_tg_filename_template("{name}", &ctx), "sample_movie.mkv");
        assert_eq!(
            render_tg_filename_template("{date}_{peer}_{id}_{name}", &ctx),
            "2023-11-14_cinema_hub_4096_sample_movie.mkv"
        );
        // 模板未写扩展名时自动补全原扩展名
        assert_eq!(
            render_tg_filename_template("{type}_{dc}_{stem}", &ctx),
            "video_DC4_sample_movie.mkv"
        );
        // 含路径穿越字符会被自动净化
        assert_eq!(
            render_tg_filename_template("../evil/{id}_{stem}.{ext}", &ctx),
            "4096_sample_movie.mkv"
        );
    }

    #[test]
    fn test_evaluate_route_rules_priority_and_skip() {
        let video = TelegramScannedMedia {
            canonical_url: "https://t.me/src/10".into(),
            peer_id: -1001,
            msg_id: 10,
            date: 1_700_000_000,
            media_type: "video".into(),
            filename: "promo_ad.mp4".into(),
            ext: "mp4".into(),
            mime_type: Some("video/mp4".into()),
            size: 10 * 1024 * 1024,
            dc_id: 2,
            caption: "Sponsored promo".into(),
            grouped_id: None,
            restricted: false,
            thumb_data_url: None,
            width: None,
            height: None,
            duration: None,
        };

        let rules = vec![
            TelegramForwardRouteRule {
                id: "r1".into(),
                name: "Skip ads".into(),
                enabled: true,
                media_types: vec![],
                extensions: vec![],
                keyword: Some("sponsored".into()),
                min_size_bytes: None,
                max_size_bytes: None,
                action: "skip".into(),
                target_peer: String::new(),
                target_title: String::new(),
            },
            TelegramForwardRouteRule {
                id: "r2".into(),
                name: "Videos archive".into(),
                enabled: true,
                media_types: vec!["video".into()],
                extensions: vec!["mp4".into(), "mkv".into()],
                keyword: None,
                min_size_bytes: Some(5 * 1024 * 1024),
                max_size_bytes: None,
                action: "forward".into(),
                target_peer: "@video_archive".into(),
                target_title: "Video Archive".into(),
            },
        ];

        assert_eq!(evaluate_route_rules(&video, &rules, "me"), RouteDecision::Skip);

        let mut clean_video = video.clone();
        clean_video.caption = "Clean movie".into();
        assert_eq!(
            evaluate_route_rules(&clean_video, &rules, "me"),
            RouteDecision::Forward {
                target_peer: "@video_archive".into(),
                matched_rule: true
            }
        );

        let mut photo = clean_video.clone();
        photo.media_type = "photo".into();
        photo.ext = "jpg".into();
        assert_eq!(
            evaluate_route_rules(&photo, &rules, "me"),
            RouteDecision::Forward {
                target_peer: "me".into(),
                matched_rule: false
            }
        );
    }

    #[test]
    fn test_resolve_tg_api_credentials_fallback_and_override() {
        let mut settings = AppSettings::default();
        // 留空时自动回退到内置默认凭证
        let (default_id, default_hash) = resolve_tg_api_credentials(&settings).unwrap();
        assert!(default_id > 0);
        assert!(!default_hash.is_empty());

        // 仅填一项时返回明确错误
        settings.tg_api_id = 12345;
        settings.tg_api_hash.clear();
        assert!(resolve_tg_api_credentials(&settings).is_err());

        settings.tg_api_id = 0;
        settings.tg_api_hash = "abcdef0123456789".into();
        assert!(resolve_tg_api_credentials(&settings).is_err());

        // 两项均填写时优先使用用户自定义凭证
        settings.tg_api_id = 998877;
        settings.tg_api_hash = "  custom_hash_value  ".into();
        assert_eq!(
            resolve_tg_api_credentials(&settings).unwrap(),
            (998877, "custom_hash_value".to_string())
        );
    }

    #[test]
    fn test_tg_preview_classification_and_inline_thumbs() {
        assert!(is_previewable_image("image/jpeg", "jpg"));
        assert!(is_previewable_image("application/octet-stream", "webp"));
        assert!(!is_previewable_image("application/zip", "zip"));

        assert!(is_previewable_video("video/mp4", "mp4"));
        assert!(!is_previewable_video("video/x-matroska", "mkv"));

        assert!(is_previewable_audio("audio/ogg", "ogg"));
        assert!(is_previewable_audio("application/octet-stream", "mp3"));

        assert!(is_previewable_text("application/json", "json"));
        assert!(is_previewable_text("application/octet-stream", "rs"));
        assert!(!is_previewable_text("application/zip", "zip"));

        assert_eq!(guess_preview_mime(None, "jpg"), "image/jpeg");
        assert_eq!(guess_preview_mime(Some("application/octet-stream"), "png"), "image/png");
        assert_eq!(guess_preview_mime(Some("image/webp"), "bin"), "image/webp");

        // 构造含 Stripped 缩略图的 Telegram Photo，验证零网络内联 JPEG 解码
        let raw_photo = tl::enums::Photo::Photo(tl::types::Photo {
            has_stickers: false,
            id: 1001,
            access_hash: 2002,
            file_reference: vec![1, 2, 3],
            date: 1_700_000_000,
            sizes: vec![
                tl::enums::PhotoSize::PhotoStrippedSize(tl::types::PhotoStrippedSize {
                    r#type: "i".into(),
                    bytes: vec![0x01, 40, 30, 0x11, 0x22, 0x33],
                }),
                tl::enums::PhotoSize::Size(tl::types::PhotoSize {
                    r#type: "m".into(),
                    w: 320,
                    h: 240,
                    size: 12000,
                }),
                tl::enums::PhotoSize::Size(tl::types::PhotoSize {
                    r#type: "x".into(),
                    w: 800,
                    h: 600,
                    size: 48000,
                }),
            ],
            video_sizes: None,
            dc_id: 4,
        });
        let media = Media::Photo(grammers_client::media::Photo::from_raw(raw_photo));
        let inline = extract_inline_thumbnail(&media).unwrap();
        assert!(inline.starts_with("data:image/jpeg;base64,"));
        let (w, h, dur) = extract_media_dimensions(&media);
        assert_eq!((w, h, dur), (Some(800), Some(600), None));

        if let Media::Photo(p) = &media {
            let best = pick_best_downloadable_thumb(&p.thumbs()).unwrap();
            assert_eq!(best.photo_type(), "x");
        }
    }
}
