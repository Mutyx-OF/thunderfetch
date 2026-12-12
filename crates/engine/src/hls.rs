//! HLS (HTTP Live Streaming) playlists.
//!
//! Most streaming sites serve video only as HLS: a text playlist of short
//! media segments. There is no single file to fetch with byte ranges, so the
//! engine reads the playlist, picks the variant that matches the requested
//! quality, downloads every segment and writes them back to back into one
//! file.
//!
//! Supported:
//! - master playlists (`#EXT-X-STREAM-INF`) and media playlists;
//! - fMP4 streams with an `#EXT-X-MAP` initialisation segment;
//! - MPEG-TS streams.
//!
//! Encrypted playlists (`#EXT-X-KEY` with AES-128 or SAMPLE-AES) are rejected
//! with a clear message instead of producing a broken file.

use reqwest::header::HeaderMap;
use url::Url;

use crate::error::{EngineError, Result};
use crate::network::HttpClient;

/// Largest playlist we accept, 4 MiB.
const MAX_PLAYLIST: usize = 4 * 1024 * 1024;

/// One entry of a master playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    /// Absolute media playlist URL.
    pub url: Url,
    /// Declared peak bandwidth in bits per second.
    pub bandwidth: u64,
    /// Frame height when the playlist declares a resolution.
    pub height: Option<u32>,
}

/// A downloadable media playlist.
#[derive(Debug, Clone)]
pub struct HlsPlan {
    /// Absolute segment URLs in playback order.
    pub segments: Vec<Url>,
    /// Optional initialisation segment for fMP4 streams.
    pub init: Option<Url>,
    /// File extension that matches the container.
    pub extension: &'static str,
    /// Rough size estimate in bytes, used until the real size is known.
    pub estimated_bytes: u64,
}

impl HlsPlan {
    /// Suggested filename for a direct `.m3u8` link.
    pub fn suggested_name(&self) -> String {
        let stem = self
            .segments
            .first()
            .and_then(|url| url.path_segments())
            .and_then(|mut parts| parts.next_back().map(|value| value.to_string()))
            .map(|value| value.split('.').next().unwrap_or("").to_string())
            .unwrap_or_default();
        let base = match stem.as_str() {
            "" | "index" | "master" | "playlist" | "manifest" | "media" => "video",
            other => other,
        };
        format!("{}.{}", base, self.extension)
    }
}

/// True when a URL looks like an HLS playlist.
pub fn is_hls_url(url: &Url) -> bool {
    url.path().to_ascii_lowercase().ends_with(".m3u8")
}

/// True when a media type is an HLS playlist.
pub fn is_playlist_type(content_type: &str) -> bool {
    let value = content_type.to_ascii_lowercase();
    value.contains("mpegurl") || value.contains("x-mpegurl") || value.contains("vnd.apple.mpegurl")
}

/// Resolve a playlist URL into a concrete [HlsPlan].
///
/// `quality` is `best`, `1080`, `720`, `480`, `360` or `audio`.
pub async fn resolve(
    client: &HttpClient,
    url: &Url,
    headers: &HeaderMap,
    quality: Option<&str>,
) -> Result<HlsPlan> {
    let mut current = url.clone();
    let mut text = fetch_playlist(client, &current, headers).await?;
    let mut bandwidth = 0u64;

    // A master playlist points at media playlists. Two levels are enough for
    // every known provider; a third would mean a malformed playlist.
    for _ in 0..2 {
        let variants = parse_master(&text, &current);
        if variants.is_empty() {
            break;
        }
        let picked = pick_variant(&variants, quality)
            .ok_or_else(|| EngineError::Unsupported("the playlist lists no usable variant".into()))?;
        bandwidth = picked.bandwidth;
        current = picked.url.clone();
        text = fetch_playlist(client, &current, headers).await?;
    }

    // The last fetch may still be a master playlist if the chain was longer.
    if !parse_master(&text, &current).is_empty() {
        return Err(EngineError::Unsupported(
            "the playlist points to another playlist more than twice".into(),
        ));
    }

    let media = parse_media(&text, &current)?;
    if let Some(method) = media.encrypted {
        return Err(EngineError::Unsupported(format!(
            "this stream is encrypted ({method}); Turbofetch cannot join encrypted segments"
        )));
    }
    if media.segments.is_empty() {
        return Err(EngineError::Unsupported(
            "the playlist lists no segments".into(),
        ));
    }

    let fmp4 = media.init.is_some()
        || media
            .segments
            .iter()
            .any(|segment| segment.path().to_ascii_lowercase().ends_with(".m4s"));
    let estimated_bytes = if bandwidth > 0 {
        (bandwidth as f64 * media.duration_secs / 8.0) as u64
    } else {
        0
    };

    Ok(HlsPlan {
        segments: media.segments,
        init: media.init,
        extension: if fmp4 { "mp4" } else { "ts" },
        estimated_bytes,
    })
}

