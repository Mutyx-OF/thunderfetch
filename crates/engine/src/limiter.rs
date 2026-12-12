//! Optional aggregate bandwidth limiter.
//!
//! A single token-bucket clock is shared by every worker in the engine. Each
//! flush reserves its own time slot, so N workers still respect one aggregate
//! ceiling instead of N times the limit. `None` means unrestricted, which is
//! the default and costs one relaxed atomic load per flush.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

/// Aggregate byte-rate governor.
pub struct RateLimiter {
    bytes_per_second: AtomicU64,
    next_slot: Mutex<Option<Instant>>,
}

impl RateLimiter {
    /// Unrestricted limiter.
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            bytes_per_second: AtomicU64::new(0),
            next_slot: Mutex::new(None),
        })
    }

    /// Set the ceiling in bytes per second. `0` disables the limiter.
    pub fn set_rate(&self, bytes_per_second: u64) {
        self.bytes_per_second
            .store(bytes_per_second, Ordering::Relaxed);
        if bytes_per_second == 0 {
            *self.next_slot.lock() = None;
        }
    }

    /// Set the ceiling in megabits per second.
    pub fn set_mbps(&self, mbps: Option<u32>) {
        self.set_rate(mbps.map(|value| u64::from(value) * 1_000_000 / 8).unwrap_or(0));
    }

    /// Current ceiling in bytes per second, `0` when unrestricted.
    pub fn rate(&self) -> u64 {
        self.bytes_per_second.load(Ordering::Relaxed)
    }

    /// Wait until `bytes` worth of bandwidth is available.
    ///
    /// The wait is computed from a monotonic slot cursor, so concurrent callers
    /// queue fairly and the average rate converges on the configured ceiling.
    pub async fn acquire(&self, bytes: u64) {
        let rate = self.bytes_per_second.load(Ordering::Relaxed);
        if rate == 0 || bytes == 0 {
            return;
        }

        let delay = {
            let mut slot = self.next_slot.lock();
            let now = Instant::now();
            let start = slot.map(|next| next.max(now)).unwrap_or(now);
            let cost = Duration::from_secs_f64(bytes as f64 / rate as f64);
            *slot = Some(start + cost);
            start.saturating_duration_since(now)
        };

        if delay > Duration::ZERO {
            tokio::time::sleep(delay).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unlimited_is_immediate() {
        let limiter = RateLimiter::new();
        let started = Instant::now();
        limiter.acquire(8 * 1024 * 1024).await;
        assert!(started.elapsed() < Duration::from_millis(50));
    }

    #[tokio::test]
    async fn rate_is_stored_in_bytes() {
        let limiter = RateLimiter::new();
        limiter.set_mbps(Some(8));
        assert_eq!(limiter.rate(), 1_000_000);
        limiter.set_mbps(None);
        assert_eq!(limiter.rate(), 0);
    }
}
