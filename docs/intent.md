---
type: Intent
id: CAP-INT-001
title: "Repo Intent — capoeira (Local Inference Engine)"
description: "Scope, numerical parity invariants, zero-overhead observability rule, and decoupled HTTP contract for the Rust + Metal/CUDA local inference engine."
repo: capoeira
pause: false
rag_index: true
tags: [boiuna, capoeira, intent, rust, metal, cuda, inference, slm]
related:
  - docs/vision/VISION.md
  - https://github.com/Xbuka/quilombo/blob/main/docs/intent.md
created: 2026-12-28
updated: 2026-12-28
---

# Repo Intent — `capoeira`

> Local intent for **`capoeira`**, governed by the global Boiuna direction in
> `Xbuka/quilombo` (`docs/intent.md`).

## 1. Purpose

Build and evolve our own high-performance local inference engine (Rust + Metal on Apple
Silicon; CUDA on Colab/Linux) to run Qwen4-35B-A3B and future local SLMs for **real coding
agent workloads** (long context, reused prefixes, reliable tool calling) at **`~$0` marginal
cost per attempt** — powering `escarlate/hugo`, `tempo/palavras`, and `paje`.

## 2. Core Outcomes

1. **Speed without cheating:** match or exceed baseline reference engines (MTPLX) on warm
   decode and prefill under controlled `paje` paired benchmarks (`decode_bench`).
2. **Real agent fitness:** preserve prefix KV reuse, reasoning on/off controls, streaming
   SSE, and golden tool-call parsing accuracy across long sessions.
3. **Near-zero marginal cost:** shift routine tasks, drafting, and classifier/SLM workloads
   off paid frontier APIs without losing measured task quality.

## 3. Non-Goals

- Never embeds harness policy, specs, orchestration, or Medallion logic.
- Never adds Python runtime dependencies to the engine binary.
- Never accepts lossy kernel optimizations that fail parity checks.
- Never trades inference tok/s for heavy synchronous telemetry.

## 4. Non-Negotiable Invariants

1. **Numerical parity vs. CPU oracle:** relative error `< 1e-2` (bf16), `KL < 1e-3`,
   `top-1 >= 99.5%`; greedy decode matches up to near-ties (`T0/T1/T2` oracle is never edited
   by Metal/CUDA optimization slices).
2. **Zero-overhead observability:** emit OpenTelemetry metadata asynchronously/out-of-path;
   benchmark before/after to prove zero decode/prefill regression.
3. **Strict protocol boundary:** OpenAI-compatible HTTP/SSE API only (`/v1/chat/completions`,
   `/v1/models`, `/health`) — zero in-process coupling to other Boiuna repos.
4. **Single-slot GPU discipline:** respect one active GPU job at a time on local Mac runners.
5. **Kill switch:** respect `pause: true` in global or local intent; benchmark artifacts and
   model weights never enter git.
