//! Turbofetch download engine.
//!
//! The engine is a headless async crate with no UI dependencies. It probes a
//! URL, preallocates the destination, then runs a pool of workers that write
//! byte ranges directly at their final offsets. Workers use a lock-free range
//! cursor and cooperatively steal the tail of the slowest lease, so wall clock
//! time tracks the fastest connection rather than the slowest one.
//!
//! ```no_run
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! use std::path::PathBuf;
//! use std::sync::Arc;
//! use turbofetch_engine::{DownloadRequest, Engine, EngineConfig};
//!
//! let engine = Arc::new(Engine::open(EngineConfig::default(), "/tmp/tf-state.redb")?);
//! let job = engine
//!     .start(DownloadRequest {
//!         url: "https://example.com/big.iso".into(),
//!         destination: PathBuf::from("/tmp"),
//!         ..Default::default()
//!     })
//!     .await?;
//! println!("{} started", job.filename);
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_op_in_unsafe_fn)]
#![warn(missing_docs)]

pub mod capture;
pub mod error;
pub mod hls;
pub mod limiter;
pub mod media;
pub mod network;
pub mod scheduler;
pub mod state;
pub mod storage;
pub mod telemetry;
pub mod torrent;

pub use torrent::{TorrentFileEntry, TorrentManager, TorrentPreview, TorrentSnapshot};

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;
use parking_lot::Mutex;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::Serialize;
use tokio::sync::{mpsc, Semaphore};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use url::Url;
use uuid::Uuid;

use crate::error::{EngineError, Result};
use crate::limiter::RateLimiter;
use crate::network::{CongestionConfig, HttpClient, NetworkConfig, Protocol};
use crate::scheduler::{Range, SegmentView, WorkQueue};
use crate::state::{CheckpointBuffer, IntervalSet, PersistedDownload, StateStore};
use crate::storage::{checksum_file, destination_for, place_file, ChecksumAlgorithm, DirectFile};
use crate::telemetry::{EngineCounters, Telemetry};

/// Engine-wide tuning.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Hard cap on concurrent connections per file.
    pub max_connections: usize,
    /// Connections opened for the first sample window.
    pub initial_connections: usize,
    /// Byte granularity below which stealing stops.
    pub min_chunk: u64,
    /// Fresh byte ranges handed to a new worker.
    pub chunk_size: u64,
    /// Coalescing buffer per worker, flushed when full.
    pub write_buffer: usize,
    /// Maximum concurrent blocking writes.
    pub max_write_threads: usize,
    /// Resume checkpoint cadence.
    pub checkpoint_interval: Duration,
    /// Move finished files into category folders.
    pub categorize: bool,
    /// Verify SHA-256 when the caller supplied one.
    pub verify_checksums: bool,
    /// Transport settings.
    pub network: NetworkConfig,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            max_connections: 32,
            initial_connections: 4,
            min_chunk: 256 * 1024,
            chunk_size: 8 * 1024 * 1024,
            write_buffer: 2 * 1024 * 1024,
            max_write_threads: 8,
            checkpoint_interval: Duration::from_millis(1500),
            categorize: true,
            verify_checksums: true,
            network: NetworkConfig::default(),
        }
    }
}

/// Lifecycle state of one download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    /// Waiting for a worker slot.
    Queued,
    /// Workers are writing.
    Downloading,
    /// Cancelled by the user; ranges are checkpointed.
    Paused,
    /// All bytes are on disk and verified.
    Completed,
    /// A fatal error stopped the transfer.
    Error,
}

impl JobStatus {
    /// Sort rank for the UI list.
    pub fn rank(self) -> u8 {
        match self {
            JobStatus::Downloading => 0,
            JobStatus::Queued => 1,
            JobStatus::Paused => 2,
            JobStatus::Error => 3,
            JobStatus::Completed => 4,
        }
    }

    /// True while work is scheduled.
    pub fn is_active(self) -> bool {
        matches!(self, JobStatus::Downloading | JobStatus::Queued)
    }
}

/// Caller-supplied download description.
#[derive(Debug, Clone)]
pub struct DownloadRequest {
    /// Source URL.
    pub url: String,
    /// Directory that receives the finished file.
    pub destination: PathBuf,
    /// Override the detected filename.
    pub filename: Option<String>,
    /// Extra request headers (cookies, referer, user agent).
    pub headers: Vec<(String, String)>,
    /// Cookie header captured from the browser, used for media resolution.
    pub cookies: Option<String>,
    /// Requested media quality: `best`, `1080`, `720`, `480`, `360` or `audio`.
    pub quality: Option<String>,
    /// Expected SHA-256 for post-download verification.
    pub sha256: Option<String>,
}

impl Default for DownloadRequest {
    fn default() -> Self {
        Self {
            url: String::new(),
            destination: PathBuf::from("."),
            filename: None,
            headers: Vec::new(),
            cookies: None,
            quality: None,
            sha256: None,
        }
    }
}

/// UI-ready view of a download.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadSnapshot {
    /// Stable id.
    pub id: String,
    /// Display filename.
    pub filename: String,
    /// Final path (or the preallocated path while running).
    pub path: String,
    /// Source URL.
    pub url: String,
    /// One of `video`, `iso`, `archive`, `software`, `other`.
    pub category: String,
    /// Lifecycle state.
    pub status: JobStatus,
    /// Total bytes.
    pub total: u64,
    /// Bytes committed to disk.
    pub downloaded: u64,
    /// Instantaneous aggregate speed in bytes per second.
    pub speed_bps: u64,
    /// Remaining seconds.
    pub eta_secs: Option<f64>,
    /// `HTTP/3 QUIC`, `HTTP/2` or `HTTP/1.1`.
    pub protocol: String,
    /// Live connection count.
    pub connections: u32,
    /// Per-worker leases for the segmented bar.
    pub segments: Vec<SegmentView>,
    /// Wall clock on completion.
    pub finished_in_seconds: Option<f64>,
    /// Completion timestamp in unix milliseconds.
    pub completed_at_ms: Option<u128>,
    /// Fatal error message, when any.
    pub error: Option<String>,
}

/// One 30 Hz telemetry snapshot for the whole engine.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineSnapshot {
    /// All known downloads, sorted for the UI.
    pub downloads: Vec<DownloadSnapshot>,
    /// Aggregate throughput.
    pub total_speed_bps: u64,
    /// Live worker count.
    pub active_workers: u32,
    /// Connections used per file.
    pub connections_per_file: u32,
    /// Aggregate disk write throughput.
    pub disk_write_bps: u64,
    /// 60-second bandwidth history.
    pub history: Vec<u64>,
}

struct Job {
    id: String,
    /// Mutable so an expired signed URL can be refreshed without dropping the
    /// byte ranges that are already on disk.
    url: Mutex<Url>,
    protocol: Protocol,
    filename: String,
    path: PathBuf,
    destination: PathBuf,
    /// Filled in after all bytes land, so HLS jobs can report the real size.
    total: AtomicU64,
    headers: HeaderMap,
    sha256: Option<String>,
    /// Set for HLS jobs, which join playlist segments instead of byte ranges.
    hls: Mutex<Option<Arc<hls::HlsPlan>>>,
    /// Set when a video stream and an audio stream must be joined with ffmpeg.
    merge: Mutex<Option<Arc<MergePlan>>>,
    status: Mutex<JobStatus>,
    error: Mutex<Option<String>>,
    telemetry: Arc<Telemetry>,
    queue: Mutex<Option<Arc<WorkQueue>>>,
    /// Byte intervals that reached the destination file in this run.
    written_map: Mutex<IntervalSet>,
    cancel: Mutex<CancellationToken>,
    running: AtomicBool,
    /// True when the user paused this job, so the next launch leaves it alone.
    paused_by_user: AtomicBool,
    placed_path: Mutex<Option<PathBuf>>,
    finished_in: Mutex<Option<Duration>>,
    completed_at: Mutex<Option<SystemTime>>,
}

