<p align="center">
  <img src="./assets/hero-banner.svg" alt="Starfall — Cross-Platform Autonomous Desktop Runtime and Living HUD in Rust" width="100%"/>
</p>

<p align="center">
  <a href="https://github.com/207studio/starfall/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/207studio/starfall/ci.yml?branch=main&style=flat-square&label=3-OS%20CI" alt="3-OS CI"/></a>
  <img src="https://img.shields.io/badge/Rust-2024%20Edition-orange?style=flat-square" alt="Rust 2024 Edition"/>
  <img src="https://img.shields.io/badge/Platforms-macOS%20%7C%20Linux%20%7C%20Windows-0ea5e9?style=flat-square" alt="macOS, Linux, Windows"/>
  <img src="https://img.shields.io/badge/Workspace-10%20Crates-e9c46a?style=flat-square&labelColor=12213a" alt="10 Crates"/>
  <img src="https://img.shields.io/badge/Cold%20Run-4.38s%20%7C%200--LLM%200.84s-10b981?style=flat-square" alt="Cold 4.38s, Hot 0.84s"/>
  <img src="https://img.shields.io/badge/SoM%202.5K%20JPEG-8.54%20ms-38bdf8?style=flat-square" alt="8.54ms SoM JPEG"/>
  <img src="https://img.shields.io/badge/Protocol-MCP%20%2B%20HTTP%2FWS-a855f7?style=flat-square" alt="MCP + HTTP/WS"/>
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-Apache--2.0-3b82f6?style=flat-square" alt="Apache-2.0 License"/></a>
</p>

> **Starfall is a cross-platform autonomous desktop runtime & living HUD written in Rust.**  
> Instead of streaming full-screen screenshots on every step, Starfall combines **AX-first semantic perception** (including live Chromium/Electron Web DOM unlock), **0.105 ms pixel change gating**, **8.54 ms Retina Set-of-Mark (SoM) vision fallback**, **unified GUI + CLI + persistent Agent Memo execution**, **0-LLM verified `SkillCache` replay (`0.84 s`)**, and a **Constellation-grade Slint 1.19 HUD + detached eye-tracking Bot Cursor** (`469 KB` native daemon, excluded from screenshots via `NSWindowSharingNone`).

**[Architecture ->](./ARCHITECTURE.md)** · **[Measured Benchmarks ->](./docs/BENCHMARKS.md)** · **[Security & Threat Model ->](./SECURITY.md)** · **[Changelog ->](./CHANGELOG.md)** · **[Contributing ->](./CONTRIBUTING.md)**

---

## Why Starfall?

Most desktop agents either send heavy full-screen screenshots on every turn (slow, brittle, thousands of tokens per step) or wrap a single app without OS-level focus recovery, safety gates, or live human collaboration. **Starfall** treats the desktop as one coherent engineering workstation:

| Capability | Vision-Only Desktop Agents | 1fps Video-Stream Agents | **Starfall** |
| :--- | :---: | :---: | :--- |
| **Per-turn perception tokens** | ~14,000 tok | ~12,000 tok | **340 tok** (AX delta + dirty-tile JPEG, **41.2× fewer**) |
| **Chromium / Electron Web DOM** | Blind (pixels only) | Pixels only | **Live AX DOM unlock** (`AXEnhancedUserInterface`, 695 nodes / `1.00` cov on `ego lite`) |
| **Zero-AX / Canvas / Games** | Coordinates only | Coordinates only | **8.54 ms Retina Set-of-Mark (`@mN`)** + automatic **4×3 grid fallback** |
| **Repeat workflows** | Re-plans every run | Re-plans every run | **0-LLM `SkillCache` replay (`0.84 s`)** with auto `@eN`/`@mN` → semantic promotion & post-verification |
| **Agent working memory** | Ephemeral prompt only | Fading floating bubbles | **Persistent Agent Memo panel** (`memo.json`, pinned across turns & runs, secret-filtered) |
| **Visual screen annotation** | None | None | **Layout A 320px auto-dodging corner annotation** (click=point, drag=region, numbered marks → live steer) |
| **Execution presence** | Invisible or steals focus | Overlay bubble | **Detached Gold Border + Living Eye-Tracking Bot Cursor** (`469 KB`, `NSWindowSharingNone`) |
| **GUI + CLI + IDE bridging** | GUI only | GUI only | **Unified out-of-the-box** (no mode switch: AX/mouse/keyboard + `SafetyGate`-checked `shell` + Memo) |
| **Cross-platform footprint** | Electron / Python | Closed single-OS | **10-crate Rust workspace** (`5.1 MB` CLI + `469 KB` overlay + pure-Rust Slint 1.19 HUD · macOS/Linux/Windows) |

