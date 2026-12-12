//! Lock-free telemetry counters and 30 Hz friendly rate sampling.
//!
//! Workers only touch [`AtomicU64`] counters with `Relaxed` ordering. A single
//! UI ticker calls [`Telemetry::sample`], which derives a moving-average speed,
//! ETA and a 60-second history. No per-packet events cross the IPC boundary.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

/// Number of throughput samples kept for the sparkline (1 per second).
const HISTORY_LEN: usize = 60;

#[derive(Clone, Copy)]
struct RateSample {
    at: Instant,
    bytes: u64,
}

/// Shared counters for one download.
pub struct Telemetry {
    total: AtomicU64,
    written: AtomicU64,
    workers: AtomicU32,
    connections: AtomicU32,
    started: Instant,
    rate: Mutex<VecDeque<RateSample>>,
    history: Mutex<VecDeque<u64>>,
    last_history_push: Mutex<Option<Instant>>,
    peak_speed: AtomicU64,
}

/// Derived metrics for one tick.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    /// Bytes committed to disk.
    pub written: u64,
    /// Known total size in bytes, `0` when unknown.
    pub total: u64,
    /// Moving-average throughput in bytes per second.
    pub speed_bps: u64,
    /// Remaining seconds, `None` when unknown or idle.
    pub eta_secs: Option<f64>,
    /// Live worker count.
    pub active_workers: u32,
    /// Connection count requested for this download.
    pub connections: u32,
    /// Highest observed moving average.
    pub peak_bps: u64,
    /// Per-worker lease progress.
    pub segments: Vec<crate::scheduler::SegmentView>,
}

impl Telemetry {
    /// Create counters for a download of `total` bytes.
    pub fn new(total: u64) -> Arc<Self> {
        Arc::new(Self {
            total: AtomicU64::new(total),
            written: AtomicU64::new(0),
            workers: AtomicU32::new(0),
            connections: AtomicU32::new(0),
            started: Instant::now(),
            rate: Mutex::new(VecDeque::with_capacity(64)),
            history: Mutex::new(VecDeque::with_capacity(HISTORY_LEN)),
            last_history_push: Mutex::new(None),
            peak_speed: AtomicU64::new(0),
        })
    }

    /// Total bytes for this download.
    pub fn total(&self) -> u64 {
        self.total.load(Ordering::Relaxed)
    }

    /// Set the total after a size probe.
    pub fn set_total(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
    }