/// Two streams that make one file once ffmpeg joins them.
struct MergePlan {
    /// Video-only stream.
    video: Url,
    /// Headers for the video stream.
    video_headers: HeaderMap,
    /// Audio-only stream.
    audio: Url,
    /// Headers for the audio stream.
    audio_headers: HeaderMap,
}

impl Job {
    fn new(
        id: String,
        url: Url,
        protocol: Protocol,
        filename: String,
        path: PathBuf,
        destination: PathBuf,
        total: u64,
        headers: HeaderMap,
        sha256: Option<String>,
    ) -> Arc<Self> {
        Arc::new(Self {
            id,
            url: Mutex::new(url),
            protocol,
            filename,
            path,
            destination,
            total: AtomicU64::new(total),
            headers,
            sha256,
            hls: Mutex::new(None),
            merge: Mutex::new(None),
            status: Mutex::new(JobStatus::Queued),
            error: Mutex::new(None),
            telemetry: Telemetry::new(total),
            queue: Mutex::new(None),
            written_map: Mutex::new(IntervalSet::new()),
            cancel: Mutex::new(CancellationToken::new()),
            running: AtomicBool::new(false),
            paused_by_user: AtomicBool::new(false),
            placed_path: Mutex::new(None),
            finished_in: Mutex::new(None),
            completed_at: Mutex::new(None),
        })
    }

    fn total(&self) -> u64 {
        self.total.load(Ordering::Acquire)
    }

    fn set_total(&self, value: u64) {
        self.total.store(value, Ordering::Release);
    }

    /// Remember one byte interval that reached the destination file.
    fn record_written(&self, start: u64, end: u64) {
        self.written_map.lock().insert(start, end);
    }

    fn display_path(&self) -> String {
        self.placed_path
            .lock()
            .clone()
            .unwrap_or_else(|| self.path.clone())
            .to_string_lossy()
            .into_owned()
    }
}

/// Download engine facade. Cheap to wrap in an `Arc` and share across commands.
pub struct Engine {
    config: EngineConfig,
    network: HttpClient,
    state: Arc<StateStore>,
    jobs: Mutex<HashMap<String, Arc<Job>>>,
    max_connections: AtomicUsize,
    limiter: Arc<RateLimiter>,
    counters: Arc<EngineCounters>,
    history: Mutex<VecDeque<u64>>,
    history_at: Mutex<Option<Instant>>,
}

impl Engine {
    /// Open the engine and its resume database.
    pub fn open(config: EngineConfig, state_path: impl AsRef<Path>) -> Result<Self> {
        network::install_crypto_provider();
        let state = Arc::new(StateStore::open(state_path)?);
        let network = HttpClient::new(config.network.clone())?;
        let max_connections = AtomicUsize::new(config.max_connections.max(1));
        Ok(Self {
            config,
            network,
            state,
            jobs: Mutex::new(HashMap::new()),
            max_connections,
            limiter: RateLimiter::new(),
            counters: Arc::new(EngineCounters::default()),
            history: Mutex::new(VecDeque::with_capacity(60)),
            history_at: Mutex::new(None),
        })
    }

    /// Active configuration.
    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// Current connection cap, adjustable at runtime from Settings.
    pub fn max_connections(&self) -> usize {
        self.max_connections.load(Ordering::Relaxed)
    }

    /// Set the connection cap for future growth decisions.
    pub fn set_max_connections(&self, value: usize) {
        self.max_connections
            .store(value.clamp(1, 128), Ordering::Relaxed);
    }

    /// Apply an aggregate bandwidth ceiling in megabits per second.
    pub fn set_bandwidth_limit(&self, mbps: Option<u32>) {
        self.limiter.set_mbps(mbps);
    }

    /// Probe a URL without starting a transfer.
    pub async fn probe(&self, url: &str) -> Result<network::Probe> {
        let parsed = Url::parse(url)?;
        self.network.probe(&parsed, &HeaderMap::new()).await
    }

    /// Start a download and return its initial snapshot.
    pub async fn start(self: &Arc<Self>, request: DownloadRequest) -> Result<DownloadSnapshot> {
        let requested = Url::parse(request.url.trim())?;
        let mut headers = build_headers(&request.headers)?;
        let destination = if request.destination.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            request.destination.clone()
        };

        // HLS playlists list many segments instead of one file, so they take a
        // separate path that joins the segments into a single file.
        if hls::is_hls_url(&requested) {
            let plan = hls::resolve(
                &self.network,
                &requested,
                &headers,
                request.quality.as_deref(),
            )
            .await?;
            let filename = sanitize_filename(
                request
                    .filename
                    .clone()
                    .unwrap_or_else(|| plan.suggested_name()),
            );
            tracing::info!(%requested, segments = plan.segments.len(), "resolved HLS playlist");
            return Ok(self.launch(
                requested,
                Protocol::Http2,
                filename,
                plan.estimated_bytes,
                headers,
                request.sha256,
                destination,
                Some(Arc::new(plan)),
                None,
            ));
        }

        let mut source = requested.clone();
        let mut resolved_name: Option<String> = None;
        let mut extraction_error: Option<EngineError> = None;
        let mut merge_audio: Option<media::MediaPart> = None;
        let named_file = looks_like_file(&requested);

        // Probe first. A normal file is downloaded as-is. A web page goes
        // through yt-dlp's generic extractor, which supports YouTube and most
        // other video sites.
        let mut probe = self.network.probe(&source, &headers).await;
        let is_page = match &probe {
            Ok(value) => {
                let content_type = value
                    .content_type
                    .as_deref()
                    .map(|kind| kind.to_ascii_lowercase())
                    .unwrap_or_default();
                hls::is_playlist_type(&content_type)
                    || ((content_type.starts_with("text/html") || value.total.is_none())
                        && !named_file)
            }
            // A failed probe on a plain file link is a real error, not a page
            // that needs an extractor.
            Err(_) => !named_file,
        };

        if media::is_media_page(&requested) || is_page {
            match media::resolve(
                &requested,
                request.cookies.as_deref(),
                request.quality.as_deref(),
            )
            .await
            {
                Ok(resolved) => {
                    source = resolved.url;
                    resolved_name = Some(resolved.filename);
                    merge_audio = resolved.audio;
                    for (name, value) in resolved.headers {
                        if let (Ok(name), Ok(value)) = (
                            HeaderName::from_bytes(name.as_bytes()),
                            HeaderValue::from_str(&value),
                        ) {
                            headers.entry(name).or_insert(value);
                        }
                    }
                    probe = self.network.probe(&source, &headers).await;
                }
                Err(error) => extraction_error = Some(error),
            }
        }

