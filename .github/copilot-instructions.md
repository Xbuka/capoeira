# Copilot Code Review Instructions — `capoeira`

Follow the shared policy in `Xbuka/lago/REVIEW.md` (`ref: main`). Humans remain accountable for merge approval; automated findings are advisory.

## Repository Role & Invariants
- **`capoeira`** is the local inference engine (Rust + Metal/CUDA) exposing an OpenAI-compatible HTTP/SSE server at `$0/attempt`.
- **Parity & performance:** preserve output/protocol parity and avoid regressions in decode latency or memory footprint.
- **Rust safety:** flag unjustified `unsafe` blocks without `// SAFETY:` comments, panic paths in server handlers, or silent errors.
- **Zero secrets, homelab IPs, model tokens, or local home paths** in committed code, configs, or fixtures.

## Passes (Tag Every Finding)
- **Bugs:** HTTP/SSE framing errors, streaming cancellation leaks, parity regressions, missing fail-closed exits.
- **Security:** unsafe memory/FFI without `// SAFETY:`, exposed non-localhost bindings, secret/path leakage, supply chain or workflow permission widening.
- **Compliance:** diff matches `Contract` (Intent, Spec, ACs, AST anchors, `verify_layers`), `lago/REVIEW.md`, and `lago/docs/glossary.yaml` terminology.

## Severity & Noise Cap
- Distinguish **Important** vs **Nit**; report at most **5 nits** per pull request and summarize extras as a count.
- Do **not** report formatting/lint issues already enforced by CI (`cargo fmt`, `clippy`, `gitleaks`), generated files, lockfiles, or `.storage/`.
