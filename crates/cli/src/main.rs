//! `turbofetch` CLI: one-shot download with a live multi-connection readout.
//!
//! This binary exists to benchmark the engine against IDM on the same link:
//! both tools fetch the same URL with the same connection count, and the wall
//! clock plus average MB/s are printed side by side.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::Parser;
use indicatif::{ProgressBar, ProgressStyle};
use turbofetch_engine::{
    DownloadRequest, Engine, EngineConfig, JobStatus,
};

/// Command line arguments.
#[derive(Debug, Parser)]
#[command(name = "turbofetch", version, about = "High-throughput download manager")]
struct Args {
    /// Source URL.
    url: String,

    /// Output directory.
    #[arg(short, long, default_value = ".")]
    output: PathBuf,

    /// Override the filename.
    #[arg(short = 'n', long)]
    filename: Option<String>,

    /// Maximum connections per file.
    #[arg(short = 'c', long, default_value_t = 32)]
    connections: usize,

    /// Expected SHA-256 checksum.
    #[arg(long)]
    sha256: Option<String>,

    /// Media quality for video pages: best, 1080, 720, 480, 360 or audio.
    #[arg(short = 'q', long, default_value = "best")]
    quality: String,

    /// Disable category subfolders.
    #[arg(long)]
    no_categorize: bool,

    /// Resume state database location.
    #[arg(long)]
    state: Option<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    // RUST_LOG controls the engine's diagnostics; default to warnings so the
    // progress bar stays readable.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "turbofetch=warn,turbofetch_engine=warn".into()),
        )
        .with_target(false)
        .init();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .max_blocking_threads(8)
        .enable_all()
        .build()
        .context("failed to build the tokio runtime")?;
    runtime.block_on(run(args))
}

async fn run(args: Args) -> Result<()> {
    let config = EngineConfig {
        max_connections: args.connections.max(1),
        initial_connections: 4.min(args.connections.max(1)),
        categorize: !args.no_categorize,
        ..EngineConfig::default()
    };

    let state_path = args.state.unwrap_or_else(|| {
        std::env::temp_dir().join(format!("turbofetch-{}.redb", std::process::id()))
    });
    let engine = Arc::new(Engine::open(config, &state_path).context("open engine")?);

    let request = DownloadRequest {
        cookies: None,
        quality: Some(args.quality.clone()),
        url: args.url.clone(),
        destination: args.output.clone(),
        filename: args.filename,
        headers: Vec::new(),
        sha256: args.sha256,
    };

    let started = Instant::now();
    let initial = engine.start(request).await.context("start download")?;
    let id = initial.id.clone();
    let total = initial.total;
    println!(
        "Turbofetch → {} ({})",
        initial.filename,
        if total > 0 {
            format!("{:.2} GiB", total as f64 / 1024.0 / 1024.0 / 1024.0)
        } else {
            "unknown size".to_string()
        }
    );

    let bar = ProgressBar::new(total);
    bar.set_style(
        ProgressStyle::with_template(
            "{spinner:.cyan} {wide_bar:.cyan/white.dim} {bytes}/{total_bytes} {bytes_per_sec} {msg}",
        )
        .context("progress style")?
        .progress_chars("█▓░"),
    );

    let mut ticker = tokio::time::interval(Duration::from_millis(100));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                engine.pause_all().ok();
                bar.abandon_with_message("interrupted; ranges checkpointed");
                return Ok(());
            }
            _ = ticker.tick() => {
                let snapshot = engine.snapshot();
                let Some(download) = snapshot.downloads.iter().find(|download| download.id == id) else {
                    break;
                };
                bar.set_position(download.downloaded);
                let eta = download
                    .eta_secs
                    .map(|secs| {
                        if secs < 60.0 {
                            format!("{secs:.1}s")
                        } else {
                            format!("{:.1}m", secs / 60.0)
                        }
                    })
                    .unwrap_or_else(|| "—".to_string());
                bar.set_message(format!(
                    "{} • {} conns • ETA {eta}",
                    download.protocol, download.connections
                ));

                match download.status {
                    JobStatus::Completed => {
                        bar.finish_with_message("completed");
                        break;
                    }
                    JobStatus::Error => {
                        bar.abandon_with_message(
                            download.error.clone().unwrap_or_else(|| "failed".into()),
                        );
                        anyhow::bail!("download failed");
                    }
                    _ => {}
                }
            }
        }
    }

    let elapsed = started.elapsed().as_secs_f64();
    let average = total as f64 / elapsed.max(0.001);
    println!(
        "Done in {:.1}s • avg {:.1} MB/s • state {}",
        elapsed,
        average / 1024.0 / 1024.0,
        state_path.display()
    );
    Ok(())
}