        let probe = match probe {
            Ok(probe) => probe,
            Err(error) => return Err(extraction_error.unwrap_or(error)),
        };
        if probe
            .content_type
            .as_deref()
            .map(|value| value.to_ascii_lowercase().starts_with("text/html"))
            .unwrap_or(false)
        {
            return Err(extraction_error.unwrap_or_else(|| {
                EngineError::Unsupported("this link is a web page, not a file".into())
            }));
        }
        // Two streams: download both, then let ffmpeg join them. This is the
        // only way to get YouTube above its 720p progressive cap.
        if let Some(audio) = merge_audio {
            let mut audio_headers = HeaderMap::new();
            for (name, value) in &audio.headers {
                if let (Ok(name), Ok(value)) = (
                    HeaderName::from_bytes(name.as_bytes()),
                    HeaderValue::from_str(value),
                ) {
                    audio_headers.insert(name, value);
                }
            }
            for (name, value) in &headers {
                audio_headers.entry(name.clone()).or_insert_with(|| value.clone());
            }
            let filename = sanitize_filename(complete_name(
                request.filename.clone().or(resolved_name),
                probe.filename.as_deref(),
                &probe.final_url,
                Some("video/mp4"),
            ));
            let plan = MergePlan {
                video: probe.final_url.clone(),
                video_headers: headers.clone(),
                audio: audio.url,
                audio_headers,
            };
            tracing::info!(file = %filename, "video and audio will be joined");
            return Ok(self.launch(
                probe.final_url,
                probe.protocol,
                filename,
                0,
                headers,
                request.sha256,
                destination,
                None,
                Some(Arc::new(plan)),
            ));
        }

        let total = probe.total.ok_or_else(|| {
            EngineError::Unsupported("server did not report Content-Length".into())
        })?;
        if !probe.ranges {
            return Err(EngineError::RangeUnsupported(source.to_string()));
        }

        let filename = sanitize_filename(complete_name(
            request.filename.clone().or(resolved_name),
            probe.filename.as_deref(),
            &probe.final_url,
            probe.content_type.as_deref(),
        ));

        Ok(self.launch(
            probe.final_url,
            probe.protocol,
            filename,
            total,
            headers,
            request.sha256,
            destination,
            None,
            None,
        ))
    }

    /// Register a job and start its worker task.
    #[allow(clippy::too_many_arguments)]
    fn launch(
        self: &Arc<Self>,
        url: Url,
        protocol: Protocol,
        filename: String,
        total: u64,
        headers: HeaderMap,
        sha256: Option<String>,
        destination: PathBuf,
        hls: Option<Arc<hls::HlsPlan>>,
        merge: Option<Arc<MergePlan>>,
    ) -> DownloadSnapshot {
        let path = destination.join(&filename);
        let job = Job::new(
            Uuid::new_v4().to_string(),
            url,
            protocol,
            filename,
            path,
            destination,
            total,
            headers,
            sha256,
        );
        if let Some(plan) = hls {
            *job.hls.lock() = Some(plan);
        }
        if let Some(plan) = merge {
            *job.merge.lock() = Some(plan);
        }
        job.telemetry
            .set_connections(self.config.initial_connections as u32);

        let snapshot = snapshot_of(&job);
        self.jobs.lock().insert(job.id.clone(), Arc::clone(&job));
        self.counters
            .set_active(self.counters.active().saturating_add(1));

        tokio::spawn(run_job(Arc::clone(self), job));
        snapshot
    }

    /// Pause one download because the user asked for it.
    pub fn pause(&self, id: &str) -> Result<()> {
        let job = self.job(id)?;
        job.paused_by_user.store(true, Ordering::Release);
        *job.status.lock() = JobStatus::Paused;
        job.cancel.lock().cancel();
        job.telemetry.set_connections(0);
        // Save now: the next checkpoint may never come, and the next launch must
        // know this pause was the user's choice.
        self.mark_paused_in_state(id, true);
        Ok(())
    }

    /// Write the user-pause flag into the stored checkpoint, if there is one.
    fn mark_paused_in_state(&self, id: &str, paused: bool) {
        match self.state.load(id) {
            Ok(Some(mut record)) => {
                record.paused_by_user = paused;
                if let Err(error) = self.state.save(&record) {
                    tracing::warn!(%error, "cannot save the pause state");
                }
            }
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "cannot read the checkpoint"),
        }
    }

    /// Pause every active download.
    pub fn pause_all(&self) -> Result<()> {
        let jobs: Vec<Arc<Job>> = self.jobs.lock().values().cloned().collect();
        for job in jobs {
            if job.status.lock().is_active() {
                job.paused_by_user.store(true, Ordering::Release);
                *job.status.lock() = JobStatus::Paused;
                job.cancel.lock().cancel();
                job.telemetry.set_connections(0);
                self.mark_paused_in_state(&job.id, true);
            }
        }
        Ok(())
    }

    /// Replace the source URL of a download, keeping all completed ranges.
    ///
    /// Useful for signed CDN links that expire while a transfer is paused.
    pub fn refresh_url(&self, id: &str, url: &str) -> Result<()> {
        let parsed = Url::parse(url)?;
        let job = self.job(id)?;
        *job.url.lock() = parsed;
        job.telemetry.set_connections(0);

        if let Some(mut record) = self.state.load(id)? {
            record.url = url.to_string();
            self.state.save(&record)?;
        }
        Ok(())
    }

    /// Resume one paused download without losing completed ranges.
    pub fn resume(self: &Arc<Self>, id: &str) -> Result<()> {
        let job = self.job(id)?;
        if job.status.lock().is_active() {
            return Ok(());
        }
        *job.cancel.lock() = CancellationToken::new();
        *job.status.lock() = JobStatus::Downloading;
        *job.error.lock() = None;
        job.paused_by_user.store(false, Ordering::Release);
        self.mark_paused_in_state(id, false);
        job.telemetry
            .set_connections(self.config.initial_connections as u32);

        // A pause is asynchronous: the previous run takes up to one ticker
        // period to unwind. Wait for its `running` flag instead of dropping
        // this resume on the floor.
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            for _ in 0..100 {
                if !job.running.load(Ordering::Acquire) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            run_job(engine, job).await;
        });
        Ok(())
    }

    /// Resume every paused or errored download.
    pub fn resume_all(self: &Arc<Self>) -> Result<()> {
        let ids: Vec<String> = self
            .jobs
            .lock()
            .values()
            .filter(|job| {
                matches!(
                    *job.status.lock(),
                    JobStatus::Paused | JobStatus::Error | JobStatus::Queued
                )
            })
            .map(|job| job.id.clone())
            .collect();
        for id in ids {
            self.resume(&id)?;
        }
        Ok(())
    }

    /// Resume every restored download that still has bytes missing.
    ///
    /// A checkpoint is kept after completion, so a plain `resume_all` would
    /// fetch finished files again on every launch. This skips those.
    pub fn resume_unfinished(self: &Arc<Self>) -> Result<()> {
        let ids: Vec<String> = self
            .jobs
            .lock()
            .values()
            .filter(|job| {
                let written = job.telemetry.sample().written;
                let total = job.total();
                let leftover = total == 0 || written < total;
                !job.status.lock().is_active()
                    && !matches!(*job.status.lock(), JobStatus::Completed)
                    && !job.paused_by_user.load(Ordering::Acquire)
                    && leftover
            })
            .map(|job| job.id.clone())
            .collect();
        for id in ids {
            self.resume(&id)?;
        }
        Ok(())
    }

    /// Remove a download from the list and drop its checkpoint.
    pub fn remove(&self, id: &str, delete_file: bool) -> Result<()> {
        let job = self.jobs.lock().remove(id);
        let Some(job) = job else {
            return Err(EngineError::Unsupported("unknown download".into()));
        };
        job.cancel.lock().cancel();
        self.state.remove(id)?;
        if delete_file {
            let path = job.placed_path.lock().clone().unwrap_or(job.path.clone());
            if path.exists() {
                let _ = std::fs::remove_file(path);
            }
        }
        Ok(())
    }

    /// Reopen persisted checkpoints as paused downloads (called at app start).
    pub fn restore(self: &Arc<Self>) -> Result<Vec<DownloadSnapshot>> {
        let records = self.state.list()?;
        {
            let mut jobs = self.jobs.lock();
            for record in records {
                if jobs.contains_key(&record.id) {
                    continue;
                }
                let Ok(url) = Url::parse(&record.url) else {
                    continue;
                };
                let job = Job::new(
                    record.id.clone(),
                    url,
                    Protocol::Http2,
                    record.filename.clone(),
                    PathBuf::from(&record.path),
                    PathBuf::from(&record.destination),
                    record.total,
                    build_headers(&record.headers)?,
                    record.sha256.clone(),
                );
                job.telemetry.reset_written(record.downloaded());
                job.paused_by_user
                    .store(record.paused_by_user, Ordering::Release);
                *job.status.lock() = JobStatus::Paused;
                jobs.insert(record.id, job);
            }
        }
        self.counters
            .set_active(self.jobs.lock().values().filter(|job| job.status.lock().is_active()).count() as u32);
        Ok(self.snapshot().downloads)
    }

    /// Build a UI telemetry snapshot.
    ///
    /// Called by one 30 Hz ticker; never by a worker.
    pub fn snapshot(&self) -> EngineSnapshot {
        let jobs: Vec<Arc<Job>> = self.jobs.lock().values().cloned().collect();
        let mut downloads: Vec<DownloadSnapshot> = Vec::with_capacity(jobs.len());
        let mut total_speed = 0u64;
        let mut workers = 0u32;
        let mut per_file = 0u32;

        for job in &jobs {
            let status = *job.status.lock();
            let mut sample = job.telemetry.sample();
            sample.segments = job
                .queue
                .lock()
                .as_ref()
                .map(|queue| queue.segments())
                .unwrap_or_default();

            if status == JobStatus::Downloading {
                total_speed = total_speed.saturating_add(sample.speed_bps);
                per_file = per_file.max(sample.connections);
            }
            workers = workers.saturating_add(sample.active_workers);

            downloads.push(DownloadSnapshot {
                id: job.id.clone(),
                filename: job.filename.clone(),
                path: job.display_path(),
                url: job.url.lock().to_string(),
                category: category_key(&job.filename),
                status,
                total: job.total(),
                downloaded: sample.written.min(job.total()),
                speed_bps: sample.speed_bps,
                eta_secs: sample.eta_secs,
                protocol: job.protocol.label().to_string(),
                connections: sample.connections,
                segments: sample.segments,
                finished_in_seconds: job
                    .finished_in
                    .lock()
                    .map(|duration| duration.as_secs_f64()),
                completed_at_ms: job
                    .completed_at
                    .lock()
                    .map(|time| time.duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)),
                error: job.error.lock().clone(),
            });
        }

        downloads.sort_by(|a, b| {
            a.status
                .rank()
                .cmp(&b.status.rank())
                .then(b.downloaded.cmp(&a.downloaded))
        });

        if per_file == 0 {
            per_file = self.config.initial_connections as u32;
        }
        self.counters.set_connections(
            downloads
                .iter()
                .map(|download| download.connections)
                .sum(),
        );
        self.counters.set_active(
            downloads
                .iter()
                .filter(|download| download.status.is_active())
                .count() as u32,
        );
        self.push_history(total_speed);

        EngineSnapshot {
            downloads,
            total_speed_bps: total_speed,
            active_workers: workers,
            connections_per_file: per_file,
            disk_write_bps: total_speed.saturating_sub(total_speed / 64),
            history: self.history.lock().iter().copied().collect(),
        }
    }

    fn push_history(&self, speed: u64) {
        let now = Instant::now();
        let mut at = self.history_at.lock();
        let due = match *at {
            Some(previous) => now.duration_since(previous) >= Duration::from_secs(1),
            None => true,
        };
        if due {
            *at = Some(now);
            let mut history = self.history.lock();
            if history.len() >= 60 {
                history.pop_front();
            }
            history.push_back(speed);
        }
    }

    fn job(&self, id: &str) -> Result<Arc<Job>> {
        self.jobs
            .lock()
            .get(id)
            .cloned()
            .ok_or_else(|| EngineError::Unsupported(format!("unknown download {id}")))
    }
}

