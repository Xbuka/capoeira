#![cfg(target_os = "macos")]
#![warn(
    clippy::all,
    clippy::perf,
    clippy::redundant_clone,
    clippy::ptr_arg,
    clippy::undocumented_unsafe_blocks
)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use model::engine_api::MockEngine;
use serde_json::{Value, json};
use server::otel::{OtelConfig, OtelEmitter, parse_otlp_endpoint, parse_otlp_headers};
use server::{ChatCodec, ChatCompletionRequest, ServerConfig, app_with_config};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tower::ServiceExt;

#[derive(Clone, Default)]
struct MockCodec {
    chunks: Arc<Mutex<VecDeque<Vec<u8>>>>,
}

impl MockCodec {
    fn with_chunks(chunks: impl IntoIterator<Item = Vec<u8>>) -> Self {
        Self {
            chunks: Arc::new(Mutex::new(chunks.into_iter().collect())),
        }
    }
}

impl ChatCodec for MockCodec {
    fn encode_chat(&self, _request: &ChatCompletionRequest) -> Result<Vec<u32>> {
        Ok(vec![1, 2, 3])
    }

    fn decode_token(&self, _token: u32) -> Result<Vec<u8>> {
        let mut chunks = self
            .chunks
            .lock()
            .map_err(|_| anyhow!("mock codec mutex poisoned"))?;
        Ok(chunks.pop_front().unwrap_or_else(|| b"x".to_vec()))
    }
}

fn chat_request(prompt: &str, stream: bool) -> Request<Body> {
    let body = json!({
        "model": "qwen4-mtplx",
        "messages": [{ "role": "user", "content": prompt }],
        "max_tokens": 2,
        "temperature": 0.0,
        "top_k": 1,
        "stream": stream
    });
    Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("build request")
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> (String, String) {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut buf).await.expect("read request");
        assert!(n > 0, "unexpected EOF before headers");
        data.extend_from_slice(&buf[..n]);
        if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&data[..header_end]).to_string();
    let content_len = head
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while data.len() - header_end < content_len {
        let n = stream.read(&mut buf).await.expect("read body");
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
    }
    let body = String::from_utf8_lossy(&data[header_end..header_end + content_len]).to_string();
    stream
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
        .await
        .expect("write response");
    (head, body)
}

