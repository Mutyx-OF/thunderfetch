//! Native messaging host for Turbofetch.
//!
//! The browser launches this binary and speaks the standard native messaging
//! framing on stdin/stdout: a 4-byte little-endian length followed by a UTF-8
//! JSON body. Each captured download is forwarded to the running desktop app
//! over a Unix domain socket (macOS) or named pipe (Windows), and the browser
//! gets an acknowledgement so it can cancel its own download.

use std::io::{self, Read, Write};
use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Largest message accepted from the browser (Chrome limits are 1 MiB / 4 GiB).
const MAX_FRAME: usize = 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Incoming {
    url: String,
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    referrer: Option<String>,
    #[serde(default)]
    user_agent: Option<String>,
    #[serde(default)]
    cookies: Option<String>,
    #[serde(default)]
    headers: Vec<(String, String)>,
    #[serde(default)]
    quality: Option<String>,
    #[serde(default)]
    ping: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Outgoing {
    url: String,
    filename: Option<String>,
    referrer: Option<String>,
    user_agent: Option<String>,
    cookies: Option<String>,
    headers: Vec<(String, String)>,
    quality: Option<String>,
    ping: bool,
}

impl From<Incoming> for Outgoing {
    fn from(value: Incoming) -> Self {
        Self {
            url: value.url,
            filename: value.filename,
            referrer: value.referrer,
            user_agent: value.user_agent,
            cookies: value.cookies,
            headers: value.headers,
            quality: value.quality,
            ping: value.ping,
        }
    }
}

fn main() -> Result<()> {
    // Never write anything to stdout except framed responses: the browser
    // parses it strictly. Diagnostics go to stderr, which Chrome logs.
    log_line("host started");
    let message = read_message()?;
    let incoming: Incoming =
        serde_json::from_slice(&message).context("invalid capture message")?;

    if !incoming.ping && (incoming.url.is_empty() || !incoming.url.starts_with("http")) {
        bail!("refusing non-http url");
    }

    match forward(&Outgoing::from(incoming)) {
        Ok(()) => {
            log_line("capture accepted");
            write_message(&json!({ "accepted": true }))?;
            Ok(())
        }
        Err(error) => {
            log_line(&format!("capture failed: {error:#}"));
            eprintln!("turbofetch-native-host: {error:#}");
            write_message(&json!({ "accepted": false, "error": format!("{error:#}") }))?;
            // Exit success: the browser can fall back to its own downloader.
            Ok(())
        }
    }
}

/// Append one diagnostic line next to the engine data. Best effort only.
fn log_line(message: &str) {
    use std::fs::OpenOptions;
    let Some(home) = std::env::var_os("HOME") else { return };
    let path = PathBuf::from(home).join("Library/Application Support/Turbofetch/native-host.log");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{} {}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0), message);
    }
}

fn read_message() -> Result<Vec<u8>> {
    let mut stdin = io::stdin().lock();
    let mut length = [0u8; 4];
    stdin.read_exact(&mut length).context("read frame length")?;
    let length = u32::from_le_bytes(length) as usize;
    if length == 0 || length > MAX_FRAME {
        bail!("frame length {length} is out of range");
    }
    let mut payload = vec![0u8; length];
    stdin.read_exact(&mut payload).context("read frame body")?;
    Ok(payload)
}

fn write_message(value: &serde_json::Value) -> Result<()> {
    let body = serde_json::to_vec(value)?;
    let mut stdout = io::stdout().lock();
    stdout.write_all(&(body.len() as u32).to_le_bytes())?;
    stdout.write_all(&body)?;
    stdout.flush()?;
    Ok(())
}

#[cfg(unix)]
fn forward(payload: &Outgoing) -> Result<()> {
    use std::os::unix::net::UnixStream;
    let path = socket_path();
    let mut stream = UnixStream::connect(&path).with_context(|| {
        format!(
            "Turbofetch is not running (socket {})",
            path.display()
        )
    })?;
    let body = serde_json::to_vec(payload)?;
    stream.write_all(&(body.len() as u32).to_le_bytes())?;
    stream.write_all(&body)?;
    stream.flush()?;

    // Read the acknowledgement so the app has accepted the job before the
    // browser cancels its own transfer.
    let mut length = [0u8; 4];
    stream.read_exact(&mut length)?;
    let mut ack = vec![0u8; u32::from_le_bytes(length) as usize];
    stream.read_exact(&mut ack)?;
    let value: serde_json::Value = serde_json::from_slice(&ack)?;
    if value.get("accepted").and_then(|v| v.as_bool()) == Some(true) {
        Ok(())
    } else {
        let reason = value
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("engine rejected the capture");
        Err(anyhow!(reason.to_string()))
    }
}

#[cfg(windows)]
fn forward(payload: &Outgoing) -> Result<()> {
    let path = socket_path();
    let mut stream = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .with_context(|| format!("Turbofetch is not running (pipe {})", path.display()))?;
    let body = serde_json::to_vec(payload)?;
    stream.write_all(&(body.len() as u32).to_le_bytes())?;
    stream.write_all(&body)?;
    stream.flush()?;

    let mut length = [0u8; 4];
    stream.read_exact(&mut length)?;
    let mut ack = vec![0u8; u32::from_le_bytes(length) as usize];
    stream.read_exact(&mut ack)?;
    let value: serde_json::Value = serde_json::from_slice(&ack)?;
    if value.get("accepted").and_then(|v| v.as_bool()) == Some(true) {
        Ok(())
    } else {
        let reason = value
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("engine rejected the capture");
        Err(anyhow!(reason.to_string()))
    }
}

#[cfg(unix)]
fn socket_path() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("Library/Application Support/Turbofetch/engine.sock")
}

#[cfg(windows)]
fn socket_path() -> PathBuf {
    PathBuf::from(r"\\.\pipe\turbofetch-engine")
}