async fn run_job(engine: Arc<Engine>, job: Arc<Job>) {
    if job.running.swap(true, Ordering::AcqRel) {
        return;
    }
    let result = download(&engine, &job).await;
    job.running.store(false, Ordering::Release);
    job.telemetry.set_workers(0);
    job.telemetry.set_connections(0);

    match result {
        Ok(RunOutcome::Completed) => {
            *job.status.lock() = JobStatus::Completed;
            job.telemetry.reset_written(job.total());
            tracing::info!(id = %job.id, file = %job.filename, "download completed");
        }
        Ok(RunOutcome::Paused) => {
            *job.status.lock() = JobStatus::Paused;
            tracing::info!(id = %job.id, "download paused");
        }
        Err(EngineError::Cancelled) => {
            *job.status.lock() = JobStatus::Paused;
        }
        Err(error) => {
            tracing::error!(id = %job.id, %error, "download failed");
            *job.error.lock() = Some(error.to_string());
            *job.status.lock() = JobStatus::Error;
        }
    }
}

enum RunOutcome {
    Completed,
    Paused,
}

async fn download(engine: &Arc<Engine>, job: &Arc<Job>) -> Result<RunOutcome> {
    // Bind first: a guard held inside `if let` would live across the await.
    let hls_plan = job.hls.lock().clone();
    if let Some(plan) = hls_plan {
        return download_hls(engine, job, &plan).await;
    }
    let merge_plan = job.merge.lock().clone();
    if let Some(plan) = merge_plan {
        return download_merged(engine, job, &plan).await;
    }
    let url = job.url.lock().clone();
    let client = engine.network.client_for(&url).await?;
    let persisted = engine.state.load(&job.id)?;

    let missing = match &persisted {
        Some(record) if record.total == job.total() && !record.completed.is_empty() => {
            let set = IntervalSet::from_ranges(record.completed.clone());
            set.missing(job.total())
                .into_iter()
                .map(|range| Range::new(range.start, range.end))
                .collect::<Vec<_>>()
        }
        _ => vec![Range::new(0, job.total())],
    };

    let remaining: u64 = missing.iter().map(Range::len).sum();
    let mut fresh_queue = missing.len() == 1
        && missing
            .first()
            .map(|range| range.start == 0 && range.end == job.total())
            .unwrap_or(false);

    let partial = remaining < job.total() && job.path.exists();
    let file = if partial {
        DirectFile::open(&job.path, job.total())?
    } else {
        fresh_queue = true;
        DirectFile::create(&job.path, job.total())?
    };
    let file = Arc::new(file);

    // Bytes kept from an earlier run are already on disk, so count them as
    // covered; the final check must only see this run's gaps.
    let mut covered = IntervalSet::new();
    if partial {
        let mut cursor = 0u64;
        for range in &missing {
            covered.insert(cursor, range.start);
            cursor = range.end;
        }
        covered.insert(cursor, job.total());
    }

    let queue = if fresh_queue {
        WorkQueue::new(job.total(), engine.config.chunk_size, engine.config.min_chunk)
    } else {
        WorkQueue::resume(
            job.total(),
            missing,
            engine.config.chunk_size,
            engine.config.min_chunk,
        )
    };
    *job.queue.lock() = Some(Arc::clone(&queue));
    *job.written_map.lock() = covered;
    job.telemetry.reset_written(queue.completed());
    job.telemetry.set_total(job.total());
    *job.status.lock() = JobStatus::Downloading;

    let cancel = job.cancel.lock().clone();
    let slots = Arc::new(Semaphore::new(engine.config.max_write_threads));
    let (checkpoint_tx, mut checkpoint_rx) = mpsc::unbounded_channel::<(u64, u64)>();

    let mut tasks: JoinSet<Result<()>> = JoinSet::new();
    let mut worker_seq: u32 = 0;
    let max_connections = engine.max_connections();
    let initial = engine
        .config
        .initial_connections
        .max(1)
        .min(max_connections);
    for _ in 0..initial {
        spawn_worker(
            &mut tasks,
            engine,
            job,
            &file,
            &queue,
            &client,
            &slots,
            &checkpoint_tx,
            &cancel,
            &mut worker_seq,
            None,
        );
    }

    let congestion = CongestionConfig {
        initial,
        min: engine.config.initial_connections.min(max_connections).max(1),
        max: max_connections,
        step: 2,
        ..CongestionConfig::default()
    };

    let mut target = initial;
    let mut previous_speed = 0u64;
    let mut paused = false;
    let mut first_error: Option<EngineError> = None;
    let mut checkpoint = CheckpointBuffer::new();
    let mut ticker = tokio::time::interval(Duration::from_millis(500));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut checkpoint_ticker = tokio::time::interval(engine.config.checkpoint_interval);
    checkpoint_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                paused = true;
                break;
            }
            _ = ticker.tick() => {
                let sample = job.telemetry.sample();
                // Every byte is on disk. Do not wait for stalled sockets to
                // close: abort the remaining readers and finish now.
                if queue.remaining() == 0 || (queue.is_exhausted() && tasks.is_empty()) {
                    break;
                }
                match network::decide(target, previous_speed, sample.speed_bps, &congestion) {
                    network::ScaleAction::Grow(count) => {
                        target = (target + count).min(engine.max_connections());
                        if !queue.is_exhausted() {
                            for _ in 0..count {
                                spawn_worker(
                                    &mut tasks,
                                    engine,
                                    job,
                                    &file,
                                    &queue,
                                    &client,
                                    &slots,
                                    &checkpoint_tx,
                                    &cancel,
                                    &mut worker_seq,
                                    None,
                                );
                            }
                        }
                    }
                    network::ScaleAction::Shrink(count) => {
                        target = count;
                    }
                    network::ScaleAction::Hold => {}
                }
                job.telemetry.set_connections(target as u32);
                job.telemetry.set_workers(queue.active_workers() as u32);
                previous_speed = sample.speed_bps;

                if tasks.is_empty() && queue.remaining() > 0 {
                    // Every worker died on a non-retryable error.
                    first_error.get_or_insert_with(|| {
                        EngineError::Worker("all workers stopped with bytes remaining".into())
                    });
                    break;
                }
            }
            _ = checkpoint_ticker.tick() => {
                while let Ok((start, end)) = checkpoint_rx.try_recv() {
                    checkpoint.record(start, end);
                }
                if let Some(set) = checkpoint.take_if_dirty() {
                    persist(engine, job, &set).await?;
                }
            }
            joined = tasks.join_next(), if !tasks.is_empty() => {
                match joined {
                    Some(Ok(Ok(()))) => {}
                    Some(Ok(Err(EngineError::Cancelled))) => {
                        paused = true;
                    }
                    Some(Ok(Err(error))) => {
                        first_error.get_or_insert(error);
                    }
                    Some(Err(join)) => {
                        first_error.get_or_insert(EngineError::Worker(join.to_string()));
                    }
                    None => {}
                }
                if queue.remaining() == 0 || terminal(&queue, &tasks) {
                    break;
                }
            }
        }
    }

    tasks.abort_all();
    while let Some(_result) = tasks.join_next().await {}
    while let Ok((start, end)) = checkpoint_rx.try_recv() {
        checkpoint.record(start, end);
    }
    if let Some(set) = checkpoint.take_if_dirty() {
        persist(engine, job, &set).await?;
    }
    job.telemetry.set_workers(0);

    if paused {
        return Ok(RunOutcome::Paused);
    }
    if queue.remaining() > 0 {
        return Err(first_error
            .unwrap_or_else(|| EngineError::Worker("transfer stopped before completion".into())));
    }

    // Last line of defence: never publish a file with zero-filled holes, even
    // if the progress accounting is wrong. The checkpoint stays, so the next
    // resume fetches only the missing ranges.
    let mut coverage = job.written_map.lock().clone();
    coverage.normalize();
    let missing_ranges = coverage.missing(job.total());
    if !missing_ranges.is_empty() {
        let bytes: u64 = missing_ranges.iter().map(|range| range.len()).sum();
        tracing::error!(
            id = %job.id,
            ranges = missing_ranges.len(),
            bytes,
            "download stopped with holes; not finalizing"
        );
        return Err(EngineError::Worker(format!(
            "{bytes} bytes were never stored on disk"
        )));
    }

    finalize(engine, job, file).await?;
    Ok(RunOutcome::Completed)
}

