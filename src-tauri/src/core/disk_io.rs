use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

/// 异步随机写请求（由独立 I/O 工作线程执行 `pwrite` / `seek_write`）
pub struct DiskWriteRequest {
    pub file: Arc<File>,
    pub offset: u64,
    pub data: Vec<u8>,
    pub task_id: String,
    pub reply: Option<oneshot::Sender<io::Result<usize>>>,
    pub return_pool: Option<Arc<dyn Fn(Vec<u8>) + Send + Sync>>,
}

/// 独立异步磁盘 I/O 引擎：彻底解耦网络收包与磁盘落盘阻塞
#[derive(Clone)]
pub struct DiskIoEngine {
    tx: mpsc::Sender<DiskWriteRequest>,
    pending_ops: Arc<AtomicUsize>,
    total_written_bytes: Arc<AtomicU64>,
    _window_written_bytes: Arc<AtomicU64>,
    current_write_bps: Arc<AtomicU64>,
}

impl DiskIoEngine {
    pub fn new(queue_capacity: usize) -> Self {
        let (tx, mut rx) = mpsc::channel::<DiskWriteRequest>(queue_capacity.max(32));
        let pending_ops = Arc::new(AtomicUsize::new(0));
        let total_written_bytes = Arc::new(AtomicU64::new(0));
        let window_written_bytes = Arc::new(AtomicU64::new(0));
        let current_write_bps = Arc::new(AtomicU64::new(0));

        let pending_clone = pending_ops.clone();
        let total_clone = total_written_bytes.clone();
        let window_clone = window_written_bytes.clone();

        // 独立 OS 线程处理磁盘随机写，永不阻塞 Tokio 异步工作线程
        std::thread::Builder::new()
            .name("turbolane-disk-io".to_string())
            .spawn(move || {
                while let Some(req) = rx.blocking_recv() {
                    let len = req.data.len();
                    let res = write_all_at_platform(&req.file, req.offset, &req.data);
                    pending_clone.fetch_sub(1, Ordering::Relaxed);

                    if res.is_ok() {
                        total_clone.fetch_add(len as u64, Ordering::Relaxed);
                        window_clone.fetch_add(len as u64, Ordering::Relaxed);
                    }

                    if let Some(return_fn) = req.return_pool {
                        return_fn(req.data);
                    }

                    if let Some(reply) = req.reply {
                        let _ = reply.send(res.map(|_| len));
                    }
                }
            })
            .expect("failed to spawn disk I/O worker thread");

        // 每秒采样一次异步磁盘写入速率
        let window_sampler = window_written_bytes.clone();
        let bps_sampler = current_write_bps.clone();
        std::thread::Builder::new()
            .name("turbolane-disk-meter".to_string())
            .spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                let bytes = window_sampler.swap(0, Ordering::Relaxed);
                bps_sampler.store(bytes, Ordering::Relaxed);
            })
            .ok();

        Self {
            tx,
            pending_ops,
            total_written_bytes,
            _window_written_bytes: window_written_bytes,
            current_write_bps,
        }
    }

    /// 在阻塞线程池中预分配文件空间并打开读写句柄（避免下载结束后合并临时文件）
    pub async fn prepare_file(path: PathBuf, total_size: Option<u64>) -> io::Result<Arc<File>> {
        tokio::task::spawn_blocking(move || {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let file = OpenOptions::new()
                .create(true)
                .read(true)
                .write(true)
                .truncate(false)
                .open(&path)?;

            if let Some(size) = total_size {
                if size > 0 {
                    preallocate_platform(&file, size)?;
                }
            }
            Ok(Arc::new(file))
        })
        .await
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?
    }

    /// 异步提交随机写请求到磁盘工作队列
    pub async fn submit_write(
        &self,
        file: Arc<File>,
        offset: u64,
        data: Vec<u8>,
        task_id: String,
        return_pool: Option<Arc<dyn Fn(Vec<u8>) + Send + Sync>>,
    ) -> io::Result<usize> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.pending_ops.fetch_add(1, Ordering::Relaxed);

        if let Err(e) = self
            .tx
            .send(DiskWriteRequest {
                file,
                offset,
                data,
                task_id,
                reply: Some(reply_tx),
                return_pool,
            })
            .await
        {
            self.pending_ops.fetch_sub(1, Ordering::Relaxed);
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                format!("disk I/O channel closed: {e}"),
            ));
        }

        reply_rx
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "disk I/O reply dropped"))?
    }

    /// 异步刷新单个文件的操作系统内核缓冲到磁盘
    pub async fn sync_file(file: Arc<File>) -> io::Result<()> {
        tokio::task::spawn_blocking(move || file.sync_data())
            .await
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?
    }

    pub fn pending_ops(&self) -> usize {
        self.pending_ops.load(Ordering::Relaxed)
    }

    pub fn total_written_bytes(&self) -> u64 {
        self.total_written_bytes.load(Ordering::Relaxed)
    }

    pub fn current_write_bps(&self) -> u64 {
        self.current_write_bps.load(Ordering::Relaxed)
    }
}

/// 跨平台磁盘预分配：Unix 使用 set_len / fallocate，Windows 使用 set_len (SetFilePointerEx + SetEndOfFile)
fn preallocate_platform(file: &File, size: u64) -> io::Result<()> {
    let existing = file.metadata()?.len();
    if existing < size {
        file.set_len(size)?;
    }
    Ok(())
}

/// 跨平台原子随机写：Unix `pwrite` (`write_all_at`)，Windows `seek_write` 循环
#[cfg(unix)]
fn write_all_at_platform(file: &File, offset: u64, data: &[u8]) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.write_all_at(data, offset)
}

#[cfg(windows)]
fn write_all_at_platform(file: &File, mut offset: u64, mut data: &[u8]) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !data.is_empty() {
        let written = file.seek_write(data, offset)?;
        if written == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "failed to write whole buffer via seek_write",
            ));
        }
        offset += written as u64;
        data = &data[written..];
    }
    Ok(())
}

/// 检查文件是否已存在并返回冲突规避后的安全路径
pub fn unique_path_if_needed(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();

    for i in 1..10000 {
        let candidate = parent.join(format!("{stem} ({i}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_preallocate_and_concurrent_pwrite() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("chunked.bin");
        let engine = DiskIoEngine::new(64);
        let file = DiskIoEngine::prepare_file(file_path.clone(), Some(4096))
            .await
            .unwrap();

        let p1 = vec![0xAAu8; 1024];
        let p2 = vec![0xBBu8; 1024];
        let p3 = vec![0xCCu8; 2048];

        // 乱序并发随机写
        let (r3, r1, r2) = tokio::join!(
            engine.submit_write(file.clone(), 2048, p3.clone(), "t1".into(), None),
            engine.submit_write(file.clone(), 0, p1.clone(), "t1".into(), None),
            engine.submit_write(file.clone(), 1024, p2.clone(), "t1".into(), None),
        );
        assert_eq!(r1.unwrap(), 1024);
        assert_eq!(r2.unwrap(), 1024);
        assert_eq!(r3.unwrap(), 2048);

        DiskIoEngine::sync_file(file).await.unwrap();
        let content = std::fs::read(&file_path).unwrap();
        assert_eq!(content.len(), 4096);
        assert_eq!(&content[0..1024], &p1[..]);
        assert_eq!(&content[1024..2048], &p2[..]);
        assert_eq!(&content[2048..4096], &p3[..]);
    }
}
