# Starfall

Starfall is a local desktop perception, pointing, and execution engine written in **Blood 0.0.30**, paired with thin native OS shells (macOS, Windows, Linux) and a floating Web HUD.

## Architecture Overview

Starfall separates **pointing and execution** (local OS control) from **reasoning and memory** (external LLM or Constellation coordinator):

- **Blood Core (9 packages)** — `protocol`, `safety`, `perception`, `execution`, `engine`, `runtime`, `server`, `cli`, `verify`
- **Native OS Shells**
  - `platforms/macos/` — Swift/AppKit floating HUD (`⇧+⇧`), interactive element/region picker, persistent `--daemon` Accessibility/CGEvent/Vision OCR bridge, click-through overlay
  - `platforms/windows/` — C++ Win32/UIA persistent `--daemon` bridge, WebView2 HUD (`⇧+⇧`), GDI+ overlay
  - `platforms/linux/` — C++ X11/GTK preview shell and `os-linux` bridge (Wayland portals planned)
- **Web HUD (`web/`)** — Zero-visible-mode floating pill (`index.html`, `hud.js`, `hud.css`, `botface.js`)

## Key Principles

- **Zero visible modes**: Users point (`⇧+⇧`) and speak naturally; Starfall selects reflex, guide, read-only inspection, or verified action automatically.
- **Explicit safety boundaries**: Irreversible actions (send, payment, delete, permission changes, shell commands, credential fills) require confirmation; benign everyday shortcuts run directly.
- **Drive-only takeover**: Physical human-input intervention pauses active OS driving without interrupting chat/thinking waits.
- **Loopback-only HTTP + MCP + Overlay NDJSON**: No shared build coupling with external coordinators.

## Build & Test

Requires **Blood 0.0.30** and **VEIN** (`vein`).

```bash
vein blood check
vein blood test
vein blood build cli -o .blood/bin/starfall
```

Platform tests:

```bash
./platforms/macos/test.sh
node --test web/hud.test.mjs
```

## CLI Commands

```bash
starfall version
starfall doctor [--mock]
starfall observe [--mock]
starfall run <goal> [--mode drive|background|guide|dry_run]
starfall serve [--host 127.0.0.1] [--port 4317]
starfall up [--host 127.0.0.1] [--port 4317]
starfall mcp
```

## License

See [LICENSE](./LICENSE).
