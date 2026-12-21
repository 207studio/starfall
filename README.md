# Starfall

Cross-platform autonomous desktop runtime in Rust, extracted from Constellation into a standalone workspace.

## Crates

- `crates/sf-protocol`: Shared protocol types, UI snapshots, window summaries, semantic & coordinate action commands, safety verdicts, and session events.
- `crates/sf-perception`: Semantic AX diffing, pixel change gating, single-pass dirty-tile & zoomed JPEG encoding, Set-of-Mark (SoM) visual overlays with Zero-AX grid fallback, and KO/EN cross-lingual + spatial semantic target resolution.
- `crates/sf-os`: OS desktop backends (`macos`, `linux`, `windows`, `mock`) for accessibility trees (including Chromium/Electron `AXEnhancedUserInterface` DOM unlock), screen capture, app/URL launch, un-minimize & focus management, `<1ms` window/point probes, and chunked UTF-16 Unicode/IME-safe input dispatch.
- `crates/sf-overlay`: Detached execution border HUD (`starfall-overlay` daemon + `OverlayHandle`) with non-focus-stealing, screenshot-excluded (`NSWindowSharingNone`) perimeter glow, target highlight box, and status pill on macOS, plus cross-platform stubs for Linux/Windows.
- `crates/sf-safety`: Safety gate with EN/KO irreversible-action confirmation, destructive command filtering, secure-field masking, held-input guard, and killswitch.
- `crates/sf-engine`: CLI/HTTP engine manifests, Single-OAuth role resolution, persistent streaming process sessions with fast turn cancellation, low-latency Codex defaults (`notify=[]`, `effort=low`), `@eN`/`@mN`/semantic line-command parser, and Warp multi-step batching prompts.
- `crates/sf-runtime`: Autonomous streaming dispatch & self-healing recovery loop, inline `open_app`/`focus_app` batch continuation, adaptive early-exit `wait`, bounded LRU `SkillCache` (0-LLM verified replay + per-app target hints), `LocalDecider`, adaptive budgets, completion assessment, inline shell execution, readiness probes, HTTP/WS server, and MCP stdio server.
- `crates/sf-cli`: Standalone `starfall` CLI binary (`doctor`, `observe`, `run`, `act`, `bench`, `mcp`, `serve`).

## Usage

```bash
cargo build --release -p sf-cli -p sf-overlay
./target/release/starfall doctor
./target/release/starfall observe
./target/release/starfall run "Open Calculator and compute 137 x 29" --mode drive --fast
./target/release/starfall run "Open Calculator and compute 137 x 29" --mode drive --no-overlay --no-skill-cache
./target/release/starfall bench
./target/release/starfall serve --bind 127.0.0.1:4210
```