---

## Measured Benchmarks

<p align="center">
  <img src="./assets/bench-speedup.svg" alt="Starfall Measured Speedup and Token Efficiency" width="100%"/>
</p>

Measured on Apple Silicon (`macos-aarch64`, release profile `lto = "thin"`, `codegen-units = 1`). Full methodology and reproduction commands in [docs/BENCHMARKS.md](./docs/BENCHMARKS.md).

### Live Desktop End-to-End Progression

| Workload (macOS live desktop) | `v0.1.0` | `v0.2.0` (Codex Warp) | `v0.3.0` (Aether Warp + Cursor) | Speedup vs `v0.1.0` |
| :--- | ---: | ---: | ---: | ---: |
| **Cold GUI task** (`Calculator`, 0 cache) | `22.26 s` | `7.99 s` – `8.61 s` | **`4.38 s`** (`1` turn, `6` cmds) | **5.08× faster** |
| **Hot repeat task** (`SkillCache` verified replay) | `1.30 s` | `0.84 s` | **`0.84 s`** (`0` LLM tokens) | **26.5× faster vs cold** |
| **Chromium Web DOM perception** (`ego lite` / X) | ~25 nodes | **695 nodes (`1.00` cov)** | **695 nodes (`1.00` cov)** | Full DOM at 0 image tokens |

### Host Microbenchmarks (`./target/release/starfall bench`)

| Metric | Median | Range (5 trials) | Notes |
| :--- | ---: | ---: | :--- |
| **`change_gate/frame`** (`2560×1600` BGRA) | **`0.105 ms`** (`105.38 µs`) | `52.14` – `163.76 µs` | Sub-millisecond dirty-region detection |
| **`som_overlay/frame`** (`2560×1600` → `1280×800` + SoM + JPEG) | **`8.54 ms`** (`8,544 µs`) | `7.17` – `12.34 ms` | 23.5× faster than `~201 ms` baseline (Retina 2×2 integer fast path) |
| **`semantic_per_step`** (AX normalize + diff) | **`3.53 µs`** | `3.22` – `7.69 µs` | Zero vision fallback when AX coverage is high |
| **`resolve_ko_en`** (42-group KO↔EN + spatial) | **`10.65 µs`** | `10.26` – `12.32 µs` | Cross-lingual semantic button/field matching |
| **`parser+safety+ref`** (command pipeline) | **`0.27 µs`** | `0.27` – `0.38 µs` | Typed DSL parse + EN/KO `SafetyGate` verdict |
| **`skill_cache_lookup`** (bounded LRU) | **`0.44 µs`** | `0.40` – `0.78 µs` | Atomic JSON persistence (`~/.cache/starfall/skills.json`) |
| **Dirty tile vs full JPEG** | **`1,329 B` (`9 tok`)** | vs `69,154 B` (`1,400 tok`) | **52× smaller** payload on incremental changes |
| **Release binary footprint** | **`5.1 MB`** (`starfall`) | **`469 KB`** (`starfall-overlay`) | Stripped single-file binaries |

---

## Quickstart (30 Seconds)

### 1. Install or Build from Source

macOS / Linux:

```sh
./scripts/install.sh
```

Windows (PowerShell):

```powershell
.\scripts\install.ps1
```

Or build directly with Cargo (installs `starfall`, `starfall-overlay`, and `starfall-hud` side-by-side):

```sh
cargo build --release -p sf-cli -p sf-overlay -p sf-hud
```

### 2. Run Diagnostics, CLI, HUD, or MCP

