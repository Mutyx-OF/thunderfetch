//! Turbofetch desktop shell.
//!
//! One Tokio runtime is installed for the whole app with `max_blocking_threads(8)`
//! so disk flushes stay inside the engine's budget. A single 30 Hz ticker turns
//! engine snapshots into [`TelemetryFrame`]s and broadcasts them to every
//! subscribed `tauri::ipc::Channel`; workers never emit IPC events.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tauri::{Emitter, Manager};
use tokio::sync::broadcast;
use tauri_plugin_notification::NotificationExt;
use turbofetch_engine::capture;
use turbofetch_engine::{Engine, EngineConfig, JobStatus, TorrentManager};

mod commands;

use commands::{build_frame, load_settings, AppState, PendingCapture, StoredCapture};

/// Capture ids only need to be unique inside one app run.
fn next_capture_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or(0);
    format!("{millis}-{}", SEQ.fetch_add(1, Ordering::Relaxed))
}

/// Show a completion banner.
///
/// The notification plugin needs a signed app bundle on macOS; a binary run
/// straight from `target/debug` has none, so the system call is the fallback.
fn announce(app: &tauri::AppHandle, name: &str) {
    // One banner only. A signed `.app` uses the notification plugin; a binary
    // run from `target/debug` has no bundle, so it uses the system call.
    #[cfg(target_os = "macos")]
    if !is_bundled() {
        let script = format!(
            "display notification {:?} with title {:?}",
            name,
            "Turbofetch: download complete"
        );
        match std::process::Command::new("osascript")
            .arg("-e")
            .arg(script)
            .status()
        {
            Ok(_) => return,
            Err(error) => tracing::warn!(%error, "cannot run the system notification"),
        }
    }

    if let Err(error) = app
        .notification()
        .builder()
        .title("Download complete")
        .body(name)
        .show()
    {
        tracing::warn!(%error, "cannot show a completion notice");
    }
}

/// True when the binary runs from inside a macOS app bundle.
fn is_bundled() -> bool {
    std::env::current_exe()
        .map(|path| path.to_string_lossy().contains(".app/Contents/MacOS"))
        .unwrap_or(false)
}

