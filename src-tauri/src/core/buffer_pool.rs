use crate::core::disk_io::DiskIoEngine;
use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;
use tokio::time::{Duration, Instant};

/// 单个活跃分片的写缓冲块
struct ActiveWriteBlock {
    task_id: String,
    file: Arc<File>,
    start_offset: u64,
    data: Vec<u8>,
    last_write: Instant,
}

#[derive(Debug, Clone)]
pub struct BufferPoolSnapshot {
    pub used_bytes: u64,
    pub capacity_bytes: u64,
    pub active_blocks: usize,
    pub pending_flushes: usize,
    pub total_flushed_bytes: u64,
}

/// 全局分级共享内存缓冲池：
/// - 默认上限 32MB（可配置 16MB–128MB）
/// - 每个活跃分片持有独立写块（如 2MB）
/// - 双触发刷盘：满额立即刷盘 + 每 500ms 定时扫描未满脏块刷盘
#[derive(Clone)]
pub struct BufferPool {
    capacity_bytes: Arc<AtomicU64>,
    block_size: Arc<AtomicUsize>,
    used_bytes: Arc<AtomicU64>,
    total_flushed_bytes: Arc<AtomicU64>,
    /// 空闲可复用内存块池
    free_blocks: Arc<Mutex<Vec<Vec<u8>>>>,
    /// 当前尚未刷盘的活跃脏块 (key = (task_id, segment_id))
    active_blocks: Arc<Mutex<HashMap<(String, u32), ActiveWriteBlock>>>,
    /// 限制总缓冲并发占用不超全局上限
    permits: Arc<Semaphore>,
    disk_io: DiskIoEngine,
}

impl BufferPool {
    pub fn new(capacity_mb: u32, block_size_mb: u32, disk_io: DiskIoEngine) -> Self {
        let cap_mb = capacity_mb.clamp(16, 128) as u64;
        let blk_mb = block_size_mb.clamp(1, 16) as usize;
        let capacity_bytes = cap_mb * 1024 * 1024;
        let block_size = blk_mb * 1024 * 1024;
        let max_blocks = ((capacity_bytes as usize) / block_size).max(4);

        let pool = Self {
            capacity_bytes: Arc::new(AtomicU64::new(capacity_bytes)),
            block_size: Arc::new(AtomicUsize::new(block_size)),
            used_bytes: Arc::new(AtomicU64::new(0)),
            total_flushed_bytes: Arc::new(AtomicU64::new(0)),
            free_blocks: Arc::new(Mutex::new(Vec::with_capacity(max_blocks))),
            active_blocks: Arc::new(Mutex::new(HashMap::new())),
            permits: Arc::new(Semaphore::new(max_blocks)),
            disk_io,
        };

        pool.spawn_periodic_flusher();
        pool
    }

    /// 供单元测试使用的细粒度构造器（以字节为单位）
    #[cfg(test)]
    pub fn with_exact_bytes(capacity_bytes: u64, block_size: usize, disk_io: DiskIoEngine) -> Self {
        let max_blocks = ((capacity_bytes as usize) / block_size.max(1)).max(2);
        let pool = Self {
            capacity_bytes: Arc::new(AtomicU64::new(capacity_bytes)),
            block_size: Arc::new(AtomicUsize::new(block_size)),
            used_bytes: Arc::new(AtomicU64::new(0)),
            total_flushed_bytes: Arc::new(AtomicU64::new(0)),
            free_blocks: Arc::new(Mutex::new(Vec::with_capacity(max_blocks))),
            active_blocks: Arc::new(Mutex::new(HashMap::new())),
            permits: Arc::new(Semaphore::new(max_blocks)),
            disk_io,
        };
        pool.spawn_periodic_flusher();
        pool
    }

