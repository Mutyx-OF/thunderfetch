//! Crash-safe resume state.
//!
//! Completed byte ranges are coalesced in memory and flushed to a redb table
//! every 1.5 seconds. After a crash or an app quit, the engine loads the
//! interval set, rebuilds the range queue from the missing gaps and reopens the
//! preallocated file. No downloaded byte is fetched twice.

use std::collections::HashMap;
use std::path::Path;

use redb::{Database, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};

use crate::error::{EngineError, Result};

const TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("downloads");

/// A half-open byte interval as stored on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredRange {
    /// First byte, inclusive.
    pub start: u64,
    /// Last byte plus one.
    pub end: u64,
}

impl StoredRange {
    /// Build a new interval.
    pub fn new(start: u64, end: u64) -> Self {
        Self { start, end }
    }

    /// Covered bytes.
    pub fn len(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }

    /// True for empty intervals.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Everything needed to resume one download after a restart.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedDownload {
    /// Stable download id (UUID string).
    pub id: String,
    /// Source URL; can be refreshed without losing completed ranges.
    pub url: String,
    /// Destination file path.
    pub path: String,
    /// Display filename.
    pub filename: String,
    /// Total size in bytes.
    pub total: u64,
    /// Coalesced completed intervals.
    pub completed: Vec<StoredRange>,
    /// Strong validator from the probe, when present.
    pub etag: Option<String>,
    /// Weak validator fallback.
    pub last_modified: Option<String>,
    /// Expected SHA-256, when supplied by the user.
    pub sha256: Option<String>,
    /// Directory that receives the finished file.
    #[serde(default)]
    pub destination: String,
    /// Request headers captured from the browser extension.
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    /// True when the user pressed Pause. Such a job stays paused on the next
    /// launch; only jobs that were running resume by themselves.
    #[serde(default)]
    pub paused_by_user: bool,
    /// Unix milliseconds of the last checkpoint.
    pub updated_at_ms: u128,
}

impl PersistedDownload {
    /// Bytes already on disk.
    pub fn downloaded(&self) -> u64 {
        self.completed.iter().map(StoredRange::len).sum()
    }
}

/// Normalized, coalesced set of byte intervals.
///
/// Insertions are cheap appends; [`IntervalSet::normalize`] sorts and merges
/// once per checkpoint. Overlaps are impossible in normal operation but are
/// still merged, so a corrupted checkpoint cannot double count.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntervalSet {
    ranges: Vec<StoredRange>,
}

impl IntervalSet {
    /// Empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Build from previously normalized ranges.
    pub fn from_ranges(ranges: Vec<StoredRange>) -> Self {
        let mut set = Self { ranges };
        set.normalize();
        set
    }

    /// Append one interval. Call [`normalize`](Self::normalize) before reading.
    pub fn insert(&mut self, start: u64, end: u64) {
        if end > start {
            self.ranges.push(StoredRange::new(start, end));
        }
    }

    /// Sort and merge touching or overlapping intervals.
    pub fn normalize(&mut self) {
        if self.ranges.len() < 2 {
            return;
        }
        self.ranges
            .sort_unstable_by_key(|range| (range.start, range.end));
        let mut merged: Vec<StoredRange> = Vec::with_capacity(self.ranges.len());
        for range in self.ranges.drain(..) {
            match merged.last_mut() {
                Some(last) if range.start <= last.end => {
                    last.end = last.end.max(range.end);
                }
                _ => merged.push(range),
            }
        }
        self.ranges = merged;
    }

    /// Total covered bytes. Call `normalize` first for a correct value.
    pub fn total(&self) -> u64 {
        self.ranges.iter().map(StoredRange::len).sum()
    }

    /// Normalized intervals.
    pub fn ranges(&self) -> &[StoredRange] {
        &self.ranges
    }

    /// True when `offset` is covered by a normalized interval.
    pub fn contains(&self, offset: u64) -> bool {
        self.ranges
            .iter()
            .any(|range| offset >= range.start && offset < range.end)
    }

    /// Gaps that still need downloading for a file of `total` bytes.
    pub fn missing(&self, total: u64) -> Vec<StoredRange> {
        let mut missing = Vec::new();
        let mut cursor = 0u64;
        for range in &self.ranges {
            if range.start > cursor {
                missing.push(StoredRange::new(cursor, range.start.min(total)));
            }
            cursor = cursor.max(range.end.min(total));
        }
        if cursor < total {
            missing.push(StoredRange::new(cursor, total));
        }
        missing
    }
}

/// Fault-injected-free wrapper around the redb database.
pub struct StateStore {
    db: Database,
}

