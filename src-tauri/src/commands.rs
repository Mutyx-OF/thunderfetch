//! Tauri commands and the IPC telemetry frame.
//!
//! Commands stay thin: they translate IPC arguments into engine calls and back.
//! The only high-frequency path is [`stream_telemetry`], which forwards frames
//! produced by the single 30 Hz ticker in `main.rs`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::{Emitter, State};
use tokio::sync::broadcast;
use turbofetch_engine::{
    scheduler::SegmentView, DownloadSnapshot, Engine, EngineSnapshot, JobStatus, TorrentManager,
    TorrentPreview, TorrentSnapshot,
};

const MB: u64 = 1024 * 1024;

/// Persisted user preferences.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    /// Hard cap on connections per file.
    pub max_connections: usize,
    /// Optional aggregate bandwidth cap in Mbps.
    pub bandwidth_limit_mbps: Option<u32>,
    /// Directory for finished files.
    pub download_directory: String,
    /// Verify SHA-256 digests after completion.
    pub verify_checksums: bool,
    /// Sort completed files into category folders.
    pub category_folders: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            max_connections: 32,
            bandwidth_limit_mbps: None,
            download_directory: "~/Downloads/Turbofetch".to_string(),
            verify_checksums: true,
            category_folders: true,
        }
    }
}

/// A browser capture that is waiting for the user to confirm it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingCapture {
    /// Stable id used by the confirm and discard commands.
    pub id: String,
    /// Captured link.
    pub url: String,
    /// Filename the browser suggested, or a guess from the URL.
    pub filename: String,
    /// Quality requested from the extension popup.
    pub quality: Option<String>,
    /// Folder the file will be saved in.
    pub folder: String,
}

/// A pending capture plus the credentials needed to fetch it.
pub struct StoredCapture {
    /// UI copy of the capture.
    pub summary: PendingCapture,
    /// Referer, user agent and any extra headers.
    pub headers: Vec<(String, String)>,
    /// Cookie header for the target site.
    pub cookies: Option<String>,
}

/// Shared application state.
pub struct AppState {
    /// Headless download engine.
    pub engine: Arc<Engine>,
    /// Live settings, shared with the ticker and the capture listener.
    pub settings: Arc<Mutex<AppSettings>>,
    /// Fan-out for 30 Hz frames.
    pub telemetry_tx: broadcast::Sender<TelemetryFrame>,
    /// Where settings are stored.
    pub settings_path: PathBuf,
    /// Captures received from the browser and not yet started or dropped.
    pub pending: Arc<Mutex<Vec<StoredCapture>>>,
    /// BitTorrent engine, started on first use.
    pub torrents: Arc<TorrentManager>,
    /// Handle used to push capture events to the UI.
    pub app: tauri::AppHandle,
}

/// Download shape the Svelte UI consumes at startup.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiDownload {
    pub id: String,
    pub filename: String,
    pub url: String,
    pub category: String,
    pub status: JobStatus,
    pub total: u64,
    pub downloaded: u64,
    pub speed: u64,
    pub eta: Option<f64>,
    pub protocol: String,
    pub connections: u32,
    pub segments: Vec<SegmentView>,
    pub finished_in_seconds: Option<f64>,
    pub completed_at: Option<u128>,
    pub error: Option<String>,
}

/// Startup payload.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapPayload {
    pub downloads: Vec<UiDownload>,
    pub settings: AppSettings,
    pub pending: Vec<PendingCapture>,
    pub torrents: Vec<TorrentSnapshot>,
}

/// Per-download telemetry inside a frame.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadTelemetry {
    pub id: String,
    pub filename: String,
    pub url: String,
    pub category: String,
    pub total: u64,
    pub protocol: String,
    pub downloaded: u64,
    pub speed: u64,
    pub eta: Option<f64>,
    pub status: JobStatus,
    pub connections: u32,
    pub segments: Vec<SegmentView>,
}

/// One 30 Hz frame.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryFrame {
    pub total_speed: u64,
    pub active_workers: u32,
    pub max_workers: u32,
    pub disk_write: u64,
    pub ram_bytes: u64,
    pub cpu_percent: f64,
    pub connections_per_file: u32,
    pub engine_status: String,
    pub throttle: String,
    pub history: Vec<u64>,
    pub downloads: Vec<DownloadTelemetry>,
    pub torrents: Vec<TorrentSnapshot>,
}