    /// 定时触发刷盘：每 500ms 扫描未满但已有数据的缓冲块并提交异步 I/O 队列
    fn spawn_periodic_flusher(&self) {
        let pool = self.clone();
        let fut = async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(500));
            loop {
                ticker.tick().await;
                let stale_keys: Vec<(String, u32)> = {
                    let guard = pool.active_blocks.lock().unwrap();
                    guard
                        .iter()
                        .filter(|(_, blk)| {
                            !blk.data.is_empty()
                                && blk.last_write.elapsed() >= Duration::from_millis(450)
                        })
                        .map(|(k, _)| k.clone())
                        .collect()
                };

                for (task_id, seg_id) in stale_keys {
                    let _ = pool.flush_segment(&task_id, seg_id).await;
                }
            }
        };

        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(fut);
        } else {
            tauri::async_runtime::spawn(fut);
        }
    }

    /// 动态调整缓冲池参数
    pub fn reconfigure(&self, capacity_mb: u32, block_size_mb: u32) {
        let cap_mb = capacity_mb.clamp(16, 128) as u64;
        let blk_mb = block_size_mb.clamp(1, 16) as usize;
        self.capacity_bytes
            .store(cap_mb * 1024 * 1024, Ordering::Relaxed);
        self.block_size
            .store(blk_mb * 1024 * 1024, Ordering::Relaxed);
    }

    fn acquire_buffer(&self) -> Vec<u8> {
        let blk_size = self.block_size.load(Ordering::Relaxed);
        let mut free = self.free_blocks.lock().unwrap();
        if let Some(mut buf) = free.pop() {
            buf.clear();
            buf
        } else {
            Vec::with_capacity(blk_size)
        }
    }

    /// 写入分片数据到内存缓冲池；满块或不连续偏移时自动刷盘
    pub async fn write_buffered(
        &self,
        task_id: &str,
        segment_id: u32,
        file: Arc<File>,
        mut offset: u64,
        mut slice: &[u8],
    ) -> io::Result<()> {
        while !slice.is_empty() {
            let block_limit = self.block_size.load(Ordering::Relaxed);
            let key = (task_id.to_string(), segment_id);

            // 检查现有块是否与新偏移连续；不连续则先刷盘
            let need_flush_first = {
                let guard = self.active_blocks.lock().unwrap();
                if let Some(blk) = guard.get(&key) {
                    blk.start_offset + (blk.data.len() as u64) != offset
                        || blk.data.len() >= block_limit
                } else {
                    false
                }
            };

            if need_flush_first {
                self.flush_segment(task_id, segment_id).await?;
            }

            // 如果当前还没有活跃块，申请缓冲槽位
            let has_block = {
                let guard = self.active_blocks.lock().unwrap();
                guard.contains_key(&key)
            };

            if !has_block {
                let _permit = self
                    .permits
                    .acquire()
                    .await
                    .map_err(|_| io::Error::new(io::ErrorKind::Other, "buffer pool closed"))?;
                // 许可随块一起持有并在 flush 后释放，这里用 forget 并在归还时 add_permits(1)
                _permit.forget();

                let buf = self.acquire_buffer();
                let mut guard = self.active_blocks.lock().unwrap();
                guard.insert(
                    key.clone(),
                    ActiveWriteBlock {
                        task_id: task_id.to_string(),
                        file: file.clone(),
                        start_offset: offset,
                        data: buf,
                        last_write: Instant::now(),
                    },
                );
            }

            let (written_now, should_flush) = {
                let mut guard = self.active_blocks.lock().unwrap();
                let blk = guard.get_mut(&key).expect("active block just inserted");
                let space = block_limit.saturating_sub(blk.data.len());
                let take = space.min(slice.len());
                blk.data.extend_from_slice(&slice[..take]);
                blk.last_write = Instant::now();
                self.used_bytes.fetch_add(take as u64, Ordering::Relaxed);
                (take, blk.data.len() >= block_limit)
            };

            offset += written_now as u64;
            slice = &slice[written_now..];

            // 满额触发：立即推送至异步磁盘 I/O 队列
            if should_flush {
                self.flush_segment(task_id, segment_id).await?;
            }
        }

        Ok(())
    }

    /// 刷盘指定分片的脏块，并将内存块归还至复用池
    pub async fn flush_segment(&self, task_id: &str, segment_id: u32) -> io::Result<usize> {
        let key = (task_id.to_string(), segment_id);
        let removed = {
            let mut guard = self.active_blocks.lock().unwrap();
            guard.remove(&key)
        };

        let Some(blk) = removed else {
            return Ok(0);
        };

        let len = blk.data.len();
        if len == 0 {
            self.return_buffer(blk.data);
            self.permits.add_permits(1);
            return Ok(0);
        }

        let free_blocks = self.free_blocks.clone();
        let cap_limit = self.capacity_bytes.clone();
        let blk_size = self.block_size.clone();
        let permits = self.permits.clone();
        let used_bytes = self.used_bytes.clone();
        let total_flushed = self.total_flushed_bytes.clone();

        let return_cb: Arc<dyn Fn(Vec<u8>) + Send + Sync> = Arc::new(move |mut buf: Vec<u8>| {
            let bytes = buf.len() as u64;
            used_bytes.fetch_sub(bytes.min(used_bytes.load(Ordering::Relaxed)), Ordering::Relaxed);
            total_flushed.fetch_add(bytes, Ordering::Relaxed);
            buf.clear();

            let max_cached = ((cap_limit.load(Ordering::Relaxed) as usize)
                / blk_size.load(Ordering::Relaxed).max(1))
            .max(4);
            let mut pool = free_blocks.lock().unwrap();
            if pool.len() < max_cached {
                pool.push(buf);
            }
            permits.add_permits(1);
        });

        self.disk_io
            .submit_write(blk.file, blk.start_offset, blk.data, blk.task_id, Some(return_cb))
            .await
    }

    /// 刷盘某个任务的所有活跃分片缓冲块
    pub async fn flush_task(&self, task_id: &str) -> io::Result<()> {
        let keys: Vec<(String, u32)> = {
            let guard = self.active_blocks.lock().unwrap();
            guard
                .keys()
                .filter(|(tid, _)| tid == task_id)
                .cloned()
                .collect()
        };

        for (tid, seg_id) in keys {
            self.flush_segment(&tid, seg_id).await?;
        }
        Ok(())
    }

    /// 返回某任务当前在内存中尚未落盘的字节偏移区间与总字节数（供 UI 热图展示“缓冲中”）
    pub fn task_buffered_info(&self, task_id: &str) -> (u64, Vec<(u64, u64)>) {
        let guard = self.active_blocks.lock().unwrap();
        let mut total = 0u64;
        let mut ranges = Vec::new();
        for ((tid, _), blk) in guard.iter() {
            if tid == task_id && !blk.data.is_empty() {
                let len = blk.data.len() as u64;
                total += len;
                ranges.push((blk.start_offset, blk.start_offset + len.saturating_sub(1)));
            }
        }
        (total, ranges)
    }

    pub fn snapshot(&self) -> BufferPoolSnapshot {
        let active_blocks = self.active_blocks.lock().unwrap().len();
        BufferPoolSnapshot {
            used_bytes: self.used_bytes.load(Ordering::Relaxed),
            capacity_bytes: self.capacity_bytes.load(Ordering::Relaxed),
            active_blocks,
            pending_flushes: self.disk_io.pending_ops(),
            total_flushed_bytes: self.total_flushed_bytes.load(Ordering::Relaxed),
        }
    }

    fn return_buffer(&self, mut buf: Vec<u8>) {
        buf.clear();
        let mut free = self.free_blocks.lock().unwrap();
        if free.len() < 32 {
            free.push(buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_buffer_pool_full_and_timed_flush() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("buffered.bin");
        let disk = DiskIoEngine::new(32);
        let pool = BufferPool::with_exact_bytes(4096, 1024, disk);
        let file = DiskIoEngine::prepare_file(path.clone(), Some(2500))
            .await
            .unwrap();

        // 写入 1500 字节：前 1024 字节触发满额刷盘，后 476 字节滞留缓冲池
        let data: Vec<u8> = (0..2500).map(|i| (i % 251) as u8).collect();
        pool.write_buffered("task-a", 0, file.clone(), 0, &data[..1500])
            .await
            .unwrap();

        let (buffered, ranges) = pool.task_buffered_info("task-a");
        assert_eq!(buffered, 476);
        assert_eq!(ranges, vec![(1024, 1499)]);

        // 写入剩余 1000 字节，并显式刷盘验证完整落盘
        pool.write_buffered("task-a", 0, file.clone(), 1500, &data[1500..])
            .await
            .unwrap();
        pool.flush_task("task-a").await.unwrap();

        let (buffered_after, _) = pool.task_buffered_info("task-a");
        assert_eq!(buffered_after, 0);

        let on_disk = std::fs::read(&path).unwrap();
        assert_eq!(on_disk, data);
    }
}
