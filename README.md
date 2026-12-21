# Starfall

Cross-platform autonomous desktop runtime in Rust, extracted from Constellation into a standalone workspace.

## Crates

- `crates/sf-protocol`: Shared protocol types, UI snapshots, window summaries, semantic & coordinate action commands, safety verdicts, and session events.
- `crates/sf-perception`: Semantic AX diffing, pixel change gating, single-pass dirty-tile & zoomed JPEG encoding, Set-of-Mark (SoM) visual overlays with Zero-AX grid fallback, and KO/EN cross-lingual + spatial semantic target resolution.
- `crates/sf-os`: OS desktop backends (`macos`, `linux`, `windows`, `mock`) for accessibility trees, screen capture, app/URL launch, focus management, `<1ms` window/point probes, and non-ASCII/IME-safe input dispatch.
- `crates/sf-safety`: Safety gate with EN/KO irreversible-action confirmation, destructive command filtering, secure-field masking, held-input guard, and killswitch.
- `crates/sf-engine`: CLI/HTTP engine manifests, Single-OAuth role resolution, persistent streaming process sessions with fast turn cancellation, `@eN`/`@mN`/semantic line-command parser, and delta-only planning prompts.
- `crates/sf-runtime`: Autonomous streaming dispatch & self-healing recovery loop, bounded LRU `SkillCache` (0-LLM verified replay + per-app target hints), `LocalDecider`, adaptive budgets, completion assessment, inline shell execution, readiness probes, HTTP/WS server, and MCP stdio server.
- `crates/sf-cli`: Standalone `starfall` CLI binary (`doctor`, `observe`, `run`, `act`, `bench`, `mcp`, `serve`).

## Usage

```bash
cargo run -p sf-cli -- doctor
cargo run -p sf-cli -- observe
cargo run -p sf-cli -- run "Open Calculator and compute 137 x 29" --mode drive
cargo run -p sf-cli -- run "Open Calculator and compute 137 x 29" --mode drive --no-skill-cache
cargo run -p sf-cli -- bench
cargo run -p sf-cli -- serve --bind 127.0.0.1:4210
```
