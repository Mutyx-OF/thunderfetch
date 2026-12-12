//! BitTorrent jobs, backed by `librqbit`.
//!
//! HTTP and BitTorrent cannot share one worker pool: peers send pieces out of
//! order and every piece carries its own hash. This module owns a single
//! long-lived [`librqbit::Session`] and maps each torrent onto the same
//! progress/speed shape the UI already renders for HTTP downloads.
//!
//! Nothing starts by itself. [`TorrentManager::inspect`] resolves the magnet's
//! metadata and returns the file list, and only [`TorrentManager::add`] starts
//! a transfer, with the file selection the user made.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use librqbit::api::TorrentIdOrHash;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ManagedTorrent, Session, SessionOptions,
    SessionPersistenceConfig, TorrentStatsState,
};

/// A running torrent. librqbit calls this a handle; it is an `Arc`.
type ManagedTorrentHandle = Arc<ManagedTorrent>;
use parking_lot::Mutex;
use serde::Serialize;

use crate::error::{EngineError, Result};

/// One file inside a torrent.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentFileEntry {
    /// Stable index used to select or skip the file.
    pub index: usize,
    /// Path inside the torrent.
    pub path: String,
    /// Size in bytes.
    pub length: u64,
}

/// File list shown in the confirm dialog before a transfer starts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentPreview {
    /// Torrent name from its metadata.
    pub name: String,
    /// Sum of all file sizes.
    pub total: u64,
    /// Every file, padding entries excluded.
    pub files: Vec<TorrentFileEntry>,
}

/// UI view of one running torrent.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentSnapshot {
    /// Job id, prefixed with `bt-`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Magnet link or torrent URL the user supplied.
    pub url: String,
    /// Folder that receives the files.
    pub path: String,
    /// `queued`, `downloading`, `paused`, `completed` or `error`.
    pub status: &'static str,
    /// Bytes selected by the user.
    pub total: u64,
    /// Bytes verified on disk.
    pub downloaded: u64,
    /// Bytes per second over the last sample window.
    pub speed: u64,
    /// Seconds remaining, when the speed is known.
    pub eta: Option<f64>,
    /// Connected peers.
    pub peers: u32,
    /// Connected peers that already have the whole torrent.
    pub seeders: u32,
    /// Bytes sent back to the swarm.
    pub uploaded: u64,
    /// Upload rate over the last sample window.
    pub upload_speed: u64,
    /// Uploaded divided by downloaded.
    pub ratio: f64,
    /// True once every piece is on disk and peers can pull from us.
    pub seeding: bool,
    /// Fatal message, when any.
    pub error: Option<String>,
}

struct Sample {
    bytes: u64,
    uploaded: u64,
    at: Instant,
    speed: f64,
    up_speed: f64,
}

/// One torrent the user started.
struct TorrentJob {
    id: String,
    url: String,
    name: String,
    folder: PathBuf,
    total: u64,
    handle: Mutex<Option<ManagedTorrentHandle>>,
}

impl TorrentJob {
    fn snapshot(&self, samples: &mut HashMap<String, Sample>, now: Instant) -> TorrentSnapshot {
        let handle = self.handle.lock().clone();
        let Some(handle) = handle else {
            return TorrentSnapshot {
                id: self.id.clone(),
                name: self.name.clone(),
                url: self.url.clone(),
                path: self.folder.to_string_lossy().to_string(),
                status: "queued",
                total: self.total,
                downloaded: 0,
                speed: 0,
                eta: None,
                peers: 0,
                seeders: 0,
                uploaded: 0,
                upload_speed: 0,
                ratio: 0.0,
                seeding: false,
                error: None,
            };
        };

        let stats = handle.stats();
        let total = if stats.total_bytes > 0 {
            stats.total_bytes
        } else {
            self.total
        };
        let downloaded = stats.progress_bytes;
        let uploaded = stats.uploaded_bytes;

        let (peers, seeders) = stats
            .live
            .as_ref()
            .map(|live| (live.snapshot.peer_stats.live, live.snapshot.peer_stats.live_seeders))
            .unwrap_or((0, 0));

        let status = match stats.state {
            TorrentStatsState::Live => {
                if stats.finished {
                    "completed"
                } else {
                    "downloading"
                }
            }
            TorrentStatsState::Paused => "paused",
            TorrentStatsState::Initializing { paused: true } => "paused",
            TorrentStatsState::Initializing { paused: false } => "queued",
            TorrentStatsState::Error => "error",
        };

        // Speed comes from the delta between frames; librqbit's own estimator is
        // in megabits and would need a second conversion here.
        let (speed, up_speed) = match samples.get_mut(&self.id) {
            Some(sample) => {
                let elapsed = now.duration_since(sample.at).as_secs_f64();
                if elapsed >= 0.35 {
                    let delta = downloaded.saturating_sub(sample.bytes) as f64;
                    let up_delta = uploaded.saturating_sub(sample.uploaded) as f64;
                    sample.speed = delta / elapsed;
                    sample.up_speed = up_delta / elapsed;
                    sample.bytes = downloaded;
                    sample.uploaded = uploaded;
                    sample.at = now;
                }
                (sample.speed, sample.up_speed)
            }
            None => {
                samples.insert(
                    self.id.clone(),
                    Sample {
                        bytes: downloaded,
                        uploaded,
                        at: now,
                        speed: 0.0,
                        up_speed: 0.0,
                    },
                );
                (0.0, 0.0)
            }
        };

        let eta = if speed > 1.0 && total > downloaded {
            Some((total - downloaded) as f64 / speed)
        } else {
            None
        };

        TorrentSnapshot {
            id: self.id.clone(),
            name: self.name.clone(),
            url: self.url.clone(),
            path: handle.output_folder().to_string_lossy().to_string(),
            status,
            total,
            downloaded,
            speed: speed as u64,
            eta,
            peers,
            seeders,
            uploaded,
            upload_speed: up_speed as u64,
            ratio: if downloaded > 0 {
                uploaded as f64 / downloaded as f64
            } else {
                0.0
            },
            seeding: stats.finished && matches!(stats.state, TorrentStatsState::Live),
            error: stats.error.clone(),
        }
    }
}

