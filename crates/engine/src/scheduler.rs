//! Lock-free range allocation with cooperative tail stealing.
//!
//! The data path never takes a lock: workers allocate fresh byte ranges from an
//! [`AtomicU64`] cursor and steal from a [`crossbeam_deque::Injector`]. A short
//! registry mutex is touched only when a lease opens, shrinks or closes, which
//! is a handful of times per megabyte, not per packet.
//!
//! # Stealing model
//!
//! Each live lease owns an `end` sentinel (`Arc<AtomicU64>`). A worker that runs
//! dry looks for the lease with the largest unsent tail, shrinks that lease's
//! sentinel to its midpoint, and takes `[midpoint, old_end)`. The victim notices
//! the new sentinel after its next flush and finishes early, so no worker waits
//! for a slow connection and there is no fixed "tail" straggler.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crossbeam_deque::{Injector, Steal};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

/// Smallest byte range worth handing to a worker. Below this the per-request
/// overhead (TLS, headers) dominates, so tails are merged instead of split.
pub const MIN_CHUNK: u64 = 256 * 1024;

/// Half-open byte range `[start, end)` in the destination file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Range {
    /// First byte, inclusive.
    pub start: u64,
    /// Last byte plus one.
    pub end: u64,
}

impl Range {
    /// Construct a range. Empty or inverted ranges are clamped by `len`.
    pub fn new(start: u64, end: u64) -> Self {
        Self { start, end }
    }

    /// Number of bytes covered.
    pub fn len(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }

    /// True when the range covers no bytes.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Split at an absolute offset, returning `(head, tail)`.
    pub fn split_at(&self, pivot: u64) -> (Range, Range) {
        let mid = pivot.clamp(self.start, self.end);
        (
            Range::new(self.start, mid),
            Range::new(mid, self.end),
        )
    }

    /// Split in half, preferring the head.
    pub fn halves(&self) -> (Range, Range) {
        let mid = self.start + self.len() / 2;
        self.split_at(mid)
    }

    /// True when `offset` falls inside the range.
    pub fn contains(&self, offset: u64) -> bool {
        offset >= self.start && offset < self.end
    }
}

/// UI-facing snapshot of one worker's lease. Serialized to the frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentView {
    /// Absolute first byte.
    pub start: u64,
    /// Absolute end, exclusive, after any steals.
    pub end: u64,
    /// Bytes committed by this worker.
    pub written: u64,
    /// Worker id (1-based).
    pub worker: u32,
    /// True when this lease was created by a steal.
    pub stolen: bool,
}

impl SegmentView {
    /// Fraction of this lease that is on disk, clamped to `0..=1`.
    pub fn fill(&self) -> f64 {
        let len = self.end.saturating_sub(self.start);
        if len == 0 {
            return 1.0;
        }
        (self.written as f64 / len as f64).clamp(0.0, 1.0)
    }
}

/// A repaired claim on a byte range.
pub struct Claim {
    /// Lease identifier, unique per claim over the queue lifetime.
    pub id: u64,
    /// Worker that owns the claim.
    pub worker: u32,
    /// The (possibly wider) original range. The live limit is `end`.
    pub range: Range,
    /// Live end sentinel; shrinking it ends the claim early.
    pub end: Arc<AtomicU64>,
    /// Absolute write cursor, updated by the worker after each flush.
    pub position: Arc<AtomicU64>,
    /// True when the range came from another worker.
    pub stolen: bool,
}

struct Lease {
    id: u64,
    worker: u32,
    start: u64,
    end: Arc<AtomicU64>,
    position: Arc<AtomicU64>,
    stolen: bool,
}

/// Shared range queue for one download.
pub struct WorkQueue {
    total: u64,
    chunk: u64,
    min_chunk: u64,
    /// Bytes already on disk before this queue was built (resume baseline).
    baseline: u64,
    cursor: AtomicU64,
    closed: AtomicU64,
    injector: Injector<Range>,
    leases: Mutex<Vec<Lease>>,
    next_id: AtomicU64,
}

impl WorkQueue {
    /// Queue for a fresh download covering `0..total`.
    ///
    /// Nothing is on disk yet, so the completed baseline is zero. Setting it
    /// to `total` here would make the queue look finished before the first
    /// worker writes and leave a zero-filled file behind.
    pub fn new(total: u64, chunk: u64, min_chunk: u64) -> Arc<Self> {
        Self::build(total, chunk, min_chunk, Vec::new(), 0)
    }

    /// Queue that only covers `missing` ranges, used after a resume.
    ///
    /// The sequential cursor is parked at `total`, so no fresh allocation can
    /// ever touch bytes that are already on disk.
    pub fn resume(total: u64, missing: Vec<Range>, chunk: u64, min_chunk: u64) -> Arc<Self> {
        let missing_bytes: u64 = missing.iter().map(Range::len).sum();
        let baseline = total.saturating_sub(missing_bytes);
        let queue = Self::build(total, chunk, min_chunk, missing, baseline);
        queue.cursor.store(total, Ordering::Release);
        queue
    }