/// Best guess for a filename from a URL, used to prefill the confirm dialog.
fn suggest_filename(url: &str) -> String {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let tail = without_query.rsplit('/').find(|part| !part.is_empty());
    match tail {
        Some(value) => value.to_string(),
        None => "download".to_string(),
    }
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "turbofetch=info,turbofetch_engine=info".into()),
        )
        .with_target(false)
        .init();

    // The engine caps concurrent blocking disk writes at 8. That budget only
    // holds if the shared runtime agrees, so install our own runtime first.
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .max_blocking_threads(8)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("turbofetch: cannot start runtime: {error}");
            std::process::exit(1);
        }
    };
    tauri::async_runtime::set(runtime.handle().clone());

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| PathBuf::from(".turbofetch"));
            if let Err(error) = std::fs::create_dir_all(&data_dir) {
                tracing::warn!(%error, "cannot create data directory");
            }

            let settings_path = data_dir.join("settings.json");
            let settings = load_settings(&settings_path);

            let config = EngineConfig {
                max_connections: settings.max_connections,
                categorize: settings.category_folders,
                verify_checksums: settings.verify_checksums,
                ..EngineConfig::default()
            };
            let engine = Arc::new(Engine::open(config, data_dir.join("downloads.redb"))?);
            engine.set_bandwidth_limit(settings.bandwidth_limit_mbps);
            if let Err(error) = engine.restore() {
                tracing::warn!(%error, "cannot restore checkpoints");
            }
            // `restore` reopens unfinished downloads as paused. Start them again
            // so a closed window does not cost the bytes already on disk. This
            // must run inside the runtime: `resume` spawns a task, and `setup`
            // runs on the main thread, where Tokio is not running.
            let resume_engine = Arc::clone(&engine);
            tauri::async_runtime::spawn(async move {
                if let Err(error) = resume_engine.resume_unfinished() {
                    tracing::warn!(%error, "cannot resume restored downloads");
                }
            });

            let (telemetry_tx, _) = broadcast::channel(32);
            let save_dir = turbofetch_engine::storage::expand_home(&settings.download_directory);
            let settings = Arc::new(Mutex::new(settings));
            let pending: Arc<Mutex<Vec<StoredCapture>>> = Arc::new(Mutex::new(Vec::new()));
            let torrents = Arc::new(TorrentManager::new(data_dir.clone()));
            let state = AppState {
                engine: Arc::clone(&engine),
                settings: Arc::clone(&settings),
                telemetry_tx: telemetry_tx.clone(),
                settings_path: settings_path.clone(),
                pending: Arc::clone(&pending),
                torrents: Arc::clone(&torrents),
                app: app.handle().clone(),
            };
            app.manage(state);

            // Open the torrent session at launch: torrents restored from disk
            // keep seeding, and finished ones stay visible and stoppable.
            let warm_torrents = Arc::clone(&torrents);
            tauri::async_runtime::spawn(async move {
                if let Err(error) = warm_torrents.warm(&save_dir).await {
                    tracing::warn!(%error, "torrent session did not start");
                }
            });

            // Single 30 Hz ticker: snapshots atomics, builds one frame, sends it
            // to every IPC channel subscriber.
            let ticker_engine = Arc::clone(&engine);
            let ticker_settings = Arc::clone(&settings);
            let ticker_torrents = Arc::clone(&torrents);
            let ticker_app = app.handle().clone();
            let ticker_tx = telemetry_tx.clone();
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_millis(33));
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                // Files that finished in an earlier run must not ring again.
                let mut announced: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                let mut first_pass = true;
                loop {
                    ticker.tick().await;
                    let snapshot = ticker_engine.snapshot();
                    let settings = ticker_settings.lock().clone();
                    let torrents = ticker_torrents.snapshots();

                    let mut finished: Vec<String> = Vec::new();
                    for download in &snapshot.downloads {
                        if download.status == JobStatus::Completed
                            && announced.insert(download.id.clone())
                            && !first_pass
                        {
                            finished.push(download.filename.clone());
                        }
                    }
                    for torrent in &torrents {
                        if torrent.status == "completed"
                            && announced.insert(torrent.id.clone())
                            && !first_pass
                        {
                            finished.push(torrent.name.clone());
                        }
                    }
                    first_pass = false;
                    for name in finished {
                        announce(&ticker_app, &name);
                        let _ = ticker_app.emit("download-completed", name);
                    }

                    if ticker_tx
                        .send(build_frame(snapshot, &settings, torrents))
                        .is_err()
                    {
                        // No subscribers right now; keep the engine counters warm.
                        continue;
                    }
                }
            });

            // Browser capture listener (Unix socket / Windows named pipe).
            //
            // A capture is queued, never started: the extension only tells the
            // app what the browser was about to download. The user confirms
            // the name and quality in the app before any transfer begins.
            let capture_settings = Arc::clone(&settings);
            let capture_pending = Arc::clone(&pending);
            let capture_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let handler_pending = Arc::clone(&capture_pending);
                let handler_handle = capture_handle.clone();
                let result = capture::serve(capture::socket_path(), move |request| {
                    let pending = Arc::clone(&handler_pending);
                    let handle = handler_handle.clone();
                    let settings = Arc::clone(&capture_settings);
                    async move {
                        if request.ping || request.url.is_empty() {
                            return Ok(());
                        }
                        let summary = PendingCapture {
                            id: next_capture_id(),
                            url: request.url.clone(),
                            filename: request
                                .filename
                                .clone()
                                .filter(|value| !value.trim().is_empty())
                                .unwrap_or_else(|| suggest_filename(&request.url)),
                            quality: request.quality.clone(),
                            folder: settings.lock().download_directory.clone(),
                        };
                        pending.lock().push(StoredCapture {
                            summary: summary.clone(),
                            headers: request.request_headers(),
                            cookies: request.cookies.clone(),
                        });
                        tracing::info!(url = %summary.url, "capture waiting for confirmation");
                        if let Err(error) = handle.emit("capture-pending", summary) {
                            tracing::warn!(%error, "cannot notify the window about a capture");
                        }
                        Ok(())
                    }
                })
                .await;
                if let Err(error) = result {
                    tracing::warn!(%error, "capture channel stopped");
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::pending_captures,
            commands::start_capture,
            commands::discard_capture,
            commands::add_download,
            commands::inspect_torrent,
            commands::add_torrent,
            commands::pause_download,
            commands::resume_download,
            commands::remove_download,
            commands::refresh_url,
            commands::pause_all,
            commands::resume_all,
            commands::update_settings,
            commands::stream_telemetry,
            commands::open_download_folder,
        ])
        .run(tauri::generate_context!());

    if let Err(error) = app {
        eprintln!("turbofetch: fatal: {error}");
        std::process::exit(1);
    }

    drop(runtime);
}
