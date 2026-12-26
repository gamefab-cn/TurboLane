use crate::core::buffer_pool::BufferPool;
use crate::core::disk_io::DiskIoEngine;
use crate::core::rate_limiter::RateLimiter;
use crate::core::{
    compute_chunk_map, sanitize_filename, AppSettings, DownloadTask, SegmentState, TaskStatus,
    TelegramAuthStepResult, TelegramQrLoginState, TelegramStatus,
};
use crate::db::Database;
use base64::Engine as _;
use grammers_client::client::{LoginToken, PasswordToken};
use grammers_client::media::{Downloadable, Media};
use grammers_client::message::Message;
use grammers_client::Client;
use grammers_mtsender::{ConnectionParams, InvocationError, SenderPool, SenderPoolHandle};
use grammers_session::types::{
    ChannelState, DcOption, PeerId, PeerInfo, PeerRef, UpdateState, UpdatesState,
};
use grammers_session::{BoxFuture, Session, SessionData};
use grammers_tl_types as tl;
use qrcode::render::svg;
use qrcode::QrCode;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;
use tokio::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// Telegram `upload.getFile` 对齐块大小（512KB，所有 DC 稳定支持的最高效对齐粒度）
pub const TG_CHUNK_SIZE: u64 = 512 * 1024;
const FILE_MIGRATE_ERROR: i32 = 303;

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