    fn build(
        total: u64,
        chunk: u64,
        min_chunk: u64,
        missing: Vec<Range>,
        baseline: u64,
    ) -> Arc<Self> {
        let chunk = chunk.max(1);
        let queue = Arc::new(Self {
            total,
            chunk,
            min_chunk: min_chunk.max(1),
            baseline,
            cursor: AtomicU64::new(0),
            closed: AtomicU64::new(0),
            injector: Injector::new(),
            leases: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
        });
        for range in missing {
            queue.seed_range(range);
        }
        queue
    }

    /// Split `range` into chunk-sized pieces and publish them.
    fn seed_range(&self, range: Range) {
        let mut cursor = range.start;
        while cursor < range.end {
            let end = (cursor + self.chunk).min(range.end);
            self.injector.push(Range::new(cursor, end));
            cursor = end;
        }
    }

    /// Total file size.
    pub fn total(&self) -> u64 {
        self.total
    }

    /// Bytes finished across closed and live leases, including the resume
    /// baseline of bytes that were already on disk when the queue was built.
    pub fn completed(&self) -> u64 {
        let mut done = self.baseline + self.closed.load(Ordering::Relaxed);
        for lease in self.leases.lock().iter() {
            // A stolen lease can flush one buffer past its new end. Those bytes
            // belong to the thief, so count only up to the live end.
            let end = lease.end.load(Ordering::Relaxed);
            let position = lease.position.load(Ordering::Relaxed).min(end);
            done += position.saturating_sub(lease.start);
        }
        done.min(self.total)
    }

    /// True when nothing is left to hand out and no lease is live.
    pub fn is_exhausted(&self) -> bool {
        self.cursor.load(Ordering::Acquire) >= self.total
            && self.leases.lock().is_empty()
            && self.injector.is_empty()
    }

    /// Claim the next range, preferring recycled tail chunks over the cursor.
    ///
    /// Returns `None` when the whole file is allocated and no lease has a
    /// splittable tail left.
    pub fn claim(&self, worker: u32) -> Option<Claim> {
        let (range, stolen) = match self.pop_available() {
            Some(range) => (range, false),
            None => (self.steal(worker)?, true),
        };

        let end = Arc::new(AtomicU64::new(range.end));
        let position = Arc::new(AtomicU64::new(range.start));
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);

        self.leases.lock().push(Lease {
            id,
            worker,
            start: range.start,
            end: Arc::clone(&end),
            position: Arc::clone(&position),
            stolen,
        });

