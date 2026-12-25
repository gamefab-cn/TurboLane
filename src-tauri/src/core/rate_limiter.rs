use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::time::{Duration, Instant};

struct BucketState {
    tokens: f64,
    last_refill: Instant,
}

/// 异步令牌桶限速器（单向）
#[derive(Clone)]
pub struct TokenBucket {
    /// 每秒允许字节数；0 表示不限速
    rate_bps: Arc<AtomicU64>,
    state: Arc<Mutex<BucketState>>,
}

impl TokenBucket {
    pub fn new(rate_bps: u64) -> Self {
        Self {
            rate_bps: Arc::new(AtomicU64::new(rate_bps)),
            state: Arc::new(Mutex::new(BucketState {
                tokens: rate_bps as f64,
                last_refill: Instant::now(),
            })),
        }
    }

    pub fn set_rate_bps(&self, rate_bps: u64) {
        self.rate_bps.store(rate_bps, Ordering::Relaxed);
    }

    pub fn rate_bps(&self) -> u64 {
        self.rate_bps.load(Ordering::Relaxed)
    }

    /// 申请发送/接收 `bytes` 字节的令牌；若当前桶余量不足则异步休眠等待补充
    pub async fn acquire(&self, bytes: usize) {
        let rate = self.rate_bps.load(Ordering::Relaxed);
        if rate == 0 || bytes == 0 {
            return;
        }

        let mut remaining = bytes as f64;
        while remaining > 0.0 {
            let current_rate = self.rate_bps.load(Ordering::Relaxed);
            if current_rate == 0 {
                return;
            }
            let rate_f = current_rate as f64;
            // 突发上限取 max(rate, 256KB) 以避免大包死等
            let burst = rate_f.max(256.0 * 1024.0);

            let sleep_duration = {
                let mut guard = self.state.lock().await;
                let now = Instant::now();
                let elapsed = now.duration_since(guard.last_refill).as_secs_f64();
                guard.last_refill = now;
                guard.tokens = (guard.tokens + elapsed * rate_f).min(burst);

                if guard.tokens >= remaining {
                    guard.tokens -= remaining;
                    remaining = 0.0;
                    None
                } else if guard.tokens > 0.0 {
                    remaining -= guard.tokens;
                    guard.tokens = 0.0;
                    let wait_secs = (remaining / rate_f).min(0.25);
                    Some(Duration::from_secs_f64(wait_secs.max(0.005)))
                } else {
                    let wait_secs = (remaining / rate_f).min(0.25);
                    Some(Duration::from_secs_f64(wait_secs.max(0.005)))
                }
            };

            if let Some(dur) = sleep_duration {
                tokio::time::sleep(dur).await;
            }
        }
    }
}

/// 双向令牌桶限速器（下载 / 上传独立控制）
#[derive(Clone)]
pub struct RateLimiter {
    pub download: TokenBucket,
    pub upload: TokenBucket,
}

impl RateLimiter {
    pub fn new(download_bps: u64, upload_bps: u64) -> Self {
        Self {
            download: TokenBucket::new(download_bps),
            upload: TokenBucket::new(upload_bps),
        }
    }

    pub fn update_limits_kbps(&self, download_kbps: u64, upload_kbps: u64) {
        self.download.set_rate_bps(download_kbps.saturating_mul(1024));
        self.upload.set_rate_bps(upload_kbps.saturating_mul(1024));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_unlimited_is_immediate() {
        let limiter = RateLimiter::new(0, 0);
        let start = Instant::now();
        limiter.download.acquire(10 * 1024 * 1024).await;
        assert!(start.elapsed() < Duration::from_millis(50));
    }

    #[tokio::test]
    async fn test_rate_limit_throttles() {
        // 100 KB/s，初始桶满 100KB，再额外申请 50KB 应耗时约 0.5s
        let bucket = TokenBucket::new(100 * 1024);
        // 消耗初始突发
        bucket.acquire(100 * 1024).await;
        let start = Instant::now();
        bucket.acquire(30 * 1024).await;
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(200),
            "expected throttle >= 200ms, got {:?}",
            elapsed
        );
    }
}