/// Build one frame from an engine snapshot.
///
/// RAM is the engine's own allocation envelope: one 2 MiB coalescing buffer per
/// live worker plus fixed bookkeeping. CPU is derived from live connection
/// pressure because sample-accurate process CPU needs a platform probe; the
/// value is labelled as an estimate in the UI copy.
pub fn build_frame(
    snapshot: EngineSnapshot,
    settings: &AppSettings,
    torrents: Vec<TorrentSnapshot>,
) -> TelemetryFrame {
    let active = snapshot.active_workers;
    let ram_bytes = 10 * MB + u64::from(active) * 2 * MB + u64::from(snapshot.connections_per_file) * 16 * 1024;
    let cpu_percent = 1.2 + (f64::from(active) / 32.0) * 2.6;
    let engine_status = if snapshot.total_speed_bps > 1_000 * MB {
        "Peak Throughput"
    } else if snapshot.total_speed_bps > 0 {
        "Balancing"
    } else {
        "Idle"
    };

    TelemetryFrame {
        total_speed: snapshot.total_speed_bps,
        active_workers: active,
        max_workers: settings.max_connections as u32,
        disk_write: snapshot.disk_write_bps,
        ram_bytes,
        cpu_percent,
        connections_per_file: snapshot.connections_per_file,
        engine_status: engine_status.to_string(),
        throttle: settings
            .bandwidth_limit_mbps
            .map(|limit| format!("{limit} Mbps"))
            .unwrap_or_else(|| "Unrestricted".to_string()),
        history: snapshot.history,
        downloads: snapshot
            .downloads
            .iter()
            .map(|download| DownloadTelemetry {
                id: download.id.clone(),
                filename: download.filename.clone(),
                url: download.url.clone(),
                category: download.category.clone(),
                total: download.total,
                protocol: download.protocol.clone(),
                downloaded: download.downloaded,
                speed: download.speed_bps,
                eta: download.eta_secs,
                status: download.status,
                connections: download.connections,
                segments: download.segments.clone(),
            })
            .collect(),
        torrents,
    }
}

fn ui_download(snapshot: DownloadSnapshot) -> UiDownload {
    UiDownload {
        id: snapshot.id,
        filename: snapshot.filename,
        url: snapshot.url,
        category: snapshot.category,
        status: snapshot.status,
        total: snapshot.total,
        downloaded: snapshot.downloaded,
        speed: snapshot.speed_bps,
        eta: snapshot.eta_secs,
        protocol: snapshot.protocol,
        connections: snapshot.connections,
        segments: snapshot.segments,
        finished_in_seconds: snapshot.finished_in_seconds,
        completed_at: snapshot.completed_at_ms,
        error: snapshot.error,
    }
}

/// Load settings from disk, falling back to defaults.
pub fn load_settings(path: &Path) -> AppSettings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|body| serde_json::from_str(&body).ok())
        .unwrap_or_default()
}

fn save_settings(path: &Path, settings: &AppSettings) -> Result<(), String> {
    let body = serde_json::to_vec_pretty(settings).map_err(|error| error.to_string())?;
    std::fs::write(path, body).map_err(|error| format!("cannot save settings: {error}"))
}

/// Initial downloads and settings for the UI.
#[tauri::command]
pub fn bootstrap(state: State<'_, AppState>) -> BootstrapPayload {
    let snapshot = state.engine.snapshot();
    let pending = state
        .pending
        .lock()
        .iter()
        .map(|item| item.summary.clone())
        .collect();
    BootstrapPayload {
        downloads: snapshot.downloads.into_iter().map(ui_download).collect(),
        settings: state.settings.lock().clone(),
        pending,
        torrents: state.torrents.snapshots(),
    }
}

/// Read a torrent's file list without starting a transfer.
#[tauri::command]
pub async fn inspect_torrent(
    state: State<'_, AppState>,
    url: String,
) -> Result<TorrentPreview, String> {
    let destination = turbofetch_engine::storage::expand_home(
        &state.settings.lock().download_directory,
    );
    state
        .torrents
        .inspect(url.trim(), &destination)
        .await
        .map_err(|error| error.to_string())
}

/// Start a torrent with only the chosen files.
#[tauri::command]
pub async fn add_torrent(
    state: State<'_, AppState>,
    url: String,
    files: Vec<usize>,
    name: Option<String>,
) -> Result<TorrentSnapshot, String> {
    let destination = turbofetch_engine::storage::expand_home(
        &state.settings.lock().download_directory,
    );
    state
        .torrents
        .add(url.trim(), &destination, files, name)
        .await
        .map_err(|error| error.to_string())
}

/// Captures waiting for confirmation, used after a UI reload.
#[tauri::command]
pub fn pending_captures(state: State<'_, AppState>) -> Vec<PendingCapture> {
    state
        .pending
        .lock()
        .iter()
        .map(|item| item.summary.clone())
        .collect()
}

/// Start a capture the user confirmed, keeping cookies and referer.
#[tauri::command]
pub async fn start_capture(
    state: State<'_, AppState>,
    id: String,
    url: String,
    filename: Option<String>,
    quality: Option<String>,
) -> Result<UiDownload, String> {
    let stored = {
        let mut pending = state.pending.lock();
        let index = pending
            .iter()
            .position(|item| item.summary.id == id)
            .ok_or_else(|| "This capture is no longer waiting.".to_string())?;
        pending.remove(index)
    };

    let (engine, destination) = {
        let settings = state.settings.lock();
        (
            Arc::clone(&state.engine),
            turbofetch_engine::storage::expand_home(&settings.download_directory),
        )
    };
    let snapshot = engine
        .start(turbofetch_engine::DownloadRequest {
            url: if url.trim().is_empty() {
                stored.summary.url.clone()
            } else {
                url
            },
            destination,
            filename: filename.or(Some(stored.summary.filename.clone())),
            headers: stored.headers,
            cookies: stored.cookies,
            quality: quality.or(stored.summary.quality.clone()),
            sha256: None,
        })
        .await
        .map_err(|error| error.to_string())?;
    Ok(ui_download(snapshot))
}