async fn fetch_playlist(client: &HttpClient, url: &Url, headers: &HeaderMap) -> Result<String> {
    let text = client.get_text(url, headers, MAX_PLAYLIST).await?;
    if !text.trim_start().starts_with("#EXTM3U") {
        return Err(EngineError::Unsupported(
            "the link did not return an HLS playlist".into(),
        ));
    }
    Ok(text)
}

/// Parse the variants of a master playlist.
pub fn parse_master(text: &str, base: &Url) -> Vec<Variant> {
    let mut variants = Vec::new();
    let mut pending: Option<(u64, Option<u32>)> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(attributes) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let bandwidth = attribute(attributes, "BANDWIDTH")
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(0);
            let height = attribute(attributes, "RESOLUTION").and_then(|value| {
                value
                    .split_once(['x', 'X'])
                    .and_then(|(_, height)| height.trim().parse::<u32>().ok())
            });
            pending = Some((bandwidth, height));
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        if let Some((bandwidth, height)) = pending.take() {
            if let Ok(url) = base.join(line) {
                variants.push(Variant {
                    url,
                    bandwidth,
                    height,
                });
            }
        }
    }
    variants
}

/// Selected entry of a media playlist.
#[derive(Debug, Clone)]
pub struct Media {
    /// Segment URLs in order.
    pub segments: Vec<Url>,
    /// Optional `#EXT-X-MAP` initialisation segment.
    pub init: Option<Url>,
    /// Encryption method when the playlist is encrypted.
    pub encrypted: Option<String>,
    /// Sum of `#EXTINF` durations.
    pub duration_secs: f64,
}

