//! HTTP transport: probe, ranged fetch, DNS striping and congestion control.
//!
//! TLS uses rustls with the aws-lc-rs provider, which reaches AES-NI and AVX2
//! on Intel/AMD and the ARMv8 crypto extensions on Apple Silicon (SHA-256 and
//! AES run roughly an order of magnitude faster than a portable implementation).
//!
//! HTTP/3 is behind the `http3` feature because reqwest still requires the
//! `reqwest_unstable` cfg at build time. Without it the same client negotiates
//! HTTP/2 or HTTP/1.1 automatically, so the engine never fails to start.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use hickory_resolver::TokioAsyncResolver;
use reqwest::header::{
    HeaderMap, ACCEPT_ENCODING, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE,
    RANGE,
};
use reqwest::{Client, ClientBuilder, Response, StatusCode, Version};
use serde::Serialize;
use url::Url;

use crate::error::{EngineError, Result};
use crate::scheduler::Range;

/// Negotiated HTTP version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    /// HTTP/1.1 fallback.
    Http1,
    /// HTTP/2 multiplexing.
    Http2,
    /// HTTP/3 over QUIC.
    Http3,
}

impl Protocol {
    /// Short UI label.
    pub fn label(self) -> &'static str {
        match self {
            Protocol::Http1 => "HTTP/1.1",
            Protocol::Http2 => "HTTP/2",
            Protocol::Http3 => "HTTP/3 QUIC",
        }
    }
}

/// Transport tuning.
#[derive(Debug, Clone)]
pub struct NetworkConfig {
    /// TCP/TLS connect timeout.
    pub connect_timeout: Duration,
    /// Idle socket timeout.
    pub read_timeout: Duration,
    /// Warm connections kept per host.
    pub pool_idle_per_host: usize,
    /// User agent for all requests.
    pub user_agent: String,
    /// Resolve all CDN edge IPs and stripe connections across them.
    pub stripe_dns: bool,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            read_timeout: Duration::from_secs(30),
            pool_idle_per_host: 32,
            user_agent: concat!("Turbofetch/", env!("CARGO_PKG_VERSION")).to_string(),
            stripe_dns: true,
        }
    }
}

/// Install the aws-lc-rs crypto provider once per process.
///
/// Must run before any TLS client is built. Calling it twice is harmless.
pub fn install_crypto_provider() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if rustls::crypto::aws_lc_rs::default_provider()
            .install_default()
            .is_err()
        {
            tracing::debug!("rustls crypto provider was already installed");
        }
    });
}

/// Result of a capability probe.
#[derive(Debug, Clone)]
pub struct Probe {
    /// URL after redirects.
    pub final_url: Url,
    /// Total size, when the server reports one.
    pub total: Option<u64>,
    /// True when ranged requests are honoured.
    pub ranges: bool,
    /// Negotiated protocol.
    pub protocol: Protocol,
    /// Strong validator.
    pub etag: Option<String>,
    /// Weak validator.
    pub last_modified: Option<String>,
    /// Filename from `Content-Disposition`, when present.
    pub filename: Option<String>,
    /// Response media type, used to reject HTML pages.
    pub content_type: Option<String>,
}

/// Thin HTTP client with per-host DNS striping.
#[derive(Clone)]
pub struct HttpClient {
    client: Client,
    /// Built on first use so construction never needs a Tokio reactor.
    resolver: OnceLock<Option<Arc<TokioAsyncResolver>>>,
    config: NetworkConfig,
}

impl HttpClient {
    /// Build the shared client and resolver.
    pub fn new(config: NetworkConfig) -> Result<Self> {
        install_crypto_provider();
        let client = base_builder(&config).build()?;
        Ok(Self {
            client,
            resolver: OnceLock::new(),
            config,
        })
    }

    /// Transport configuration.
    pub fn config(&self) -> &NetworkConfig {
        &self.config
    }