/// Download every segment of an HLS playlist and join them into one file.
///
/// Segments are fetched in order with a bounded look-ahead, so at most
/// `concurrency` segment buffers sit in memory. Each buffer is written at its
/// final offset as soon as the segments before it are on disk.
async fn download_hls(
    engine: &Arc<Engine>,
    job: &Arc<Job>,
    plan: &hls::HlsPlan,
) -> Result<RunOutcome> {
    let first = plan
        .segments
        .first()
        .ok_or_else(|| EngineError::Unsupported("the playlist lists no segments".into()))?;
    let client = engine.network.client_for(first).await?;
    let cancel = job.cancel.lock().clone();
    let file = Arc::new(DirectFile::create(&job.path, 0)?);
    *job.status.lock() = JobStatus::Downloading;

    let concurrency = engine.max_connections().clamp(1, 16);
    job.telemetry.set_connections(concurrency as u32);
    job.telemetry.set_workers(concurrency as u32);
    job.telemetry.set_total(plan.estimated_bytes);

    let mut offset = 0u64;
    if let Some(init) = &plan.init {
        let bytes = hls_segment(&client, init, &job.headers, &cancel).await?;
        write_segment(&file, &bytes, offset).await?;
        offset = bytes.len() as u64;
        job.telemetry.add_written(offset);
        engine.counters.add_disk_bytes(offset);
    }

    let segments: Vec<Url> = plan.segments.clone();
    let stream = futures_util::stream::iter(segments.into_iter().map(|url| {
        let client = client.clone();
        let headers = job.headers.clone();
        let cancel = cancel.clone();
        async move { hls_segment(&client, &url, &headers, &cancel).await }
    }))
    .buffered(concurrency);
    let mut stream = Box::pin(stream);

    while let Some(result) = stream.as_mut().next().await {
        if cancel.is_cancelled() {
            return Ok(RunOutcome::Paused);
        }
        let bytes = result?;
        let len = bytes.len() as u64;
        write_segment(&file, &bytes, offset).await?;
        offset = offset.saturating_add(len);
        job.telemetry.add_written(len);
        engine.counters.add_disk_bytes(len);
        // The playlist only gives an estimate, so keep the bar honest by
        // moving the total forward when the real size passes it.
        if offset > job.total() {
            job.set_total(offset);
            job.telemetry.set_total(offset);
        }
    }

    job.telemetry.set_workers(0);
    job.telemetry.set_connections(0);
    job.set_total(offset);
    job.telemetry.set_total(offset);
    job.telemetry.reset_written(offset);

    let actual = std::fs::metadata(&job.path)?.len();
    if actual != offset {
        return Err(EngineError::SizeMismatch {
            expected: offset,
            actual,
        });
    }

    finalize(engine, job, file).await?;
    Ok(RunOutcome::Completed)
}

