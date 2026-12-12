//! Media page resolution.
//!
//! YouTube does not serve a single downloadable file: the page is HTML and the
//! media lives behind signed, segmented URLs. Turbofetch asks `yt-dlp` for one
//! progressive stream URL, then downloads that URL with the normal engine, so
//! progress, resume and telemetry still work.
//!
//! `yt-dlp` is looked up in this order:
//! 1. `TURBOFETCH_YTDLP` environment variable
//! 2. `~/Library/Application Support/Turbofetch/bin/yt-dlp` (bundled location)
//! 3. common install paths (`/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`)
//! 4. `PATH`

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::process::Command;
use url::Url;

use crate::error::{EngineError, Result};

/// A direct media URL resolved from a page.
#[derive(Debug, Clone)]
pub struct ResolvedMedia {
    /// Direct stream URL.
    pub url: Url,
    /// Suggested filename with a real extension.
    pub filename: String,
    /// Headers required by the CDN (user agent, referer, cookies).
    pub headers: Vec<(String, String)>,
    /// Audio stream to join with `url`, when the quality needs both.
    pub audio: Option<MediaPart>,
}

#[derive(Debug, Deserialize)]
struct YtInfo {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    ext: Option<String>,
    #[serde(default)]
    http_headers: Option<HashMap<String, String>>,
    /// Present when two streams were requested (video plus audio).
    #[serde(default)]
    requested_formats: Option<Vec<YtFormat>>,
}

#[derive(Debug, Deserialize)]
struct YtFormat {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    ext: Option<String>,
    #[serde(default)]
    vcodec: Option<String>,
    #[serde(default)]
    acodec: Option<String>,
    #[serde(default)]
    http_headers: Option<HashMap<String, String>>,
}

/// A second stream that must be joined with the first one.
#[derive(Debug, Clone)]
pub struct MediaPart {
    /// Direct stream URL.
    pub url: Url,
    /// Headers the CDN needs for this stream.
    pub headers: Vec<(String, String)>,
}

/// True when the URL is a page that needs extraction, not a file.
pub fn is_media_page(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    host == "youtu.be"
        || host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtube-nocookie.com"
        || host.ends_with(".youtube-nocookie.com")
}