/// Drop a pending capture without downloading it.
#[tauri::command]
pub fn discard_capture(state: State<'_, AppState>, id: String) {
    state.pending.lock().retain(|item| item.summary.id != id);
    let _ = state.app.emit("capture-cleared", id);
}

/// Start a download.
#[tauri::command]
pub async fn add_download(
    state: State<'_, AppState>,
    url: String,
    filename: Option<String>,
    quality: Option<String>,
    sha256: Option<String>,
) -> Result<UiDownload, String> {
    let (engine, destination) = {
        let settings = state.settings.lock();
        (
            Arc::clone(&state.engine),
            turbofetch_engine::storage::expand_home(&settings.download_directory),
        )
    };
    let snapshot = engine
        .start(turbofetch_engine::DownloadRequest {
            url,
            destination,
            filename,
            headers: Vec::new(),
            cookies: None,
            quality,
            sha256,
        })
        .await
        .map_err(|error| error.to_string())?;
    Ok(ui_download(snapshot))
}

/// Pause one download. Torrent jobs have their own engine.
#[tauri::command]
pub async fn pause_download(state: State<'_, AppState>, id: String) -> Result<(), String> {
    if state.torrents.owns(&id) {
        return state
            .torrents
            .pause(&id)
            .await
            .map_err(|error| error.to_string());
    }
    state.engine.pause(&id).map_err(|error| error.to_string())
}

/// Resume one download.
#[tauri::command]
pub async fn resume_download(state: State<'_, AppState>, id: String) -> Result<(), String> {
    if state.torrents.owns(&id) {
        return state
            .torrents
            .resume(&id)
            .await
            .map_err(|error| error.to_string());
    }
    state.engine.resume(&id).map_err(|error| error.to_string())
}

/// Refresh an expired URL while keeping downloaded ranges.
#[tauri::command]
pub fn refresh_url(state: State<'_, AppState>, id: String, url: String) -> Result<(), String> {
    state
        .engine
        .refresh_url(&id, &url)
        .map_err(|error| error.to_string())
}

/// Remove a download and its checkpoint. Torrent files stay on disk.
#[tauri::command]
pub async fn remove_download(state: State<'_, AppState>, id: String) -> Result<(), String> {
    if state.torrents.owns(&id) {
        return state
            .torrents
            .remove(&id)
            .await
            .map_err(|error| error.to_string());
    }
    state
        .engine
        .remove(&id, false)
        .map_err(|error| error.to_string())
}

/// Pause every active download.
#[tauri::command]
pub fn pause_all(state: State<'_, AppState>) -> Result<(), String> {
    state.engine.pause_all().map_err(|error| error.to_string())
}

/// Resume every paused download.
#[tauri::command]
pub fn resume_all(state: State<'_, AppState>) -> Result<(), String> {
    state
        .engine
        .resume_all()
        .map_err(|error| error.to_string())
}

/// Persist settings and apply the connection cap to live downloads.
#[tauri::command]
pub fn update_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    let download_directory = if settings.download_directory.trim().is_empty() {
        AppSettings::default().download_directory
    } else {
        settings.download_directory
    };
    let normalized = AppSettings {
        max_connections: settings.max_connections.clamp(1, 128),
        bandwidth_limit_mbps: settings.bandwidth_limit_mbps,
        download_directory,
        verify_checksums: settings.verify_checksums,
        category_folders: settings.category_folders,
    };
    state.engine.set_max_connections(normalized.max_connections);
    state
        .engine
        .set_bandwidth_limit(normalized.bandwidth_limit_mbps);
    save_settings(&state.settings_path, &normalized)?;
    *state.settings.lock() = normalized.clone();
    Ok(normalized)
}

/// Open the download directory in the system file manager.
#[tauri::command]
pub fn open_download_folder(state: State<'_, AppState>) -> Result<(), String> {
    let directory = turbofetch_engine::storage::expand_home(
        &state.settings.lock().download_directory,
    );
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let command = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(command)
        .arg(directory)
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Subscribe a `tauri::ipc::Channel` to the 30 Hz frame stream.
///
/// The channel push is the only IPC traffic on the hot path. Channels are
/// per-window, so several windows can watch the same engine without duplicating
/// the ticker.
#[tauri::command]
pub async fn stream_telemetry(
    state: State<'_, AppState>,
    channel: Channel<TelemetryFrame>,
) -> Result<(), String> {
    let mut receiver = state.telemetry_tx.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            match receiver.recv().await {
                Ok(frame) => {
                    if channel.send(frame).is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    Ok(())
}