    /// Client used for a URL. When DNS striping is on, every A/AAAA record is
    /// registered with the connection pool so parallel ranges land on different
    /// CDN edges.
    pub async fn client_for(&self, url: &Url) -> Result<Client> {
        if !self.config.stripe_dns {
            return Ok(self.client.clone());
        }
        let Some(host) = url.host_str() else {
            return Ok(self.client.clone());
        };
        let addrs = match self.resolve_all(url).await {
            Ok(addrs) if !addrs.is_empty() => addrs,
            Ok(_) => return Ok(self.client.clone()),
            Err(error) => {
                tracing::debug!(%error, "DNS striping skipped");
                return Ok(self.client.clone());
            }
        };
        if addrs.len() < 2 {
            return Ok(self.client.clone());
        }
        match base_builder(&self.config)
            .resolve_to_addrs(host, addrs.as_slice())
            .build()
        {
            Ok(client) => Ok(client),
            Err(error) => {
                tracing::warn!(%error, "striped client build failed; using shared client");
                Ok(self.client.clone())
            }
        }
    }

    /// Resolve every address for the URL host.
    pub async fn resolve_all(&self, url: &Url) -> Result<Vec<SocketAddr>> {
        let Some(host) = url.host_str() else {
            return Ok(Vec::new());
        };
        let Some(resolver) = self.resolver() else {
            return Ok(Vec::new());
        };
        let port = url.port_or_known_default().unwrap_or(443);
        let lookup = resolver
            .lookup_ip(host)
            .await
            .map_err(|error| EngineError::Unsupported(format!("dns: {error}")))?;
        let addrs: Vec<SocketAddr> = lookup
            .iter()
            .filter(|ip| !is_loopback(*ip))
            .map(|ip| SocketAddr::new(ip, port))
            .take(8)
            .collect();
        Ok(addrs)
    }

    /// Lazily construct the hickory resolver inside the async runtime.
    fn resolver(&self) -> Option<&Arc<TokioAsyncResolver>> {
        self.resolver
            .get_or_init(|| match TokioAsyncResolver::tokio_from_system_conf() {
                Ok(resolver) => Some(Arc::new(resolver)),
                Err(error) => {
                    tracing::warn!(%error, "system resolver unavailable; using the OS fallback");
                    None
                }
            })
            .as_ref()
    }

    /// Discover size, range support and validators.
    pub async fn probe(&self, url: &Url, headers: &HeaderMap) -> Result<Probe> {
        let client = self.client_for(url).await?;

        // HEAD is cheapest, but plenty of CDNs answer 405/403. Fall back to a
        // one-byte ranged GET, which also proves range support.
        let mut response = client.head(url.as_str()).headers(headers.clone()).send().await;
        // Some mirrors answer HEAD with a small HTML page but serve the real
        // file on GET (get.videolan.org does this). Treat HTML from HEAD as a
        // miss and re-probe with a ranged GET.
        if let Ok(resp) = &response {
            let html = resp
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .map(|value| value.to_ascii_lowercase().starts_with("text/html"))
                .unwrap_or(false);
            if html {
                response = Ok(client
                    .get(url.as_str())
                    .headers(headers.clone())
                    .header(RANGE, "bytes=0-0")
                    .header(ACCEPT_ENCODING, "identity")
                    .send()
                    .await?);
            }
        }
        if !matches!(&response, Ok(resp) if resp.status().is_success()) {
            response = Ok(client
                .get(url.as_str())
                .headers(headers.clone())
                .header(RANGE, "bytes=0-0")
                .header(ACCEPT_ENCODING, "identity")
                .send()
                .await?);
        }
        let response: Response = response?;
        let status = response.status();
        if !status.is_success() && status != StatusCode::PARTIAL_CONTENT {
            return Err(EngineError::Status {
                status: status.as_u16(),
                url: url.to_string(),
            });
        }

        let protocol = match response.version() {
            Version::HTTP_3 => Protocol::Http3,
            Version::HTTP_2 => Protocol::Http2,
            _ => Protocol::Http1,
        };

        let content_range = header_string(&response, CONTENT_RANGE);
        let total = content_range
            .as_deref()
            .and_then(parse_content_range_total)
            .or_else(|| {
                header_string(&response, CONTENT_LENGTH)
                    .and_then(|value| value.trim().parse::<u64>().ok())
            });

        let ranges = status == StatusCode::PARTIAL_CONTENT
            || response
                .headers()
                .get("accept-ranges")
                .and_then(|value| value.to_str().ok())
                .map(|value| value.eq_ignore_ascii_case("bytes"))
                .unwrap_or(false);

        let filename = header_string(&response, CONTENT_DISPOSITION)
            .as_deref()
            .and_then(filename_from_disposition);

        Ok(Probe {
            final_url: response.url().clone(),
            total,
            ranges,
            protocol,
            etag: header_string(&response, reqwest::header::ETAG),
            last_modified: header_string(&response, reqwest::header::LAST_MODIFIED),
            filename,
            content_type: header_string(&response, CONTENT_TYPE),
        })
    }