/// Resolve a media page into a direct URL.
///
/// `cookies` is the browser Cookie header for the page. YouTube uses it to
/// prove the session is not a bot, so videos that need a sign-in still work.
pub async fn resolve(url: &Url, cookies: Option<&str>, quality: Option<&str>) -> Result<ResolvedMedia> {
    let binary = find_ytdlp().ok_or_else(|| {
        EngineError::Unsupported(
            "YouTube links need yt-dlp. Install it with: \
             curl -L -o \"$HOME/Library/Application Support/Turbofetch/bin/yt-dlp\" \
             https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_macos && \
             chmod +x \"$HOME/Library/Application Support/Turbofetch/bin/yt-dlp\""
                .into(),
        )
    })?;

    let cookie_domain = url.host_str().map(|host| host.to_ascii_lowercase());
    let cookie_file = cookies
        .filter(|value| !value.trim().is_empty())
        .and_then(|value| write_cookie_file(value, cookie_domain.as_deref()));
    let selector = format_selector(quality);

    let mut command = Command::new(&binary);
    if let Some(path) = &cookie_file {
        command.arg("--cookies").arg(path);
    }
    command.args([
        "--no-playlist",
        "--no-warnings",
        "--no-progress",
        "--no-call-home",
        "-j",
        "-f",
    ]);
    command.arg(&selector);
    // YouTube needs a JavaScript runtime to solve its player challenge. Deno
    // is the runtime yt-dlp enables by default, so point it at ours.
    if let Some(deno) = find_deno(&binary) {
        command
            .arg("--js-runtimes")
            .arg(format!("deno:{}", deno.display()));
    }
    command
        .arg(url.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let result = tokio::time::timeout(Duration::from_secs(120), command.output()).await;
    if let Some(path) = &cookie_file {
        let _ = tokio::fs::remove_file(path).await;
    }
    let output = result.map_err(|_| EngineError::Unsupported("yt-dlp timed out".into()))??;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("Sign in to confirm") || stderr.contains("not a bot") {
            return Err(EngineError::Unsupported(
                "YouTube asked for a sign-in check. Sign in to YouTube in Brave, then try the link again."
                    .into(),
            ));
        }
        if stderr.contains("Unsupported URL") {
            return Err(EngineError::Unsupported(
                "yt-dlp does not know this site. Its player hides the video behind its own \
                 private service, so there is no file link to download."
                    .into(),
            ));
        }
        let reason = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("yt-dlp failed");
        return Err(EngineError::Unsupported(format!("yt-dlp: {reason}")));
    }

    let info: YtInfo = serde_json::from_slice(&output.stdout)
        .map_err(|error| EngineError::Unsupported(format!("yt-dlp output: {error}")))?;
    let YtInfo {
        url: single_url,
        title,
        ext: single_ext,
        http_headers,
        requested_formats,
    } = info;

    // Two formats mean yt-dlp split video and audio: join them later.
    let formats = requested_formats.unwrap_or_default();
    let video = formats.iter().find(|format| {
        format.url.is_some()
            && format
                .vcodec
                .as_deref()
                .map(|codec| codec != "none")
                .unwrap_or(false)
    });
    let audio = formats.iter().find(|format| {
        format.url.is_some()
            && format.vcodec.as_deref() == Some("none")
            && format
                .acodec
                .as_deref()
                .map(|codec| codec != "none")
                .unwrap_or(false)
    });

    let (direct, video_headers, audio_part) = match (video, audio) {
        (Some(video), Some(audio)) => {
            let video_url = Url::parse(video.url.as_deref().unwrap_or_default())?;
            let audio_url = Url::parse(audio.url.as_deref().unwrap_or_default())?;
            (
                video_url,
                header_pairs(&video.http_headers),
                Some(MediaPart {
                    url: audio_url,
                    headers: header_pairs(&audio.http_headers),
                }),
            )
        }
        _ => {
            let raw = single_url.ok_or_else(|| {
                EngineError::Unsupported("yt-dlp returned no playable stream".into())
            })?;
            (Url::parse(&raw)?, header_pairs(&http_headers), None)
        }
    };

    let extension = if audio_part.is_some() {
        "mp4".to_string()
    } else {
        single_ext
            .filter(|value| is_usable_extension(value))
            // yt-dlp says `unknown_video` when it has no container to report.
            // The real suffix is usually right there in the resolved URL.
            .or_else(|| extension_from_url(&direct))
            .unwrap_or_else(|| "mp4".to_string())
    };
    let title = title
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "video".to_string());
    let extension = if quality == Some("audio") && extension == "mp4" {
        "m4a".to_string()
    } else {
        extension
    };

    Ok(ResolvedMedia {
        url: direct,
        filename: format!("{}.{}", sanitize_title(&title), extension),
        headers: video_headers,
        audio: audio_part,
    })
}

/// Header map from yt-dlp's JSON into plain pairs.
fn header_pairs(headers: &Option<HashMap<String, String>>) -> Vec<(String, String)> {
    headers
        .as_ref()
        .map(|map| map.iter().map(|(name, value)| (name.clone(), value.clone())).collect())
        .unwrap_or_default()
}

/// Pick a single progressive stream so one engine job produces one file.
///
/// Progressive streams carry video and audio together, which is why YouTube
/// tops out at 720p here. Merging separate streams needs ffmpeg and would turn
/// one download into two transfers.
fn format_selector(quality: Option<&str>) -> String {
    match quality.unwrap_or("best") {
        "audio" => "ba[ext=m4a]/ba/b".to_string(),
        "1080" => merged_selector(Some(1080)),
        "720" => merged_selector(Some(720)),
        "480" => merged_selector(Some(480)),
        "360" => merged_selector(Some(360)),
        _ => merged_selector(None),
    }
}

/// Ask for a video stream plus an audio stream, then fall back to one
/// progressive file.
///
/// YouTube only serves up to 720p as one progressive file, and often only
/// 360p. Higher quality exists only as separate video and audio streams, so
/// they must be joined afterwards. H.264 is preferred because it plays in
/// QuickTime without extra codecs.
fn merged_selector(height: Option<u32>) -> String {
    let cap = height
        .map(|value| format!("[height<={value}]"))
        .unwrap_or_default();
    format!(
        "bv*{cap}[vcodec^=avc1][ext=mp4]+ba[ext=m4a]/\
         bv*{cap}[ext=mp4]+ba[ext=m4a]/\
         b{cap}[ext=mp4]/b{cap}/b"
    )
}