```sh
# Inspect OS permissions, live/away readiness, and installed LLM engines
starfall doctor

# Inspect the active window's live AX tree (with Chromium Web DOM unlock)
starfall observe
starfall observe --app "ego lite"

# Run any desktop + CLI task with live Gold Border & Eye-Tracking Bot Cursor
starfall run "Open Calculator and compute 137 x 29" --mode drive --fast

# Launch the 3-OS Slint 1.19 Floating Chat + Persistent Memo + Annotation HUD
starfall hud

# Manage persistent Agent Memos (injected into prompts across runs)
starfall memo add --pin --kind finding "Always run cargo clippy -D warnings before pushing"
starfall memo list

# Run host microbenchmarks
starfall bench

# Expose Starfall as an MCP stdio server or local HTTP/WebSocket daemon
starfall mcp
starfall serve --bind 127.0.0.1:4210
```

> **macOS first run:** Grant Accessibility and Screen Recording permissions to your terminal (or host app) when prompted. Run `starfall doctor` to verify `accessibility=true screen_recording=true tier0_ax_ready=true`.

---

## Architecture & Workspace Layout

<p align="center">
  <img src="./assets/architecture.svg" alt="Starfall 10-Crate Architecture" width="100%"/>
</p>

| Crate | Responsibility |
| :--- | :--- |
| [`crates/sf-protocol`](./crates/sf-protocol) | Shared typed protocol: UI snapshots, window summaries, semantic/mark/coordinate `ActionCommand`s, safety verdicts, checkpoints, and session events |
| [`crates/sf-perception`](./crates/sf-perception) | Semantic AX diffing, `0.105 ms` pixel change gating, Retina 2×2 single-pass dirty-tile & zoomed JPEG encoder, Set-of-Mark (`@mN`) overlay + Zero-AX 4×3 grid fallback, 42-group KO↔EN + spatial resolver |
| [`crates/sf-os`](./crates/sf-os) | OS desktop backends (`macos`, `linux`, `windows`, `mock`): AX trees with Chromium/Electron `AXEnhancedUserInterface` unlock, screen capture, un-minimize & focus management, `<1 ms` window/point probes, chunked UTF-16 Unicode/IME typing |
| [`crates/sf-overlay`](./crates/sf-overlay) | Detached `starfall-overlay` daemon (`469 KB` on macOS): Constellation Gold (`#E9C46A`) breathing border, target highlight, top status pill, and living eye-tracking Bot Cursor (`NSWindowSharingNone`, `ignoresMouseEvents=YES`, 3-OS stubs) |
| [`crates/sf-safety`](./crates/sf-safety) | EN/KO irreversible-action confirmation gate, destructive shell filter, secure-field pixel/AX redaction, `HeldGuard` unwind key/mouse release, and `Esc×2` killswitch |
| [`crates/sf-engine`](./crates/sf-engine) | Engine manifests & streaming sessions (`aether`, `codex`, `claude-code`, `gemini`, `antigravity`, `opencode`, `pi`, `ollama`, `vllm`, `demo`), OAuth routing, `<600 ms` turn cancellation, 120-node high-signal prompt ranking, Warp batching |
| [`crates/sf-runtime`](./crates/sf-runtime) | `StarfallBrain` & `RuntimeState`: streaming dispatch, inline `open_app`/`focus_app` batch continuation, adaptive early-exit `wait`, 0-LLM `SkillCache` with `@eN`/`@mN` semantic promotion, persistent `MemoStore`, `LocalDecider`, adaptive budgets, HTTP/WS + MCP servers |
| [`crates/sf-cli`](./crates/sf-cli) | Standalone `starfall` CLI (`doctor`, `observe`, `run`, `act`, `memo`, `hud`, `bench`, `mcp`, `serve`) |
| [`crates/sf-ui-theme`](./crates/sf-ui-theme) | Reusable Slint 1.19 Constellation Starlight design system tokens (`#0f1b30`, `#e9c46a`, `#12213a`, `#ff4f2b`) and components (`SfCard`, `SfPill`, `SfButton`, `SfBadge`, `SfField`) |
| [`crates/sf-hud`](./crates/sf-hud) | Standalone 3-OS Slint 1.19 `starfall-hud` desktop app: floating chat + live mid-run steering, persistent Agent Memo drawer, and Constellation Layout A 320px auto-dodging screen annotation stage |

---

## Platform Capability Matrix (Honest)