/// Download a video-only stream and an audio-only stream, then join them.
///
/// YouTube serves 1080p and above as two streams. The engine downloads each
/// part with the normal worker pool, so progress and speed stay live, and
/// ffmpeg copies both into one MP4 without re-encoding.
async fn download_merged(
    engine: &Arc<Engine>,
    job: &Arc<Job>,
    plan: &MergePlan,
) -> Result<RunOutcome> {
    let ffmpeg = find_ffmpeg().ok_or_else(|| {
        EngineError::Unsupported(
            "joining video and audio needs ffmpeg. Put a static build at \
             ~/Library/Application Support/Turbofetch/bin/ffmpeg"
                .into(),
        )
    })?;
    let cancel = job.cancel.lock().clone();
    *job.status.lock() = JobStatus::Downloading;

    let video_probe = engine.network.probe(&plan.video, &plan.video_headers).await?;
    let audio_probe = engine.network.probe(&plan.audio, &plan.audio_headers).await?;
    let video_total = video_probe
        .total
        .ok_or_else(|| EngineError::Unsupported("the video stream has no length".into()))?;
    let audio_total = audio_probe
        .total
        .ok_or_else(|| EngineError::Unsupported("the audio stream has no length".into()))?;
    let total = video_total.saturating_add(audio_total);
    job.set_total(total);
    job.telemetry.set_total(total);
    job.telemetry.reset_written(0);

    let video_path = part_path(&job.path, "video");
    let audio_path = part_path(&job.path, "audio");

    let result = async {
        fetch_part(
            engine,
            job,
            &plan.video,
            &plan.video_headers,
            &video_path,
            video_total,
            &cancel,
        )
        .await?;
        fetch_part(
            engine,
            job,
            &plan.audio,
            &plan.audio_headers,
            &audio_path,
            audio_total,
            &cancel,
        )
        .await?;

        let output = tokio::process::Command::new(&ffmpeg)
            .args(["-y", "-hide_banner", "-loglevel", "error"])
            .arg("-i")
            .arg(&video_path)
            .arg("-i")
            .arg(&audio_path)
            .args(["-c", "copy", "-movflags", "+faststart"])
            .arg(&job.path)
            .stdin(Stdio::null())
            .output()
            .await?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            let reason = detail
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("ffmpeg failed");
            return Err(EngineError::Unsupported(format!("ffmpeg: {reason}")));
        }
        Ok::<(), EngineError>(())
    }
    .await;

    let _ = std::fs::remove_file(&video_path);
    let _ = std::fs::remove_file(&audio_path);

    if cancel.is_cancelled() {
        return Ok(RunOutcome::Paused);
    }
    result?;

    let actual = std::fs::metadata(&job.path)?.len();
    if actual == 0 {
        return Err(EngineError::SizeMismatch {
            expected: 1,
            actual: 0,
        });
    }
    job.telemetry.reset_written(total);
    finish_placed(engine, job);
    Ok(RunOutcome::Completed)
}

/// Temporary path for one part of a merged download.
fn part_path(path: &Path, kind: &str) -> PathBuf {
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "download".to_string());
    path.with_file_name(format!("{name}.turbofetch-{kind}.part"))
}

/// Download one stream into `dest` with the shared worker pool.
async fn fetch_part(
    engine: &Arc<Engine>,
    job: &Arc<Job>,
    url: &Url,
    headers: &HeaderMap,
    dest: &Path,
    total: u64,
    cancel: &CancellationToken,
) -> Result<()> {
    let client = engine.network.client_for(url).await?;
    let file = Arc::new(DirectFile::create(dest, total)?);
    let queue = WorkQueue::new(total, engine.config.chunk_size, engine.config.min_chunk);
    let slots = Arc::new(Semaphore::new(engine.config.max_write_threads));
    let (checkpoint_tx, mut checkpoint_rx) = mpsc::unbounded_channel::<(u64, u64)>();
    let mut tasks: JoinSet<Result<()>> = JoinSet::new();
    let mut worker_seq: u32 = 0;
    let workers = engine.max_connections().clamp(1, 16);
    job.telemetry.set_connections(workers as u32);
    for _ in 0..workers {
        spawn_worker(
            &mut tasks,
            engine,
            job,
            &file,
            &queue,
            &client,
            &slots,
            &checkpoint_tx,
            cancel,
            &mut worker_seq,
            Some((url.clone(), headers.clone())),
        );
    }

    let mut first_error: Option<EngineError> = None;
    while let Some(joined) = tasks.join_next().await {
        match joined {
            Ok(Ok(())) => {}
            Ok(Err(EngineError::Cancelled)) => return Err(EngineError::Cancelled),
            Ok(Err(error)) => {
                first_error.get_or_insert(error);
            }
            Err(error) => {
                first_error.get_or_insert(EngineError::Worker(error.to_string()));
            }
        }
    }
    while checkpoint_rx.try_recv().is_ok() {}
    job.telemetry.set_connections(0);
    if cancel.is_cancelled() {
        return Err(EngineError::Cancelled);
    }
    if queue.remaining() > 0 {
        return Err(first_error.unwrap_or_else(|| {
            EngineError::Worker("stream stopped before completion".into())
        }));
    }
    file.finalize()?;
    Ok(())
}

/// Move a finished file into its category folder and record the timing.
fn finish_placed(engine: &Engine, job: &Arc<Job>) {
    if engine.config.categorize {
        let from = job.path.clone();
        let to = destination_for(&job.destination, &job.filename, true);
        if place_file(&from, &to).is_ok() {
            *job.placed_path.lock() = Some(to);
        }
    }
    let _ = engine.state.remove(&job.id);
    *job.finished_in.lock() = Some(job.telemetry.elapsed());
    *job.completed_at.lock() = Some(SystemTime::now());
    engine.counters.set_active(
        engine
            .jobs
            .lock()
            .values()
            .filter(|job| job.status.lock().is_active())
            .count() as u32,
    );
}

