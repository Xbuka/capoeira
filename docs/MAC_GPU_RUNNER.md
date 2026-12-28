# Self-Hosted Mac GPU Runner Contract (`capoeira`)

Canonical runner and serving contract consumed by `Xbuka/quilombo` (GitOps / CI orchestration) and `Xbuka/paje` (Wave 3 neutral paired benchmark arena & autoresearch). Zero coupling to internal repo code — strictly HTTP + lockfile boundaries.

## 1. Runner Labels & Queue Discipline

| Runner Label Set | Purpose | Concurrency |
| --- | --- | --- |
| `[self-hosted, macOS, ARM64, capoeira-gpu]` | Metal GPU unit tests, parity gates, and `paje` paired A/A + A/B benchmarks | Exactly one runner, FIFO queue (no global `cancel-in-progress`), guarded by `/tmp/capoeira-gpu.lock` |
| `[self-hosted, macOS, ARM64, mac-light]` | Short macOS-only `clippy` / check jobs without GPU access | Never acquires `/tmp/capoeira-gpu.lock` |

- Workflows targeting `capoeira-gpu` MUST be manual (`workflow_dispatch`) or strictly same-repo gated so an offline Mac runner never blocks ordinary PR CI.
- All GPU commands MUST run under `lockf -k /tmp/capoeira-gpu.lock`.

## 2. Security & Trust Boundary

- Public repository requirement: enable GitHub Actions **"Require approval for all external contributors"** (`approval_policy=all_external_contributors`).
- Every self-hosted workflow MUST include the fork guard:
  `github.event_name == 'workflow_dispatch' || github.event.pull_request.head.repo.full_name == github.repository`
- Start every self-hosted job by masking the runner home path (`echo "::add-mask::$HOME"`).
- Always set `persist-credentials: false` on `actions/checkout`; expose zero repository secrets to PR code.
- Never use `pull_request_target` on self-hosted runners.

## 3. Pre/Post Hardware Gate (`scripts/machine_state.ts`)

Before and after every `capoeira-gpu` job, run:

- Pre-flight: `bun scripts/machine_state.ts pre`
- Post-flight (`if: always()`): `bun scripts/machine_state.ts post`

Pre-flight checks enforce:
1. AC power connected (`AC Power`).
2. No running `serve` process.
3. No listener on loopback LLM ports `8000`, `8011`, or `8081`.
4. No active holder on `/tmp/capoeira-gpu.lock`.
5. Memory pressure not `critical`.
6. Swap utilization strictly below `90%`.

Post-flight verifies no orphaned `serve` process or GPU lock holder remains after the job exits.

## 4. OpenAI-Compatible Serving Contract (`paje` & `tempo/saci`)

- **Default bind:** `http://127.0.0.1:8011` (`CAPOEIRA_BIND` with `LLMH_BIND` fallback).
- **Marginal cost:** `$0.00` per attempt.
- **Endpoints:**
  - `GET /health` — readiness check.
  - `GET /v1/models` — served model identifier.
  - `POST /v1/chat/completions` — OpenAI-compatible JSON and SSE streaming (`stream: true`).
  - `GET /metrics` — lightweight JSON observability counters.
- **Telemetry:** Set `OTEL_EXPORTER_OTLP_ENDPOINT` (optional `OTEL_EXPORTER_OTLP_HEADERS`, `OTEL_SERVICE_NAME`) to emit non-blocking async `OTLP/HTTP` JSON spans (`gen_ai.system = "capoeira"`, `capoeira.cost_usd = 0.0`, zero prompt/completion PII). When unset, emission is a zero-overhead noop.
- **Benchmarking rule:** `paje` paired A/A noise calibration and A/B runs MUST run under `/tmp/capoeira-gpu.lock` on AC power and emit a `Bench A-B` (`embedded_html`) PR Artifact validated against `bench_ab/1`.