impl StateStore {
    /// Open or create the checkpoint database at `path`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        if let Some(parent) = path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let db = Database::create(path).map_err(state_err)?;
        // Materialize the table so reads never fail on a fresh database.
        let write = db.begin_write().map_err(state_err)?;
        {
            let _table = write.open_table(TABLE).map_err(state_err)?;
        }
        write.commit().map_err(state_err)?;
        Ok(Self { db })
    }

    /// Insert or replace one checkpoint.
    pub fn save(&self, record: &PersistedDownload) -> Result<()> {
        let payload = serde_json::to_vec(record)
            .map_err(|error| EngineError::State(error.to_string()))?;
        let write = self.db.begin_write().map_err(state_err)?;
        {
            let mut table = write.open_table(TABLE).map_err(state_err)?;
            table
                .insert(record.id.as_str(), payload.as_slice())
                .map_err(state_err)?;
        }
        write.commit().map_err(state_err)?;
        Ok(())
    }

    /// Load one checkpoint by id.
    pub fn load(&self, id: &str) -> Result<Option<PersistedDownload>> {
        let read = self.db.begin_read().map_err(state_err)?;
        let table = read.open_table(TABLE).map_err(state_err)?;
        let value = table.get(id).map_err(state_err)?;
        match value {
            Some(bytes) => {
                let payload = bytes.value();
                let record = serde_json::from_slice(payload)
                    .map_err(|error| EngineError::State(error.to_string()))?;
                Ok(Some(record))
            }
            None => Ok(None),
        }
    }

    /// All checkpoints, newest first.
    pub fn list(&self) -> Result<Vec<PersistedDownload>> {
        let read = self.db.begin_read().map_err(state_err)?;
        let table = read.open_table(TABLE).map_err(state_err)?;
        let mut out = Vec::new();
        for entry in table.iter().map_err(state_err)? {
            let (_, value) = entry.map_err(state_err)?;
            match serde_json::from_slice::<PersistedDownload>(value.value()) {
                Ok(record) => out.push(record),
                Err(error) => tracing::warn!(%error, "skipping unreadable checkpoint"),
            }
        }
        out.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
        Ok(out)
    }

    /// Delete a checkpoint (completed or removed download).
    pub fn remove(&self, id: &str) -> Result<()> {
        let write = self.db.begin_write().map_err(state_err)?;
        {
            let mut table = write.open_table(TABLE).map_err(state_err)?;
            table.remove(id).map_err(state_err)?;
        }
        write.commit().map_err(state_err)?;
        Ok(())
    }

    /// Load every checkpoint keyed by id.
    pub fn load_all(&self) -> Result<HashMap<String, PersistedDownload>> {
        Ok(self
            .list()?
            .into_iter()
            .map(|record| (record.id.clone(), record))
            .collect())
    }
}

fn state_err(error: impl std::fmt::Display) -> EngineError {
    EngineError::State(error.to_string())
}

/// Coalesce granular write acknowledgements into checkpoint intervals.
#[derive(Debug, Default)]
pub struct CheckpointBuffer {
    set: IntervalSet,
    dirty: bool,
}

impl CheckpointBuffer {
    /// Fresh buffer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a flushed write.
    pub fn record(&mut self, start: u64, end: u64) {
        self.set.insert(start, end);
        self.dirty = true;
    }

    /// Normalize and return a copy when something changed since the last call.
    pub fn take_if_dirty(&mut self) -> Option<IntervalSet> {
        if !self.dirty {
            return None;
        }
        self.set.normalize();
        self.dirty = false;
        Some(self.set.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_and_overlapping_ranges_merge() {
        let mut set = IntervalSet::new();
        set.insert(0, 10);
        set.insert(10, 20);
        set.insert(5, 15);
        set.insert(40, 50);
        set.normalize();
        assert_eq!(set.ranges(), &[StoredRange::new(0, 20), StoredRange::new(40, 50)]);
        assert_eq!(set.total(), 30);
    }

    #[test]
    fn missing_reports_every_gap() {
        let set = IntervalSet::from_ranges(vec![
            StoredRange::new(0, 10),
            StoredRange::new(20, 30),
        ]);
        assert_eq!(
            set.missing(50),
            vec![
                StoredRange::new(10, 20),
                StoredRange::new(30, 50)
            ]
        );
    }

    #[test]
    fn old_records_default_to_not_paused_by_user() {
        let record: PersistedDownload = serde_json::from_str(
            r#"{"id":"a","url":"https://e/x.iso","path":"/x.iso","filename":"x.iso","total":10,"completed":[],"etag":null,"lastModified":null,"sha256":null,"updatedAtMs":1}"#,
        )
        .expect("legacy record");
        assert!(!record.paused_by_user);
    }

    #[test]
    fn paused_flag_round_trips() {
        let record = PersistedDownload {
            id: "a".into(),
            url: "https://e/x.iso".into(),
            path: "/x.iso".into(),
            filename: "x.iso".into(),
            total: 10,
            completed: Vec::new(),
            etag: None,
            last_modified: None,
            sha256: None,
            destination: String::new(),
            headers: Vec::new(),
            paused_by_user: true,
            updated_at_ms: 1,
        };
        let text = serde_json::to_string(&record).expect("serialize");
        let back: PersistedDownload = serde_json::from_str(&text).expect("parse");
        assert!(back.paused_by_user);
    }

    #[test]
    fn full_file_has_no_gaps() {
        let set = IntervalSet::from_ranges(vec![StoredRange::new(0, 64)]);
        assert!(set.missing(64).is_empty());
    }
}
