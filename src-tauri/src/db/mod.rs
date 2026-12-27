use crate::core::{
    AppSettings, DownloadTask, SegmentState, TaskFileEntry, TaskKind, TaskStatus,
    TelegramForwardJob, TelegramUploadJob, TrackerInfo,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// SQLite 本地持久化层（使用 rusqlite bundled，跨平台零外部依赖）
#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建数据库目录失败: {e}"))?;
        }
        let conn = Connection::open(path).map_err(|e| format!("打开 SQLite 失败: {e}"))?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS tasks (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                name TEXT NOT NULL,
                url TEXT NOT NULL,
                save_dir TEXT NOT NULL,
                save_path TEXT NOT NULL,
                total_size INTEGER NOT NULL DEFAULT 0,
                downloaded_size INTEGER NOT NULL DEFAULT 0,
                uploaded_size INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL,
                error_message TEXT,
                threads INTEGER NOT NULL DEFAULT 8,
                supports_range INTEGER NOT NULL DEFAULT 0,
                etag TEXT,
                last_modified TEXT,
                headers_json TEXT NOT NULL DEFAULT '{}',
                info_hash TEXT,
                is_private INTEGER NOT NULL DEFAULT 0,
                sequential INTEGER NOT NULL DEFAULT 0,
                files_json TEXT NOT NULL DEFAULT '[]',
                trackers_json TEXT NOT NULL DEFAULT '[]',
                media_site TEXT,
                media_format TEXT,
                media_audio_only INTEGER NOT NULL DEFAULT 0,
                media_thumbnail TEXT,
                media_duration INTEGER,
                media_formats_json TEXT NOT NULL DEFAULT '[]',
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE UNIQUE INDEX IF NOT EXISTS idx_tasks_info_hash
            ON tasks(info_hash) WHERE info_hash IS NOT NULL;

            CREATE TABLE IF NOT EXISTS http_segments (
                task_id TEXT NOT NULL,
                segment_id INTEGER NOT NULL,
                start_offset INTEGER NOT NULL,
                current_offset INTEGER NOT NULL,
                end_offset INTEGER NOT NULL,
                completed INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (task_id, segment_id),
                FOREIGN KEY (task_id) REFERENCES tasks(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS tg_forward_jobs (
                id TEXT PRIMARY KEY,
                payload_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS tg_upload_jobs (
                id TEXT PRIMARY KEY,
                payload_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );
            ",
        )
        .map_err(|e| format!("初始化数据库表结构失败: {e}"))?;

        // 兼容旧版数据库平滑迁移新增的在线音视频列
        for alter in [
            "ALTER TABLE tasks ADD COLUMN media_site TEXT",
            "ALTER TABLE tasks ADD COLUMN media_format TEXT",
            "ALTER TABLE tasks ADD COLUMN media_audio_only INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE tasks ADD COLUMN media_thumbnail TEXT",
            "ALTER TABLE tasks ADD COLUMN media_duration INTEGER",
            "ALTER TABLE tasks ADD COLUMN media_formats_json TEXT NOT NULL DEFAULT '[]'",
        ] {
            let _ = conn.execute(alter, []);
        }

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn load_settings(&self) -> AppSettings {
        let conn = self.conn.lock().unwrap();
        let val: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'app_settings'",
                [],
                |r| r.get(0),
            )
            .optional()
            .unwrap_or(None);

        val.and_then(|s| serde_json::from_str::<AppSettings>(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), String> {
        let json = serde_json::to_string(settings).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO settings (key, value_json) VALUES ('app_settings', ?1)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
            params![json],
        )
        .map_err(|e| format!("保存设置失败: {e}"))?;
        Ok(())
    }

    pub fn upsert_task(&self, task: &DownloadTask) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let kind = serde_json::to_string(&task.kind)
            .unwrap_or_else(|_| "\"http\"".to_string())
            .trim_matches('"')
            .to_string();
        let status = serde_json::to_string(&task.status)
            .unwrap_or_else(|_| "\"paused\"".to_string())
            .trim_matches('"')
            .to_string();
        let headers_json = serde_json::to_string(&task.headers).unwrap_or_else(|_| "{}".into());
        let files_json = serde_json::to_string(&task.files).unwrap_or_else(|_| "[]".into());
        let trackers_json = serde_json::to_string(&task.trackers).unwrap_or_else(|_| "[]".into());
        let media_formats_json =
            serde_json::to_string(&task.media_formats).unwrap_or_else(|_| "[]".into());

        conn.execute(
            "INSERT INTO tasks (
                id, kind, name, url, save_dir, save_path, total_size, downloaded_size,
                uploaded_size, status, error_message, threads, supports_range, etag,
                last_modified, headers_json, info_hash, is_private, sequential,
                files_json, trackers_json,
                media_site, media_format, media_audio_only, media_thumbnail, media_duration, media_formats_json,
                created_at, updated_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                ?9, ?10, ?11, ?12, ?13, ?14,
                ?15, ?16, ?17, ?18, ?19,
                ?20, ?21,
                ?22, ?23, ?24, ?25, ?26, ?27,
                ?28, ?29
             )
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                url = excluded.url,
                save_dir = excluded.save_dir,
                save_path = excluded.save_path,
                total_size = excluded.total_size,
                downloaded_size = excluded.downloaded_size,
                uploaded_size = excluded.uploaded_size,
                status = excluded.status,
                error_message = excluded.error_message,
                threads = excluded.threads,
                supports_range = excluded.supports_range,
                etag = excluded.etag,
                last_modified = excluded.last_modified,
                headers_json = excluded.headers_json,
                info_hash = excluded.info_hash,
                is_private = excluded.is_private,
                sequential = excluded.sequential,
                files_json = excluded.files_json,
                trackers_json = excluded.trackers_json,
                media_site = excluded.media_site,
                media_format = excluded.media_format,
                media_audio_only = excluded.media_audio_only,
                media_thumbnail = excluded.media_thumbnail,
                media_duration = excluded.media_duration,
                media_formats_json = excluded.media_formats_json,
                updated_at = excluded.updated_at",
            params![
                task.id,
                kind,
                task.name,
                task.url,
                task.save_dir,
                task.save_path,
                task.total_size as i64,
                task.downloaded_size as i64,
                task.uploaded_size as i64,
                status,
                task.error_message,
                task.threads,
                task.supports_range as i32,
                task.etag,
                task.last_modified,
                headers_json,
                task.info_hash,
                task.is_private as i32,
                task.sequential as i32,
                files_json,
                trackers_json,
                task.media_site,
                task.media_format,
                task.media_audio_only as i32,
                task.media_thumbnail,
                task.media_duration.map(|d| d as i64),
                media_formats_json,
                task.created_at,
                task.updated_at,
            ],
        )
        .map_err(|e| format!("持久化任务失败: {e}"))?;

        Ok(())
    }

    pub fn save_segments(&self, task_id: &str, segments: &[SegmentState]) -> Result<(), String> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| format!("开启分片事务失败: {e}"))?;

        tx.execute(
            "DELETE FROM http_segments WHERE task_id = ?1",
            params![task_id],
        )
        .map_err(|e| e.to_string())?;

        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO http_segments (task_id, segment_id, start_offset, current_offset, end_offset, completed)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )
                .map_err(|e| e.to_string())?;

            for seg in segments {
                stmt.execute(params![
                    task_id,
                    seg.id,
                    seg.start as i64,
                    seg.current as i64,
                    seg.end as i64,
                    seg.completed as i32,
                ])
                .map_err(|e| e.to_string())?;
            }
        }

        tx.commit().map_err(|e| format!("提交分片事务失败: {e}"))?;
        Ok(())
    }

    pub fn load_all_tasks(&self) -> Result<Vec<DownloadTask>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, name, url, save_dir, save_path, total_size, downloaded_size,
                        uploaded_size, status, error_message, threads, supports_range, etag,
                        last_modified, headers_json, info_hash, is_private, sequential,
                        files_json, trackers_json,
                        media_site, media_format, media_audio_only, media_thumbnail, media_duration, media_formats_json,
                        created_at, updated_at
                 FROM tasks ORDER BY created_at DESC",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map([], |row| {
                let kind_str: String = row.get(1)?;
                let status_str: String = row.get(9)?;
                let headers_json: String = row.get(15)?;
                let files_json: String = row.get(19)?;
                let trackers_json: String = row.get(20)?;
                let media_formats_json: String = row.get::<_, Option<String>>(26)?.unwrap_or_else(|| "[]".into());

                let kind: TaskKind =
                    serde_json::from_str(&format!("\"{kind_str}\"")).unwrap_or(TaskKind::Http);
                let mut status: TaskStatus = serde_json::from_str(&format!("\"{status_str}\""))
                    .unwrap_or(TaskStatus::Paused);
                // 应用重启后，原本处于下载中的任务恢复为暂停态，等待显式恢复或自动调度
                if matches!(
                    status,
                    TaskStatus::Downloading | TaskStatus::MetadataFetching | TaskStatus::Queued
                ) {
                    status = TaskStatus::Paused;
                }

                let headers: HashMap<String, String> =
                    serde_json::from_str(&headers_json).unwrap_or_default();
                let files: Vec<TaskFileEntry> =
                    serde_json::from_str(&files_json).unwrap_or_default();
                let trackers: Vec<TrackerInfo> =
                    serde_json::from_str(&trackers_json).unwrap_or_default();
                let media_formats = serde_json::from_str(&media_formats_json).unwrap_or_default();

                Ok(DownloadTask {
                    id: row.get(0)?,
                    kind,
                    name: row.get(2)?,
                    url: row.get(3)?,
                    save_dir: row.get(4)?,
                    save_path: row.get(5)?,
                    total_size: row.get::<_, i64>(6)?.max(0) as u64,
                    downloaded_size: row.get::<_, i64>(7)?.max(0) as u64,
                    uploaded_size: row.get::<_, i64>(8)?.max(0) as u64,
                    download_speed: 0,
                    upload_speed: 0,
                    disk_write_speed: 0,
                    eta_seconds: None,
                    status,
                    error_message: row.get(10)?,
                    threads: row.get::<_, u32>(11)?,
                    active_threads: 0,
                    supports_range: row.get::<_, i32>(12)? != 0,
                    etag: row.get(13)?,
                    last_modified: row.get(14)?,
                    headers,
                    segments: Vec::new(),
                    chunk_map: Vec::new(),
                    speed_history: Vec::new(),
                    buffered_bytes: 0,
                    info_hash: row.get(16)?,
                    is_private: row.get::<_, i32>(17)? != 0,
                    sequential: row.get::<_, i32>(18)? != 0,
                    peers: 0,
                    seeds: 0,
                    files,
                    trackers,
                    media_site: row.get(21)?,
                    media_format: row.get(22)?,
                    media_audio_only: row.get::<_, Option<i32>>(23)?.unwrap_or(0) != 0,
                    media_thumbnail: row.get(24)?,
                    media_duration: row.get::<_, Option<i64>>(25)?.map(|d| d.max(0) as u64),
                    media_formats,
                    created_at: row.get(27)?,
                    updated_at: row.get(28)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut tasks = Vec::new();
        for item in rows {
            if let Ok(mut task) = item {
                task.segments = self.load_segments_inner(&conn, &task.id)?;
                task.chunk_map =
                    crate::core::compute_chunk_map(task.total_size, &task.segments, &[], 100);
                tasks.push(task);
            }
        }
        Ok(tasks)
    }

    fn load_segments_inner(
        &self,
        conn: &Connection,
        task_id: &str,
    ) -> Result<Vec<SegmentState>, String> {
        let mut stmt = conn
            .prepare(
                "SELECT segment_id, start_offset, current_offset, end_offset, completed
                 FROM http_segments WHERE task_id = ?1 ORDER BY segment_id ASC",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![task_id], |row| {
                Ok(SegmentState {
                    id: row.get(0)?,
                    start: row.get::<_, i64>(1)?.max(0) as u64,
                    current: row.get::<_, i64>(2)?.max(0) as u64,
                    end: row.get::<_, i64>(3)?.max(0) as u64,
                    completed: row.get::<_, i32>(4)? != 0,
                    speed_bps: 0,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut out = Vec::new();
        for r in rows {
            if let Ok(seg) = r {
                out.push(seg);
            }
        }
        Ok(out)
    }

    pub fn find_task_id_by_info_hash(&self, info_hash: &str) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT id FROM tasks WHERE info_hash = ?1",
            params![info_hash],
            |r| r.get(0),
        )
        .optional()
        .unwrap_or(None)
    }

    pub fn delete_task(&self, task_id: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM tasks WHERE id = ?1", params![task_id])
            .map_err(|e| format!("删除任务失败: {e}"))?;
        Ok(())
    }

    pub fn upsert_tg_forward_job(&self, job: &TelegramForwardJob) -> Result<(), String> {
        let json = serde_json::to_string(job).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO tg_forward_jobs (id, payload_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET payload_json = excluded.payload_json, updated_at = excluded.updated_at",
            params![job.id, json, job.updated_at],
        )
        .map_err(|e| format!("持久化 Telegram 转发任务失败: {e}"))?;
        Ok(())
    }

    pub fn load_tg_forward_jobs(&self) -> Result<Vec<TelegramForwardJob>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT payload_json FROM tg_forward_jobs ORDER BY updated_at DESC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            if let Ok(raw) = row {
                if let Ok(mut job) = serde_json::from_str::<TelegramForwardJob>(&raw) {
                    if job.status == "running" || job.status == "queued" {
                        job.status = "paused".to_string();
                    }
                    out.push(job);
                }
            }
        }
        Ok(out)
    }

    pub fn delete_tg_forward_job(&self, job_id: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM tg_forward_jobs WHERE id = ?1", params![job_id])
            .map_err(|e| format!("删除 Telegram 转发任务失败: {e}"))?;
        Ok(())
    }

    pub fn upsert_tg_upload_job(&self, job: &TelegramUploadJob) -> Result<(), String> {
        let json = serde_json::to_string(job).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO tg_upload_jobs (id, payload_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET payload_json = excluded.payload_json, updated_at = excluded.updated_at",
            params![job.id, json, job.updated_at],
        )
        .map_err(|e| format!("持久化 Telegram 上传任务失败: {e}"))?;
        Ok(())
    }

    pub fn load_tg_upload_jobs(&self) -> Result<Vec<TelegramUploadJob>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT payload_json FROM tg_upload_jobs ORDER BY updated_at DESC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            if let Ok(raw) = row {
                if let Ok(mut job) = serde_json::from_str::<TelegramUploadJob>(&raw) {
                    if job.status == "uploading" || job.status == "queued" {
                        job.status = "paused".to_string();
                        job.upload_speed = 0;
                    }
                    out.push(job);
                }
            }
        }
        Ok(out)
    }

    pub fn delete_tg_upload_job(&self, job_id: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM tg_upload_jobs WHERE id = ?1", params![job_id])
            .map_err(|e| format!("删除 Telegram 上传任务失败: {e}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::TaskKind;

    #[test]
    fn test_db_task_and_segment_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("turbolane.db")).unwrap();

        let task = DownloadTask {
            id: "task-1".into(),
            kind: TaskKind::Http,
            name: "test.iso".into(),
            url: "https://example.com/test.iso".into(),
            save_dir: "/tmp".into(),
            save_path: "/tmp/test.iso".into(),
            total_size: 10000,
            downloaded_size: 2500,
            uploaded_size: 0,
            download_speed: 0,
            upload_speed: 0,
            disk_write_speed: 0,
            eta_seconds: None,
            status: TaskStatus::Paused,
            error_message: None,
            threads: 4,
            active_threads: 0,
            supports_range: true,
            etag: Some("\"abc\"".into()),
            last_modified: None,
            headers: HashMap::new(),
            segments: vec![SegmentState {
                id: 0,
                start: 0,
                current: 2500,
                end: 9999,
                completed: false,
                speed_bps: 0,
            }],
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
            created_at: 100,
            updated_at: 200,
        };

        db.upsert_task(&task).unwrap();
        db.save_segments(&task.id, &task.segments).unwrap();

        let loaded = db.load_all_tasks().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].segments.len(), 1);
        assert_eq!(loaded[0].segments[0].current, 2500);
    }

    #[test]
    fn test_db_tg_jobs_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("turbolane.db")).unwrap();

        let fjob = TelegramForwardJob {
            id: "fwd-1".into(),
            source_peer_id: -10012345,
            source_title: "Source".into(),
            target_peer: "me".into(),
            target_title: "Saved".into(),
            mode: "auto".into(),
            drop_author: false,
            drop_caption: false,
            use_route_rules: true,
            route_rules: vec![],
            message_ids: vec![1, 2, 3],
            completed_ids: vec![1],
            skipped_ids: vec![],
            failed_ids: vec![],
            direct_count: 1,
            reuploaded_count: 0,
            routed_count: 0,
            status: "running".into(),
            last_error: None,
            errors: vec![],
            created_at: 100,
            updated_at: 200,
        };
        db.upsert_tg_forward_job(&fjob).unwrap();
        let loaded_f = db.load_tg_forward_jobs().unwrap();
        assert_eq!(loaded_f.len(), 1);
        assert_eq!(loaded_f[0].status, "paused");
        assert_eq!(loaded_f[0].completed_ids, vec![1]);

        let ujob = TelegramUploadJob {
            id: "up-1".into(),
            file_path: "/tmp/demo.mkv".into(),
            filename: "demo.mkv".into(),
            file_size: 2048,
            uploaded_bytes: 512,
            upload_speed: 100,
            target_peer: "me".into(),
            target_title: "Saved".into(),
            caption: "hi".into(),
            as_photo: false,
            threads: 4,
            status: "uploading".into(),
            error_message: None,
            created_at: 100,
            updated_at: 200,
        };
        db.upsert_tg_upload_job(&ujob).unwrap();
        let loaded_u = db.load_tg_upload_jobs().unwrap();
        assert_eq!(loaded_u.len(), 1);
        assert_eq!(loaded_u[0].status, "paused");
        assert_eq!(loaded_u[0].upload_speed, 0);
    }

    #[test]
    fn test_db_settings_autostart_roundtrip_and_legacy_compat() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("turbolane.db")).unwrap();

        // 默认关闭
        let default_s = db.load_settings();
        assert!(!default_s.auto_start);

        // 保存开启状态并回读
        let mut enabled_s = default_s.clone();
        enabled_s.auto_start = true;
        db.save_settings(&enabled_s).unwrap();
        assert!(db.load_settings().auto_start);

        // 兼容旧版缺少 autoStart 字段的 JSON
        let mut legacy_val = serde_json::to_value(&enabled_s).unwrap();
        legacy_val.as_object_mut().unwrap().remove("autoStart");
        let legacy_json = serde_json::to_string(&legacy_val).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "UPDATE settings SET value_json = ?1 WHERE key = 'app_settings'",
                params![legacy_json],
            )
            .unwrap();
        }
        assert!(!db.load_settings().auto_start);
    }
}