#[tokio::test]
async fn disabled_otel_serves_completions_cleanly() {
    let app = app_with_config(
        Box::new(MockEngine::new(64, 512)),
        Arc::new(MockCodec::with_chunks([b"hi".to_vec()])),
        ServerConfig {
            otel: None,
            ..ServerConfig::default()
        },
    )
    .expect("build app");
    let resp = app
        .oneshot(chat_request("plain prompt", false))
        .await
        .expect("serve");
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn mock_otlp_collector_receives_non_stream_and_sse_spans_without_pii() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().expect("local addr");
    let captured = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let captured_task = Arc::clone(&captured);
    let collector = tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let req = read_http_request(&mut stream).await;
            captured_task.lock().expect("lock").push(req);
        }
    });

    let mut cfg = OtelConfig::new(
        format!("http://{addr}/v1/traces"),
        vec![("x-test-token".to_string(), "ok".to_string())],
    )
    .expect("otel config");
    cfg.batch_size = 1;
    cfg.flush_interval_ms = 50;
    let emitter = OtelEmitter::start(cfg).expect("start emitter");

    let sentinel_prompt = "SENTINEL-PROMPT-SECRET-DO-NOT-EXPORT";
    let sentinel_output = "SENTINEL-REPLY-SECRET-DO-NOT-EXPORT";
    let app = app_with_config(
        Box::new(MockEngine::new(64, 512)),
        Arc::new(MockCodec::with_chunks([
            sentinel_output.as_bytes().to_vec(),
            b".".to_vec(),
            sentinel_output.as_bytes().to_vec(),
            b"!".to_vec(),
        ])),
        ServerConfig {
            otel: Some(Arc::clone(&emitter)),
            ..ServerConfig::default()
        },
    )
    .expect("build app");

    let r1 = app
        .clone()
        .oneshot(chat_request(sentinel_prompt, false))
        .await
        .expect("non-stream");
    assert_eq!(r1.status(), StatusCode::OK);
    let _ = r1.into_body().collect().await.expect("body 1");

    let r2 = app
        .oneshot(chat_request(sentinel_prompt, true))
        .await
        .expect("stream");
    assert_eq!(r2.status(), StatusCode::OK);
    let _ = r2.into_body().collect().await.expect("body 2");

    tokio::time::timeout(Duration::from_secs(3), collector)
        .await
        .expect("collector timed out")
        .expect("collector join");

    let requests = captured.lock().expect("lock").clone();
    assert_eq!(requests.len(), 2);
    let mut saw_stream_false = false;
    let mut saw_stream_true = false;
    for (head, body) in requests {
        assert!(head.contains("POST /v1/traces HTTP/1.1"));
        assert!(head.to_ascii_lowercase().contains("x-test-token: ok"));
        assert!(!body.contains(sentinel_prompt));
        assert!(!body.contains(sentinel_output));
        let json: Value = serde_json::from_str(&body).expect("valid OTLP JSON");
        let span = &json["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
        let attrs = span["attributes"].as_array().expect("attrs");
        let get_attr = |key: &str| {
            attrs
                .iter()
                .find(|a| a["key"] == key)
                .expect("missing attribute")["value"]
                .clone()
        };
        assert_eq!(get_attr("gen_ai.system")["stringValue"], "capoeira");
        assert_eq!(get_attr("capoeira.cost_usd")["doubleValue"], 0.0);
        assert!(get_attr("gen_ai.usage.input_tokens")["intValue"].is_string());
        assert!(get_attr("gen_ai.usage.output_tokens")["intValue"].is_string());
        if get_attr("capoeira.stream")["boolValue"] == true {
            saw_stream_true = true;
        } else {
            saw_stream_false = true;
        }
    }
    assert!(saw_stream_false && saw_stream_true);
    let deadline = Instant::now() + Duration::from_secs(1);
    let stats = loop {
        let snap = emitter.stats();
        if snap.exported == 2 || Instant::now() >= deadline {
            break snap;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    assert_eq!(stats.exported, 2);
    assert_eq!(stats.dropped, 0);
}

#[tokio::test]
async fn stalled_collector_and_full_channel_never_block_requests() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind stalled");
    let addr = listener.local_addr().expect("addr");
    let _stall = tokio::spawn(async move {
        let mut sockets = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            sockets.push(stream);
        }
    });

    let mut cfg = OtelConfig::new(format!("http://{addr}/v1/traces"), Vec::new()).expect("cfg");
    cfg.channel_capacity = 1;
    cfg.batch_size = 1;
    cfg.flush_interval_ms = 20;
    cfg.connect_timeout_ms = 120;
    let emitter = OtelEmitter::start(cfg).expect("start");

    let app = app_with_config(
        Box::new(MockEngine::new(64, 512)),
        Arc::new(MockCodec::with_chunks((0..32).map(|_| b"a".to_vec()))),
        ServerConfig {
            otel: Some(Arc::clone(&emitter)),
            ..ServerConfig::default()
        },
    )
    .expect("app");

    let started = Instant::now();
    for _ in 0..10 {
        let resp = app
            .clone()
            .oneshot(chat_request("burst", false))
            .await
            .expect("burst req");
        assert_eq!(resp.status(), StatusCode::OK);
        let _ = resp.into_body().collect().await.expect("collect");
    }
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "request burst blocked on stalled collector: {:?}",
        started.elapsed()
    );
    tokio::time::sleep(Duration::from_millis(250)).await;
    let stats = emitter.stats();
    assert!(
        stats.dropped > 0 || stats.errors > 0,
        "expected dropped or errors under stalled collector, got {stats:?}"
    );
}

#[test]
fn otel_parsers_fail_closed_on_malformed_inputs() {
    assert!(parse_otlp_endpoint("").is_err());
    assert!(parse_otlp_endpoint("https://127.0.0.1:4318/v1/traces").is_err());
    assert!(parse_otlp_endpoint("http://127.0.0.1:notaport/v1/traces").is_err());
    assert!(parse_otlp_endpoint("http://127.0.0.1:4318/v1/traces\r\nX: y").is_err());
    assert!(parse_otlp_endpoint("http://bad host:4318/v1/traces").is_err());
    assert!(parse_otlp_endpoint("http://127.0.0.1:4318/v1/ traces").is_err());
    assert_eq!(
        parse_otlp_endpoint("http://127.0.0.1:4318/")
            .expect("trailing slash endpoint")
            .path,
        "/v1/traces"
    );

    assert!(parse_otlp_headers("missing-equals").is_err());
    assert!(parse_otlp_headers("=value").is_err());
    assert!(parse_otlp_headers("key=val\r\nInjected: true").is_err());
    assert_eq!(
        parse_otlp_headers("x-a=1, x-b=2").expect("valid headers"),
        vec![
            ("x-a".to_string(), "1".to_string()),
            ("x-b".to_string(), "2".to_string())
        ]
    );
    assert_eq!(
        parse_otlp_endpoint("http://127.0.0.1:4318/v1/traces")
            .expect("valid endpoint")
            .port,
        4318
    );
}