| Capability | macOS (`aarch64` / `x86_64`) | Linux (`x86_64` / `aarch64`) | Windows (`x86_64`) |
| :--- | :--- | :--- | :--- |
| **3-OS GitHub Actions CI** (`clippy -D warnings` + `cargo test`) | `macos-latest` | `ubuntu-latest` | `windows-latest` |
| **Native Accessibility Tree** | Full AXUIElement + Chromium Web DOM unlock (`AXEnhancedUserInterface`) | Desktop launcher / probe bridge (AT-SPI2 stream planned in Phase 2) | Desktop launcher / probe bridge (native UIA stream planned in Phase 2) |
| **Input Dispatch & Unicode/IME** | `AXPress` / `AXValue` / `CGEventPost` + 16-UTF16 chunked Hangul/Emoji typing | `xdotool` / X11 bridge | Win32 `SendInput` / PowerShell bridge |
| **Detached Border & Eye-Tracking Bot Cursor (`sf-overlay`)** | Native CoreAnimation (`NSWindowSharingNone`, 120Hz glide, 30Hz gaze) | Clean no-op stub (3-OS Slint overlay planned) | Clean no-op stub (3-OS Slint overlay planned) |
| **Floating Chat, Persistent Memo & Layout A Annotation (`sf-hud`)** | Pure-Rust Slint 1.19 (`backend-winit`, `renderer-software`) | Pure-Rust Slint 1.19 (`backend-winit`, `renderer-software`) | Pure-Rust Slint 1.19 (`backend-winit`, `renderer-software`) |
| **SafetyGate, SkillCache, MemoStore, MCP & HTTP/WS** | Full | Full | Full |

---

## Safety & Privacy by Construction

- **Screenshot-invisible HUD (`NSWindowSharingNone`)**: Starfall's border and living Bot Cursor are excluded from OS screen capture so perception frames never see the overlay.
- **Secure-field zero-pixel masking**: Password and secure AX nodes are stripped from observations/events and zeroed out in BGRA frame buffers before any JPEG leaves the host.
- **Bilingual EN/KO `SafetyGate`**: Irreversible actions (send, post, purchase, delete, transfer, submit, `전송`, `게시`, `결제`, `삭제`, `이체`) pause for explicit user approval via `ConfirmBroker` (CLI prompt, HUD inline card, or HTTP/WS).
- **Deterministic emergency stop**: Double-tap `Esc` (`KillSwitch`) interrupts active LLM streams (`<600 ms`), releases every held key/mouse button via `HeldGuard` even on unwind, and hides the overlay immediately on `Run::drop`.
- **Secret filtering**: `MemoStore` and `SkillCache` reject credentials/API keys/passwords, and engine stderr tails redact split bearer tokens.

See [SECURITY.md](./SECURITY.md) for the complete threat model.

---

## Part of the 207studio Rust Agent Stack

| Project | Role | Highlight |
| :--- | :--- | :--- |
| **[Starfall](https://github.com/207studio/starfall)** *(this repo)* | Cross-platform autonomous desktop runtime & living HUD | `4.38 s` cold / `0.84 s` 0-LLM replay · `8.54 ms` Retina SoM · Slint 1.19 HUD |
| **[Aether (`aether`)](https://github.com/207studio-founder/aether)** | Tiny hardened Rust OAuth/BYOK coding agent harness | `6.09 MiB` binary · `2 ms` boot · `202` Turn-0 tokens (`11.41×` fewer input tokens) |
| **[Houston (`hstn`)](https://github.com/207studio-oss/houston)** | Rust compiler driver for parallel agent swarms & worktrees | `1.2 MB` shim · `29.8×` faster 2nd worktree build (`143.79 s → 4.83 s`) · Zero fallback |

---

## Documentation & Community

- [ARCHITECTURE.md](./ARCHITECTURE.md) — 10-crate pipeline, perception ladder, Warp execution, and HUD design
- [docs/BENCHMARKS.md](./docs/BENCHMARKS.md) — full hardware specs, benchmark commands, and caveats
- [SECURITY.md](./SECURITY.md) — threat model, safety boundaries, and private vulnerability reporting
- [CHANGELOG.md](./CHANGELOG.md) — release history
- [CONTRIBUTING.md](./CONTRIBUTING.md) — local setup, 3-OS verification rules, and PR checklist
- [CODE_OF_CONDUCT.md](./CODE_OF_CONDUCT.md) — community standards

## License

Licensed under the [Apache License, Version 2.0](./LICENSE).