/// 解析后的 Telegram 消息链接目标（支持公开频道、私有/受限频道、话题与范围批量）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TgPeerTarget {
    Username(String),
    PrivateChannel(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TgLinkTarget {
    pub peer: TgPeerTarget,
    pub message_id: i32,
    pub canonical_url: String,
}

/// 解析单条或多条 Telegram 链接：
/// - `https://t.me/<username>/<msg_id>` 或 `https://t.me/s/<username>/<msg_id>`
/// - `https://t.me/<username>/<topic_id>/<msg_id>`
/// - `https://t.me/c/<channel_id>/<msg_id>` 或 `https://t.me/c/<channel_id>/<topic_id>/<msg_id>`
/// - 支持范围：`https://t.me/c/123456/100-105`（单次上限展开 50 条）
pub fn parse_tg_links(raw_input: &str) -> Vec<TgLinkTarget> {
    let mut results = Vec::new();
    let mut seen = HashSet::new();

    for token in raw_input.split_whitespace() {
        let cleaned = token.trim().trim_matches(|c| matches!(c, ',' | ';' | '"' | '\''));
        if cleaned.is_empty() {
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
    pub total_size: u64,
    pub dc_id: i32,
    pub location: tl::enums::InputFileLocation,
}

/// 阶段 1 纯 Rust Telegram MTProto 引擎：
/// - 扫码登录（`auth.exportLoginToken` + SVG 二维码）+ 手机号验证码 / 2FA 登录
/// - SOCKS5 代理支持
/// - 多 DC 并发连接池（`TgRuntime`）+ Takeout 防限流 + 自动跨 DC 授权
/// - 公开/私有/受限频道解析 + `FILE_REFERENCE_EXPIRED` 自动刷新 + 512KB 多线程分片直通 `BufferPool` & `DiskIoEngine`
pub struct TgEngine {
    session: Arc<TgSessionStore>,
    runtime: AsyncMutex<Option<Arc<TgRuntime>>>,
    pending_phone_token: AsyncMutex<Option<LoginToken>>,
    pending_password_token: AsyncMutex<Option<PasswordToken>>,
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
            buffer_pool,
            rate_limiter,
            db,
        }
    }

    /// 确保已按最新配置（`api_id` / `api_hash` / `proxy_url` / `dc_pool_size`）建立连接池
    async fn ensure_runtime(&self, settings: &AppSettings) -> Result<Arc<TgRuntime>, String> {
        if settings.tg_api_id <= 0 || settings.tg_api_hash.trim().is_empty() {
            return Err("请先在 Telegram 配置中填写有效的 API ID 与 API Hash（可从 https://my.telegram.org 获取）".to_string());
        }

        let proxy = settings.tg_proxy_url.trim().to_string();
        if !proxy.is_empty() && !proxy.to_ascii_lowercase().starts_with("socks5://") {
            return Err("Telegram 代理地址请使用 socks5://host:port 或 socks5://user:pass@host:port 格式".to_string());
        }

        let pool_size = settings.tg_dc_pool_size.clamp(1, 8);
        let mut guard = self.runtime.lock().await;
        if let Some(rt) = guard.as_ref() {
            if rt.api_id == settings.tg_api_id
                && rt.api_hash == settings.tg_api_hash.trim()
                && rt.proxy_url == proxy
                && rt.pool_size == pool_size
            {
                return Ok(rt.clone());
            }
            rt.shutdown();
        }

        let rt = TgRuntime::spawn(
            self.session.clone(),
            settings.tg_api_id,
            settings.tg_api_hash.trim().to_string(),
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
        let configured = settings.tg_api_id > 0 && !settings.tg_api_hash.trim().is_empty();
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

    async fn resolve_peer_ref(
        &self,
        client: &Client,
        peer: &TgPeerTarget,
    ) -> Result<PeerRef, String> {
        match peer {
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
                if let Some(cached) = self.session.get_cached_peer_ref(pid) {
                    return Ok(cached);
                }
                // 缓存未命中时扫描账号会话列表预热 access_hash（支持所有私有/防转发频道）
                let mut dialogs = client.iter_dialogs();
                while let Some(dialog) = dialogs
                    .next()
                    .await
                    .map_err(|e| format!("加载私有频道列表失败: {e}"))?
                {
                    let peer = dialog.peer();
                    if peer.id() == pid {
                        if let Ok(Some(pref)) = peer.to_ref().await {
                            return Ok(pref);
                        }
                    }
                }
                if let Some(cached) = self.session.get_cached_peer_ref(pid) {
                    return Ok(cached);
                }
                Err(format!(
                    "未在当前账号对话列表中找到私有频道 {channel_id}，请确认账号已加入该频道"
                ))
            }
        }
    }

    /// 执行或断点续传一个 Telegram 多线程分块下载任务（多 DC 池 + Takeout + BufferPool + 异步随机写）
    pub async fn run_task(
        &self,
        task_id: String,
        settings: AppSettings,
        tasks: Arc<Mutex<HashMap<String, DownloadTask>>>,
        cancel: CancellationToken,
    ) {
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

    let filename = match &media {
        Media::Document(doc) => {
            if let Some(name) = doc.name() {
                if !name.trim().is_empty() {
                    sanitize_filename(name)
                } else {
                    fallback_doc_name(msg.id(), doc.mime_type())
                }
            } else {
                fallback_doc_name(msg.id(), doc.mime_type())
            }
        }
        Media::Photo(_) => format!("tg_photo_{}.jpg", msg.id()),
        Media::Sticker(st) => {
            let ext = match st.document.mime_type() {
                Some("video/webm") => "webm",
                Some("application/x-tgsticker") => "tgs",
                _ => "webp",
            };
            format!("tg_sticker_{}.{ext}", msg.id())
        }
        _ => format!("tg_media_{}.bin", msg.id()),
    };

    let canonical_url = match peer {
        TgPeerTarget::Username(u) => format!("https://t.me/{u}/{}", msg.id()),
        TgPeerTarget::PrivateChannel(cid) => format!("https://t.me/c/{cid}/{}", msg.id()),
    };

    Some(ResolvedTgMedia {
        canonical_url,
        peer_ref,
        message_id: msg.id(),
        filename,
        total_size,
        dc_id,
        location,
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
            t.me/my_forum/8/77";

        let links = parse_tg_links(input);
        assert_eq!(links.len(), 7);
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
}
