//! Zero-overhead asynchronous OpenTelemetry `OTLP/HTTP` JSON span emitter.
//!
//! Uses only `tokio` TCP sockets and a bounded `mpsc` channel (`try_send`):
//! the inference hot path never awaits, never allocates HTTP buffers, and never
//! includes prompt or completion text in exported spans.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

const DEFAULT_SERVICE_NAME: &str = "capoeira";
const DEFAULT_CHANNEL_CAPACITY: usize = 256;
const DEFAULT_BATCH_SIZE: usize = 32;
const DEFAULT_FLUSH_INTERVAL_MS: u64 = 500;
const DEFAULT_CONNECT_TIMEOUT_MS: u64 = 1500;

static SPAN_SEQ: AtomicU64 = AtomicU64::new(1);

/// Parsed `http://host:port/path` endpoint target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedEndpoint {
    pub host: String,
    pub port: u16,
    pub path: String,
    pub host_header: String,
}

/// Configuration for the asynchronous `OTLP/HTTP` JSON trace emitter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtelConfig {
    pub endpoint: String,
    pub parsed_endpoint: ParsedEndpoint,
    pub headers: Vec<(String, String)>,
    pub service_name: String,
    pub channel_capacity: usize,
    pub batch_size: usize,
    pub flush_interval_ms: u64,
    pub connect_timeout_ms: u64,
}

impl OtelConfig {
    /// Build a validated configuration for an explicit `http://` OTLP endpoint.
    pub fn new(endpoint: impl Into<String>, headers: Vec<(String, String)>) -> Result<Self> {
        let endpoint = endpoint.into().trim().to_string();
        let parsed_endpoint = parse_otlp_endpoint(&endpoint)?;
        for (key, value) in &headers {
            validate_header_pair(key, value)?;
        }
        Ok(Self {
            endpoint,
            parsed_endpoint,
            headers,
            service_name: DEFAULT_SERVICE_NAME.to_string(),
            channel_capacity: DEFAULT_CHANNEL_CAPACITY,
            batch_size: DEFAULT_BATCH_SIZE,
            flush_interval_ms: DEFAULT_FLUSH_INTERVAL_MS,
            connect_timeout_ms: DEFAULT_CONNECT_TIMEOUT_MS,
        })
    }

    /// Load configuration from standard `OTEL_*` environment variables.
    ///
    /// Returns `Ok(None)` when `OTEL_EXPORTER_OTLP_ENDPOINT` is unset or blank
    /// (zero-overhead disabled mode). Fails closed on malformed endpoint/headers.
    pub fn from_env() -> Result<Option<Self>> {
        let raw_endpoint = match std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT") {
            Ok(v) if !v.trim().is_empty() => v,
            Ok(_) | Err(std::env::VarError::NotPresent) => return Ok(None),
            Err(std::env::VarError::NotUnicode(_)) => {
                bail!("OTEL_EXPORTER_OTLP_ENDPOINT must be valid UTF-8")
            }
        };
        let raw_headers = match std::env::var("OTEL_EXPORTER_OTLP_HEADERS") {
            Ok(v) => Some(v),
            Err(std::env::VarError::NotPresent) => None,
            Err(std::env::VarError::NotUnicode(_)) => {
                bail!("OTEL_EXPORTER_OTLP_HEADERS must be valid UTF-8")
            }
        };
        let service_name = match std::env::var("OTEL_SERVICE_NAME") {
            Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
            _ => DEFAULT_SERVICE_NAME.to_string(),
        };
        let headers = match raw_headers.as_deref() {
            Some(raw) => parse_otlp_headers(raw)?,
            None => Vec::new(),
        };
        let mut cfg = Self::new(raw_endpoint, headers)?;
        cfg.service_name = service_name;
        Ok(Some(cfg))
    }
}