        Some(Claim {
            id,
            worker,
            range,
            end,
            position,
            stolen,
        })
    }

    fn pop_available(&self) -> Option<Range> {
        loop {
            match self.injector.steal() {
                Steal::Success(range) => return Some(range),
                Steal::Retry => continue,
                Steal::Empty => break,
            }
        }
        let start = self.cursor.fetch_add(self.chunk, Ordering::AcqRel);
        if start >= self.total {
            return None;
        }
        Some(Range::new(start, (start + self.chunk).min(self.total)))
    }

    /// Take half of the largest remaining lease owned by another worker.
    fn steal(&self, worker: u32) -> Option<Range> {
        let mut leases = self.leases.lock();
        let victim = leases
            .iter_mut()
            .filter(|lease| lease.worker != worker)
            .filter_map(|lease| {
                let end = lease.end.load(Ordering::Relaxed);
                let remaining = end.saturating_sub(lease.position.load(Ordering::Relaxed));
                (remaining >= self.min_chunk.saturating_mul(2)).then_some((remaining, lease))
            })
            .max_by_key(|(remaining, _)| *remaining)
            .map(|(_, lease)| lease)?;

        let end = victim.end.load(Ordering::SeqCst);
        let position = victim.position.load(Ordering::SeqCst);
        let cut = position + (end.saturating_sub(position) / 2);
        victim.end.store(cut, Ordering::SeqCst);
        Some(Range::new(cut, end))
    }

    /// Return an unfinished slice to the front of the queue after an error.
    pub fn requeue(&self, range: Range) {
        if !range.is_empty() {
            self.injector.push(range);
        }
    }

    /// Close a claim and account for its written bytes.
    ///
    /// The count stops at the live end. A worker that loses its tail keeps
    /// flushing until its next sentinel read, so its cursor can pass the cut
    /// the thief now owns. Counting those bytes twice would make the queue
    /// look finished while a chunk is still missing, and the engine would then
    /// abort the workers and leave a zero-filled hole in the file.
    pub fn finish(&self, claim: &Claim) {
        let written = claim
            .position
            .load(Ordering::Acquire)
            .min(claim.end.load(Ordering::Acquire))
            .saturating_sub(claim.range.start);
        self.closed.fetch_add(written, Ordering::Relaxed);
        self.leases.lock().retain(|lease| lease.id != claim.id);
    }

    /// Snapshot of live leases for the segmented progress bar.
    pub fn segments(&self) -> Vec<SegmentView> {
        self.leases
            .lock()
            .iter()
            .map(|lease| {
                let end = lease.end.load(Ordering::Relaxed);
                let position = lease.position.load(Ordering::Relaxed);
                SegmentView {
                    start: lease.start,
                    end,
                    written: position.saturating_sub(lease.start).min(end - lease.start),
                    worker: lease.worker,
                    stolen: lease.stolen,
                }
            })
            .collect()
    }

    /// Un-downloaded byte count, used for adaptive decisions and ETA.
    pub fn remaining(&self) -> u64 {
        self.total.saturating_sub(self.completed())
    }

    /// Live worker count.
    pub fn active_workers(&self) -> usize {
        self.leases.lock().len()
    }

    /// Original end of a claim, kept for diagnostics.
    pub fn claim_len(claim: &Claim) -> u64 {
        claim.range.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn halves_cover_original_range() {
        let range = Range::new(0, 1000);
        let (a, b) = range.halves();
        assert_eq!(a, Range::new(0, 500));
        assert_eq!(b, Range::new(500, 1000));
        assert_eq!(a.len() + b.len(), range.len());
    }

    #[test]
    fn split_at_clamps_to_range() {
        let range = Range::new(100, 200);
        let (a, b) = range.split_at(1_000);
        assert_eq!(a, Range::new(100, 200));
        assert!(b.is_empty());
    }

    #[test]
    fn allocator_covers_file_exactly_once() {
        let queue = WorkQueue::new(10_000, 1_000, MIN_CHUNK);
        let mut seen = HashSet::new();
        let mut claims = Vec::new();
        while let Some(claim) = queue.claim(1) {
            for byte in claim.range.start..claim.range.end {
                assert!(seen.insert(byte), "byte {byte} handed out twice");
            }
            claims.push(claim);
        }
        assert_eq!(seen.len(), 10_000);
        assert_eq!(claims.len(), 10);
        assert!(queue.is_exhausted() || !queue.leases.lock().is_empty());
    }

    #[test]
    fn fresh_queue_starts_empty() {
        let queue = WorkQueue::new(10_000, 1_000, MIN_CHUNK);
        assert_eq!(queue.completed(), 0);
        assert_eq!(queue.remaining(), 10_000);
        assert!(!queue.is_exhausted());
    }

    #[test]
    fn resume_queue_counts_bytes_already_on_disk() {
        let queue = WorkQueue::resume(
            10_000,
            vec![Range::new(4_000, 10_000)],
            1_000,
            MIN_CHUNK,
        );
        assert_eq!(queue.completed(), 4_000);
        assert_eq!(queue.remaining(), 6_000);
    }

    #[test]
    fn stolen_overtake_is_not_counted_twice() {
        // One chunk only, so the second claim must steal instead of allocating.
        let queue = WorkQueue::new(1024 * 1024, 1024 * 1024, 64 * 1024);
        let victim = queue.claim(1).expect("victim claim");
        assert_eq!(victim.range, Range::new(0, 1024 * 1024));

        victim.position.store(700 * 1024, Ordering::SeqCst);
        let thief = queue.claim(2).expect("thief claim");
        assert!(thief.stolen);
        let cut = 700 * 1024 + (1024 * 1024 - 700 * 1024) / 2;
        assert_eq!(thief.range.start, cut);

        // The victim flushes one more buffer that runs past the new cut.
        victim.position.store(900 * 1024, Ordering::SeqCst);
        queue.finish(&victim);
        assert_eq!(queue.completed(), cut);

        thief.position.store(thief.range.end, Ordering::SeqCst);
        queue.finish(&thief);
        assert_eq!(queue.completed(), 1024 * 1024);
        assert!(queue.completed() <= queue.total());
    }

    #[test]
    fn steal_shrinks_victim_and_returns_prior_tail() {
        let queue = WorkQueue::new(1_000_000, 1_000_000, MIN_CHUNK);
        let victim = queue.claim(1).expect("first claim");
        assert_eq!(victim.range, Range::new(0, 1_000_000));

        // Pretend the victim has written 100 KiB of its 1 MiB range.
        victim.position.store(102_400, Ordering::SeqCst);

        let thief = queue.claim(2).expect("stolen claim");
        assert!(thief.stolen);
        assert_eq!(thief.range.start, victim.end.load(Ordering::SeqCst));
        assert_eq!(thief.range.end, 1_000_000);
        assert!(thief.range.len() >= MIN_CHUNK);
    }
}
