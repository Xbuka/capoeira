# capoeira — Agent Entrypoint (< 1 page)

- **Brain:** `Xbuka/lago` (`ref: main`) — read `AGENTS.md`, `STATUS.md`, `REVIEW.md`, `docs/glossary.yaml` (matched terms only), and `docs/adr/ADR-004-alpha-snapshot-and-beta-backlog.md`.
- **Role:** Local inference engine (Rust + Metal/CUDA) serving an OpenAI-compatible HTTP/SSE endpoint at `$0` marginal cost per attempt.

## Commands
- After cloning, run `mise install` before the first commit: it installs the secret-scan Git hook.
- Secret scan: `gitleaks detect --no-git --source . --config .gitleaks.toml --no-banner --redact`
- When Rust engine migrates in `v0.2`: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`

## Conventions & Guardrails
- PR-only into `main` with Option A PR Artifacts (`Contract` + mandatory HEAD-pinned `Proof`, `Review`, `Decisions`, plus `Bench A-B` for `perf`/`bench` labels).
- The `pr-artifacts` status turns green only when the four exist for HEAD and the review says approve; a `needs-owner` PR also waits for the owner's approval (LAG-ADR-016).
- Zero coupling to other repos — HTTP OpenAI-compatible API only; zero-overhead async OTel emission.
- Parity oracle is non-negotiable for any inference optimization.
- **2-mistake rule:** add a line here only after an agent repeats the same mistake twice.