/// Sanitized telemetry record for one inference request (zero prompt/response PII).
#[derive(Debug, Clone)]
pub struct OtlpSpanRecord {
    pub trace_id: String,
    pub span_id: String,
    pub model: String,
    pub stream: bool,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cached_tokens: u64,
    pub ttft_ms: Option<f64>,
    pub total_ms: f64,
    pub finish_reason: String,
    pub ok: bool,
    pub start_unix_ns: u128,
    pub end_unix_ns: u128,
}

/// Lock-free snapshot of background exporter counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OtelStatsSnapshot {
    pub enqueued: u64,
    pub exported: u64,
    pub dropped: u64,
    pub errors: u64,
}

#[derive(Default)]
struct OtelStats {
    enqueued: AtomicU64,
    exported: AtomicU64,
    dropped: AtomicU64,
    errors: AtomicU64,
}

/// Non-blocking bounded-channel `OTLP/HTTP` JSON span emitter.
#[derive(Debug)]
pub struct OtelEmitter {
    tx: mpsc::Sender<OtlpSpanRecord>,
    stats: Arc<OtelStats>,
}

impl std::fmt::Debug for OtelStats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OtelStats")
            .field("enqueued", &self.enqueued.load(Ordering::Relaxed))
            .field("exported", &self.exported.load(Ordering::Relaxed))
            .field("dropped", &self.dropped.load(Ordering::Relaxed))
            .field("errors", &self.errors.load(Ordering::Relaxed))
            .finish()
    }
}

impl OtelEmitter {
    /// Spawn the background flush task and return a shareable handle.
    pub fn start(config: OtelConfig) -> Result<Arc<Self>> {
        ensure!(
            config.channel_capacity > 0,
            "OTel channel_capacity must be >= 1"
        );
        ensure!(config.batch_size > 0, "OTel batch_size must be >= 1");
        let (tx, rx) = mpsc::channel(config.channel_capacity);
        let stats = Arc::new(OtelStats::default());
        let worker_stats = Arc::clone(&stats);
        tokio::spawn(async move {
            run_exporter(config, rx, worker_stats).await;
        });
        Ok(Arc::new(Self { tx, stats }))
    }