    /// Fetch a small text resource, capped at `limit` bytes.
    pub async fn get_text(
        &self,
        url: &Url,
        headers: &HeaderMap,
        limit: usize,
    ) -> Result<String> {
        let client = self.client_for(url).await?;
        let response = client
            .get(url.as_str())
            .headers(headers.clone())
            .header(ACCEPT_ENCODING, "identity")
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(EngineError::Status {
                status: response.status().as_u16(),
                url: url.to_string(),
            });
        }
        let bytes = response.bytes().await?;
        if bytes.len() > limit {
            return Err(EngineError::Unsupported(format!(
                "the server sent {} bytes of text where {limit} were expected",
                bytes.len()
            )));
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Fetch one byte range. The caller owns the response stream.
    pub async fn fetch_range(
        &self,
        client: &Client,
        url: &Url,
        headers: &HeaderMap,
        range: Range,
    ) -> Result<Response> {
        if range.is_empty() {
            return Err(EngineError::Unsupported("empty byte range".into()));
        }
        let mut request = client
            .get(url.as_str())
            .header(ACCEPT_ENCODING, "identity")
            .header(RANGE, format!("bytes={}-{}", range.start, range.end - 1));
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let response = request.send().await?;
        match response.status() {
            StatusCode::PARTIAL_CONTENT => {
                // Some CDNs answer 206 but send bytes from the start of the
                // file. Writing that at the requested offset leaves zero holes
                // in the destination, so refuse it.
                if let Some(value) = header_string(&response, CONTENT_RANGE) {
                    if let Some(start) = parse_content_range_start(&value) {
                        if start != range.start {
                            return Err(EngineError::Unsupported(format!(
                                "server sent bytes from {start} instead of {}",
                                range.start
                            )));
                        }
                    }
                }
                Ok(response)
            }
            StatusCode::RANGE_NOT_SATISFIABLE => Err(EngineError::Status {
                status: 416,
                url: url.to_string(),
            }),
            status if status.is_success() => {
                Err(EngineError::RangeUnsupported(url.to_string()))
            }
            status => Err(EngineError::Status {
                status: status.as_u16(),
                url: url.to_string(),
            }),
        }
    }
}

fn base_builder(config: &NetworkConfig) -> ClientBuilder {
    let builder = Client::builder()
        .user_agent(config.user_agent.clone())
        .connect_timeout(config.connect_timeout)
        .read_timeout(config.read_timeout)
        .pool_max_idle_per_host(config.pool_idle_per_host)
        .pool_idle_timeout(Duration::from_secs(45))
        .tcp_nodelay(true)
        .http2_adaptive_window(true);

    #[cfg(feature = "http3")]
    let builder = builder.http3_prior_knowledge();

    builder
}

fn header_string(response: &Response, name: reqwest::header::HeaderName) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string())
}

/// Parse `bytes 0-1023/20480` into `Some(20480)`.
pub fn parse_content_range_total(value: &str) -> Option<u64> {
    value.rsplit_once('/')?.1.trim().parse::<u64>().ok()
}

/// Parse `bytes 1024-2047/20480` into `Some(1024)`.
pub fn parse_content_range_start(value: &str) -> Option<u64> {
    let rest = value.trim().strip_prefix("bytes")?.trim();
    rest.split('-').next()?.trim().parse::<u64>().ok()
}