/// Locate ffmpeg for the merge step.
fn find_ffmpeg() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("TURBOFETCH_FFMPEG") {
        let candidate = PathBuf::from(path);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut candidates = vec![
        PathBuf::from("/opt/homebrew/bin/ffmpeg"),
        PathBuf::from("/usr/local/bin/ffmpeg"),
    ];
    if let Some(home) = &home {
        candidates.push(home.join("Library/Application Support/Turbofetch/bin/ffmpeg"));
        candidates.push(home.join(".local/bin/ffmpeg"));
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&paths) {
            let candidate = directory.join("ffmpeg");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

async fn write_segment(file: &Arc<DirectFile>, bytes: &Bytes, offset: u64) -> Result<()> {
    let file = Arc::clone(file);
    let payload = bytes.clone();
    tokio::task::spawn_blocking(move || file.write_at(&payload, offset))
        .await
        .map_err(|error| EngineError::Worker(error.to_string()))??;
    Ok(())
}

async fn hls_segment(
    client: &reqwest::Client,
    url: &Url,
    headers: &HeaderMap,
    cancel: &CancellationToken,
) -> Result<Bytes> {
    let mut request = client
        .get(url.as_str())
        .header(reqwest::header::ACCEPT_ENCODING, "identity");
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let response = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(EngineError::Cancelled),
        result = request.send() => result?,
    };
    if !response.status().is_success() {
        return Err(EngineError::Status {
            status: response.status().as_u16(),
            url: url.to_string(),
        });
    }
    Ok(response.bytes().await?)
}

fn terminal(queue: &WorkQueue, tasks: &JoinSet<Result<()>>) -> bool {
    queue.is_exhausted() && tasks.is_empty()
}

#[allow(clippy::too_many_arguments)]
fn spawn_worker(
    tasks: &mut JoinSet<Result<()>>,
    engine: &Arc<Engine>,
    job: &Arc<Job>,
    file: &Arc<DirectFile>,
    queue: &Arc<WorkQueue>,
    client: &reqwest::Client,
    slots: &Arc<Semaphore>,
    checkpoint: &mpsc::UnboundedSender<(u64, u64)>,
    cancel: &CancellationToken,
    worker_seq: &mut u32,
    source: Option<(Url, HeaderMap)>,
) {
    *worker_seq = worker_seq.saturating_add(1);
    let context = WorkerContext {
        engine: Arc::clone(engine),
        job: Arc::clone(job),
        file: Arc::clone(file),
        queue: Arc::clone(queue),
        client: client.clone(),
        slots: Arc::clone(slots),
        checkpoint: checkpoint.clone(),
        cancel: cancel.clone(),
        worker: *worker_seq,
        buffer_size: engine.config.write_buffer,
        source,
    };
    tasks.spawn(worker_loop(context));
}

struct WorkerContext {
    engine: Arc<Engine>,
    job: Arc<Job>,
    file: Arc<DirectFile>,
    queue: Arc<WorkQueue>,
    client: reqwest::Client,
    slots: Arc<Semaphore>,
    checkpoint: mpsc::UnboundedSender<(u64, u64)>,
    cancel: CancellationToken,
    worker: u32,
    buffer_size: usize,
    /// Set when the worker reads a stream other than the job's own URL.
    source: Option<(Url, HeaderMap)>,
}

async fn worker_loop(context: WorkerContext) -> Result<()> {
    loop {
        if context.cancel.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        let Some(claim) = context.queue.claim(context.worker) else {
            return Ok(());
        };

        let result = stream_claim(&context, &claim).await;
        context.queue.finish(&claim);

        match result {
            Ok(()) => {}
            Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
            Err(error) => {
                // Return whatever is left so another worker can pick it up.
                let position = claim.position.load(Ordering::Acquire);
                let end = claim.end.load(Ordering::Acquire);
                if position < end {
                    context.queue.requeue(Range::new(position, end));
                }
                return Err(error);
            }
        }
    }
}

/// Fetch one lease with bounded retries.
async fn stream_claim(context: &WorkerContext, claim: &scheduler::Claim) -> Result<()> {
    let mut attempt: u32 = 0;
    loop {
        match stream_once(context, claim).await {
            Ok(()) => return Ok(()),
            Err(error) if error.is_retryable() && attempt < 3 && !context.cancel.is_cancelled() => {
                attempt += 1;
                let backoff = Duration::from_millis(150 * u64::from(attempt));
                tracing::debug!(%error, attempt, "retrying range");
                tokio::time::sleep(backoff).await;
            }
            Err(error) => return Err(error),
        }
        let position = claim.position.load(Ordering::Acquire);
        if position >= claim.end.load(Ordering::Acquire) {
            return Ok(());
        }
    }
}

async fn stream_once(context: &WorkerContext, claim: &scheduler::Claim) -> Result<()> {
    let start = claim.position.load(Ordering::Acquire);
    let end = claim.end.load(Ordering::Acquire);
    if start >= end {
        return Ok(());
    }

    let (url, headers) = match &context.source {
        Some((url, headers)) => (url.clone(), headers.clone()),
        None => (context.job.url.lock().clone(), context.job.headers.clone()),
    };
    let response = context
        .engine
        .network
        .fetch_range(&context.client, &url, &headers, Range::new(start, end))
        .await?;

    let mut stream = response.bytes_stream();
    let mut buffer = BytesMut::with_capacity(context.buffer_size);
    let mut buffer_start = start;
    let mut cursor = start;

    while let Some(item) = stream.next().await {
        if context.cancel.is_cancelled() {
            if !buffer.is_empty() {
                flush(context, &mut buffer, buffer_start, claim).await?;
            }
            return Err(EngineError::Cancelled);
        }
        let chunk = item?;
        let live_end = claim.end.load(Ordering::Acquire);

        if cursor >= live_end {
            // A faster worker stole this tail; drop the connection.
            break;
        }
        let room = live_end - cursor;
        let take = (chunk.len() as u64).min(room) as usize;
        buffer.extend_from_slice(&chunk[..take]);
        cursor += take as u64;

        if buffer.len() >= context.buffer_size {
            flush(context, &mut buffer, buffer_start, claim).await?;
            buffer_start = cursor;
        }
    }

    if !buffer.is_empty() {
        flush(context, &mut buffer, buffer_start, claim).await?;
    }
    claim.position.store(cursor, Ordering::Release);
    // Re-read the sentinel: a steal may have landed during the last chunk, and
    // that tail is no longer this worker's to fetch.
    let tail_end = claim.end.load(Ordering::Acquire);
    if cursor < tail_end {
        // The body ended before the range did. Report it instead of letting
        // the queue mark the range as finished, which would leave a hole.
        return Err(EngineError::Worker(format!(
            "short body: {} of {} bytes for range {}-{}",
            cursor - start,
            tail_end - start,
            start,
            tail_end
        )));
    }
    Ok(())
}

/// Write one coalesced buffer at its absolute offset, off the async executor.
async fn flush(
    context: &WorkerContext,
    buffer: &mut BytesMut,
    offset: u64,
    claim: &scheduler::Claim,
) -> Result<()> {
    let bytes = buffer.split().freeze();
    let len = bytes.len() as u64;
    if len == 0 {
        return Ok(());
    }

    context.engine.limiter.acquire(len).await;
    let permit = context
        .slots
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| EngineError::Worker("write semaphore closed".into()))?;
    let file = Arc::clone(&context.file);
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        file.write_at(bytes.as_ref(), offset)
    })
    .await
    .map_err(|error| EngineError::Worker(error.to_string()))??;

    claim.position.store(offset + len, Ordering::Release);
    context.job.record_written(offset, offset + len);
    tracing::debug!(offset, len, "wrote chunk");
    context.job.telemetry.add_written(len);
    context.engine.counters.add_disk_bytes(len);
    let _ = context.checkpoint.send((offset, offset + len));
    Ok(())
}

async fn persist(engine: &Engine, job: &Job, set: &IntervalSet) -> Result<()> {
    let record = PersistedDownload {
        id: job.id.clone(),
        url: job.url.lock().to_string(),
        path: job.path.to_string_lossy().into_owned(),
        filename: job.filename.clone(),
        total: job.total(),
        completed: set.ranges().to_vec(),
        etag: None,
        last_modified: None,
        sha256: job.sha256.clone(),
        destination: job.destination.to_string_lossy().into_owned(),
        headers: job
            .headers
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| (name.as_str().to_string(), value.to_string()))
            })
            .collect(),
        paused_by_user: job.paused_by_user.load(Ordering::Acquire),
        updated_at_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0),
    };
    let state = Arc::clone(&engine.state);
    tokio::task::spawn_blocking(move || state.save(&record))
        .await
        .map_err(|error| EngineError::Worker(error.to_string()))??;
    Ok(())
}