    /// Enqueue one span without awaiting or blocking the inference hot path.
    pub fn emit(&self, span: OtlpSpanRecord) {
        match self.tx.try_send(span) {
            Ok(()) => {
                self.stats.enqueued.fetch_add(1, Ordering::Relaxed);
            }
            Err(_) => {
                self.stats.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// Read current atomic exporter counters.
    pub fn stats(&self) -> OtelStatsSnapshot {
        OtelStatsSnapshot {
            enqueued: self.stats.enqueued.load(Ordering::Relaxed),
            exported: self.stats.exported.load(Ordering::Relaxed),
            dropped: self.stats.dropped.load(Ordering::Relaxed),
            errors: self.stats.errors.load(Ordering::Relaxed),
        }
    }
}

/// Generate a monotonic deterministic-format `(trace_id, span_id)` hex pair.
pub fn next_trace_and_span_ids() -> (String, String) {
    let seq = SPAN_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = unix_now_ns() as u64;
    let trace_id = format!("{nanos:016x}{seq:016x}");
    let span_id = format!("{seq:016x}");
    (trace_id, span_id)
}

/// Current wall-clock timestamp in Unix nanoseconds.
pub fn unix_now_ns() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// Parse an `http://host[:port][/path]` collector endpoint fail-closed.
pub fn parse_otlp_endpoint(raw: &str) -> Result<ParsedEndpoint> {
    let trimmed = raw.trim();
    ensure!(!trimmed.is_empty(), "OTLP endpoint cannot be empty");
    ensure!(
        !trimmed.chars().any(|c| matches!(c, '\r' | '\n' | '\0')),
        "OTLP endpoint contains forbidden control characters"
    );
    let rest = trimmed
        .strip_prefix("http://")
        .context("OTLP endpoint must use http:// scheme (zero external TLS SDK)")?;
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/v1/traces"),
    };
    ensure!(!authority.is_empty(), "OTLP endpoint is missing host");
    let (host, port) = if let Some(after_open) = authority.strip_prefix('[') {
        let close = after_open
            .find(']')
            .context("OTLP endpoint IPv6 host missing closing ']'")?;
        let ipv6 = &after_open[..close];
        ensure!(!ipv6.is_empty(), "OTLP endpoint IPv6 host is empty");
        let tail = &after_open[close + 1..];
        let port = if tail.is_empty() {
            80
        } else {
            let port_str = tail
                .strip_prefix(':')
                .context("OTLP endpoint IPv6 authority must follow `[host]:port`")?;
            port_str
                .parse::<u16>()
                .context("OTLP endpoint port is invalid")?
        };
        (format!("[{ipv6}]"), port)
    } else if let Some((h, port_str)) = authority.rsplit_once(':') {
        ensure!(!h.is_empty(), "OTLP endpoint host is empty");
        let port = port_str
            .parse::<u16>()
            .context("OTLP endpoint port is invalid")?;
        (h.to_string(), port)
    } else {
        (authority.to_string(), 80)
    };
    let host_header = if port == 80 {
        host.clone()
    } else {
        format!("{host}:{port}")
    };
    let clean_path = if path.is_empty() || path == "/" {
        "/v1/traces"
    } else {
        path
    };
    ensure!(
        !host.chars().any(char::is_whitespace),
        "OTLP endpoint host contains whitespace"
    );
    ensure!(
        !clean_path.chars().any(char::is_whitespace),
        "OTLP endpoint path contains whitespace"
    );
    Ok(ParsedEndpoint {
        host,
        port,
        path: clean_path.to_string(),
        host_header,
    })
}

fn validate_header_pair(key: &str, value: &str) -> Result<()> {
    ensure!(!key.is_empty(), "OTLP header key cannot be empty");
    ensure!(
        !key.chars()
            .any(|c| matches!(c, '\r' | '\n' | '\0' | ':' | ' ' | '\t')),
        "OTLP header key contains forbidden characters"
    );
    ensure!(
        !value.chars().any(|c| matches!(c, '\r' | '\n' | '\0')),
        "OTLP header value contains forbidden control characters"
    );
    Ok(())
}

/// Parse `OTEL_EXPORTER_OTLP_HEADERS` (`k1=v1,k2=v2`) fail-closed.
pub fn parse_otlp_headers(raw: &str) -> Result<Vec<(String, String)>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in trimmed.split(',') {
        let pair = entry.trim();
        ensure!(!pair.is_empty(), "OTLP headers contain an empty entry");
        let (key, value) = pair
            .split_once('=')
            .context("OTLP header entry must use `key=value` format")?;
        let key = key.trim();
        let value = value.trim();
        validate_header_pair(key, value)?;
        out.push((key.to_string(), value.to_string()));
    }
    Ok(out)
}

/// Encode spans into standard OpenTelemetry `OTLP/HTTP` JSON (`resourceSpans`).
pub fn encode_otlp_traces_json(service_name: &str, spans: &[OtlpSpanRecord]) -> Value {
    let encoded_spans: Vec<Value> = spans
        .iter()
        .map(|s| {
            let mut attrs = vec![
                json!({"key": "gen_ai.system", "value": {"stringValue": "capoeira"}}),
                json!({"key": "gen_ai.request.model", "value": {"stringValue": s.model}}),
                json!({"key": "gen_ai.usage.input_tokens", "value": {"intValue": s.prompt_tokens.to_string()}}),
                json!({"key": "gen_ai.usage.output_tokens", "value": {"intValue": s.completion_tokens.to_string()}}),
                json!({"key": "capoeira.usage.cached_tokens", "value": {"intValue": s.cached_tokens.to_string()}}),
                json!({"key": "capoeira.total_ms", "value": {"doubleValue": s.total_ms}}),
                json!({"key": "capoeira.stream", "value": {"boolValue": s.stream}}),
                json!({"key": "capoeira.finish_reason", "value": {"stringValue": s.finish_reason}}),
                json!({"key": "capoeira.cost_usd", "value": {"doubleValue": 0.0}}),
            ];
            if let Some(ttft) = s.ttft_ms {
                attrs.push(json!({"key": "capoeira.ttft_ms", "value": {"doubleValue": ttft}}));
            }
            json!({
                "traceId": s.trace_id,
                "spanId": s.span_id,
                "name": "gen_ai.chat",
                "kind": 2,
                "startTimeUnixNano": s.start_unix_ns.to_string(),
                "endTimeUnixNano": s.end_unix_ns.to_string(),
                "attributes": attrs,
                "status": { "code": if s.ok { 1 } else { 2 } }
            })
        })
        .collect();
    json!({
        "resourceSpans": [{
            "resource": {
                "attributes": [
                    { "key": "service.name", "value": { "stringValue": service_name } }
                ]
            },
            "scopeSpans": [{
                "scope": { "name": "capoeira.server" },
                "spans": encoded_spans
            }]
        }]
    })
}

async fn run_exporter(
    config: OtelConfig,
    mut rx: mpsc::Receiver<OtlpSpanRecord>,
    stats: Arc<OtelStats>,
) {
    let mut batch: Vec<OtlpSpanRecord> = Vec::with_capacity(config.batch_size);
    let interval = Duration::from_millis(config.flush_interval_ms.max(10));
    let timeout = Duration::from_millis(config.connect_timeout_ms.max(50));

    loop {
        if batch.is_empty() {
            match rx.recv().await {
                Some(span) => batch.push(span),
                None => break,
            }
        }
        let deadline = tokio::time::Instant::now() + interval;
        while batch.len() < config.batch_size {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(span)) => batch.push(span),
                Ok(None) => {
                    flush_batch(&config, &mut batch, timeout, &stats).await;
                    return;
                }
                Err(_) => break,
            }
        }
        flush_batch(&config, &mut batch, timeout, &stats).await;
    }
}

