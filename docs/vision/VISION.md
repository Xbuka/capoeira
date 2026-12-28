---
type: Vision
id: CAP-VIS-001
title: "Repo Vision — capoeira (Rust + Metal/CUDA Inference Engine)"
description: "Architecture, staged performance roadmap (MVP -> V1 -> Final), parity verification, and zero-overhead OTel design for capoeira."
repo: capoeira
rag_index: true
tags: [boiuna, capoeira, vision, rust, metal, cuda, qwen4, inference]
related:
  - docs/intent.md
  - https://github.com/Xbuka/quilombo/blob/main/docs/vision/VISION.md
created: 2026-12-28
updated: 2026-12-28
---

# Repo Vision — `capoeira`

> *Capoeira* in *A Arma Escarlate*: Brazilian magic powered by rhythm, agility, and
> disciplined combat energy — our local compute engine driving the rest of Boiuna.

## 1. Architecture Overview

```mermaid
flowchart LR
    subgraph CLIENTS["Clients (HTTP only, zero coupling)"]
        HUGO["escarlate/hugo"]
        PAL["tempo/palavras (SLMs)"]
        PAJE["paje (decode_bench / agent)"]
        EXT["Coding agents (pi, opencode)"]
    end

    subgraph CAP["capoeira (Rust + Metal / CUDA)"]
        API["OpenAI-compat HTTP/SSE (/v1/chat/completions, /models, /health)"]
        TOK["Tokenizer + Tool-Call Parser (golden-tested)"]
        SCH["Scheduler + Prefix KV Cache"]
        FWD["Forward Pass (Safetensors mmap: GDN, QSA, PLE, HC, MoE, Attention)"]
        KRN["Metal (Apple Silicon) / CUDA (Colab/Linux) Kernels"]
        ORC["CPU Parity Oracle (T0/T1/T2 — read-only)"]
        OTL["Async OTel Emitter (zero-overhead metadata)"]
    end

    CLIENTS -->|"HTTP/SSE"| API
    API --> TOK --> SCH --> FWD --> KRN
    FWD -.->|"teacher-forced parity"| ORC
    API -.->|"non-blocking"| OTL
    OTL -.->|"OTLP JSONL"| MEF["tempo/mefisto (optional Datadog)"]
```

## 2. Capability Horizons (Carried from `llm-homelab`)

| Stage | Scope | Key Measurable Targets |
| --- | --- | --- |
| **MVP** | Safetensors mmap loader, basic forward pass (Qwen4-35B-A3B), tiktoken BPE, sampling, thinking on/off, OpenAI-compat SSE API, contiguous KV cache, golden tool-call parser | Warm decode `>= 40 tok/s` (no thinking); parity `KL < 1e-3`, `top-1 >= 99.5%`; cold start `< 30s`; peak memory `<= MTPLX` |
| **V1** | MTP speculative decoding (bit-exact MTP x AR greedy), KV cache quantization (`int8`/`q4_0` Hadamard), adaptive expert cache, tool-call recovery, session files, continuous batching, optimized MMQ prefill | Decode `>= MTPLX` (no-think & low-think); cold start `< 20s`; peak memory `MTPLX - 2 GB`; LiveBench non-inferiority |
| **Final** | Expert streaming (SSD -> unified memory), n-gram prompt lookup drafting, parked conversation cache, YaRN RoPE scaling (`>= 262K` context), persistent expert routing profile | Stretch: `>= 130 tok/s` no-think / `>= 100 tok/s` low-think; peak memory `MTPLX - 4 GB`; cold start `< 15s`; open-source MIT |

*(All speed and parity claims are proved exclusively via **`paje`** paired benchmarks under
A/A noise calibration and `min_gain`.)*

## 3. Core Engineering Rules

- **Parity before speed:** every Metal/CUDA kernel PR runs parity against the immutable CPU
  oracle; lossy changes require KL/top-1 proof and owner review.
- **No silent telemetry cost:** OTel spans capture latency, tokens/s, cache-hit rate,
  TTFT, and memory pressure asynchronously; no prompt/output text in spans.
- **Single-repo migration:** extracted cleanly from `llm-homelab/engine/` without dragging
  harness docs or Python bench scripts into `capoeira`.
