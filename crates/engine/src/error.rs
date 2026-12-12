//! Typed error surface for the download engine.
//!
//! Every fallible operation returns [`Result`]. Library code never panics and
//! never unwraps; callers decide whether an error is fatal or retryable.

use std::path::PathBuf;

/// Errors produced by the engine, its transport layer and its storage layer.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// Transport or TLS failure from `reqwest`.
    #[error("http transport: {0}")]
    Http(#[from] reqwest::Error),

    /// Local filesystem failure.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),

    /// The caller supplied a URL that cannot be parsed.
    #[error("invalid url: {0}")]
    Url(#[from] url::ParseError),

    /// Persisted resume state is unreadable or corrupt.
    #[error("state store: {0}")]
    State(String),

    /// The remote server replied with a non-success status.
    #[error("server returned {status} for {url}")]
    Status {
        /// HTTP status code.
        status: u16,
        /// Requested URL.
        url: String,
    },

    /// The server ignored the `Range` header, so chunked writes are impossible.
    #[error("server does not support byte ranges for {0}")]
    RangeUnsupported(String),

    /// Content length changed between the probe and a range request.
    #[error("content length mismatch: expected {expected}, got {actual}")]
    SizeMismatch {
        /// Size reported by the probe.
        expected: u64,
        /// Size observed afterwards.
        actual: u64,
    },

    /// The checksum recorded for the download did not match the file.
    #[error("checksum mismatch: expected {expected}, found {actual}")]
    ChecksumMismatch {
        /// Digest supplied by the caller.
        expected: String,
        /// Digest computed from the finished file.
        actual: String,
    },

    /// A destination path could not be used.
    #[error("invalid destination {path}: {reason}")]
    Destination {
        /// Rejected path.
        path: PathBuf,
        /// Why the path was rejected.
        reason: String,
    },

    /// Work was cancelled (pause, shutdown or a superseded request).
    #[error("cancelled")]
    Cancelled,

    /// The engine is not configured for this operation yet.
    #[error("not supported: {0}")]
    Unsupported(String),

    /// A background task panicked or was aborted.
    #[error("worker task failed: {0}")]
    Worker(String),

    /// BitTorrent failure, with a message that is safe to show in the UI.
    #[error("torrent: {0}")]
    Torrent(String),
}

/// Convenience alias used across the crate.
pub type Result<T> = std::result::Result<T, EngineError>;

impl EngineError {
    /// True when the error is worth retrying on a fresh connection.
    pub fn is_retryable(&self) -> bool {
        match self {
            EngineError::Http(error) => error.is_timeout() || error.is_connect() || error.is_body(),
            EngineError::Io(error) => matches!(
                error.kind(),
                std::io::ErrorKind::Interrupted
                    | std::io::ErrorKind::WouldBlock
                    | std::io::ErrorKind::TimedOut
            ),
            EngineError::Status { status, .. } => (500..600).contains(status) || *status == 429,
            _ => false,
        }
    }

    /// Machine readable error code for the UI layer.
    pub fn code(&self) -> &'static str {
        match self {
            EngineError::Http(_) => "network",
            EngineError::Io(_) => "io",
            EngineError::Url(_) => "url",
            EngineError::State(_) => "state",
            EngineError::Status { .. } => "status",
            EngineError::RangeUnsupported(_) => "range_unsupported",
            EngineError::SizeMismatch { .. } => "size_mismatch",
            EngineError::ChecksumMismatch { .. } => "checksum",
            EngineError::Destination { .. } => "destination",
            EngineError::Cancelled => "cancelled",
            EngineError::Unsupported(_) => "unsupported",
            EngineError::Worker(_) => "worker",
            EngineError::Torrent(_) => "torrent",
        }
    }
}
