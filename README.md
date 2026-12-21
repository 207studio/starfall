# Starfall

Cross-platform desktop automation runtime extracted from Constellation into a standalone Rust workspace.

## Crates

- `crates/sf-protocol`: Shared protocol types, UI snapshots, action commands, safety verdicts, and session events.
- `crates/sf-perception`: Semantic AX diffing, pixel change gating, dirty-tile JPEG encoding, and vision grounding.
- `crates/sf-os`: OS desktop backends (`macos`, `linux`, `windows`, `mock`) for accessibility trees, screen capture, app control, and input dispatch.
- `crates/sf-safety`: Safety gate, destructive command filtering, secure-field masking, held-input guard, and killswitch.
- `crates/sf-engine`: CLI/HTTP engine manifests, OAuth role resolution, process session transports, and line-command parser.
- `crates/sf-runtime`: Autonomous planning/recovery loop, adaptive budgets, completion assessment, HTTP/WS server, and MCP stdio server.