async fn flush_batch(
    config: &OtelConfig,
    batch: &mut Vec<OtlpSpanRecord>,
    timeout: Duration,
    stats: &OtelStats,
) {
    if batch.is_empty() {
        return;
    }
    let count = batch.len() as u64;
    let payload = encode_otlp_traces_json(&config.service_name, batch);
    batch.clear();
    let Ok(body) = serde_json::to_vec(&payload) else {
        stats.errors.fetch_add(1, Ordering::Relaxed);
        return;
    };
    match tokio::time::timeout(
        timeout,
        post_http_json(&config.parsed_endpoint, &config.headers, &body),
    )
    .await
    {
        Ok(Ok(status)) if (200..300).contains(&status) => {
            stats.exported.fetch_add(count, Ordering::Relaxed);
        }
        Ok(Ok(_)) | Ok(Err(_)) | Err(_) => {
            stats.errors.fetch_add(1, Ordering::Relaxed);
        }
    }
}

async fn post_http_json(
    target: &ParsedEndpoint,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<u16> {
    let connect_host = target
        .host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(&target.host);
    let mut stream = TcpStream::connect((connect_host, target.port)).await?;
    let mut req = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        target.path,
        target.host_header,
        body.len()
    );
    for (key, value) in headers {
        if key.eq_ignore_ascii_case("host")
            || key.eq_ignore_ascii_case("content-type")
            || key.eq_ignore_ascii_case("content-length")
            || key.eq_ignore_ascii_case("connection")
        {
            continue;
        }
        req.push_str(key);
        req.push_str(": ");
        req.push_str(value);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await?;

    let mut head = Vec::with_capacity(256);
    let mut buf = [0u8; 256];
    let n = stream.read(&mut buf).await?;
    if n == 0 {
        bail!("empty HTTP response from OTLP collector");
    }
    head.extend_from_slice(&buf[..n]);
    let line = String::from_utf8_lossy(&head);
    let status = line
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .context("malformed HTTP status line from OTLP collector")?;
    Ok(status)
}