/// Write the browser cookies in the Netscape format yt-dlp expects.
///
/// `domain` is the site the cookies came from. yt-dlp only sends a cookie to
/// the domain written here, so a non-YouTube site must not get `.youtube.com`.
fn write_cookie_file(cookies: &str, domain: Option<&str>) -> Option<PathBuf> {
    let pairs: Vec<(&str, &str)> = cookies
        .split(';')
        .filter_map(|part| {
            let (name, value) = part.trim().split_once('=')?;
            let name = name.trim();
            if name.is_empty() {
                None
            } else {
                Some((name, value))
            }
        })
        .collect();
    if pairs.is_empty() {
        return None;
    }

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "turbofetch-cookies-{}-{nanos}.txt",
        std::process::id()
    ));

    let site = domain
        .filter(|value| !value.is_empty())
        .unwrap_or("youtube.com")
        .to_string();
    let mut body = String::from("# Netscape HTTP Cookie File\n");
    for (name, value) in pairs {
        let value = value.replace(['\t', '\n', '\r'], "");
        body.push_str(&format!(
            ".{site}\tTRUE\t/\tTRUE\t2147483647\t{name}\t{value}\n"
        ));
    }
    std::fs::write(&path, body).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Some(path)
}

/// True for a plain container name such as `mp4` or `dmg`.
fn is_usable_extension(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && value != "unknown_video"
        && (2..=6).contains(&value.len())
        && value.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Suffix of the last path segment of a URL, when it looks like one.
fn extension_from_url(url: &Url) -> Option<String> {
    let name = url.path_segments()?.next_back()?;
    let (_, extension) = name.rsplit_once('.')?;
    if is_usable_extension(extension) {
        Some(extension.to_ascii_lowercase())
    } else {
        None
    }
}

fn sanitize_title(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    let limited: String = trimmed.chars().take(120).collect();
    if limited.is_empty() {
        "video".to_string()
    } else {
        limited
    }
}

fn find_deno(ytdlp: &std::path::Path) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("TURBOFETCH_DENO") {
        let candidate = PathBuf::from(path);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(parent) = ytdlp.parent() {
        let candidate = parent.join("deno");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut candidates = vec![
        PathBuf::from("/opt/homebrew/bin/deno"),
        PathBuf::from("/usr/local/bin/deno"),
    ];
    if let Some(home) = &home {
        candidates.push(home.join(".deno/bin/deno"));
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&paths) {
            let candidate = directory.join("deno");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn find_ytdlp() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("TURBOFETCH_YTDLP") {
        let candidate = PathBuf::from(path);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut candidates = vec![
        PathBuf::from("/opt/homebrew/bin/yt-dlp"),
        PathBuf::from("/usr/local/bin/yt-dlp"),
    ];
    if let Some(home) = &home {
        candidates.push(home.join("Library/Application Support/Turbofetch/bin/yt-dlp"));
        candidates.push(home.join(".local/bin/yt-dlp"));
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    if let Some(paths) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&paths) {
            let candidate = directory.join("yt-dlp");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_youtube_pages() {
        for value in [
            "https://www.youtube.com/watch?v=jNQXAC9IVRw",
            "https://youtu.be/jNQXAC9IVRw",
            "https://music.youtube.com/watch?v=abc",
        ] {
            let url = Url::parse(value).expect("url");
            assert!(is_media_page(&url), "{value}");
        }
        let file = Url::parse("https://example.com/video.mp4").expect("url");
        assert!(!is_media_page(&file));
    }

    #[test]
    fn extension_falls_back_to_the_url() {
        assert!(is_usable_extension("dmg"));
        assert!(!is_usable_extension("unknown_video"));
        let url = Url::parse("https://cdn.example.com/vlc-3.0.24.dmg?x=1").expect("url");
        assert_eq!(extension_from_url(&url).as_deref(), Some("dmg"));
        let bare = Url::parse("https://cdn.example.com/stream/abc").expect("url");
        assert_eq!(extension_from_url(&bare), None);
    }

    #[test]
    fn titles_are_safe_filenames() {
        assert_eq!(sanitize_title("a/b:c*d"), "a_b_c_d");
        assert_eq!(sanitize_title("   "), "video");
    }
}
