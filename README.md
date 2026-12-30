# capoeira
Boiuna local inference engine in Rust + Metal/CUDA (OpenAI-compatible HTTP/SSE).

## Agent profile

`CAPOEIRA_PROFILE=agent` serves tool-calling agents without manual tuning: 16K context, 16K batch cap, one slot and a 256-token generation floor. Variables already set in the environment win.

```bash
CAPOEIRA_PROFILE=agent LLMH_BATCH_DECODE=1 cargo run --release -p server --bin serve
```

With batch decode on, `serve` refuses to boot when an explicit `LLMH_MIN_GEN_TOKENS` leaves no prompt room under the batch cap.

## License

Licensed under [Apache-2.0](LICENSE). Redistributions must keep the [NOTICE](NOTICE) credit.