/// Extract a filename from a `Content-Disposition` value.
pub fn filename_from_disposition(value: &str) -> Option<String> {
    for part in value.split(';') {
        let part = part.trim();
        if let Some(rest) = part.strip_prefix("filename*=") {
            // RFC 5987: UTF-8''name.ext
            let name = rest.rsplit("''").next().unwrap_or(rest);
            if let Ok(decoded) = percent_decode(name) {
                if !decoded.is_empty() {
                    return Some(decoded);
                }
            }
        }
        if let Some(rest) = part.strip_prefix("filename=") {
            let name = rest.trim_matches('"').trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    None
}

fn percent_decode(value: &str) -> std::result::Result<String, std::str::Utf8Error> {
    let mut bytes = Vec::with_capacity(value.len());
    let raw = value.as_bytes();
    let mut index = 0;
    while index < raw.len() {
        // Decode on bytes, never on a string slice: a multibyte character could
        // otherwise split on a non-boundary and panic.
        if raw[index] == b'%' && index + 2 < raw.len() {
            let high = hex_digit(raw[index + 1]);
            let low = hex_digit(raw[index + 2]);
            if let (Some(high), Some(low)) = (high, low) {
                bytes.push(high * 16 + low);
                index += 3;
                continue;
            }
        }
        bytes.push(raw[index]);
        index += 1;
    }
    String::from_utf8(bytes).map_err(|error| error.utf8_error())
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn is_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

/// Connection scaling policy.
#[derive(Debug, Clone, Copy)]
pub struct CongestionConfig {
    /// Connections for the first sample window.
    pub initial: usize,
    /// Never go below this.
    pub min: usize,
    /// Hard cap, kept below typical per-IP server limits.
    pub max: usize,
    /// Connections added per growth step.
    pub step: usize,
    /// Minimum relative throughput gain that justifies more connections.
    pub gain_threshold: f64,
    /// Sample cadence.
    pub sample: Duration,
    /// Relative drop that forces a shrink.
    pub shrink_threshold: f64,
}

impl Default for CongestionConfig {
    fn default() -> Self {
        Self {
            initial: 4,
            min: 4,
            max: 32,
            step: 2,
            gain_threshold: 0.05,
            sample: Duration::from_millis(500),
            shrink_threshold: 0.25,
        }
    }
}

/// What the controller wants to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleAction {
    /// Open `n` more workers.
    Grow(usize),
    /// Keep the current count.
    Hold,
    /// Reduce to `n` workers (existing workers drain naturally).
    Shrink(usize),
}

/// Decide how to scale connections from two consecutive throughput windows.
///
/// Growth is only allowed while throughput measurably rises; a plateau is
/// treated as the server's rate limit, which prevents the classic 32-connection
/// bufferbloat collapse.
pub fn decide(
    current: usize,
    previous_bps: u64,
    current_bps: u64,
    config: &CongestionConfig,
) -> ScaleAction {
    let current = current.clamp(config.min, config.max);
    if current_bps == 0 {
        return ScaleAction::Hold;
    }
    if previous_bps == 0 {
        return if current < config.max {
            ScaleAction::Grow(config.step.min(config.max - current))
        } else {
            ScaleAction::Hold
        };
    }
    let ratio = current_bps as f64 / previous_bps as f64;
    if ratio < 1.0 - config.shrink_threshold {
        return ScaleAction::Shrink(
            current
                .saturating_sub(config.step)
                .max(config.min),
        );
    }
    if ratio >= 1.0 + config.gain_threshold && current < config.max {
        return ScaleAction::Grow(config.step.min(config.max - current));
    }
    ScaleAction::Hold
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_content_range_total() {
        assert_eq!(parse_content_range_total("bytes 0-1023/20480"), Some(20480));
        assert_eq!(parse_content_range_total("bytes */20480"), Some(20480));
        assert_eq!(parse_content_range_total("garbage"), None);
        assert_eq!(parse_content_range_total("bytes 0-1/*"), None);
    }

    #[test]
    fn parses_content_range_start() {
        assert_eq!(parse_content_range_start("bytes 1024-2047/20480"), Some(1024));
        assert_eq!(parse_content_range_start("bytes */20480"), None);
        assert_eq!(parse_content_range_start("nonsense"), None);
    }

    #[test]
    fn extracts_quoted_and_encoded_filenames() {
        assert_eq!(
            filename_from_disposition("attachment; filename=\"ubuntu.iso\""),
            Some("ubuntu.iso".into())
        );
        assert_eq!(
            filename_from_disposition("attachment; filename*=UTF-8''my%20file.zip"),
            Some("my file.zip".into())
        );
        assert_eq!(filename_from_disposition("inline"), None);
    }

    #[test]
    fn congestion_grows_then_holds_on_plateau() {
        let config = CongestionConfig::default();
        assert_eq!(decide(4, 100, 140, &config), ScaleAction::Grow(2));
        assert_eq!(decide(6, 140, 140, &config), ScaleAction::Hold);
        assert_eq!(decide(6, 140, 120, &config), ScaleAction::Hold);
        assert_eq!(decide(6, 200, 100, &config), ScaleAction::Shrink(4));
        assert_eq!(decide(32, 100, 400, &config), ScaleAction::Hold);
    }
}
