//! Local capture channel for the browser extension.
//!
//! The native messaging host forwards captured downloads over a Unix domain
//! socket (macOS) or a named pipe (Windows). The desktop app listens here and
//! hands each request to the engine with cookies, referer and user agent kept
//! intact, which is what makes authenticated downloads work in one click.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::{EngineError, Result};

/// Largest accepted frame, 1 MiB.
const MAX_FRAME: usize = 1024 * 1024;

/// A download captured from a browser.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureRequest {
    /// Absolute download URL.
    pub url: String,
    /// Filename suggested by the browser.
    #[serde(default)]
    pub filename: Option<String>,
    /// Page that triggered the download.
    #[serde(default)]
    pub referrer: Option<String>,
    /// Browser user agent.
    #[serde(default)]
    pub user_agent: Option<String>,
    /// Cookie header value for the target domain.
    #[serde(default)]
    pub cookies: Option<String>,
    /// Any additional headers.
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    /// Media quality requested from the popup.
    #[serde(default)]
    pub quality: Option<String>,
    /// Health check from the extension popup; no download is started.
    #[serde(default)]
    pub ping: bool,
}

impl CaptureRequest {
    /// Headers to attach to the engine request.
    pub fn request_headers(&self) -> Vec<(String, String)> {
        let mut headers = self.headers.clone();
        if let Some(referrer) = &self.referrer {
            headers.push(("referer".to_string(), referrer.clone()));
        }
        if let Some(agent) = &self.user_agent {
            headers.push(("user-agent".to_string(), agent.clone()));
        }
        if let Some(cookies) = &self.cookies {
            headers.push(("cookie".to_string(), cookies.clone()));
        }
        headers
    }
}

/// Default IPC address for the current platform.
pub fn socket_path() -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(r"\\.\pipe\turbofetch-engine")
    }
    #[cfg(unix)]
    {
        let base = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        base.join("Library/Application Support/Turbofetch/engine.sock")
            .parent()
            .map(|parent| parent.join("engine.sock"))
            .unwrap_or_else(|| PathBuf::from("/tmp/turbofetch-engine.sock"))
    }
}

/// Listen for captured downloads until the task is cancelled.
///
/// The handler runs before the acknowledgement is written, so the browser
/// keeps its own download when the engine rejects the request.
pub async fn serve<F, Fut>(path: PathBuf, handler: F) -> Result<()>
where
    F: Fn(CaptureRequest) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<()>> + Send + 'static,
{
    #[cfg(unix)]
    {
        let parent = path.parent().map(|parent| parent.to_path_buf());
        if let Some(parent) = parent {
            tokio::fs::create_dir_all(&parent).await?;
        }
        let _ = tokio::fs::remove_file(&path).await;
        let listener = tokio::net::UnixListener::bind(&path)?;
        tracing::info!(path = %path.display(), "capture socket listening");
        let handler = Arc::new(handler);
        loop {
            let (stream, _addr) = listener.accept().await?;
            let handler = Arc::clone(&handler);
            tokio::spawn(async move {
                if let Err(error) = handle_connection(stream, handler).await {
                    tracing::warn!(%error, "capture connection failed");
                }
            });
        }
    }
    #[cfg(windows)]
    {
        use tokio::net::windows::named_pipe::ServerOptions;
        let name = path.to_string_lossy().into_owned();
        tracing::info!(pipe = %name, "capture pipe listening");
        let handler = Arc::new(handler);
        let mut first = true;
        loop {
            let server = ServerOptions::new()
                .first_pipe_instance(first)
                .create(&name)?;
            first = false;
            server.connect().await?;
            let handler = Arc::clone(&handler);
            tokio::spawn(async move {
                if let Err(error) = handle_connection(server, handler).await {
                    tracing::warn!(%error, "capture connection failed");
                }
            });
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, handler);
        Err(EngineError::Unsupported(
            "capture channel is not implemented on this platform".into(),
        ))
    }
}

async fn handle_connection<S, F, Fut>(mut stream: S, handler: Arc<F>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: Fn(CaptureRequest) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<()>> + Send + 'static,
{
    let mut length = [0u8; 4];
    stream.read_exact(&mut length).await?;
    let length = u32::from_le_bytes(length) as usize;
    if length == 0 || length > MAX_FRAME {
        return Err(EngineError::State(format!("invalid capture frame: {length} bytes")));
    }
    let mut payload = vec![0u8; length];
    stream.read_exact(&mut payload).await?;
    let request: CaptureRequest = serde_json::from_slice(&payload)
        .map_err(|error| EngineError::State(format!("capture json: {error}")))?;
    let ack = match handler(request).await {
        Ok(()) => serde_json::json!({ "accepted": true }),
        Err(error) => {
            tracing::warn!(%error, "captured download rejected");
            serde_json::json!({ "accepted": false, "error": error.to_string() })
        }
    };
    let ack = serde_json::to_vec(&ack)
        .map_err(|error| EngineError::State(error.to_string()))?;
    stream
        .write_all(&(ack.len() as u32).to_le_bytes())
        .await?;
    stream.write_all(&ack).await?;
    stream.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_headers_preserve_credentials() {
        let request = CaptureRequest {
            url: "https://example.com/a.iso".into(),
            filename: None,
            referrer: Some("https://example.com".into()),
            user_agent: Some("UA".into()),
            cookies: Some("session=abc".into()),
            headers: vec![("accept".into(), "*/*".into())],
            quality: None,
            ping: false,
        };
        let headers = request.request_headers();
        assert!(headers.iter().any(|(name, value)| name == "cookie" && value == "session=abc"));
        assert!(headers.iter().any(|(name, _)| name == "referer"));
        assert!(headers.iter().any(|(name, _)| name == "user-agent"));
    }
}