/// Parse a media playlist.
pub fn parse_media(text: &str, base: &Url) -> Result<Media> {
    let mut segments = Vec::new();
    let mut init = None;
    let mut encrypted = None;
    let mut duration = 0.0f64;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let method = attribute(rest, "METHOD").unwrap_or_else(|| "NONE".into());
            if !method.eq_ignore_ascii_case("NONE") {
                encrypted = Some(method);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            if let Some(uri) = attribute(rest, "URI") {
                if let Ok(url) = base.join(uri.trim()) {
                    init = Some(url);
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            duration += rest
                .split(',')
                .next()
                .and_then(|value| value.trim().parse::<f64>().ok())
                .unwrap_or(0.0);
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        match base.join(line) {
            Ok(url) => segments.push(url),
            Err(_) => {
                return Err(EngineError::Unsupported(format!(
                    "the playlist has a bad segment link: {line}"
                )))
            }
        }
    }

    Ok(Media {
        segments,
        init,
        encrypted,
        duration_secs: duration,
    })
}

/// Pick the variant that best matches `quality`.
pub fn pick_variant(variants: &[Variant], quality: Option<&str>) -> Option<Variant> {
    if variants.is_empty() {
        return None;
    }
    let requested = quality.unwrap_or("best");
    if let Some(target) = height_target(requested) {
        let mut matching: Vec<&Variant> = variants
            .iter()
            .filter(|variant| variant.height.unwrap_or(0) <= target)
            .collect();
        matching.sort_by_key(|variant| (variant.height.unwrap_or(0), variant.bandwidth));
        if let Some(best) = matching.last() {
            return Some((*best).clone());
        }
        // Nothing that small: take the lightest stream instead of failing.
        let mut ordered: Vec<&Variant> = variants.iter().collect();
        ordered.sort_by_key(|variant| (variant.height.unwrap_or(0), variant.bandwidth));
        return ordered.first().map(|variant| (*variant).clone());
    }
    if requested == "audio" {
        let mut audio: Vec<&Variant> = variants
            .iter()
            .filter(|variant| variant.height.is_none())
            .collect();
        if audio.is_empty() {
            audio = variants.iter().collect();
        }
        audio.sort_by_key(|variant| variant.bandwidth);
        return audio.first().map(|variant| (*variant).clone());
    }
    let mut ordered: Vec<&Variant> = variants.iter().collect();
    ordered.sort_by_key(|variant| (variant.height.unwrap_or(0), variant.bandwidth));
    ordered.last().map(|variant| (*variant).clone())
}

fn height_target(quality: &str) -> Option<u32> {
    match quality {
        "1080" => Some(1080),
        "720" => Some(720),
        "480" => Some(480),
        "360" => Some(360),
        _ => None,
    }
}

/// Read one attribute from an HLS tag body such as `BANDWIDTH=1,CODECS="a,b"`.
fn attribute(body: &str, name: &str) -> Option<String> {
    let mut depth = 0usize;
    let mut start = 0usize;
    let bytes = body.as_bytes();
    let mut parts: Vec<&str> = Vec::new();
    for (index, byte) in bytes.iter().enumerate() {
        match byte {
            b'"' => {
                if depth == 0 {
                    depth = 1;
                } else {
                    depth = 0;
                }
            }
            b',' if depth == 0 => {
                parts.push(&body[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&body[start..]);

    for part in parts {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case(name) {
            return Some(value.trim().trim_matches('"').to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://cdn.example.com/movie/master.m3u8").expect("url")
    }

    #[test]
    fn parses_master_variants() {
        let body = "#EXTM3U\n\
            #EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,CODECS=\"avc1,mp4a\"\n\
            360/index.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\n\
            1080/index.m3u8\n";
        let variants = parse_master(body, &base());
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[1].height, Some(1080));
        assert_eq!(variants[1].bandwidth, 5_000_000);
        assert!(variants[0].url.as_str().ends_with("360/index.m3u8"));
    }

    #[test]
    fn picks_variant_by_quality() {
        let body = "#EXTM3U\n\
            #EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360\n360.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=1280x720\n720.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\n1080.m3u8\n";
        let variants = parse_master(body, &base());
        assert_eq!(
            pick_variant(&variants, Some("720"))
                .map(|variant| variant.height),
            Some(Some(720))
        );
        assert_eq!(
            pick_variant(&variants, Some("480"))
                .map(|variant| variant.height),
            Some(Some(360))
        );
        assert_eq!(
            pick_variant(&variants, Some("best"))
                .map(|variant| variant.bandwidth),
            Some(5_000_000)
        );
        assert_eq!(
            pick_variant(&variants, Some("360"))
                .map(|variant| variant.bandwidth),
            Some(800_000)
        );
    }

    #[test]
    fn parses_media_playlist_with_init_segment() {
        let body = "#EXTM3U\n\
            #EXT-X-MAP:URI=\"init.mp4\"\n\
            #EXTINF:6.0,\n\
            seg-1.m4s\n\
            #EXTINF:6.0,\n\
            seg-2.m4s\n\
            #EXT-X-ENDLIST\n";
        let media = parse_media(body, &base()).expect("media");
        assert_eq!(media.segments.len(), 2);
        assert!(media.init.is_some());
        assert!(media.encrypted.is_none());
        assert!((media.duration_secs - 12.0).abs() < 0.001);
        assert!(media.segments[0].as_str().ends_with("seg-1.m4s"));
    }

    #[test]
    fn detects_encryption() {
        let body = "#EXTM3U\n\
            #EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n\
            #EXTINF:6.0,\n\
            seg-1.ts\n";
        let media = parse_media(body, &base()).expect("media");
        assert_eq!(media.encrypted.as_deref(), Some("AES-128"));
    }

    #[test]
    fn recognises_playlist_urls_and_types() {
        let url = Url::parse("https://cdn.example.com/a/index.m3u8?token=1").expect("url");
        assert!(is_hls_url(&url));
        let file = Url::parse("https://cdn.example.com/a/index.mp4").expect("url");
        assert!(!is_hls_url(&file));
        assert!(is_playlist_type("application/vnd.apple.mpegurl"));
        assert!(is_playlist_type("application/x-mpegURL"));
        assert!(!is_playlist_type("text/html"));
    }

    #[test]
    fn suggests_playable_names() {
        let plan = HlsPlan {
            segments: vec![Url::parse("https://cdn.example.com/a/seg-1.m4s").expect("url")],
            init: None,
            extension: "mp4",
            estimated_bytes: 0,
        };
        assert_eq!(plan.suggested_name(), "seg-1.mp4");
    }
}