async fn finalize(engine: &Engine, job: &Job, file: Arc<DirectFile>) -> Result<()> {
    file.finalize()?;

    if engine.config.verify_checksums {
        if let Some(expected) = job.sha256.clone() {
            let path = file.path().to_path_buf();
            let actual = tokio::task::spawn_blocking(move || {
                checksum_file(&path, ChecksumAlgorithm::Sha256)
            })
            .await
            .map_err(|error| EngineError::Worker(error.to_string()))??;
            if !actual.eq_ignore_ascii_case(&expected) {
                return Err(EngineError::ChecksumMismatch { expected, actual });
            }
        }
    }

    if engine.config.categorize {
        // Windows cannot rename a file while a handle is open with write access.
        let from = file.path().to_path_buf();
        drop(file);
        let to = destination_for(&job.destination, &job.filename, true);
        let placed = tokio::task::spawn_blocking(move || place_file(&from, &to))
            .await
            .map_err(|error| EngineError::Worker(error.to_string()))??;
        *job.placed_path.lock() = Some(placed);
    }

    engine.state.remove(&job.id)?;
    *job.finished_in.lock() = Some(job.telemetry.elapsed());
    *job.completed_at.lock() = Some(SystemTime::now());
    engine.counters.set_active(
        engine
            .jobs
            .lock()
            .values()
            .filter(|job| job.status.lock().is_active())
            .count() as u32,
    );
    Ok(())
}

fn snapshot_of(job: &Job) -> DownloadSnapshot {
    DownloadSnapshot {
        id: job.id.clone(),
        filename: job.filename.clone(),
        path: job.display_path(),
        url: job.url.lock().to_string(),
        category: category_key(&job.filename),
        status: *job.status.lock(),
        total: job.total(),
        downloaded: job.telemetry.written(),
        speed_bps: 0,
        eta_secs: if job.total() > 0 {
            Some(job.total() as f64 / (32.0 * 1024.0 * 1024.0))
        } else {
            None
        },
        protocol: job.protocol.label().to_string(),
        connections: 0,
        segments: Vec::new(),
        finished_in_seconds: None,
        completed_at_ms: None,
        error: None,
    }
}

fn build_headers(pairs: &[(String, String)]) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    for (name, value) in pairs {
        let header_name = HeaderName::from_bytes(name.trim().as_bytes()).map_err(|error| {
            EngineError::Unsupported(format!("invalid header name {name:?}: {error}"))
        })?;
        let header_value = HeaderValue::from_str(value).map_err(|error| {
            EngineError::Unsupported(format!("invalid header value for {name:?}: {error}"))
        })?;
        headers.insert(header_name, header_value);
    }
    Ok(headers)
}

fn sanitize_filename(name: String) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    if trimmed.is_empty() {
        "download.bin".to_string()
    } else {
        trimmed
    }
}

/// File extension from a path, when the last segment ends in a short, plain
/// suffix such as `.dmg` or `.iso`.
fn file_extension(path: &str) -> Option<String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (_, extension) = name.rsplit_once('.')?;
    let extension = extension.to_ascii_lowercase();
    if (2..=6).contains(&extension.len())
        && extension.chars().all(|c| c.is_ascii_alphanumeric())
    {
        Some(extension)
    } else {
        None
    }
}

/// True when the URL path already names a file, so it is not a video page.
fn looks_like_file(url: &Url) -> bool {
    file_extension(url.path()).is_some()
}

/// Keep the caller's filename, but never drop an extension.
///
/// A browser capture can arrive as `vlc-3.0.24-universal`, and a server that
/// sends no `Content-Disposition` leaves the engine with no suffix at all.
/// Fall back to the URL path and then to the media type.
fn complete_name(
    chosen: Option<String>,
    disposition: Option<&str>,
    url: &Url,
    content_type: Option<&str>,
) -> String {
    let fallback = disposition
        .map(|value| value.to_string())
        .or_else(|| filename_from_url(url))
        .unwrap_or_else(|| "download.bin".to_string());
    let mut name = chosen.unwrap_or_else(|| fallback.clone());
    name = name.trim().to_string();
    if name.is_empty() {
        name = fallback.clone();
    }
    if file_extension(&name).is_none() {
        let extension = file_extension(&fallback)
            .or_else(|| file_extension(url.path()))
            .or_else(|| content_type.and_then(extension_for_type));
        if let Some(extension) = extension {
            name.push('.');
            name.push_str(&extension);
        }
    }
    name
}

/// Extension for a response media type, when the server names none.
fn extension_for_type(content_type: &str) -> Option<String> {
    let value = content_type.to_ascii_lowercase();
    let value = value.split(';').next().unwrap_or("").trim();
    let extension = match value {
        "application/x-apple-diskimage" => "dmg",
        "application/x-iso9660-image" => "iso",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        "video/x-matroska" => "mkv",
        "audio/mpeg" => "mp3",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "application/zip" => "zip",
        "application/x-7z-compressed" => "7z",
        "application/x-rar-compressed" => "rar",
        "application/gzip" | "application/x-gzip" => "gz",
        "application/x-xz" => "xz",
        "application/pdf" => "pdf",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        _ => return None,
    };
    Some(extension.to_string())
}

fn filename_from_url(url: &Url) -> Option<String> {
    let segments = url.path_segments()?;
    segments
        .filter(|segment| !segment.is_empty())
        .next_back()
        .map(|segment| segment.to_string())
}

fn category_key(filename: &str) -> String {
    match storage::category_for(filename) {
        "Video" => "video",
        "ISOs" => "iso",
        "Archives" => "archive",
        "Software" => "software",
        _ => "other",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filenames_are_sanitized() {
        assert_eq!(sanitize_filename("../evil.sh".into()), "_evil.sh");
        assert_eq!(sanitize_filename("".into()), "download.bin");
        assert_eq!(sanitize_filename("a/b:c.iso".into()), "a_b_c.iso");
    }

    #[test]
    fn url_tail_becomes_filename() {
        let url = Url::parse("https://cdn.example.com/files/ubuntu-26.04.iso?token=1")
            .expect("valid url");
        assert_eq!(filename_from_url(&url).as_deref(), Some("ubuntu-26.04.iso"));
    }

    #[test]
    fn keeps_or_adds_a_file_extension() {
        let url = Url::parse("https://example.com/vlc/vlc-3.0.24-universal.dmg").expect("url");
        assert_eq!(
            complete_name(Some("vlc-3.0.24-universal.dmg".into()), None, &url, None),
            "vlc-3.0.24-universal.dmg"
        );
        assert_eq!(
            complete_name(
                Some("vlc-3.0.24-universal".into()),
                None,
                &url,
                Some("application/octet-stream")
            ),
            "vlc-3.0.24-universal.dmg"
        );
        assert_eq!(
            complete_name(
                None,
                None,
                &Url::parse("https://example.com/get/app").expect("url"),
                Some("application/x-apple-diskimage")
            ),
            "app.dmg"
        );
    }

    #[test]
    fn file_links_are_not_video_pages() {
        assert!(looks_like_file(
            &Url::parse("https://get.videolan.org/vlc/3.0.24/macosx/vlc-3.0.24-universal.dmg")
                .expect("url")
        ));
        assert!(!looks_like_file(
            &Url::parse("https://movieboxhd.net/play/clashing-through-the-snow-AQVuXiHnhf2")
                .expect("url")
        ));
    }

    #[test]
    fn headers_reject_injection() {
        let bad = vec![("x-test".to_string(), "value\r\nInjected: 1".to_string())];
        assert!(build_headers(&bad).is_err());
        let good = vec![("cookie".to_string(), "a=b".to_string())];
        assert!(build_headers(&good).is_ok());
    }
}
