# Starfall Benchmarks

> **Historical notice**: Earlier benchmark numbers in this repository measured the retired Rust/Slint implementation (`v0.1.0`–`v0.3.1`, `starfall bench`). They do **not** represent the current Blood 0.0.22 implementation.

## Current Blood 0.0.22 Measurements (macOS arm64, 2026-12-27)

| Operation | Measured | Notes |
|---|---|---|
| Warm `--daemon` bridge RPC (`cursor_pos`) | 0.054–0.061 ms | Persistent NDJSON pipe |
| Cold bridge process spawn (`cursor_pos`) | 30–68 ms | One-shot child process |
| Full AX `observe` (live desktop) | 650–1,230 ms | Full tree traversal; target-scoped optimization planned |
| 0-LLM reflex execution (harness) | ~65 ms | No model round-trip |

## Target Latency Budget

| Stage | Target |
|---|---|
| `⇧+⇧` summon to visible | ≤ 50 ms p95 |
| Hover outline lookup | ≤ 30 ms |
| Submit to local feedback | ≤ 50 ms |
| 0-LLM reflex command | ≤ 200 ms |
| Target-scoped observe | ≤ 80 ms |
| Immediate `/stop` response | ≤ 100 ms |
