# Copilot Code Review Instructions — `capoeira`

Follow `Xbuka/lago/REVIEW.md` and `Xbuka/lago/docs/standards/APP_PRACTICES.md` (`LAG-STD-001`). Humans remain accountable for merge approval; automated findings are advisory.

## Repository Role & Invariants
- **Local `$0` inference engine** (Rust + Metal/CUDA) serving an OpenAI-compatible HTTP/SSE endpoint.
- **Zero coupling** to other Boiuna repos (HTTP OpenAI-compatible API boundary only). **Zero Python, zero Ollama.**
- **Parity oracle is non-negotiable** for every inference optimization.
- **Zero-overhead async OpenTelemetry (`OTLP/HTTP`)** emission; zero vendor SDK lock-in.
- **Zero secrets, model weights, benchmark dumps, or local home paths** in git.
- **HITL surfaces strictly in PR Artifacts** (`Contract`, `Proof`, `Review`, `Decisions`, plus `Bench A-B` for `perf`/`bench` labels).

## Passes (Tag Every Finding)
- **Bugs:** parity regressions, unsafe memory handling without `// SAFETY:`, blocking IO on inference hot path.
- **Security:** secret/path leaks, unvalidated HTTP input, supply chain widening.
- **Compliance:** diff matches `Contract`, `lago/REVIEW.md`, and `APP_PRACTICES.md`.

## Severity & Noise Cap
- Distinguish **Important** vs **Nit**; cap at **5 nits** per PR.
- Do not report formatting/lint issues enforced by `cargo fmt`, `clippy`, or `gitleaks`.
