# Starfall

Cross-platform desktop automation runtime extracted from Constellation into a standalone Rust workspace.

## Crates

- `crates/sf-protocol`: Shared protocol types, UI snapshots, window summaries, action commands, safety verdicts, and session events.
- `crates/sf-perception`: Semantic AX diffing, pixel change gating, dirty-tile JPEG encoding, and vision grounding.
- `crates/sf-os`: OS desktop backends (`macos`, `linux`, `windows`, `mock`) for accessibility trees, screen capture, app/URL launch, focus management, and input dispatch.
- `crates/sf-safety`: Safety gate, destructive command filtering, secure-field masking, held-input guard, and killswitch.
- `crates/sf-engine`: CLI/HTTP engine manifests, OAuth role resolution, process session transports, line-command parser, and desktop-aware planning prompts.
- `crates/sf-runtime`: Autonomous planning and self-healing recovery loop, adaptive budgets, completion assessment, inline shell execution, HTTP/WS server, and MCP stdio server.
- `crates/sf-cli`: Standalone `starfall` CLI binary (`doctor`, `observe`, `run`, `act`, `mcp`, `serve`).

## Usage

```bash
cargo run -p sf-cli -- doctor
cargo run -p sf-cli -- observe
cargo run -p sf-cli -- run "Open Calculator and compute 137 x 29" --mode drive
cargo run -p sf-cli -- serve --bind 127.0.0.1:4210
```