/// Owns the BitTorrent session and every torrent job.
pub struct TorrentManager {
    session: tokio::sync::Mutex<Option<Arc<Session>>>,
    jobs: Mutex<HashMap<String, Arc<TorrentJob>>>,
    samples: Mutex<HashMap<String, Sample>>,
    state_dir: PathBuf,
}

impl TorrentManager {
    /// Create a manager whose resume state lives under `state_dir`.
    pub fn new(state_dir: PathBuf) -> Self {
        Self {
            session: tokio::sync::Mutex::new(None),
            jobs: Mutex::new(HashMap::new()),
            samples: Mutex::new(HashMap::new()),
            state_dir,
        }
    }

    /// Start the session on first use. DHT and trackers stay on, and fast
    /// resume means a restart does not re-hash finished pieces.
    async fn session(&self, download_dir: &Path) -> Result<Arc<Session>> {
        let mut slot = self.session.lock().await;
        if let Some(session) = slot.as_ref() {
            return Ok(Arc::clone(session));
        }
        let persistence = self.state_dir.join("torrents");
        // Keep every file we write inside our own data folder. The default DHT
        // path is shared with any other rqbit-based app on the machine, and two
        // sessions cannot hold the same file.
        let _ = std::fs::create_dir_all(&persistence);
        let options = |upnp: bool| SessionOptions {
            fastresume: true,
            persistence: Some(SessionPersistenceConfig::Json {
                folder: Some(persistence.clone()),
            }),
            dht: Some(librqbit::DhtSessionConfig {
                persistence: Some(librqbit::dht::DhtPersistenceConfig {
                    config_filename: Some(persistence.join("dht.json")),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            client_name_and_version: Some("Turbofetch 0.1.0".to_string()),
            // An open, mapped port lets peers connect to us. That is what makes
            // seeding work: a client that only dials out gets few upload slots.
            listen: Some(librqbit::ListenerOptions {
                enable_upnp_port_forwarding: upnp,
                ..Default::default()
            }),
            ..Default::default()
        };
        let session = match Session::new_with_opts(download_dir.to_path_buf(), options(true)).await {
            Ok(session) => session,
            Err(error) => {
                tracing::warn!(%error, "port mapping failed, listening without it");
                Session::new_with_opts(download_dir.to_path_buf(), options(false))
                    .await
                    .map_err(|error| {
                        EngineError::Torrent(format!("cannot start the torrent engine: {error}"))
                    })?
            }
        };
        tracing::info!(folder = %download_dir.display(), "torrent session started");
        // Torrents restored from disk keep seeding after a restart. Bring them
        // into the job list too, or they would run unseen with no way to stop.
        self.adopt(&session);
        *slot = Some(Arc::clone(&session));
        Ok(session)
    }

    /// Add restored session torrents to the job list.
    fn adopt(&self, session: &Arc<Session>) {
        let handles: Vec<ManagedTorrentHandle> = session.with_torrents(|torrents| {
            torrents.map(|(_, handle)| Arc::clone(handle)).collect()
        });
        let mut jobs = self.jobs.lock();
        let known: Vec<ManagedTorrentHandle> = jobs
            .values()
            .filter_map(|job| job.handle.lock().clone())
            .collect();
        for handle in handles {
            if known.iter().any(|existing| Arc::ptr_eq(existing, &handle)) {
                continue;
            }
            let stats = handle.stats();
            let name = handle.name().unwrap_or_else(|| "torrent".to_string());
            let job = Arc::new(TorrentJob {
                id: format!("bt-{}", uuid::Uuid::new_v4()),
                url: String::new(),
                name,
                folder: handle.output_folder().to_path_buf(),
                total: stats.total_bytes,
                handle: Mutex::new(Some(handle)),
            });
            jobs.insert(job.id.clone(), job);
        }
    }

    /// Turn a magnet link or a `.torrent` link into the bytes librqbit wants.
    async fn source(&self, source: &str) -> Result<AddTorrent<'static>> {
        let trimmed = source.trim();
        if trimmed.starts_with("magnet:") {
            return Ok(AddTorrent::from_url(trimmed.to_string()));
        }
        if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
            return Ok(AddTorrent::from_url(trimmed.to_string()));
        }
        // A `.torrent` link is a small file; fetch it and hand over the bytes.
        let response = reqwest::get(trimmed)
            .await
            .map_err(|error| EngineError::Torrent(format!("cannot fetch the torrent file: {error}")))?;
        if !response.status().is_success() {
            return Err(EngineError::Torrent(format!(
                "the torrent link returned {}",
                response.status()
            )));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|error| EngineError::Torrent(format!("cannot read the torrent file: {error}")))?;
        Ok(AddTorrent::from_bytes(bytes))
    }

    /// Resolve the metadata and list the files without downloading anything.
    pub async fn inspect(&self, source: &str, download_dir: &Path) -> Result<TorrentPreview> {
        let session = self.session(download_dir).await?;
        let add = self.source(source).await?;
        let response = session
            .add_torrent(
                add,
                Some(AddTorrentOptions {
                    list_only: true,
                    ..Default::default()
                }),
            )
            .await
            .map_err(|error| EngineError::Torrent(format!("cannot read the torrent: {error}")))?;

        match response {
            AddTorrentResponse::ListOnly(listed) => {
                let name = listed
                    .info
                    .name()
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "torrent".to_string());
                Ok(preview(&name, &listed.info))
            }
            AddTorrentResponse::Added(_, handle) | AddTorrentResponse::AlreadyManaged(_, handle) => {
                let name = handle.name().unwrap_or_else(|| "torrent".to_string());
                handle
                    .with_metadata(|metadata| preview_torrent(&name, metadata))
                    .map_err(|error| EngineError::Torrent(error.to_string()))
            }
        }
    }

    /// Start a torrent with only the chosen files.
    pub async fn add(
        &self,
        source: &str,
        download_dir: &Path,
        files: Vec<usize>,
        name: Option<String>,
    ) -> Result<TorrentSnapshot> {
        let session = self.session(download_dir).await?;
        let add = self.source(source).await?;
        let selection = if files.is_empty() { None } else { Some(files) };
        let response = session
            .add_torrent(
                add,
                Some(AddTorrentOptions {
                    only_files: selection,
                    overwrite: true,
                    ..Default::default()
                }),
            )
            .await
            .map_err(|error| EngineError::Torrent(format!("cannot start the torrent: {error}")))?;

        let handle = response
            .into_handle()
            .ok_or_else(|| EngineError::Torrent("the torrent could not be started".into()))?;
        let display = name
            .filter(|value| !value.trim().is_empty())
            .or_else(|| handle.name())
            .unwrap_or_else(|| "torrent".to_string());

        let total = handle
            .stats()
            .total_bytes;
        let id = format!("bt-{}", uuid::Uuid::new_v4());
        let job = Arc::new(TorrentJob {
            id: id.clone(),
            url: source.to_string(),
            name: display,
            folder: handle.output_folder().to_path_buf(),
            total,
            handle: Mutex::new(Some(Arc::clone(&handle))),
        });
        self.jobs.lock().insert(id, Arc::clone(&job));
        tracing::info!(%source, total, "torrent started");
        Ok(job.snapshot(&mut self.samples.lock(), Instant::now()))
    }

    /// Every torrent, for the 30 Hz frame.
    pub fn snapshots(&self) -> Vec<TorrentSnapshot> {
        let jobs: Vec<Arc<TorrentJob>> = self.jobs.lock().values().cloned().collect();
        if jobs.is_empty() {
            return Vec::new();
        }
        let now = Instant::now();
        let mut samples = self.samples.lock();
        jobs.iter().map(|job| job.snapshot(&mut samples, now)).collect()
    }

    fn handle(&self, id: &str) -> Result<ManagedTorrentHandle> {
        let job = {
            let jobs = self.jobs.lock();
            jobs.get(id).cloned()
        }
        .ok_or_else(|| EngineError::Torrent("this torrent is no longer running".into()))?;
        let handle = job.handle.lock().clone();
        handle.ok_or_else(|| EngineError::Torrent("this torrent is no longer running".into()))
    }

    /// Pause one torrent.
    pub async fn pause(&self, id: &str) -> Result<()> {
        let handle = self.handle(id)?;
        let session = self.session.lock().await.clone().ok_or_else(|| {
            EngineError::Torrent("the torrent engine is not running".into())
        })?;
        session
            .pause(&handle)
            .await
            .map_err(|error| EngineError::Torrent(error.to_string()))
    }

    /// Resume one torrent.
    pub async fn resume(&self, id: &str) -> Result<()> {
        let handle = self.handle(id)?;
        let session = self.session.lock().await.clone().ok_or_else(|| {
            EngineError::Torrent("the torrent engine is not running".into())
        })?;
        session
            .unpause(&handle)
            .await
            .map_err(|error| EngineError::Torrent(error.to_string()))
    }

    /// Remove a torrent from the session. Downloaded files stay on disk.
    pub async fn remove(&self, id: &str) -> Result<()> {
        let handle = self.handle(id)?;
        let session = self.session.lock().await.clone().ok_or_else(|| {
            EngineError::Torrent("the torrent engine is not running".into())
        })?;
        session
            .delete(TorrentIdOrHash::Id(handle.id()), false)
            .await
            .map_err(|error| EngineError::Torrent(error.to_string()))?;
        self.jobs.lock().remove(id);
        self.samples.lock().remove(id);
        Ok(())
    }

    /// Start the session without adding anything, so restored torrents resume
    /// seeding at launch and appear in the list.
    pub async fn warm(&self, download_dir: &Path) -> Result<()> {
        self.session(download_dir).await.map(|_| ())
    }

    /// Address the session listens on for incoming peers, once it is running.
    pub async fn listen_addr(&self) -> Option<std::net::SocketAddr> {
        let slot = self.session.lock().await;
        slot.as_ref().and_then(|session| session.listen_addr())
    }

    /// True when this id belongs to a torrent job.
    pub fn owns(&self, id: &str) -> bool {
        id.starts_with("bt-")
    }

    /// True when a link needs the torrent engine.
    pub fn is_torrent_link(source: &str) -> bool {
        let trimmed = source.trim().to_ascii_lowercase();
        if trimmed.starts_with("magnet:") {
            return true;
        }
        let path = trimmed.split(['?', '#']).next().unwrap_or(&trimmed);
        path.ends_with(".torrent")
    }
}

fn preview<B: AsRef<[u8]>>(name: &str, info: &librqbit::ValidatedTorrentMetaV1Info<B>) -> TorrentPreview {
    let files = collect_files(info);
    let total = files.iter().map(|file| file.length).sum();
    TorrentPreview {
        name: name.to_string(),
        total,
        files,
    }
}

fn preview_torrent(name: &str, metadata: &Arc<librqbit::TorrentMetadata>) -> TorrentPreview {
    let files = collect_files(&metadata.info);
    let total = files.iter().map(|file| file.length).sum();
    TorrentPreview {
        name: name.to_string(),
        total,
        files,
    }
}

/// File list with padding entries removed. Indices stay aligned with the
/// torrent's own file order, so they can be sent back as `only_files`.
fn collect_files<B: AsRef<[u8]>>(
    info: &librqbit::ValidatedTorrentMetaV1Info<B>,
) -> Vec<TorrentFileEntry> {
    info.iter_file_details()
        .enumerate()
        .filter(|(_, details)| !details.attrs().padding)
        .map(|(index, details)| TorrentFileEntry {
            index,
            path: details.filename.to_pathbuf().to_string_lossy().to_string(),
            length: details.len,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::TorrentManager;

    #[test]
    fn recognises_torrent_links() {
        assert!(TorrentManager::is_torrent_link(
            "magnet:?xt=urn:btih:cab507494d02ebb1178b38f2e9d7be299c86b862"
        ));
        assert!(TorrentManager::is_torrent_link(
            "https://example.com/file.torrent?token=1"
        ));
        assert!(!TorrentManager::is_torrent_link(
            "https://example.com/file.iso"
        ));
    }
}