    /// Add freshly flushed bytes. Called once per coalesced write.
    pub fn add_written(&self, bytes: u64) {
        self.written.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Reset the committed counter (used when restarting a finished job).
    pub fn reset_written(&self, value: u64) {
        self.written.store(value, Ordering::Relaxed);
    }

    /// Bytes on disk.
    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Relaxed)
    }

    /// Publish the live worker count.
    pub fn set_workers(&self, workers: u32) {
        self.workers.store(workers, Ordering::Relaxed);
    }

    /// Publish the requested connection count.
    pub fn set_connections(&self, connections: u32) {
        self.connections.store(connections, Ordering::Relaxed);
    }

    /// Time since the download started.
    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// Average throughput since start.
    pub fn average_bps(&self) -> u64 {
        let secs = self.started.elapsed().as_secs_f64();
        if secs <= 0.0 {
            return 0;
        }
        (self.written() as f64 / secs) as u64
    }

    /// Derive a sample from the current counters.
    ///
    /// Safe to call at 30 Hz: the only locks guard tiny sample rings.
    pub fn sample(&self) -> Sample {
        let now = Instant::now();
        let written = self.written();
        let mut rate = self.rate.lock();
        rate.push_back(RateSample { at: now, bytes: written });
        let horizon = now.checked_sub(Duration::from_millis(500));
        while rate.len() > 2 {
            match (rate.front(), horizon) {
                (Some(front), Some(cut)) if front.at < cut => {
                    rate.pop_front();
                }
                _ => break,
            }
        }
        let (instant_bps, window) = match (rate.front(), rate.back()) {
            (Some(first), Some(last)) if rate.len() > 1 => {
                let secs = last.at.duration_since(first.at).as_secs_f64();
                if secs > 0.0 {
                    let delta = last.bytes.saturating_sub(first.bytes);
                    ((delta as f64 / secs) as u64, secs)
                } else {
                    (0, 0.0)
                }
            }
            _ => (0, 0.0),
        };
        drop(rate);

        if window > 0.0 {
            let peak = self.peak_speed.load(Ordering::Relaxed);
            if instant_bps > peak {
                self.peak_speed.store(instant_bps, Ordering::Relaxed);
            }
        }

        let total = self.total();
        let remaining = total.saturating_sub(written);
        let eta = if instant_bps > 0 && remaining > 0 {
            Some(remaining as f64 / instant_bps as f64)
        } else {
            None
        };

        self.push_history(instant_bps, now);

        Sample {
            written,
            total,
            speed_bps: instant_bps,
            eta_secs: eta,
            active_workers: self.workers.load(Ordering::Relaxed),
            connections: self.connections.load(Ordering::Relaxed),
            peak_bps: self.peak_speed.load(Ordering::Relaxed),
            segments: Vec::new(),
        }
    }

    fn push_history(&self, speed: u64, now: Instant) {
        let mut last = self.last_history_push.lock();
        let due = match *last {
            Some(at) => now.duration_since(at) >= Duration::from_millis(1000),
            None => true,
        };
        if due {
            *last = Some(now);
            let mut history = self.history.lock();
            if history.len() >= HISTORY_LEN {
                history.pop_front();
            }
            history.push_back(speed);
        }
    }

    /// Bandwidth history in bytes per second, oldest first.
    pub fn history(&self) -> Vec<u64> {
        self.history.lock().iter().copied().collect()
    }
}

/// Aggregate counters across all downloads, shared with the IPC ticker.
pub struct EngineCounters {
    connections: AtomicU32,
    disk_bytes: AtomicU64,
    active_downloads: AtomicU32,
}

impl Default for EngineCounters {
    fn default() -> Self {
        Self {
            connections: AtomicU32::new(0),
            disk_bytes: AtomicU64::new(0),
            active_downloads: AtomicU32::new(0),
        }
    }
}

impl EngineCounters {
    /// Store the live connection total.
    pub fn set_connections(&self, value: u32) {
        self.connections.store(value, Ordering::Relaxed);
    }

    /// Store bytes written across all downloads.
    pub fn set_disk_bytes(&self, value: u64) {
        self.disk_bytes.store(value, Ordering::Relaxed);
    }

    /// Add flushed bytes to the process-wide disk counter.
    pub fn add_disk_bytes(&self, value: u64) {
        self.disk_bytes.fetch_add(value, Ordering::Relaxed);
    }

    /// Store the active download count.
    pub fn set_active(&self, value: u32) {
        self.active_downloads.store(value, Ordering::Relaxed);
    }

    /// Current connection total.
    pub fn connections(&self) -> u32 {
        self.connections.load(Ordering::Relaxed)
    }

    /// Current disk byte total.
    pub fn disk_bytes(&self) -> u64 {
        self.disk_bytes.load(Ordering::Relaxed)
    }

    /// Current active download count.
    pub fn active(&self) -> u32 {
        self.active_downloads.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_and_eta() {
        let telemetry = Telemetry::new(1_000);
        telemetry.add_written(250);
        let sample = telemetry.sample();
        assert_eq!(sample.written, 250);
        assert_eq!(sample.total, 1_000);
        assert_eq!(sample.active_workers, 0);
    }

    #[test]
    fn history_is_bounded() {
        let telemetry = Telemetry::new(1);
        for _ in 0..HISTORY_LEN + 10 {
            telemetry.push_history(1, Instant::now() + Duration::from_secs(2));
        }
        assert!(telemetry.history().len() <= HISTORY_LEN);
    }
}
